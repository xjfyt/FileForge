#![cfg(any(unix, windows))]

use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn run(root: &Path, args: &[&str]) -> (Output, Value) {
    let output = Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .arg("--root")
        .arg(root)
        .arg("--json")
        .args(args)
        .output()
        .unwrap();
    let report = serde_json::from_slice(&output.stdout).unwrap();
    (output, report)
}

#[test]
fn document_batch_preserves_input_order_and_per_file_results() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("first.txt"), "first\n").unwrap();
    fs::write(root.path().join("second.txt"), "第二份\n").unwrap();
    let (output, report) = run(
        root.path(),
        &[
            "batch-document",
            "second.txt",
            "absent.txt",
            "first.txt",
            "second.txt",
            "--jobs",
            "3",
        ],
    );
    assert_eq!(output.status.code(), Some(5));
    assert_eq!(report["status"], "partial");
    assert_eq!(report["jobs"], 3);
    let reports = report["reports"].as_array().unwrap();
    assert_eq!(reports.len(), 4);
    for (index, item) in reports.iter().enumerate() {
        assert_eq!(item["index"], index);
    }
    assert_eq!(reports[0]["report"]["text"], "第二份\n");
    assert_eq!(reports[0]["report"]["sections"], json!([]));
    assert_eq!(reports[1]["report"]["exit_code"], 1);
    assert_eq!(reports[1]["report"]["input"]["path"], "absent.txt");
    assert_eq!(reports[2]["report"]["text"], "first\n");
    assert_eq!(reports[3]["report"]["text"], "第二份\n");
}

#[test]
fn report_limit_applies_per_document() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("large.txt"), "z".repeat(6000)).unwrap();
    fs::write(root.path().join("small.rtf"), "{\\rtf1\\ansi small}").unwrap();
    let (output, report) = run(
        root.path(),
        &[
            "batch-document",
            "large.txt",
            "small.rtf",
            "--max-report-bytes",
            "4096",
            "--include-sections",
        ],
    );
    assert_eq!(output.status.code(), Some(5));
    assert_eq!(report["reports"][0]["report"]["exit_code"], 4);
    assert_eq!(
        report["reports"][0]["report"]["diagnostics"][0]["code"],
        "batch_document_report_limit"
    );
    assert!(report["reports"][0]["report"].get("text").is_none());
    assert_eq!(report["reports"][1]["report"]["text"], "small");
    assert!(!report["reports"][1]["report"]["sections"]
        .as_array()
        .unwrap()
        .is_empty());
    let (output, _) = run(
        root.path(),
        &["batch-document", "large.txt", "--max-report-bytes", "4096"],
    );
    assert_eq!(output.status.code(), Some(4));
}
