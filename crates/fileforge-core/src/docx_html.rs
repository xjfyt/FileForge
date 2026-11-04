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
    let start = Instant::now();
    let extracted = docx::extract_opened(policy, path, false, file);
    let mut report = extracted.report;
    report.engine = "fileforge-docx-html";
    report.fidelity = "stored_body_structure_not_visual_fidelity";
    report.requested_target = Some("html".into());
    report.warnings.push(Diagnostic { code: "docx_html_subset".into(), message: "Offline HTML preserves supported stored body paragraphs and simple rectangular tables in XML order, not Word visual fidelity or visible-text semantics. Styles, numbering labels, pagination and column layout are not restored. Source text is escaped; hyperlink labels remain plain text, and targets, numbering, layout-break source metadata and auxiliary stories are omitted. No active links, scripts, embedded resources or external fetches are generated. Browser text layout and whitespace presentation may differ; this is not Unicode sanitization.".into() });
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
