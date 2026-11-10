//! Bounded, standalone HTML tables from explicit UTF-8 CSV/TSV. Never writes files.
use crate::{delimited, Diagnostic, Error, Policy, Report};
use std::path::Path;
use std::time::Instant;

pub const MAX_JSON_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_HTML_BYTES: usize = 16 * 1024 * 1024;
const PREFIX: &str = "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'\"><title>FileForge table</title><style>td{white-space:pre-wrap;vertical-align:top}</style></head><body><table><tbody>\n";
const SUFFIX: &str = "</tbody></table></body></html>\n";

fn append(out: &mut String, text: &str, limit: usize) -> Result<(), Error> {
    if text.len() > limit.saturating_sub(out.len()) {
        return Err(Error::security(
            "HTML exceeds output byte budget; no HTML emitted",
        ));
    }
    out.push_str(text);
    Ok(())
}
fn render(table: &delimited::Table, limit: usize) -> Result<String, Error> {
    let mut out = String::new();
    append(&mut out, PREFIX, limit)?;
    for row in &table.rows {
        append(&mut out, "<tr>", limit)?;
        for cell in row {
            append(&mut out, "<td>", limit)?;
            for ch in cell.chars() {
                let mut buffer = [0; 4];
                let escaped = match ch {
                    '&' => "&amp;",
                    '<' => "&lt;",
                    '>' => "&gt;",
                    '"' => "&quot;",
                    '\'' => "&#39;",
                    // References avoid HTML source newline normalization and terminal controls.
                    '\r' => "&#13;",
                    c if (c as u32) < 0x20 && c != '\n' && c != '\t' => {
                        append(&mut out, &format!("&#x{:X};", c as u32), limit)?;
                        continue;
                    }
                    c => c.encode_utf8(&mut buffer),
                };
                append(&mut out, escaped, limit)?;
            }
            append(&mut out, "</td>", limit)?;
        }
        append(&mut out, "</tr>\n", limit)?;
    }
    append(&mut out, SUFFIX, limit)?;
    Ok(out)
}

/// Prepare the entire HTML document in memory. A failed report never has HTML.
/// Input bytes are parsed through the same confined handle and limits as extraction.
/// No header, type, formula, link or external-resource interpretation is performed.
pub fn convert(
    policy: &Policy,
    path: &Path,
    format: delimited::Delimiter,
) -> (Report, Option<String>) {
    convert_opened(policy, path, format, policy.open(path))
}

pub(crate) fn convert_opened(
    policy: &Policy,
    path: &Path,
    format: delimited::Delimiter,
    file: Result<std::fs::File, Error>,
) -> (Report, Option<String>) {
    let start = Instant::now();
    let extracted = delimited::extract_opened(policy, path, format, file);
    let mut report = extracted.report;
    report.engine = "fileforge-delimited-html";
    report.fidelity = "decoded_cell_strings";
    report.requested_target = Some("html".into());
    let html = match extracted.table {
        Some(table) => match render(&table, MAX_HTML_BYTES) {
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
    fn c1_and_leading_newline_remain_literal() {
        let text: String = std::iter::once('\n')
            .chain((0x80..=0x9f).map(|n| char::from_u32(n).unwrap()))
            .collect();
        let table = delimited::Table {
            format: delimited::Delimiter::Csv,
            encoding: "utf-8",
            delimiter: None,
            row_count: 1,
            column_count: 1,
            rows: vec![vec![text.clone()]],
        };
        let html = render(&table, MAX_HTML_BYTES).unwrap();
        assert!(html.contains(&format!("<td>{text}</td>")));
    }
    #[test]
    fn escaping_ragged_strings_and_exact_budget() {
        let table = delimited::Table {
            format: delimited::Delimiter::Csv,
            encoding: "utf-8",
            delimiter: None,
            row_count: 2,
            column_count: 2,
            rows: vec![
                vec!["<script>\"'&雪\r\n\x1b".into(), "=1+1".into()],
                vec![" 001 ".into()],
            ],
        };
        let html = render(&table, MAX_HTML_BYTES).unwrap();
        assert!(
            html.contains("<td>&lt;script&gt;&quot;&#39;&amp;雪&#13;\n&#x1B;</td><td>=1+1</td>")
        );
        assert!(html.contains("<tr><td> 001 </td></tr>"));
        assert!(!html.contains("<th>"));
        assert!(render(&table, html.len()).is_ok());
        assert!(render(&table, html.len() - 1).is_err());
    }
}
