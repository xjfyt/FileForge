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
fn pages_preserve_unicode_newlines_and_bom_with_original_byte_offsets() {
    let dir = tempfile::tempdir().unwrap();
    let source = "\u{feff}\u{feff}abc雪😀\r\n\tline\r尾";
    std::fs::write(dir.path().join("s"), source).unwrap();
    let mut offset = 0;
    let mut text = String::new();
    loop {
        let out = run(
            dir.path(),
            &[
                "--json",
                "read-text",
                "s",
                "--offset",
                &offset.to_string(),
                "--length",
                "4",
            ],
        );
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
        let v = json(&out);
        let p = &v["page"];
        assert!(v["input"]["detected_format"].is_null());
        assert_eq!(p["entire_source_validated"], false);
        let end = p["end_byte"].as_u64().unwrap();
        assert!(end >= offset && end - offset <= 4);
        assert_eq!(
            p["source_window_sha256"],
            fileforge_core::sha256_bytes(&source.as_bytes()[offset as usize..end as usize])
        );
        assert_eq!(p["initial_bom_removed"], offset == 0);
        assert!(p["bytes_read_including_lookahead"].as_u64().unwrap() <= 7);
        text.push_str(p["text"].as_str().unwrap());
        if p["end_of_file"] == true {
            assert!(p["next_offset"].is_null());
            break;
        }
        let next = p["next_offset"].as_u64().unwrap();
        assert_eq!(next, end);
        assert!(next > offset);
        offset = next;
    }
    assert_eq!(text, source.strip_prefix('\u{feff}').unwrap());
    for input in ["", "\u{feff}", "a", "\r\n"] {
        std::fs::write(dir.path().join("s"), input).unwrap();
        let v = json(&run(dir.path(), &["--json", "read-text", "s"]));
        assert_eq!(
            v["page"]["text"],
            input.strip_prefix('\u{feff}').unwrap_or(input)
        );
        assert_eq!(v["page"]["requested_length"], 65536);
        assert_eq!(v["page"]["end_of_file"], true);
    }
}
#[test]
fn human_report_is_ascii_and_invalid_windows_emit_no_partial_text() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("s"), "雪\u{009b}\u{202e}\n").unwrap();
    let out = run(dir.path(), &["read-text", "s"]);
    assert!(out.status.success());
    assert!(out.stdout.is_ascii());
    let human = String::from_utf8(out.stdout).unwrap();
    assert!(human.contains("\\u009b"));
    assert!(human.contains("\\u202e"));
    for bytes in [
        b"okay\x00".as_slice(),
        b"okay\x7f",
        b"abc\xe9",
        b"abc\xe9\x80",
        b"abc\xe9xx",
        b"\x80abc",
    ] {
        std::fs::write(dir.path().join("s"), bytes).unwrap();
        let args = if bytes.starts_with(b"okay") {
            vec!["read-text", "s"]
        } else {
            vec!["read-text", "s", "--length", "4"]
        };
        let out = run(dir.path(), &args);
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
        let mut args = vec!["--json"];
        args.extend(if bytes.starts_with(b"okay") {
            vec!["read-text", "s"]
        } else {
            vec!["read-text", "s", "--length", "4"]
        });
        let v = json(&run(dir.path(), &args));
        assert!(v["page"].is_null());
    }
    std::fs::write(dir.path().join("s"), b"okay\xff").unwrap();
    let v = json(&run(
        dir.path(),
        &["--json", "read-text", "s", "--length", "4"],
    ));
    assert_eq!(v["page"]["text"], "okay");
    assert_eq!(v["page"]["end_of_file"], false);
    for extra in [
        vec!["--length", "0"],
        vec!["--length", "3"],
        vec!["--length", "1048577"],
        vec!["--offset", "18446744073709551615"],
        vec!["--to", "html"],
        vec!["--output", "out"],
        vec!["--format", "text"],
    ] {
        let mut args = vec!["read-text", "s"];
        args.extend(extra);
        let out = run(dir.path(), &args);
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
    }
}
#[test]
fn maximum_window_and_whole_file_budget_are_separate() {
    let dir = tempfile::tempdir().unwrap();
    let size = 1024 * 1024 + 3;
    std::fs::write(dir.path().join("s"), vec![b'a'; size]).unwrap();
    let out = run(
        dir.path(),
        &["--json", "read-text", "s", "--length", "1048576"],
    );
    assert!(out.status.success());
    let v = json(&out);
    assert_eq!(v["page"]["returned_source_bytes"], 1024 * 1024);
    assert_eq!(v["page"]["bytes_read_including_lookahead"], size);
    assert_eq!(v["page"]["next_offset"], 1024 * 1024);
    let failed = run(
        dir.path(),
        &[
            "--json",
            "--max-bytes",
            &(size - 1).to_string(),
            "read-text",
            "s",
            "--length",
            "4",
        ],
    );
    assert_eq!(failed.status.code(), Some(4));
    assert_eq!(json(&failed)["input"]["bytes_probed"], 0);
    let caps = json(&run(dir.path(), &["--json", "capabilities"]));
    assert_eq!(caps["text_window"]["max_length"], 1048576);
    assert_eq!(caps["text_window"]["stable_snapshot"], false);
    assert!(
        json(&run(dir.path(), &["--json", "formats"]))["text_window_command"]
            .as_str()
            .unwrap()
            .contains("read-text")
    );
}
#[test]
#[cfg(unix)]
fn sparse_multi_gigabyte_source_reads_only_requested_tail() {
    use std::io::{Seek, SeekFrom, Write};
    let dir = tempfile::tempdir().unwrap();
    let size = 5u64 * 1024 * 1024 * 1024 + 8;
    let mut file = std::fs::File::create(dir.path().join("large")).unwrap();
    file.set_len(size).unwrap();
    file.seek(SeekFrom::Start(size - 8)).unwrap();
    file.write_all("雪😀x".as_bytes()).unwrap();
    drop(file);
    let denied = run(
        dir.path(),
        &[
            "--json",
            "read-text",
            "large",
            "--offset",
            &(size - 8).to_string(),
            "--length",
            "4",
        ],
    );
    assert_eq!(denied.status.code(), Some(4));
    assert_eq!(json(&denied)["input"]["bytes_probed"], 0);
    let out = run(
        dir.path(),
        &[
            "--json",
            "--max-bytes",
            &size.to_string(),
            "read-text",
            "large",
            "--offset",
            &(size - 8).to_string(),
            "--length",
            "4",
        ],
    );
    assert!(out.status.success());
    let v = json(&out);
    assert_eq!(v["page"]["text"], "雪");
    assert_eq!(v["page"]["next_offset"], size - 5);
    assert_eq!(v["input"]["bytes_probed"], 7);
    let eof = run(
        dir.path(),
        &[
            "--json",
            "--max-bytes",
            &size.to_string(),
            "read-text",
            "large",
            "--offset",
            &size.to_string(),
            "--length",
            "4",
        ],
    );
    assert!(eof.status.success());
    assert_eq!(json(&eof)["page"]["text"], "");
    let full = run(
        dir.path(),
        &[
            "--json",
            "--max-bytes",
            &size.to_string(),
            "extract",
            "large",
            "--format",
            "text",
        ],
    );
    assert_eq!(full.status.code(), Some(4));
}
