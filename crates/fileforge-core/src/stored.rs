//! The stored-text document shape shared by every non-OOXML extractor.
//!
//! Word 97, Excel 97, PowerPoint 97, RTF, OpenDocument and EPUB all answer the
//! same question — what text did the producer store, in reading order? — so they
//! answer it with the same envelope. Keeping one type means a caller can switch
//! on the format once and never care which reader produced the text.
use crate::Report;
use serde::Serialize;

/// Every stored-text report is bounded by the same JSON budget.
pub const MAX_JSON_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Serialize)]
pub struct Section {
    /// Sheet, slide or chapter name; `Body` for single-flow documents.
    pub name: String,
    pub text: String,
}

#[derive(Debug, Serialize)]
pub struct Document {
    /// `doc`, `xls`, `ppt`, `rtf`, `odt`, `ods`, `odp` or `epub`.
    pub format: &'static str,
    /// Stored text in document order. Paragraph marks are newlines; table cells
    /// are tab separated. Not a layout reconstruction.
    pub text: String,
    /// Sheets, slides or chapters, in reading order.
    pub sections: Vec<Section>,
}

#[derive(Debug, Serialize)]
pub struct ExtractionReport {
    #[serde(flatten)]
    pub report: Report,
    pub document: Option<Document>,
}
