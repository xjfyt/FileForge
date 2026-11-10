//! Slide-local text and missing-image placeholders, never PowerPoint rendering.
use crate::{
    offline_html::{append, paragraph, table, PREFIX, SUFFIX},
    pptx, Diagnostic, Error, Policy, Report,
};
use std::{fs::File, path::Path, time::Instant};
pub const MAX_HTML_BYTES: usize = crate::html::MAX_HTML_BYTES;
pub const MAX_JSON_BYTES: usize = crate::html::MAX_JSON_BYTES;
fn render(slides: &[pptx::Slide], limit: usize) -> Result<String, Error> {
    let mut out = String::new();
    append(&mut out, PREFIX, limit)?;
    for slide in slides {
        append(&mut out, "<section>\n", limit)?;
        append(
            &mut out,
            &format!(
                "<h1>Slide {}{}</h1>\n",
                slide.index,
                if slide.hidden { " (hidden)" } else { "" }
            ),
            limit,
        )?;
        for block in &slide.blocks {
            match block {
                pptx::Block::Paragraph { text } => paragraph(&mut out, text, limit)?,
                pptx::Block::Table { rows } => table(&mut out, rows, limit)?,
                pptx::Block::Picture { reference } => paragraph(
                    &mut out,
                    &format!("[Picture {}: image content not extracted]", reference.index),
                    limit,
                )?,
            }
        }
        append(&mut out, "</section>\n", limit)?;
    }
    append(&mut out, SUFFIX, limit)?;
    Ok(out)
}
pub fn convert(
    policy: &Policy,
    path: &Path,
    selection: &pptx::Selection,
) -> (Report, Option<String>) {
    convert_opened(policy, path, selection, policy.open(path))
}
pub(crate) fn convert_opened(
    policy: &Policy,
    path: &Path,
    selection: &pptx::Selection,
    file: Result<File, Error>,
) -> (Report, Option<String>) {
    let start = Instant::now();
    let extracted = pptx::extract_opened(policy, path, selection, file);
    let mut report = extracted.report;
    report.engine = "fileforge-pptx-html";
    report.set_representation_fidelity("slide_local_structure_not_visual_fidelity");
    report.requested_target = Some("html".into());
    report.notices.push(Diagnostic { code: "pptx_html_subset".into(), message: "Offline HTML contains generated slide headings, stored slide-local paragraphs/tables in XML order and fixed missing-image placeholders, not PowerPoint rendering or visual reading order. Original source indices, blank slides and explicit hidden-slide markers are retained. Master/theme/layout text, position, styling, effects, bullets and numbering are not restored; picture names, alt text, paths and field-source metadata and hyperlink destinations/spans are omitted. Stored field caches may be stale and are not refreshed. No image decoding, OCR, active links, embedded resources or external fetches. Selection filters output after full presentation parsing and source-wide budgets, and is not a privacy boundary. Browser text layout may differ; this is not Unicode sanitization.".into() });
    let html = match extracted.presentation {
        Some(presentation) => match render(&presentation.slides, MAX_HTML_BYTES) {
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
    fn sections_blank_hidden_and_shared_budget() {
        let slides = vec![
            pptx::Slide {
                index: 2,
                id: 256,
                part: "unused".into(),
                hidden: true,
                cached_fields: vec![],
                hyperlinks: vec![],
                blocks: vec![pptx::Block::Paragraph {
                    text: "雪😀<script>\r\n\t&".into(),
                }],
            },
            pptx::Slide {
                index: 4,
                id: 257,
                part: "unused".into(),
                hidden: false,
                cached_fields: vec![],
                hyperlinks: vec![],
                blocks: vec![],
            },
        ];
        let out = render(&slides, MAX_HTML_BYTES).unwrap();
        assert!(out.contains("<h1>Slide 2 (hidden)</h1>"));
        assert!(out.contains("雪😀&lt;script&gt;&#13;\n\t&amp;"));
        assert!(out.contains("<section>\n<h1>Slide 4</h1>\n</section>"));
        assert_eq!(render(&slides, out.len()).unwrap(), out);
        assert_eq!(render(&slides, out.len() - 1).unwrap_err().exit_code, 4);
    }
}
