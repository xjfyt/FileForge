#![cfg(any(unix, windows))]
use std::process::{Command, Output};
fn run(root: &std::path::Path, args: &[&str]) -> Output {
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
#[test]
fn hashing_is_opt_in_complete_and_visible_in_json_and_human_output() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("x"), b"abc").unwrap();
    let default = run(dir.path(), &["--json", "inspect", "x"]);
    assert!(default.status.success());
    assert!(json(&default)["input"].get("sha256").is_none());
    assert!(json(&default)["input"].get("bytes_hashed").is_none());
    let out = run(dir.path(), &["--json", "inspect", "x", "--sha256"]);
    assert!(out.status.success());
    assert!(out.stderr.is_empty());
    let report = json(&out);
    let digest = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    assert_eq!(report["input"]["sha256"], digest);
    assert_eq!(report["input"]["bytes_hashed"], 3);
    assert!(report["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|warning| warning["code"] == "hash_source_not_snapshot"));
    let human = run(dir.path(), &["inspect", "x", "--sha256"]);
    assert!(human.status.success());
    let text = String::from_utf8(human.stdout).unwrap();
    assert!(text.contains(digest));
    assert!(text.contains("Bytes hashed: 3"));
    assert!(text.contains("not a stable snapshot"));
    assert_eq!(std::fs::read(dir.path().join("x")).unwrap(), b"abc");
}
#[test]
fn empty_and_multichunk_inputs_hash_all_bytes() {
    let dir = tempfile::tempdir().unwrap();
    for (bytes, digest) in [
        (
            Vec::new(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        ),
        (
            vec![b'a'; 1_000_000],
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0",
        ),
    ] {
        std::fs::write(dir.path().join("x"), &bytes).unwrap();
        let out = run(dir.path(), &["--json", "inspect", "x", "--sha256"]);
        assert!(out.status.success());
        assert_eq!(json(&out)["input"]["sha256"], digest);
        assert_eq!(json(&out)["input"]["bytes_hashed"], bytes.len());
    }
}
#[test]
fn failed_hash_requests_have_no_digest_and_flag_is_inspect_only() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("x"), b"abc").unwrap();
    for (args, exit_code) in [
        (
            vec!["--json", "--max-bytes", "2", "inspect", "x", "--sha256"],
            4,
        ),
        (vec!["--json", "inspect", "../x", "--sha256"], 4),
        (vec!["--json", "inspect", "missing", "--sha256"], 1),
        (vec!["--json", "batch", "x", "--sha256"], 2),
    ] {
        let out = run(dir.path(), &args);
        assert_eq!(out.status.code(), Some(exit_code));
        assert!(out.stderr.is_empty());
        assert!(json(&out)["input"].get("sha256").is_none());
        assert!(json(&out)["input"].get("bytes_hashed").is_none());
    }
    let caps = json(&run(dir.path(), &["--json", "capabilities"]));
    assert_eq!(caps["hashing"]["opt_in"], true);
    assert_eq!(caps["hashing"]["stable_snapshot"], false);
    let help = run(dir.path(), &["inspect", "--help"]);
    assert!(String::from_utf8(help.stdout).unwrap().contains("--sha256"));
}
#[cfg(unix)]
#[test]
fn hashing_rejects_symlinks() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("x"), b"abc").unwrap();
    std::os::unix::fs::symlink("x", dir.path().join("link")).unwrap();
    let out = run(dir.path(), &["--json", "inspect", "link", "--sha256"]);
    assert_eq!(out.status.code(), Some(4));
    assert!(json(&out)["input"].get("sha256").is_none());
}
