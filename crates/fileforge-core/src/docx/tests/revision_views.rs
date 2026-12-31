use super::{archive, fixture};
use crate::document::{extract_docx_body, extract_docx_body_with_view};
use crate::docx::{RevisionView::*, MAX_INPUT_BYTES, W};
use crate::ooxml_compat::OoxmlCompatibility::{Lossy, Strict};
use crate::{Policy, PolicyOptions};
use std::path::Path;

#[test]
fn views_share_source_and_preserve_ordinals_empty_paragraphs_runs_and_cells() {
    let dir = tempfile::tempdir().unwrap();
    let policy = Policy::new(dir.path(), MAX_INPUT_BYTES).unwrap();
    let path = Path::new("stored.docx");
    let mut parts = fixture(
        r#"<w:p><w:r><w:t xml:space="preserve">验收 &amp; </w:t></w:r>
             <w:del w:id="0" w:author="A"><w:r><w:rPr><w:b/></w:rPr><w:delText>3</w:delText></w:r><w:r><w:delText>0</w:delText></w:r></w:del>
             <w:ins w:id="1" w:author="B" w:date="2026-12-26T04:07:45Z"><w:r><w:rPr><w:i/></w:rPr><w:t>6</w:t><w:t>0</w:t></w:r></w:ins>
             <w:r><w:t>&#x5929;</w:t></w:r></w:p>
           <w:p><w:del w:id="2"><w:r><w:delText>删除</w:delText></w:r></w:del></w:p>
           <w:p><w:ins w:id="3"><w:r><w:t>添加</w:t></w:r></w:ins></w:p>
           <w:tbl><w:tr><w:tc><w:p><w:r><w:t>表</w:t></w:r></w:p></w:tc>
             <w:tc><w:p><w:del w:id="4"><w:r><w:delText xml:space="preserve"> 旧</w:delText></w:r></w:del>
             <w:ins w:id="5"><w:r><w:t xml:space="preserve">新 </w:t></w:r></w:ins></w:p></w:tc>
           </w:tr></w:tbl>"#,
    );
    // Prefix choice does not change element or attribute identity.
    parts[2].1 = parts[2]
        .1
        .replace("xmlns:w=", "xmlns:d=")
        .replace("w:", "d:");
    let bytes = archive(&parts, true);
    std::fs::write(dir.path().join(path), &bytes).unwrap();
    let digest = crate::sha256_bytes(&bytes);
    let baseline = extract_docx_body(&policy, path, false, None);
    assert_eq!(baseline.diagnostics[0].code, "unsupported_docx");
    assert!(baseline.text.is_empty() && baseline.sections.is_empty());
    assert!(serde_json::to_value(baseline)
        .unwrap()
        .get("revision_view")
        .is_none());
    assert!(crate::docx::extract(&policy, path).document.is_none());
    for (view, expected) in [
        (Accepted, "验收 & 60天\n\n\n\n添加\n\n表\t新 "),
        (Rejected, "验收 & 30天\n\n删除\n\n\n\n表\t 旧"),
    ] {
        let result = extract_docx_body_with_view(
            &policy,
            path,
            false,
            Some(&digest.to_ascii_uppercase()),
            Some(view),
        );
        assert_eq!(result.exit_code, 0, "{:?}", result.diagnostics);
        assert_eq!(result.text, expected);
        assert_eq!(result.text_chars, expected.chars().count());
        assert_eq!(result.source, "stored_body_text");
        assert_eq!(result.sections[0].name, "Body");
        assert_eq!(result.sections[0].text, expected);
        assert_eq!(result.input.sha256.as_deref(), Some(digest.as_str()));
        assert_eq!(result.input.bytes_hashed, Some(bytes.len() as u64));
        assert!(result.notices.iter().any(|item| item.code == "docx_subset"));
        assert!(result
            .notices
            .iter()
            .any(|item| item.code == "docx_revision_view"));
        assert_eq!(
            serde_json::to_value(result).unwrap()["revision_view"],
            view.as_str()
        );
    }
    assert_eq!(std::fs::read(dir.path().join(path)).unwrap(), bytes);
}

#[test]
fn date_utc_is_optional_revision_metadata_identified_by_namespace() {
    let dir = tempfile::tempdir().unwrap();
    let path = Path::new("timestamps.docx");
    let body = r#"<w:p xmlns:w16du="http://schemas.microsoft.com/office/word/2023/wordml/word16du"
                        xmlns:stamp="http://schemas.microsoft.com/office/word/2023/wordml/word16du">
        <w:del w:id="0" stamp:dateUtc="2025-12-31T23:59:59.123Z"><w:r><w:delText>旧</w:delText></w:r></w:del>
        <w:ins w:id="1" w:author="A" w:date="2026-01-01T00:00:00Z" w16du:dateUtc="2026-01-01T00:00:00Z"><w:r><w:t>新</w:t></w:r></w:ins>
    </w:p>"#;
    let bytes = archive(&fixture(body), true);
    let digest = crate::sha256_bytes(&bytes);
    std::fs::write(dir.path().join(path), &bytes).unwrap();
    for compatibility in [Strict, Lossy] {
        let policy = Policy::with_options(
            dir.path(),
            MAX_INPUT_BYTES,
            PolicyOptions {
                ooxml_compatibility: compatibility,
                ..Default::default()
            },
        )
        .unwrap();
        assert_ne!(extract_docx_body(&policy, path, false, None).exit_code, 0);
        for (view, text) in [(Accepted, "新"), (Rejected, "旧")] {
            let result =
                extract_docx_body_with_view(&policy, path, false, Some(&digest), Some(view));
            assert_eq!(result.exit_code, 0, "{:?}", result.diagnostics);
            assert_eq!(result.text, text);
            assert_eq!(result.sections[0].text, text);
            assert_eq!(result.revision_view, Some(view.as_str()));
            assert!(result.losses.is_empty());
        }
    }
}

#[test]
fn conflict_ranges_inside_omittable_markup_are_rejected_before_compatibility() {
    let dir = tempfile::tempdir().unwrap();
    let policy = Policy::with_options(
        dir.path(),
        MAX_INPUT_BYTES,
        PolicyOptions {
            ooxml_compatibility: Lossy,
            ..Default::default()
        },
    )
    .unwrap();
    let path = Path::new("conflicts.docx");
    for marker in [
        "conflictIns",
        "conflictDel",
        "customXmlConflictInsRangeStart",
        "customXmlConflictInsRangeEnd",
        "customXmlConflictDelRangeStart",
        "customXmlConflictDelRangeEnd",
        "customXmlConflictInsertionRangeStart",
        "customXmlConflictInsertionRangeEnd",
        "customXmlConflictDeletionRangeStart",
        "customXmlConflictDeletionRangeEnd",
    ] {
        // These empty markers would otherwise disappear inside mc:Choice.
        let body = format!(
            r#"<w:p><w:r><w:t>prefix</w:t></w:r>
               <mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"
                   xmlns:rev="http://schemas.microsoft.com/office/word/2010/wordml">
                   <mc:Choice Requires="rev"><rev:{marker} w:id="7"/></mc:Choice><mc:Fallback/>
               </mc:AlternateContent></w:p>"#
        );
        std::fs::write(dir.path().join(path), archive(&fixture(&body), false)).unwrap();
        for view in [Accepted, Rejected] {
            let result = extract_docx_body_with_view(&policy, path, false, None, Some(view));
            assert_ne!(result.exit_code, 0, "{marker}");
            assert_eq!(result.diagnostics[0].code, "unsupported_docx", "{marker}");
            assert!(result.text.is_empty() && result.sections.is_empty());
            assert!(result.revision_view.is_none());
        }
    }
}

fn with_root_alternatives(body: &str, fallback: &str) -> Vec<u8> {
    let mut parts = fixture(body);
    let alternate = format!(
        r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"
              xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml">
             <mc:Choice Requires="w14"><w:background w:color="FF00FF"/></mc:Choice>
             <mc:Fallback>{fallback}</mc:Fallback>
           </mc:AlternateContent><w:body>"#
    );
    parts[2].1 = parts[2].1.replacen("<w:body>", &alternate, 1);
    archive(&parts, true)
}

#[test]
fn background_only_root_alternatives_preserve_body_and_compatibility_losses() {
    let dir = tempfile::tempdir().unwrap();
    let strict = Policy::new(dir.path(), MAX_INPUT_BYTES).unwrap();
    let lossy = Policy::with_options(
        dir.path(),
        MAX_INPUT_BYTES,
        PolicyOptions {
            ooxml_compatibility: Lossy,
            ..Default::default()
        },
    )
    .unwrap();
    let path = Path::new("background.docx");
    let background = r#"<w:background w:color="FF0000"/>"#;
    let plain = "<w:p><w:r><w:t>总额30元</w:t></w:r></w:p>";
    let tracked = r#"<w:p><w:r><w:t>总额</w:t></w:r>
        <w:del w:id="1"><w:r><w:delText>30</w:delText></w:r></w:del>
        <w:ins w:id="2"><w:r><w:t>60</w:t></w:r></w:ins>
        <w:r><w:t>元</w:t></w:r></w:p>"#;
    for (body, after) in [(plain, "总额30元"), (tracked, "总额60元")] {
        let bytes = with_root_alternatives(body, background);
        std::fs::write(dir.path().join(path), &bytes).unwrap();
        if body == plain {
            let ordinary = extract_docx_body(&lossy, path, false, None);
            assert_eq!(ordinary.text, after);
            assert_eq!(ordinary.exit_code, 0);
        }
        for (view, expected) in [(Accepted, after), (Rejected, "总额30元")] {
            let denied = extract_docx_body_with_view(&strict, path, false, None, Some(view));
            assert_ne!(denied.exit_code, 0);
            let result = extract_docx_body_with_view(&lossy, path, false, None, Some(view));
            assert_eq!(result.exit_code, 0, "{:?}", result.diagnostics);
            assert_eq!(result.text, expected);
            assert_eq!(result.sections[0].text, expected);
            assert_eq!(result.input.sha256, Some(crate::sha256_bytes(&bytes)));
            assert_eq!(result.fidelity, "lossy_partial_content");
            assert!(result
                .losses
                .iter()
                .any(|item| item.code == "ooxml_omitted_markup"));
        }
    }
    for hidden in [
        "<w:p/>",
        "<w:body/>",
        "unexpected text",
        r#"<w:p><w:r><w:t xml:space="preserve"> </w:t></w:r></w:p>"#,
        r#"<w:background w:color="FFFFFF"><w:r><w:t>text</w:t></w:r></w:background>"#,
        r#"<w:background xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" r:id="external"/>"#,
        r#"<w14:customXmlConflictDelRangeEnd w:id="1"/>"#,
        r#"<w:p><w:del w:id="1"><w:r><w:delText>lost</w:delText></w:r></w:del></w:p>"#,
    ] {
        std::fs::write(dir.path().join(path), with_root_alternatives(plain, hidden)).unwrap();
        for view in [Accepted, Rejected] {
            let result = extract_docx_body_with_view(&lossy, path, false, None, Some(view));
            assert_ne!(result.exit_code, 0, "{hidden}");
            assert!(result.text.is_empty() && result.sections.is_empty());
            assert!(result.revision_view.is_none());
        }
    }
}

#[test]
fn both_sides_and_original_structure_are_checked_even_in_lossy_mode() {
    let dir = tempfile::tempdir().unwrap();
    let path = Path::new("bad.docx");
    let cases = [
        r#"<w:p><w:del w:id="1"><w:r><w:t>wrong</w:t></w:r></w:del></w:p>"#,
        r#"<w:p><w:ins w:id="1"><w:r><w:delText>wrong</w:delText></w:r></w:ins></w:p>"#,
        r#"<w:p><w:ins w:id="1"><w:del w:id="2"><w:r><w:delText>x</w:delText></w:r></w:del></w:ins></w:p>"#,
        r#"<w:p><w:del w:id="1"><w:r><w:delText>x</w:delText><w:tab/></w:r></w:del></w:p>"#,
        r#"<w:p><w:ins w:id="1"><w:r><w:rPr><w:rPrChange/></w:rPr><w:t>x</w:t></w:r></w:ins></w:p>"#,
        r#"<w:p><w:ins w:id="1"><w:r><w:t>x</w:t><w:drawing/></w:r></w:ins></w:p>"#,
        r#"<w:p><w:ins><w:r><w:t>x</w:t></w:r></w:ins></w:p>"#,
        r#"<w:p><w:ins w:id="1"/></w:p>"#,
        r#"<w:p><w:pPr><w:pPrChange/></w:pPr></w:p>"#,
        r#"<w:p><w:pPr><w:rPr><w:del w:id="1"/></w:rPr></w:pPr></w:p>"#,
        r#"<w:tbl><w:tr><w:trPr><w:ins w:id="1"/></w:trPr><w:tc><w:p/></w:tc></w:tr></w:tbl>"#,
        r#"<w:p><w:moveTo w:id="1"><w:r><w:t>x</w:t></w:r></w:moveTo></w:p>"#,
        r#"<w:p><w:hyperlink w:anchor="here"><w:ins w:id="1"><w:r><w:t>x</w:t></w:r></w:ins></w:hyperlink></w:p>"#,
        r#"<w:p><w:r><w:drawing><w:p><w:ins w:id="1"><w:r><w:t>box</w:t></w:r></w:ins></w:p></w:drawing></w:r></w:p>"#,
        r#"<w:p xmlns:d="urn:foreign"><d:ins w:id="1"><w:r><w:t>x</w:t></w:r></d:ins></w:p>"#,
        r#"<w:p xmlns:d="urn:foreign"><w:ins d:id="1"><w:r><w:t>x</w:t></w:r></w:ins></w:p>"#,
        r#"<w:p><w:ins w:id="1" dateUtc="2026-01-01T00:00:00Z"><w:r><w:t>x</w:t></w:r></w:ins></w:p>"#,
        r#"<w:p><w:ins w:id="1" w:dateUtc="2026-01-01T00:00:00Z"><w:r><w:t>x</w:t></w:r></w:ins></w:p>"#,
        r#"<w:p xmlns:w16du="urn:foreign"><w:ins w:id="1" w16du:dateUtc="2026-01-01T00:00:00Z"><w:r><w:t>x</w:t></w:r></w:ins></w:p>"#,
        r#"<w:p xmlns:u="http://schemas.microsoft.com/office/word/2023/wordml/word16du"><w:ins u:id="1" u:dateUtc="2026-01-01T00:00:00Z"><w:r><w:t>x</w:t></w:r></w:ins></w:p>"#,
        r#"<w:p xmlns:u="http://schemas.microsoft.com/office/word/2023/wordml/word16du"><w:ins w:id="1" u:dateUTC="2026-01-01T00:00:00Z"><w:r><w:t>x</w:t></w:r></w:ins></w:p>"#,
        r#"<w:p xmlns:u="http://schemas.microsoft.com/office/word/2023/wordml/word16du" xmlns:v="http://schemas.microsoft.com/office/word/2023/wordml/word16du"><w:ins w:id="1" u:dateUtc="2026-01-01T00:00:00Z" v:dateUtc="2026-01-02T00:00:00Z"><w:r><w:t>x</w:t></w:r></w:ins></w:p>"#,
        r#"<w:p xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml" xmlns:u="http://schemas.microsoft.com/office/word/2023/wordml/word16du"><w14:conflictIns w:id="1" u:dateUtc="2026-01-01T00:00:00Z"><w:r><w:t>x</w:t></w:r></w14:conflictIns></w:p>"#,
    ];
    for compatibility in [Strict, Lossy] {
        let policy = Policy::with_options(
            dir.path(),
            MAX_INPUT_BYTES,
            PolicyOptions {
                ooxml_compatibility: compatibility,
                ..Default::default()
            },
        )
        .unwrap();
        for change in cases {
            let body = format!("<w:p><w:r><w:t>prefix</w:t></w:r></w:p>{change}");
            std::fs::write(dir.path().join(path), archive(&fixture(&body), false)).unwrap();
            for view in [Accepted, Rejected] {
                let result = extract_docx_body_with_view(&policy, path, false, None, Some(view));
                assert_ne!(result.exit_code, 0, "{compatibility:?} {view:?} {change}");
                assert!(result.text.is_empty() && result.sections.is_empty());
                assert!(!result.diagnostics.is_empty());
                assert!(result.revision_view.is_none());
                assert!(!result
                    .notices
                    .iter()
                    .any(|n| n.code == "docx_revision_view"));
            }
        }
    }
}

#[test]
fn losses_empty_text_and_unmodified_documents_keep_the_document_contract() {
    let dir = tempfile::tempdir().unwrap();
    let policy = Policy::with_options(
        dir.path(),
        MAX_INPUT_BYTES,
        PolicyOptions {
            ooxml_compatibility: Lossy,
            ..Default::default()
        },
    )
    .unwrap();
    let path = Path::new("source.docx");
    let body = r#"<w:p><w:pPr><w:kinsoku/></w:pPr><w:del w:id="0"><w:r><w:delText>old</w:delText></w:r></w:del></w:p>"#;
    std::fs::write(dir.path().join(path), archive(&fixture(body), false)).unwrap();
    let accepted = extract_docx_body_with_view(&policy, path, true, None, Some(Accepted));
    assert_eq!(accepted.exit_code, 0);
    assert_eq!(accepted.revision_view, Some("accepted"));
    assert_eq!(accepted.fidelity, "lossy_partial_content");
    assert!(!accepted.losses.is_empty());
    assert!(accepted.text.is_empty() && accepted.sections.is_empty());
    let plain = archive(&fixture("<w:p><w:r><w:t>A</w:t></w:r></w:p>"), true);
    std::fs::write(dir.path().join(path), plain).unwrap();
    let normal = extract_docx_body(&policy, path, true, None);
    let explicit = extract_docx_body_with_view(&policy, path, true, None, Some(Rejected));
    assert_eq!(normal.text, "A");
    assert_eq!(normal.text, explicit.text);
    assert_eq!(normal.input.sha256, explicit.input.sha256);
    assert!(serde_json::to_value(normal)
        .unwrap()
        .get("revision_view")
        .is_none());
    assert_eq!(explicit.revision_view, Some("rejected"));
}

#[test]
fn revision_views_keep_digest_precedence_and_xml_limits_on_discarded_text() {
    let dir = tempfile::tempdir().unwrap();
    let policy = Policy::new(dir.path(), MAX_INPUT_BYTES).unwrap();
    let path = Path::new("input.docx");
    let invalid = extract_docx_body_with_view(&policy, path, false, Some("bad"), Some(Rejected));
    assert_eq!(invalid.diagnostics[0].code, "invalid_arguments");
    std::fs::write(dir.path().join(path), b"not a package").unwrap();
    let changed =
        extract_docx_body_with_view(&policy, path, false, Some(&"0".repeat(64)), Some(Accepted));
    assert_eq!(changed.diagnostics[0].code, "document_source_changed");
    assert!(changed.revision_view.is_none() && changed.text.is_empty());
    let body = format!(
        r#"<w:p xmlns:w="{W}"><w:del w:id="1"><w:r><w:delText>{}</w:delText></w:r></w:del></w:p>"#,
        "x".repeat(crate::xlsx::MAX_TEXT_BYTES + 1),
    );
    std::fs::write(dir.path().join(path), archive(&fixture(&body), false)).unwrap();
    let report = extract_docx_body_with_view(&policy, path, false, None, Some(Accepted));
    assert_ne!(report.exit_code, 0);
    assert_eq!(report.diagnostics[0].code, "security_rejected");
    assert!(report.text.is_empty() && report.revision_view.is_none());
}
