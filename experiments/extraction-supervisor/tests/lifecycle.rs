#![cfg(target_os = "linux")]
use std::{
    process::Command,
    time::{Duration, Instant},
};
#[test]
fn synthetic_worker_lifecycle() {
    for (mode, expected) in [
        ("ok", "Ok(\"fixture markdown\")"),
        ("hang", "DeadlineExceeded"),
        ("block", "DeadlineExceeded"),
        ("cancel", "Cancelled"),
        ("crash", "WorkerCrashed"),
        ("stdout", "OutputLimit"),
        ("stderr", "LogLimit"),
        ("protocol", "Protocol"),
        ("truncated", "Protocol"),
        ("utf8", "Protocol"),
        ("length", "OutputLimit"),
        ("env", "Ok(\"clean\")"),
        ("busy", "Busy"),
        ("anydoc-malformed", "Malformed"),
        ("anydoc-pdf", "MARKER_PDF_731"),
    ] {
        let start = Instant::now();
        let mut command = Command::new(env!("CARGO_BIN_EXE_mock-host"));
        command
            .arg(mode)
            .env("FILEFORGE_TEST_SECRET", "must-not-inherit");
        let output = watched(command, None, Duration::from_secs(5)).unwrap();
        assert!(
            output.status.success(),
            "{mode}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            String::from_utf8_lossy(&output.stdout).contains(expected),
            "{mode}: {:?}",
            output.stdout
        );
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{mode} did not terminate promptly"
        );
    }
}

#[test]
fn actual_anydoc_worker_rejects_malformed_fixture() {
    let mut command = Command::new(env!(
        "CARGO_BIN_EXE_fileforge-extraction-supervisor-experiment"
    ));
    command
        .arg(fileforge_extraction_supervisor_experiment::WORKER_ARG)
        .env_clear();
    let output = watched(
        command,
        Some(b"FFE1\x01\0\0\0\x03bad"),
        Duration::from_secs(5),
    )
    .unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, b"FFE1\x01\0\0\0\0");
}

// Independent watchdog, not the implementation under test. Nonblocking capped reads
// prevent a broken host or inherited output pipe from hanging the integration runner.
fn watched(
    mut command: Command,
    input: Option<&[u8]>,
    timeout: Duration,
) -> Result<std::process::Output, String> {
    use std::{
        io::{Read, Write},
        os::{fd::AsRawFd, unix::process::CommandExt},
        process::{Child, Stdio},
    };
    struct Guard {
        child: Child,
        reaped: bool,
    }
    impl Drop for Guard {
        fn drop(&mut self) {
            if self.reaped {
                return;
            }
            // SAFETY: this test child owns its process group. WNOWAIT below keeps
            // the leader unreaped, preventing PID/PGID reuse before this signal.
            // This test-fixture cleanup is not production descendant containment.
            unsafe {
                libc::kill(-(self.child.id() as i32), libc::SIGKILL);
            }
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
    let mut child = Guard {
        child: command
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?,
        reaped: false,
    };
    if let Some(bytes) = input {
        assert!(bytes.len() <= 512, "watchdog input must fit an empty pipe");
        child
            .child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(bytes)
            .map_err(|e| e.to_string())?;
    }
    drop(child.child.stdin.take());
    let mut stdout = child.child.stdout.take().unwrap();
    let mut stderr = child.child.stderr.take().unwrap();
    for fd in [stdout.as_raw_fd(), stderr.as_raw_fd()] {
        // SAFETY: these are live owned test pipes.
        unsafe {
            let flags = libc::fcntl(fd, libc::F_GETFL);
            assert!(flags >= 0);
            assert_eq!(libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK), 0);
        }
    }
    let deadline = Instant::now() + timeout;
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let (mut out_eof, mut err_eof) = (false, false);
    let mut exited = false;
    loop {
        if Instant::now() >= deadline {
            return Err("outer watchdog deadline".into());
        }
        for (pipe, data, eof) in [
            (&mut stdout as &mut dyn Read, &mut out, &mut out_eof),
            (&mut stderr as &mut dyn Read, &mut err, &mut err_eof),
        ] {
            if *eof {
                continue;
            }
            let mut buffer = [0; 4096];
            match pipe.read(&mut buffer) {
                Ok(0) => *eof = true,
                Ok(n) => {
                    if data.len() + n > 64 * 1024 {
                        return Err("outer watchdog output limit".into());
                    }
                    data.extend_from_slice(&buffer[..n]);
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                    ) => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        if !exited {
            // SAFETY: waitid initializes the provided siginfo, observes only the
            // owned child, and WNOWAIT deliberately retains it as an unreaped child.
            let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
            let result = unsafe {
                libc::waitid(
                    libc::P_PID,
                    child.child.id(),
                    &mut info,
                    libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                )
            };
            if result != 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            exited = unsafe { info.si_pid() } != 0;
        }
        if exited && out_eof && err_eof {
            // Signal the still-owned group BEFORE reaping; never signal stale PGIDs.
            unsafe {
                libc::kill(-(child.child.id() as i32), libc::SIGKILL);
            }
            let status = child.child.wait().map_err(|e| e.to_string())?;
            child.reaped = true;
            return Ok(std::process::Output {
                status,
                stdout: out,
                stderr: err,
            });
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn outer_watchdog_stops_a_stuck_test_host() {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mock-host"));
    command.arg("host-hang");
    assert_eq!(
        watched(command, None, Duration::from_millis(30)).unwrap_err(),
        "outer watchdog deadline"
    );
}
