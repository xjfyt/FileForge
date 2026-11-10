//! Bounded OpenDocument (ODT/ODS/ODP) stored-text extraction.
//!
//! An OpenDocument file is a ZIP package whose `content.xml` holds the whole
//! body. This reads the body text in document order and reports the flavour it
//! found, but performs no layout, styling, formula evaluation or image work.
use crate::markup::{self, Element, Node, ParseError};
use crate::textutil::normalize_lines;
use crate::{Diagnostic, Error, Format, Policy, Report};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::time::Instant;

pub const MAX_INPUT_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_TEXT_CHARS: usize = 8 * 1024 * 1024;
pub const MAX_JSON_BYTES: usize = 32 * 1024 * 1024;

fn invalid(message: impl Into<String>) -> Error {
    Error {
        code: "invalid_odf",
        message: message.into(),
        exit_code: 2,
    }
}
fn unsupported(message: impl Into<String>) -> Error {
    Error {
        code: "unsupported_odf",
        message: message.into(),
        exit_code: 3,
    }
}
fn budget() -> Error {
    Error {
        code: "security_rejected",
        message: "ODF extraction budget exceeded".into(),
        exit_code: 4,
    }
}
fn encrypted() -> Error {
    Error {
        code: "encrypted_document",
        message: "OpenDocument package is encrypted; FileForge does not decrypt documents".into(),
        exit_code: 3,
    }
}

fn markup_error(error: ParseError) -> Error {
    match error {
        ParseError::Malformed => invalid("Malformed OpenDocument content.xml"),
        ParseError::Budget => budget(),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Flavor {
    Text,
    Spreadsheet,
    Presentation,
}

impl Flavor {
    fn name(self) -> &'static str {
        match self {
            Self::Text => "odt",
            Self::Spreadsheet => "ods",
            Self::Presentation => "odp",
        }
    }

    fn from_mimetype(mimetype: &str) -> Option<Self> {
        let mimetype = mimetype.trim();
        if mimetype.starts_with("application/vnd.oasis.opendocument.text") {
            Some(Self::Text)
        } else if mimetype.starts_with("application/vnd.oasis.opendocument.spreadsheet") {
            Some(Self::Spreadsheet)
        } else if mimetype.starts_with("application/vnd.oasis.opendocument.presentation") {
            Some(Self::Presentation)
        } else {
            None
        }
    }

    /// The flavour container that `office:body` holds, if it is one we know.
    fn of_body(body: &Element) -> Option<(Self, &Element)> {
        body.elements().find_map(|child| match child.name.as_str() {
            "text" => Some((Self::Text, child)),
            "spreadsheet" => Some((Self::Spreadsheet, child)),
            "presentation" => Some((Self::Presentation, child)),
            _ => None,
        })
    }
}

pub use crate::stored::{Document, ExtractionReport, Section};

fn charge(left: &mut usize, count: usize) -> Result<(), Error> {
    *left = left.checked_sub(count).ok_or_else(budget)?;
    Ok(())
}

fn append(out: &mut String, text: &str, left: &mut usize) -> Result<(), Error> {
    charge(left, text.chars().count())?;
    out.push_str(text);
    Ok(())
}

/// Inline text of one paragraph-level element.
///
/// `text:s` carries a run length instead of spaces, `text:tab` and
/// `text:line-break` are empty elements standing for a character, and every
/// other child contributes its own text.
fn inline(element: &Element, out: &mut String, left: &mut usize) -> Result<(), Error> {
    for child in &element.children {
        match child {
            Node::Text(text) => append(out, text, left)?,
            Node::Element(inner) => match inner.name.as_str() {
                "s" => {
                    let count = repeat(inner, "c")?;
                    charge(left, count)?;
                    out.extend(std::iter::repeat_n(' ', count));
                }
                "tab" => append(out, "\t", left)?,
                "line-break" => append(out, "\n", left)?,
                // Comments and change marks are not body content.
                "annotation" | "tracked-changes" => {}
                _ => inline(inner, out, left)?,
            },
        }
    }
    Ok(())
}

fn repeat(element: &Element, attribute: &str) -> Result<usize, Error> {
    let Some(value) = element.attr(attribute) else {
        return Ok(1);
    };
    let value = value.trim_ascii();
    let digits = value
        .strip_prefix('+')
        .unwrap_or(value)
        .trim_start_matches('0');
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid(format!("{attribute} must be a positive integer")));
    }
    digits.parse().map_err(|_| budget())
}

/// Collect the paragraphs of a Word-processing body in document order.
fn collect_blocks(element: &Element, out: &mut String, left: &mut usize) -> Result<(), Error> {
    for child in element.elements() {
        match child.name.as_str() {
            "p" | "h" => {
                inline(child, out, left)?;
                append(out, "\n", left)?;
            }
            // A table is one block of tab-delimited rows, not a list of cells.
            "table" => collect_rows(child, out, false, left)?,
            "annotation" | "tracked-changes" => {}
            _ => collect_blocks(child, out, left)?,
        }
    }
    Ok(())
}

fn collect_rows(
    element: &Element,
    rows: &mut String,
    stored_values: bool,
    left: &mut usize,
) -> Result<(), Error> {
    for child in element.elements() {
        match child.name.as_str() {
            "table-row" => {
                let copies = repeat(child, "number-rows-repeated")?;
                let row = row_text(child, stored_values, *left / copies)?;
                if row.trim().is_empty() {
                    // Normalization retains at most one interior blank line.
                    // Trailing empty ranges are common in real workbooks.
                    if !rows.is_empty() && !rows.ends_with("\n\n") {
                        append(rows, "\n", left)?;
                    }
                    continue;
                }
                let count = (row.chars().count() + 1)
                    .checked_mul(copies)
                    .ok_or_else(budget)?;
                charge(left, count)?;
                for _ in 0..copies {
                    rows.push_str(&row);
                    rows.push('\n');
                }
            }
            // A nested table is a separate sheet-like object; keep the outer
            // table's geometry intact and skip it.
            "table" => {}
            _ => collect_rows(child, rows, stored_values, left)?,
        }
    }
    Ok(())
}

fn stored_cell_value(cell: &Element) -> Option<&str> {
    let attr = match cell.attr("value-type")? {
        "float" | "percentage" | "currency" => "value",
        "date" => "date-value",
        "time" => "time-value",
        "boolean" => "boolean-value",
        "string" => "string-value",
        _ => return None,
    };
    cell.attr(attr)
}

fn row_text(row: &Element, stored_values: bool, mut left: usize) -> Result<String, Error> {
    let mut line = String::new();
    let mut tabs = 0usize;
    for cell in row.elements() {
        if !matches!(cell.name.as_str(), "table-cell" | "covered-table-cell") {
            continue;
        }
        let copies = repeat(cell, "number-columns-repeated")?;
        let mut text = String::new();
        let mut cell_left = left / copies;
        for paragraph_element in cell.elements().filter(|e| e.is("p")) {
            if !text.is_empty() {
                append(&mut text, " ", &mut cell_left)?;
            }
            inline(paragraph_element, &mut text, &mut cell_left)?;
        }
        let value = if text.is_empty() && stored_values && cell.is("table-cell") {
            stored_cell_value(cell).unwrap_or("")
        } else {
            &text
        };
        if value.is_empty() {
            tabs = tabs.saturating_add(copies);
            continue;
        }
        let count = value
            .chars()
            .count()
            .checked_mul(copies)
            .and_then(|chars| chars.checked_add(tabs))
            .and_then(|chars| chars.checked_add(copies - 1))
            .ok_or_else(budget)?;
        charge(&mut left, count)?;
        line.extend(std::iter::repeat_n('\t', tabs));
        line.push_str(value);
        for _ in 1..copies {
            line.push('\t');
            line.push_str(value);
        }
        tabs = 1;
    }
    Ok(line)
}

fn text_sections(body: &Element) -> Result<Vec<Section>, Error> {
    let mut blocks = String::new();
    let mut left = MAX_TEXT_CHARS;
    collect_blocks(body, &mut blocks, &mut left)?;
    let text = normalize_lines(&blocks, false);
    Ok(vec![Section {
        name: "Body".into(),
        text,
    }])
}

fn spreadsheet_sections(body: &Element) -> Result<Vec<Section>, Error> {
    let mut sections = Vec::new();
    let mut left = MAX_TEXT_CHARS;
    for table in body.elements().filter(|element| element.is("table")) {
        let name = table.attr("name").unwrap_or("Sheet").to_owned();
        let mut rows = String::new();
        collect_rows(table, &mut rows, true, &mut left)?;
        let text = normalize_lines(&rows, true);
        sections.push(Section { name, text });
    }
    Ok(sections)
}

fn presentation_sections(body: &Element) -> Result<Vec<Section>, Error> {
    let mut pages = Vec::new();
    body.descendants("page", &mut pages);
    let mut sections = Vec::with_capacity(pages.len());
    let mut left = MAX_TEXT_CHARS;
    for (index, page) in pages.iter().enumerate() {
        let mut paragraphs = String::new();
        collect_page_paragraphs(page, &mut paragraphs, &mut left)?;
        let text = normalize_lines(&paragraphs, false);
        sections.push(Section {
            name: format!("Slide {}", index + 1),
            text,
        });
    }
    Ok(sections)
}

fn collect_page_paragraphs(
    element: &Element,
    out: &mut String,
    left: &mut usize,
) -> Result<(), Error> {
    for child in element.elements() {
        match child.name.as_str() {
            "p" | "h" => {
                inline(child, out, left)?;
                append(out, "\n", left)?;
            }
            // Speaker notes belong to the notes page, not the slide surface.
            "notes" => {}
            _ => collect_page_paragraphs(child, out, left)?,
        }
    }
    Ok(())
}

fn assemble(flavor: Flavor, sections: Vec<Section>) -> Result<Document, Error> {
    let mut text = String::new();
    let mut left = MAX_TEXT_CHARS;
    for (index, section) in sections.iter().enumerate() {
        if index > 0 {
            let separator = if flavor == Flavor::Presentation {
                "\n\n"
            } else {
                "\n"
            };
            append(&mut text, separator, &mut left)?;
        }
        match flavor {
            Flavor::Text => {}
            Flavor::Spreadsheet => {
                append(&mut text, "## ", &mut left)?;
                append(&mut text, &section.name, &mut left)?;
                append(&mut text, "\n", &mut left)?;
            }
            Flavor::Presentation => {
                append(&mut text, "--- ", &mut left)?;
                append(&mut text, &section.name, &mut left)?;
                append(&mut text, " ---\n", &mut left)?;
            }
        }
        append(&mut text, &section.text, &mut left)?;
    }
    let text = if flavor == Flavor::Text {
        text
    } else {
        normalize_lines(&text, flavor == Flavor::Spreadsheet)
    };
    if text.trim().is_empty() {
        return Err(unsupported(
            "OpenDocument package contains no stored body text (images or drawings only)",
        ));
    }
    Ok(Document {
        format: flavor.name(),
        text,
        sections,
    })
}

fn parse_package(bytes: &[u8]) -> Result<(Flavor, Document), Error> {
    let mut parts = crate::xlsx::decode_selected_parts(
        bytes,
        &["mimetype", "content.xml", "META-INF/manifest.xml"],
    )
    .map_err(|error| {
        if error.code == "invalid_xlsx" {
            invalid("OpenDocument package is not a readable ZIP container")
        } else {
            error
        }
    })?;
    if let Some(manifest) = parts.remove("META-INF/manifest.xml") {
        let manifest = markup::parse(&manifest).map_err(|error| match error {
            ParseError::Malformed => invalid("Malformed OpenDocument manifest"),
            ParseError::Budget => budget(),
        })?;
        let mut encrypted_parts = Vec::new();
        manifest.descendants("encryption-data", &mut encrypted_parts);
        if manifest.is("encryption-data") || !encrypted_parts.is_empty() {
            return Err(encrypted());
        }
    }
    let declared = parts.remove("mimetype").and_then(|bytes| {
        std::str::from_utf8(&bytes)
            .ok()
            .and_then(Flavor::from_mimetype)
    });
    let content = parts
        .remove("content.xml")
        .ok_or_else(|| invalid("OpenDocument package has no content.xml"))?;
    let root = markup::parse(&content).map_err(markup_error)?;
    drop(content);
    let mut bodies = Vec::new();
    root.descendants("body", &mut bodies);
    let body = bodies
        .first()
        .copied()
        .or_else(|| root.is("body").then_some(&root))
        .ok_or_else(|| invalid("OpenDocument content.xml has no office:body"))?;
    let found = Flavor::of_body(body);
    let flavor = found
        .map(|(flavor, _)| flavor)
        .or(declared)
        .ok_or_else(|| {
            unsupported(
                "OpenDocument package is neither a text, spreadsheet nor presentation document",
            )
        })?;
    let container = found.map(|(_, element)| element).unwrap_or(body);
    let sections = match flavor {
        Flavor::Text => text_sections(container)?,
        Flavor::Spreadsheet => spreadsheet_sections(container)?,
        Flavor::Presentation => presentation_sections(container)?,
    };
    let document = assemble(flavor, sections)?;
    Ok((flavor, document))
}

pub fn extract(policy: &Policy, path: &Path) -> ExtractionReport {
    extract_opened(policy, path, policy.open(path))
}

pub(crate) fn extract_opened(
    policy: &Policy,
    path: &Path,
    file: Result<File, Error>,
) -> ExtractionReport {
    let start = Instant::now();
    let mut report = Report::new(path);
    report.engine = "fileforge-odf";
    report.fidelity = "stored_text_only_no_layout";
    let result = (|| {
        let file = file?;
        let size = file.metadata().map_err(Error::io)?.len();
        report.input.size_bytes = Some(size);
        let limit = policy.max_bytes.min(MAX_INPUT_BYTES);
        if size > limit {
            return Err(budget());
        }
        let mut bytes = Vec::new();
        let read = file.take(limit + 1).read_to_end(&mut bytes);
        report.input.bytes_probed = bytes.len();
        read.map_err(Error::io)?;
        if bytes.len() as u64 > limit {
            return Err(budget());
        }
        report.input.detected_format = Some(Format::Odf);
        report.input.evidence = Some("odf_content_xml");
        parse_package(&bytes).map(|(_, document)| document)
    })();
    let mut document = None;
    match result {
        Ok(parsed) => {
            report.status = "success";
            document = Some(parsed);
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
    report.duration_ms = start.elapsed().as_millis();
    ExtractionReport { report, document }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testzip::package;

    const HEAD: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content
 xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
 xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"
 xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0"
 xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"
 office:version="1.2"><office:body>"#;
    const TAIL: &str = "</office:body></office:document-content>";

    fn archive(mimetype: &str, body: &str) -> Vec<u8> {
        let content = format!("{HEAD}{body}{TAIL}");
        package(&[
            ("mimetype", mimetype.as_bytes()),
            ("content.xml", content.as_bytes()),
            ("META-INF/manifest.xml", b"<manifest/>"),
        ])
    }

    fn odt(body: &str) -> Document {
        parse_package(&archive("application/vnd.oasis.opendocument.text", body))
            .unwrap()
            .1
    }

    #[test]
    fn paragraphs_headings_and_inline_runs_are_read_in_order() {
        let document = odt(r#"<office:text>
                 <text:h text:outline-level="1">Title</text:h>
                 <text:p>First <text:span>inline</text:span> paragraph.</text:p>
               </office:text>"#);
        assert_eq!(document.format, "odt");
        assert_eq!(document.text, "Title\nFirst inline paragraph.");
        assert_eq!(document.sections.len(), 1);
    }

    #[test]
    fn space_runs_tabs_and_line_breaks_become_characters() {
        let document = odt(
            r#"<office:text><text:p>A<text:s text:c="3"/>B<text:tab/>C<text:line-break/>D</text:p></office:text>"#,
        );
        assert_eq!(document.text, "A   B\tC\nD");
    }

    #[test]
    fn table_rows_are_tab_delimited() {
        let document = odt(r#"<office:text><table:table table:name="T">
                 <table:table-row>
                   <table:table-cell><text:p>A1</text:p></table:table-cell>
                   <table:table-cell><text:p>B1</text:p></table:table-cell>
                 </table:table-row>
                 <table:table-row><table:table-cell><text:p>2</text:p></table:table-cell></table:table-row>
               </table:table></office:text>"#);
        assert!(document.text.contains("A1\tB1"), "{}", document.text);
    }

    #[test]
    fn comments_and_tracked_changes_are_not_body_text() {
        let document = odt(
            r#"<office:text><text:p>Body<office:annotation><text:p>note</text:p></office:annotation></text:p></office:text>"#,
        );
        assert_eq!(document.text, "Body");
    }

    #[test]
    fn spreadsheet_repeats_expand_within_limits() {
        let archive = archive(
            "application/vnd.oasis.opendocument.spreadsheet",
            r#"<office:spreadsheet><table:table table:name="Sheet1">
                 <table:table-row>
                   <table:table-cell><text:p>Name</text:p></table:table-cell>
                   <table:table-cell><text:p>Qty</text:p></table:table-cell>
                 </table:table-row>
                 <table:table-row>
                   <table:table-cell><text:p>Widget</text:p></table:table-cell>
                   <table:table-cell table:number-columns-repeated="2"><text:p>3</text:p></table:table-cell>
                 </table:table-row>
               </table:table></office:spreadsheet>"#,
        );
        let (flavor, document) = parse_package(&archive).unwrap();
        assert_eq!(flavor, Flavor::Spreadsheet);
        assert_eq!(document.format, "ods");
        assert_eq!(document.sections[0].name, "Sheet1");
        assert!(document.text.contains("Widget\t3\t3"), "{}", document.text);
    }

    #[test]
    fn ods_preserves_large_column_repeats_and_collapses_empty_row_runs() {
        let (_, document) = parse_package(&archive(
            "application/vnd.oasis.opendocument.spreadsheet",
            r#"<office:spreadsheet><table:table table:name="Sheet1">
                <table:table-row><table:table-cell table:number-columns-repeated="1025"><text:p>X</text:p></table:table-cell><table:table-cell><text:p>TAIL</text:p></table:table-cell></table:table-row>
                <table:table-row table:number-rows-repeated="1048576"><table:table-cell table:number-columns-repeated="16384"/></table:table-row>
                <table:table-row><table:table-cell><text:p>LAST</text:p></table:table-cell></table:table-row>
            </table:table></office:spreadsheet>"#,
        )).unwrap();
        let mut lines = document.sections[0].text.lines();
        let fields: Vec<_> = lines.next().unwrap().split('\t').collect();
        assert_eq!(fields.len(), 1026);
        assert_eq!(fields[1025], "TAIL");
        assert_eq!(lines.collect::<Vec<_>>(), ["", "LAST"]);
    }

    #[test]
    fn malformed_repeats_fail_and_whitespace_amplification_is_charged_early() {
        for count in ["0", "-1", "two", "184467440737095516160"] {
            let xml = format!(
                r#"<table-row><table-cell number-columns-repeated="{count}"><p>x</p></table-cell></table-row>"#
            );
            let row = markup::parse(xml.as_bytes()).unwrap();
            let expected = if count.starts_with("184") {
                "security_rejected"
            } else {
                "invalid_odf"
            };
            assert_eq!(row_text(&row, true, 64).unwrap_err().code, expected);
        }
        let body =
            markup::parse(br#"<text><p>A<s c="3"/>B</p><p>C<s c="3"/>D</p></text>"#).unwrap();
        let mut out = String::new();
        let mut left = 10;
        assert_eq!(
            collect_blocks(&body, &mut out, &mut left).unwrap_err().code,
            "security_rejected"
        );
        assert_eq!(out, "A   B\nC   ");
    }

    #[test]
    fn spreadsheet_uses_typed_stored_values_only_when_cell_text_is_empty() {
        let archive = archive(
            "application/vnd.oasis.opendocument.spreadsheet",
            r#"<office:spreadsheet><table:table table:name="Caches"><table:table-row>
                 <table:table-cell table:formula="of:=SUM([.A1])" office:value-type="float" office:value="42" table:number-columns-repeated="2"><text:p/></table:table-cell>
                 <table:table-cell office:value-type="date" office:date-value="2026-11-10"/>
                 <table:table-cell office:value-type="boolean" office:boolean-value="true"/>
                 <table:table-cell office:value-type="string" office:string-value="中文"/>
                 <table:covered-table-cell office:value-type="string" office:string-value="covered"/>
                 <table:table-cell office:value-type="float" office:value="42"><text:p>42.00</text:p></table:table-cell>
               </table:table-row></table:table></office:spreadsheet>"#,
        );
        let (_, document) = parse_package(&archive).unwrap();
        assert_eq!(
            document.sections[0].text,
            "42\t42\t2026-11-10\ttrue\t中文\t\t42.00"
        );
    }

    #[test]
    fn spreadsheet_checks_repetition_budget_before_expanding_a_cache() {
        let row = markup::parse(
            br#"<table-row><table-cell number-columns-repeated="3" value-type="float" value="42"/></table-row>"#,
        )
        .unwrap();
        assert_eq!(
            row_text(&row, true, 7).unwrap_err().code,
            "security_rejected"
        );
        assert_eq!(row_text(&row, true, 8).unwrap(), "42\t42\t42");
    }

    #[test]
    fn presentation_pages_become_slides() {
        let document = parse_package(&archive(
            "application/vnd.oasis.opendocument.presentation",
            r#"<office:presentation>
                 <draw:page draw:name="p1"><draw:frame><draw:text-box><text:p>Hello</text:p></draw:text-box></draw:frame></draw:page>
                 <draw:page draw:name="p2"><draw:frame><draw:text-box><text:p>World</text:p></draw:text-box></draw:frame></draw:page>
               </office:presentation>"#,
        ))
        .unwrap()
        .1;
        assert_eq!(document.format, "odp");
        assert_eq!(document.sections.len(), 2);
        assert_eq!(document.sections[0].name, "Slide 1");
        assert!(document.text.contains("--- Slide 2 ---\nWorld"));
    }

    #[test]
    fn encrypted_packages_are_rejected_not_decrypted() {
        let content = format!("{HEAD}<office:text/>{TAIL}");
        let archive = package(&[
            ("mimetype", b"application/vnd.oasis.opendocument.text"),
            ("content.xml", content.as_bytes()),
            (
                "META-INF/manifest.xml",
                b"<manifest><encryption-data/></manifest>",
            ),
        ]);
        assert_eq!(
            parse_package(&archive).unwrap_err().code,
            "encrypted_document"
        );
    }

    #[test]
    fn manifest_path_named_encryption_data_is_not_an_encryption_marker() {
        let content = format!("{HEAD}<office:text><text:p>Body</text:p></office:text>{TAIL}");
        let archive = package(&[
            ("mimetype", b"application/vnd.oasis.opendocument.text"),
            ("content.xml", content.as_bytes()),
            (
                "META-INF/manifest.xml",
                b"<manifest><file-entry full-path='encryption-data.txt'/></manifest>",
            ),
        ]);
        assert_eq!(parse_package(&archive).unwrap().1.text, "Body");
    }

    #[test]
    fn missing_content_part_is_invalid() {
        let archive = package(&[("mimetype", b"application/vnd.oasis.opendocument.text")]);
        assert_eq!(parse_package(&archive).unwrap_err().code, "invalid_odf");
    }

    #[test]
    fn package_without_a_known_body_is_unsupported() {
        // A declared mimetype is not trusted over the body that is actually there.
        let archive = archive(
            "application/zip",
            r#"<office:image><text:p>x</text:p></office:image>"#,
        );
        assert_eq!(parse_package(&archive).unwrap_err().code, "unsupported_odf");
    }
}
