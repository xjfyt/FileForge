//! A text-only workbook with one sheet per admitted PDF ruled grid.

use super::{adaptive_archive, append, column, text, MAIN, MAX_XML_BYTES, ROOT_RELS};
use crate::{pdf_text, xlsx, Diagnostic, Error, Policy, Report};
use serde::Serialize;
use std::{fmt::Write, path::Path, time::Instant};

const RELS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PACKAGE_RELS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const CONTENT_TYPE_NS: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const CONTENT_TYPE_BASE: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml";

#[derive(Debug, Serialize)]
pub struct Sheet {
    pub name: String,
    pub source_page: u32,
    pub rows: usize,
    pub columns: usize,
    pub merged_cells: usize,
}

#[derive(Debug, Serialize)]
pub struct Metadata {
    pub format: &'static str,
    pub page_count: u32,
    pub pages_selected: Vec<u32>,
    pub pages_needing_ocr: Vec<u32>,
    pub table_pages_limited: Vec<u32>,
    pub sheets: Vec<Sheet>,
}

pub struct Conversion {
    pub report: Report,
    pub metadata: Option<Metadata>,
    pub bytes: Option<Vec<u8>>,
}

fn merged(cell: &pdf_text::TableCell) -> bool {
    cell.row_span > 1 || cell.column_span > 1
}

fn address(row: usize, col: usize) -> String {
    format!("{}{row}", column(col))
}

fn worksheet(table: &pdf_text::Table, limit: usize) -> Result<String, Error> {
    let mut xml = String::new();
    append(
        &mut xml,
        &format!("<worksheet xmlns=\"{MAIN}\"><sheetData>"),
        limit,
    )?;
    let mut cells = table.cells.iter().collect::<Vec<_>>();
    cells.sort_unstable_by_key(|cell| (cell.row, cell.column));
    for row in cells.chunk_by(|left, right| left.row == right.row) {
        append(&mut xml, &format!("<row r=\"{}\">", row[0].row), limit)?;
        for cell in row {
            append(
                &mut xml,
                &format!(
                    "<c r=\"{}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">",
                    address(cell.row, cell.column)
                ),
                limit,
            )?;
            text(&mut xml, &cell.text, limit)?;
            append(&mut xml, "</t></is></c>", limit)?;
        }
        append(&mut xml, "</row>", limit)?;
    }
    append(&mut xml, "</sheetData>", limit)?;
    let mut merges = cells.into_iter().filter(|cell| merged(cell)).peekable();
    if merges.peek().is_some() {
        append(&mut xml, "<mergeCells>", limit)?;
        for cell in merges {
            let first = address(cell.row, cell.column);
            let last = address(
                cell.row + cell.row_span - 1,
                cell.column + cell.column_span - 1,
            );
            append(
                &mut xml,
                &format!("<mergeCell ref=\"{first}:{last}\"/>"),
                limit,
            )?;
        }
        append(&mut xml, "</mergeCells>", limit)?;
    }
    append(&mut xml, "</worksheet>", limit)?;
    Ok(xml)
}

fn render(tables: &[pdf_text::Table]) -> Result<(Vec<u8>, Vec<Sheet>), Error> {
    if tables.is_empty() {
        return Err(Error {
            code: "pdf_no_ruled_tables",
            message: "No supported ruled table was found in the requested PDF pages".into(),
            exit_code: 3,
        });
    }
    if tables.len() > xlsx::MAX_SHEETS {
        return Err(Error::security(
            "PDF tables exceed the XLSX sheet budget; select fewer pages",
        ));
    }
    let mut types = format!("<Types xmlns=\"{CONTENT_TYPE_NS}\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"{CONTENT_TYPE_BASE}.sheet.main+xml\"/>");
    let mut book = format!("<workbook xmlns=\"{MAIN}\" xmlns:r=\"{RELS}\"><sheets>");
    let mut rels = format!("<Relationships xmlns=\"{PACKAGE_RELS}\">");
    let mut sheets = Vec::with_capacity(tables.len());
    let mut paths = Vec::with_capacity(tables.len());
    for (i, table) in tables.iter().enumerate() {
        let index = i + 1;
        let name = format!("Table {index}");
        let path = format!("worksheets/sheet{index}.xml");
        write!(
            types,
            "<Override PartName=\"/xl/{path}\" ContentType=\"{CONTENT_TYPE_BASE}.worksheet+xml\"/>"
        )
        .expect("write to String");
        write!(
            book,
            "<sheet name=\"{name}\" sheetId=\"{index}\" r:id=\"rId{index}\"/>"
        )
        .expect("write to String");
        write!(
            rels,
            "<Relationship Id=\"rId{index}\" Type=\"{RELS}/worksheet\" Target=\"{path}\"/>"
        )
        .expect("write to String");
        paths.push(format!("xl/{path}"));
        sheets.push(Sheet {
            name,
            source_page: table.page,
            rows: table.rows,
            columns: table.columns,
            merged_cells: table.cells.iter().filter(|cell| merged(cell)).count(),
        });
    }
    types.push_str("</Types>");
    book.push_str("</sheets></workbook>");
    rels.push_str("</Relationships>");
    let mut remaining = MAX_XML_BYTES - (types.len() + ROOT_RELS.len() + book.len() + rels.len());
    let mut worksheets = Vec::with_capacity(tables.len());
    for table in tables {
        let xml = worksheet(table, remaining)?;
        remaining -= xml.len();
        worksheets.push(xml);
    }
    let mut parts = vec![
        ("[Content_Types].xml", types.as_str()),
        ("_rels/.rels", ROOT_RELS),
        ("xl/workbook.xml", book.as_str()),
        ("xl/_rels/workbook.xml.rels", rels.as_str()),
    ];
    parts.extend(
        paths
            .iter()
            .zip(&worksheets)
            .map(|(name, xml)| (name.as_str(), xml.as_str())),
    );
    let artifact = adaptive_archive(&parts)?;
    validate_readback(&artifact, tables, &sheets)?;
    Ok((artifact, sheets))
}

fn validate_readback(
    bytes: &[u8],
    tables: &[pdf_text::Table],
    sheets: &[Sheet],
) -> Result<(), Error> {
    let workbook = xlsx::parse(bytes)?;
    let valid = workbook.sheets.len() == sheets.len()
        && workbook.sheets.iter().zip(tables).zip(sheets).all(|((actual, table), expected)| {
            let mut cells = table.cells.iter().collect::<Vec<_>>();
            cells.sort_unstable_by_key(|cell| (cell.row, cell.column));
            actual.name == expected.name && actual.visibility == "visible"
                && actual.cells.len() == cells.len()
                && actual.cells.iter().zip(&cells).all(|(actual, source)| {
                    actual.row as usize == source.row && actual.column as usize == source.column
                        && actual.formula.is_none()
                        && matches!(&actual.value, Some(xlsx::Value::String(value)) if value == &source.text)
                })
                && actual.merged_ranges.len() == expected.merged_cells
                && actual.merged_ranges.iter().zip(cells.into_iter().filter(|cell| merged(cell))).all(|(actual, source)| {
                    actual.start_row as usize == source.row && actual.start_column as usize == source.column
                        && actual.end_row as usize == source.row + source.row_span - 1
                        && actual.end_column as usize == source.column + source.column_span - 1
                })
        });
    if !valid {
        return Err(Error {
            code: "xlsx_readback_mismatch",
            message: "Generated workbook does not match the PDF table text or merged geometry"
                .into(),
            exit_code: 1,
        });
    }
    Ok(())
}

pub fn convert(policy: &Policy, input: &Path, pages: Option<&str>) -> Conversion {
    let start = Instant::now();
    let extracted = pdf_text::extract_with_tables(
        policy,
        input,
        pdf_text::ExtractOptions {
            allow_partial_pages: false,
            pages,
        },
    );
    let mut report = extracted.report;
    report.engine = "fileforge-pdf-table-xlsx";
    report.requested_target = Some("xlsx".into());
    let mut bytes = None;
    let mut metadata = None;
    if let Some(document) = extracted.document {
        let tables = document.tables.as_deref().unwrap_or_default();
        match render(tables) {
            Ok((artifact, sheets)) => {
                report.set_representation_fidelity("ruled_pdf_table_text_and_merged_geometry");
                report.losses.push(Diagnostic {
                    code: "pdf_table_workbook_subset".into(),
                    message: "Only supported ruled grids are exported. Other page content, cell styles and page layout are omitted. Values are text. Tables are neither joined across pages nor inferred from whitespace.".into(),
                });
                metadata = Some(Metadata {
                    format: "xlsx",
                    page_count: document.page_count,
                    pages_selected: document.pages_selected,
                    pages_needing_ocr: document.pages_needing_ocr,
                    table_pages_limited: document.table_pages_limited,
                    sheets,
                });
                bytes = Some(artifact);
            }
            Err(error) => {
                report.status = "failed";
                report.exit_code = error.exit_code;
                report.diagnostics.push(Diagnostic {
                    code: error.code.into(),
                    message: error.message,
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

    #[test]
    fn multiple_tables_keep_literal_cells_and_independent_sheet_identity() {
        let table = |page, literal: &str| pdf_text::Table {
            page,
            rows: 1,
            columns: 1,
            cells: vec![pdf_text::TableCell {
                row: 1,
                column: 1,
                row_span: 1,
                column_span: 1,
                text: literal.into(),
            }],
        };
        let tables = [table(2, "=1+2"), table(7, "00123")];
        let (bytes, metadata) = render(&tables).unwrap();
        assert_eq!(
            metadata
                .iter()
                .map(|sheet| sheet.source_page)
                .collect::<Vec<_>>(),
            [2, 7]
        );
        assert_eq!(render(&tables).unwrap().0, bytes);
        let workbook = xlsx::parse(&bytes).unwrap();
        for (index, expected) in ["=1+2", "00123"].into_iter().enumerate() {
            let sheet = &workbook.sheets[index];
            assert_eq!(sheet.name, format!("Table {}", index + 1));
            assert!(sheet.cells[0].formula.is_none());
            assert!(
                matches!(&sheet.cells[0].value, Some(xlsx::Value::String(value)) if value == expected)
            );
        }
    }
}
