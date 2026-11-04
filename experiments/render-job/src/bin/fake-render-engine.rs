//! Self-authored test fixture, not an engine. Never opens the input argument.
use std::{env, fs, path::PathBuf, thread, time::Duration};
fn main() {
    let mode = env::var("FILEFORGE_FIXTURE_MODE").unwrap_or_default();
    if mode == "sleep" {
        thread::sleep(Duration::from_secs(5));
        return;
    }
    if mode == "fail" {
        std::process::exit(7);
    }
    let args: Vec<_> = env::args_os().collect();
    let pos = args.iter().position(|a| a == "--outdir").expect("outdir");
    let out = PathBuf::from(&args[pos + 1]);
    fs::create_dir(&out).expect("exclusive fixture output directory");
    // Deliberately not a PDF: tests must never mistake a successful process for rendering.
    fs::write(out.join("input.pdf"), b"FAKE OUTPUT, NOT A PDF").unwrap();
}
