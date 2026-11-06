#![cfg(any(unix, windows))]
use serde_json::{json, Value};
use std::{path::Path, process::Command};

fn run(root: &Path, command: &str, target: &str, cap: Option<&str>) -> (i32, Value) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_fileforge"));
    cmd.arg("--root").arg(root).arg("--json");
    if let Some(cap) = cap {
        cmd.args(["--max-bytes", cap]);
    }
    let out = cmd
        .args([command, "source.bin", "--format", "text", "--to", target])
        .output()
        .unwrap();
    (
        out.status.code().unwrap(),
        serde_json::from_slice(&out.stdout).unwrap(),
    )
}

fn compare(root: &Path, target: &str, cap: Option<&str>, expected: i32) {
    let (status, planned) = run(root, "plan", target, cap);
    let (converted_status, converted) = run(root, "convert", target, cap);
    assert_eq!(status, expected);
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
    assert_eq!(planned["requested_target"], target);
    assert_eq!(planned["outputs"], json!([]));
    for key in [
        "conversion",
        "content",
        "document",
        "text",
        "html",
        "markdown",
        "output_sha256",
        "publication",
    ] {
        assert!(planned.get(key).is_none(), "{key}");
    }
    assert!(!planned.to_string().contains("private-text-marker"));
}

#[test]
fn text_planning_validates_real_html_and_markdown_without_emitting_content_or_files() {
    let dir = tempfile::tempdir().unwrap();
    for source in ["\u{feff}private-text-marker 雪\r\n<ordinary>\t```\n", ""] {
        std::fs::write(dir.path().join("source.bin"), source).unwrap();
        for target in ["html", "md"] {
            compare(dir.path(), target, None, 0);
            let out = Command::new(env!("CARGO_BIN_EXE_fileforge"))
                .arg("--root")
                .arg(dir.path())
                .args(["plan", "source.bin", "--format", "text", "--to", target])
                .output()
                .unwrap();
            assert!(out.status.success());
            assert!(String::from_utf8_lossy(&out.stdout)
                .contains("Planning only; no output was written."));
            for bytes in [&out.stdout, &out.stderr] {
                assert!(!String::from_utf8_lossy(bytes).contains("private-text-marker"));
            }
        }
        assert_eq!(
            std::fs::read_to_string(dir.path().join("source.bin")).unwrap(),
            source
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}

#[test]
fn text_plan_preserves_utf8_controls_and_input_budget_failures() {
    let dir = tempfile::tempdir().unwrap();
    for (source, cap, expected) in [
        (b"private-text-marker\xff".as_slice(), None, 3),
        (b"private-text-marker\0", None, 3),
        (b"private-text-marker", Some("1"), 4),
    ] {
        std::fs::write(dir.path().join("source.bin"), source).unwrap();
        for target in ["html", "md"] {
            compare(dir.path(), target, cap, expected);
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        assert_eq!(
            std::fs::read(dir.path().join("source.bin")).unwrap(),
            source
        );
    }
}

#[test]
fn text_plan_checks_generated_html_budget() {
    let dir = tempfile::tempdir().unwrap();
    // Ordinary text expands to &amp; in HTML beyond its 16 MiB output limit,
    // while remaining below the existing 4 MiB source limit.
    std::fs::write(dir.path().join("source.bin"), "&".repeat(3_400_000)).unwrap();
    compare(dir.path(), "html", None, 4);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn text_plan_does_not_infer_format_or_enable_other_routes_or_output_options() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("source.bin"), "ordinary text").unwrap();
    for (args, expected) in [
        (vec!["plan", "source.bin", "--to", "html"], 3),
        (
            vec!["plan", "source.bin", "--format", "text", "--to", "csv"],
            3,
        ),
        (
            vec![
                "plan",
                "source.bin",
                "--format",
                "text",
                "--to",
                "md",
                "--output",
                "out.md",
            ],
            2,
        ),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_fileforge"))
            .arg("--root")
            .arg(dir.path())
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(expected));
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn text_plan_preserves_symlink_rejection() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("actual.txt"), "private-text-marker").unwrap();
    std::os::unix::fs::symlink("actual.txt", dir.path().join("source.bin")).unwrap();
    for target in ["html", "md"] {
        compare(dir.path(), target, None, 4);
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
}
