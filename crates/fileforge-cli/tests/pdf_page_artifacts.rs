#![cfg(any(unix, windows))]

use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output};

fn fixture(count: usize) -> Vec<u8> {
    let kids = (0..count)
        .map(|index| format!("{} 0 R", index * 2 + 4))
        .collect::<Vec<_>>()
        .join(" ");
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        format!("<< /Type /Pages /Count {count} /Kids [{kids}] >>"),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
    ];
    for index in 0..count {
        let stream = index * 2 + 5;
        objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /Font << /F1 3 0 R >> >> /Contents {stream} 0 R >>"));
        let content = format!(
            "BT /F1 12 Tf 2 25 Td (SOURCE-PAGE-{:03}) Tj ET\n",
            index + 1
        );
        objects.push(format!(
            "<< /Length {} >>\nstream\n{content}endstream",
            content.len()
        ));
    }
    let mut pdf = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        write!(pdf, "{} 0 obj\n{object}\nendobj\n", index + 1).unwrap();
    }
    let xref = pdf.len();
    write!(pdf, "xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).unwrap();
    for offset in offsets {
        writeln!(pdf, "{offset:010} 00000 n ").unwrap();
    }
    write!(
        pdf,
        "trailer\n<< /Root 1 0 R /Size {} >>\nstartxref\n{xref}\n%%EOF\n",
        objects.len() + 1
    )
    .unwrap();
    pdf
}

fn cli(root: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_fileforge"));
    command.arg("--root").arg(root).arg("--json");
    command
}

fn report(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|err| {
        panic!(
            "invalid JSON: {err}; stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

#[test]
fn page_artifact_limits_and_slice_are_discoverable() {
    let root = tempfile::tempdir().unwrap();
    let output = cli(root.path()).arg("capabilities").output().unwrap();
    assert!(output.status.success());
    let value = report(&output);
    assert_eq!(value["rendering"]["max_selected_pages"], 256);
    assert_eq!(value["rendering"]["max_source_pdf_pages"], 5000);
    assert_eq!(value["pdf_slice"]["backend"], "qpdf");
    assert_eq!(value["pdf_slice"]["automatic_fallback"], false);
    assert_eq!(value["batch_render"]["backend"], "poppler");
    assert_eq!(value["batch_render"]["max_jobs"], 2);
}

#[test]
#[ignore = "set FILEFORGE_TEST_POPPLER_BIN to a directory containing pdfinfo and pdftoppm"]
fn batch_render_reports_mixed_results_and_only_publishes_selected_pages() {
    let root = tempfile::tempdir().unwrap();
    let output_dir = root.path().join("output");
    fs::create_dir(&output_dir).unwrap();
    let input = fixture(3);
    fs::write(root.path().join("first.pdf"), &input).unwrap();
    fs::write(root.path().join("too-short.pdf"), fixture(1)).unwrap();
    fs::write(root.path().join("second.pdf"), &input).unwrap();
    let poppler = std::env::var_os("FILEFORGE_TEST_POPPLER_BIN").expect("Poppler path");
    let render = |pages: &str| {
        cli(root.path())
            .args([
                "batch-render",
                "first.pdf",
                "too-short.pdf",
                "second.pdf",
                "--trusted-input",
            ])
            .arg("--output-dir")
            .arg(&output_dir)
            .arg("--poppler-bin")
            .arg(&poppler)
            .args(["--pages", pages, "--max-side", "64", "--jobs", "2"])
            .output()
            .unwrap()
    };
    assert_eq!(render("all").status.code(), Some(2));
    assert_eq!(render("2,2").status.code(), Some(2));
    assert_eq!(fs::read_dir(&output_dir).unwrap().count(), 0);
    let output = render("2");
    assert_eq!(output.status.code(), Some(5));
    let value = report(&output);
    assert_eq!(value["status"], "partial");
    let reports = value["reports"].as_array().unwrap();
    assert_eq!(reports.len(), 3);
    for (index, item) in reports.iter().enumerate() {
        assert_eq!(item["index"], index);
    }
    assert_eq!(reports[0]["report"]["input"]["path"], "first.pdf");
    assert_eq!(reports[1]["report"]["exit_code"], 2);
    assert_eq!(reports[1]["report"]["outputs"], serde_json::json!([]));
    assert_eq!(reports[2]["report"]["input"]["path"], "second.pdf");
    for index in [0, 2] {
        assert_eq!(
            reports[index]["report"]["pages_selected"],
            serde_json::json!([2])
        );
        assert_eq!(reports[index]["report"]["outputs"][0]["source_page"], 2);
    }
    assert_ne!(
        reports[0]["report"]["output_dir"],
        reports[2]["report"]["output_dir"]
    );
    assert_eq!(fs::read_dir(&output_dir).unwrap().count(), 2);
}

#[test]
#[ignore = "set FILEFORGE_TEST_POPPLER_BIN to a directory containing pdfinfo and pdftoppm"]
fn render_one_late_page_preserves_source_number_and_rejects_invalid_ranges() {
    let root = tempfile::tempdir().unwrap();
    let output_dir = root.path().join("output");
    fs::create_dir(&output_dir).unwrap();
    let input = fixture(257);
    fs::write(root.path().join("input.pdf"), &input).unwrap();
    let poppler = std::env::var_os("FILEFORGE_TEST_POPPLER_BIN").expect("Poppler path");
    let digest = fileforge_core::sha256_bytes(&input);
    let render = |pages: &str, expected: &str| {
        cli(root.path())
            .args([
                "render",
                "input.pdf",
                "--backend",
                "poppler",
                "--trusted-input",
            ])
            .arg("--output-dir")
            .arg(&output_dir)
            .arg("--poppler-bin")
            .arg(&poppler)
            .args(["--expect-sha256", expected])
            .args(["--pages", pages, "--max-side", "64"])
            .output()
            .unwrap()
    };
    let output = render("257", &digest);
    assert!(output.status.success(), "{}", report(&output));
    let json = report(&output);
    assert_eq!(json["page_count"], 257);
    assert_eq!(json["pages_selected"], serde_json::json!([257]));
    assert_eq!(json["outputs"][0]["source_page"], 257);
    assert_eq!(json["outputs"].as_array().unwrap().len(), 1);
    assert_eq!(render("all", &digest).status.code(), Some(4));
    assert_eq!(render("258", &digest).status.code(), Some(2));
    let stale = render("257", &"0".repeat(64));
    assert_eq!(stale.status.code(), Some(2));
    assert_eq!(
        report(&stale)["diagnostics"][0]["code"],
        "document_source_changed"
    );
    assert_eq!(fs::read_dir(&output_dir).unwrap().count(), 1);
    assert_eq!(fs::read(root.path().join("input.pdf")).unwrap(), input);
}

#[test]
#[ignore = "set FILEFORGE_TEST_POPPLER_BIN and FILEFORGE_TEST_QPDF_EXE to local tools"]
fn slice_copies_only_selected_pages_in_source_order() {
    let root = tempfile::tempdir().unwrap();
    let output_dir = root.path().join("output");
    fs::create_dir(&output_dir).unwrap();
    let input = fixture(3);
    fs::write(root.path().join("input.pdf"), &input).unwrap();
    let poppler = std::env::var_os("FILEFORGE_TEST_POPPLER_BIN").expect("Poppler path");
    let qpdf = std::env::var_os("FILEFORGE_TEST_QPDF_EXE").expect("qpdf path");
    let digest = fileforge_core::sha256_bytes(&input);
    let slice = |pages: &str, expected: &str| {
        cli(root.path())
            .args(["pdf-slice", "input.pdf", "--trusted-input"])
            .arg("--output-dir")
            .arg(&output_dir)
            .arg("--poppler-bin")
            .arg(&poppler)
            .arg("--qpdf-exe")
            .arg(&qpdf)
            .args(["--expect-sha256", expected])
            .args(["--pages", pages])
            .output()
            .unwrap()
    };
    let output = slice("3,1", &digest);
    assert!(output.status.success(), "{}", report(&output));
    let json = report(&output);
    assert_eq!(json["page_count"], 3);
    assert_eq!(json["output_page_count"], 2);
    assert_eq!(
        json["page_map"],
        serde_json::json!([
            {"source_page": 1, "output_page": 1},
            {"source_page": 3, "output_page": 2}
        ])
    );
    let job = Path::new(json["output_dir"].as_str().unwrap());
    let manifest: Value =
        serde_json::from_slice(&fs::read(job.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest, json);
    let output = cli(job)
        .args(["document", "selected.pdf"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", report(&output));
    let json = report(&output);
    let text = json["text"].as_str().unwrap();
    assert!(text.find("SOURCE-PAGE-001").unwrap() < text.find("SOURCE-PAGE-003").unwrap());
    assert!(!text.contains("SOURCE-PAGE-002"));
    for invalid in ["4", "1,1", "all"] {
        assert_eq!(slice(invalid, &digest).status.code(), Some(2));
    }
    let stale = slice("3", &"0".repeat(64));
    assert_eq!(stale.status.code(), Some(2));
    assert_eq!(
        report(&stale)["diagnostics"][0]["code"],
        "document_source_changed"
    );
    assert_eq!(fs::read_dir(&output_dir).unwrap().count(), 1);
    assert_eq!(fs::read(root.path().join("input.pdf")).unwrap(), input);
}
