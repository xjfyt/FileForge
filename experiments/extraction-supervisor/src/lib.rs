//! Trusted-fixture lifecycle experiment. This is NOT an OS security sandbox.
use std::{
    io::{self, Read, Write},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

pub const WORKER_ARG: &str = "--fileforge-extraction-worker-v1";
pub const MAX_INPUT: usize = 8 * 1024 * 1024;
pub const MAX_OUTPUT: usize = 4 * 1024 * 1024;
pub const MAX_STDERR: usize = 16 * 1024;
const HEADER: usize = 9;
#[derive(Clone, Copy, Debug)]
pub enum Mode {
    Strict,
    ExperimentalTrustedFixtures,
}
#[derive(Clone, Copy, Debug)]
pub enum Format {
    Docx = 1,
    Pdf = 2,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    SandboxUnavailable,
    UnsupportedPlatform,
    InputLimit,
    OutputLimit,
    LogLimit,
    Cancelled,
    DeadlineExceeded,
    Busy,
    InvalidConfiguration,
    Spawn,
    Io,
    /// Termination/reaping could not be confirmed; Drop cleanup is only best effort.
    Cleanup,
    WorkerCrashed,
    Protocol,
    Malformed,
    NeedsOcr,
}
#[derive(Clone, Default)]
pub struct Cancellation(Arc<AtomicBool>);
impl Cancellation {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    fn cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}
#[derive(Clone)]
pub struct Supervisor {
    active: Arc<AtomicUsize>,
    concurrency: usize,
}
struct Permit(Arc<AtomicUsize>);
impl Drop for Permit {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}
impl Supervisor {
    /// Currently admitted workers across clones, useful for experimental instrumentation.
    pub fn active_workers(&self) -> usize {
        self.active.load(Ordering::SeqCst)
    }
    pub fn new(concurrency: usize) -> Result<Self, Error> {
        if concurrency == 0 || concurrency > 4 {
            return Err(Error::InvalidConfiguration);
        }
        Ok(Self {
            active: Arc::new(AtomicUsize::new(0)),
            concurrency,
        })
    }
    /// Deadline covers admission, spawn and IPC, not caller input acquisition or OS reap latency.
    /// Strict always fails closed. Experimental mode must only receive trusted synthetic fixtures.
    /// Concurrency applies across clones of this supervisor, not independent instances/processes.
    pub fn run(
        &self,
        mode: Mode,
        format: Format,
        input: &[u8],
        timeout: Duration,
        cancel: &Cancellation,
    ) -> Result<String, Error> {
        if matches!(mode, Mode::Strict) {
            return Err(Error::SandboxUnavailable);
        }
        if !cfg!(target_os = "linux") {
            return Err(Error::UnsupportedPlatform);
        }
        if input.len() > MAX_INPUT {
            return Err(Error::InputLimit);
        }
        if cancel.cancelled() {
            return Err(Error::Cancelled);
        }
        if timeout.is_zero() {
            return Err(Error::DeadlineExceeded);
        }
        let deadline = Instant::now()
            .checked_add(timeout)
            .ok_or(Error::InvalidConfiguration)?;
        let mut active = self.active.load(Ordering::SeqCst);
        loop {
            if active >= self.concurrency {
                return Err(Error::Busy);
            }
            match self.active.compare_exchange_weak(
                active,
                active + 1,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => break,
                Err(observed) => active = observed,
            }
        }
        let _permit = Permit(self.active.clone());
        #[cfg(target_os = "linux")]
        {
            linux::run(format, input, deadline, cancel)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (format, deadline);
            Err(Error::UnsupportedPlatform)
        }
    }
}

fn header(kind: u8, len: usize) -> [u8; HEADER] {
    let mut h = [0; HEADER];
    h[..4].copy_from_slice(b"FFE1");
    h[4] = kind;
    h[5..].copy_from_slice(&(len as u32).to_be_bytes());
    h
}
fn decode(bytes: &[u8]) -> Result<String, Error> {
    if bytes.len() < HEADER || &bytes[..4] != b"FFE1" {
        return Err(Error::Protocol);
    }
    let len = u32::from_be_bytes(bytes[5..9].try_into().unwrap()) as usize;
    if len > MAX_OUTPUT {
        return Err(Error::OutputLimit);
    }
    if bytes.len() != HEADER + len {
        return Err(Error::Protocol);
    }
    let text = std::str::from_utf8(&bytes[HEADER..]).map_err(|_| Error::Protocol)?;
    match bytes[4] {
        0 => Ok(text.into()),
        1 if len == 0 => Err(Error::Malformed),
        2 if len == 0 => Err(Error::NeedsOcr),
        3 if len == 0 => Err(Error::OutputLimit),
        _ => Err(Error::Protocol),
    }
}
/// Worker accepts a single bounded frame and EOF, never paths. Only called in child mode.
pub fn read_request(mut reader: impl Read) -> Result<(Format, Vec<u8>), Error> {
    let mut h = [0; HEADER];
    reader.read_exact(&mut h).map_err(|_| Error::Protocol)?;
    if &h[..4] != b"FFE1" {
        return Err(Error::Protocol);
    }
    let format = match h[4] {
        1 => Format::Docx,
        2 => Format::Pdf,
        _ => return Err(Error::Protocol),
    };
    let len = u32::from_be_bytes(h[5..].try_into().unwrap()) as usize;
    if len > MAX_INPUT {
        return Err(Error::InputLimit);
    }
    let mut bytes = vec![0; len];
    reader.read_exact(&mut bytes).map_err(|_| Error::Protocol)?;
    let mut trailing = [0];
    if reader.read(&mut trailing).map_err(|_| Error::Io)? != 0 {
        return Err(Error::Protocol);
    }
    Ok((format, bytes))
}
pub fn write_response(mut writer: impl Write, status: u8, bytes: &[u8]) -> io::Result<()> {
    if bytes.len() > MAX_OUTPUT || status > 3 || (status != 0 && !bytes.is_empty()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid response",
        ));
    }
    writer.write_all(&header(status, bytes.len()))?;
    writer.write_all(bytes)
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::{
        os::fd::AsRawFd,
        process::{Child, Command, Stdio},
        thread,
    };
    struct OwnedChild(Child);
    impl Drop for OwnedChild {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    impl OwnedChild {
        fn stop(&mut self) -> Result<(), Error> {
            // try_wait avoids treating an already-exited child as a failed kill.
            if self.0.try_wait().map_err(|_| Error::Cleanup)?.is_none() {
                self.0.kill().map_err(|_| Error::Cleanup)?;
            }
            self.0.wait().map_err(|_| Error::Cleanup)?;
            Ok(())
        }
    }
    fn nonblocking(fd: &impl AsRawFd) -> Result<(), Error> {
        // SAFETY: fcntl operates on a live owned pipe descriptor, with no borrowed pointers.
        unsafe {
            let flags = libc::fcntl(fd.as_raw_fd(), libc::F_GETFL);
            if flags < 0 || libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) < 0
            {
                return Err(Error::Io);
            }
        }
        Ok(())
    }
    fn drain(
        reader: &mut impl Read,
        bytes: &mut Vec<u8>,
        limit: usize,
        overflow: Error,
    ) -> Result<bool, Error> {
        // At most one chunk per tick: endless output cannot starve cancellation/deadline.
        let mut chunk = [0; 8192];
        match reader.read(&mut chunk) {
            Ok(0) => Ok(true),
            Ok(n) => {
                if n > limit.saturating_sub(bytes.len()) {
                    return Err(overflow);
                }
                bytes.extend_from_slice(&chunk[..n]);
                Ok(false)
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                Ok(false)
            }
            Err(_) => Err(Error::Io),
        }
    }
    pub(super) fn run(
        format: Format,
        input: &[u8],
        deadline: Instant,
        cancel: &Cancellation,
    ) -> Result<String, Error> {
        // Fixed self executable and fixed argument. No shell, PATH lookup or caller executable.
        let exe = std::env::current_exe().map_err(|_| Error::Spawn)?;
        let mut child = OwnedChild(
            Command::new(exe)
                .arg(WORKER_ARG)
                .env_clear()
                .current_dir("/")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|_| Error::Spawn)?,
        );
        let result = (|| {
            let stdin = child.0.stdin.take().ok_or(Error::Io)?;
            let mut stdout = child.0.stdout.take().ok_or(Error::Io)?;
            let mut stderr = child.0.stderr.take().ok_or(Error::Io)?;
            nonblocking(&stdin)?;
            nonblocking(&stdout)?;
            nonblocking(&stderr)?;
            let mut request = Vec::with_capacity(HEADER + input.len());
            request.extend_from_slice(&header(format as u8, input.len()));
            request.extend_from_slice(input);
            let mut stdin = Some(stdin);
            let mut sent = 0;
            let (mut out, mut logs) = (Vec::new(), Vec::new());
            let (mut out_eof, mut log_eof) = (false, false);
            let mut exit = None;
            loop {
                if cancel.cancelled() {
                    return Err(Error::Cancelled);
                }
                if Instant::now() >= deadline {
                    return Err(Error::DeadlineExceeded);
                }
                if let Some(pipe) = stdin.as_mut() {
                    match pipe.write(&request[sent..request.len().min(sent + 8192)]) {
                        Ok(0) => return Err(Error::Io),
                        Ok(n) => sent += n,
                        Err(e)
                            if matches!(
                                e.kind(),
                                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                            ) => {}
                        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => {
                            stdin = None;
                        }
                        Err(_) => return Err(Error::Io),
                    }
                }
                if sent == request.len() {
                    stdin = None;
                }
                if !out_eof {
                    out_eof = drain(
                        &mut stdout,
                        &mut out,
                        MAX_OUTPUT + HEADER,
                        Error::OutputLimit,
                    )?;
                }
                if out.len() >= HEADER
                    && u32::from_be_bytes(out[5..9].try_into().unwrap()) as usize > MAX_OUTPUT
                {
                    return Err(Error::OutputLimit);
                }
                if !log_eof {
                    log_eof = drain(&mut stderr, &mut logs, MAX_STDERR, Error::LogLimit)?;
                }
                if exit.is_none() {
                    exit = child.0.try_wait().map_err(|_| Error::Io)?;
                }
                if let Some(status) = exit {
                    if !status.success() {
                        return Err(Error::WorkerCrashed);
                    }
                    if out_eof && log_eof {
                        if sent != request.len() {
                            return Err(Error::Protocol);
                        }
                        return decode(&out);
                    }
                }
                thread::sleep(Duration::from_millis(1));
            }
        })();
        child.stop()?;
        result
    }
}

/// Run the real bytes-only AnyDoc worker; use only trusted synthetic fixtures.
pub fn run_anydoc_worker(reader: impl Read, writer: impl Write) -> Result<(), Error> {
    let (format, bytes) = read_request(reader)?;
    let format = match format {
        Format::Docx => anydoc::Format::Docx,
        Format::Pdf => anydoc::Format::Pdf,
    };
    let (status, output) = match anydoc::to_markdown_bytes(&bytes, format) {
        Ok(text) if text.len() <= MAX_OUTPUT => (0, text),
        Ok(_) => (3, String::new()),
        Err(error) if error.code() == "needs_ocr" => (2, String::new()),
        Err(_) => (1, String::new()),
    };
    // This is a post-allocation output bound, not a parser memory limit.
    write_response(writer, status, output.as_bytes()).map_err(|_| Error::Io)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn admission_rejects_without_spawning() {
        let supervisor = Supervisor::new(1).unwrap();
        assert!(matches!(
            Supervisor::new(0),
            Err(Error::InvalidConfiguration)
        ));
        assert!(matches!(
            Supervisor::new(5),
            Err(Error::InvalidConfiguration)
        ));
        if !cfg!(target_os = "linux") {
            return;
        }
        let cancel = Cancellation::default();
        cancel.cancel();
        assert_eq!(
            supervisor.run(
                Mode::ExperimentalTrustedFixtures,
                Format::Pdf,
                b"",
                Duration::from_secs(1),
                &cancel
            ),
            Err(Error::Cancelled)
        );
        assert_eq!(
            supervisor.run(
                Mode::ExperimentalTrustedFixtures,
                Format::Pdf,
                &vec![0; MAX_INPUT + 1],
                Duration::from_secs(1),
                &Cancellation::default()
            ),
            Err(Error::InputLimit)
        );
        assert_eq!(
            supervisor.run(
                Mode::ExperimentalTrustedFixtures,
                Format::Pdf,
                b"",
                Duration::ZERO,
                &Cancellation::default()
            ),
            Err(Error::DeadlineExceeded)
        );
        assert_eq!(supervisor.active_workers(), 0);
    }
    #[test]
    fn strict_fails_closed() {
        assert_eq!(
            Supervisor::new(1).unwrap().run(
                Mode::Strict,
                Format::Pdf,
                b"",
                Duration::from_secs(1),
                &Cancellation::default()
            ),
            Err(Error::SandboxUnavailable)
        );
    }
    #[test]
    fn request_rejects_trailing_and_oversize() {
        let mut bytes = header(1, 0).to_vec();
        bytes.push(1);
        assert_eq!(read_request(&bytes[..]).unwrap_err(), Error::Protocol);
        assert_eq!(
            read_request(&header(1, MAX_INPUT + 1)[..]).unwrap_err(),
            Error::InputLimit
        );
    }
    #[test]
    fn response_rejects_corruption() {
        for bytes in [
            vec![],
            header(0, 1).to_vec(),
            [header(0, 1).as_slice(), &[255]].concat(),
            header(7, 0).to_vec(),
            [header(0, 0).as_slice(), &[0]].concat(),
        ] {
            assert_eq!(decode(&bytes), Err(Error::Protocol));
        }
    }
}

/// Allocation-free experimental PDF worker response contract.
pub mod pdf_response;
