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
/// A repeated cell/row count is an instruction, not a size; clamp it so a single
/// attribute cannot expand into a multi-gigabyte table.
const MAX_REPEAT: usize = 1024;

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

/// Byte ceiling while one paragraph is being built.
///
/// A character budget cannot be checked in O(1) on a growing `String`, and
/// re-counting characters on every append would make a large table quadratic.
/// UTF-8 is at most four bytes per character, so this is a conservative
/// backstop; the exact limit is enforced once, in [`assemble`].
const MAX_PARAGRAPH_BYTES: usize = MAX_TEXT_CHARS * 4;

/// Inline text of one paragraph-level element.
///
/// `text:s` carries a run length instead of spaces, `text:tab` and
/// `text:line-break` are empty elements standing for a character, and every
/// other child contributes its own text.
fn inline(element: &Element, out: &mut String) {
    if out.len() >= MAX_PARAGRAPH_BYTES {
        return;
    }
    for child in &element.children {
        match child {
            Node::Text(text) => out.push_str(text),
            Node::Element(inner) => match inner.name.as_str() {
                "s" => {
                    let count = inner
                        .attr("c")
                        .and_then(|value| value.parse::<usize>().ok())
                        .unwrap_or(1)
                        .clamp(1, MAX_REPEAT);
                    out.extend(std::iter::repeat_n(' ', count));
                }
                "tab" => out.push('\t'),
                "line-break" => out.push('\n'),
                // Comments and change marks are not body content.
                "annotation" | "tracked-changes" => {}
                _ => inline(inner, out),
            },
        }
    }
}

fn paragraph(element: &Element) -> String {
    let mut text = String::new();
    inline(element, &mut text);
    text
}

fn repeat(element: &Element, attribute: &str) -> usize {
    element
        .attr(attribute)
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(1)
        .clamp(1, MAX_REPEAT)
}

/// Collect the paragraphs of a Word-processing body in document order.
fn collect_blocks(
    element: &Element,
    out: &mut Vec<String>,
    table_bytes_left: &mut usize,
) -> Result<(), Error> {
    for child in element.elements() {
        match child.name.as_str() {
            "p" | "h" => out.push(paragraph(child)),
            // A table is one block of tab-delimited rows, not a list of cells.
            "table" => collect_rows(child, out, false, table_bytes_left)?,
            "annotation" | "tracked-changes" => {}
            _ => collect_blocks(child, out, table_bytes_left)?,
        }
    }
    Ok(())
}

fn collect_rows(
    element: &Element,
    rows: &mut Vec<String>,
    stored_values: bool,
    bytes_left: &mut usize,
) -> Result<(), Error> {
    for child in element.elements() {
        match child.name.as_str() {
            "table-row" => {
                let copies = repeat(child, "number-rows-repeated");
                let limit = (*bytes_left / copies).checked_sub(1).ok_or_else(budget)?;
                if rows.len() + copies > markup::MAX_NODES {
                    return Err(budget());
                }
                let row = row_text(child, stored_values, limit)?;
                *bytes_left -= (row.len() + 1) * copies;
                for _ in 0..copies {
                    rows.push(row.clone());
                }
            }
            // A nested table is a separate sheet-like object; keep the outer
            // table's geometry intact and skip it.
            "table" => {}
            _ => collect_rows(child, rows, stored_values, bytes_left)?,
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

fn row_text(row: &Element, stored_values: bool, limit: usize) -> Result<String, Error> {
    let mut line = String::new();
    let mut tabs = 0;
    for cell in row.elements() {
        if !matches!(cell.name.as_str(), "table-cell" | "covered-table-cell") {
            continue;
        }
        let mut text = String::new();
        for paragraph_element in cell.elements().filter(|e| e.is("p")) {
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(&paragraph(paragraph_element));
        }
        let value = if text.is_empty() && stored_values && cell.is("table-cell") {
            stored_cell_value(cell).unwrap_or("")
        } else {
            &text
        };
        let copies = repeat(cell, "number-columns-repeated");
        if value.is_empty() {
            tabs += copies;
            continue;
        }
        let cell_bytes = value
            .len()
            .saturating_mul(copies)
            .saturating_add(tabs + copies - 1);
        if cell_bytes > limit - line.len() {
            return Err(budget());
        }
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
    let mut blocks = Vec::new();
    let mut table_bytes_left = MAX_PARAGRAPH_BYTES;
    collect_blocks(body, &mut blocks, &mut table_bytes_left)?;
    let text = normalize_lines(&blocks.join("\n"), false);
    Ok(vec![Section {
        name: "Body".into(),
        text,
    }])
}

fn spreadsheet_sections(body: &Element) -> Result<Vec<Section>, Error> {
    let mut sections = Vec::new();
    let mut bytes_left = MAX_PARAGRAPH_BYTES;
    for table in body.elements().filter(|element| element.is("table")) {
        let name = table.attr("name").unwrap_or("Sheet").to_owned();
        let mut rows = Vec::new();
        collect_rows(table, &mut rows, true, &mut bytes_left)?;
        let text = normalize_lines(&rows.join("\n"), true);
        sections.push(Section { name, text });
    }
    Ok(sections)
}

fn presentation_sections(body: &Element) -> Vec<Section> {
    let mut pages = Vec::new();
    body.descendants("page", &mut pages);
    let mut sections = Vec::with_capacity(pages.len());
    for (index, page) in pages.iter().enumerate() {
        let mut paragraphs = Vec::new();
        collect_page_paragraphs(page, &mut paragraphs);
        let text = normalize_lines(&paragraphs.join("\n"), false);
        sections.push(Section {
            name: format!("Slide {}", index + 1),
            text,
        });
    }
    sections
}

fn collect_page_paragraphs(element: &Element, out: &mut Vec<String>) {
    for child in element.elements() {
        match child.name.as_str() {
            "p" | "h" => out.push(paragraph(child)),
            // Speaker notes belong to the notes page, not the slide surface.
            "notes" => {}
            _ => collect_page_paragraphs(child, out),
        }
    }
}

fn assemble(flavor: Flavor, sections: Vec<Section>) -> Result<Document, Error> {
    let text = match flavor {
        Flavor::Text => sections
            .iter()
            .map(|section| section.text.clone())
            .collect::<Vec<_>>()
            .join("\n"),
        Flavor::Spreadsheet => sections
            .iter()
            .map(|section| format!("## {}\n{}", section.name, section.text))
            .collect::<Vec<_>>()
            .join("\n"),
        Flavor::Presentation => sections
            .iter()
            .map(|section| format!("--- {} ---\n{}", section.name, section.text))
            .collect::<Vec<_>>()
            .join("\n\n"),
    };
    let text = normalize_lines(&text, flavor == Flavor::Spreadsheet);
    if text.chars().count() > MAX_TEXT_CHARS {
        return Err(budget());
    }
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
    let parts = crate::xlsx::decode_parts(bytes).map_err(|error| {
        if error.code == "invalid_xlsx" {
            invalid("OpenDocument package is not a readable ZIP container")
        } else {
            error
        }
    })?;
    if let Some(manifest) = parts.get("META-INF/manifest.xml") {
        if manifest
            .windows(b"encryption-data".len())
            .any(|window| window == b"encryption-data")
        {
            return Err(encrypted());
        }
    }
    let content = parts
        .get("content.xml")
        .ok_or_else(|| invalid("OpenDocument package has no content.xml"))?;
    let root = markup::parse(content).map_err(markup_error)?;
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
        .or_else(|| {
            parts
                .get("mimetype")
                .and_then(|bytes| std::str::from_utf8(bytes).ok())
                .and_then(Flavor::from_mimetype)
        })
        .ok_or_else(|| {
            unsupported(
                "OpenDocument package is neither a text, spreadsheet nor presentation document",
            )
        })?;
    let container = found.map(|(_, element)| element).unwrap_or(body);
    let sections = match flavor {
        Flavor::Text => text_sections(container)?,
        Flavor::Spreadsheet => spreadsheet_sections(container)?,
        Flavor::Presentation => presentation_sections(container),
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
