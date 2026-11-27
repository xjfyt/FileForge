#![cfg(any(unix, windows))]

use serde_json::{json, Value};
use std::{fs, path::Path, process::Command};

fn cli() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_fileforge"));
    command.args(["--json", "engine-preflight"]);
    for key in [
        "PATH",
        "FILEFORGE_WORDCRAFT",
        "FILEFORGE_DECKCRAFT",
        "FILEFORGE_SOFFICE",
        "FILEFORGE_PANDOC",
        "FILEFORGE_POPPLER_BIN",
        "FILEFORGE_QPDF",
    ] {
        command.env_remove(key);
    }
    command
}

fn execute(command: &mut Command) -> Value {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

fn fake_executable(directory: &Path, name: &str) -> std::path::PathBuf {
    let file = directory.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    // Deliberately not a valid program. Filesystem discovery must not execute it.
    fs::write(&file, b"fixture").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o700)).unwrap();
    }
    file
}

fn engine<'a>(report: &'a Value, name: &str) -> &'a Value {
    report["engines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == name)
        .unwrap()
}

fn route<'a>(report: &'a Value, backend: &str, target: &str) -> &'a Value {
    report["routes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["backend"] == backend && entry["to"] == target)
        .unwrap()
}

#[test]
fn filesystem_preflight_distinguishes_office_pdf_from_page_images() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().join("预检 路径");
    fs::create_dir(&root).unwrap();
    fake_executable(&root, "pdfinfo");
    let office = fake_executable(&root, "office");
    let deck = fake_executable(&root, "deckcraft-cli");
    let report = execute(
        cli()
            .args(["--from", "PPTX", "--poppler-bin"])
            .arg(&root)
            .arg("--soffice-exe")
            .arg(&office)
            .env("PATH", std::env::join_paths([&root]).unwrap()),
    );
    assert_eq!(report["dependency_evidence"], "filesystem_only");
    assert_eq!(report["input_admission"], "not_checked");
    assert_eq!(report["execution"], "not_attempted");
    assert_eq!(report["outputs"], json!([]));
    assert_eq!(report["poppler_bin"], json!(root));
    assert_eq!(engine(&report, "deckcraft")["path"], json!(deck));
    assert_eq!(
        engine(&report, "deckcraft")["version_status"],
        "not_requested"
    );
    assert_eq!(engine(&report, "deckcraft")["source"], "path");
    for name in ["libreoffice", "deckcraft"] {
        let pdf = route(&report, name, "pdf");
        assert_eq!(pdf["supported"], true);
        assert_eq!(pdf["dependencies_ready"], true);
        assert_eq!(pdf["required_engines"], json!([name, "pdfinfo"]));
        assert_eq!(pdf["page_selection"], false);
        let png = route(&report, name, "png");
        assert_eq!(png["supported"], true);
        assert_eq!(png["dependencies_ready"], false);
        assert_eq!(png["unready_engines"], json!(["pdftoppm"]));
        assert_eq!(png["page_selection"], true);
    }
}

#[test]
fn explicit_override_does_not_fall_back_to_environment_or_path() {
    let scratch = tempfile::tempdir().unwrap();
    let pandoc = fake_executable(scratch.path(), "pandoc");
    let path = std::env::join_paths([scratch.path()]).unwrap();
    let report = execute(
        cli()
            .args([
                "--from",
                "md",
                "--to",
                "docx",
                "--pandoc-exe",
                "relative-pandoc",
            ])
            .env("PATH", path)
            .env("FILEFORGE_PANDOC", &pandoc),
    );
    let pandoc = engine(&report, "pandoc");
    assert_eq!(pandoc["source"], "explicit");
    assert_eq!(pandoc["path_status"], "invalid_path");
    assert_eq!(pandoc["ready"], false);
    let route = route(&report, "pandoc", "docx");
    assert_eq!(route["supported"], true);
    assert_eq!(route["dependencies_ready"], false);
    assert_eq!(route["unready_engines"], json!(["pandoc"]));
}

#[test]
#[cfg(target_os = "linux")]
fn optional_x2t_reports_path_without_executing_a_version_probe() {
    let scratch = tempfile::tempdir().unwrap();
    let x2t = fake_executable(scratch.path(), "x2t");
    let report = execute(
        cli()
            .args([
                "--from",
                "xls",
                "--to",
                "xlsx",
                "--probe-versions",
                "--x2t-exe",
            ])
            .arg(&x2t),
    );
    let onlyoffice = engine(&report, "onlyoffice");
    assert_eq!(onlyoffice["source"], "explicit");
    assert_eq!(onlyoffice["version_status"], "not_supported");
    assert_eq!(
        route(&report, "onlyoffice", "xlsx")["dependencies_ready"],
        true
    );
}

#[test]
fn pdf_slice_requires_qpdf_and_pdfinfo_only() {
    let scratch = tempfile::tempdir().unwrap();
    fake_executable(scratch.path(), "pdfinfo");
    let qpdf = fake_executable(scratch.path(), "qpdf");
    let report = execute(
        cli()
            .args(["--from", "pdf", "--to", "pdf", "--poppler-bin"])
            .arg(scratch.path())
            .env("FILEFORGE_QPDF", &qpdf),
    );
    assert_eq!(engine(&report, "qpdf")["source"], "environment");
    assert_eq!(report["routes"].as_array().unwrap().len(), 1);
    let slice = route(&report, "qpdf", "pdf");
    assert_eq!(slice["command"], "pdf-slice");
    assert_eq!(slice["dependencies_ready"], true);
    assert_eq!(slice["required_engines"], json!(["qpdf", "pdfinfo"]));
    assert_eq!(slice["page_selection"], true);
}

#[test]
fn preflight_does_not_open_a_document_root() {
    let scratch = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .arg("--root")
        .arg(scratch.path().join("not-an-existing-root"))
        .args(["--json", "engine-preflight", "--from", "invented"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["input"], Value::Null);
    assert_eq!(report["routes"], json!([]));
}
