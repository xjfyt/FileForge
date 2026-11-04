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
fn json(o: &Output) -> serde_json::Value {
    serde_json::from_slice(&o.stdout).unwrap()
}
#[test]
fn overlap_and_two_continuation_paths_are_explicit() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("s"), "aaaaa").unwrap();
    let out = run(
        dir.path(),
        &[
            "--json",
            "search-text",
            "s",
            "--literal",
            "aaa",
            "--max-results",
            "1",
        ],
    );
    assert!(out.status.success());
    let v = json(&out);
    let s = &v["search"];
    assert_eq!(s["total_matches_in_scan"], 3);
    assert_eq!(s["results_truncated"], true);
    assert_eq!(s["first_omitted_match_start"], 1);
    assert!(s["next_offset"].is_null());
    assert_eq!(
        s["matches"],
        serde_json::json!([{"start_byte":0,"end_byte":3}])
    );
    assert!(s.get("literal").is_none());
    assert!(s.get("text").is_none());
    let source = "\u{feff}雪雪abc雪😀abcabc雪";
    std::fs::write(dir.path().join("s"), source).unwrap();
    let literal = "abc雪";
    let mut offset = 0;
    let mut hits = Vec::new();
    loop {
        let out = run(
            dir.path(),
            &[
                "--json",
                "search-text",
                "s",
                "--literal",
                literal,
                "--offset",
                &offset.to_string(),
                "--scan-bytes",
                "9",
            ],
        );
        assert!(out.status.success());
        let v = json(&out);
        let s = &v["search"];
        hits.extend(
            s["matches"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| m["start_byte"].as_u64().unwrap()),
        );
        assert!(v["input"]["detected_format"].is_null());
        assert_eq!(s["entire_source_validated"], false);
        if let Some(next) = s["next_offset"].as_u64() {
            assert!(next > offset);
            offset = next;
        } else {
            break;
        }
    }
    assert_eq!(
        hits,
        source
            .match_indices(literal)
            .map(|(i, _)| i as u64)
            .collect::<Vec<_>>()
    );
    let offset = hits[0].to_string();
    let page = json(&run(
        dir.path(),
        &[
            "--json",
            "read-text",
            "s",
            "--offset",
            &offset,
            "--length",
            "6",
        ],
    ));
    assert_eq!(page["page"]["text"], literal);
}
#[test]
fn result_cap_does_not_hide_late_invalid_content_or_encoding() {
    let dir = tempfile::tempdir().unwrap();
    for source in [
        b"aaaaa\xff".as_slice(),
        b"aaaaa\0",
        b"aaaaa\x7f",
        b"abc\xe9",
        b"abc\xe9xx",
    ] {
        std::fs::write(dir.path().join("s"), source).unwrap();
        let o = run(
            dir.path(),
            &["search-text", "s", "--literal", "a", "--max-results", "1"],
        );
        assert!(!o.status.success());
        assert!(o.stdout.is_empty());
        let o = run(
            dir.path(),
            &[
                "--json",
                "search-text",
                "s",
                "--literal",
                "a",
                "--max-results",
                "1",
            ],
        );
        assert!(json(&o)["search"].is_null());
    }
    std::fs::write(dir.path().join("s"), b"aaaa\xff").unwrap();
    let v = json(&run(
        dir.path(),
        &[
            "--json",
            "search-text",
            "s",
            "--literal",
            "a",
            "--scan-bytes",
            "4",
            "--max-results",
            "1",
        ],
    ));
    assert_eq!(v["search"]["total_matches_in_scan"], 4);
    assert_eq!(v["search"]["next_offset"], 4);
    std::fs::write(dir.path().join("s"), "雪abc").unwrap();
    let o = run(
        dir.path(),
        &[
            "--json",
            "search-text",
            "s",
            "--literal",
            "a",
            "--offset",
            "1",
        ],
    );
    assert_eq!(o.status.code(), Some(3));
    std::fs::write(dir.path().join("s"), "a".repeat(1001)).unwrap();
    let v = json(&run(
        dir.path(),
        &[
            "--json",
            "search-text",
            "s",
            "--literal",
            "a",
            "--max-results",
            "1000",
        ],
    ));
    assert_eq!(v["search"]["matches"].as_array().unwrap().len(), 1000);
    assert_eq!(v["search"]["first_omitted_match_start"], 1000);
}
#[test]
fn argument_policy_discovery_and_ascii_reports() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("s"), "雪\u{009b}\u{202e}").unwrap();
    let human = run(dir.path(), &["search-text", "s", "--literal", "雪"]);
    assert!(human.status.success());
    assert!(human.stdout.is_ascii());
    assert!(!String::from_utf8(human.stdout).unwrap().contains("雪"));
    for extra in [
        vec!["--scan-bytes", "3"],
        vec!["--scan-bytes", "16777217"],
        vec!["--max-results", "0"],
        vec!["--max-results", "1001"],
        vec!["--offset", "18446744073709551615"],
        vec!["--to", "html"],
        vec!["--output", "out"],
    ] {
        let mut args = vec!["search-text", "s", "--literal", "a"];
        args.extend(extra);
        let o = run(dir.path(), &args);
        assert!(!o.status.success());
        assert!(o.stdout.is_empty());
    }
    for literal in ["", "\u{001b}", "\u{007f}"] {
        let o = run(
            dir.path(),
            &["--json", "search-text", "s", "--literal", literal],
        );
        assert!(!o.status.success());
        assert!(json(&o)["search"].is_null());
    }
    let bad = run(
        dir.path(),
        &[
            "--json",
            "search-text",
            "s",
            "--literal",
            "abcd",
            "--scan-bytes",
            "6",
        ],
    );
    assert_eq!(bad.status.code(), Some(2));
    let denied = run(
        dir.path(),
        &[
            "--json",
            "--max-bytes",
            "1",
            "search-text",
            "s",
            "--literal",
            "a",
        ],
    );
    assert_eq!(denied.status.code(), Some(4));
    assert_eq!(json(&denied)["input"]["bytes_probed"], 0);
    let caps = json(&run(dir.path(), &["--json", "capabilities"]));
    assert_eq!(caps["text_search"]["max_scan_bytes"], 16777216);
    assert_eq!(caps["text_search"]["literal_echoed"], false);
    assert!(
        json(&run(dir.path(), &["--json", "formats"]))["text_search_command"]
            .as_str()
            .unwrap()
            .contains("search-text")
    );
}
#[test]
#[cfg(unix)]
fn sparse_large_file_has_independent_small_scan_budget() {
    use std::io::{Seek, SeekFrom, Write};
    let dir = tempfile::tempdir().unwrap();
    let size = 5u64 * 1024 * 1024 * 1024 + 8;
    let mut file = std::fs::File::create(dir.path().join("s")).unwrap();
    file.set_len(size).unwrap();
    file.seek(SeekFrom::Start(size - 8)).unwrap();
    file.write_all("雪😀x".as_bytes()).unwrap();
    drop(file);
    let args = [
        "--json",
        "--max-bytes",
        &size.to_string(),
        "search-text",
        "s",
        "--literal",
        "雪",
        "--offset",
        &(size - 8).to_string(),
        "--scan-bytes",
        "6",
    ];
    let out = run(dir.path(), &args);
    assert!(out.status.success());
    let v = json(&out);
    assert_eq!(v["search"]["matches"][0]["start_byte"], size - 8);
    assert_eq!(v["input"]["bytes_probed"], 7);
    assert_eq!(v["search"]["next_offset"], size - 5);
    let denied = run(
        dir.path(),
        &[
            "--json",
            "search-text",
            "s",
            "--literal",
            "雪",
            "--offset",
            &(size - 8).to_string(),
            "--scan-bytes",
            "6",
        ],
    );
    assert_eq!(denied.status.code(), Some(4));
}
