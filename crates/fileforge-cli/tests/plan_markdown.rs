#![cfg(any(unix, windows))]
use serde_json::{json, Value};
use std::{path::Path, process::Command};

fn run(root: &Path, command: &str, format: &str, cap: Option<&str>) -> (i32, Value) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_fileforge"));
    cmd.arg("--root").arg(root).arg("--json");
    if let Some(cap) = cap {
        cmd.args(["--max-bytes", cap]);
    }
    let output = cmd
        .args([command, "source.bin", "--format", format, "--to", "md"])
        .output()
        .unwrap();
    (
        output.status.code().unwrap(),
        serde_json::from_slice(&output.stdout).unwrap(),
    )
}

#[test]
fn explicit_delimited_markdown_plan_matches_convert_without_content_or_files() {
    for (format, source) in [
        ("csv", "private-cell-marker,雪\nshort"),
        ("tsv", "private-cell-marker\t雪\nshort"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("source.bin"), source).unwrap();
        let (status, planned) = run(dir.path(), "plan", format, None);
        let (converted_status, converted) = run(dir.path(), "convert", format, None);
        assert_eq!(status, 0);
        assert_eq!(status, converted_status);
        for key in [
            "status",
            "engine",
            "fidelity",
            "warnings",
            "losses",
            "diagnostics",
        ] {
            assert_eq!(planned[key], converted[key], "{key}");
        }
        assert_eq!(planned["requested_target"], "md");
        assert_eq!(planned["outputs"], json!([]));
        for key in [
            "conversion",
            "content",
            "markdown",
            "output_sha256",
            "publication",
        ] {
            assert!(planned.get(key).is_none(), "{key}");
        }
        assert!(!planned.to_string().contains("private-cell-marker"));
        let text = Command::new(env!("CARGO_BIN_EXE_fileforge"))
            .arg("--root")
            .arg(dir.path())
            .args(["plan", "source.bin", "--format", format, "--to", "md"])
            .output()
            .unwrap();
        assert!(text.status.success());
        assert!(!String::from_utf8_lossy(&text.stdout).contains("private-cell-marker"));
        assert!(
            String::from_utf8_lossy(&text.stdout).contains("Planning only; no output was written.")
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("source.bin")).unwrap(),
            source
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}

#[test]
fn default_policy_and_budgets_match_convert_and_emit_no_partial_content() {
    let dir = tempfile::tempdir().unwrap();
    for (source, cap, expected) in [
        ("private-cell-marker,=1+1\n", None, 3),
        ("private-cell-marker,normal\n", Some("1"), 4),
        ("private-cell-marker,\"unfinished", None, 2),
    ] {
        std::fs::write(dir.path().join("source.bin"), source).unwrap();
        let (status, planned) = run(dir.path(), "plan", "csv", cap);
        let (converted_status, converted) = run(dir.path(), "convert", "csv", cap);
        assert_eq!(status, expected);
        assert_eq!(status, converted_status);
        assert_eq!(planned["diagnostics"], converted["diagnostics"]);
        assert_eq!(planned["outputs"], json!([]));
        assert!(planned.get("conversion").is_none());
        assert!(!planned.to_string().contains("private-cell-marker"));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}

#[test]
fn markdown_rectangular_cell_budget_is_checked_by_plan() {
    let dir = tempfile::tempdir().unwrap();
    let row = vec!["ordinary"; 250].join(",") + "\n";
    std::fs::write(dir.path().join("source.bin"), row.repeat(401)).unwrap();
    let (status, planned) = run(dir.path(), "plan", "csv", None);
    let (converted_status, converted) = run(dir.path(), "convert", "csv", None);
    assert_eq!(status, 4);
    assert_eq!(status, converted_status);
    assert_eq!(planned["diagnostics"], converted["diagnostics"]);
    assert_eq!(planned["outputs"], json!([]));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn markdown_plan_requires_explicit_dialect_and_does_not_accept_preserve() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("source.bin"), "ordinary,table\n").unwrap();
    for (args, expected) in [
        (vec!["plan", "source.bin", "--to", "md"], 3),
        (
            vec![
                "plan",
                "source.bin",
                "--format",
                "csv",
                "--to",
                "md",
                "--value-policy",
                "preserve",
            ],
            2,
        ),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_fileforge"))
            .arg("--root")
            .arg(dir.path())
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(expected));
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn markdown_plan_retains_input_symlink_rejection() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("actual.csv"),
        "private-cell-marker,normal\n",
    )
    .unwrap();
    std::os::unix::fs::symlink("actual.csv", dir.path().join("source.bin")).unwrap();
    let (status, planned) = run(dir.path(), "plan", "csv", None);
    let (converted_status, converted) = run(dir.path(), "convert", "csv", None);
    assert_eq!(status, 4);
    assert_eq!(status, converted_status);
    assert_eq!(planned["diagnostics"], converted["diagnostics"]);
    assert_eq!(planned["outputs"], json!([]));
    assert!(!planned.to_string().contains("private-cell-marker"));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
}
