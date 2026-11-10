//! Explicit CSV/TSV re-encoding of decoded strings, never type inference or I/O writes.
use crate::{delimited, xlsx_table, Diagnostic, Error, Policy, Report};
use serde::Serialize;
use std::{path::Path, time::Instant};

pub use xlsx_table::ValuePolicy;
pub const MAX_OUTPUT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_JSON_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Serialize)]
pub struct ConvertedTable {
    pub source_format: delimited::Delimiter,
    pub format: delimited::Delimiter,
    pub encoding: &'static str,
    pub record_ending: &'static str,
    pub row_count: usize,
    /// Maximum row width; ragged rows are retained, not padded.
    pub column_count: usize,
    pub value_policy: ValuePolicy,
    pub content: String,
}
#[derive(Debug, Serialize)]
pub struct ConversionReport {
    #[serde(flatten)]
    pub report: Report,
    pub conversion: Option<ConvertedTable>,
}

fn render(
    table: &delimited::Table,
    target: delimited::Delimiter,
    policy: ValuePolicy,
    limit: usize,
) -> Result<String, Error> {
    // Count the exact output before allocation. Delimiters and ASCII quotes are
    // single bytes; quote doubling cannot split or alter a Unicode scalar.
    let mut count = 0usize;
    let mut charge = |n: usize| -> Result<(), Error> {
        count = count
            .checked_add(n)
            .filter(|n| *n <= limit)
            .ok_or_else(|| {
                Error::security("Delimited conversion exceeds output byte budget; no table emitted")
            })?;
        Ok(())
    };
    for row in &table.rows {
        charge(row.len().saturating_sub(1))?;
        charge(2)?; // CRLF, including a row containing just an empty field.
        for field in row {
            if policy == ValuePolicy::RejectFormulaLike && xlsx_table::formula_like(field) {
                return Err(Error { code: "delimited_formula_injection_risk", message: "Stored text may execute as a spreadsheet formula. Use HTML, or explicitly choose preserve to keep risky text unchanged".into(), exit_code: 3 });
            }
            charge(2)?;
            charge(field.len())?;
            charge(field.bytes().filter(|b| *b == b'"').count())?;
        }
    }
    let mut out = String::with_capacity(count);
    for row in &table.rows {
        for (i, field) in row.iter().enumerate() {
            if i != 0 {
                out.push(target.byte() as char);
            }
            out.push('"');
            for piece in field.split_inclusive('"') {
                out.push_str(piece);
                if piece.ends_with('"') {
                    out.push('"');
                }
            }
            out.push('"');
        }
        out.push_str("\r\n");
    }
    Ok(out)
}

pub fn convert(
    policy: &Policy,
    path: &Path,
    source: delimited::Delimiter,
    target: delimited::Delimiter,
    value_policy: ValuePolicy,
) -> ConversionReport {
    convert_opened(
        policy,
        path,
        source,
        target,
        value_policy,
        policy.open(path),
    )
}
pub(crate) fn convert_opened(
    policy: &Policy,
    path: &Path,
    source: delimited::Delimiter,
    target: delimited::Delimiter,
    value_policy: ValuePolicy,
    file: Result<std::fs::File, Error>,
) -> ConversionReport {
    let start = Instant::now();
    let extracted = delimited::extract_opened(policy, path, source, file);
    let mut report = extracted.report;
    report.engine = "fileforge-delimited-table";
    report.fidelity = "decoded_cell_strings";
    report.requested_target = Some(target.name().into());
    let conversion = extracted.table.and_then(|table| {
        match render(&table, target, value_policy, MAX_OUTPUT_BYTES) {
            Ok(content) => {
                report.warnings.push(Diagnostic { code: "delimited_reencoding".into(), message: "Decoded strings and ragged row widths retained; UTF-8 without BOM, every field quoted, CRLF record endings. Embedded field newlines are unchanged. Original quoting and record separators are not preserved; no header/type inference or formula evaluation. CSV/TSV importers differ, and quoting is not a spreadsheet-injection defense.".into() });
                if value_policy == ValuePolicy::Preserve {
                    report.warnings.push(Diagnostic { code: "delimited_preserve_risk".into(), message: "Explicit preserve keeps formula-like text unchanged; opening the output in a spreadsheet may execute it.".into() });
                }
                Some(ConvertedTable { source_format: source, format: target, encoding: "utf-8", record_ending: "crlf", row_count: table.row_count, column_count: table.column_count, value_policy, content })
            }
            Err(error) => {
                report.status = "failed"; report.exit_code = error.exit_code;
                report.diagnostics.push(Diagnostic { code: error.code.into(), message: error.message });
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
    fn table(rows: Vec<Vec<&str>>) -> delimited::Table {
        delimited::Table {
            format: delimited::Delimiter::Csv,
            encoding: "utf-8",
            delimiter: None,
            row_count: rows.len(),
            column_count: rows.iter().map(Vec::len).max().unwrap_or(0),
            rows: rows
                .into_iter()
                .map(|r| r.into_iter().map(str::to_owned).collect())
                .collect(),
        }
    }
    #[test]
    fn quotes_unicode_newlines_ragged_and_empty_records() {
        let t = table(vec![vec!["雪,\t\"\r\n", ""], vec!["001"], vec![""]]);
        for (target, separator) in [
            (delimited::Delimiter::Csv, ','),
            (delimited::Delimiter::Tsv, '\t'),
        ] {
            let out = render(&t, target, ValuePolicy::Preserve, MAX_OUTPUT_BYTES).unwrap();
            assert_eq!(
                out,
                format!("\"雪,\t\"\"\r\n\"{separator}\"\"\r\n\"001\"\r\n\"\"\r\n")
            );
            assert_eq!(
                render(&t, target, ValuePolicy::Preserve, out.len()).unwrap(),
                out
            );
            assert_eq!(
                render(&t, target, ValuePolicy::Preserve, out.len() - 1)
                    .unwrap_err()
                    .exit_code,
                4
            );
        }
        assert_eq!(
            render(
                &table(vec![]),
                delimited::Delimiter::Csv,
                ValuePolicy::default(),
                0
            )
            .unwrap(),
            ""
        );
    }
    #[test]
    fn all_fields_are_strings_and_reuse_injection_policy() {
        for s in [
            "=1+1",
            "+cmd",
            "-1",
            "@x",
            "\tplain",
            "\nplain",
            "\rplain",
            " \u{feff}=x",
            "\u{200e}=x",
            "＝x",
        ] {
            for target in [delimited::Delimiter::Csv, delimited::Delimiter::Tsv] {
                let t = table(vec![vec![s]]);
                assert_eq!(
                    render(&t, target, ValuePolicy::default(), MAX_OUTPUT_BYTES)
                        .unwrap_err()
                        .code,
                    "delimited_formula_injection_risk"
                );
                assert_eq!(
                    render(&t, target, ValuePolicy::Preserve, MAX_OUTPUT_BYTES).unwrap(),
                    format!("\"{s}\"\r\n")
                );
            }
        }
    }
}
