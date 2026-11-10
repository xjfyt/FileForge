//! Bounded inert HTML from the existing DOCX body subset; never Office rendering.
use crate::offline_html::{append, paragraph, table, PREFIX, SUFFIX};
use crate::{docx, Diagnostic, Error, Policy, Report};
use std::{fs::File, path::Path, time::Instant};
pub const MAX_HTML_BYTES: usize = crate::html::MAX_HTML_BYTES;
pub const MAX_JSON_BYTES: usize = crate::html::MAX_JSON_BYTES;
fn render(blocks: &[docx::Block], limit: usize) -> Result<String, Error> {
    let mut out = String::new();
    append(&mut out, PREFIX, limit)?;
    for block in blocks {
        match block {
            docx::Block::Paragraph { text } => paragraph(&mut out, text, limit)?,
            docx::Block::Table { rows } => {
                table(&mut out, rows, limit)?;
            }
        }
    }
    append(&mut out, SUFFIX, limit)?;
    Ok(out)
}
pub fn convert(policy: &Policy, path: &Path) -> (Report, Option<String>) {
    convert_opened(policy, path, policy.open(path))
}
pub(crate) fn convert_opened(
    policy: &Policy,
    path: &Path,
    file: Result<File, Error>,
) -> (Report, Option<String>) {
    convert_opened_options(policy, path, false, file)
}
/// Explicit missing-picture markers only; no image content is included.
pub fn convert_with_pictures(
    policy: &Policy,
    path: &Path,
    include_pictures: bool,
) -> (Report, Option<String>) {
    convert_opened_options(policy, path, include_pictures, policy.open(path))
}
pub(crate) fn convert_opened_options(
    policy: &Policy,
    path: &Path,
    include_pictures: bool,
    file: Result<File, Error>,
) -> (Report, Option<String>) {
    let start = Instant::now();
    let extracted = docx::extract_opened_for_html(policy, path, include_pictures, file);
    let mut report = extracted.report;
    report.engine = "fileforge-docx-html";
    report.set_representation_fidelity("stored_body_structure_not_visual_fidelity");
    report.requested_target = Some("html".into());
    report.notices.push(Diagnostic { code: "docx_html_subset".into(), message: "Offline HTML preserves supported stored body paragraphs and simple rectangular tables in XML order, not Word visual fidelity or visible-text semantics. Styles, numbering labels, pagination and column layout are not restored. Source text is escaped; hyperlink labels remain plain text, and targets, numbering, layout-break source metadata and auxiliary stories are omitted. No active links, scripts, embedded resources or external fetches are generated. Browser text layout and whitespace presentation may differ; this is not Unicode sanitization.".into() });
    if include_pictures {
        report.set_representation_fidelity("stored_body_text_with_missing_inline_picture_markers");
        report.warnings.push(Diagnostic {code:"docx_html_missing_pictures".into(),message:"Explicit inline-picture compatibility mode: HTML contains only fixed missing-image markers in source XML occurrence order, never image pixels, alt text, names, part paths or relationship targets. No decoding, OCR, image embedding/export, crop, positioning or visibility reconstruction. Source text can imitate a marker; this is not an authenticated annotation. Unsupported structures and relationships still fail entirely. Full source budgets apply before output; this is not a privacy boundary.".into()});
        if let Some(document) = &extracted.document {
            report.losses.push(Diagnostic {code:"docx_picture_content_omitted".into(),message:format!("{} inline picture occurrences are represented only by fixed text markers; all picture content and reference metadata are omitted from HTML.",document.pictures.as_ref().map_or(0,Vec::len))});
        }
    }
    let html = match extracted.document {
        Some(document) => match render(&document.blocks, MAX_HTML_BYTES) {
            Ok(html) => Some(html),
            Err(error) => {
                report.status = "failed";
                report.exit_code = error.exit_code;
                report.diagnostics.push(Diagnostic {
                    code: error.code.into(),
                    message: error.message,
                });
                None
            }
        },
        None => None,
    };
    report.duration_ms = start.elapsed().as_millis();
    (report, html)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inert_text_and_exact_shared_budget() {
        let blocks = vec![
            docx::Block::Paragraph {
                text: "\n雪😀<script>&\"'\r\tjavascript:bad".into(),
            },
            docx::Block::Table {
                rows: vec![vec![vec!["first".into(), "".into()], vec!["second".into()]]],
            },
        ];
        let out = render(&blocks, MAX_HTML_BYTES).unwrap();
        assert!(out.contains("<p>\n雪😀&lt;script&gt;&amp;&quot;&#39;&#13;\tjavascript:bad</p>"));
        assert!(out.contains("<td><p>first</p>\n<p></p>\n</td><td><p>second</p>"));
        assert!(!out.contains("<script>"));
        assert_eq!(render(&blocks, out.len()).unwrap(), out);
        assert_eq!(render(&blocks, out.len() - 1).unwrap_err().exit_code, 4);
        assert_eq!(
            render(&[], PREFIX.len() + SUFFIX.len()).unwrap(),
            format!("{PREFIX}{SUFFIX}")
        );
    }
    #[test]
    fn expansion_and_unsupported_controls_fail() {
        let blocks = [docx::Block::Paragraph {
            text: "&".repeat(1000),
        }];
        assert!(render(&blocks, 2000).is_err());
        assert!(render(
            &[docx::Block::Paragraph { text: "\0".into() }],
            MAX_HTML_BYTES
        )
        .is_err());
        assert!(
            render(&[docx::Block::Table { rows: vec![] }], MAX_HTML_BYTES)
                .unwrap()
                .contains("<table><tbody>\n</tbody></table>")
        );
    }
}
