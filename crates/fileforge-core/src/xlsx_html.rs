//! Explicit whole-workbook stored-value HTML, including hidden sheets, never rendering.
use crate::{
    offline_html::{append, paragraph},
    xlsx, xlsx_table, Diagnostic, Error, Policy, Report,
};
use serde::Serialize;
use std::{fs::File, path::Path, time::Instant};
pub const MAX_OUTPUT_BYTES: usize = xlsx_table::MAX_OUTPUT_BYTES;
pub const MAX_JSON_BYTES: usize = xlsx_table::MAX_JSON_BYTES;
pub const MAX_TOTAL_CELLS: usize = xlsx_table::MAX_CELLS;
const PREFIX: &str = "<!doctype html>\n<html><head><meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'\"><title>FileForge workbook</title><style>p,td{white-space:pre-wrap}td{vertical-align:top}</style></head><body>\n<p>All worksheets, including hidden and veryHidden sheets. Stored values only; not visual rendering.</p>\n";
const SUFFIX: &str = "</body></html>\n";
#[derive(Debug, Serialize)]
pub struct SheetSummary {
    pub source_index: usize,
    pub name: String,
    pub visibility: String,
    pub range: Option<xlsx::CellRange>,
    pub row_count: usize,
    pub column_count: usize,
}
#[derive(Debug, Serialize)]
pub struct Conversion {
    pub format: &'static str,
    pub scope: &'static str,
    pub sheets: Vec<SheetSummary>,
    pub content: String,
}
#[derive(Debug, Serialize)]
pub struct ConversionReport {
    #[serde(flatten)]
    pub report: Report,
    pub conversion: Option<Conversion>,
}
fn render(workbook: &xlsx::Workbook, limit: usize, cell_limit: usize) -> Result<Conversion, Error> {
    let mut content = String::new();
    let mut remaining_cells = cell_limit;
    let mut sheets = Vec::new();
    append(&mut content, PREFIX, limit)?;
    let range = workbook.selection.as_ref().and_then(|s| s.range);
    for (index, sheet) in workbook.sheets.iter().enumerate() {
        append(
            &mut content,
            &format!("<section>\n<h1>Sheet {}</h1>\n", index + 1),
            limit,
        )?;
        // Source names only enter escaped text, never attributes or markup.
        paragraph(&mut content, &sheet.name, limit)?;
        append(
            &mut content,
            match sheet.visibility.as_str() {
                "visible" => "<p>Visibility: visible</p>\n",
                "hidden" => "<p>Visibility: hidden (included)</p>\n",
                "veryHidden" => "<p>Visibility: veryHidden (included)</p>\n",
                _ => return Err(Error::security("Unexpected worksheet visibility")),
            },
            limit,
        )?;
        let table = xlsx_table::html_fragment(
            sheet,
            range,
            limit.saturating_sub(content.len()),
            remaining_cells,
        )?;
        remaining_cells = remaining_cells
            .checked_sub(
                table
                    .row_count
                    .checked_mul(table.column_count)
                    .ok_or_else(|| Error::security("Worksheet cell count overflow"))?,
            )
            .ok_or_else(|| Error::security("Workbook rectangular cell budget exceeded"))?;
        append(&mut content, &table.content, limit)?;
        append(&mut content, "</section>\n", limit)?;
        sheets.push(SheetSummary {
            source_index: index + 1,
            name: table.sheet_name,
            visibility: sheet.visibility.clone(),
            range: table.range,
            row_count: table.row_count,
            column_count: table.column_count,
        });
    }
    append(&mut content, SUFFIX, limit)?;
    Ok(Conversion {
        format: "html",
        scope: "all_worksheets_including_hidden_and_very_hidden",
        sheets,
        content,
    })
}
pub fn convert(policy: &Policy, path: &Path, range: Option<String>) -> ConversionReport {
    convert_opened(policy, path, range, policy.open(path))
}
pub(crate) fn convert_opened(
    policy: &Policy,
    path: &Path,
    range: Option<String>,
    file: Result<File, Error>,
) -> ConversionReport {
    let start = Instant::now();
    let extracted =
        xlsx::extract_selected_opened(policy, path, &xlsx::Selection { sheet: None, range }, file);
    let mut report = extracted.report;
    report.engine = "fileforge-xlsx-workbook-html";
    report.set_representation_fidelity("stored_cell_values_only");
    report.requested_target = Some("html".into());
    report
        .notices
        .retain(|d| d.code != "xlsx_selection" && d.code != "xlsx_subset");
    report.warnings.push(Diagnostic { code:"xlsx_all_sheets_html".into(), message:"Explicit all-sheets export includes every visible, hidden and veryHidden worksheet in workbook order, including empty sheets. Hidden data that is not normally shown may be exposed. Entire workbook parsed; range filters cells only, not a privacy or parsing-budget boundary. Sheet names/visibility are retained. Stored formula caches may be stale; no evaluation, formatting, date conversion, merged-cell filling or visual rendering. Missing selected formula caches fail the entire conversion. Missing cells become blank; empty-string and blank distinctions are lost. No source header is inferred, no active links, embedded resources or external fetching. Source text remains untrusted; this is not Unicode or prompt-injection sanitization.".into() });
    let conversion = extracted.workbook.and_then(|workbook| {
        match render(&workbook, MAX_OUTPUT_BYTES, MAX_TOTAL_CELLS) {
            Ok(conversion) => Some(conversion),
            Err(error) => {
                report.status = "failed";
                report.exit_code = error.exit_code;
                report.diagnostics.push(Diagnostic {
                    code: error.code.into(),
                    message: error.message,
                });
                None
            }
        }
    });
    report.duration_ms = start.elapsed().as_millis();
    ConversionReport { report, conversion }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn sheet(name: &str, visibility: &str, cells: Vec<xlsx::Cell>) -> xlsx::Sheet {
        xlsx::Sheet {
            name: name.into(),
            visibility: visibility.into(),
            part: "unused".into(),
            cells,
            array_formulas: vec![],
            merged_ranges: vec![],
            formula_anchors: vec![],
        }
    }
    fn cell(row: u32, column: u32, text: &str) -> xlsx::Cell {
        xlsx::Cell {
            row,
            column,
            style_index: None,
            formula: None,
            formula_metadata: None,
            value: Some(xlsx::Value::String(text.into())),
        }
    }
    fn book(sheets: Vec<xlsx::Sheet>) -> xlsx::Workbook {
        xlsx::Workbook {
            format: "xlsx",
            calculation_performed: false,
            cached_values_freshness: "unknown",
            date_system: "1900",
            sheets,
            number_format_metadata: None,
            selection: None,
        }
    }
    #[test]
    fn all_sheets_source_order_empty_hidden_and_name_escaping() {
        let b = book(vec![
            sheet(
                "雪😀<img src='https://evil.invalid'>&\r\n",
                "hidden",
                vec![cell(1, 1, "<script>x</script>")],
            ),
            sheet("empty", "veryHidden", vec![]),
            sheet("last", "visible", vec![]),
        ]);
        let out = render(&b, MAX_OUTPUT_BYTES, MAX_TOTAL_CELLS).unwrap();
        assert_eq!(out.sheets.len(), 3);
        assert_eq!(out.sheets[1].source_index, 2);
        assert_eq!(out.sheets[1].row_count, 0);
        assert!(out
            .content
            .contains("&lt;img src=&#39;https://evil.invalid&#39;&gt;&amp;&#13;\n"));
        assert!(out.content.contains("Visibility: veryHidden (included)"));
        assert!(out.content.contains("<table><tbody>\n</tbody></table>"));
        assert!(!out.content.contains("<script>"));
        assert_eq!(out.content.matches("Content-Security-Policy").count(), 1);
        assert_eq!(
            render(&b, out.content.len(), MAX_TOTAL_CELLS)
                .unwrap()
                .content,
            out.content
        );
        assert_eq!(
            render(&b, out.content.len() - 1, MAX_TOTAL_CELLS)
                .unwrap_err()
                .exit_code,
            4
        );
    }
    #[test]
    fn rectangular_cells_share_one_workbook_budget() {
        let b = book(vec![
            sheet("a", "visible", vec![cell(2, 2, "x")]),
            sheet("b", "hidden", vec![cell(2, 2, "y")]),
        ]);
        assert!(render(&b, MAX_OUTPUT_BYTES, 8).is_ok());
        assert_eq!(render(&b, MAX_OUTPUT_BYTES, 7).unwrap_err().exit_code, 4);
        let empty = book(vec![sheet("empty", "veryHidden", vec![])]);
        assert!(render(&empty, MAX_OUTPUT_BYTES, 0).is_ok());
    }
    #[test]
    fn missing_cache_and_unrepresentable_names_fail_entire_output() {
        let mut bad = cell(1, 1, "");
        bad.formula = Some("1+1".into());
        bad.value = None;
        let b = book(vec![
            sheet("good", "visible", vec![cell(1, 1, "x")]),
            sheet("bad", "hidden", vec![bad]),
        ]);
        assert_eq!(
            render(&b, MAX_OUTPUT_BYTES, MAX_TOTAL_CELLS)
                .unwrap_err()
                .code,
            "xlsx_missing_formula_cache"
        );
        for name in ["bad\0name", "bad\u{1b}name"] {
            let b = book(vec![sheet(name, "visible", vec![])]);
            assert_eq!(
                render(&b, MAX_OUTPUT_BYTES, MAX_TOTAL_CELLS)
                    .unwrap_err()
                    .exit_code,
                4
            );
        }
    }
}
