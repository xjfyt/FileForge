use fileforge_core::{sha256_bytes, standard_office_package};
use serde_json::{json, Value};
use std::{
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

struct Trial {
    root: tempfile::TempDir,
    out: PathBuf,
}

impl Trial {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let out = root.path().join("output");
        fs::create_dir(&out).unwrap();
        Self { root, out }
    }

    fn put(&self, path: &str, bytes: &[u8]) -> String {
        let path = self.root.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
        sha256_bytes(bytes)
    }

    fn run(&self, input: &str, from: &str, to: &str, extra: &[&str]) -> Value {
        let output = Command::new(env!("CARGO_BIN_EXE_fileforge"))
            .arg("--root")
            .arg(self.root.path())
            .args(["--json", "reformat", input, "--from", from, "--to", to])
            .arg("--output-dir")
            .arg(&self.out)
            .args(extra)
            .output()
            .unwrap();
        let receipt: Value =
            serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{output:?}"));
        assert_eq!(receipt["schema_version"], "1.0");
        assert_eq!(receipt["exit_code"], output.status.code().unwrap());
        receipt
    }

    fn output(&self, receipt: &Value, extension: &str) -> Vec<u8> {
        assert_eq!(receipt["status"], "success", "{receipt}");
        assert_eq!(receipt["engine"], "native");
        assert_eq!(receipt["output_format"], extension);
        assert_eq!(receipt["outputs"].as_array().unwrap().len(), 1);
        let artifact = &receipt["outputs"][0];
        let directory = Path::new(receipt["output_dir"].as_str().unwrap());
        let path = Path::new(artifact["path"].as_str().unwrap());
        assert_eq!(directory.parent().unwrap(), self.out);
        assert_eq!(path, directory.join(format!("document.{extension}")));
        let bytes = fs::read(path).unwrap();
        assert_eq!(artifact["size_bytes"], bytes.len());
        assert_eq!(artifact["sha256"], sha256_bytes(&bytes));
        assert_eq!(
            *receipt,
            serde_json::from_slice::<Value>(&fs::read(directory.join("manifest.json")).unwrap())
                .unwrap()
        );
        bytes
    }

    fn reject(&self, receipt: &Value, code: &str) {
        assert_eq!(receipt["status"], "failed", "{receipt}");
        assert_eq!(receipt["diagnostics"][0]["code"], code, "{receipt}");
        assert_eq!(receipt["outputs"], json!([]));
        assert_eq!(self.out.read_dir().unwrap().count(), 0);
    }
}

#[test]
fn markdown_ast_keeps_crlf_structure_and_binds_original_source() {
    let trial = Trial::new();
    let sha = trial.put("资料/报告.markdown", "\u{feff}# 标题\r\n\r\n内容。[^one]\r\n\r\n| A | B |\r\n| --- | --- |\r\n| 猫 | 狗 |\r\n\r\n[^one]: 脚注\r\n".as_bytes());
    let report = trial.run(
        "资料/报告.markdown",
        "md",
        "json",
        &["--profile", "miwork-pandoc", "--expect-sha256", &sha],
    );
    assert_eq!(report["input"]["sha256"], sha);
    assert_eq!(report["profile"], "miwork-pandoc");
    let document: Value = serde_json::from_slice(&trial.output(&report, "json")).unwrap();
    assert_eq!(document["pandoc-api-version"], json!([1, 23, 1, 2]));
    assert_eq!(document["blocks"][0]["t"], "Header");
    assert_eq!(document["blocks"][1]["c"][1]["t"], "Note");
    assert_eq!(document["blocks"][2]["t"], "Table");
}

#[test]
fn markdown_docx_embeds_a_confined_relative_image() {
    let trial = Trial::new();
    trial.put(
        "nested/fixtures/a 图.png",
        include_bytes!("fixtures/png/rgba-2x3.png"),
    );
    trial.put(
        "nested/input.md",
        b"# Hello\n\n![figure](fixtures/a%20%E5%9B%BE.png)\n",
    );
    let report = trial.run("nested/input.md", "md", "docx", &[]);
    let bytes = trial.output(&report, "docx");
    assert_eq!(standard_office_package(&bytes).unwrap(), Some("docx"));
    assert!(bytes
        .windows(b"word/media/".len())
        .any(|part| part == b"word/media/"));
    assert_eq!(report["losses"], json!([]));
    assert_eq!(report["resource_reads"], json!(["fixtures/a 图.png"]));
    assert_eq!(report["missing_resources"], json!([]));
}

#[test]
fn missing_image_is_a_loss_and_does_not_hide_the_source_text() {
    let trial = Trial::new();
    trial.put(
        "input.md",
        b"Hello\n\n![unavailable](assets/%E5%9B%BE.png)\n\n![blocked](~$temporary.png)\n",
    );
    trial.put(
        "~$temporary.png",
        include_bytes!("fixtures/png/rgba-2x3.png"),
    );
    let report = trial.run("input.md", "md", "docx", &[]);
    let bytes = trial.output(&report, "docx");
    assert_eq!(standard_office_package(&bytes).unwrap(), Some("docx"));
    assert_eq!(
        report["losses"][0]["code"],
        "reformat_native_resource_unavailable"
    );
    assert_eq!(report["missing_resources"], json!(["assets/图.png"]));
    assert!(!bytes
        .windows(b"word/media/".len())
        .any(|part| part == b"word/media/"));
}

#[test]
fn denied_resources_and_wrong_revision_publish_nothing() {
    let trial = Trial::new();
    for path in ["%2E%2E/picture.png", "https://example.invalid/picture.png"] {
        trial.put("nested/input.md", format!("![figure]({path})\n").as_bytes());
        trial.reject(
            &trial.run("nested/input.md", "md", "docx", &[]),
            "reformat_native_resource_denied",
        );
    }
    trial.put("input.md", b"# Hello\n");
    trial.reject(
        &trial.run(
            "input.md",
            "md",
            "docx",
            &["--expect-sha256", &"0".repeat(64)],
        ),
        "document_source_changed",
    );
    trial.reject(
        &trial.run("input.md", "md", "docx", &["--max-bytes", "1"]),
        "security_rejected",
    );
}

#[test]
fn html_profiles_keep_literal_txt_and_legacy_fragment_distinct() {
    let trial = Trial::new();
    trial.put("input.txt", "# 字面标题\n\n*正文*\n".as_bytes());
    let report = trial.run("input.txt", "txt", "html", &[]);
    let standalone = String::from_utf8(trial.output(&report, "html")).unwrap();
    assert!(standalone.starts_with("<!DOCTYPE html>"));
    assert!(standalone.contains("# 字面标题"));
    assert!(standalone.contains("*正文*"));
    let report = trial.run("input.txt", "txt", "html", &["--profile", "miwork-pandoc"]);
    let fragment = String::from_utf8(trial.output(&report, "html")).unwrap();
    assert!(fragment.starts_with("<h1"));
    assert!(fragment.contains("<em>正文</em>"));
}

#[test]
fn miwork_html_math_uses_managed_pandoc_plain_html() {
    let trial = Trial::new();
    trial.put("input.md", b"The value is $x^2$.\n");
    let report = trial.run("input.md", "md", "html", &["--profile", "miwork-pandoc"]);
    let html = String::from_utf8(trial.output(&report, "html")).unwrap();
    assert!(html
        .replace('\n', " ")
        .contains(r#"<span class="math inline"><em>x</em><sup>2</sup></span>"#));

    let report = trial.run("input.md", "md", "html", &[]);
    let html = String::from_utf8(trial.output(&report, "html")).unwrap();
    assert!(html.contains("<math"));
}

#[test]
fn docx_reports_reading_order_for_vml_textbox_before_anchor_text() {
    let trial = Trial::new();
    trial.put(
        "before.docx",
        include_bytes!("fixtures/markup/vml-before-anchor.docx"),
    );
    let report = trial.run("before.docx", "docx", "md", &["--profile", "miwork-pandoc"]);
    let text = String::from_utf8(trial.output(&report, "md")).unwrap();
    assert!(text.find("Anchor text").unwrap() < text.find("Box text").unwrap());
    assert_eq!(
        report["losses"][0]["code"],
        "reformat_native_vml_textbox_reading_order"
    );

    trial.put(
        "after.docx",
        include_bytes!("fixtures/markup/vml-after-anchor.docx"),
    );
    let report = trial.run("after.docx", "docx", "md", &["--profile", "miwork-pandoc"]);
    trial.output(&report, "md");
    assert_eq!(report["losses"], json!([]));
}

fn text_layer_pdf() -> String {
    let content = "BT /F1 12 Tf 20 40 Td (Literal source text) Tj ET";
    let stream = format!(
        "<< /Length {} >>\nstream\n{content}\nendstream",
        content.len()
    );
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Count 1 /Kids [3 0 R] >>",
        "<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>",
        &stream,
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
    ];
    let mut pdf = String::from("%PDF-1.7\n");
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        writeln!(pdf, "{} 0 obj\n{object}\nendobj", index + 1).unwrap();
    }
    let startxref = pdf.len();
    pdf.push_str("xref\n0 6\n0000000000 65535 f \n");
    for offset in offsets {
        writeln!(pdf, "{offset:010} 00000 n ").unwrap();
    }
    write!(
        pdf,
        "trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{startxref}\n%%EOF\n"
    )
    .unwrap();
    pdf
}

#[test]
fn rtf_and_text_layer_pdf_use_existing_profile_and_fidelity_contracts() {
    let trial = Trial::new();
    trial.put("input.rtf", b"{\\rtf1\\ansi Hello \\b bold\\b0.}");
    let report = trial.run("input.rtf", "rtf", "txt", &[]);
    assert_eq!(
        String::from_utf8(trial.output(&report, "txt")).unwrap(),
        "Hello bold.\n"
    );
    trial.put("input.pdf", text_layer_pdf().as_bytes());
    let report = trial.run("input.pdf", "pdf", "docx", &[]);
    let bytes = trial.output(&report, "docx");
    assert_eq!(standard_office_package(&bytes).unwrap(), Some("docx"));
    assert_eq!(report["fidelity"], "stored_pdf_text_only_no_layout");
    assert!(report["pdf_page_count"].as_u64().unwrap() > 0);
}

#[test]
fn rtf_decodes_legacy_code_pages_and_reports_stored_text_only() {
    let trial = Trial::new();
    for (input, decoded) in [
        (
            br"{\rtf1\ansi\ansicpg936 \'d6\'d0\'ce\'c4}".as_slice(),
            "中文",
        ),
        (
            br"{\rtf1\ansi\ansicpg950 \'a4\'a4\'a4\'e5}".as_slice(),
            "中文",
        ),
        (
            br"{\rtf1\ansi\ansicpg949 \'c7\'d1\'b1\'db}".as_slice(),
            "한글",
        ),
        (
            br"{\rtf1\ansi\ansicpg932 \'93\'8c\'8b\'9e}".as_slice(),
            "東京",
        ),
    ] {
        trial.put("input.rtf", input);
        let report = trial.run("input.rtf", "rtf", "txt", &[]);
        assert_eq!(
            String::from_utf8(trial.output(&report, "txt"))
                .unwrap()
                .trim(),
            decoded
        );
        assert_eq!(report["fidelity"], "stored_rtf_text_only_no_layout");
        assert_eq!(
            report["losses"][0]["code"],
            "reformat_native_rtf_stored_text_only"
        );
    }

    // A declaration alone is not a formatting loss if the author stored Unicode escapes.
    trial.put(
        "unicode.rtf",
        br"{\rtf1\ansi\ansicpg936\uc1 \b \u20013?\u25991?\b0}",
    );
    let report = trial.run(
        "unicode.rtf",
        "rtf",
        "html",
        &["--profile", "miwork-pandoc"],
    );
    assert!(String::from_utf8(trial.output(&report, "html"))
        .unwrap()
        .contains("<strong>中文</strong>"));
    assert_eq!(report["losses"], json!([]));
}

#[test]
fn rtf_rejects_unknown_and_malformed_code_pages_without_publishing() {
    let trial = Trial::new();
    for input in [
        br"{\rtf1\ansi\ansicpg11111 \'d6\'d0}".as_slice(),
        br"{\rtf1\ansi\ansicpg936 \'d6}".as_slice(),
    ] {
        trial.put("input.rtf", input);
        trial.reject(
            &trial.run("input.rtf", "rtf", "docx", &[]),
            "unsupported_rtf",
        );
    }
}
