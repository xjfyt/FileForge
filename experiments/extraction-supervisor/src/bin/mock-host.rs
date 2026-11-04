//! Synthetic lifecycle test host only. Only embedded original fixtures reach the real parser.
use fileforge_extraction_supervisor_experiment::*;
use std::{
    io::{Read, Write},
    time::Duration,
};
fn worker() {
    // Detect blocked-input handling before consuming request.
    let mut h = [0; 10];
    std::io::stdin().read_exact(&mut h).unwrap();
    let mode = h[9];
    if mode == b'b' {
        std::thread::sleep(Duration::from_secs(30));
        return;
    }
    let mut rest = Vec::new();
    std::io::stdin().read_to_end(&mut rest).unwrap();
    match mode {
        b'P' | b'%' => {
            let frame = [h.as_slice(), rest.as_slice()].concat();
            run_anydoc_worker(frame.as_slice(), std::io::stdout()).unwrap();
        }
        b'h' => std::thread::sleep(Duration::from_secs(30)),
        b'x' => std::process::exit(9),
        b'o' => {
            let _ = std::io::stdout().write_all(b"FFE1\0\0@\0\0");
            loop {
                if std::io::stdout().write_all(&[b'x'; 8192]).is_err() {
                    break;
                }
            }
        }
        b'e' => loop {
            if std::io::stderr().write_all(&[b'x'; 8192]).is_err() {
                break;
            }
        },
        b'p' => {
            std::io::stdout().write_all(b"bad").unwrap();
        }
        b't' => {
            std::io::stdout().write_all(b"FFE1\0\0\0\0\x02x").unwrap();
        }
        b'u' => {
            std::io::stdout()
                .write_all(b"FFE1\0\0\0\0\x01\xff")
                .unwrap();
        }
        b'l' => {
            std::io::stdout()
                .write_all(b"FFE1\0\xff\xff\xff\xff")
                .unwrap();
        }
        b'n' => {
            assert_eq!(std::env::vars_os().count(), 0);
            write_response(std::io::stdout(), 0, b"clean").unwrap();
        }
        _ => write_response(std::io::stdout(), 0, b"fixture markdown").unwrap(),
    }
}
fn main() {
    let mode = std::env::args().nth(1).unwrap_or_default();
    if mode == WORKER_ARG {
        worker();
        return;
    }
    if mode == "host-hang" {
        std::thread::sleep(Duration::from_secs(30));
        return;
    }
    let supervisor = Supervisor::new(1).unwrap();
    let cancel = Cancellation::default();
    if mode == "cancel" {
        let token = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            token.cancel();
        });
    }
    let data = match mode.as_str() {
        "ok" | "busy" => vec![b'a'],
        "hang" | "cancel" => vec![b'h'],
        "block" => vec![b'b'; MAX_INPUT],
        "crash" => vec![b'x'],
        "stdout" => vec![b'o'],
        "stderr" => vec![b'e'],
        "protocol" => vec![b'p'],
        "truncated" => vec![b't'],
        "utf8" => vec![b'u'],
        "length" => vec![b'l'],
        "env" => vec![b'n'],
        "anydoc-malformed" => b"PK invalid".to_vec(),
        "anydoc-pdf" => include_bytes!("../../tests/fixtures/sample.pdf").to_vec(),
        _ => panic!("unknown mock scenario"),
    };
    if mode == "busy" {
        let other = supervisor.clone();
        let token = cancel.clone();
        let running = std::thread::spawn(move || {
            other.run(
                Mode::ExperimentalTrustedFixtures,
                Format::Pdf,
                b"h",
                Duration::from_secs(2),
                &token,
            )
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while supervisor.active_workers() == 0 {
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        let result = supervisor.run(
            Mode::ExperimentalTrustedFixtures,
            if mode == "anydoc-malformed" {
                Format::Docx
            } else {
                Format::Pdf
            },
            &data,
            Duration::from_secs(1),
            &Cancellation::default(),
        );
        assert_eq!(result, Err(Error::Busy));
        println!("{result:?}");
        cancel.cancel();
        assert_eq!(running.join().unwrap(), Err(Error::Cancelled));
        assert!(supervisor
            .run(
                Mode::ExperimentalTrustedFixtures,
                Format::Pdf,
                b"a",
                Duration::from_secs(1),
                &Cancellation::default()
            )
            .is_ok());
    } else {
        let result = supervisor.run(
            Mode::ExperimentalTrustedFixtures,
            if mode == "anydoc-malformed" {
                Format::Docx
            } else {
                Format::Pdf
            },
            &data,
            if mode == "stdout" || mode.starts_with("anydoc-") {
                Duration::from_secs(2)
            } else {
                Duration::from_millis(150)
            },
            &cancel,
        );
        println!("{result:?}");
        // This standalone test host owns no other children. ECHILD proves reaping,
        // without depending on a mounted procfs inside a test container.
        #[cfg(target_os = "linux")]
        {
            // SAFETY: no pointer is passed; WNOHANG never blocks.
            assert_eq!(
                unsafe { libc::waitpid(-1, std::ptr::null_mut(), libc::WNOHANG) },
                -1
            );
            assert_eq!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::ECHILD)
            );
        }
        // Permit reusable following every termination and failure path.
        assert!(supervisor
            .run(
                Mode::ExperimentalTrustedFixtures,
                Format::Pdf,
                b"a",
                Duration::from_secs(1),
                &Cancellation::default()
            )
            .is_ok());
    }
}
