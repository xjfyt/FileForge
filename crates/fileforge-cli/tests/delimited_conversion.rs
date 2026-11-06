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
fn convert(root: &Path, source: &str, target: &str, extra: &[&str]) -> Output {
    run(
        root,
        &[
            &["convert", "source", "--format", source, "--to", target][..],
            extra,
        ]
        .concat(),
    )
}

#[test]
fn csv_tsv_roundtrip_preserves_ragged_decoded_strings_not_source_spelling() {
    let dir = tempfile::tempdir().unwrap();
    let source = "\u{feff}name,note,\r\n雪,\"a,\"\"b\"\"\t\r\nc\"\n001\n\n";
    std::fs::write(dir.path().join("source"), source).unwrap();
    let expected =
        "\"name\"\t\"note\"\t\"\"\r\n\"雪\"\t\"a,\"\"b\"\"\t\r\nc\"\r\n\"001\"\r\n\"\"\r\n";
    let raw = convert(dir.path(), "csv", "tsv", &[]);
    assert!(
        raw.status.success(),
        "{}",
        String::from_utf8_lossy(&raw.stderr)
    );
    assert_eq!(raw.stdout, expected.as_bytes());
    assert!(String::from_utf8_lossy(&raw.stderr).contains("delimited_reencoding"));
    let out = convert(dir.path(), "csv", "tsv", &["--json"]);
    let r = json(&out);
    assert!(out.status.success());
    assert!(out.stderr.is_empty());
    assert_eq!(r["conversion"]["content"], expected);
    assert_eq!(r["conversion"]["row_count"], 4);
    assert_eq!(r["conversion"]["column_count"], 3);
    assert_eq!(r["conversion"]["record_ending"], "crlf");
    assert_eq!(
        r["output_sha256"],
        fileforge_core::sha256_bytes(expected.as_bytes())
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("source")).unwrap(),
        source
    );
    let original = json(&run(
        dir.path(),
        &["--json", "extract", "source", "--format", "csv"],
    ))["table"]["rows"]
        .clone();
    std::fs::write(dir.path().join("converted"), &raw.stdout).unwrap();
    let reparsed = json(&run(
        dir.path(),
        &["--json", "extract", "converted", "--format", "tsv"],
    ));
    assert_eq!(reparsed["table"]["rows"], original);
    let back = run(
        dir.path(),
        &["convert", "converted", "--format", "tsv", "--to", "csv"],
    );
    assert!(back.status.success());
    std::fs::write(dir.path().join("back"), &back.stdout).unwrap();
    assert_eq!(
        json(&run(
            dir.path(),
            &["--json", "extract", "back", "--format", "csv"]
        ))["table"]["rows"],
        original
    );
}

#[test]
fn empty_fields_empty_input_and_same_dialect_are_deterministic() {
    let dir = tempfile::tempdir().unwrap();
    for (input, expected) in [
        ("", ""),
        ("\u{feff}", ""),
        ("\n", "\"\"\r\n"),
        ("a,", "\"a\",\"\"\r\n"),
        ("\"\"", "\"\"\r\n"),
    ] {
        std::fs::write(dir.path().join("source"), input).unwrap();
        let out = convert(dir.path(), "csv", "csv", &[]);
        assert!(out.status.success());
        assert_eq!(out.stdout, expected.as_bytes());
    }
    std::fs::write(dir.path().join("source"), "a\t\n").unwrap();
    assert_eq!(
        convert(dir.path(), "tsv", "tsv", &[]).stdout,
        b"\"a\"\t\"\"\r\n"
    );
}

#[test]
fn formula_like_text_requires_explicit_preserve_even_negative_numbers() {
    let dir = tempfile::tempdir().unwrap();
    for input in [
        "safe,=1+1",
        "safe,-12",
        "safe,+1",
        "safe,\u{200e}=cmd",
        "safe,\"\tvalue\"",
        "safe,＝cmd",
    ] {
        std::fs::write(dir.path().join("source"), input).unwrap();
        let raw = convert(dir.path(), "csv", "tsv", &[]);
        assert_eq!(raw.status.code(), Some(3));
        assert!(raw.stdout.is_empty());
        let denied = json(&convert(dir.path(), "csv", "tsv", &["--json"]));
        assert!(denied["conversion"].is_null());
        assert!(denied["output_sha256"].is_null());
        assert_eq!(
            denied["diagnostics"][0]["code"],
            "delimited_formula_injection_risk"
        );
        let out = convert(
            dir.path(),
            "csv",
            "tsv",
            &["--json", "--value-policy", "preserve"],
        );
        assert!(out.status.success());
        let accepted = json(&out);
        assert_eq!(accepted["conversion"]["value_policy"], "preserve");
        assert!(accepted["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["code"] == "delimited_preserve_risk"));
        // HTML remains inert and does not adopt the new delimited-output policy.
        assert!(convert(dir.path(), "csv", "html", &[]).status.success());
    }
}

#[test]
fn malformed_encoding_and_all_input_budgets_fail_without_partial_output() {
    let dir = tempfile::tempdir().unwrap();
    let cases = vec![
        (b"safe\n\"unterminated".to_vec(), 2),
        (b"a\rb".to_vec(), 2),
        (b"a\0b".to_vec(), 2),
        (vec![0xff], 3),
        (vec![b'x'; 65_537], 4),
        (vec![b','; 256], 4),
        (vec![b'\n'; 10_001], 4),
        (vec![b'x'; 4 * 1024 * 1024 + 1], 4),
    ];
    for (input, code) in cases {
        std::fs::write(dir.path().join("source"), &input).unwrap();
        let out = convert(dir.path(), "csv", "tsv", &[]);
        assert_eq!(out.status.code(), Some(code));
        assert!(out.stdout.is_empty());
        let out = convert(dir.path(), "csv", "tsv", &["--json"]);
        let r = json(&out);
        assert_eq!(out.status.code(), Some(code));
        assert!(r["conversion"].is_null());
        assert!(r["output_sha256"].is_null());
        assert_eq!(std::fs::read(dir.path().join("source")).unwrap(), input);
    }
    std::fs::write(dir.path().join("source"), "a,b").unwrap();
    assert_eq!(
        convert(dir.path(), "csv", "tsv", &["--max-bytes", "2"])
            .status
            .code(),
        Some(4)
    );
}

#[test]
fn arguments_are_explicit_and_xlsx_options_do_not_apply() {
    let dir = tempfile::tempdir().unwrap();
    for args in [
        vec!["convert", "missing", "--to", "tsv"],
        vec!["convert", "missing", "--format", "csv"],
        vec![
            "convert", "missing", "--format", "csv", "--to", "tsv", "--sheet", "x",
        ],
        vec![
            "convert", "missing", "--format", "csv", "--to", "tsv", "--range", "A1",
        ],
        vec![
            "convert",
            "missing",
            "--format",
            "csv",
            "--to",
            "html",
            "--value-policy",
            "preserve",
        ],
        vec![
            "convert", "missing", "--format", "csv", "--to", "tsv", "--output", "file",
        ],
    ] {
        let out = run(dir.path(), &args);
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
    }
    let caps = json(&run(dir.path(), &["--json", "capabilities"]));
    assert!(caps["conversions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["same_dialect_normalization"] == true));
}

#[test]
fn verify_matches_exact_reencoding_and_same_policy_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("source"), "雪,001\nvalue,-12").unwrap();
    let out = convert(dir.path(), "csv", "tsv", &["--value-policy", "preserve"]);
    assert!(out.status.success());
    std::fs::write(dir.path().join("artifact"), &out.stdout).unwrap();
    let args = [
        "--json",
        "verify",
        "source",
        "--format",
        "csv",
        "--to",
        "tsv",
        "--against",
        "artifact",
    ];
    let denied = run(dir.path(), &args);
    assert_eq!(denied.status.code(), Some(3));
    assert!(json(&denied)["verification"].is_null());
    let args = [args.as_slice(), &["--value-policy", "preserve"]].concat();
    let yes = run(dir.path(), &args);
    assert!(yes.status.success());
    let r = json(&yes);
    assert_eq!(r["verification"]["matches"], true);
    assert!(r.get("conversion").is_none());
    assert!(!String::from_utf8_lossy(&yes.stdout).contains("value,-12"));
    let changed = [out.stdout.clone(), b"\n".to_vec()].concat();
    std::fs::write(dir.path().join("artifact"), &changed).unwrap();
    let no = run(dir.path(), &args);
    assert_eq!(no.status.code(), Some(6));
    assert_eq!(json(&no)["verification"]["matches"], false);
    assert_eq!(std::fs::read(dir.path().join("artifact")).unwrap(), changed);
    let same = run(
        dir.path(),
        &[
            "--json",
            "verify",
            "source",
            "--format",
            "csv",
            "--to",
            "tsv",
            "--against",
            "source",
        ],
    );
    assert_eq!(same.status.code(), Some(4));
    assert!(json(&same)["verification"].is_null());
}

#[test]
fn file_publication_uses_metadata_only_and_never_overwrites() {
    let dir = tempfile::tempdir().unwrap();
    #[cfg(target_os = "macos")]
    let root = std::fs::canonicalize(dir.path()).unwrap();
    #[cfg(not(target_os = "macos"))]
    let root = dir.path().to_path_buf();
    std::fs::write(root.join("source"), "PRIVATE_CELL,雪").unwrap();
    // Do not substitute a less safe publisher when this filesystem is unsupported.
    let args = [
        "--json",
        "--output-root",
        root.to_str().unwrap(),
        "--output",
        "artifact",
    ];
    let out = convert(&root, "csv", "tsv", &args);
    let r = json(&out);
    if r["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["code"] == "output_unsupported")
    {
        assert_ne!(
            std::env::var("FILEFORGE_REQUIRE_ATOMIC_OUTPUT").as_deref(),
            Ok("1")
        );
        assert!(!root.join("artifact").exists());
        eprintln!("SKIP native publication on unsupported filesystem");
        return;
    }
    assert_eq!(
        out.status.code(),
        Some(if cfg!(any(windows, target_os = "macos")) {
            1
        } else {
            0
        }),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert_eq!(r["publication"]["published"], true);
    assert_eq!(r["conversion"]["format"], "tsv");
    assert!(r["conversion"].get("content").is_none());
    assert!(!String::from_utf8_lossy(&out.stdout).contains("PRIVATE_CELL"));
    let expected = "\"PRIVATE_CELL\"\t\"雪\"\r\n".as_bytes().to_vec();
    assert_eq!(std::fs::read(root.join("artifact")).unwrap(), expected);
    assert_eq!(
        r["publication"]["sha256"],
        fileforge_core::sha256_bytes(&expected)
    );
    let collision = convert(&root, "csv", "tsv", &args);
    assert_eq!(collision.status.code(), Some(1));
    assert_eq!(json(&collision)["publication"]["published"], false);
    assert_eq!(std::fs::read(root.join("artifact")).unwrap(), expected);
    let same = convert(
        &root,
        "csv",
        "tsv",
        &[
            "--json",
            "--output-root",
            root.to_str().unwrap(),
            "--output",
            "source",
        ],
    );
    assert_eq!(same.status.code(), Some(1));
    assert_eq!(
        std::fs::read_to_string(root.join("source")).unwrap(),
        "PRIVATE_CELL,雪"
    );
}

#[cfg(unix)]
#[test]
fn confined_inputs_reject_symlinks_and_traversal() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("private"), "secret").unwrap();
    std::os::unix::fs::symlink(outside.path().join("private"), root.path().join("source")).unwrap();
    let out = convert(root.path(), "csv", "tsv", &[]);
    assert_eq!(out.status.code(), Some(4));
    assert!(out.stdout.is_empty());
    let out = run(
        root.path(),
        &["convert", "../private", "--format", "csv", "--to", "tsv"],
    );
    assert_eq!(out.status.code(), Some(4));
    assert!(out.stdout.is_empty());
}

#[test]
fn markdown_csv_tsv_ragged_unicode_verify_and_file_receipts() {
    let dir = tempfile::tempdir().unwrap();
    for (format, sep) in [("csv", ','), ("tsv", '\t')] {
        let source = format!(
            "\u{feff}\"雪😀|<script>[x](https://evil.invalid)&amp;`x`\r\n\t\"{sep}001\r\nx\n\n"
        );
        std::fs::write(dir.path().join("source"), source).unwrap();
        let raw = convert(dir.path(), format, "md", &[]);
        assert!(
            raw.status.success(),
            "{}",
            String::from_utf8_lossy(&raw.stderr)
        );
        let md = String::from_utf8(raw.stdout.clone()).unwrap();
        assert!(md.contains("雪😀&#124;&#60;script&#62;&#91;x&#93;&#40;https&#58;&#47;&#47;evil&#46;invalid&#41;&#38;amp&#59;&#96;x&#96;&#13;&#10;&#9; | 001 |"));
        assert!(md.contains("| x |  |\n|  |  |\n"));
        assert!(String::from_utf8_lossy(&raw.stderr).contains("lossy"));
        let structured = convert(dir.path(), format, "md", &["--json"]);
        let v = json(&structured);
        assert_eq!(v["conversion"]["content"], md);
        assert_eq!(v["conversion"]["row_widths"], serde_json::json!([2, 1, 1]));
        assert_eq!(v["conversion"]["padded_cell_count"], 2);
        assert_eq!(
            v["output_sha256"],
            fileforge_core::sha256_bytes(&raw.stdout)
        );
        std::fs::write(dir.path().join("artifact"), &raw.stdout).unwrap();
        let args = [
            "--json",
            "verify",
            "source",
            "--format",
            format,
            "--to",
            "md",
            "--against",
            "artifact",
        ];
        assert_eq!(run(dir.path(), &args).status.code(), Some(0));
        std::fs::write(dir.path().join("artifact"), format!("{md}x")).unwrap();
        assert_eq!(run(dir.path(), &args).status.code(), Some(6));
        // Resolve only trusted macOS fixture aliases, not Windows verbatim paths.
        #[cfg(target_os = "macos")]
        let root = std::fs::canonicalize(dir.path()).unwrap();
        #[cfg(not(target_os = "macos"))]
        let root = dir.path().to_path_buf();
        let output = format!("{format}.md");
        let extra = [
            "--json",
            "--output-root",
            root.to_str().unwrap(),
            "--output",
            output.as_str(),
        ];
        let published = convert(&root, format, "md", &extra);
        let p = json(&published);
        assert_eq!(p["conversion"]["row_widths"], serde_json::json!([2, 1, 1]));
        assert!(p["conversion"].get("content").is_none());
        let path = root.join(&output);
        if cfg!(any(target_os = "linux", target_os = "macos", windows)) {
            let synced = cfg!(target_os = "linux");
            let expected_exit = if synced { 0 } else { 1 };
            assert_eq!(
                published.status.code(),
                Some(expected_exit),
                "{published:?}"
            );
            assert!(published.stderr.is_empty());
            assert_eq!(p["exit_code"], expected_exit);
            assert_eq!(p["status"], if synced { "success" } else { "failed" });
            let receipt = &p["publication"];
            assert_eq!(receipt["published"], true);
            assert_eq!(
                receipt["state"],
                if synced {
                    "published"
                } else {
                    "published_not_durable"
                }
            );
            assert_eq!(
                receipt["backend"],
                if cfg!(windows) {
                    "windows_ntfs_atomic_no_replace"
                } else if cfg!(target_os = "macos") {
                    "macos_apfs_atomic_no_replace"
                } else {
                    "linux_atomic_no_replace"
                }
            );
            assert_eq!(
                receipt["durability"],
                if synced {
                    "sync_completed_not_a_persistence_guarantee"
                } else {
                    "unconfirmed"
                }
            );
            assert_eq!(receipt["file_sync_completed"], true);
            assert_eq!(receipt["directory_sync_completed"], synced);
            assert_eq!(receipt["overwrite"], false);
            let diagnostics = p["diagnostics"].as_array().unwrap();
            if synced {
                assert!(diagnostics.is_empty());
            } else {
                assert_eq!(diagnostics.len(), 1);
                assert_eq!(diagnostics[0]["code"], "output_published_not_durable");
            }
            assert_eq!(receipt["requested_destination"], path.to_str().unwrap());
            assert_eq!(p["outputs"], serde_json::json!([path.to_str().unwrap()]));
            let bytes = std::fs::read(&path).expect("published artifact must exist");
            assert_eq!(bytes, raw.stdout);
            assert_eq!(receipt["bytes_published"], bytes.len());
            assert_eq!(receipt["sha256"], fileforge_core::sha256_bytes(&bytes));
            let collision = convert(&root, format, "md", &extra);
            assert_eq!(collision.status.code(), Some(1), "{collision:?}");
            let collision = json(&collision);
            assert_eq!(collision["exit_code"], 1);
            assert_eq!(collision["status"], "failed");
            assert_eq!(collision["publication"]["state"], "not_published");
            assert_eq!(collision["publication"]["published"], false);
            assert_eq!(collision["publication"]["bytes_published"], 0);
            assert_eq!(collision["outputs"], serde_json::json!([]));
            let diagnostics = collision["diagnostics"].as_array().unwrap();
            assert_eq!(diagnostics.len(), 1);
            assert_eq!(diagnostics[0]["code"], "output_exists");
            assert_eq!(std::fs::read(&path).unwrap(), raw.stdout);
        } else {
            // Other Unix targets retain conversion coverage but cannot publish.
            assert_eq!(published.status.code(), Some(3), "{published:?}");
            assert!(published.stderr.is_empty());
            assert_eq!(p["exit_code"], 3);
            assert_eq!(p["status"], "failed");
            let receipt = &p["publication"];
            assert_eq!(receipt["state"], "not_published");
            assert_eq!(receipt["published"], false);
            assert_eq!(receipt["bytes_published"], 0);
            assert_eq!(receipt["durability"], "not_applicable");
            assert!(receipt["file_sync_completed"].is_null());
            assert!(receipt["directory_sync_completed"].is_null());
            assert!(receipt.get("sha256").is_none());
            assert_eq!(receipt["requested_destination"], path.to_str().unwrap());
            assert_eq!(p["outputs"], serde_json::json!([]));
            let diagnostics = p["diagnostics"].as_array().unwrap();
            assert_eq!(diagnostics.len(), 1);
            assert_eq!(diagnostics[0]["code"], "output_unsupported");
            assert_eq!(
                std::fs::symlink_metadata(&path).unwrap_err().kind(),
                std::io::ErrorKind::NotFound
            );
        }
    }
}
#[test]
fn markdown_delimited_empty_formula_policy_nul_and_invalid_options() {
    let dir = tempfile::tempdir().unwrap();
    for source in ["", "\u{feff}", "\n", ",\n"] {
        std::fs::write(dir.path().join("source"), source).unwrap();
        let out = convert(dir.path(), "csv", "md", &["--json"]);
        assert!(out.status.success());
        let v = json(&out);
        assert_eq!(
            v["conversion"]["row_count"],
            if source.is_empty() || source == "\u{feff}" {
                0
            } else {
                1
            }
        );
    }
    for source in ["-12", "=1+1", "\u{200b}@cmd"] {
        std::fs::write(dir.path().join("source"), source).unwrap();
        let out = convert(dir.path(), "csv", "md", &["--json"]);
        assert_eq!(out.status.code(), Some(3));
        assert!(json(&out)["conversion"].is_null());
        assert!(
            convert(dir.path(), "csv", "md", &["--value-policy", "preserve"])
                .status
                .success()
        );
    }
    for source in [b"a\0b".as_slice(), b"\"unclosed".as_slice(), &[0xff]] {
        std::fs::write(dir.path().join("source"), source).unwrap();
        let out = convert(dir.path(), "csv", "md", &[]);
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
    }
    for command in ["convert", "verify"] {
        for extra in [
            vec!["--sheet", "a"],
            vec!["--sheet-index", "1"],
            vec!["--range", "A1"],
            vec!["--slides", "1"],
            vec!["--all-sheets"],
        ] {
            let mut args = vec![command, "missing", "--format", "csv", "--to", "md"];
            args.extend(extra);
            if command == "verify" {
                args.extend(["--against", "missing2"]);
            }
            assert_eq!(run(dir.path(), &args).status.code(), Some(2));
        }
    }
}
#[test]
fn markdown_delimited_exact_rectangular_cell_budget_includes_padding() {
    let dir = tempfile::tempdir().unwrap();
    for (rows, cols, exit) in [(10_000, 10, 0), (9091, 11, 4)] {
        let source = format!("{}{}", ",".repeat(cols - 1), "\n".repeat(rows));
        std::fs::write(dir.path().join("source"), source).unwrap();
        let out = convert(dir.path(), "csv", "md", &["--json"]);
        assert_eq!(out.status.code(), Some(exit));
        let v = json(&out);
        if exit == 0 {
            assert_eq!(
                v["conversion"]["row_widths"].as_array().unwrap().len(),
                rows
            );
            assert_eq!(v["conversion"]["column_count"], cols);
        } else {
            assert!(v["conversion"].is_null());
        }
    }
}
#[test]
fn markdown_delimited_output_budget_and_huge_input_never_publish() {
    let dir = tempfile::tempdir().unwrap();
    for source in [
        vec!["&".repeat(60_000); 57].join("\n"),
        "x".repeat(4 * 1024 * 1024 + 1),
        "x".repeat(65_537),
    ] {
        std::fs::write(dir.path().join("source"), source).unwrap();
        let out = convert(dir.path(), "csv", "md", &[]);
        assert_eq!(out.status.code(), Some(4));
        assert!(out.stdout.is_empty());
        let out = convert(
            dir.path(),
            "csv",
            "md",
            &[
                "--json",
                "--output-root",
                dir.path().to_str().unwrap(),
                "--output",
                "bad.md",
            ],
        );
        assert_eq!(out.status.code(), Some(4));
        assert_eq!(json(&out)["publication"]["published"], false);
        assert!(!dir.path().join("bad.md").exists());
    }
}
