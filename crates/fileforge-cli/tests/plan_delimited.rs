#![cfg(any(unix, windows))]
use serde_json::{json, Value};
use std::{
    path::Path,
    process::{Command, Output},
};

fn run(root: &Path, command: &str, format: &str, target: &str, cap: Option<u64>) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_fileforge"));
    cmd.arg("--root").arg(root).arg("--json");
    if let Some(cap) = cap {
        cmd.args(["--max-bytes", &cap.to_string()]);
    }
    cmd.args([command, "source.bin", "--format", format, "--to", target])
        .output()
        .unwrap()
}
fn compare(root: &Path, format: &str, target: &str, cap: Option<u64>, code: i32) {
    let before = std::fs::read(root.join("source.bin")).unwrap();
    let a = run(root, "plan", format, target, cap);
    let b = run(root, "convert", format, target, cap);
    assert_eq!(a.status.code(), Some(code));
    assert_eq!(a.status.code(), b.status.code());
    let a: Value = serde_json::from_slice(&a.stdout).unwrap();
    let b: Value = serde_json::from_slice(&b.stdout).unwrap();
    for key in [
        "status",
        "exit_code",
        "engine",
        "fidelity",
        "warnings",
        "losses",
        "diagnostics",
        "input",
        "requested_target",
    ] {
        assert_eq!(a[key], b[key], "{key}");
    }
    assert_eq!(a["outputs"], json!([]));
    for key in [
        "conversion",
        "content",
        "table",
        "output_sha256",
        "publication",
    ] {
        assert!(a.get(key).is_none(), "{key}");
    }
    assert!(!a.to_string().contains("private-cell-marker"));
    assert_eq!(std::fs::read(root.join("source.bin")).unwrap(), before);
    assert_eq!(std::fs::read_dir(root).unwrap().count(), 1);
}
#[test]
fn four_routes_match_conversion_including_empty_ragged_and_unicode() {
    let dir = tempfile::tempdir().unwrap();
    for (fmt, separator) in [("csv", ','), ("tsv", '\t')] {
        for source in [
            String::new(),
            format!("\u{feff}private-cell-marker{separator}雪😀\r\nshort\n"),
            format!("\"quoted\"\"text\"{separator}\"embedded\nline\"\n{separator}\n"),
        ] {
            std::fs::write(dir.path().join("source.bin"), &source).unwrap();
            for target in ["csv", "tsv"] {
                compare(dir.path(), fmt, target, None, 0);
                let human = Command::new(env!("CARGO_BIN_EXE_fileforge"))
                    .arg("--root")
                    .arg(dir.path())
                    .args(["plan", "source.bin", "--format", fmt, "--to", target])
                    .output()
                    .unwrap();
                assert!(human.status.success());
                assert!(String::from_utf8_lossy(&human.stdout)
                    .contains("Planning only; no output was written."));
                assert!(!String::from_utf8_lossy(&human.stdout).contains("private-cell-marker"));
            }
        }
    }
}
#[test]
fn default_formula_rejection_and_input_errors_match_without_partial_content() {
    let dir = tempfile::tempdir().unwrap();
    for (fmt, sep) in [("csv", ','), ("tsv", '\t')] {
        for (source, code) in [
            (format!("private-cell-marker{sep}=1+1\n").into_bytes(), 3),
            (format!("private-cell-marker{sep}-12\n").into_bytes(), 3),
            (
                format!("private-cell-marker{sep}\"unfinished").into_bytes(),
                2,
            ),
            (vec![0xff], 3),
        ] {
            std::fs::write(dir.path().join("source.bin"), source).unwrap();
            for target in ["csv", "tsv"] {
                compare(dir.path(), fmt, target, None, code);
            }
        }
    }
}
#[test]
fn launch_and_parser_budgets_match_without_files() {
    let dir = tempfile::tempdir().unwrap();
    for (fmt, sep) in [("csv", ','), ("tsv", '\t')] {
        for (source, cap) in [
            ("private-cell-marker".into(), Some(1)),
            ("a".repeat(65537), None),
            ((vec!["a"; 257].join(&sep.to_string())), None),
            ("a\n".repeat(10001), None),
            ("a".repeat(4 * 1024 * 1024 + 1), None),
        ] {
            std::fs::write(dir.path().join("source.bin"), source).unwrap();
            for target in ["csv", "tsv"] {
                compare(dir.path(), fmt, target, cap, 4);
            }
        }
    }
}
#[test]
fn omitted_format_and_other_routes_remain_unsupported_and_options_stay_closed() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("source.bin"), "private-cell-marker").unwrap();
    for target in ["csv", "tsv"] {
        let out = Command::new(env!("CARGO_BIN_EXE_fileforge"))
            .arg("--root")
            .arg(dir.path())
            .args(["--json", "plan", "source.bin", "--to", target])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(3));
        let value: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(value["status"], "unsupported");
        assert_eq!(value["outputs"], json!([]));
        assert_eq!(
            run(dir.path(), "plan", "text", target, None).status.code(),
            Some(3)
        );
        for extra in [
            vec!["--value-policy", "preserve"],
            vec!["--output-root", ".", "--output", "out"],
        ] {
            let out = Command::new(env!("CARGO_BIN_EXE_fileforge"))
                .arg("--root")
                .arg(dir.path())
                .args(["plan", "source.bin", "--format", "csv", "--to", target])
                .args(extra)
                .output()
                .unwrap();
            assert_eq!(out.status.code(), Some(2));
        }
    }
    assert_eq!(
        run(dir.path(), "plan", "csv", "png", None).status.code(),
        Some(3)
    );
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn new_routes_preserve_symlink_rejection() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("actual"), "private-cell-marker").unwrap();
    std::os::unix::fs::symlink("actual", dir.path().join("source.bin")).unwrap();
    for format in ["csv", "tsv"] {
        for target in ["csv", "tsv"] {
            let out = run(dir.path(), "plan", format, target, None);
            assert_eq!(out.status.code(), Some(4));
            let value: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(value["outputs"], json!([]));
            assert!(value.get("conversion").is_none());
            assert!(!value.to_string().contains("private-cell-marker"));
        }
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
}
