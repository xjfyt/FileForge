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
    delimited, docx, epub, legacy, odf, pdf_text, plain_text, pptx, rtf, xlsx, Diagnostic, Error,
    Format, Input, Policy, Report,
};
use serde::Serialize;
use std::path::Path;
use std::time::Instant;

pub const MAX_JSON_BYTES: usize = 32 * 1024 * 1024;
/// Cap the tab-expanded XLSX representation before allocating it.
pub const MAX_WORKBOOK_TEXT_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Serialize)]
pub struct DocumentText {
    pub schema_version: &'static str,
    pub status: &'static str,
    /// `docx`, `xlsx`, `pptx`, `pdf`, `doc`, `xls`, `ppt`, `odt`, `ods`, `odp`,
    /// `rtf`, `epub` or `text`.
    pub format: &'static str,
    /// Which reader produced the text; never a network or OCR fallback.
    pub source: &'static str,
    /// Present only for a successfully projected, explicitly selected DOCX body.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision_view: Option<&'static str>,
    pub text: String,
    pub text_chars: usize,
    /// Present when the aggregate text is intentionally omitted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_representation: Option<&'static str>,
    /// Pages, sheets, slides or chapters in reading order.
    pub sections: Vec<Section>,
    /// PPTX source part coverage for the explicitly combined speaker-notes projection.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speaker_notes: Option<Vec<SpeakerNotesSource>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_slide_count: Option<usize>,
    /// Page count, PDF only.
    pub pages: Option<u32>,
    /// True when all PDF pages lack text; mixed PDFs use pages_needing_ocr.
    pub needs_ocr: bool,
    /// `text_based`, `scanned`, `mixed` or `undetermined`, PDF only.
    pub pdf_type: Option<String>,
    /// One-based page numbers without a text layer, ascending.
    pub pages_needing_ocr: Vec<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pages_selected: Vec<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pages_undecodable: Vec<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub page_diagnostics: Vec<pdf_text::PageDiagnostic>,
    pub engine: &'static str,
    pub fidelity: &'static str,
    pub input: Input,
    pub diagnostics: Vec<Diagnostic>,
    pub notices: Vec<Diagnostic>,
    pub warnings: Vec<Diagnostic>,
    pub losses: Vec<Diagnostic>,
    pub duration_ms: u128,
    pub exit_code: u8,
}

#[derive(Debug, Serialize)]
pub struct SpeakerNotesSource {
    pub slide_index: usize,
    pub slide_part: String,
    pub hidden: bool,
    pub notes_part: Option<String>,
    pub paragraph_count: usize,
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
    pages_selected: Vec<u32>,
    pages_undecodable: Vec<u32>,
    page_diagnostics: Vec<pdf_text::PageDiagnostic>,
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
            pages_selected: Vec::new(),
            pages_undecodable: Vec::new(),
            page_diagnostics: Vec::new(),
        }
    }
}

fn assemble(probe: Option<Input>, report: Report, parts: Parts, start: Instant) -> DocumentText {
    DocumentText {
        schema_version: crate::SCHEMA_VERSION,
        status: report.status,
        format: parts.format,
        source: parts.source,
        revision_view: None,
        text_chars: parts.text.chars().count(),
        text_representation: None,
        text: parts.text,
        sections: parts.sections,
        speaker_notes: None,
        source_slide_count: None,
        pages: parts.pages,
        needs_ocr: parts.needs_ocr,
        pdf_type: parts.pdf_type,
        pages_needing_ocr: parts.pages_needing_ocr,
        pages_selected: parts.pages_selected,
        pages_undecodable: parts.pages_undecodable,
        page_diagnostics: parts.page_diagnostics,
        engine: report.engine,
        fidelity: report.fidelity,
        input: probe.unwrap_or(report.input),
        diagnostics: report.diagnostics,
        notices: report.notices,
        warnings: report.warnings,
        losses: report.losses,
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
        revision_view: None,
        text: String::new(),
        text_chars: 0,
        text_representation: None,
        sections: Vec::new(),
        speaker_notes: None,
        source_slide_count: None,
        pages: None,
        needs_ocr: false,
        pdf_type: None,
        pages_needing_ocr: Vec::new(),
        pages_selected: Vec::new(),
        pages_undecodable: Vec::new(),
        page_diagnostics: Vec::new(),
        engine: "fileforge-document",
        fidelity: "no_text_extracted",
        input: probe,
        diagnostics: vec![Diagnostic { code, message }],
        notices: Vec::new(),
        warnings: Vec::new(),
        losses: Vec::new(),
        duration_ms: start.elapsed().as_millis(),
        exit_code,
    }
}

fn pdf(
    policy: &Policy,
    path: &Path,
    probe: Input,
    start: Instant,
    options: DocumentOptions<'_>,
    sections_only: bool,
    expect_sha256: Option<&str>,
) -> DocumentText {
    let result = pdf_text::extract_for_document(
        policy,
        path,
        pdf_text::ExtractOptions {
            allow_partial_pages: options.allow_partial_pdf_pages,
            pages: options.pages,
        },
        !options.omit_sections,
        !sections_only,
        expect_sha256,
    );
    let mut parts = Parts::stored("pdf_text_layer", "pdf", String::new());
    if let Some(document) = result.document {
        parts.text = document.text;
        parts.pages = Some(document.page_count);
        parts.needs_ocr = document.needs_ocr;
        parts.pdf_type = Some(document.pdf_type.to_owned());
        parts.pages_needing_ocr = document.pages_needing_ocr;
        parts.pages_selected = document.pages_selected;
        parts.pages_undecodable = document.pages_undecodable;
        parts.page_diagnostics = document.page_diagnostics;
        if !options.omit_sections {
            parts.sections = document
                .pages
                .into_iter()
                .map(|page| Section {
                    name: format!("Page {}", page.page),
                    text: page.text,
                })
                .collect();
        }
    }
    let probe = result.report.input.sha256.is_none().then_some(probe);
    let mut report = assemble(probe, result.report, parts, start);
    if sections_only {
        report.text_representation = Some("sections_only");
        report.text_chars = report
            .sections
            .iter()
            .map(|page| page.text.chars().count())
            .sum();
    }
    report
}

fn word(
    policy: &Policy,
    path: &Path,
    probe: Input,
    start: Instant,
    omit_sections: bool,
) -> DocumentText {
    assemble_word(
        docx::extract(policy, path),
        Some(probe),
        start,
        omit_sections,
    )
}

fn assemble_word(
    result: docx::ExtractionReport,
    probe: Option<Input>,
    start: Instant,
    omit_sections: bool,
) -> DocumentText {
    let mut parts = Parts::stored("stored_body_text", "docx", String::new());
    if let Some(document) = result.document {
        if !omit_sections {
            parts.sections = vec![Section {
                name: "Body".into(),
                text: document.text.clone(),
            }];
        }
        parts.text = document.text;
    }
    assemble(probe, result.report, parts, start)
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

fn slides(
    policy: &Policy,
    path: &Path,
    probe: Input,
    start: Instant,
    omit_sections: bool,
) -> DocumentText {
    let result = pptx::extract(policy, path);
    let mut parts = Parts::stored("stored_slide_text", "pptx", String::new());
    if let Some(document) = result.presentation {
        parts.text = document.text;
        if !omit_sections {
            parts.sections = document
                .slides
                .iter()
                .map(|slide| Section {
                    name: format!("Slide {}", slide.index),
                    text: slide_text(slide),
                })
                .collect();
        }
    }
    assemble(Some(probe), result.report, parts, start)
}

fn slides_with_speaker_notes(
    policy: &Policy,
    path: &Path,
    probe: Input,
    start: Instant,
    omit_sections: bool,
    selection: &pptx::Selection,
    expected_sha256: Option<&str>,
) -> DocumentText {
    let (result, notes) = pptx::extract_with_notes(policy, path, expected_sha256);
    let mut report = result.report;
    let probe = report.input.sha256.is_none().then_some(probe);
    let mut parts = Parts::stored(
        "stored_slide_text_with_speaker_notes",
        "pptx",
        String::new(),
    );
    let coverage = match result.presentation.zip(notes) {
        Some((presentation, notes)) => {
            let source_count = notes.source_slide_count;
            match project_slides_with_notes(presentation, notes, omit_sections, selection) {
                Ok((text, sections, sources)) => {
                    parts.text = text;
                    parts.sections = sections;
                    Some((sources, source_count))
                }
                Err(error) => {
                    report.status = "failed";
                    report.fidelity = "no_text_extracted";
                    report.exit_code = error.exit_code;
                    report.diagnostics.push(Diagnostic {
                        code: error.code.into(),
                        message: error.message,
                    });
                    None
                }
            }
        }
        None => None,
    };
    let mut document = assemble(probe, report, parts, start);
    if let Some((sources, source_count)) = coverage {
        document.speaker_notes = Some(sources);
        document.source_slide_count = Some(source_count);
    }
    document
}

fn project_slides_with_notes(
    presentation: pptx::Presentation,
    notes: pptx::notes::PresentationNotes,
    omit_sections: bool,
    selection: &pptx::Selection,
) -> Result<(String, Vec<Section>, Vec<SpeakerNotesSource>), Error> {
    let scope_error = || Error {
        code: "pptx_speaker_notes_scope_mismatch",
        message: "Slide order or identity differs between the text and speaker notes projections"
            .into(),
        exit_code: 2,
    };
    if presentation.slides.len() != notes.source_slide_count
        || presentation.slides.len() != notes.slides.len()
    {
        return Err(scope_error());
    }
    let selected = selection
        .slides
        .as_deref()
        .map(|spec| pptx::selected_indices(spec, notes.source_slide_count))
        .transpose()?;
    let mut combined_text = String::new();
    let mut sections = Vec::new();
    let mut sources = Vec::with_capacity(presentation.slides.len());
    for (slide, notes) in presentation.slides.into_iter().zip(notes.slides) {
        if (slide.index, slide.id, slide.hidden, &slide.part)
            != (notes.index, notes.id, notes.hidden, &notes.slide_part)
        {
            return Err(scope_error());
        }
        if selected
            .as_ref()
            .is_some_and(|indices| !indices.contains(&slide.index))
        {
            continue;
        }
        if !combined_text.is_empty() {
            pptx::append(&mut combined_text, "\n")?;
        }
        pptx::append(
            &mut combined_text,
            &format!("--- Slide {} ---\n", slide.index),
        )?;
        let mut section = String::new();
        if slide.hidden {
            pptx::append(&mut section, "[Hidden slide]\n")?;
        }
        pptx::render_slide_blocks(&slide, &mut section)?;
        if !notes.paragraphs.is_empty() {
            if !section.is_empty() {
                pptx::append(&mut section, "\n")?;
            }
            for paragraph in &notes.paragraphs {
                for line in paragraph.split('\n') {
                    pptx::append(&mut section, "> ")?;
                    pptx::append(&mut section, line)?;
                    pptx::append(&mut section, "\n")?;
                }
            }
        }
        pptx::append(&mut combined_text, &section)?;
        if !omit_sections {
            sections.push(Section {
                name: format!("Slide {}", slide.index),
                text: section,
            });
        }
        sources.push(SpeakerNotesSource {
            slide_index: slide.index,
            slide_part: slide.part,
            hidden: slide.hidden,
            notes_part: notes.notes_part,
            paragraph_count: notes.paragraphs.len(),
        });
    }
    Ok((combined_text, sections, sources))
}

fn cells(
    policy: &Policy,
    path: &Path,
    probe: Input,
    start: Instant,
    omit_sections: bool,
) -> DocumentText {
    let result = xlsx::extract(policy, path);
    let mut parts = Parts::stored("stored_cell_values", "xlsx", String::new());
    if let Some(workbook) = &result.workbook {
        for sheet in &workbook.sheets {
            let heading = format!("## {}\n", sheet.name);
            let cap = MAX_WORKBOOK_TEXT_BYTES.saturating_sub(parts.text.len());
            let Some(text) = cap
                .checked_sub(heading.len() + 1)
                .and_then(|remaining| sheet_text(&sheet.cells, remaining))
            else {
                return rejected(
                    probe,
                    "workbook_text_limit".into(),
                    "Expanded workbook text exceeds its byte budget. Use extract with an explicit sheet or range for sparse cells.".into(),
                    4,
                    start,
                );
            };
            parts.text.push_str(&heading);
            parts.text.push_str(&text);
            parts.text.push('\n');
            if !omit_sections {
                parts.sections.push(Section {
                    name: sheet.name.clone(),
                    text,
                });
            }
        }
        parts.text = parts.text.trim_end().to_owned();
    }
    assemble(Some(probe), result.report, parts, start)
}

fn sheet_text(cells: &[xlsx::Cell], cap: usize) -> Option<String> {
    let mut text = String::new();
    let mut row = None;
    let mut column = 1;
    // The XLSX reader returns sparse cells in row/column order.
    for cell in cells {
        if row != Some(cell.row) {
            if row.is_some() {
                while text.ends_with('\t') {
                    text.pop();
                }
                if text.len() == cap {
                    return None;
                }
                text.push('\n');
            }
            row = Some(cell.row);
            column = 1;
        }
        let value = cell.value.as_ref().map(cell_text).unwrap_or_default();
        if value.is_empty() {
            continue;
        }
        let tabs = (cell.column - column) as usize;
        if text.len() + tabs + value.len() > cap {
            return None;
        }
        text.extend(std::iter::repeat_n('\t', tabs));
        text.push_str(value);
        column = cell.column;
    }
    while text.ends_with('\t') {
        text.pop();
    }
    Some(text)
}

fn cell_text(value: &xlsx::Value) -> &str {
    match value {
        xlsx::Value::String(text)
        | xlsx::Value::Number(text)
        | xlsx::Value::Error(text)
        | xlsx::Value::Date(text) => text,
        xlsx::Value::Boolean(true) => "true",
        xlsx::Value::Boolean(false) => "false",
    }
}

fn stored(
    source: &'static str,
    probe: Input,
    start: Instant,
    result: crate::stored::ExtractionReport,
    omit_sections: bool,
) -> DocumentText {
    let mut parts = Parts::stored(source, "unknown", String::new());
    if let Some(document) = result.document {
        parts.format = document.format;
        parts.text = document.text;
        if !omit_sections {
            parts.sections = document.sections;
        }
    }
    assemble(Some(probe), result.report, parts, start)
}

fn text_file(policy: &Policy, path: &Path, probe: Input, start: Instant) -> DocumentText {
    let result = plain_text::extract(policy, path);
    let mut parts = Parts::stored("decoded_utf8_text", "text", String::new());
    if let Some(document) = result.document {
        parts.text = document.text;
    }
    assemble(Some(probe), result.report, parts, start)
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
    assemble(Some(probe), result.report, parts, start)
}

#[derive(Clone, Copy, Debug, Default)]
pub struct DocumentOptions<'a> {
    pub allow_partial_pdf_pages: bool,
    pub omit_sections: bool,
    /// A one-based selector for PDF inputs, such as `1,3-5`.
    pub pages: Option<&'a str>,
}

/// Read `path` as whatever document it actually is.
pub fn extract(policy: &Policy, path: &Path) -> DocumentText {
    extract_with_options(policy, path, DocumentOptions::default())
}

pub fn extract_with_options(
    policy: &Policy,
    path: &Path,
    options: DocumentOptions<'_>,
) -> DocumentText {
    extract_mode(policy, path, options, false, None, None)
}

/// Read the DOCX body from one admitted byte sequence and report its revision.
pub fn extract_docx_body(
    policy: &Policy,
    path: &Path,
    omit_sections: bool,
    expected_sha256: Option<&str>,
) -> DocumentText {
    extract_docx_body_with_view(policy, path, omit_sections, expected_sha256, None)
}

/// Read the same source-bound body, optionally projecting simple inline changes.
/// The source remains untouched and its digest is checked before ZIP decoding.
pub fn extract_docx_body_with_view(
    policy: &Policy,
    path: &Path,
    omit_sections: bool,
    expected_sha256: Option<&str>,
    revision_view: Option<docx::RevisionView>,
) -> DocumentText {
    let start = Instant::now();
    let mut result = docx::extract_body_view(policy, path, expected_sha256, revision_view);
    // This projection emits neither Markdown nor the rich extraction metadata.
    // Keep the original notice code and every source-specific diagnostic.
    if let Some(notice) = result
        .report
        .notices
        .iter_mut()
        .find(|notice| notice.code == "docx_subset")
    {
        notice.message = concat!(
            "Stored DOCX body in XML order (input.sha256). Paragraphs and simple tables ",
            "only. Tabs separate cells, explicit page/column breaks become LF. ",
            "No headers, footers, generated list labels, formatting or rendered layout. ",
            "Hidden text may appear. Link labels only, targets never fetched. ",
            "Check losses for omissions."
        )
        .into();
    }
    let projected = revision_view.filter(|_| result.document.is_some());
    let mut response = assemble_word(result, None, start, omit_sections);
    if let Some(view) = projected {
        response.revision_view = Some(view.as_str());
        response.notices.push(Diagnostic {
            code: "docx_revision_view".into(),
            message: format!(
                concat!(
                    "Read-only {} view of simple text insertions and deletions in word/document.xml. ",
                    "No source bytes changed. Other stories are outside this view. ",
                    "Existing body limitations and reported omissions still apply."
                ),
                view.as_str()
            ),
        });
    }
    response
}

/// Include a checked PPTX's active speaker notes alongside stored slide-local body text.
pub fn extract_pptx_with_speaker_notes(
    policy: &Policy,
    path: &Path,
    omit_sections: bool,
) -> DocumentText {
    extract_selected_pptx_with_speaker_notes(
        policy,
        path,
        omit_sections,
        &pptx::Selection::default(),
        None,
    )
}

/// Validate the entire presentation before selecting source-ordered slide body and note text.
pub fn extract_selected_pptx_with_speaker_notes(
    policy: &Policy,
    path: &Path,
    omit_sections: bool,
    selection: &pptx::Selection,
    expected_sha256: Option<&str>,
) -> DocumentText {
    let options = DocumentOptions {
        omit_sections,
        ..DocumentOptions::default()
    };
    extract_mode(
        policy,
        path,
        options,
        false,
        expected_sha256,
        Some(selection),
    )
}

/// Read PDF page records without constructing or duplicating aggregate text.
pub fn extract_pdf_sections(
    policy: &Policy,
    path: &Path,
    options: DocumentOptions<'_>,
) -> DocumentText {
    extract_pdf_sections_with_revision(policy, path, options, None)
}

/// Verify the source digest on the bytes passed to the PDF decoder, if provided.
pub fn extract_pdf_sections_with_revision(
    policy: &Policy,
    path: &Path,
    mut options: DocumentOptions<'_>,
    expect_sha256: Option<&str>,
) -> DocumentText {
    options.omit_sections = false;
    extract_mode(policy, path, options, true, expect_sha256, None)
}

fn extract_mode(
    policy: &Policy,
    path: &Path,
    options: DocumentOptions<'_>,
    sections_only: bool,
    expect_sha256: Option<&str>,
    speaker_note_selection: Option<&pptx::Selection>,
) -> DocumentText {
    let start = Instant::now();
    if let Some(error) =
        expect_sha256.and_then(|expected| crate::validate_expected_sha256(expected).err())
    {
        return rejected(
            Report::new(path).input,
            error.code.into(),
            error.message,
            error.exit_code,
            start,
        );
    }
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
    if let Some(selection) = speaker_note_selection {
        if format != Some(Format::OoxmlPresentation) {
            return rejected(
                input,
                "invalid_arguments".into(),
                "Speaker-note projection requires a PPTX input".into(),
                2,
                start,
            );
        }
        return slides_with_speaker_notes(
            policy,
            path,
            input,
            start,
            options.omit_sections,
            selection,
            expect_sha256,
        );
    }
    if options.pages.is_some() && format != Some(Format::Pdf) {
        return rejected(
            input,
            "invalid_arguments".into(),
            "Page selection requires a PDF input".into(),
            2,
            start,
        );
    }
    if options.allow_partial_pdf_pages && format != Some(Format::Pdf) {
        return rejected(
            input,
            "invalid_arguments".into(),
            "Partial page reading requires a PDF input".into(),
            2,
            start,
        );
    }
    if sections_only && format != Some(Format::Pdf) {
        return rejected(
            input,
            "invalid_arguments".into(),
            "Sections-only reading requires a PDF input".into(),
            2,
            start,
        );
    }
    match format {
        Some(Format::Pdf) => pdf(
            policy,
            path,
            input,
            start,
            options,
            sections_only,
            expect_sha256,
        ),
        Some(Format::OoxmlWord) => word(policy, path, input, start, options.omit_sections),
        Some(Format::OoxmlSpreadsheet) => cells(policy, path, input, start, options.omit_sections),
        Some(Format::OoxmlPresentation) => {
            slides(policy, path, input, start, options.omit_sections)
        }
        Some(Format::Ole2) => stored(
            "stored_legacy_text",
            input,
            start,
            legacy::extract_auto(policy, path),
            options.omit_sections,
        ),
        Some(Format::Odf) => stored(
            "stored_odf_text",
            input,
            start,
            odf::extract(policy, path),
            options.omit_sections,
        ),
        Some(Format::Rtf) => stored(
            "stored_rtf_text",
            input,
            start,
            rtf::extract(policy, path),
            options.omit_sections,
        ),
        Some(Format::Epub) => stored(
            "stored_epub_text",
            input,
            start,
            epub::extract(policy, path),
            options.omit_sections,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(row: u32, column: u32, value: Option<&str>) -> xlsx::Cell {
        xlsx::Cell {
            row,
            column,
            style_index: None,
            formula: None,
            formula_metadata: None,
            value: value.map(|value| xlsx::Value::String(value.into())),
        }
    }

    #[test]
    fn sparse_workbook_text_retains_columns_and_rejects_expansion() {
        let cells = [
            cell(1, 3, Some("a")),
            cell(1, 4, Some("b")),
            cell(2, 8, None),
            cell(9, 1, Some("c")),
        ];
        assert_eq!(sheet_text(&cells, 9).as_deref(), Some("\t\ta\tb\n\nc"));
        let wide = [cell(1, 16_384, Some("value"))];
        assert_eq!(sheet_text(&wide, 16_387), None);
        assert_eq!(sheet_text(&wide, 16_388).unwrap().len(), 16_388);
    }
}
