use std::process::{Command, Output};
fn run(root: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .arg("--root")
        .arg(root)
        .args(args)
        .output()
        .unwrap()
}
fn json(output: &Output) -> serde_json::Value {
    serde_json::from_slice(&output.stdout).unwrap()
}
#[cfg(any(unix, windows))]
#[test]
fn extract_complete_table_and_preserve_input() {
    let dir = tempfile::tempdir().unwrap();
    let content = b"name,note\r\nAlice,\"hello,\"\"world\"\"\nnext\"\r\nragged";
    let path = dir.path().join("not-a-csv.bin");
    std::fs::write(&path, content).unwrap();
    let output = run(
        dir.path(),
        &["--json", "extract", "not-a-csv.bin", "--format", "csv"],
    );
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let r = json(&output);
    assert_eq!(
        r["table"]["rows"],
        serde_json::json!([
            ["name", "note"],
            ["Alice", "hello,\"world\"\nnext"],
            ["ragged"]
        ])
    );
    assert_eq!(r["table"]["row_count"], 3);
    assert_eq!(r["table"]["column_count"], 2);
    assert_eq!(r["outputs"], serde_json::json!([]));
    assert_eq!(r["input"]["bytes_probed"], content.len());
    assert_eq!(std::fs::read(path).unwrap(), content);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}
#[cfg(any(unix, windows))]
#[test]
fn errors_are_json_without_partial_table() {
    let dir = tempfile::tempdir().unwrap();
    for (bytes, expected) in [(b"a\n\"bad".as_slice(), 2), (b"\xff", 3), (b"\0", 2)] {
        std::fs::write(dir.path().join("x"), bytes).unwrap();
        let output = run(dir.path(), &["--json", "extract", "x", "--format", "csv"]);
        assert_eq!(output.status.code(), Some(expected));
        assert!(output.stderr.is_empty());
        assert!(json(&output)["table"].is_null());
    }
    // `--to` is only meaningful for the formats that can render it; a PDF
    // without `--to` is a normal stored-text extraction, not an argument error.
    for args in [
        vec!["--json", "extract", "x"],
        vec!["--json", "extract", "x", "--format", "csv", "--to", "text"],
    ] {
        assert_eq!(json(&run(dir.path(), &args))["exit_code"], 2);
    }
    assert_eq!(
        json(&run(
            dir.path(),
            &["--json", "extract", "../x", "--format", "csv"]
        ))["exit_code"],
        4
    );
}
#[cfg(any(unix, windows))]
#[test]
fn explicit_dialect_and_safe_text_stdout() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("x.csv"), b"a\tb\n\x1b\t2").unwrap();
    let output = run(
        dir.path(),
        &["--json", "extract", "x.csv", "--format", "tsv"],
    );
    assert_eq!(json(&output)["table"]["column_count"], 2);
    let output = run(
        dir.path(),
        &["--json", "extract", "x.csv", "--format", "csv"],
    );
    assert_eq!(json(&output)["table"]["column_count"], 1);
    let output = run(dir.path(), &["extract", "x.csv", "--format", "tsv"]);
    assert!(output.status.success());
    assert!(!output.stdout.contains(&0x1b));
    assert!(String::from_utf8(output.stdout)
        .unwrap()
        .contains("\\u001b"));
}

#[cfg(any(unix, windows))]
#[test]
fn csv_cli_accepts_an_explicit_windows_encoding_and_separator() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("table.csv"),
        b"kind;value\r\n\xd6\xd0\xce\xc4;\"a;b\"",
    )
    .unwrap();
    let output = run(
        dir.path(),
        &[
            "--json",
            "extract",
            "table.csv",
            "--format",
            "csv",
            "--encoding",
            "gbk",
            "--delimiter",
            "semicolon",
        ],
    );
    assert!(output.status.success());
    let report = json(&output);
    assert_eq!(
        report["table"]["rows"],
        serde_json::json!([["kind", "value"], ["中文", "a;b"]])
    );
    assert_eq!(report["table"]["encoding"], "gbk");
    assert_eq!(report["table"]["delimiter"], "semicolon");
    let wrong_route = run(
        dir.path(),
        &[
            "--json",
            "extract",
            "missing.pdf",
            "--format",
            "pdf",
            "--encoding",
            "gbk",
        ],
    );
    assert_eq!(wrong_route.status.code(), Some(2));
    assert_eq!(
        json(&wrong_route)["diagnostics"][0]["code"],
        "invalid_arguments"
    );
}
#[cfg(any(unix, windows))]
#[test]
fn serialized_output_budget_is_all_or_error() {
    let dir = tempfile::tempdir().unwrap();
    let row = format!("{}\n", "\u{1b}".repeat(60_000));
    std::fs::write(dir.path().join("x"), row.repeat(50)).unwrap();
    let output = run(dir.path(), &["--json", "extract", "x", "--format", "csv"]);
    assert_eq!(output.status.code(), Some(4));
    assert_eq!(json(&output)["diagnostics"][0]["code"], "security_rejected");
    assert!(output.stdout.len() < 2048);
}
#[cfg(unix)]
#[test]
fn extraction_rejects_symlink_and_fifo() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("x"), b"a,b").unwrap();
    std::os::unix::fs::symlink("x", dir.path().join("link")).unwrap();
    let output = run(
        dir.path(),
        &["--json", "extract", "link", "--format", "csv"],
    );
    assert_eq!(output.status.code(), Some(4));
    use std::os::unix::ffi::OsStrExt;
    let fifo = std::ffi::CString::new(dir.path().join("fifo").as_os_str().as_bytes()).unwrap();
    // SAFETY: fifo is a valid NUL-terminated path.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let output = run(
        dir.path(),
        &["--json", "extract", "fifo", "--format", "csv"],
    );
    assert_eq!(output.status.code(), Some(4));
}
