#![cfg(any(unix, windows))]
use std::{
    path::Path,
    process::{Command, Output},
};
fn run(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .arg("--root")
        .arg(root)
        .args(args)
        .output()
        .unwrap()
}
fn json(out: &Output) -> serde_json::Value {
    serde_json::from_slice(&out.stdout).unwrap()
}
fn source_bytes(
    root: &Path,
    source: &str,
    format: fileforge_core::delimited::Delimiter,
) -> Vec<u8> {
    let policy = fileforge_core::Policy::new(root, 32 * 1024 * 1024).unwrap();
    let result = fileforge_core::delimited_xlsx::convert(&policy, Path::new(source), format);
    assert_eq!(
        result.report.exit_code, 0,
        "{:?}",
        result.report.diagnostics
    );
    result.bytes.unwrap()
}
#[test]
fn file_only_and_strict_option_contract() {
    let dir = tempfile::tempdir().unwrap();
    for extra in [
        vec![],
        vec!["--value-policy", "preserve"],
        vec!["--sheet", "Sheet1"],
        vec!["--sheet-index", "1"],
        vec!["--range", "A1"],
        vec!["--all-sheets"],
        vec!["--slides", "1"],
    ] {
        let mut args = vec!["convert", "missing", "--format", "csv", "--to", "xlsx"];
        args.extend(extra);
        let out = run(dir.path(), &args);
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
    }
    for format in ["text", "docx", "pptx", "xlsx"] {
        let out = run(
            dir.path(),
            &[
                "--json",
                "verify",
                "missing",
                "--format",
                format,
                "--to",
                "xlsx",
                "--against",
                "other",
            ],
        );
        assert_eq!(out.status.code(), Some(2));
        assert_eq!(json(&out)["diagnostics"][0]["code"], "invalid_arguments");
    }
    let caps = json(&run(dir.path(), &["--json", "capabilities"]));
    assert_eq!(caps["delimited_xlsx"]["cell_type"], "inlineStr");
    assert_eq!(caps["delimited_xlsx"]["binary_stdout"], false);
    let formats = json(&run(dir.path(), &["--json", "formats"]));
    assert_eq!(
        formats["delimited_conversion_output"],
        serde_json::json!(["csv", "tsv", "html", "md", "xlsx"])
    );
    assert!(caps["conversions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["to"] == serde_json::json!(["xlsx"]) && c["destination"] == "file_only"));
}
#[test]
fn exact_binary_verify_and_typed_text_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("input"),"\u{feff}\"=HYPERLINK(\"\"https://evil.invalid\"\")\",001,-12,,雪😀,\"\r\n\t\",_x0041_\r\nragged\r\n\r\n").unwrap();
    let bytes = source_bytes(
        dir.path(),
        "input",
        fileforge_core::delimited::Delimiter::Csv,
    );
    assert!(bytes.starts_with(b"PK\x03\x04"));
    assert!(!bytes.windows(3).any(|w| w == b"<f>"));
    std::fs::write(dir.path().join("expected.xlsx"), &bytes).unwrap();
    let args = [
        "--json",
        "verify",
        "input",
        "--format",
        "csv",
        "--to",
        "xlsx",
        "--against",
        "expected.xlsx",
    ];
    let matched = run(dir.path(), &args);
    assert!(matched.status.success());
    assert_eq!(json(&matched)["verification"]["matches"], true);
    let read = json(&run(
        dir.path(),
        &["--json", "extract", "expected.xlsx", "--format", "xlsx"],
    ));
    assert_eq!(read["exit_code"], 0);
    let cells = read["workbook"]["sheets"][0]["cells"].as_array().unwrap();
    assert_eq!(cells.len(), 9);
    for c in cells {
        assert!(c.get("formula").is_none_or(serde_json::Value::is_null));
    }
    let mut changed = bytes;
    changed.push(0);
    std::fs::write(dir.path().join("expected.xlsx"), changed).unwrap();
    assert_eq!(run(dir.path(), &args).status.code(), Some(6));
    let same = run(
        dir.path(),
        &[
            "--json",
            "verify",
            "input",
            "--format",
            "csv",
            "--to",
            "xlsx",
            "--against",
            "input",
        ],
    );
    assert_eq!(same.status.code(), Some(4));
}
#[test]
fn publication_metadata_no_binary_stdout_and_no_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    // macOS temporary paths can contain /var -> /private/var symlink components.
    // Supply the actual directory, preserving the publisher's no-symlink policy.
    #[cfg(target_os = "macos")]
    let output_root = std::fs::canonicalize(dir.path()).unwrap();
    // Windows canonicalization produces verbatim paths, which are intentionally rejected.
    #[cfg(not(target_os = "macos"))]
    let output_root = dir.path().to_path_buf();
    std::fs::write(dir.path().join("input"), "=1+1\t001\t\n-12\n").unwrap();
    let args = [
        "--json",
        "convert",
        "input",
        "--format",
        "tsv",
        "--to",
        "xlsx",
        "--output-root",
        output_root.to_str().unwrap(),
        "--output",
        "out.xlsx",
    ];
    let out = run(dir.path(), &args);
    let v = json(&out);
    assert_eq!(v["conversion"]["row_widths"], serde_json::json!([3, 1]));
    assert_eq!(v["conversion"]["formulas_generated"], false);
    assert_eq!(v["conversion"]["current_reader_roundtrip_checked"], true);
    assert!(v["conversion"].get("bytes").is_none());
    assert!(v["conversion"].get("content").is_none());
    if v["publication"]["published"] != true {
        assert_eq!(
            v["diagnostics"].as_array().unwrap().last().unwrap()["code"],
            "output_unsupported"
        );
        assert!(!dir.path().join("out.xlsx").exists());
        assert!(std::env::var_os("FILEFORGE_REQUIRE_ATOMIC_OUTPUT").is_none());
        return;
    }
    let unconfirmed_durability = cfg!(any(target_os = "macos", windows));
    assert_eq!(
        out.status.code(),
        Some(if unconfirmed_durability { 1 } else { 0 })
    );
    assert_eq!(
        v["publication"]["state"],
        if unconfirmed_durability {
            "published_not_durable"
        } else {
            "published"
        }
    );
    let bytes = std::fs::read(dir.path().join("out.xlsx")).unwrap();
    assert_eq!(
        bytes,
        source_bytes(
            dir.path(),
            "input",
            fileforge_core::delimited::Delimiter::Tsv
        )
    );
    assert_eq!(
        v["publication"]["sha256"],
        fileforge_core::sha256_bytes(&bytes)
    );
    let collision = run(dir.path(), &args);
    assert_eq!(collision.status.code(), Some(1));
    let again = json(&collision);
    assert_eq!(again["publication"]["published"], false);
    assert_eq!(std::fs::read(dir.path().join("out.xlsx")).unwrap(), bytes);
}
#[test]
fn invalid_input_and_xml_expansion_never_publish() {
    let dir = tempfile::tempdir().unwrap();
    #[cfg(target_os = "macos")]
    let output_root = std::fs::canonicalize(dir.path()).unwrap();
    #[cfg(not(target_os = "macos"))]
    let output_root = dir.path().to_path_buf();
    let args = [
        "--json",
        "convert",
        "input",
        "--format",
        "csv",
        "--to",
        "xlsx",
        "--output-root",
        output_root.to_str().unwrap(),
        "--output",
        "out.xlsx",
    ];
    // Per-cell units, XML expansion (all fields within source cap), late invalid UTF-8,
    // NUL and XML-invalid controls. Entire conversion fails before output access.
    let expansion = ("\"".to_owned() + &"&".repeat(30000) + "\"\n").repeat(60);
    let mut late = b"okay\n".to_vec();
    late.push(0xff);
    for input in [
        vec![0],
        vec![1],
        vec![11],
        "\u{ffff}".as_bytes().to_vec(),
        "a".repeat(32768).into_bytes(),
        expansion.into_bytes(),
        late,
        vec![b'a'; 4 * 1024 * 1024 + 1],
        // Writer admits these 50000 empty fields, reader's XML retention cap does not.
        (",".repeat(99) + "\n").repeat(500).into_bytes(),
    ] {
        std::fs::write(dir.path().join("input"), input).unwrap();
        let out = run(dir.path(), &args);
        assert!(!out.status.success());
        let v = json(&out);
        assert_eq!(v["publication"]["published"], false);
        assert!(v["conversion"].is_null());
        assert!(!dir.path().join("out.xlsx").exists());
    }
    for input in ["", "\u{feff}", "\n", "\"\"\n", ",\n", "\"\r\n\"\n"] {
        std::fs::write(dir.path().join("input"), input).unwrap();
        let b = source_bytes(
            dir.path(),
            "input",
            fileforge_core::delimited::Delimiter::Csv,
        );
        assert!(b.starts_with(b"PK"));
    }
}
