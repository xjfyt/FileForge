#![cfg(any(unix, windows))]

use serde_json::{json, Value};
use std::{path::Path, process::Command};

fn run(root: &Path, arguments: &[&str]) -> (i32, Value) {
    let output = Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .arg("--root")
        .arg(root)
        .arg("--json")
        .args(arguments)
        .output()
        .unwrap();
    assert!(output.stderr.is_empty());
    (
        output.status.code().unwrap(),
        serde_json::from_slice(&output.stdout).unwrap(),
    )
}

#[test]
fn document_info_reports_verified_count_and_samples_without_document_text() {
    let root = tempfile::tempdir().unwrap();
    let pdf =
        include_bytes!("../../../experiments/extraction-supervisor/tests/fixtures/sample.pdf");
    std::fs::write(root.path().join("sample.bin"), pdf).unwrap();

    let (code, metadata) = run(root.path(), &["document-info", "sample.bin"]);
    assert_eq!(code, 0);
    assert_eq!(metadata["input"]["bytes_probed"], pdf.len());
    assert_eq!(
        metadata["document_info"]["pagination"],
        json!({"count":1, "basis":"verified_page_tree"})
    );
    assert_eq!(metadata["document_info"]["coverage"], "metadata_only");
    assert_eq!(metadata["document_info"]["sampled_pages"], json!([]));

    let (code, sample) = run(
        root.path(),
        &["document-info", "sample.bin", "--sample-pages", "1"],
    );
    assert_eq!(code, 0);
    assert_eq!(sample["document_info"]["coverage"], "sample_only");
    assert_eq!(
        sample["document_info"]["sampled_pages"],
        json!([{"page":1, "status":"has_stored_text"}])
    );
    assert!(!sample.to_string().contains("MARKER_PDF_731"));
    assert_eq!(sample["outputs"], json!([]));

    let (code, invalid) = run(
        root.path(),
        &["document-info", "sample.bin", "--sample-pages", "2"],
    );
    assert_eq!(code, 2);
    assert!(invalid["document_info"].is_null());
    assert_eq!(
        invalid["diagnostics"][0]["code"],
        "invalid_pdf_page_selection"
    );

    let (code, capabilities) = run(root.path(), &["capabilities"]);
    assert_eq!(code, 0);
    assert_eq!(
        capabilities["workflow_routing"]["document_metadata"],
        "document-info"
    );
    assert_eq!(
        capabilities["document_info"]["metadata_decodes_page_content"],
        false
    );
}

#[test]
fn pdf_read_can_bind_to_the_bytes_used_for_metadata() {
    let root = tempfile::tempdir().unwrap();
    let pdf =
        include_bytes!("../../../experiments/extraction-supervisor/tests/fixtures/sample.pdf");
    let input = root.path().join("source.pdf");
    std::fs::write(&input, pdf).unwrap();
    let (exit, info) = run(root.path(), &["document-info", "source.pdf", "--sha256"]);
    assert_eq!(exit, 0);
    let digest = info["input"]["sha256"].as_str().unwrap();
    assert_eq!(digest, fileforge_core::sha256_bytes(pdf));
    assert_eq!(info["input"]["bytes_hashed"], pdf.len());
    let args = [
        "document",
        "source.pdf",
        "--sections-only",
        "--pages",
        "1",
        "--expect-sha256",
        digest,
    ];
    let (exit, read) = run(root.path(), &args);
    assert_eq!(exit, 0);
    assert_eq!(read["input"]["sha256"], digest);
    assert_eq!(read["pages_selected"], json!([1]));
    let mut revised = pdf.to_vec();
    revised.push(b'\n');
    std::fs::write(&input, revised).unwrap();
    let (exit, rejected) = run(root.path(), &args);
    assert_eq!(exit, 2);
    assert_eq!(
        rejected["diagnostics"][0]["code"],
        "document_source_changed"
    );
    assert_eq!(rejected["sections"], json!([]));
}

#[test]
fn selected_pdf_sections_omit_duplicate_aggregate_text() {
    let root = tempfile::tempdir().unwrap();
    let pdf =
        include_bytes!("../../../experiments/extraction-supervisor/tests/fixtures/sample.pdf");
    std::fs::write(root.path().join("sample.pdf"), pdf).unwrap();
    std::fs::write(root.path().join("sample.txt"), "sample").unwrap();
    let (code, report) = run(
        root.path(),
        &[
            "document",
            "sample.pdf",
            "--pages",
            "1",
            "--sections-only",
            "--allow-partial-pdf-pages",
        ],
    );
    assert_eq!(code, 0);
    assert_eq!(report["text_representation"], "sections_only");
    assert_eq!(report["text"], "");
    assert_eq!(report["pages_selected"], json!([1]));
    assert_eq!(report["sections"][0]["name"], "Page 1");
    let text = report["sections"][0]["text"].as_str().unwrap();
    assert!(text.contains("MARKER_PDF_731"));
    assert_eq!(report["text_chars"], text.chars().count());

    let (code, wrong_format) = run(root.path(), &["document", "sample.txt", "--sections-only"]);
    assert_eq!(code, 2);
    assert_eq!(wrong_format["diagnostics"][0]["code"], "invalid_arguments");
}
