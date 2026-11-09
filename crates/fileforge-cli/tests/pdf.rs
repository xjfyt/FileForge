#![cfg(any(unix, windows))]
use std::process::{Command, Output};

fn run(root: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .arg("--root")
        .arg(root)
        .arg("--json")
        .args(args)
        .output()
        .unwrap()
}
fn json(output: &Output) -> serde_json::Value {
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn pdf_header_evidence_is_additive_not_validation() {
    let dir = tempfile::tempdir().unwrap();
    for (bytes, status, version) in [
        (
            b"%PDF-1.7\nnot a PDF".as_slice(),
            "recognized_version",
            Some("1.7"),
        ),
        (b"%PDF-2.0\r\n", "recognized_version", Some("2.0")),
        (b"%PDF-9.9\n", "unrecognized_version", Some("9.9")),
        (b"%PDF-", "incomplete", None),
        (b"%PDF-1.7", "incomplete", None),
        (b"%PDF-no", "malformed", None),
        (b"%PDF-1.7 ", "malformed", None),
    ] {
        std::fs::write(dir.path().join("fake.jpg"), bytes).unwrap();
        let output = run(dir.path(), &["inspect", "fake.jpg"]);
        assert!(output.status.success());
        let report = json(&output);
        assert_eq!(report["input"]["detected_format"], "pdf");
        assert_eq!(report["input"]["evidence"], "prefix_only");
        assert_eq!(report["input"]["pdf_header"]["status"], status);
        assert_eq!(
            report["input"]["pdf_header"]["declared_version"].as_str(),
            version
        );
        assert_eq!(report["input"]["bytes_probed"], bytes.len());
        assert!(report["outputs"].as_array().unwrap().is_empty());
        assert!(report["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["code"] == "pdf_header_only"));
        assert_eq!(std::fs::read(dir.path().join("fake.jpg")).unwrap(), bytes);
        assert_eq!(
            run(dir.path(), &["plan", "fake.jpg", "--to", "text"])
                .status
                .code(),
            Some(3)
        );
    }
}

#[test]
fn non_pdf_and_failed_inputs_do_not_emit_header_evidence() {
    let dir = tempfile::tempdir().unwrap();
    for bytes in [
        b"".as_slice(),
        b"%PDF",
        b"%pdf-1.7\n",
        b" %PDF-1.7\n",
        b"plain text",
    ] {
        std::fs::write(dir.path().join("input.pdf"), bytes).unwrap();
        let output = run(dir.path(), &["inspect", "input.pdf"]);
        assert!(output.status.success());
        assert!(json(&output)["input"].get("pdf_header").is_none());
    }
    std::fs::write(dir.path().join("input.pdf"), b"%PDF-1.7\n").unwrap();
    let output = run(dir.path(), &["--max-bytes", "5", "inspect", "input.pdf"]);
    assert_eq!(output.status.code(), Some(4));
    assert!(json(&output)["input"].get("pdf_header").is_none());
}

#[test]
fn pdf_keeps_probe_budget_and_hash_behavior() {
    let dir = tempfile::tempdir().unwrap();
    let mut bytes = vec![0; 20_000];
    bytes[..9].copy_from_slice(b"%PDF-1.7\n");
    std::fs::write(dir.path().join("input"), &bytes).unwrap();
    let output = run(dir.path(), &["inspect", "input", "--sha256"]);
    assert!(output.status.success());
    let report = json(&output);
    assert_eq!(report["input"]["bytes_probed"], 8192);
    assert_eq!(report["input"]["bytes_hashed"], bytes.len());
    assert_eq!(
        report["input"]["sha256"],
        fileforge_core::sha256_bytes(&bytes)
    );
    assert_eq!(report["input"]["pdf_header"]["declared_version"], "1.7");
}

#[test]
fn pdf_discovery_describes_evidence_without_claiming_extraction() {
    let dir = tempfile::tempdir().unwrap();
    let caps = json(&run(dir.path(), &["capabilities"]));
    let formats = json(&run(dir.path(), &["formats"]));
    assert_eq!(caps["pdf_inspection"], formats["pdf_inspection"]);
    for report in [&caps, &formats] {
        let pdf = &report["pdf_inspection"];
        assert_eq!(pdf["json_field"], "input.pdf_header");
        assert_eq!(pdf["max_prefix_bytes_examined"], 9);
        assert_eq!(
            pdf["version_scope"],
            "header_declaration_not_effective_document_version"
        );
        assert_eq!(pdf["statuses"].as_array().unwrap().len(), 4);
        for field in [
            "additional_reads",
            "document_validation",
            "text_extraction",
            "rendering",
            "encryption_or_active_content_checked",
        ] {
            assert_eq!(pdf[field], false);
        }
        // Header evidence still extracts nothing; text-layer reading is a
        // separate explicit route and is listed there.
        assert!(report["extraction_formats"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "pdf"));
        assert_eq!(pdf["text_layer_rendering"], false);
        assert_eq!(pdf["text_layer_ocr"], false);
    }
    assert!(caps["features"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v == "pdf_header_evidence"));
    assert!(formats["validation"].as_array().unwrap().is_empty());
    for command in ["capabilities", "formats"] {
        let output = Command::new(env!("CARGO_BIN_EXE_fileforge"))
            .arg(command)
            .output()
            .unwrap();
        assert!(output.status.success());
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(text.contains("header declaration evidence only"));
        assert!(
            text.contains("no PDF text extraction, rendering, document validation or safety scan")
        );
    }
}
