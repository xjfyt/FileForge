#![cfg(any(feature = "html-word-native", feature = "pptx-render-native"))]

use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn run(root: &Path, args: &[&str]) -> (bool, Value) {
    let output = Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .args(["--json", "--root"])
        .arg(root)
        .args(args)
        .arg("--output-dir")
        .arg(root)
        .output()
        .unwrap();
    let report = serde_json::from_slice(&output.stdout).unwrap_or_else(|err| {
        panic!(
            "Missing JSON report: {err}, stderr: {:?}",
            String::from_utf8_lossy(&output.stderr)
        )
    });
    (output.status.success(), report)
}

fn published(report: &Value, index: usize) -> Vec<u8> {
    let file = &report["outputs"][index];
    let bytes = fs::read(file["path"].as_str().unwrap()).unwrap();
    assert_eq!(file["sha256"], fileforge_core::sha256_bytes(&bytes));
    bytes
}

#[cfg(feature = "html-word-native")]
#[test]
fn exports_editable_html_and_rejects_active_documents() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let source = "<p>测试 <span style='font-family:Arial;color:#ff0000;text-decoration:underline'>Styled</span></p><ol><li>List entry</li></ol>";
    fs::write(root.join("meeting.html"), source).unwrap();
    let args = [
        "reformat",
        "meeting.html",
        "--backend",
        "html-native",
        "--from",
        "html",
        "--trusted-input",
        "--to",
    ];
    let mut docx_args = args.to_vec();
    docx_args.push("docx");
    let (ok, docx) = run(root, &docx_args);
    assert!(ok, "{docx}");
    let bytes = published(&docx, 0);
    let mut package = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut xml = String::new();
    std::io::Read::read_to_string(&mut package.by_name("word/document.xml").unwrap(), &mut xml)
        .unwrap();
    for marker in [
        "测试",
        "Styled",
        "List entry",
        "FF0000",
        "<w:numPr>",
        "<w:u",
    ] {
        assert!(xml.contains(marker), "missing {marker}");
    }

    let mut doc_args = args.to_vec();
    doc_args.push("doc");
    let (ok, doc) = run(root, &doc_args);
    assert!(ok, "{doc}");
    assert!(published(&doc, 0).starts_with(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1"));

    #[cfg(feature = "word-render-native")]
    {
        let (ok, pdf) = run(
            root,
            &[
                "render",
                docx["outputs"][0]["path"].as_str().unwrap(),
                "--backend",
                "wordcraft-native",
                "--to",
                "pdf",
                "--trusted-input",
            ],
        );
        assert!(ok, "{pdf}");
        assert_eq!(pdf["page_count"], 1);
        assert!(pdf["font_check"].is_null());
        assert!(published(&pdf, 0).starts_with(b"%PDF-"));
    }

    let hash = fileforge_core::sha256_bytes(source.as_bytes());
    fs::write(
        root.join("meeting.html"),
        "<script>ignored()</script><p>Test</p>",
    )
    .unwrap();
    let mut expected = docx_args.clone();
    expected.extend(["--expect-sha256", &hash]);
    let (ok, mismatch) = run(root, &expected);
    assert!(!ok, "{mismatch}");
    let (ok, active) = run(root, &docx_args);
    assert!(!ok, "{active}");
    assert!(
        active.to_string().contains("native_html_conversion_failed"),
        "{active}"
    );
}

#[cfg(feature = "pptx-render-native")]
#[test]
fn selected_visible_presentation_page_matches_whole_render() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("deck.pptx"),
        include_bytes!("fixtures/native-office-visible-slides.pptx"),
    )
    .unwrap();
    let all_args = [
        "render",
        "deck.pptx",
        "--backend",
        "deckcraft-native",
        "--trusted-input",
        "--max-side",
        "128",
    ];
    let (ok, all) = run(root, &all_args);
    assert!(ok, "{all}");
    assert_eq!(
        all["font_check"],
        serde_json::json!({"missing_families":[],"truncated":false})
    );
    assert!(!all["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|w| w["code"] == "deckcraft_missing_font_family"));
    assert_eq!(all["pages_selected"], serde_json::json!([1, 2]));
    assert_eq!(
        all["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|warning| { warning["code"] == "deckcraft_pdf_hidden_slides_omitted" })
            .unwrap()["count"],
        1
    );
    let mut selected_args = all_args.to_vec();
    selected_args.extend(["--pages", "2"]);
    let (ok, selected) = run(root, &selected_args);
    assert!(ok, "{selected}");
    assert_eq!(selected["page_count"], 2);
    assert_eq!(selected["pages_selected"], serde_json::json!([2]));
    assert_eq!(selected["outputs"][0]["source_page"], 2);
    assert_ne!(all["outputs"][0]["sha256"], all["outputs"][1]["sha256"]);
    assert_eq!(published(&all, 1), published(&selected, 0));
    let mut source_args = all_args.to_vec();
    source_args.extend(["--original-slides", "--pages", "2,3"]);
    let (ok, original) = run(root, &source_args);
    assert!(ok, "{original}");
    assert_eq!(original["page_numbering"], "one_based_original_slide");
    assert_eq!(original["page_count"], 3);
    assert_eq!(original["pages_selected"], serde_json::json!([2, 3]));
    assert_eq!(original["outputs"][0]["source_page"], 2);
    assert_eq!(original["outputs"][1]["source_page"], 3);
    assert_ne!(published(&original, 0), published(&original, 1));
    assert_eq!(published(&all, 1), published(&original, 1));
}

#[cfg(feature = "pptx-render-native")]
#[test]
fn font_check_matches_exported_slides_and_manifest() {
    use deckcraft_model::text::TextBody;
    let dir = tempfile::tempdir().unwrap();
    let (mut deck, _, _) =
        deckcraft_pptx::import_report(include_bytes!("fixtures/native-office-visible-slides.pptx"))
            .unwrap();
    deckcraft_format::repair(&mut deck);
    for (i, slide) in deck.slides.iter_mut().enumerate() {
        let mut body = TextBody::from_text("Test");
        body.paragraphs[0].runs[0].props.font = Some(format!("FileForgeMissingTestFont{}", i + 1));
        std::sync::Arc::make_mut(slide).shapes[0].text = Some(body);
    }
    fs::write(
        dir.path().join("deck.pptx"),
        deckcraft_pptx::export(&deck).unwrap(),
    )
    .unwrap();
    for (args, expected) in [
        (vec!["--max-side", "128", "--pages", "2"], vec![3]),
        (
            vec!["--max-side", "128", "--original-slides", "--pages", "2"],
            vec![2],
        ),
        (vec!["--to", "pdf"], vec![1, 3]),
    ] {
        let mut command = vec![
            "render",
            "deck.pptx",
            "--backend",
            "deckcraft-native",
            "--trusted-input",
        ];
        command.extend(args);
        let (ok, report) = run(dir.path(), &command);
        assert!(ok, "{report}");
        let families: Vec<_> = expected
            .iter()
            .map(|n| format!("FileForgeMissingTestFont{n}"))
            .collect();
        assert_eq!(
            report["font_check"],
            serde_json::json!({"missing_families": families, "truncated": false})
        );
        assert_eq!(
            report["warnings"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|w| w["code"] == "deckcraft_missing_font_family")
                .count(),
            1
        );
        let manifest = Path::new(report["output_dir"].as_str().unwrap()).join("manifest.json");
        let saved: Value = serde_json::from_slice(&fs::read(manifest).unwrap()).unwrap();
        assert_eq!(saved["font_check"], report["font_check"]);
        assert_eq!(saved["warnings"], report["warnings"]);
    }
}
