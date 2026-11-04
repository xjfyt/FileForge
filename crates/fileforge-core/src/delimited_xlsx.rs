//! Deterministic single-sheet XLSX containing only explicit inline-string cells.
//! No formulas, hyperlinks, source-selected ZIP paths, or inferred value types.
use crate::{delimited, Diagnostic, Error, Policy, Report};
use serde::Serialize;
use std::{
    io::{Cursor, Write},
    path::Path,
    time::Instant,
};

pub const MAX_CELLS: usize = 100_000;
pub const MAX_CELL_UTF16_UNITS: usize = 32_767;
pub const MAX_XML_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_OUTPUT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_JSON_BYTES: usize = 1024 * 1024;
const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const CONTENT_TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#;
const ROOT_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;
const WORKBOOK: &str = r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#;
const WORKBOOK_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#;

#[derive(Debug, Serialize)]
pub struct Metadata {
    pub source_format: delimited::Delimiter,
    pub format: &'static str,
    pub sheet_name: &'static str,
    pub cell_type: &'static str,
    pub row_count: usize,
    pub column_count: usize,
    pub cell_count: usize,
    pub row_widths: Vec<usize>,
    pub formulas_generated: bool,
    pub type_inference_performed: bool,
    pub current_reader_roundtrip_checked: bool,
}
pub struct Conversion {
    pub report: Report,
    pub metadata: Option<Metadata>,
    pub bytes: Option<Vec<u8>>,
}
fn invalid(message: &str) -> Error {
    Error {
        code: "unsupported_xlsx_text",
        message: message.into(),
        exit_code: 3,
    }
}
fn append(out: &mut String, s: &str, limit: usize) -> Result<(), Error> {
    if out.len().checked_add(s.len()).is_none_or(|n| n > limit) {
        return Err(Error::security(
            "Generated XLSX XML exceeds aggregate byte budget",
        ));
    }
    out.push_str(s);
    Ok(())
}
fn text(out: &mut String, source: &str, limit: usize) -> Result<(), Error> {
    if source.encode_utf16().count() > MAX_CELL_UTF16_UNITS {
        return Err(Error::security("XLSX cell exceeds 32767 UTF-16 code units"));
    }
    for (i, c) in source.char_indices() {
        if (c < ' ' && !matches!(c, '\t' | '\n' | '\r')) || matches!(c, '\u{fffe}' | '\u{ffff}') {
            return Err(invalid(
                "XML 1.0 forbidden characters are not accepted in XLSX text",
            ));
        }
        let rest = &source.as_bytes()[i..];
        // Escape a literal OOXML escape introducer exactly once, including _x005F_.
        if c == '_'
            && rest.len() >= 7
            && rest[1] == b'x'
            && rest[6] == b'_'
            && rest[2..6].iter().all(u8::is_ascii_hexdigit)
        {
            append(out, "_x005F_", limit)?;
        } else {
            let mut buf = [0; 4];
            append(
                out,
                match c {
                    '&' => "&amp;",
                    '<' => "&lt;",
                    '>' => "&gt;",
                    '"' => "&quot;",
                    '\'' => "&apos;",
                    '\r' => "&#13;",
                    _ => c.encode_utf8(&mut buf),
                },
                limit,
            )?;
        }
    }
    Ok(())
}
fn column(mut n: usize) -> String {
    let mut bytes = Vec::new();
    while n > 0 {
        n -= 1;
        bytes.push(b'A' + (n % 26) as u8);
        n /= 26;
    }
    bytes.reverse();
    String::from_utf8(bytes).expect("ASCII coordinate")
}
fn render(table: &delimited::Table) -> Result<(Vec<u8>, Metadata), Error> {
    let cells = table
        .rows
        .iter()
        .try_fold(0usize, |n, row| n.checked_add(row.len()))
        .filter(|n| *n <= MAX_CELLS)
        .ok_or_else(|| Error::security("XLSX conversion exceeds total cell budget"))?;
    let fixed = CONTENT_TYPES.len() + ROOT_RELS.len() + WORKBOOK.len() + WORKBOOK_RELS.len();
    let limit = MAX_XML_BYTES - fixed;
    let mut sheet = String::new();
    append(
        &mut sheet,
        &format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><worksheet xmlns=\"{MAIN}\"><sheetData>"
        ),
        limit,
    )?;
    for (r, row) in table.rows.iter().enumerate() {
        append(&mut sheet, &format!("<row r=\"{}\">", r + 1), limit)?;
        for (c, value) in row.iter().enumerate() {
            append(
                &mut sheet,
                &format!(
                    "<c r=\"{}{}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">",
                    column(c + 1),
                    r + 1
                ),
                limit,
            )?;
            text(&mut sheet, value, limit)?;
            append(&mut sheet, "</t></is></c>", limit)?;
        }
        append(&mut sheet, "</row>", limit)?;
    }
    append(&mut sheet, "</sheetData></worksheet>", limit)?;
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Stored)
        .system(zip::System::Unix)
        .last_modified_time(zip::DateTime::default())
        .unix_permissions(0o644);
    // Fixed names and five Stored members: ZIP framing is bounded independently
    // of the source, under 4 KiB, in addition to <=8 MiB aggregate XML.
    for (name, content) in [
        ("[Content_Types].xml", CONTENT_TYPES),
        ("_rels/.rels", ROOT_RELS),
        ("xl/workbook.xml", WORKBOOK),
        ("xl/_rels/workbook.xml.rels", WORKBOOK_RELS),
        ("xl/worksheets/sheet1.xml", sheet.as_str()),
    ] {
        archive
            .start_file(name, options)
            .map_err(|e| Error::io(std::io::Error::other(e)))?;
        archive.write_all(content.as_bytes()).map_err(Error::io)?;
    }
    let bytes = archive
        .finish()
        .map_err(|e| Error::io(std::io::Error::other(e)))?
        .into_inner();
    if bytes.len() > MAX_OUTPUT_BYTES {
        return Err(Error::security("Generated XLSX exceeds ZIP byte budget"));
    }
    Ok((
        bytes,
        Metadata {
            source_format: table.format,
            format: "xlsx",
            sheet_name: "Sheet1",
            cell_type: "inlineStr",
            row_count: table.row_count,
            column_count: table.column_count,
            cell_count: cells,
            row_widths: table.rows.iter().map(Vec::len).collect(),
            formulas_generated: false,
            type_inference_performed: false,
            current_reader_roundtrip_checked: false,
        },
    ))
}
// Reuse the existing reader's complete budget/structure rules, without any
// filesystem I/O. The decoded workbook is dropped before publication.
fn validate_readback(bytes: &[u8], table: &delimited::Table) -> Result<(), Error> {
    let book = crate::xlsx::parse(bytes).map_err(|e| Error {
        message: format!(
            "Generated XLSX exceeds or fails current reader admission: {}",
            e.message
        ),
        ..e
    })?;
    let valid =
        book.sheets.len() == 1
            && book.sheets[0].name == "Sheet1"
            && book.sheets[0].visibility == "visible"
            && book.sheets[0].cells.len() == table.rows.iter().map(Vec::len).sum::<usize>()
            && book.sheets[0]
                .cells
                .iter()
                .zip(table.rows.iter().enumerate().flat_map(|(r, row)| {
                    row.iter().enumerate().map(move |(c, value)| (r, c, value))
                }))
                .all(|(cell, (r, c, value))| {
                    cell.row as usize == r + 1
                        && cell.column as usize == c + 1
                        && cell.formula.is_none()
                        && matches!(&cell.value, Some(crate::xlsx::Value::String(actual)) if actual == value)
                });
    if !valid {
        return Err(Error {
            code: "xlsx_readback_mismatch",
            message: "Generated text cells failed exact in-memory readback; no workbook emitted"
                .into(),
            exit_code: 1,
        });
    }
    Ok(())
}
pub fn convert(policy: &Policy, path: &Path, format: delimited::Delimiter) -> Conversion {
    convert_opened(policy, path, format, policy.open(path))
}
pub(crate) fn convert_opened(
    policy: &Policy,
    path: &Path,
    format: delimited::Delimiter,
    file: Result<std::fs::File, Error>,
) -> Conversion {
    let start = Instant::now();
    let extracted = delimited::extract_opened(policy, path, format, file);
    let mut report = extracted.report;
    report.engine = "fileforge-delimited-xlsx";
    report.fidelity = "decoded_strings_in_explicit_text_cells_not_visual_fidelity";
    report.requested_target = Some("xlsx".into());
    let mut metadata = None;
    let mut bytes = None;
    if let Some(table) = extracted.table {
        match render(&table).and_then(|(artifact, mut info)| {
            validate_readback(&artifact, &table)?;
            info.current_reader_roundtrip_checked = true;
            Ok((artifact, info))
        }) {
            Ok((artifact, info)) => {
                report.warnings.push(Diagnostic { code: "delimited_xlsx_subset".into(), message: "One Sheet1 with explicit text cells, including formula-like strings and negative numbers; no formulas, type/header inference, hyperlinks or external relationships. Original BOM/quoting/record separators are not retained. Ragged row widths and explicit empty cells are stored; consumers may normalize empty cells, line endings, display or OOXML text escapes. Prepublication in-memory readback uses the current XLSX reader budgets and verifies exact text/coordinates; this adds bounded ZIP/XML parsing work and may reject inputs below writer limits. Not visual fidelity or validation of every Excel version. Copy/paste, editing or later CSV export may reinterpret text as formulas. Source content remains untrusted; not prompt-injection sanitization.".into() });
                metadata = Some(info);
                bytes = Some(artifact);
            }
            Err(e) => {
                report.status = "failed";
                report.exit_code = e.exit_code;
                report.diagnostics.push(Diagnostic {
                    code: e.code.into(),
                    message: e.message,
                });
            }
        }
    }
    report.duration_ms = start.elapsed().as_millis();
    Conversion {
        report,
        metadata,
        bytes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn table(rows: Vec<Vec<&str>>) -> delimited::Table {
        delimited::Table {
            format: delimited::Delimiter::Csv,
            encoding: "utf-8",
            row_count: rows.len(),
            column_count: rows.iter().map(Vec::len).max().unwrap_or(0),
            rows: rows
                .into_iter()
                .map(|r| r.into_iter().map(str::to_owned).collect())
                .collect(),
        }
    }
    #[test]
    fn deterministic_text_workbook_round_trips() {
        let source = table(vec![
            vec![
                "=1+1",
                "001",
                "-12",
                "",
                "雪😀",
                "\r\n\t",
                "_x0041__x005F_",
                "<script>&\"'",
            ],
            vec!["ragged"],
        ]);
        let (a, metadata) = render(&source).unwrap();
        assert_eq!(a, render(&source).unwrap().0);
        assert_eq!(metadata.row_widths, [8, 1]);
        let mut zip = zip::ZipArchive::new(Cursor::new(&a)).unwrap();
        assert_eq!(zip.len(), 5);
        for i in 0..zip.len() {
            let member = zip.by_index(i).unwrap();
            assert_eq!(member.compression(), zip::CompressionMethod::Stored);
            assert_eq!(member.unix_mode(), Some(0o100644));
        }
        drop(zip);
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("x.xlsx"), a).unwrap();
        let policy = Policy::new(dir.path(), MAX_OUTPUT_BYTES as u64).unwrap();
        let read = crate::xlsx::extract(&policy, Path::new("x.xlsx"));
        assert_eq!(read.report.exit_code, 0, "{:?}", read.report.diagnostics);
        let book = read.workbook.unwrap();
        for (cell, expected) in book.sheets[0]
            .cells
            .iter()
            .zip(source.rows.iter().flatten())
        {
            assert_eq!(
                cell.value,
                Some(crate::xlsx::Value::String(expected.clone()))
            );
            assert!(cell.formula.is_none());
        }
    }
    #[test]
    fn xml_and_cell_limits_fail_without_artifact() {
        for s in ["\u{0001}", "\u{000b}", "\u{fffe}", "\u{ffff}"] {
            assert!(render(&table(vec![vec![s]])).is_err());
        }
        let exact = "😀".repeat(16383) + "a";
        assert!(render(&table(vec![vec![&exact]])).is_ok());
        assert!(render(&table(vec![vec![&(exact + "a")]])).is_err());
        let mut out = String::new();
        text(&mut out, "&", 5).unwrap();
        assert_eq!(out, "&amp;");
        assert!(text(&mut String::new(), "&", 4).is_err());
    }
    #[test]
    fn total_cells_and_empty_workbook() {
        assert_eq!(render(&table(vec![])).unwrap().1.cell_count, 0);
        let mut t = table(vec![]);
        // Real parser has <=10000 rows; use 1000 rows of 100 explicit cells.
        t.rows = vec![vec![String::new(); 100]; 1000];
        t.row_count = 1000;
        t.column_count = 100;
        assert_eq!(render(&t).unwrap().1.cell_count, MAX_CELLS);
        t.rows[0].push(String::new());
        assert!(render(&t).is_err());
    }
    #[test]
    fn aggregate_xml_budget_exact_and_one_byte_over() {
        let mut source = table(vec![vec![""]; 60]);
        let initial = render(&source).unwrap().0;
        let mut zip = zip::ZipArchive::new(Cursor::new(initial)).unwrap();
        let overhead: usize = (0..zip.len())
            .map(|i| zip.by_index(i).unwrap().size() as usize)
            .sum();
        let mut remaining = MAX_XML_BYTES - overhead;
        for row in &mut source.rows {
            let count = (remaining / 5).min(MAX_CELL_UTF16_UNITS - 4);
            row[0] = "&".repeat(count);
            remaining -= count * 5;
        }
        assert!(remaining < 5);
        source.rows.last_mut().unwrap()[0].push_str(&"a".repeat(remaining));
        let exact = render(&source).unwrap().0;
        let mut zip = zip::ZipArchive::new(Cursor::new(exact)).unwrap();
        assert_eq!(
            (0..zip.len())
                .map(|i| zip.by_index(i).unwrap().size() as usize)
                .sum::<usize>(),
            MAX_XML_BYTES
        );
        source.rows.last_mut().unwrap()[0].push('a');
        assert!(render(&source).is_err());
    }
    #[test]
    fn current_reader_size_boundary_and_node_budget_are_enforced() {
        let mut table = table(vec![vec![""]; 130]);
        let overhead = render(&table).unwrap().0.len();
        let mut remaining = crate::xlsx::MAX_INPUT_BYTES as usize - overhead;
        for row in &mut table.rows {
            let count = remaining.min(MAX_CELL_UTF16_UNITS);
            row[0] = "a".repeat(count);
            remaining -= count;
        }
        assert_eq!(remaining, 0);
        let exact = render(&table).unwrap().0;
        assert_eq!(exact.len(), crate::xlsx::MAX_INPUT_BYTES as usize);
        validate_readback(&exact, &table).unwrap();
        table.rows.last_mut().unwrap()[0].push('a');
        let over = render(&table).unwrap().0;
        assert_eq!(over.len(), crate::xlsx::MAX_INPUT_BYTES as usize + 1);
        assert_eq!(validate_readback(&over, &table).unwrap_err().exit_code, 4);
        // Even a ZIP below 4 MiB can exceed retained expanded-namespace/XML work.
        table.rows = vec![vec![String::new(); 100]; 500];
        table.row_count = 500;
        table.column_count = 100;
        let many = render(&table).unwrap().0;
        assert!(many.len() < crate::xlsx::MAX_INPUT_BYTES as usize);
        assert_eq!(validate_readback(&many, &table).unwrap_err().exit_code, 4);
    }
}
