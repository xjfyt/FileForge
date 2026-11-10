//! One entry point for every readable document: sniff, dispatch, answer.
//!
//! The CLI's `extract` command requires the caller to declare the format, which
//! keeps every read explicit. `document` is the opposite trade: it decides from
//! the bytes, routes to the reader that owns that format, and answers with a
//! single envelope whose field names match the shape downstream consumers
//! already expect (`format`, `text`, `source`, `pages`, `needs_ocr`, `pdf_type`,
//! `pages_needing_ocr`).
//!
//! It is still a stored-text reader. Nothing is rendered, nothing is fetched and
//! no format is guessed from a file extension.
use crate::stored::Section;
use crate::{
    delimited, docx, epub, legacy, odf, pdf_text, plain_text, pptx, rtf, xlsx, Diagnostic, Format,
    Input, Policy, Report,
};
use serde::Serialize;
use std::path::Path;
use std::time::Instant;

pub const MAX_JSON_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Serialize)]
pub struct DocumentText {
    pub schema_version: &'static str,
    pub status: &'static str,
    /// `docx`, `xlsx`, `pptx`, `pdf`, `doc`, `xls`, `ppt`, `odt`, `ods`, `odp`,
    /// `rtf`, `epub` or `text`.
    pub format: &'static str,
    /// Which reader produced the text; never a network or OCR fallback.
    pub source: &'static str,
    pub text: String,
    pub text_chars: usize,
    /// Pages, sheets, slides or chapters in reading order.
    pub sections: Vec<Section>,
    /// Page count, PDF only.
    pub pages: Option<u32>,
    /// True when a PDF page carries no text layer and would need OCR elsewhere.
    pub needs_ocr: bool,
    /// `text_based`, `scanned` or `mixed`, PDF only.
    pub pdf_type: Option<String>,
    /// One-based page numbers without a text layer, ascending.
    pub pages_needing_ocr: Vec<u32>,
    pub engine: &'static str,
    pub fidelity: &'static str,
    pub input: Input,
    pub diagnostics: Vec<Diagnostic>,
    pub warnings: Vec<Diagnostic>,
    pub duration_ms: u128,
    pub exit_code: u8,
}

struct Parts {
    format: &'static str,
    source: &'static str,
    text: String,
    sections: Vec<Section>,
    pages: Option<u32>,
    needs_ocr: bool,
    pdf_type: Option<String>,
    pages_needing_ocr: Vec<u32>,
}

impl Parts {
    fn stored(source: &'static str, format: &'static str, text: String) -> Self {
        Self {
            format,
            source,
            text,
            sections: Vec::new(),
            pages: None,
            needs_ocr: false,
            pdf_type: None,
            pages_needing_ocr: Vec::new(),
        }
    }
}

fn assemble(probe: Input, report: &Report, parts: Parts, start: Instant) -> DocumentText {
    DocumentText {
        schema_version: crate::SCHEMA_VERSION,
        status: report.status,
        format: parts.format,
        source: parts.source,
        text_chars: parts.text.chars().count(),
        text: parts.text,
        sections: parts.sections,
        pages: parts.pages,
        needs_ocr: parts.needs_ocr,
        pdf_type: parts.pdf_type,
        pages_needing_ocr: parts.pages_needing_ocr,
        engine: report.engine,
        fidelity: report.fidelity,
        input: probe,
        diagnostics: report.diagnostics.clone(),
        warnings: report.warnings.clone(),
        duration_ms: start.elapsed().as_millis(),
        exit_code: report.exit_code,
    }
}

/// Nothing was read: either the container is not a document, or the probe
/// rejected the input before any payload was decoded.
fn rejected(
    probe: Input,
    code: String,
    message: String,
    exit_code: u8,
    start: Instant,
) -> DocumentText {
    DocumentText {
        schema_version: crate::SCHEMA_VERSION,
        // Exit 3 is the only code that means "recognised but not readable".
        // An I/O or malformed-input failure is a failure, not a gap in support.
        status: if exit_code == 3 {
            "unsupported"
        } else {
            "failed"
        },
        format: "unknown",
        source: "none",
        text: String::new(),
        text_chars: 0,
        sections: Vec::new(),
        pages: None,
        needs_ocr: false,
        pdf_type: None,
        pages_needing_ocr: Vec::new(),
        engine: "fileforge-document",
        fidelity: "no_text_extracted",
        input: probe,
        diagnostics: vec![Diagnostic { code, message }],
        warnings: Vec::new(),
        duration_ms: start.elapsed().as_millis(),
        exit_code,
    }
}

fn pdf(policy: &Policy, path: &Path, probe: Input, start: Instant) -> DocumentText {
    let result = pdf_text::extract(policy, path);
    let mut parts = Parts::stored("pdf_text_layer", "pdf", String::new());
    if let Some(document) = &result.document {
        parts.text = document.text.clone();
        parts.pages = Some(document.page_count);
        parts.needs_ocr = document.needs_ocr;
        parts.pdf_type = Some(document.pdf_type.to_owned());
        parts.pages_needing_ocr = document.pages_needing_ocr.clone();
        parts.sections = document
            .pages
            .iter()
            .map(|page| Section {
                name: format!("Page {}", page.page),
                text: page.text.clone(),
            })
            .collect();
    }
    assemble(probe, &result.report, parts, start)
}

fn word(policy: &Policy, path: &Path, probe: Input, start: Instant) -> DocumentText {
    let result = docx::extract(policy, path);
    let mut parts = Parts::stored("stored_body_text", "docx", String::new());
    if let Some(document) = &result.document {
        parts.text = document.text.clone();
        parts.sections = vec![Section {
            name: "Body".into(),
            text: document.text.clone(),
        }];
    }
    assemble(probe, &result.report, parts, start)
}

fn slide_text(slide: &pptx::Slide) -> String {
    let mut out = String::new();
    for block in &slide.blocks {
        match block {
            pptx::Block::Paragraph { text } if !text.is_empty() => {
                out.push_str(text);
                out.push('\n');
            }
            pptx::Block::Table { rows } => {
                for row in rows {
                    let cells = row
                        .iter()
                        .map(|cell| cell.join(" "))
                        .collect::<Vec<_>>()
                        .join("\t");
                    out.push_str(&cells);
                    out.push('\n');
                }
            }
            _ => {}
        }
    }
    out.trim_end().to_owned()
}

fn slides(policy: &Policy, path: &Path, probe: Input, start: Instant) -> DocumentText {
    let result = pptx::extract(policy, path);
    let mut parts = Parts::stored("stored_slide_text", "pptx", String::new());
    if let Some(document) = &result.presentation {
        parts.text = document.text.clone();
        parts.sections = document
            .slides
            .iter()
            .map(|slide| Section {
                name: format!("Slide {}", slide.index),
                text: slide_text(slide),
            })
            .collect();
    }
    assemble(probe, &result.report, parts, start)
}

fn cells(policy: &Policy, path: &Path, probe: Input, start: Instant) -> DocumentText {
    let result = xlsx::extract(policy, path);
    let mut parts = Parts::stored("stored_cell_values", "xlsx", String::new());
    if let Some(workbook) = &result.workbook {
        for sheet in &workbook.sheets {
            let mut rows: std::collections::BTreeMap<u32, Vec<String>> = Default::default();
            for cell in &sheet.cells {
                let text = cell.value.as_ref().map(cell_text).unwrap_or_default();
                let index = cell.column.saturating_sub(1) as usize;
                let row = rows.entry(cell.row).or_default();
                if row.len() <= index {
                    row.resize(index + 1, String::new());
                }
                row[index] = text;
            }
            let text = rows
                .values()
                .map(|row| {
                    let mut line = row.join("\t");
                    while line.ends_with('\t') {
                        line.pop();
                    }
                    line
                })
                .collect::<Vec<_>>()
                .join("\n");
            parts
                .text
                .push_str(&format!("## {}\n{}\n", sheet.name, text));
            parts.sections.push(Section {
                name: sheet.name.clone(),
                text,
            });
        }
        parts.text = parts.text.trim_end().to_owned();
    }
    assemble(probe, &result.report, parts, start)
}

fn cell_text(value: &xlsx::Value) -> String {
    match value {
        xlsx::Value::String(text)
        | xlsx::Value::Number(text)
        | xlsx::Value::Error(text)
        | xlsx::Value::Date(text) => text.clone(),
        xlsx::Value::Boolean(flag) => flag.to_string(),
    }
}

fn stored(
    source: &'static str,
    probe: Input,
    start: Instant,
    result: crate::stored::ExtractionReport,
) -> DocumentText {
    let mut parts = Parts::stored(source, "unknown", String::new());
    if let Some(document) = &result.document {
        parts.format = document.format;
        parts.text = document.text.clone();
        parts.sections = document
            .sections
            .iter()
            .map(|section| Section {
                name: section.name.clone(),
                text: section.text.clone(),
            })
            .collect();
    }
    assemble(probe, &result.report, parts, start)
}

fn text_file(policy: &Policy, path: &Path, probe: Input, start: Instant) -> DocumentText {
    let result = plain_text::extract(policy, path);
    let mut parts = Parts::stored("decoded_utf8_text", "text", String::new());
    if let Some(document) = &result.document {
        parts.text = document.text.clone();
    }
    assemble(probe, &result.report, parts, start)
}

fn delimited_text(
    policy: &Policy,
    path: &Path,
    probe: Input,
    start: Instant,
    format: delimited::Delimiter,
) -> DocumentText {
    let result = delimited::extract(policy, path, format);
    let name = match format {
        delimited::Delimiter::Csv => "csv",
        delimited::Delimiter::Tsv => "tsv",
    };
    let mut parts = Parts::stored("decoded_cell_strings", name, String::new());
    if let Some(table) = &result.table {
        parts.text = table
            .rows
            .iter()
            .map(|row| row.join("\t"))
            .collect::<Vec<_>>()
            .join("\n");
    }
    assemble(probe, &result.report, parts, start)
}

/// Read `path` as whatever document it actually is.
pub fn extract(policy: &Policy, path: &Path) -> DocumentText {
    let start = Instant::now();
    // The probe settles the container family (OOXML, OpenDocument, EPUB) before
    // any payload is decoded, so the dispatch below never guesses from a name.
    let probe = crate::inspect(policy, path);
    let format = probe.input.detected_format;
    let exit_code = probe.exit_code;
    if exit_code != 0 || format.is_none() {
        let mut first = probe.diagnostics.first().cloned();
        if first.is_none() {
            first = Some(Diagnostic {
                code: "unsupported_document".into(),
                message: "Input is not a document format FileForge reads".into(),
            });
        }
        let diagnostic = first.expect("diagnostic is present");
        // Keep the probe's own exit code: a missing file is `io_error` (1) and a
        // malformed input is `invalid_*` (2), and neither means "unsupported".
        // Only a successful probe that yielded no readable family is exit 3.
        let exit_code = if exit_code == 0 { 3 } else { exit_code };
        return rejected(
            probe.input,
            diagnostic.code,
            diagnostic.message,
            exit_code,
            start,
        );
    }
    let input = probe.input;
    match format {
        Some(Format::Pdf) => pdf(policy, path, input, start),
        Some(Format::OoxmlWord) => word(policy, path, input, start),
        Some(Format::OoxmlSpreadsheet) => cells(policy, path, input, start),
        Some(Format::OoxmlPresentation) => slides(policy, path, input, start),
        Some(Format::Ole2) => stored(
            "stored_legacy_text",
            input,
            start,
            legacy::extract_auto(policy, path),
        ),
        Some(Format::Odf) => stored("stored_odf_text", input, start, odf::extract(policy, path)),
        Some(Format::Rtf) => stored("stored_rtf_text", input, start, rtf::extract(policy, path)),
        Some(Format::Epub) => stored(
            "stored_epub_text",
            input,
            start,
            epub::extract(policy, path),
        ),
        // Plain UTF-8 is read as text; row structure needs an explicit dialect,
        // so CSV and TSV are only split by `extract_delimited`.
        Some(Format::Utf8Text) => text_file(policy, path, input, start),
        _ => rejected(
            input,
            "unsupported_document".into(),
            "Detected container is not a document format FileForge reads; no text was extracted"
                .into(),
            3,
            start,
        ),
    }
}

/// Read a delimited file through the same envelope, for callers that already
/// know the dialect.
pub fn extract_delimited(
    policy: &Policy,
    path: &Path,
    format: delimited::Delimiter,
) -> DocumentText {
    let start = Instant::now();
    let probe = crate::inspect(policy, path);
    let input = probe.input;
    delimited_text(policy, path, input, start, format)
}
