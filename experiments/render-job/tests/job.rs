#![cfg(unix)]
use fileforge_render_job_experiment::*;
use std::{
    fs,
    path::PathBuf,
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture {
    root: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "fileforge-render-{}-{} space#%",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        // Resolve platform temp symlinks once, before composing fixture paths.
        let root = fs::canonicalize(root).unwrap();
        fs::write(root.join("input.pptx"), b"SELF AUTHORED FIXTURE, NOT OOXML").unwrap();
        Self { root }
    }
    fn config(&self) -> LibreOfficeConfig {
        LibreOfficeConfig {
            executable: PathBuf::from(env!("CARGO_BIN_EXE_fake-render-engine")),
            declared_build: "self-authored fake, no LO version verified".into(),
        }
    }
    fn job(&self) -> RenderJob {
        RenderJob {
            input: self.root.join("input.pptx"),
            output: Output::Pdf,
            semantics: Semantics::StaticExport,
        }
    }
    fn plan(&self) -> ValidatedPlan {
        build_plan(&self.config(), &self.job(), &self.root).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
#[derive(Debug, PartialEq)]
enum Observation {
    ExitedNoPublication,
    Failed,
    TimedOut,
    Cancelled,
}
// Private integration-test helper: no arbitrary executable or arbitrary input API.
// stdout/stderr go to null: no unbounded pipe buffers or retained logs.
// Direct child only. No process-tree guarantee and NO publication path, even on exit 0.
fn run_fixture(
    fixture: &Fixture,
    mode: &str,
    cancel_after: Option<Duration>,
    budget: Duration,
) -> Observation {
    if cancel_after == Some(Duration::ZERO) {
        return Observation::Cancelled;
    }
    let plan = fixture.plan();
    let mut child = Command::new(env!("CARGO_BIN_EXE_fake-render-engine"))
        .args(plan.args())
        .current_dir(plan.cwd())
        .env_clear()
        .env("FILEFORGE_FIXTURE_MODE", mode)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return if status.success() {
                Observation::ExitedNoPublication
            } else {
                Observation::Failed
            };
        }
        if cancel_after.is_some_and(|after| start.elapsed() >= after) {
            child.kill().unwrap();
            child.wait().unwrap();
            return Observation::Cancelled;
        }
        if start.elapsed() >= budget {
            child.kill().unwrap();
            child.wait().unwrap();
            return Observation::TimedOut;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}
#[test]
fn fixed_filters_and_no_shell_or_mutation() {
    let f = Fixture::new();
    let p = f.plan();
    let args: Vec<_> = p.args().iter().map(|s| s.to_str().unwrap()).collect();
    assert_eq!(args.len(), 11);
    assert!(args[0].starts_with("-env:UserInstallation=file:///"));
    assert!(args[0].contains("%20space%23%25/profile"));
    assert_eq!(args[5], "--infilter=Impress MS PowerPoint 2007 XML");
    assert_eq!(
        &args[6..9],
        ["--convert-to", "pdf:impress_pdf_Export", "--outdir"]
    );
    assert_eq!(p.expected_output(), f.root.join("out/input.pdf"));
    assert!(!f.root.join("profile").exists());
    assert!(!f.root.join("out").exists());
    assert_eq!(
        fs::read(f.job().input).unwrap(),
        b"SELF AUTHORED FIXTURE, NOT OOXML"
    );
}
#[test]
fn strict_never_spawns_or_publishes() {
    let f = Fixture::new();
    assert_eq!(execute_strict(&f.plan()), Err(Error::SandboxUnavailable));
    assert!(!f.root.join("out").exists());
}
#[test]
fn rejects_paths_and_wrong_types() {
    let f = Fixture::new();
    let mut c = f.config();
    c.executable = PathBuf::from("relative");
    assert_eq!(
        build_plan(&c, &f.job(), &f.root).unwrap_err(),
        Error::InvalidPath
    );
    c.executable = f.root.clone();
    assert_eq!(
        build_plan(&c, &f.job(), &f.root).unwrap_err(),
        Error::WrongType
    );
    let mut j = f.job();
    j.input = f.root.join("../input.pptx");
    assert_eq!(
        build_plan(&f.config(), &j, &f.root).unwrap_err(),
        Error::InvalidPath
    );
    j.input = f.root.clone();
    assert_eq!(
        build_plan(&f.config(), &j, &f.root).unwrap_err(),
        Error::WrongType
    );
    fs::write(f.root.join("other.pptx"), b"fixture").unwrap();
    j.input = f.root.join("other.pptx");
    assert_eq!(
        build_plan(&f.config(), &j, &f.root).unwrap_err(),
        Error::InvalidPath
    );
}
#[test]
fn rejects_symlinks_and_reserved_names() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new();
    fs::rename(f.job().input, f.root.join("source")).unwrap();
    symlink("source", f.job().input).unwrap();
    assert_eq!(
        build_plan(&f.config(), &f.job(), &f.root).unwrap_err(),
        Error::InvalidPath
    );
    let g = Fixture::new();
    symlink("missing", g.root.join("out")).unwrap();
    assert_eq!(
        build_plan(&g.config(), &g.job(), &g.root).unwrap_err(),
        Error::AlreadyExists
    );
    let h = Fixture::new();
    fs::create_dir(h.root.join("profile")).unwrap();
    assert_eq!(
        build_plan(&h.config(), &h.job(), &h.root).unwrap_err(),
        Error::AlreadyExists
    );
}
#[test]
fn rejects_unusable_build_labels() {
    let f = Fixture::new();
    for label in ["".to_string(), "\n".to_string(), "x".repeat(129)] {
        let mut c = f.config();
        c.declared_build = label;
        assert_eq!(
            build_plan(&c, &f.job(), &f.root).unwrap_err(),
            Error::InvalidBuild
        );
    }
}
#[test]
fn fake_success_is_not_render_success() {
    let f = Fixture::new();
    assert_eq!(
        run_fixture(&f, "ok", None, Duration::from_secs(2)),
        Observation::ExitedNoPublication
    );
    assert_eq!(
        fs::read(f.root.join("out/input.pdf")).unwrap(),
        b"FAKE OUTPUT, NOT A PDF"
    );
}
#[test]
fn fake_failure_timeout_and_pre_cancel() {
    let f = Fixture::new();
    assert_eq!(
        run_fixture(&f, "fail", None, Duration::from_secs(2)),
        Observation::Failed
    );
    assert_eq!(
        run_fixture(&f, "sleep", None, Duration::from_millis(30)),
        Observation::TimedOut
    );
    assert_eq!(
        run_fixture(&f, "ok", Some(Duration::ZERO), Duration::from_secs(2)),
        Observation::Cancelled
    );
    assert!(!f.root.join("out").exists());
}

#[test]
fn fake_running_cancellation_reaps_direct_child() {
    let f = Fixture::new();
    assert_eq!(
        run_fixture(
            &f,
            "sleep",
            Some(Duration::from_millis(30)),
            Duration::from_secs(2)
        ),
        Observation::Cancelled
    );
    assert!(!f.root.join("out").exists());
}
