//! Cross-workflow regression tests: compatibility must not drift between readers,
//! converters and original embedded-image exports.
use crate::{
    docx_image, ooxml_compat::OoxmlCompatibility, pptx_image, xlsx, Policy, PolicyOptions,
};
use std::{collections::BTreeMap, path::Path};

fn archive(parts: &BTreeMap<String, Vec<u8>>) -> Vec<u8> {
    let entries: Vec<_> = parts
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    crate::testzip::package(&entries)
}
fn lossy(root: &Path) -> Policy {
    Policy::with_options(
        root,
        64 * 1024 * 1024,
        PolicyOptions {
            ooxml_compatibility: OoxmlCompatibility::Lossy,
            ..PolicyOptions::default()
        },
    )
    .unwrap()
}

#[test]
fn original_image_export_honors_the_same_explicit_compatibility_policy() {
    type Case = (
        &'static str,
        &'static [u8],
        &'static str,
        &'static str,
        &'static str,
    );
    let cases: [Case; 2] = [
        (
            "docx",
            include_bytes!("../tests/fixtures/python-docx-inline-pictures.docx"),
            "word/document.xml",
            "<w:body>",
            "<w:body><w:p><w:pPr><w:rPr/></w:pPr></w:p>",
        ),
        (
            "pptx",
            include_bytes!("../tests/fixtures/picture-reference.pptx"),
            "ppt/presentation.xml",
            "</p:presentation>",
            "<p:extLst/></p:presentation>",
        ),
    ];
    for (format, fixture, part, before, after) in cases {
        let dir = tempfile::tempdir().unwrap();
        let mut parts = xlsx::decode_parts(fixture).unwrap();
        let xml = String::from_utf8(parts[part].clone()).unwrap();
        assert!(xml.contains(before));
        parts.insert(part.into(), xml.replacen(before, after, 1).into_bytes());
        let bytes = archive(&parts);
        std::fs::write(dir.path().join("source"), &bytes).unwrap();
        let strict = Policy::new(dir.path(), 64 * 1024 * 1024).unwrap();
        let compatible = lossy(dir.path());
        let (rejected, exported, metadata_part) = if format == "docx" {
            let rejected = docx_image::extract(&strict, Path::new("source"), 1);
            assert!(rejected.bytes.is_none());
            let out = docx_image::extract(&compatible, Path::new("source"), 1);
            (
                rejected.report,
                (out.report, out.bytes),
                out.metadata.map(|m| m.source_part),
            )
        } else {
            let rejected = pptx_image::extract(&strict, Path::new("source"), 1);
            assert!(rejected.bytes.is_none());
            let out = pptx_image::extract(&compatible, Path::new("source"), 1);
            (
                rejected.report,
                (out.report, out.bytes),
                out.metadata.map(|m| m.source_part),
            )
        };
        assert_ne!(rejected.exit_code, 0);
        assert_eq!(exported.0.exit_code, 0, "{:?}", exported.0.diagnostics);
        assert_eq!(exported.0.fidelity, "lossy_partial_content");
        assert!(!exported.0.losses.is_empty());
        assert_eq!(
            exported.1.as_deref(),
            Some(parts[&metadata_part.unwrap()].as_slice())
        );
        assert_eq!(std::fs::read(dir.path().join("source")).unwrap(), bytes);
    }
}

#[test]
fn pptx_html_and_markdown_keep_the_extraction_loss_declaration() {
    let dir = tempfile::tempdir().unwrap();
    let mut parts =
        xlsx::decode_parts(include_bytes!("../tests/fixtures/picture-reference.pptx")).unwrap();
    let xml = String::from_utf8(parts["ppt/presentation.xml"].clone()).unwrap();
    parts.insert(
        "ppt/presentation.xml".into(),
        xml.replace("</p:presentation>", "<p:extLst/></p:presentation>")
            .into_bytes(),
    );
    std::fs::write(dir.path().join("source"), archive(&parts)).unwrap();
    let policy = lossy(dir.path());
    let selection = crate::pptx::Selection::default();
    for (report, content) in [
        crate::pptx_html::convert(&policy, Path::new("source"), &selection),
        crate::pptx_markdown::convert(&policy, Path::new("source"), &selection),
    ] {
        assert_eq!(report.exit_code, 0);
        assert_eq!(report.fidelity, "lossy_partial_content");
        assert!(!report.losses.is_empty());
        assert!(content.is_some());
    }
}

#[test]
fn all_xlsx_representations_preserve_compatibility_losses() {
    let dir = tempfile::tempdir().unwrap();
    let entries = [
        (
            "[Content_Types].xml",
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="main" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
        ),
        (
            "xl/workbook.xml",
            r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Visible" sheetId="1" r:id="sheet"/></sheets><extLst/></workbook>"#,
        ),
        (
            "xl/_rels/workbook.xml.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="sheet" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#,
        ),
        (
            "xl/worksheets/sheet1.xml",
            r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>STORED</t></is></c><c r="B1"><f>1+1</f><v>2</v></c></row></sheetData></worksheet>"#,
        ),
    ];
    let bytes = crate::testzip::package(&entries.map(|(name, text)| (name, text.as_bytes())));
    std::fs::write(dir.path().join("source"), bytes).unwrap();
    let policy = lossy(dir.path());
    let selection = xlsx::Selection {
        sheet: Some(xlsx::SheetSelector::Index(1)),
        range: None,
    };
    for target in [
        crate::xlsx_table::Target::Csv,
        crate::xlsx_table::Target::Tsv,
        crate::xlsx_table::Target::Html,
        crate::xlsx_table::Target::Md,
    ] {
        let converted = crate::xlsx_table::convert(
            &policy,
            Path::new("source"),
            &selection,
            target,
            crate::xlsx_table::ValuePolicy::RejectFormulaLike,
        );
        assert_eq!(
            converted.report.exit_code, 0,
            "{:?}",
            converted.report.diagnostics
        );
        assert_eq!(converted.report.fidelity, "lossy_partial_content");
        assert!(converted
            .report
            .warnings
            .iter()
            .any(|d| d.code == "xlsx_formula_caches"));
        assert!(converted.conversion.unwrap().content.contains("STORED"));
    }
    let html = crate::xlsx_html::convert(&policy, Path::new("source"), None);
    assert_eq!(html.report.fidelity, "lossy_partial_content");
    assert_eq!(html.report.exit_code, 0);
    let md = crate::xlsx_markdown::convert(
        &policy,
        Path::new("source"),
        None,
        crate::xlsx_table::ValuePolicy::RejectFormulaLike,
    );
    assert_eq!(md.report.fidelity, "lossy_partial_content");
    assert_eq!(md.report.exit_code, 0);
}

#[test]
fn docx_html_preserves_compatibility_losses_with_and_without_picture_markers() {
    let dir = tempfile::tempdir().unwrap();
    let mut parts = xlsx::decode_parts(include_bytes!(
        "../tests/fixtures/python-docx-inline-pictures.docx"
    ))
    .unwrap();
    let xml = String::from_utf8(parts["word/document.xml"].clone()).unwrap();
    parts.insert(
        "word/document.xml".into(),
        xml.replace("<w:body>", "<w:body><w:p><w:pPr><w:rPr/></w:pPr></w:p>")
            .into_bytes(),
    );
    std::fs::write(dir.path().join("source"), archive(&parts)).unwrap();
    let policy = lossy(dir.path());
    for pictures in [false, true] {
        let out = crate::docx_html::convert_with_pictures(&policy, Path::new("source"), pictures);
        assert_eq!(out.0.exit_code, 0, "{:?}", out.0.diagnostics);
        assert_eq!(out.0.fidelity, "lossy_partial_content");
        assert!(!out.0.losses.is_empty());
        assert!(out.1.is_some());
    }
}

#[test]
fn docx_hyperlinks_remain_input_specific_warnings() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("word"),
        include_bytes!("../tests/fixtures/python-docx-hyperlinks.docx"),
    )
    .unwrap();
    let policy = lossy(dir.path());
    let doc = crate::docx::extract(&policy, Path::new("word"));
    assert_eq!(doc.report.exit_code, 0);
    assert!(doc
        .report
        .warnings
        .iter()
        .any(|d| d.code == "docx_hyperlinks"));
    let converted = crate::docx_html::convert(&policy, Path::new("word"));
    assert!(converted
        .0
        .warnings
        .iter()
        .any(|d| d.code == "docx_hyperlinks"));
}
