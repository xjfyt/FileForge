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
#[test]
fn text_complete_extraction_bom_line_endings_and_ascii_terminal_report() {
    let dir = tempfile::tempdir().unwrap();
    let source = "\u{feff}\u{feff}\n雪😀\r\n\t\rC1:\u{009b}bidi:\u{202e}";
    std::fs::write(dir.path().join("source"), source).unwrap();
    let out = run(
        dir.path(),
        &["--json", "extract", "source", "--format", "text"],
    );
    assert!(out.status.success());
    let v = json(&out);
    assert_eq!(
        v["document"]["text"],
        source.strip_prefix('\u{feff}').unwrap()
    );
    assert_eq!(v["document"]["has_utf8_bom"], true);
    assert_eq!(v["document"]["source_bytes"], source.len());
    assert_eq!(v["input"]["bytes_probed"], source.len());
    let human = run(dir.path(), &["extract", "source", "--format", "text"]);
    assert!(human.status.success());
    assert!(human.stdout.is_ascii());
    assert!(!human.stdout.contains(&0x1b));
    let text = String::from_utf8(human.stdout).unwrap();
    assert!(text.contains("\\u009b"));
    assert!(text.contains("\\u202e"));
    let escaped: serde_json::Value =
        serde_json::from_str(text.split_once('\n').unwrap().1).unwrap();
    assert_eq!(escaped["document"], v["document"]);
    assert_eq!(
        std::fs::read(dir.path().join("source")).unwrap(),
        source.as_bytes()
    );
}
#[test]
fn text_html_markdown_are_inert_and_verification_is_exact() {
    let dir = tempfile::tempdir().unwrap();
    let source="\n雪😀\r\n\t<script>alert(1)</script> <a href='https://evil.invalid'>link</a>\n``````\n# injected\n";
    std::fs::write(dir.path().join("source"), source).unwrap();
    for target in ["html", "md"] {
        let args = ["convert", "source", "--format", "text", "--to", target];
        let raw = run(dir.path(), &args);
        assert!(raw.status.success());
        let content = String::from_utf8(raw.stdout.clone()).unwrap();
        if target == "html" {
            assert!(content.contains("<pre><code>\n雪😀&#13;\n\t&lt;script&gt;"));
            assert!(!content.contains("<script>"));
            assert!(!content.contains("<a href="));
        } else {
            assert!(content.contains(&format!("```````\n{source}\n```````")));
        }
        let mut structured = vec!["--json"];
        structured.extend(args);
        let v = json(&run(dir.path(), &structured));
        assert_eq!(v["conversion"]["content"], content);
        assert_eq!(
            v["output_sha256"],
            fileforge_core::sha256_bytes(&raw.stdout)
        );
        std::fs::write(dir.path().join("artifact"), &raw.stdout).unwrap();
        let verify = [
            "--json",
            "verify",
            "source",
            "--format",
            "text",
            "--to",
            target,
            "--against",
            "artifact",
        ];
        assert_eq!(run(dir.path(), &verify).status.code(), Some(0));
        std::fs::write(dir.path().join("artifact"), format!("{content}x")).unwrap();
        assert_eq!(run(dir.path(), &verify).status.code(), Some(6));
        let mut same = verify;
        same[8] = "source";
        assert_eq!(run(dir.path(), &same).status.code(), Some(4));
    }
}
#[test]
fn text_bad_utf8_controls_and_late_errors_never_emit_partial_output() {
    let dir = tempfile::tempdir().unwrap();
    let mut late = vec![b'x'; 10000];
    late.extend([0xe9, 0x9b]);
    for bytes in [
        vec![0xff, 0xfe, 0, 0],
        vec![b'a', 0, b'b'],
        vec![b'a', 0x1b, b'b'],
        vec![127],
        late,
    ] {
        std::fs::write(dir.path().join("source"), bytes).unwrap();
        for command in ["extract", "convert"] {
            let mut args = vec![command, "source", "--format", "text"];
            if command == "convert" {
                args.extend(["--to", "md"]);
            }
            let out = run(dir.path(), &args);
            assert_eq!(out.status.code(), Some(3));
            assert!(out.stdout.is_empty());
            let mut j = vec!["--json"];
            j.extend(args);
            let value = json(&run(dir.path(), &j));
            assert!(value[if command == "extract" {
                "document"
            } else {
                "conversion"
            }]
            .is_null());
        }
    }
    for content in ["", "\u{feff}", "\u{feff}\u{feff}"] {
        std::fs::write(dir.path().join("source"), content).unwrap();
        assert!(run(
            dir.path(),
            &["convert", "source", "--format", "text", "--to", "md"]
        )
        .status
        .success());
    }
}
#[test]
fn text_publication_is_explicit_no_replace_and_budgeted() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("source"), "\u{feff}雪\n").unwrap();
    for target in ["html", "md"] {
        let args = [
            "--json",
            "convert",
            "source",
            "--format",
            "text",
            "--to",
            target,
            "--output-root",
            dir.path().to_str().unwrap(),
            "--output",
            target,
        ];
        let out = run(dir.path(), &args);
        let v = json(&out);
        assert_eq!(v["conversion"]["has_utf8_bom"], true);
        assert!(v["conversion"].get("content").is_none());
        let path = dir.path().join(target);
        if path.exists() {
            let raw = run(
                dir.path(),
                &["convert", "source", "--format", "text", "--to", target],
            );
            assert_eq!(std::fs::read(&path).unwrap(), raw.stdout);
            assert!(!run(dir.path(), &args).status.success());
            assert_eq!(std::fs::read(&path).unwrap(), raw.stdout);
        } else {
            assert!(!out.status.success());
            assert_eq!(v["publication"]["published"], false);
        }
    }
    for content in ["&".repeat(3_400_000), "x".repeat(4 * 1024 * 1024 + 1)] {
        std::fs::write(dir.path().join("source"), content).unwrap();
        let out = run(
            dir.path(),
            &[
                "--json",
                "convert",
                "source",
                "--format",
                "text",
                "--to",
                "html",
                "--output-root",
                dir.path().to_str().unwrap(),
                "--output",
                "too-big",
            ],
        );
        assert_eq!(out.status.code(), Some(4));
        assert_eq!(json(&out)["publication"]["published"], false);
        assert!(!dir.path().join("too-big").exists());
    }
}
#[test]
fn text_options_and_discovery_are_unambiguous() {
    let dir = tempfile::tempdir().unwrap();
    for extra in [
        vec!["--sheet", "x"],
        vec!["--range", "A1"],
        vec!["--slides", "1"],
        vec!["--all-sheets"],
        vec!["--value-policy", "preserve"],
    ] {
        for command in ["convert", "verify"] {
            let mut args = vec![command, "missing", "--format", "text", "--to", "md"];
            args.extend(extra.clone());
            if command == "verify" {
                args.extend(["--against", "missing2"]);
            }
            assert_eq!(run(dir.path(), &args).status.code(), Some(2));
        }
    }
    for target in ["csv", "tsv"] {
        assert_eq!(
            run(
                dir.path(),
                &["convert", "missing", "--format", "text", "--to", target]
            )
            .status
            .code(),
            Some(2)
        );
    }
    for extra in [
        vec!["--to", "text"],
        vec!["--include-pictures"],
        vec!["--include-headers-footers"],
        vec!["--sheet-index", "1"],
    ] {
        let mut args = vec!["extract", "missing", "--format", "text"];
        args.extend(extra);
        assert_eq!(run(dir.path(), &args).status.code(), Some(2));
    }
    let caps = json(&run(dir.path(), &["--json", "capabilities"]));
    assert_eq!(caps["plain_text"]["encoding_guessing"], false);
    assert_eq!(caps["plain_text"]["max_input_bytes"], 4 * 1024 * 1024);
    assert_eq!(
        caps["plain_text"]["non_json"],
        "ascii_escaped_json_not_raw_text"
    );
}
