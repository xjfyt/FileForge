use std::process::{Command, Output};
fn run(root: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .arg("--root")
        .arg(root)
        .args(args)
        .output()
        .unwrap()
}
#[cfg(any(unix, windows))]
#[test]
fn html_is_complete_escaped_and_input_is_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let source = "\u{feff}<script>alert(1)</script>,=1+1\n\"雪\r\n\u{80}\",001,  space  \nlast";
    std::fs::write(dir.path().join("x.bin"), source).unwrap();
    let result = run(
        dir.path(),
        &["convert", "x.bin", "--format", "csv", "--to", "html"],
    );
    assert!(result.status.success());
    let digest = fileforge_core::sha256_bytes(&result.stdout);
    assert_eq!(
        String::from_utf8_lossy(&result.stderr),
        format!("Output SHA-256: {digest}\n")
    );
    let html = String::from_utf8(result.stdout).unwrap();
    assert!(html.starts_with("<!doctype html>\n"));
    assert!(html.ends_with("</html>\n"));
    assert!(html.contains("<td>&lt;script&gt;alert(1)&lt;/script&gt;</td><td>=1+1</td>"));
    assert!(html.contains("<td>雪&#13;\n\u{80}</td><td>001</td><td>  space  </td>"));
    assert!(html.contains("<tr><td>last</td></tr>"));
    assert!(!html.contains("<script>"));
    assert!(!html.contains("<th>"));
    assert_eq!(
        std::fs::read_to_string(dir.path().join("x.bin")).unwrap(),
        source
    );
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    let result = run(
        dir.path(),
        &[
            "--json", "convert", "x.bin", "--format", "csv", "--to", "html",
        ],
    );
    let json: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(json["html"], html);
    assert_eq!(json["output_sha256"], digest);
    assert_eq!(json["outputs"], serde_json::json!([]));
}
#[cfg(any(unix, windows))]
#[test]
fn errors_emit_no_partial_html_and_planning_validates() {
    let dir = tempfile::tempdir().unwrap();
    for (bytes, code) in [(b"ok\n\"bad".as_slice(), 2), (b"\xff", 3)] {
        std::fs::write(dir.path().join("x"), bytes).unwrap();
        let result = run(
            dir.path(),
            &["convert", "x", "--format", "tsv", "--to", "html"],
        );
        assert_eq!(result.status.code(), Some(code));
        assert!(result.stdout.is_empty());
        assert!(!result.stderr.is_empty());
        let result = run(
            dir.path(),
            &["--json", "convert", "x", "--format", "tsv", "--to", "html"],
        );
        let json: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert!(json["html"].is_null());
        assert!(json.get("output_sha256").is_none());
    }
    std::fs::write(dir.path().join("x"), "a\tb\nlast").unwrap();
    let result = run(
        dir.path(),
        &["--json", "plan", "x", "--format", "tsv", "--to", "html"],
    );
    assert!(result.status.success());
    let json: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert!(json.get("html").is_none());
    assert_eq!(json["outputs"], serde_json::json!([]));
    assert_eq!(
        run(dir.path(), &["plan", "x", "--to", "html"])
            .status
            .code(),
        Some(3)
    );
    assert_eq!(
        run(
            dir.path(),
            &[
                "--max-bytes",
                "1",
                "convert",
                "x",
                "--format",
                "tsv",
                "--to",
                "html"
            ]
        )
        .status
        .code(),
        Some(4)
    );
}
#[cfg(any(unix, windows))]
#[test]
fn expanded_html_budget_and_path_escape_fail_before_stdout() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("x"),
        format!("{}\n", "&".repeat(60_000)).repeat(60),
    )
    .unwrap();
    for input in ["x", "../x"] {
        let result = run(
            dir.path(),
            &["convert", input, "--format", "csv", "--to", "html"],
        );
        assert_eq!(result.status.code(), Some(4));
        assert!(result.stdout.is_empty());
    }
}
#[cfg(unix)]
#[test]
fn symlink_rejected_before_stdout() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("x"), "a,b").unwrap();
    std::os::unix::fs::symlink("x", dir.path().join("link")).unwrap();
    let result = run(
        dir.path(),
        &["convert", "link", "--format", "csv", "--to", "html"],
    );
    assert_eq!(result.status.code(), Some(4));
    assert!(result.stdout.is_empty());
}

#[cfg(target_os = "linux")]
#[test]
fn failed_raw_stdout_write_never_reports_a_digest() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("x"), "雪,a\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .arg("--root")
        .arg(dir.path())
        .args(["convert", "x", "--format", "csv", "--to", "html"])
        .stdout(
            std::fs::OpenOptions::new()
                .write(true)
                .open("/dev/full")
                .unwrap(),
        )
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(!String::from_utf8_lossy(&output.stderr).contains("SHA-256"));
}
