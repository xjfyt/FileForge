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
