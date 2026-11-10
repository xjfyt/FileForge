use std::process::{Command, Output};
fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .args(args)
        .output()
        .unwrap()
}
fn json(output: &Output) -> serde_json::Value {
    serde_json::from_slice(&output.stdout).unwrap()
}
#[test]
fn help_and_version() {
    assert!(run(&["--help"]).status.success());
    let version = run(&["--version"]);
    assert!(version.status.success());
    assert!(version.stderr.is_empty());
    assert_eq!(
        String::from_utf8(version.stdout).unwrap().trim(),
        format!("fileforge {}", env!("CARGO_PKG_VERSION"))
    );
}
#[test]
fn truthful_capabilities() {
    let result = run(&["--json", "capabilities"]);
    assert!(result.status.success());
    assert!(result.stderr.is_empty());
    assert_eq!(json(&result)["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(
        json(&result)["schema_version"],
        fileforge_core::SCHEMA_VERSION
    );
    assert_eq!(json(&result)["conversions"][0]["to"], "html");
    assert_eq!(
        json(&result)["inspection_available"],
        cfg!(any(unix, windows))
    );
    assert_eq!(
        json(&result)["security"]["descriptor_relative_no_follow"],
        cfg!(unix)
    );
    assert_eq!(
        json(&result)["security"]["handle_relative_no_follow"],
        cfg!(windows)
    );
    let formats = json(&run(&["formats", "--json"]));
    assert_eq!(formats["schema_version"], fileforge_core::SCHEMA_VERSION);
    assert_eq!(
        formats["conversion_output"],
        serde_json::json!(["csv", "tsv", "html", "md", "xlsx"])
    );
    assert_eq!(formats["validation"], serde_json::json!([]));
    assert_eq!(
        formats["detection_method"],
        "prefix_and_bounded_zip_metadata"
    );
    assert_eq!(
        formats["family_candidates"],
        serde_json::json!(["ooxml_word", "ooxml_spreadsheet", "ooxml_presentation"])
    );
    for family in formats["family_candidates"].as_array().unwrap() {
        assert!(formats["detection"].as_array().unwrap().contains(family));
    }
    let capabilities = json(&result);
    assert!(capabilities["features"]
        .as_array()
        .unwrap()
        .contains(&serde_json::json!("bounded_zip_metadata_detection")));
    assert_eq!(capabilities["security"]["prefix_probe_bytes"], 8192);
    assert_eq!(
        capabilities["security"]["zip_max_read_bytes"],
        4 * 1024 * 1024
    );
    assert_eq!(
        capabilities["security"]["zip_max_directory_bytes"],
        1024 * 1024
    );
    assert_eq!(capabilities["security"]["zip_max_entries"], 4096);
    assert_eq!(
        capabilities["security"]["zip_max_declared_expanded_bytes"],
        256 * 1024 * 1024
    );
    assert_eq!(
        capabilities["security"]["zip_max_declared_entry_ratio"],
        1000
    );
}
#[test]
fn rendering_is_an_explicit_route_separate_from_conversion() {
    let caps = json(&run(&["--json", "capabilities"]));
    for key in [
        "available",
        "document_to_image",
        "document_to_pdf",
        "pdf_to_image",
        "page_rasterization",
    ] {
        assert_eq!(caps["rendering"][key], cfg!(any(unix, windows)), "{key}");
    }
    assert_eq!(caps["rendering"]["command"], "render");
    assert_eq!(caps["rendering"]["required_flag"], "--trusted-input");
    assert_eq!(caps["rendering"]["backends"].as_array().unwrap().len(), 4);
    for key in [
        "office_visual_fidelity",
        "html_conversion_is_rendering",
        "text_extraction_is_rendering",
        "extract_image_is_rendering",
        "sandboxed",
        "automatic_fallback",
    ] {
        assert_eq!(caps["rendering"][key], false, "{key}");
    }
    assert_eq!(
        caps["conversion_targets"]["closed_enum"],
        serde_json::json!(["xlsx", "html", "md", "csv", "tsv"])
    );
    let examples = caps["conversion_targets"]["unsupported_examples"]
        .as_array()
        .expect("unsupported_examples array");
    for t in ["png", "pdf", "jpeg", "webp"] {
        assert!(examples.contains(&serde_json::json!(t)), "{t}");
    }
    // Clap rejects an image target before any input file is opened.
    let rejected = json(&run(&[
        "--json",
        "convert",
        "--format",
        "docx",
        "--to",
        "png",
        "missing.docx",
    ]));
    assert_eq!(rejected["diagnostics"][0]["code"], "invalid_arguments");
    assert_eq!(rejected["exit_code"], 2);
    let formats = json(&run(&["--json", "formats"]));
    let outputs = formats["conversion_output"].as_array().unwrap();
    for t in ["png", "pdf", "jpeg", "webp"] {
        assert!(!outputs.contains(&serde_json::json!(t)), "{t}");
    }
}

#[test]
fn render_requires_trusted_input_before_starting_an_engine() {
    let output = run(&[
        "--json",
        "render",
        "missing.pdf",
        "--backend",
        "poppler",
        "--poppler-bin",
        "missing",
        "--output-dir",
        ".",
    ]);
    assert_eq!(output.status.code(), Some(2));
    let result = json(&output);
    assert_eq!(result["diagnostics"][0]["code"], "invalid_arguments");
    assert!(result["diagnostics"][0]["message"]
        .as_str()
        .unwrap()
        .contains("--trusted-input"));
    assert_eq!(result["outputs"], serde_json::json!([]));
}
#[test]
fn arguments_are_json_and_exit_two() {
    for args in [
        vec!["--json", "nonsense"],
        vec!["--json", "inspect"],
        vec!["batch", "a", "--jobs", "0", "--json"],
        vec!["--json", "inspect", "a", "--max-bytes", "0"],
    ] {
        let result = run(&args);
        assert_eq!(result.status.code(), Some(2));
        assert_eq!(json(&result)["exit_code"], 2);
        assert!(result.stderr.is_empty());
    }
}
#[cfg(any(unix, windows))]
#[test]
fn inspect_content_and_report_schema() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("lie.txt"), b"%PDF-1.7\n").unwrap();
    let result = run(&[
        "--root",
        dir.path().to_str().unwrap(),
        "inspect",
        "lie.txt",
        "--json",
    ]);
    assert!(result.status.success());
    assert!(result.stderr.is_empty());
    let report = json(&result);
    for key in [
        "schema_version",
        "job_id",
        "status",
        "input",
        "outputs",
        "engine",
        "fidelity",
        "warnings",
        "losses",
        "duration_ms",
        "diagnostics",
        "exit_code",
    ] {
        assert!(report.get(key).is_some(), "missing {key}");
    }
    assert_eq!(report["input"]["detected_format"], "pdf");
    assert_eq!(report["outputs"], serde_json::json!([]));
    let plan = run(&[
        "--root",
        dir.path().to_str().unwrap(),
        "plan",
        "lie.txt",
        "--to",
        "png",
        "--json",
    ]);
    assert_eq!(plan.status.code(), Some(3));
    assert_eq!(json(&plan)["requested_target"], "png");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}
#[cfg(any(unix, windows))]
#[test]
fn security_and_partial_batch_exit_codes() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("ok"), b"hello").unwrap();
    let root = dir.path().to_str().unwrap();
    let traversal = run(&["--root", root, "inspect", "../escape", "--json"]);
    assert_eq!(traversal.status.code(), Some(4));
    assert_eq!(json(&traversal)["status"], "failed");
    let result = run(&[
        "--root", root, "batch", "ok", "missing", "--jobs", "2", "--json",
    ]);
    assert_eq!(result.status.code(), Some(5));
    assert_eq!(json(&result)["reports"][0]["input"]["path"], "ok");
}

#[cfg(unix)]
mod native_paths {
    use super::*;
    use std::ffi::{OsStr, OsString};
    use std::os::unix::ffi::OsStringExt;
    use std::path::Path;

    fn run_native(root: &Path, command: &str, paths: &[&OsStr], extra: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_fileforge"))
            .arg("--json")
            .arg("--root")
            .arg(root)
            .arg(command)
            .args(paths)
            .args(extra)
            .output()
            .unwrap()
    }
    fn encoded(bytes: &[u8]) -> serde_json::Value {
        serde_json::json!({"encoding":"unix_bytes_hex", "value":bytes.iter().map(|b|format!("{b:02x}")).collect::<String>()})
    }
    // Some macOS filesystems reject non-Unicode names at creation time.
    // Only that known platform limitation is accepted; all unrelated errors fail.
    fn fixture_result(
        result: std::io::Result<()>,
        allow_unicode_rejection: bool,
    ) -> std::io::Result<bool> {
        match result {
            Ok(()) => Ok(true),
            Err(error)
                if allow_unicode_rejection
                    && matches!(
                        error.raw_os_error(),
                        Some(libc::EILSEQ) | Some(libc::EINVAL)
                    ) =>
            {
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }
    fn native_fixture_created(result: std::io::Result<()>) -> bool {
        fixture_result(result, cfg!(target_os = "macos")).expect("native path fixture creation")
    }
    #[test]
    fn fixture_policy_does_not_hide_unrelated_errors() {
        for code in [libc::EILSEQ, libc::EINVAL] {
            assert!(!fixture_result(Err(std::io::Error::from_raw_os_error(code)), true).unwrap());
            assert!(fixture_result(Err(std::io::Error::from_raw_os_error(code)), false).is_err());
        }
        assert!(
            fixture_result(Err(std::io::Error::from_raw_os_error(libc::EACCES)), true).is_err()
        );
        assert!(fixture_result(Ok(()), true).unwrap());
    }
    fn assert_report(output: &Output, bytes: &[u8], code: i32) {
        assert_eq!(output.status.code(), Some(code));
        assert!(
            output.stderr.is_empty(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let value = json(output);
        assert_eq!(value["input"]["path"], encoded(bytes));
        assert_eq!(value["exit_code"], code);
    }
    #[test]
    fn inspect_and_plan_preserve_non_utf8_identity() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = b"file-\xff\xfe.pdf";
        let name = OsString::from_vec(bytes.to_vec());
        let created = native_fixture_created(std::fs::write(dir.path().join(&name), b"%PDF-1.7"));
        let inspected = run_native(dir.path(), "inspect", &[&name], &[]);
        assert_report(&inspected, bytes, if created { 0 } else { 1 });
        if created {
            assert_eq!(json(&inspected)["input"]["detected_format"], "pdf");
        } else {
            assert_eq!(json(&inspected)["diagnostics"][0]["code"], "io_error");
        }
        let planned = run_native(dir.path(), "plan", &[&name], &["--to", "png"]);
        assert_report(&planned, bytes, if created { 3 } else { 1 });
    }
    #[test]
    fn missing_and_security_rejected_native_paths_keep_reports() {
        let dir = tempfile::tempdir().unwrap();
        for (bytes, expected) in [
            (b"missing-\xff".as_slice(), 1),
            (b"../escape-\xff".as_slice(), 4),
        ] {
            let name = OsString::from_vec(bytes.to_vec());
            for command in ["inspect", "plan"] {
                let extra: &[&str] = if command == "plan" {
                    &["--to", "png"]
                } else {
                    &[]
                };
                let output = run_native(dir.path(), command, &[&name], extra);
                assert_report(&output, bytes, expected);
                assert_eq!(json(&output)["status"], "failed");
            }
        }
        let link_bytes = b"link-\xff";
        let link = OsString::from_vec(link_bytes.to_vec());
        let created = native_fixture_created(std::os::unix::fs::symlink(
            "missing",
            dir.path().join(&link),
        ));
        assert_report(
            &run_native(dir.path(), "inspect", &[&link], &[]),
            link_bytes,
            if created { 4 } else { 1 },
        );
    }
    #[test]
    fn output_paths_use_the_same_lossless_encoding() {
        let dir = tempfile::tempdir().unwrap();
        let policy = fileforge_core::Policy::new(dir.path(), 1024).unwrap();
        let mut report = fileforge_core::inspect(&policy, Path::new("missing"));
        report
            .outputs
            .push(std::path::PathBuf::from(OsString::from_vec(
                b"output-\xff".to_vec(),
            )));
        report.outputs.push(std::path::PathBuf::from("normal"));
        let value = serde_json::to_value(&report).unwrap();
        assert_eq!(value["outputs"][0], encoded(b"output-\xff"));
        assert_eq!(value["outputs"][1], "normal");
    }
    #[test]
    fn mixed_batch_retains_every_result_and_exact_path() {
        let dir = tempfile::tempdir().unwrap();
        let first = OsString::from_vec(b"name-\xff".to_vec());
        let second = OsString::from_vec(b"name-\xfe".to_vec());
        // These names have equal lossy displays but are different filesystem identities.
        assert_eq!(first.to_string_lossy(), second.to_string_lossy());
        let first_created =
            native_fixture_created(std::fs::write(dir.path().join(&first), b"%PDF-1.7"));
        let second_created =
            native_fixture_created(std::fs::write(dir.path().join(&second), b"GIF89a"));
        std::fs::write(dir.path().join("normal"), b"hello").unwrap();
        let missing = OsString::from_vec(b"missing-\xff".to_vec());
        let traversal = OsString::from_vec(b"../escape-\xff".to_vec());
        let result = run_native(
            dir.path(),
            "batch",
            &[&first, OsStr::new("normal"), &second, &missing, &traversal],
            &["--jobs", "3"],
        );
        assert_eq!(result.status.code(), Some(5));
        assert!(result.stderr.is_empty());
        let batch = json(&result);
        let reports = batch["reports"].as_array().unwrap();
        assert_eq!(reports.len(), 5);
        for (index, bytes, code) in [
            (
                0,
                b"name-\xff".as_slice(),
                if first_created { 0 } else { 1 },
            ),
            (
                2,
                b"name-\xfe".as_slice(),
                if second_created { 0 } else { 1 },
            ),
            (3, b"missing-\xff".as_slice(), 1),
            (4, b"../escape-\xff".as_slice(), 4),
        ] {
            assert_eq!(reports[index]["input"]["path"], encoded(bytes));
            assert_eq!(reports[index]["exit_code"], code);
        }
        assert_eq!(reports[1]["input"]["path"], "normal");
        if first_created {
            assert_eq!(reports[0]["input"]["detected_format"], "pdf");
        } else {
            assert_eq!(reports[0]["diagnostics"][0]["code"], "io_error");
        }
        if second_created {
            assert_eq!(reports[2]["input"]["detected_format"], "gif");
        } else {
            assert_eq!(reports[2]["diagnostics"][0]["code"], "io_error");
        }
    }
}
