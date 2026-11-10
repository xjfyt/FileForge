//! End-to-end coverage for the format-agnostic `document` command and for the
//! stored-text readers it dispatches to (OpenDocument, RTF, EPUB).
//!
//! The fixtures in `tests/fixtures/markup` are built by `generate.py`; they are
//! committed so the assertions below stay byte-stable.
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/markup")
}

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .arg("--root")
        .arg(fixtures())
        .args(args)
        .output()
        .unwrap()
}

fn json(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap()
}

fn text_of(name: &str) -> String {
    let output = run(&["document", name, "--to", "text"]);
    assert!(
        output.status.success(),
        "{name} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[cfg(any(unix, windows))]
#[test]
fn document_reads_every_stored_text_family() {
    let odt = text_of("report.odt");
    assert!(odt.contains("FileForge 本地文档读取测试报告"), "{odt}");
    assert!(odt.contains("格式\t数量\t状态"), "{odt}");
    // Comments are not body text.
    assert!(!odt.contains("这是批注"), "{odt}");

    let ods = text_of("budget.ods");
    assert!(ods.contains("## 汇总"), "{ods}");
    assert!(ods.contains("图片处理\t90000\t90000"), "{ods}");

    let odp = text_of("deck.odp");
    assert!(odp.starts_with("--- Slide 1 ---"), "{odp}");
    assert!(odp.contains("--- Slide 2 ---"), "{odp}");

    let rtf = text_of("letter.rtf");
    assert!(
        rtf.contains("这是一个用于验证 RTF 正文提取的样本文件。"),
        "{rtf}"
    );
    // The field result is text; the field instruction is not.
    assert!(rtf.contains("一个超链接"), "{rtf}");
    assert!(!rtf.contains("HYPERLINK"), "{rtf}");

    let epub = text_of("book.epub");
    // The spine puts chapter two first, and the script body is not text.
    assert!(epub.starts_with("--- 第二章 调用方式 ---"), "{epub}");
    assert!(!epub.contains("不该出现"), "{epub}");
}

#[cfg(any(unix, windows))]
#[test]
fn document_envelope_carries_the_downstream_fields() {
    // The container family is what detection can prove; the flavour inside the
    // package is what the reader reports.
    for (name, format, detected, source) in [
        ("report.odt", "odt", "odf", "stored_odf_text"),
        ("budget.ods", "ods", "odf", "stored_odf_text"),
        ("deck.odp", "odp", "odf", "stored_odf_text"),
        ("letter.rtf", "rtf", "rtf", "stored_rtf_text"),
        ("book.epub", "epub", "epub", "stored_epub_text"),
    ] {
        let report = json(&run(&["--json", "document", name]));
        assert_eq!(report["status"], "success", "{name}");
        assert_eq!(report["format"], format, "{name}");
        assert_eq!(report["source"], source, "{name}");
        assert_eq!(report["exit_code"], 0, "{name}");
        assert!(report["text"].as_str().is_some_and(|text| !text.is_empty()));
        assert!(report["text_chars"].as_u64().is_some_and(|chars| chars > 0));
        assert!(!report["sections"].as_array().unwrap().is_empty(), "{name}");
        // Only PDF answers these; every other family says so explicitly.
        assert_eq!(report["pages"], Value::Null, "{name}");
        assert_eq!(report["needs_ocr"], false, "{name}");
        assert_eq!(report["pdf_type"], Value::Null, "{name}");
        assert_eq!(report["pages_needing_ocr"], serde_json::json!([]));
        assert!(report["warnings"].is_array());
        assert!(report["losses"].is_array());
        assert!(report["diagnostics"].is_array());
        assert_eq!(report["input"]["detected_format"], detected, "{name}");
    }
}

#[cfg(any(unix, windows))]
#[test]
fn json_text_target_can_omit_duplicate_sections() {
    let output = run(&[
        "--json",
        "document",
        "book.epub",
        "--to",
        "text",
        "--no-sections",
    ]);
    assert!(output.status.success());
    let report = json(&output);
    assert_eq!(report["format"], "epub");
    assert_eq!(report["sections"], serde_json::json!([]));
    assert!(report["text"].as_str().unwrap().contains("第二章"));
}

#[cfg(any(unix, windows))]
#[test]
fn partial_pdf_mode_requires_structured_output_and_the_pdf_extractor() {
    let raw = run(&["document", "missing.pdf", "--allow-partial-pdf-pages"]);
    assert_eq!(raw.status.code(), Some(2));
    assert!(raw.stdout.is_empty());
    let wrong_format = run(&[
        "--json",
        "extract",
        "missing.odt",
        "--format",
        "odt",
        "--allow-partial-pdf-pages",
    ]);
    assert_eq!(wrong_format.status.code(), Some(2));
    assert_eq!(
        json(&wrong_format)["diagnostics"][0]["code"],
        "invalid_arguments"
    );
}

#[cfg(any(unix, windows))]
#[test]
fn explicit_format_still_requires_the_format_to_match() {
    // The declared format decides the reader, so a mismatch is reported rather
    // than silently re-detected.
    let output = run(&["--json", "extract", "letter.rtf", "--format", "odt"]);
    assert_eq!(output.status.code(), Some(3));
    assert_eq!(
        json(&output)["diagnostics"][0]["code"],
        "ooxml_container_mismatch"
    );
    assert!(output.stderr.is_empty());

    let output = run(&["extract", "letter.rtf", "--format", "rtf", "--to", "text"]);
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("RTF fixture"));
}

#[cfg(any(unix, windows))]
#[test]
fn markdown_target_is_not_a_read_target() {
    let output = run(&["--json", "document", "report.odt", "--to", "md"]);
    assert_eq!(output.status.code(), Some(2));
    let report = json(&output);
    assert_eq!(report["status"], "failed");
    assert_eq!(report["diagnostics"][0]["code"], "invalid_arguments");
}

#[cfg(any(unix, windows))]
#[test]
fn unknown_container_is_unsupported_with_empty_text() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("x.bin"), [0x89u8, 0x7d, 0x1c, 0xd3, 0x00]).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .arg("--root")
        .arg(dir.path())
        .args(["--json", "document", "x.bin"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(3));
    let report = json(&output);
    assert_eq!(report["status"], "unsupported");
    assert_eq!(report["format"], "unknown");
    assert_eq!(report["source"], "none");
    assert_eq!(report["text"], "");
    assert_eq!(report["text_chars"], 0);
}

#[cfg(any(unix, windows))]
#[test]
fn a_missing_file_is_an_io_failure_not_a_supported_format_gap() {
    // Consumers retry or report a broken path differently from an unsupported
    // format, so the exit code has to survive the probe unchanged.
    let output = run(&["--json", "document", "nope.odt"]);
    assert_eq!(output.status.code(), Some(1));
    let report = json(&output);
    assert_eq!(report["status"], "failed");
    assert_eq!(report["exit_code"], 1);
    assert_eq!(report["diagnostics"][0]["code"], "io_error");
}

#[cfg(any(unix, windows))]
#[test]
fn transient_sidecar_is_excluded_before_it_is_read() {
    let output = run(&["--json", "document", "~$report.odt"]);
    assert_eq!(output.status.code(), Some(3));
    assert_eq!(
        json(&output)["diagnostics"][0]["code"],
        "transient_file_excluded"
    );
}
