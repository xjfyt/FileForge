//! Own the lifetime of a trusted Windows engine and its ordinary descendants.
use std::io;
use std::mem::size_of;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Foundation::{ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
        },
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicAccountingInformation,
            JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
            TerminateJobObject, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        },
        Threading::{
            OpenThread, ResumeThread, CREATE_NO_WINDOW, CREATE_SUSPENDED, THREAD_SUSPEND_RESUME,
        },
    },
};

const CLEANUP_TIMEOUT: Duration = Duration::from_secs(3);

pub(super) struct Job(OwnedHandle);

impl Job {
    fn new() -> io::Result<Self> {
        // A null security descriptor and name create a private non-inheritable handle.
        let handle = unsafe { CreateJobObjectW(null(), null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: ownership of the successful handle transfers to this Job.
        let job = Self(unsafe { OwnedHandle::from_raw_handle(handle) });
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: the limit structure is live and its type and size match the class.
        if unsafe {
            SetInformationJobObject(
                job.0.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }

    pub(super) fn spawn(command: &mut Command) -> io::Result<(Child, Self)> {
        let job = Self::new()?;
        command.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
        let mut child = command.spawn()?;
        // SAFETY: both handles are valid for the duration of this call.
        let result =
            if unsafe { AssignProcessToJobObject(job.0.as_raw_handle(), child.as_raw_handle()) }
                == 0
            {
                Err(io::Error::last_os_error())
            } else {
                resume_initial_thread(child.id())
            };
        if let Err(error) = result {
            // Fail closed before running the engine if the host cannot nest this job.
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        Ok((child, job))
    }

    fn active_processes(&self) -> io::Result<u32> {
        let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        // SAFETY: the buffer is writable and sized for basic accounting information.
        if unsafe {
            QueryInformationJobObject(
                self.0.as_raw_handle(),
                JobObjectBasicAccountingInformation,
                (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(info.ActiveProcesses)
    }

    /// Wait until no engine process can continue writing staged artifacts.
    pub(super) fn finish(&self) -> io::Result<()> {
        if self.active_processes()? == 0 {
            return Ok(());
        }
        // SAFETY: the handle belongs to this command's private job.
        if unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let deadline = Instant::now() + CLEANUP_TIMEOUT;
        while self.active_processes()? != 0 {
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Windows engine job did not stop in time",
                ));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }
}

fn resume_initial_thread(process_id: u32) -> io::Result<()> {
    // The standard process API on stable Rust exposes the process handle, not
    // its primary thread. A child created suspended has not run its startup code.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the snapshot call succeeded and returned an owned handle.
    let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
    let mut entry = THREADENTRY32 {
        dwSize: size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    // SAFETY: entry is writable with the initialized SDK size.
    let mut found = unsafe { Thread32First(snapshot.as_raw_handle(), &mut entry) };
    while found != 0 {
        if entry.dwSize as usize >= size_of::<THREADENTRY32>()
            && entry.th32OwnerProcessID == process_id
        {
            // SAFETY: the ID comes from the live thread snapshot.
            let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) };
            if thread.is_null() {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: transfer ownership of the opened thread and resume it once.
            let thread = unsafe { OwnedHandle::from_raw_handle(thread) };
            return match unsafe { ResumeThread(thread.as_raw_handle()) } {
                1 => Ok(()),
                u32::MAX => Err(io::Error::last_os_error()),
                _ => Err(io::Error::other("Unexpected engine thread suspend count")),
            };
        }
        entry.dwSize = size_of::<THREADENTRY32>() as u32;
        // SAFETY: same initialized entry and live snapshot.
        found = unsafe { Thread32Next(snapshot.as_raw_handle(), &mut entry) };
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32) {
        Err(io::Error::other("Suspended engine thread was not found"))
    } else {
        Err(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::process::Stdio;
    use windows_sys::Win32::{
        Foundation::{ERROR_INVALID_PARAMETER, WAIT_OBJECT_0},
        System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
    };

    const MODE: &str = "FILEFORGE_TEST_JOB_MODE";
    const MARKER: &str = "FILEFORGE_TEST_JOB_MARKER";
    const FIXTURE: &str = "windows_job::tests::engine_fixture";

    #[test]
    fn engine_fixture() {
        let Ok(mode) = std::env::var(MODE) else {
            return;
        };
        let marker = PathBuf::from(std::env::var_os(MARKER).unwrap());
        if mode == "descendant" {
            let pending = marker.with_extension("tmp");
            fs::write(&pending, std::process::id().to_string()).unwrap();
            fs::rename(pending, marker).unwrap();
            std::thread::sleep(Duration::from_secs(15));
            return;
        }

        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", FIXTURE])
            .env(MODE, "descendant")
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while !marker.is_file() {
            assert!(Instant::now() < deadline, "descendant did not start");
            std::thread::sleep(Duration::from_millis(10));
        }
        match mode.as_str() {
            // Leave the descendant alive when the leader exits.
            "success" => std::process::exit(0),
            "failure" => std::process::exit(7),
            "timeout" => assert!(child.wait().unwrap().success()),
            _ => unreachable!(),
        }
    }

    #[test]
    fn stops_descendants_after_success_failure_and_timeout() {
        let temp = tempfile::tempdir().unwrap();
        for (mode, expected_error) in [
            ("success", None),
            ("failure", Some("render_process_failed")),
            ("timeout", Some("render_timeout")),
        ] {
            let marker = temp.path().join(mode);
            let mut command = Command::new(std::env::current_exe().unwrap());
            command
                .args(["--exact", FIXTURE])
                .env(MODE, mode)
                .env(MARKER, &marker);
            let result = crate::render::run_process(
                command,
                mode,
                temp.path(),
                Instant::now() + Duration::from_secs(4),
                Stdio::null(),
            );
            assert_eq!(result.err().map(|err| err.code), expected_error, "{mode}");
            let pid = fs::read_to_string(marker).unwrap().parse().unwrap();
            // SAFETY: a successful handle is owned by this test and only used to wait.
            let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
            if process.is_null() {
                assert_eq!(
                    io::Error::last_os_error().raw_os_error(),
                    Some(ERROR_INVALID_PARAMETER as i32),
                    "{mode}"
                );
            } else {
                let process = unsafe { OwnedHandle::from_raw_handle(process) };
                assert_eq!(
                    unsafe { WaitForSingleObject(process.as_raw_handle(), 1000) },
                    WAIT_OBJECT_0,
                    "{mode}: descendant {pid} was still running"
                );
            }
        }
    }
}
