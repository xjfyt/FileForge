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

fn grid_fixture() -> Vec<u8> {
    let grid = concat!(
        "q 1 0 0 1 10 20 cm\n",
        // Outer box and middle horizontal. The upper cell spans two columns.
        "0 0 200 60 re S 0 30 m 200 30 l S\n",
        // The bottom divider is a thin filled rectangle.
        "99.75 0 0.5 30 re f\n",
        "BT /F1 12 Tf 1 0 0 1 8 42 Tm (Quote) Tj ET\n",
        "BT /F1 12 Tf 1 0 0 1 8 13 Tm (Item) Tj ET\n",
        "BT /F1 12 Tf 1 0 0 1 108 13 Tm [(12) (.) (50)] TJ ET Q\n",
        "BT /F1 12 Tf 1 0 0 1 30 120 Tm (\x60\x60\x60\x60 <img src=x> \\000) Tj ET",
    );
    grid_fixture_with_contents(grid)
}

fn grid_fixture_with_contents(grid: &str) -> Vec<u8> {
    let stream = format!("<< /Length {} >>\nstream\n{grid}\nendstream", grid.len());
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /Resources << /Font << /F1 6 0 R >> >> >>",
        "<< /Type /Page /Parent 2 0 R >>",
        "<< /Type /Page /Parent 2 0 R /Contents 5 0 R >>",
        &stream,
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    ];
    let mut out = String::from("%PDF-1.7\n");
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.push_str(&format!("{} 0 obj\n{object}\nendobj\n", i + 1));
    }
    let xref = out.len();
    out.push_str("xref\n0 7\n0000000000 65535 f \n");
    for offset in offsets {
        out.push_str(&format!("{offset:010} 00000 n \n"));
    }
    out.push_str(&format!(
        "trailer\n<< /Root 1 0 R /Size 7 >>\nstartxref\n{xref}\n%%EOF\n"
    ));
    out.into_bytes()
}

#[test]
fn pdf_tables_are_opt_in_and_keep_source_page_cells_and_spans() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("grid.pdf"), grid_fixture()).unwrap();
    let args = ["extract", "grid.pdf", "--format", "pdf"];
    let full = json(&run(dir.path(), &args));
    assert!(full["document"].get("tables").is_none());
    assert_eq!(
        full["document"]["pages_needing_ocr"],
        serde_json::json!([1])
    );
    let mut selected = args.to_vec();
    selected.extend(["--pdf-tables", "--pages", "2"]);
    let output = run(dir.path(), &selected);
    assert!(output.status.success());
    let report = json(&output);
    assert_eq!(report["document"]["text"], full["document"]["text"]);
    assert_eq!(report["document"]["page_count"], 2);
    assert_eq!(
        report["document"]["tables"],
        serde_json::json!([
            {"page":2,"rows":2,"columns":2,"cells":[
                {"row":1,"column":1,"row_span":1,"column_span":2,"text":"Quote"},
                {"row":2,"column":1,"row_span":1,"column_span":1,"text":"Item"},
                {"row":2,"column":2,"row_span":1,"column_span":1,"text":"12.50"}
            ]}
        ])
    );
    selected.extend(["--to", "md"]);
    assert_eq!(run(dir.path(), &selected).status.code(), Some(2));
}

#[test]
fn pdf_tables_recover_a_single_row_of_adjacent_painted_cells() {
    let dir = tempfile::tempdir().unwrap();
    let run_text = concat!(
        "BT /F1 12 Tf 10 14 Td (Item) Tj ET\n",
        "BT /F1 12 Tf 185 14 Td (42) Tj ET\n",
    );
    let row = concat!(
        "0.8 g 0 5 100 24 re f\n",
        "100 5 60 24.01 re f\n",
        "159.99 5 80 24 re f\n",
    );
    let path = dir.path().join("painted.pdf");
    let extract = |painting: &str, text: &str| {
        std::fs::write(
            &path,
            grid_fixture_with_contents(&format!("{painting}{text}")),
        )
        .unwrap();
        let output = run(
            dir.path(),
            &["extract", "painted.pdf", "--format", "pdf", "--pdf-tables"],
        );
        assert!(output.status.success(), "{}", json(&output));
        json(&output)["document"].clone()
    };

    let positive = extract(row, run_text);
    assert_eq!(
        positive["tables"],
        serde_json::json!([{
            "page":2,"rows":1,"columns":3,"cells":[
                {"row":1,"column":1,"row_span":1,"column_span":1,"text":"Item"},
                {"row":1,"column":2,"row_span":1,"column_span":1,"text":""},
                {"row":1,"column":3,"row_span":1,"column_span":1,"text":"42"}
            ]
        }])
    );
    for (painting, text) in [
        ("", run_text),
        (
            "0 5 80 24 re f 100 5 60 24 re f 170 5 70 24 re f\n",
            run_text,
        ),
        (
            "0 5 110 24 re f 100 5 60 24 re f 160 5 80 24 re f\n",
            run_text,
        ),
        ("0 5 100 24 re 100 5 60 24 re 160 5 80 24 re f\n", run_text),
        (&format!("q 0 0 50 50 re W n {row}Q\n"), run_text),
        (row, "BT /F1 12 Tf 185 14 Td (Item) Tj ET"),
    ] {
        let rejected = extract(painting, text);
        assert!(
            rejected["tables"].as_array().unwrap().is_empty(),
            "{painting}"
        );
        assert!(rejected["text"].as_str().unwrap().contains("Item"));
    }
    extract(row, run_text);
    let output_root = dir.path().canonicalize().unwrap();
    let output = run(
        dir.path(),
        &[
            "pdf-tables-xlsx",
            "painted.pdf",
            "--pages",
            "2",
            "--output-root",
            output_root.to_str().unwrap(),
            "--output",
            "painted.xlsx",
        ],
    );
    let receipt = json(&output);
    if !dir.path().join("painted.xlsx").exists() {
        assert_eq!(receipt["diagnostics"][0]["code"], "output_unsupported");
        return;
    }
    let metadata = &receipt["conversion"]["sheets"][0];
    assert_eq!(metadata["source_page"], 2);
    assert_eq!(metadata["rows"], 1);
    assert_eq!(metadata["columns"], 3);
    let workbook = json(&run(
        dir.path(),
        &["extract", "painted.xlsx", "--format", "xlsx"],
    ));
    let cell_values: Vec<_> = workbook["workbook"]["sheets"][0]["cells"]
        .as_array()
        .unwrap()
        .iter()
        .map(|cell| cell["value"]["value"].as_str().unwrap())
        .collect();
    assert_eq!(cell_values, ["Item", "", "42"]);
}

#[test]
fn pdf_tables_xlsx_preserves_selected_page_and_merged_geometry() {
    let dir = tempfile::tempdir().unwrap();
    let output_root = dir.path().canonicalize().unwrap();
    let input = dir.path().join("grid.pdf");
    let fixture = grid_fixture();
    std::fs::write(&input, &fixture).unwrap();
    let export = |pages| {
        run(
            dir.path(),
            &[
                "pdf-tables-xlsx",
                "grid.pdf",
                "--pages",
                pages,
                "--output-root",
                output_root.to_str().unwrap(),
                "--output",
                "grid.xlsx",
            ],
        )
    };
    let no_table = json(&export("1"));
    assert_eq!(no_table["exit_code"], 3);
    assert!(no_table["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["code"] == "pdf_no_ruled_tables"));
    assert_eq!(json(&export("3"))["exit_code"], 2);
    assert!(!dir.path().join("grid.xlsx").exists());

    let receipt = json(&export("2"));
    let workbook = dir.path().join("grid.xlsx");
    if !workbook.exists() {
        // The same output contract as convert; unsupported filesystems fail closed.
        assert_eq!(receipt["exit_code"], 3, "{receipt}");
        assert!(
            receipt["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .any(|d| d["code"] == "output_unsupported"),
            "{receipt}"
        );
        return;
    }
    assert_eq!(
        receipt["conversion"]["sheets"][0]["source_page"], 2,
        "{receipt}"
    );
    let artifact = std::fs::read(workbook).unwrap();
    assert_eq!(
        receipt["publication"]["sha256"],
        fileforge_core::sha256_bytes(&artifact)
    );
    let readback = json(&run(
        dir.path(),
        &["extract", "grid.xlsx", "--format", "xlsx"],
    ));
    let sheet = &readback["workbook"]["sheets"][0];
    assert_eq!(sheet["name"], "Table 1", "{readback}");
    assert_eq!(sheet["merged_ranges"][0]["end_column"], 2);
    assert_eq!(sheet["cells"][2]["value"]["value"], "12.50", "{readback}");
    let collision = json(&export("2"));
    assert!(
        collision["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == "output_exists"),
        "{collision}"
    );
    assert_eq!(
        std::fs::read(dir.path().join("grid.xlsx")).unwrap(),
        artifact
    );
    assert_eq!(std::fs::read(input).unwrap(), fixture);
}

#[test]
fn pdf_markdown_preserves_page_locations_as_literal_text() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("grid.pdf"), grid_fixture()).unwrap();
    let args = ["extract", "grid.pdf", "--format", "pdf", "--to", "md"];
    let all = json(&run(dir.path(), &args));
    let text = all["markdown"].as_str().unwrap();
    assert_eq!(all["output_format"], "markdown");
    assert!(text
        .starts_with("## Page 1\n\n<!-- No stored text; OCR may be needed. -->\n\n## Page 2\n\n"));
    assert!(text.contains("\x60\x60\x60\x60\x60\n"));
    assert!(text.contains("<img src=x> \\u{0000}"));
    assert_eq!(
        all["output_sha256"],
        fileforge_core::sha256_bytes(text.as_bytes())
    );
    let mut selected = args.to_vec();
    selected.extend(["--pages", "2"]);
    let one = json(&run(dir.path(), &selected));
    assert!(one["markdown"]
        .as_str()
        .unwrap()
        .starts_with("## Page 2\n\n"));
    let raw = Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .arg("--root")
        .arg(dir.path())
        .args(args)
        .output()
        .unwrap();
    assert!(raw.status.success());
    assert_eq!(raw.stdout, text.as_bytes());
    assert!(String::from_utf8(raw.stderr)
        .unwrap()
        .contains("pdf_pages_need_ocr"));
}

#[test]
fn pdf_open_rules_are_not_promoted_to_a_table_and_limits_keep_body_text() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("grid.pdf");
    let mut fixture = grid_fixture();
    let stroke = fixture
        .windows(b"200 60 re S".len())
        .position(|w| w == b"200 60 re S")
        .unwrap();
    fixture[stroke + b"200 60 re ".len()] = b'n';
    std::fs::write(&file, fixture).unwrap();
    let args = ["extract", "grid.pdf", "--format", "pdf", "--pdf-tables"];
    let open = json(&run(dir.path(), &args));
    assert!(open["document"]["tables"].as_array().unwrap().is_empty());
    assert!(open["document"]["text"].as_str().unwrap().contains("12.50"));

    let mut fixture = grid_fixture();
    let section = fixture
        .windows(b"q 1 0 0 1 10 20 cm".len())
        .position(|w| w == b"q 1 0 0 1 10 20 cm")
        .unwrap();
    let nested = "q ".repeat(40);
    fixture[section..section + nested.len()].copy_from_slice(nested.as_bytes());
    std::fs::write(&file, fixture).unwrap();
    let limited = json(&run(dir.path(), &args));
    assert!(limited["document"]["tables"].as_array().unwrap().is_empty());
    assert_eq!(
        limited["document"]["table_pages_limited"],
        serde_json::json!([2])
    );
    assert!(limited["document"]["text"]
        .as_str()
        .unwrap()
        .contains("12.50"));
}
