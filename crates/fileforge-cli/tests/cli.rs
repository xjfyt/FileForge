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
    assert!(String::from_utf8(run(&["--version"]).stdout)
        .unwrap()
        .contains("0.1.0"));
}
#[test]
fn truthful_capabilities() {
    let result = run(&["--json", "capabilities"]);
    assert!(result.status.success());
    assert!(result.stderr.is_empty());
    assert_eq!(json(&result)["conversions"], serde_json::json!([]));
    let formats = json(&run(&["formats", "--json"]));
    assert_eq!(formats["conversion_output"], serde_json::json!([]));
    assert_eq!(formats["validation"], serde_json::json!([]));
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
#[cfg(unix)]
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
#[cfg(unix)]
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
        std::fs::write(dir.path().join(&name), b"%PDF-1.7").unwrap();
        let inspected = run_native(dir.path(), "inspect", &[&name], &[]);
        assert_report(&inspected, bytes, 0);
        assert_eq!(json(&inspected)["input"]["detected_format"], "pdf");
        let planned = run_native(dir.path(), "plan", &[&name], &["--to", "png"]);
        assert_report(&planned, bytes, 3);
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
        std::os::unix::fs::symlink("missing", dir.path().join(&link)).unwrap();
        assert_report(
            &run_native(dir.path(), "inspect", &[&link], &[]),
            link_bytes,
            4,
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
        std::fs::write(dir.path().join(&first), b"%PDF-1.7").unwrap();
        std::fs::write(dir.path().join(&second), b"GIF89a").unwrap();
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
            (0, b"name-\xff".as_slice(), 0),
            (2, b"name-\xfe".as_slice(), 0),
            (3, b"missing-\xff".as_slice(), 1),
            (4, b"../escape-\xff".as_slice(), 4),
        ] {
            assert_eq!(reports[index]["input"]["path"], encoded(bytes));
            assert_eq!(reports[index]["exit_code"], code);
        }
        assert_eq!(reports[1]["input"]["path"], "normal");
        assert_eq!(reports[0]["input"]["detected_format"], "pdf");
        assert_eq!(reports[2]["input"]["detected_format"], "gif");
    }
}
