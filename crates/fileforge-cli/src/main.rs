mod batch_document;
mod batch_jobs;
mod engine_preflight;
mod file_output;
#[cfg(feature = "image-processing")]
mod image_cli;
mod pdf_slice;
mod pptx_slice;
mod reformat;
mod render;
#[cfg(windows)]
mod windows_job;
use clap::{Args, CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum};
use fileforge_core::delimited::{self, Delimiter};
use fileforge_core::ooxml_compat::{OoxmlCompatibility, MAX_COMPAT_INPUT_BYTES};
use fileforge_core::{
    batch_with_policy, inspect_with_options, plan, BatchOptions, InspectOptions, Policy,
    PolicyOptions, DEFAULT_MAX_BYTES, SCHEMA_VERSION,
};
use fileforge_core::{
    delimited_markdown, delimited_table, docx, docx_html, html, pdf_text, plain_text, pptx,
    pptx_html, pptx_markdown, verify, xlsx, xlsx_html, xlsx_markdown, xlsx_table,
};

const MAX_VERIFY_REPORT_BYTES: usize = 64 * 1024;
use serde::Serialize;
use serde_json::json;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[cfg_attr(
    embedded_notices,
    command(after_help = "fileforge --licenses   Print bundled third-party and project notices")
)]
#[command(
    name = "fileforge",
    version,
    about = "File inspection, document/table extraction, structured conversion and trusted local page rendering"
)]
struct Cli {
    /// Emit one JSON document on stdout. Diagnostics never mix with JSON.
    #[arg(long, global = true)]
    json: bool,
    /// Allowed input root; relative inputs are resolved beneath this directory.
    #[arg(long, global = true, default_value = ".")]
    root: PathBuf,
    #[arg(skip)]
    root_explicit: bool,
    /// Maximum bytes per input file, including both verify source and --against artifact.
    /// OOXML extraction uses min(--max-bytes, 4 MiB) in strict mode and min(--max-bytes, 64 MiB) in lossy mode.
    /// Verify artifacts also have a 16 MiB cap. Read-text and search-text check whole-file size against this option.
    /// A read-text request buffers at most 1 MiB+3 bytes; its report has a separate budget.
    #[arg(long, global = true, default_value_t = DEFAULT_MAX_BYTES, value_parser = clap::value_parser!(u64).range(1..))]
    max_bytes: u64,
    /// OOXML admission policy. `strict` keeps the historical fail-closed subset;
    /// `lossy` omits declared non-text metadata, records every omission in
    /// report.losses and downgrades fidelity. Security checks are never relaxed.
    #[arg(long, global = true, value_enum, default_value = "lossy")]
    ooxml_compatibility: OoxmlCompatibilityArg,
    /// Do not auto-exclude Office owner-lock / temporary files. By default they
    /// are skipped in batch (listed in `skipped`) and reported as
    /// `transient_file_excluded` for a single explicit input.
    #[arg(long, global = true)]
    include_transient: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Clone, Copy, ValueEnum)]
enum OoxmlCompatibilityArg {
    /// Historical strict subset: any out-of-subset structure fails extraction.
    Strict,
    /// Omit declared non-text metadata; record every omission in losses.
    Lossy,
}
impl OoxmlCompatibilityArg {
    fn into_core(self) -> OoxmlCompatibility {
        match self {
            Self::Strict => OoxmlCompatibility::Strict,
            Self::Lossy => OoxmlCompatibility::Lossy,
        }
    }
}
#[derive(Clone, Copy, ValueEnum)]
enum RevisionViewArg {
    /// Include inserted text and omit deleted text.
    Accepted,
    /// Include deleted text and omit inserted text.
    Rejected,
}
impl RevisionViewArg {
    fn into_core(self) -> docx::RevisionView {
        match self {
            Self::Accepted => docx::RevisionView::Accepted,
            Self::Rejected => docx::RevisionView::Rejected,
        }
    }
}
#[derive(Clone, Copy, ValueEnum)]
enum ExtractionFormat {
    Text,
    Csv,
    Tsv,
    Xlsx,
    Docx,
    Pptx,
    Pdf,
    /// Word 97-2003 (OLE2) stored text.
    Doc,
    /// Excel 97-2003 (BIFF8) stored cell values.
    Xls,
    /// PowerPoint 97-2003 (OLE2) stored slide text.
    Ppt,
    /// OpenDocument text (ODT) stored body text.
    Odt,
    /// OpenDocument spreadsheet (ODS) stored cell values.
    Ods,
    /// OpenDocument presentation (ODP) stored slide text.
    Odp,
    /// Rich Text Format stored text.
    Rtf,
    /// EPUB publication stored text, in spine order.
    Epub,
}
#[derive(Clone, Copy, ValueEnum)]
enum InventoryFormat {
    Pptx,
    Xlsx,
}

impl From<InventoryFormat> for fileforge_core::office_inventory::Source {
    fn from(format: InventoryFormat) -> Self {
        match format {
            InventoryFormat::Pptx => Self::Pptx,
            InventoryFormat::Xlsx => Self::Xlsx,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum ImageSource {
    Pptx,
    Docx,
}
#[derive(Clone, Copy, ValueEnum)]
enum PlanFormat {
    Text,
    Csv,
    Tsv,
}
impl PlanFormat {
    fn delimiter(self) -> Option<Delimiter> {
        match self {
            Self::Text => None,
            Self::Csv => Some(Delimiter::Csv),
            Self::Tsv => Some(Delimiter::Tsv),
        }
    }
}
#[derive(Clone, Copy, ValueEnum)]
enum ConversionTarget {
    Xlsx,
    Html,
    Md,
    Csv,
    Tsv,
}
#[derive(Clone, Copy, ValueEnum)]
enum ConversionFormat {
    Text,
    Pptx,
    Docx,
    Csv,
    Tsv,
    Xlsx,
}
#[derive(Clone, Copy, ValueEnum)]
enum ValuePolicy {
    RejectFormulaLike,
    Preserve,
}
#[derive(Clone, Copy, ValueEnum)]
enum DocumentTarget {
    Text,
    Md,
}

#[derive(Clone, Copy, ValueEnum)]
enum TableEncoding {
    #[value(name = "utf-8", alias = "utf8")]
    Utf8,
    #[value(name = "utf-16le", alias = "utf16le")]
    Utf16Le,
    #[value(name = "utf-16be", alias = "utf16be")]
    Utf16Be,
    Gbk,
    Gb18030,
}

impl From<TableEncoding> for delimited::Encoding {
    fn from(value: TableEncoding) -> Self {
        match value {
            TableEncoding::Utf8 => Self::Utf8,
            TableEncoding::Utf16Le => Self::Utf16Le,
            TableEncoding::Utf16Be => Self::Utf16Be,
            TableEncoding::Gbk => Self::Gbk,
            TableEncoding::Gb18030 => Self::Gb18030,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum TableSeparator {
    Comma,
    Semicolon,
    Tab,
    Pipe,
}

impl From<TableSeparator> for delimited::Separator {
    fn from(value: TableSeparator) -> Self {
        match value {
            TableSeparator::Comma => Self::Comma,
            TableSeparator::Semicolon => Self::Semicolon,
            TableSeparator::Tab => Self::Tab,
            TableSeparator::Pipe => Self::Pipe,
        }
    }
}

#[derive(Subcommand)]
enum ServeCommand {
    /// Experimental read-only MCP stdio; requires feature mcp and explicit --root.
    /// Stdout is protocol-only; --json is unsupported. Client roots cannot expand launch scope.
    Mcp,
}
// Keep Clap's largest legacy command on its own derive frame so the
// all-feature debug CLI also starts on Windows' default thread stack.
#[derive(Args)]
struct ExtractArgs {
    input: PathBuf,
    #[arg(long, value_enum)]
    format: ExtractionFormat,
    /// CSV/TSV only: explicit encoding. Defaults to UTF-8.
    #[arg(long, value_enum)]
    encoding: Option<TableEncoding>,
    /// CSV/TSV only: override the format's default separator.
    #[arg(long, value_enum)]
    delimiter: Option<TableSeparator>,
    /// PDF only: return readable pages and explicit diagnostics for failed pages. Requires --json.
    #[arg(long)]
    allow_partial_pdf_pages: bool,
    /// PDF only: include bounded ruled tables and merged cell spans. Requires --json and no --to.
    #[arg(long)]
    pdf_tables: bool,
    /// PDF only: select original 1-based pages, for example 1,3-5. Requires --json.
    #[arg(long)]
    pages: Option<String>,
    /// DOCX only: include separate stored header/footer stories in the full report.
    /// Does not infer pages, section application or visual order. Conflicts with --to.
    #[arg(long)]
    include_headers_footers: bool,
    /// DOCX only: full body report with merge geometry and blank covered grid positions.
    /// Cannot combine with --to, pictures or header/footer stories; not visual rendering.
    #[arg(long)]
    include_merged_cells: bool,
    /// DOCX only: explicit body-inline picture references and missing-image markers, full report only.
    /// Conflicts with --to and --include-headers-footers; no decoding or visual layout.
    #[arg(long)]
    include_pictures: bool,
    /// PPTX only: 1-based slides, e.g. 1,3-5. Original source order and indices are retained.
    /// The entire presentation is parsed before filtering; hidden/blank selected slides remain included.
    #[arg(long)]
    slides: Option<String>,
    /// DOCX: stored-body text or escaped Markdown. PPTX: slide-local text (--to text only).
    /// DOCX: Omits blocks, hyperlink targets and numbering/style metadata; no Word rendering or list labels.
    /// PPTX omits structured metadata; keeps generated slide/picture markers, not picture alt text.
    /// PPTX includes hidden/blank slides, omits picture names/titles/descriptions, and has no Markdown target.
    /// PDF: stored text or literal Markdown with original page headings.
    /// Raw stdout is UTF-8. DOCX/PPTX and PDF Markdown include a SHA-256 receipt.
    #[arg(long, value_enum)]
    to: Option<DocumentTarget>,
    /// DOCX/PPTX --to only: experimental no-replace publication; requires --output.
    /// Uses the same Linux/Windows local NTFS/macOS owner-controlled local APFS restrictions as convert.
    /// File mode emits metadata only; Windows/macOS published_not_durable returns exit 1.
    #[arg(long, requires_all = ["output", "to"])]
    output_root: Option<PathBuf>,
    /// Single output leaf name; requires --output-root and explicit --to.
    #[arg(long, requires_all = ["output_root", "to"])]
    output: Option<PathBuf>,
    /// XLSX only: select an exact, case-sensitive worksheet name.
    #[arg(long, conflicts_with = "sheet_index", value_parser = clap::builder::NonEmptyStringValueParser::new())]
    sheet: Option<String>,
    /// XLSX only: select a one-based worksheet index.
    #[arg(long, conflicts_with = "sheet", value_parser = clap::value_parser!(u32).range(1..))]
    sheet_index: Option<u32>,
    /// XLSX only: return sparse cells in an uppercase A1 cell or A1:B2 rectangle.
    /// Without a sheet selector, applies to every sheet. The entire workbook is parsed.
    #[arg(long)]
    range: Option<String>,
    /// XLSX only: select one exact defined name with a static local A1 reference.
    #[arg(long = "name", conflicts_with = "range", value_parser = clap::builder::NonEmptyStringValueParser::new())]
    defined_name: Option<String>,
    /// XLSX --name only: require the SHA-256 of the exact workbook bytes before parsing.
    #[arg(long, requires = "defined_name")]
    expect_sha256: Option<String>,
    /// XLSX --name only: zero-based offset in the matching sparse cells; requires --max-cells.
    #[arg(long, requires_all = ["defined_name", "max_cells"], value_parser = clap::value_parser!(u32).range(0..=xlsx::MAX_CELLS as i64))]
    cell_offset: Option<u32>,
    /// XLSX --name only: maximum returned cells in a page. The entire workbook is validated first.
    #[arg(long, requires = "defined_name", value_parser = clap::value_parser!(u32).range(1..=xlsx::MAX_NAMED_RANGE_PAGE_CELLS as i64))]
    max_cells: Option<u32>,
    /// XLSX --name only: return up to this many consecutive pages in one read; requires --max-cells.
    #[arg(long, requires_all = ["defined_name", "max_cells"], value_parser = clap::value_parser!(u32).range(2..=xlsx::MAX_NAMED_RANGE_PAGES as i64))]
    cell_pages: Option<u32>,
}

#[derive(Subcommand)]
enum Command {
    /// Bounded PNG/JPEG/WebP info/transcode with resize/crop/rotate/flip; PNG-only editing and pixel measurement.
    ///
    /// Requires image-processing; native WebP encoding additionally requires native-webp.
    #[cfg(feature = "image-processing")]
    Image {
        #[command(subcommand)]
        command: image_cli::Command,
    },
    /// Export one original PNG/baseline JPEG from admitted PPTX or DOCX body-inline pictures to a file only.
    /// Structural checks only: no pixel decoding, safety scan, sanitization or stdout bytes.
    ExtractImage {
        input: PathBuf,
        /// Explicit source format; default pptx preserves the original interface.
        #[arg(long, value_enum, default_value = "pptx")]
        format: ImageSource,
        /// Original one-based picture index from extract --format pptx; no --slides filtering.
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
        picture: u32,
        /// Explicit existing trusted output root; platform publication restrictions apply.
        #[arg(long)]
        output_root: PathBuf,
        /// Caller-chosen single leaf filename; never derived from a package path. Never overwrites.
        #[arg(long)]
        output: PathBuf,
    },
    /// Start an optional protocol server; stdout is reserved for the protocol.
    Serve {
        #[command(subcommand)]
        command: ServeCommand,
    },
    /// Report implemented features and explicit limitations.
    Capabilities,
    #[command(flatten)]
    Workflow(WorkflowCommand),
    /// List prefix formats and OOXML family candidates, not conversion support.
    Formats,
    /// Search a bounded UTF-8 byte range for exact overlapping literal matches; offsets only, no snippets.
    /// No regex/normalization or full-file validation. Literal arguments may be visible to local processes/history.
    SearchText {
        input: PathBuf,
        /// Nonempty UTF-8 literal, at most 4096 bytes; case-sensitive. Not echoed in the report.
        #[arg(long)]
        literal: String,
        /// Physical source byte start including BOM; use returned continuation fields carefully.
        #[arg(long, default_value_t = 0)]
        offset: u64,
        /// At least literal UTF-8 bytes+3, at most 16 MiB; streaming buffer, no whole-file scan/load.
        #[arg(long,default_value_t=fileforge_core::text_search::DEFAULT_SCAN_BYTES,value_parser=clap::value_parser!(u64).range(4..=16777216))]
        scan_bytes: u64,
        /// First matches retained (1..1000); validation continues through the entire scan range.
        #[arg(long,default_value_t=fileforge_core::text_search::DEFAULT_RESULTS as u32,value_parser=clap::value_parser!(u32).range(1..=1000))]
        max_results: u32,
    },
    /// Read a bounded UTF-8 byte window, not the whole file or a stable snapshot.
    /// Whole-file size must still satisfy --max-bytes; unread content is not validated.
    /// JSON returns page metadata/text; human mode is an ASCII-escaped report, not raw text.
    ReadText {
        input: PathBuf,
        /// Zero-based physical source byte offset, including any BOM. Use next_offset to continue.
        #[arg(long, default_value_t = 0)]
        offset: u64,
        /// Requested source bytes (4..1048576); incomplete final UTF-8 scalar is deferred.
        /// Reads at most length+3 bytes; can split lines/CRLF. Only offset 0 removes one BOM.
        #[arg(long, default_value_t=fileforge_core::text_window::DEFAULT_LENGTH as u32, value_parser=clap::value_parser!(u32).range(4..=1048576))]
        length: u32,
    },
    /// Extract complete bounded UTF-8 text (escaped report), CSV/TSV, XLSX cells, DOCX body text or PPTX slide-local text.
    Extract(ExtractArgs),
    /// Render Office documents or PDFs with an explicit local backend.
    Render(render::RenderArgs),
    /// Convert editable documents with the selected native or local external backend.
    Reformat(reformat::ReformatArgs),
    /// Read any supported document: sniff the container, route to the reader that
    /// owns it, and answer with one text envelope (`format`, `text`, `source`,
    /// `pages`, `needs_ocr`, `pdf_type`, `pages_needing_ocr`).
    /// Stored text only: no rendering, no OCR, no network and no cloud fallback.
    Document {
        input: PathBuf,
        /// Emit raw UTF-8 text, or its report envelope with --json.
        #[arg(long, value_enum)]
        to: Option<DocumentTarget>,
        /// Omit the duplicate per-page, per-sheet or per-chapter text in the report.
        #[arg(long)]
        no_sections: bool,
        /// DOCX only: read stored body text with its exact source SHA-256. Requires --json.
        #[arg(long, conflicts_with_all = ["include_speaker_notes", "sections_only", "pages", "allow_partial_pdf_pages"])]
        docx_body: bool,
        /// Read simple inline w:ins/w:del text in body paragraphs without editing the source.
        /// Requires --docx-body and --json. Complex revisions are rejected.
        #[arg(long, value_enum, requires = "docx_body")]
        revision_view: Option<RevisionViewArg>,
        /// PPTX only: include checked active speaker note paragraphs with slide-local text. Requires --json.
        #[arg(long, conflicts_with_all = ["sections_only", "pages", "allow_partial_pdf_pages"])]
        include_speaker_notes: bool,
        /// PPTX only: select original one-based slides, e.g. 1,3-5. Requires --include-speaker-notes.
        #[arg(long, requires = "include_speaker_notes")]
        slides: Option<String>,
        /// PDF only: return per-page sections without aggregate text. Requires --json.
        #[arg(long, conflicts_with_all = ["no_sections", "to"])]
        sections_only: bool,
        /// Verify the source revision before decoding DOCX body, PDF sections or PPTX body and notes.
        #[arg(long)]
        expect_sha256: Option<String>,
        /// Return a partial PDF report when individual pages fail. Requires --json.
        #[arg(long)]
        allow_partial_pdf_pages: bool,
        /// PDF only: select original 1-based pages, for example 1,3-5. Requires --json.
        #[arg(long)]
        pages: Option<String>,
    },
    /// CSV/TSV -> XLSX: fixed Sheet1 explicit text cells, mandatory output file, no formula/type inference.
    /// Consumer display/empty cells/OOXML escapes may differ; copy/paste or later CSV export can activate formula-like text.
    /// Convert UTF-8 text to offline HTML/Markdown, PPTX slide-local text to conservative Markdown, DOCX body or PPTX text to offline HTML, or CSV/TSV or one XLSX sheet to CSV/TSV/HTML/Markdown (stdout or experimental Linux/Windows/macOS file).
    Convert {
        /// DOCX -> HTML only: admit supported body-inline pictures as fixed missing-image text markers.
        /// Image pixels, alt text, names and URLs are NOT included; no decoding or visual fidelity.
        #[arg(long)]
        include_pictures: bool,
        /// DOCX -> HTML only: preserve validated gridSpan/vMerge as colspan/rowspan.
        /// Cannot combine with --include-pictures.
        #[arg(long)]
        include_merged_cells: bool,
        /// PPTX only: original 1-based slides (e.g. 1,3-5), after full source admission. Not a privacy boundary.
        #[arg(long)]
        slides: Option<String>,
        input: PathBuf,
        #[arg(long, value_enum)]
        format: ConversionFormat,
        #[arg(long, value_enum)]
        to: ConversionTarget,
        /// XLSX only: select an exact worksheet name (required unless --sheet-index or --all-sheets is given).
        #[arg(long, conflicts_with = "sheet_index", value_parser = clap::builder::NonEmptyStringValueParser::new())]
        sheet: Option<String>,
        /// XLSX -> HTML/Markdown only: include ALL worksheets, including hidden and veryHidden data.
        /// May reveal data not normally visible. Range is not a privacy boundary; conflicts with sheet selectors.
        #[arg(long, conflicts_with_all = ["sheet", "sheet_index"])]
        all_sheets: bool,
        /// XLSX only: select a one-based worksheet index.
        #[arg(long, conflicts_with = "sheet", value_parser = clap::value_parser!(u32).range(1..))]
        sheet_index: Option<u32>,
        /// XLSX only: optional uppercase A1 cell or A1:B2 rectangle.
        #[arg(long)]
        range: Option<String>,
        /// CSV/TSV and XLSX Markdown output: reject formula-like strings by default; preserve accepts spreadsheet-injection risk.
        /// Delimited sources treat every cell as text, including negative numbers. Not used for HTML or XLSX output.
        /// XLSX output always uses explicit text cells, retaining formula-like input without generating formulas.
        #[arg(long, value_enum)]
        value_policy: Option<ValuePolicy>,
        /// Experimental Linux, Windows local NTFS or macOS local APFS: trusted existing output root; requires --output. No overwrite.
        /// macOS requires effective-user ownership, no group/other write permission or extended ACL entries, and ownership-enforcing APFS.
        /// Windows/macOS publication returns exit 1 with unconfirmed directory durability; inspect the receipt before further action.
        #[arg(long, requires = "output")]
        output_root: Option<PathBuf>,
        /// Single output leaf name; requires --output-root. File mode emits metadata only.
        /// CSV/TSV -> XLSX requires these output flags; binary bytes never go to stdout/JSON.
        #[arg(long, requires = "output_root")]
        output: Option<PathBuf>,
    },
    /// Compare an existing artifact with exact regenerated conversion bytes; no file writes.
    /// This is not semantic equivalence, Office validation, or a stable snapshot.
    Verify {
        /// DOCX -> HTML only: admit supported body-inline pictures as fixed missing-image text markers.
        /// Image pixels, alt text, names and URLs are NOT included; no decoding or visual fidelity.
        #[arg(long)]
        include_pictures: bool,
        /// DOCX -> HTML only: preserve validated gridSpan/vMerge as colspan/rowspan.
        /// Cannot combine with --include-pictures.
        #[arg(long)]
        include_merged_cells: bool,
        /// PPTX only: original 1-based slides (e.g. 1,3-5), after full source admission. Not a privacy boundary.
        #[arg(long)]
        slides: Option<String>,
        input: PathBuf,
        /// Explicit source format/dialect; never inferred from the filename.
        #[arg(long, value_enum)]
        format: ConversionFormat,
        /// Target format used to regenerate expected bytes, including file-only CSV/TSV -> XLSX.
        #[arg(long, value_enum)]
        to: ConversionTarget,
        /// Existing distinct regular artifact under --root to compare byte-for-byte.
        #[arg(long)]
        against: PathBuf,
        /// XLSX only: exact worksheet name; required unless --sheet-index or --all-sheets is given.
        #[arg(long, conflicts_with = "sheet_index", value_parser = clap::builder::NonEmptyStringValueParser::new())]
        sheet: Option<String>,
        /// XLSX -> HTML/Markdown only: include ALL worksheets, including hidden and veryHidden data.
        /// May reveal data not normally visible. Range is not a privacy boundary; conflicts with sheet selectors.
        #[arg(long, conflicts_with_all = ["sheet", "sheet_index"])]
        all_sheets: bool,
        /// XLSX only: one-based worksheet index.
        #[arg(long, conflicts_with = "sheet", value_parser = clap::value_parser!(u32).range(1..))]
        sheet_index: Option<u32>,
        /// XLSX only: optional uppercase A1 cell or A1:B2 rectangle.
        #[arg(long)]
        range: Option<String>,
        /// Same formula-like string policy as conversion; reject-formula-like by default.
        /// Delimited-to-HTML does not accept this option.
        #[arg(long, value_enum)]
        value_policy: Option<ValuePolicy>,
    },
    /// Inspect a regular file without changing it.
    Inspect {
        input: PathBuf,
        /// Stream SHA-256 for the complete input within the --max-bytes cap.
        /// Does not certify a stable snapshot if another process changes the file.
        #[arg(long)]
        sha256: bool,
    },
    /// Validate explicit text/CSV/TSV to HTML/Markdown or CSV/TSV to CSV/TSV without content or files.
    /// CSV/TSV Markdown and re-encoding use default formula rejection; other routes remain unsupported.
    Plan {
        input: PathBuf,
        #[arg(long)]
        to: String,
        #[arg(long, value_enum)]
        format: Option<PlanFormat>,
    },
    /// Inspect explicit files with bounded parallelism and ordered results.
    Batch {
        #[arg(required = true, num_args = 1..)]
        inputs: Vec<PathBuf>,
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u8).range(1..=32))]
        jobs: u8,
    },
}

// Separate the Clap builder for document workflows from the legacy command
// builder so debug builds fit the Windows default thread stack.
#[derive(Subcommand)]
enum WorkflowCommand {
    /// Report raw numeric serials and ISO dates for selected built-in BIFF8 XLS formats.
    XlsDates { input: PathBuf },
    /// Discover local executables and dependency readiness for external-engine routes.
    EnginePreflight(engine_preflight::PreflightArgs),
    /// List worksheet names or slide visibility without extracting stored bodies.
    OfficeInventory {
        input: PathBuf,
        /// Explicit OOXML format.
        #[arg(long, value_enum)]
        format: InventoryFormat,
        /// XLSX only: include inert defined-name expressions and scope in a JSON report.
        #[arg(long)]
        include_defined_names: bool,
    },
    /// Read stored Transitional PPTX speaker-note paragraphs as a JSON report.
    PptxNotes {
        input: PathBuf,
        /// Source slide numbers/ranges, e.g. 1,3-5. Selection filters emitted results.
        #[arg(long)]
        slides: Option<String>,
    },
    /// Export supported ruled PDF tables as a text-only XLSX workbook, one sheet per table.
    PdfTablesXlsx {
        input: PathBuf,
        /// One-based source PDF pages, for example 1,3-5. Omit to check all pages.
        #[arg(long)]
        pages: Option<String>,
        /// Existing trusted output root.
        #[arg(long)]
        output_root: PathBuf,
        /// Workbook filename under the output root. Existing files are never overwritten.
        #[arg(long)]
        output: PathBuf,
    },
    /// Render selected pages from an explicit list of PDFs using Poppler or Hayro.
    BatchRender(render::batch::BatchArgs),
    /// Copy explicitly selected PDF pages to a new PDF using local qpdf and pdfinfo.
    PdfSlice(pdf_slice::SliceArgs),
    /// Copy selected PPTX slides and their package dependencies to an editable PPTX.
    PptxSlice(pptx_slice::SliceArgs),
    /// Count pages in a PDF without reading page content. Optionally sample stored-text availability.
    DocumentInfo {
        input: PathBuf,
        /// Sample at most eight original one-based pages, e.g. 1,3-5. Never returns text.
        #[arg(long)]
        sample_pages: Option<String>,
        /// Include the SHA-256 of the same bytes used to verify the page tree.
        #[arg(long)]
        sha256: bool,
    },
    /// Read named desktop WeChat transcripts from an explicit ZIP as JSON, leaving media unread.
    WechatExport {
        input: PathBuf,
        /// Require the archive SHA-256 before opening its ZIP entries.
        #[arg(long)]
        expect_sha256: Option<String>,
    },
    /// Return a bounded DOCX body outline and any producer-cached page count as JSON.
    DocumentOutline {
        input: PathBuf,
        /// One-based top-level body block at which to start looking for headings.
        #[arg(long, default_value_t = 1)]
        start_block: usize,
        /// Maximum headings in this report.
        #[arg(long, default_value_t = docx::navigation::DEFAULT_OUTLINE_ENTRIES)]
        max_entries: usize,
        /// Expected input SHA-256, for continuation after a previous report.
        #[arg(long)]
        expect_sha256: Option<String>,
    },
    /// Read a bounded window of top-level DOCX paragraphs and tables as JSON.
    DocumentBlocks {
        input: PathBuf,
        /// One-based top-level body block to return first.
        #[arg(long, default_value_t = 1)]
        start_block: usize,
        /// Maximum number of blocks in this report.
        #[arg(long, default_value_t = docx::navigation::DEFAULT_WINDOW_BLOCKS)]
        max_blocks: usize,
        /// Maximum compact JSON bytes of the blocks array, including brackets.
        #[arg(long, default_value_t = docx::navigation::DEFAULT_WINDOW_BYTES)]
        max_output_bytes: usize,
        /// Expected input SHA-256, for continuation after a previous report.
        #[arg(long)]
        expect_sha256: Option<String>,
    },
    /// Read stored text from explicit files with bounded parallelism and ordered results.
    BatchDocument(batch_document::BatchArgs),
}
fn emit(value: &impl Serialize, as_json: bool, summary: &str) -> io::Result<()> {
    let mut out = io::stdout().lock();
    if as_json {
        let encoded = serde_json::to_vec(value).map_err(io::Error::other)?;
        out.write_all(&encoded)?;
        writeln!(out)
    } else {
        writeln!(out, "{summary}")
    }
}
// The limit includes the trailing newline. Stop serialization at the budget,
// rather than allocating an oversized serialized workbook before checking it.
fn ascii_json(bytes: &[u8], limit: usize) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(bytes).ok()?;
    let mut out = Vec::new();
    for ch in text.chars() {
        if ch.is_ascii() && ch != '\u{7f}' {
            if out.len() >= limit {
                return None;
            }
            out.push(ch as u8);
        } else {
            let mut units = [0u16; 2];
            for unit in ch.encode_utf16(&mut units) {
                const HEX: &[u8; 16] = b"0123456789abcdef";
                let unit = *unit;
                let escaped = [
                    b'\\',
                    b'u',
                    HEX[usize::from(unit >> 12)],
                    HEX[usize::from((unit >> 8) & 0xf)],
                    HEX[usize::from((unit >> 4) & 0xf)],
                    HEX[usize::from(unit & 0xf)],
                ];
                if escaped.len() > limit.saturating_sub(out.len()) {
                    return None;
                }
                out.extend_from_slice(&escaped);
            }
        }
    }
    Some(out)
}
fn bounded_json(value: &impl Serialize, limit: usize) -> Option<Vec<u8>> {
    struct Bounded {
        bytes: Vec<u8>,
        limit: usize,
    }
    impl Write for Bounded {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if bytes.len() > self.limit.saturating_sub(self.bytes.len()) {
                return Err(io::Error::other("output budget exceeded"));
            }
            self.bytes.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut output = Bounded {
        bytes: Vec::new(),
        limit,
    };
    serde_json::to_writer(&mut output, value).ok()?;
    output.write_all(b"\n").ok()?;
    Some(output.bytes)
}
/// Flush the exact artifact before acknowledging its digest on the separate channel.
fn emit_raw_conversion(content: &str) -> io::Result<()> {
    let mut out = io::stdout().lock();
    out.write_all(content.as_bytes())?;
    out.flush()?;
    writeln!(
        io::stderr().lock(),
        "Output SHA-256: {}",
        fileforge_core::sha256_bytes(content.as_bytes())
    )
}

#[derive(Serialize)]
struct HashedConversion<'a, T: Serialize> {
    #[serde(flatten)]
    conversion: &'a T,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_sha256: Option<String>,
}

fn pdf_extraction_capability() -> serde_json::Value {
    json!({
        "command": "extract --format pdf",
        "output_targets": ["text", "md"],
        "markdown": {"page_headings": true, "literal_text": true, "reconstructs_layout": false},
        "tables": {"flag": "--pdf-tables", "requires_json": true, "representation": "closed_ruled_grids", "single_row_painted_cells": true,
            "merged_spans": true, "original_page_numbers": true, "ocr": false, "external_engine": false}
    })
}

fn pdf_header_capability() -> serde_json::Value {
    json!({
        "representation": "prefix_header_evidence_only",
        "json_field": "input.pdf_header",
        "max_prefix_bytes_examined": 9,
        "additional_reads": false,
        "statuses": ["recognized_version", "unrecognized_version", "malformed", "incomplete"],
        "recognized_header_versions": ["1.0", "1.1", "1.2", "1.3", "1.4", "1.5", "1.6", "1.7", "2.0"],
        "version_scope": "header_declaration_not_effective_document_version",
        "line_endings": ["LF", "CR", "CRLF"],
        "document_validation": false,
        "text_extraction": false,
        "text_extraction_note": "This block describes header evidence only. Text-layer reading is a separate bounded reader: `extract --format pdf` or `document`.",
        "text_layer_extraction_command": "extract --format pdf [--to text] | document <input>",
        "text_layer_rendering": false,
        "text_layer_ocr": false,
        "rendering": false,
        "encryption_or_active_content_checked": false,
        "existing_detection_and_exit_codes_unchanged": true
    })
}

fn error_value(code: &str, message: &str, exit_code: u8) -> serde_json::Value {
    json!({ "schema_version": SCHEMA_VERSION, "job_id": fileforge_core::new_job_id(), "status": "failed", "input": null, "outputs": [], "engine": "fileforge", "fidelity": "not_applicable", "warnings": [], "losses": [], "diagnostics": [{"code": code, "message": message}], "duration_ms": 0, "exit_code": exit_code })
}

fn emit_local_job(
    result: Result<serde_json::Value, fileforge_core::Error>,
    as_json: bool,
    summary: impl FnOnce(&serde_json::Value) -> String,
) -> io::Result<u8> {
    match result {
        Ok(report) => {
            let message = if as_json {
                String::new()
            } else {
                summary(&report)
            };
            emit(&report, as_json, &message)?;
            Ok(0)
        }
        Err(error) => {
            if as_json {
                emit(
                    &error_value(error.code, &error.message, error.exit_code),
                    true,
                    "",
                )?;
            } else {
                eprintln!("{}: {}", error.code, error.message);
            }
            Ok(error.exit_code)
        }
    }
}

fn emit_capabilities(as_json: bool) -> io::Result<u8> {
    let mut value = json!({"schema_version": SCHEMA_VERSION, "version": env!("CARGO_PKG_VERSION"), "inspection_available": cfg!(any(unix, windows)), "features": ["prefix_detection", "pdf_header_evidence", "bounded_zip_metadata_detection", "read_only_plan", "bounded_batch", "json_reports", "bounded_utf8_csv_tsv_extraction", "bounded_plain_utf8_text_extraction_and_conversion", "bounded_local_utf8_text_windows", "bounded_streaming_utf8_literal_search", "bounded_xlsx_subset_extraction", "bounded_docx_subset_extraction", "bounded_docx_selected_text_markdown_output", "bounded_pptx_subset_extraction", "bounded_pptx_selected_text_output", "bounded_pdf_text_layer_extraction", "bounded_legacy_ole2_text_extraction", "bounded_odf_text_extraction", "bounded_rtf_text_extraction", "bounded_epub_text_extraction", "format_agnostic_document_command", "opt_in_sha256_inspection", "bounded_csv_tsv_html_conversion", "bounded_csv_tsv_explicit_text_xlsx_conversion", "bounded_csv_tsv_markdown_conversion", "bounded_docx_body_html_conversion", "bounded_pptx_slide_html_conversion", "bounded_pptx_slide_markdown_conversion", "bounded_xlsx_table_conversion", "bounded_xlsx_selected_markdown_conversion", "bounded_xlsx_all_sheets_html_conversion", "bounded_xlsx_all_sheets_markdown_conversion", "exact_conversion_byte_verification"], "extraction_formats": ["text", "csv", "tsv", "xlsx", "docx", "pptx", "pdf", "doc", "xls", "ppt", "odt", "ods", "odp", "rtf", "epub"], "extraction_limits": {"max_input_bytes": delimited::MAX_INPUT_BYTES, "max_rows": delimited::MAX_ROWS, "max_columns": delimited::MAX_COLUMNS, "max_field_bytes": delimited::MAX_FIELD_BYTES, "max_json_bytes": delimited::MAX_JSON_BYTES}, "pptx_extraction_limits": {"max_input_bytes": pptx::MAX_INPUT_BYTES, "max_json_bytes": pptx::MAX_JSON_BYTES, "max_slides": pptx::MAX_SLIDES, "max_shapes": pptx::MAX_SHAPES, "max_paragraphs": pptx::MAX_PARAGRAPHS, "max_table_cells": pptx::MAX_TABLE_CELLS, "max_output_bytes": pptx::MAX_OUTPUT_BYTES, "max_relationships": pptx::MAX_RELATIONSHIPS, "max_relationship_bytes": pptx::MAX_RELATIONSHIP_BYTES, "max_picture_metadata_bytes": pptx::MAX_PICTURE_METADATA_BYTES, "max_xml_nodes": pptx::MAX_XML_NODES, "max_xml_retained_bytes": pptx::MAX_XML_RETAINED_BYTES}, "pptx_support": {"representation": "slide_local_stored_text_and_picture_references", "outputs": ["slides", "text"], "pictures": {"representation": "untrusted_picture_reference_metadata", "declared_content_types": ["image/png", "image/jpeg"], "image_payload_verified": false, "image_decoded": false, "ocr_performed": false, "image_exported": false, "rendering_performed": false, "alt_text_scope": "structured_metadata_only", "plain_text_marker": "generated_not_source_alt", "external_images": "unsupported"}, "slide_order": "presentation_relationship_order", "block_order": "shape_xml_order", "includes_hidden_and_blank_slides": true, "rendering_performed": false, "template_text_inherited": false, "visual_reading_order_resolved": false, "slide_local_unsupported_content": "fails_entire_extraction", "external_relationships_fetched": false, "not_complete_presentation_content": true}, "docx_extraction_limits": {"max_input_bytes": docx::MAX_INPUT_BYTES, "max_json_bytes": docx::MAX_JSON_BYTES, "max_blocks": docx::MAX_BLOCKS, "max_table_cells": docx::MAX_TABLE_CELLS, "max_output_bytes_per_representation": docx::MAX_OUTPUT_BYTES, "max_relationships": docx::MAX_RELATIONSHIPS, "max_hyperlinks": docx::MAX_HYPERLINKS, "max_numbering_definitions_per_collection": docx::numbering::MAX_NUMBERING_DEFINITIONS, "max_numbering_metadata_bytes": docx::numbering::MAX_NUMBERING_METADATA_BYTES, "max_link_metadata_bytes": docx::MAX_LINK_METADATA_BYTES, "link_metadata_budget_scope": "independent_caps_for_relationship_strings_and_copied_occurrences"}, "docx_support": {"representation": "stored_body_text_in_xml_order", "outputs": ["blocks", "text", "markdown", "hyperlinks", "numbering", "layout_breaks"], "rendering_performed": false, "styles_resolved": false, "list_labels_generated": false, "numbering": {"interpretation": "declared_only_labels_and_effective_styles_unresolved", "direct_paragraph_declarations": true, "primary_style_declarations": true, "effective_styles_computed": false, "list_counters_computed": false, "list_labels_generated": false, "paragraph_index": "zero_based_including_table_cell_paragraphs"}, "unsupported_content": "fails_entire_extraction", "external_relationships_fetched": false, "hyperlinks": {"representation": "untrusted_inert_metadata", "offsets": "half_open_utf8_bytes_within_paragraph", "paragraph_index": "zero_based_including_table_cell_paragraphs", "targets_fetched": false, "targets_safety_checked": false, "live_markdown_links": false, "anchors_resolved": false, "external_relationship_scope": "main_document_hyperlinks_only"}}, "xlsx_extraction_limits": {"max_input_bytes": xlsx::MAX_INPUT_BYTES, "max_json_bytes": xlsx::MAX_JSON_BYTES, "max_part_bytes": xlsx::MAX_PART_BYTES, "max_decoded_bytes": xlsx::MAX_DECODED_BYTES, "max_sheets": xlsx::MAX_SHEETS, "max_cells": xlsx::MAX_CELLS, "max_text_bytes": xlsx::MAX_TEXT_BYTES, "max_shared_formula_groups_per_sheet": xlsx::MAX_SHARED_FORMULA_GROUPS, "max_array_formulas_per_sheet": xlsx::MAX_ARRAY_FORMULAS, "max_merged_ranges_per_sheet": xlsx::MAX_MERGED_RANGES, "max_cell_formats": xlsx::MAX_CELL_FORMATS, "max_base_styles": xlsx::MAX_CELL_FORMATS, "max_custom_number_formats": xlsx::MAX_CUSTOM_NUMBER_FORMATS}, "xlsx_selection": {"sheet_name": "exact_case_sensitive", "sheet_index": "one_based", "range": "uppercase_A1_or_rectangle", "range_without_sheet": "all_sheets", "parsing_scope": "entire_workbook", "privacy_boundary": false, "outside_range_formula_anchors": "formula_only_no_values_or_styles"}, "xlsx_number_format_support": {"interpretation": "declared_only_not_effective", "effective_format_computed": false, "display_rendering_performed": false, "date_serial_conversion_performed": false}, "xlsx_merge_support": {"representation": "merged_ranges_metadata", "fills_missing_cells": false, "alters_stored_cells": false}, "xlsx_formula_support": {"normal": "stored_text", "shared": "anchor_text_and_follower_metadata", "array": "anchor_text_range_and_member_metadata", "translation_performed": false, "calculation_performed": false, "cached_values_freshness": "unknown", "data_tables": "unsupported"}, "verification": {"scope": "exact_generated_bytes", "routes": [{"from": ["csv", "tsv"], "to": ["html"]}, {"from": ["xlsx"], "to": ["csv", "tsv", "html", "md"], "explicit_sheet_required": true}], "explicit_source_format_required": true, "max_artifact_bytes": verify::MAX_ARTIFACT_BYTES, "artifact_limit_also_uses_max_bytes": true, "max_report_bytes": MAX_VERIFY_REPORT_BYTES, "mismatch_exit_code": 6, "writes_files": false, "emits_generated_content": false, "semantic_equivalence": false, "stable_snapshot": false}, "hashing": {"algorithms": ["sha256"], "opt_in": true, "command": "inspect --sha256", "max_input_bytes": "policy_max_bytes", "default_max_input_bytes": DEFAULT_MAX_BYTES, "stable_snapshot": false}, "conversions": [{"from": ["csv", "tsv"], "to": "html", "explicit_format_required": true, "destination": "stdout", "optional_file_destination": "experimental_linux_windows_ntfs_or_macos_apfs_atomic_no_replace", "max_output_bytes": html::MAX_HTML_BYTES, "max_json_bytes": html::MAX_JSON_BYTES}, {"from": ["xlsx"], "to": ["csv", "tsv", "html", "md"], "explicit_format_required": true, "explicit_sheet_required": true, "scope":"single_selected_sheet", "optional_range": true, "destination": "stdout", "optional_file_destination": "experimental_linux_windows_ntfs_or_macos_apfs_atomic_no_replace", "max_rows": xlsx_table::MAX_ROWS, "max_columns": xlsx_table::MAX_COLUMNS, "max_cells": xlsx_table::MAX_CELLS, "max_output_bytes": xlsx_table::MAX_OUTPUT_BYTES, "max_json_bytes": xlsx_table::MAX_JSON_BYTES, "default_value_policy": "reject_formula_like", "preserve_policy": "explicit_with_warning", "value_policy_scope": "csv_tsv_markdown_text_values", "formula_calculation": false, "missing_formula_caches": "reject"}], "security": {"descriptor_relative_no_follow": cfg!(unix), "handle_relative_no_follow": cfg!(windows), "max_batch_files": fileforge_core::MAX_BATCH_FILES, "max_jobs": fileforge_core::MAX_JOBS, "prefix_probe_bytes": 8192, "zip_max_read_bytes": 4 * 1024 * 1024, "zip_max_directory_bytes": 1024 * 1024, "zip_max_entries": 4096, "zip_max_declared_expanded_bytes": 256 * 1024 * 1024, "zip_max_declared_entry_ratio": 1000}, "limitations": ["Unix and Windows inspection implemented; other platforms fail closed", "Windows requires drive-letter roots and rejects reparse points and alternate data streams; network-backed filesystems are unverified", "Windows absolute inputs require the same lexical root spelling; prefer relative inputs", "Only the explicit routes listed in conversions are implemented; all-sheets XLSX HTML includes hidden data; stdout by default, experimental Linux/Windows/macOS output files require supported kernel/filesystem; no general media decoding (optional image-processing admits a narrow PNG subset), general archive extraction or full structural validation", "Inspect ZIP checks cover bounded metadata only; explicit XLSX/DOCX/PPTX extraction separately checks bounded ZIP payloads, CRC, XML and relationships", "OOXML labels are family candidates, not confirmed DOCX/XLSX/PPTX or macro/template subtypes", "Unsupported, ambiguous or over-budget ZIP metadata is rejected, including ZIP64, encryption and nonstandard data descriptor layouts", "Standard non-ZIP64 12/16-byte data descriptors are checked for metadata consistency only; inspect does not calculate payload CRCs", "No timeout or cancellation enforcement for inspection, extraction or structured conversion", "Concurrent changes to file contents are not prevented"]});
    value["workflow_routing"] = json!({
        "stored_document_text": "document",
        "batch_stored_document_text": "batch-document",
        "document_metadata": "document-info",
        "office_inventory": "office-inventory",
        "pptx_speaker_notes": "pptx-notes",
        "xls_builtin_dates": "xls-dates",
        "docx_outline": "document-outline",
        "docx_body_blocks": "document-blocks",
        "explicit_format_structure": "extract",
        "pdf_markdown": "extract --format pdf --to md",
        "pdf_ruled_tables": "extract --format pdf --pdf-tables --json",
        "pdf_ruled_tables_workbook": "pdf-tables-xlsx",
        "document_page_images_or_pdf": "render",
        "batch_pdf_page_images": "batch-render",
        "pdf_selected_pages_artifact": "pdf-slice",
        "pptx_selected_slides_artifact": "pptx-slice",
        "editable_document_reformat": "reformat",
        "stored_content_conversion": "convert",
        "original_embedded_image": "extract-image",
        "existing_bitmap_processing": "image (requires image-processing)",
        "exact_conversion_byte_comparison": "verify",
        "render_available_does_not_probe_installed_dependencies": true
    });
    value["report_diagnostics"] = json!({"notices":"expected operating scope; informational", "warnings":"input-specific risks or compatibility issues", "losses":"omitted or transformed source content", "diagnostics":"failures", "informational_scope_is_not_a_warning":true});
    value["ooxml_compatibility"] = json!({"command":"--ooxml-compatibility <strict|lossy>","default":"lossy","strict":{"max_input_bytes":xlsx::MAX_INPUT_BYTES,"unknown_markup":"fails_entire_extraction"},"lossy":{"max_input_bytes":MAX_COMPAT_INPUT_BYTES,"max_part_bytes":fileforge_core::ooxml_compat::MAX_COMPAT_PART_BYTES,"max_decoded_bytes":fileforge_core::ooxml_compat::MAX_COMPAT_DECODED_BYTES,"omits_only_declared_non_text_markup":true,"text_bearing_unknown_markup":"still_fails_entire_extraction","external_targets":"inert_never_fetched","loss_codes":["ooxml_omitted_markup","ooxml_omitted_relationship","ooxml_external_target_inert","ooxml_omitted_shape","ooxml_omitted_orphan_part","ooxml_textbox_linearized"],"warning_code":"ooxml_compatibility_policy","fidelity":"lossy_partial_content","security_checks_relaxed":false,"source_and_zip_unmodified":true}});
    value["ooxml_compatibility"]["lossy"]["docx_omits_section_page_numbering"] = json!(true);
    value["document"] = json!({
        "command": "document <input> [--to text]",
        "detection": "prefix_signature_then_bounded_zip_directory_or_ole2_directory",
        "extension_trusted": false,
        "formats": ["docx", "xlsx", "pptx", "pdf", "doc", "xls", "ppt", "odt", "ods", "odp", "rtf", "epub", "text"],
        "envelope": ["format", "text", "text_chars", "source", "sections", "pages", "needs_ocr", "pdf_type", "pages_needing_ocr", "engine", "fidelity", "input", "diagnostics", "notices", "warnings", "losses", "exit_code"],
        "sources": {
            "docx": "stored_body_text",
            "xlsx": "stored_cell_values",
            "pptx": "stored_slide_text",
            "pdf": "pdf_text_layer",
            "doc/xls/ppt": "stored_legacy_text",
            "odt/ods/odp": "stored_odf_text",
            "rtf": "stored_rtf_text",
            "epub": "stored_epub_text",
            "text": "decoded_utf8_text"
        },
        "sections": "page_per_pdf_page, sheet_per_worksheet, slide_per_slide, chapter_per_spine_item",
        "section_omission_flag": "--no-sections",
        "docx_body": {
            "flag": "--docx-body", "requires_json": true, "default": false,
            "source": "stored_body_text", "includes_source_sha256": true,
            "expected_source_sha256_flag": "--expect-sha256", "section_name": "Body",
            "validation_order": "source_digest_before_package_inspection_or_decode",
            "revision_view": {
                "flag": "--revision-view", "values": ["accepted", "rejected"], "default": false,
                "scope": "simple_inline_w_ins_w_del_in_body_paragraphs",
                "unsupported_revisions": "fail_entire_extraction",
                "result_field": "revision_view", "writes_source": false
            }
        },
        "pptx_speaker_notes": {"flag":"--include-speaker-notes","requires_json":true,"default":false,"source":"stored_slide_text_with_speaker_notes","part_scope_field":"speaker_notes","includes_source_sha256":true,"expected_source_sha256_flag":"--expect-sha256","raw_notes_validated_before_lossy_normalization":true,"slide_selection": {"flag":"--slides","index_base":1,"source_count_field":"source_slide_count","max_bytes":pptx::MAX_SELECTION_BYTES,"max_terms":pptx::MAX_SELECTION_TERMS,"scope":"output_only_after_full_presentation_admission"}},
        "pdf_sections_only": {"flag":"--sections-only","requires_json":true,"text_representation":"sections_only","expected_source_sha256_flag":"--expect-sha256"},
        "max_workbook_text_bytes": fileforge_core::document::MAX_WORKBOOK_TEXT_BYTES,
        "pdf_only_fields": ["pages", "pages_selected", "needs_ocr", "pdf_type", "pages_needing_ocr"],
        "pdf_page_selection": {"flag":"--pages","requires_json":true,"example":"1,3-5","order":"original","max_spec_bytes":fileforge_core::pdf_text::MAX_PAGE_SELECTION_BYTES},
        "partial_pdf_pages": {"flag":"--allow-partial-pdf-pages","requires_json":true,"default":false,"partial_exit_code":5},
        "read_targets": ["text"],
        "markdown_target": "not_a_read_target_use_convert",
        "local_only": true,
        "rendering_performed": false,
        "ocr_performed": false,
        "network_used": false,
        "external_process_used": false,
        "note": "A successful read means stored text was decoded. It says nothing about visual layout, page geometry or missing pages."
    });
    value["transient_file_exclusion"] = json!({"command":"--include-transient","default_excludes":true,"scope":"leaf_filename_only","batch":"skipped_array_with_reason","single_input":"transient_file_excluded_exit_3","file_operations":"none","reasons":["office_lock_sidecar","fileforge_atomic_staging","temporary_file","system_metadata_file"]});
    value["conversion_targets"] = json!({
        "closed_enum":["xlsx","html","md","csv","tsv"],
        "unsupported_examples":["png","jpeg","webp","gif","pdf","docx","pptx"],
        "plan_unsupported_target":{"diagnostic":"no_conversion_engine","exit_code":3,"outputs":[]},
        "convert_unsupported_target":{"diagnostic":"invalid_arguments","exit_code":2,"outputs":[]},
        "note":"This enum is for structured conversion. See rendering for PDF and page image routes."
    });
    value["rendering"] = render::capabilities();
    value["pdf_slice"] = pdf_slice::capabilities();
    value["pptx_slice"] = pptx_slice::capabilities();
    value["batch_document"] = batch_document::capabilities();
    value["batch_render"] = render::batch::capabilities();
    value["xls_dates"] = json!({
        "command": "xls-dates",
        "from": "xls_biff8",
        "builtin_number_format_ids": fileforge_core::legacy::xls_dates::BUILTIN_FORMATS,
        "date_systems": ["1900", "1904"],
        "raw_serial_preserved": true,
        "cached_numeric_formulas": true,
        "max_date_cells": fileforge_core::legacy::xls_dates::MAX_DATE_CELLS,
        "max_report_bytes": fileforge_core::legacy::xls_dates::MAX_REPORT_BYTES,
        "mcp_available": false
    });
    value["reformat"] = reformat::capabilities();
    value["engine_preflight"] = engine_preflight::capabilities();
    value["pptx_speaker_notes"] = json!({
        "command": "pptx-notes",
        "output": "json_report",
        "representation": "stored_speaker_note_paragraphs_only",
        "index_base": 1,
        "selection_filters_output_only": true,
        "includes_hidden_slides": true,
        "unreferenced_note_parts": {
            "strict": "reject",
            "lossy": "omit_existing_part_with_loss"
        },
        "max_slides": pptx::MAX_SLIDES,
        "max_paragraphs": pptx::MAX_PARAGRAPHS,
        "max_text_bytes": pptx::MAX_OUTPUT_BYTES,
        "max_report_bytes": pptx::MAX_JSON_BYTES,
        "external_relationships_fetched": false,
        "writes_files": false,
        "mcp_available": false
    });
    value["xlsx_named_range"] = json!({
        "command": "extract --format xlsx --name",
        "name_match": "exact_case_sensitive",
        "explicit_sheet_scope": "sheet_local_then_workbook",
        "missing_sheet_scope": "require_unique_name_across_scopes",
        "expression_scope": "one_local_worksheet_static_a1_cell_or_rectangle",
        "sheet_selectors": ["--sheet", "--sheet-index"],
        "conflicts_with_range": true,
        "source_sha256": true,
        "source_hash_scope": "same_bounded_workbook_bytes",
        "expected_source_sha256_flag": "--expect-sha256",
        "cell_pagination": {
            "offset_flag": "--cell-offset",
            "max_cells_flag": "--max-cells",
            "offset_base": 0,
            "max_offset": xlsx::MAX_CELLS,
            "max_cells": xlsx::MAX_NAMED_RANGE_PAGE_CELLS,
            "scope": "selected_sparse_cells",
            "output_only": true,
            "batch": {
                "pages_flag": "--cell-pages",
                "min_pages": 2,
                "max_pages": xlsx::MAX_NAMED_RANGE_PAGES,
                "max_requested_cells": xlsx::MAX_NAMED_RANGE_BATCH_CELLS,
                "report_field": "workbook.selection.cell_pages",
                "workbook_validations": 1
            }
        },
        "formulas_evaluated": false,
        "external_references_followed": false,
        "parsing_scope": "entire_workbook"
    });
    value["office_inventory"] = json!({
        "command": "office-inventory",
        "formats": ["pptx", "xlsx"],
        "coverage": "directory_and_selected_payloads",
        "index_base": 1,
        "max_source_bytes": fileforge_core::ooxml_compat::MAX_COMPAT_INPUT_BYTES,
        "max_metadata_part_bytes": fileforge_core::office_inventory::MAX_METADATA_PART_BYTES,
        "max_metadata_decoded_bytes": fileforge_core::office_inventory::MAX_METADATA_DECODED_BYTES,
        "max_report_bytes": fileforge_core::office_inventory::MAX_REPORT_BYTES,
        "max_slides": pptx::MAX_SLIDES,
        "max_sheets": xlsx::MAX_SHEETS,
        "stored_body_returned": false,
        "worksheet_payloads_read": false,
        "slide_root_visibility_checked": true,
        "xlsx_defined_names": {
            "flag": "--include-defined-names",
            "default": false,
            "always_json": true,
            "local_sheet_index_base": 1,
            "max_names": xlsx::MAX_DEFINED_NAMES,
            "max_name_bytes": xlsx::MAX_DEFINED_NAME_BYTES,
            "max_expression_bytes": xlsx::MAX_DEFINED_NAME_EXPRESSION_BYTES,
            "max_retained_text_bytes": xlsx::MAX_DEFINED_NAMES_TEXT_BYTES,
            "expressions_evaluated": false,
            "references_resolved": false
        },
        "writes_files": false,
        "mcp_available": false
    });
    value["delimited_input"] = json!({
        "command": "extract --format csv|tsv",
        "encodings": ["utf-8", "utf-16le", "utf-16be", "gbk", "gb18030"],
        "delimiters": ["comma", "semicolon", "tab", "pipe"],
        "default_encoding": "utf-8",
        "max_input_bytes": delimited::MAX_INPUT_BYTES,
        "max_decoded_bytes": delimited::MAX_DECODED_BYTES
    });
    value["wechat_export"] = json!({
        "available":cfg!(any(unix,windows)), "command":"wechat-export", "output":"json",
        "source":"explicit_named_desktop_export_zip", "transcript_basenames":["聊天记录.txt","chat history.txt","chat_history.txt"],
        "transcript_encodings":["utf-8","gb18030"], "media_decoded":false,
        "source_sha256":true, "expected_source_sha256":true,
        "max_archive_bytes":fileforge_core::wechat_export::MAX_ARCHIVE_BYTES,
        "max_entry_bytes":fileforge_core::wechat_export::MAX_ENTRY_BYTES,
        "max_entry_compression_ratio":fileforge_core::wechat_export::MAX_ENTRY_RATIO,
        "max_transcripts":fileforge_core::wechat_export::MAX_TRANSCRIPTS,
        "max_transcript_bytes":fileforge_core::wechat_export::MAX_TRANSCRIPT_BYTES,
        "max_decoded_bytes":fileforge_core::wechat_export::MAX_DECODED_BYTES,
        "max_messages":fileforge_core::wechat_export::MAX_MESSAGES,
        "max_report_bytes":fileforge_core::wechat_export::MAX_REPORT_BYTES,
        "content_coverage":"named_transcripts_only", "writes_files":false, "mcp":false
    });
    value["image_measurement"] = json!({
        "available":cfg!(feature="image-processing"), "feature":"image-processing",
        "commands":["image pixel-diff","image dominant-colors","image measure-crop"],
        "source_formats":["png","jpeg","webp","bmp","gif"], "explicit_source_formats_required":true,
        "gif":{"frame_selection":"first_frame_only","frames_decoded":1,"coverage":"in_canvas_first_image_frame"},
        "max_side":4096, "max_pixels_per_source":4194304, "max_input_bytes_per_source":8388608,
        "policy_max_bytes_also_applies":true, "max_grid_per_axis":32, "max_results":1024,
        "max_resampling_intermediate_pixels":4194304,
        "rgb_basis":"srgb_reference_composite_on_white_in_sample_space",
        "pixel_difference":"floor_mean_absolute_rgb_delta_normalized_by_255",
        "dimension_alignment":"explicit_resize_rebuilt_triangle",
        "pixel_diff_defaults":{"grid":8,"top":6}, "dominant_colors_defaults":{"top":5},
        "miwork_comparison":{"flag":"--comparison-profile","value":"miwork","dimension_alignment":"auto_resize_mismatched_rebuilt_triangle"},
        "measured_crop":{"region_flag":"--region","signed_coordinates":true,"partly_out_of_bounds":"clip","empty_intersection":"reject","scale_range":[1,8],"default_scale":1,"upscale_filter":"triangle","max_output_side":4096,"max_output_pixels":4194304,"max_output_bytes":8388608,"publication":"atomic_no_replace_png"},
        "region_coordinates":"zero_based_half_open_oriented_pixels",
        "source_sha256":true, "optional_heatmap":"atomic_no_replace_png",
        "mcp":false, "hard_memory_or_time_bound":false
    });
    value["image_transcode_geometry"] = json!({"available":cfg!(feature="image-processing"),"command":"image transcode","crop":"--crop x,y,width,height (EXIF-oriented visual pixels)","rotate":[90,180,270],"flip":["horizontal","vertical"],"order":["icc_to_srgb","exif_orientation","crop","rotate_clockwise","flip","resize","explicit_jpeg_alpha_compositing","target_encoding"],"target_bytes_compatible":false,"max_geometry_pixels":4194304,"max_geometry_side":4096,"retained_samples_exact":true,"hidden_rgb_preserved":true,"no_overwrite":true,"hard_memory_or_time_bound":false});
    value["image_transcode_resize"] = json!({"available":cfg!(feature="image-processing"),"command":"image transcode","required_pair":["--max-width","--max-height"],"algorithm_flag":"--resize-algorithm","algorithms":["lanczos3","nearest"],"default_algorithm":"lanczos3","source_formats":["png","jpeg","webp"],"target_formats":["png","jpeg","webp"],"max_output_pixels":4194304,"max_output_side":4096,"max_output_bytes":8388608,"source_admission_unchanged":true,"allow_upscale":false,"fit":"inside_box_floor_minimum_one_pixel","order":["source_admission","icc_to_srgb","exif_orientation","optional_crop_rotate_flip","resize","explicit_jpeg_alpha_compositing","target_encoding"],"lossless_resampling":false,"hard_memory_or_time_bound":false});
    value["png_processing"] = json!({"available":cfg!(feature="image-processing"),"feature":"image-processing","command":"image","format":"png","operations":["info","reencode","optimize","rotate","crop","resize"],"subset":"static non-interlaced grayscale/indexed 1/2/4/8-bit and RGB/gray-alpha/RGBA8; tRNS expanded; transforms output RGB/RGBA8 while optimize retains representation; preserve sRGB/gAMA/cHRM/pHYs/tEXt; reject ICC/EXIF/other chunks; cross-format PNG sources remain metadata-free RGB/RGBA8","max_input_bytes":8388608,"max_output_bytes":8388608,"max_side":4096,"max_pixels":4194304,"policy_max_bytes_also_applies":true,"optimization":{"backend":"oxipng","backend_version":"10.2.1","effort_min":0,"effort_max":6,"default_effort":2,"soft_timeout_seconds":5,"no_larger_than_input":true,"quality_parameter":false,"stored_samples_and_color_type_verified":true,"metadata_policy":"preserve_color_text_and_density_swap_density_axes_on_quarter_turn_no_privacy_cleanup","hard_memory_or_time_bound":false},"jpeg":false,"resize":true,"resizing":{"algorithms":["lanczos3","nearest"],"default_algorithm":"lanczos3","fit":"inside_box_floor_minimum_one_pixel","default_allow_upscale":false,"alpha":"lanczos3_linear_light_premultiplied_explicit_or_assumed_srgb_reject_gamma_only","visual_lossless":false},"sanitized":false,"hard_memory_or_time_bound":false});
    value["webp_processing"] = json!({"available":cfg!(feature="image-processing"),"feature":"image-processing","operations":["info","transcode"],"input":"static metadata-free lossy or lossless WebP","output":"pure Rust lossless by default; explicit native modes require native-webp; JPEG quality/sampling/background rejected", "native_webp_available":cfg!(feature="native-webp"), "native_webp_options":{"mode":["lossless","lossy"],"quality":"0..100 (default 75), compression search in lossless mode","effort":"0..6 (default 4)","backend":"webp 0.3.1 / libwebp-sys"},"routes":["png_to_webp","jpeg_to_webp","webp_to_png","webp_to_jpeg","webp_to_webp"],"backend":"image-webp 0.2.4 (pure Rust)","alpha":"lossless verified including hidden RGB; lossy preserves alpha but changes RGB; native may omit redundant opaque alpha","metadata_policy":"reject animation, ICC, EXIF, XMP and unknown chunks","max_input_bytes":8388608,"max_output_bytes":8388608,"max_side":4096,"max_pixels":12582912,"png_source_max_pixels":4194304,"webp_to_png_max_pixels":4194304,"large_image_native_max_effort":4,"large_image_threshold_pixels":4194304,"max_estimated_working_bytes":671088640,"memory_accounting":"admission estimate only, not allocator/OS enforcement","max_encode_work":125829120,"decoder_memory_hint_bytes":201326592,"encoder_calls_per_conversion":1,"verification_decode_calls_per_conversion":1,"no_larger_than_input":false,"color_management":false,"sanitized":false,"hard_memory_or_time_bound":false});
    value["jpeg_processing"] = json!({"available":cfg!(feature="image-processing"),"feature":"image-processing","command":"image","operations":["info","transcode"],"routes":["png_to_jpeg","jpeg_to_jpeg","jpeg_to_png"],"subset":"baseline single-scan or bounded progressive grayscale/YCbCr; JFIF or EXIF sRGB; interleaved initial DC and complete spectral coverage for progressive; EXIF orientation 1..8 applied; EXIF/comments removed; bounded RGB matrix/TRC ICC to sRGB; no restart markers, complex ICC, Adobe or unknown APP metadata","quality":"explicit 1..100; always lossy","sampling":["s444","s420"],"rgba_background":"explicit RGB hex; stored-sample compositing","density":"preserved in JPEG; nontrivial JFIF density/aspect rejected for PNG","max_input_bytes":8388608,"max_output_bytes":8388608,"max_side":4096,"max_pixels":12582912,"max_scans":16,"max_coefficient_storage_bytes":83886080,"max_scan_coefficient_work":201326592,"max_estimated_working_bytes":234881024,"memory_accounting":"admission estimate only, not allocator/OS enforcement","jpeg_output":"baseline_single_scan","png_source_max_pixels":4194304,"jpeg_to_png_max_pixels":12582912,"jpeg_to_webp_max_pixels":12582912,"policy_max_bytes_also_applies":true,"color_management":true,"sanitized":false,"hard_memory_or_time_bound":false,"icc":{"backend":"moxcms 0.7.11","input":"v2/v4 RGB XYZ matrix/TRC display or input profiles","intent":"relative_colorimetric","black_point_compensation":false,"max_profile_bytes":262144,"max_chunks":16,"max_trc_entries":4096,"output":"JPEG embeds canonical sRGB ICC after conversion; PNG/WebP untagged sRGB, consumer must assume sRGB","complex_profiles":"rejected"},"backend":"jpeg-encoder 0.7.1 + strict zune-jpeg 0.5.15; not mozjpeg"});
    value["delimited_xlsx"] = json!({"sheet_name":"Sheet1", "cell_type":"inlineStr", "formulas_generated":false, "type_inference":false, "value_policy":"not_applicable_explicit_text", "source_row_widths_preserved":true, "max_cells":fileforge_core::delimited_xlsx::MAX_CELLS, "max_cell_utf16_units":fileforge_core::delimited_xlsx::MAX_CELL_UTF16_UNITS,"max_xml_bytes":fileforge_core::delimited_xlsx::MAX_XML_BYTES,"max_output_bytes":fileforge_core::delimited_xlsx::MAX_OUTPUT_BYTES,"max_json_bytes":fileforge_core::delimited_xlsx::MAX_JSON_BYTES,"binary_stdout":false,"consumer_compatibility":"limited_not_all_excel_versions", "required_readback":"current_xlsx_parser_and_exact_text_coordinates", "reader_max_input_bytes":xlsx::MAX_INPUT_BYTES, "writer_limits_guaranteed_reachable":false});
    value["conversions"].as_array_mut().unwrap().push(json!({"from":["csv","tsv"],"to":["xlsx"],"explicit_format_required":true,"destination":"file_only","required_file_destination":"experimental_linux_windows_ntfs_or_macos_apfs_atomic_no_replace","binary_stdout":false,"formulas_generated":false,"max_output_bytes":fileforge_core::delimited_xlsx::MAX_OUTPUT_BYTES,"max_json_bytes":fileforge_core::delimited_xlsx::MAX_JSON_BYTES}));
    value["verification"]["routes"].as_array_mut().unwrap().push(json!({"from":["csv","tsv"],"to":["xlsx"],"comparison":"deterministic_zip_bytes","value_policy":"not_applicable_explicit_text"}));
    value["docx_merged_cells"] = json!({"option":"--include-merged-cells","command":"extract --format docx","default":false,"full_report_only":true,"conflicts_with":["--to","--include-pictures","--include-headers-footers"],"elements":["gridSpan","vMerge"],"metadata":"merged_cells","indices":"zero_based_block_row_column","covered_grid_positions":"empty_paragraph_vectors","text_and_markdown":"rectangular_grid_anchor_text_only","markdown_renders_spans":false,"vertical_continuations":"empty_and_same_span_only","cell_budget":"expanded_grid_positions","legacy_hMerge_supported":false,"mcp_available":false});
    value["docx_html_inline_pictures"] = json!({"option":"--include-pictures","command":"convert/verify --format docx --to html","default":false,"representation":"fixed_missing_image_text_markers","image_content_included":false,"source_alt_names_targets_in_html":false,"decoding_or_ocr":false,"scope":"supported_body_inline_drawingml_only","same_full_source_budgets":true});
    value["pptx_support"]["paragraph_spacing"] = json!({"elements":["lnSpc","spcBef","spcAft"],"contexts":"supported_slide_local_paragraph_properties_only","value_encoding":"unsigned_decimal_integer","spcPts_max":158400,"spcPct_max":13200000,"percentage_strings":"unsupported","rendered":false,"inherited":false,"source_budgets_unchanged":true});
    value["docx_support"]["body_paragraph_sections"] = json!({"context":"direct_top_level_body_paragraph_properties_without_story_mode","supported_children":["type","pgSz","pgMar","cols","titlePg","docGrid"],"references":"unsupported","layout_rendered":false,"break_characters_generated":false,"paragraph_order_and_text_preserved":true,"auxiliary_story_extraction_enabled":false,"source_budgets_unchanged":true,"older_final_section_and_explicit_story_validation_unchanged":true});
    value["docx_support"]["custom_tab_stops"] = json!({"context":"direct_paragraph_properties_in_body_tables_and_enabled_stories","position_encoding":"optional_minus_then_decimal_digits_twips","position_min":-31680,"position_max":31680,"range_scope":"supported_word_implementation_subset_not_all_schema_integers","stored_tab_characters_preserved":true,"positions_alignment_leaders_rendered":false,"style_inheritance_resolved":false,"source_budgets_unchanged":true});
    value["text_search"] = json!({"command":"search-text", "matching":"exact_case_sensitive_overlapping_utf8_literal", "default_scan_bytes":fileforge_core::text_search::DEFAULT_SCAN_BYTES,"max_scan_bytes":fileforge_core::text_search::MAX_SCAN_BYTES,"max_literal_bytes":fileforge_core::text_search::MAX_LITERAL_BYTES,"max_results":fileforge_core::text_search::MAX_RESULTS,"chunk_bytes":fileforge_core::text_search::CHUNK_BYTES,"max_report_bytes":fileforge_core::text_search::MAX_JSON_BYTES,"literal_echoed":false,"source_snippets":false,"whole_file_size_limit":"max_bytes","entire_source_validated":false,"stable_snapshot":false,"scan_continuation":"next_offset_overlaps_at_most_literal_bytes_minus_one","result_continuation":"first_omitted_match_start_if_truncated"});
    value["text_window"] = json!({"command":"read-text", "default_length":fileforge_core::text_window::DEFAULT_LENGTH,"max_length":fileforge_core::text_window::MAX_LENGTH,"max_lookahead_bytes":3,"max_json_bytes":fileforge_core::text_window::MAX_JSON_BYTES,"whole_file_size_limit":"max_bytes_even_for_small_window","entire_source_validated":false,"stable_snapshot":false,"offset_unit":"physical_source_bytes_including_bom","initial_bom":"remove_one_only_at_offset_zero","human_output":"ascii_escaped_report","file_output":false});
    value["plain_text"] = json!({"explicit_format":"text", "extraction":"complete_report_document_text", "non_json":"ascii_escaped_json_not_raw_text", "targets":["html","md"], "initial_bom":"remove_at_most_one_and_record_loss", "newline_normalization":false, "ascii_controls":"reject_except_tab_cr_lf", "encoding_guessing":false, "max_input_bytes":plain_text::MAX_INPUT_BYTES, "max_extraction_json_bytes":plain_text::MAX_EXTRACTION_JSON_BYTES, "max_output_bytes":plain_text::MAX_OUTPUT_BYTES, "max_json_bytes":plain_text::MAX_JSON_BYTES});
    value["conversions"].as_array_mut().unwrap().push(json!({"from":["text"],"to":["html","md"],"explicit_format_required":true,"destination":"stdout","optional_file_destination":"experimental_linux_windows_ntfs_or_macos_apfs_atomic_no_replace","max_output_bytes":plain_text::MAX_OUTPUT_BYTES,"max_json_bytes":plain_text::MAX_JSON_BYTES}));
    value["verification"]["routes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"from":["text"],"to":["html","md"]}));
    value["pdf_inspection"] = pdf_header_capability();
    value["pdf_extraction"] = pdf_extraction_capability();
    value["conversions"].as_array_mut().unwrap().push(json!({
        "from": ["docx"],
        "to": ["html"],
        "optional_include_pictures": "fixed_missing_image_markers_only",
        "optional_include_merged_cells": "html_rowspan_colspan",
        "max_html_colspan": docx_html::MAX_HTML_COLSPAN,
        "explicit_format_required": true,
        "representation": "stored_body_structure_not_visual_fidelity",
        "rendering_performed": false,
        "active_links": false,
        "external_resources": false,
        "max_output_bytes": docx_html::MAX_HTML_BYTES,
        "max_json_bytes": docx_html::MAX_JSON_BYTES,
        "destination": "stdout",
        "optional_file_destination": "experimental_linux_windows_ntfs_or_macos_apfs_atomic_no_replace"
    }));
    value["verification"]["routes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"from":["docx"], "to":["html"], "include_pictures":"same_as_conversion", "include_merged_cells":"same_as_conversion"}));
    value["conversions"].as_array_mut().unwrap().push(json!({"from":["pptx"], "to":["html"], "explicit_format_required":true, "optional_slides":true, "selection_scope":"after_full_presentation_admission_not_privacy_boundary", "representation":"slide_local_structure_not_visual_fidelity", "source_order_preserved":true, "hidden_and_blank_slides_included":true, "rendering_performed":false, "active_links":false, "external_resources":false, "max_output_bytes":pptx_html::MAX_HTML_BYTES, "max_json_bytes":pptx_html::MAX_JSON_BYTES, "destination":"stdout", "optional_file_destination":"experimental_linux_windows_ntfs_or_macos_apfs_atomic_no_replace"}));
    value["conversions"].as_array_mut().unwrap().push(json!({"from":["pptx"], "to":["md"], "explicit_format_required":true, "optional_slides":true, "source_order_preserved":true, "hidden_and_blank_slides_included":true, "representation":"fenced_paragraphs_and_escaped_gfm_tables", "markdown_dialect":"commonmark_with_gfm_tables", "selection_scope":"after_full_presentation_admission_not_privacy_boundary", "rendering_performed":false, "prompt_injection_sanitized":false, "active_source_links":false, "max_output_bytes":pptx_markdown::MAX_OUTPUT_BYTES, "max_json_bytes":pptx_markdown::MAX_JSON_BYTES, "destination":"stdout", "optional_file_destination":"experimental_linux_windows_ntfs_or_macos_apfs_atomic_no_replace"}));
    value["verification"]["routes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"from":["pptx"], "to":["html", "md"], "optional_slides":true}));
    value["conversions"].as_array_mut().unwrap().push(json!({"from":["xlsx"], "to":["html"], "explicit_format_required":true, "all_sheets_required":true, "scope":"all_worksheets_including_hidden_and_very_hidden", "optional_range":true, "max_total_rectangular_cells":xlsx_html::MAX_TOTAL_CELLS, "max_output_bytes":xlsx_html::MAX_OUTPUT_BYTES, "max_json_bytes":xlsx_html::MAX_JSON_BYTES, "destination":"stdout", "optional_file_destination":"experimental_linux_windows_ntfs_or_macos_apfs_atomic_no_replace", "formula_calculation":false, "missing_selected_formula_caches":"reject"}));
    value["conversions"].as_array_mut().unwrap().push(json!({"from":["csv","tsv"], "to":["md"], "explicit_format_required":true, "rectangular_padding":"lossy_with_original_row_widths_in_metadata", "source_header_inferred":false, "max_rectangular_cells":delimited_markdown::MAX_RECTANGULAR_CELLS, "max_output_bytes":delimited_markdown::MAX_OUTPUT_BYTES, "max_json_bytes":delimited_markdown::MAX_JSON_BYTES, "default_value_policy":"reject_formula_like", "preserve_policy":"explicit_with_warning", "prompt_injection_sanitized":false, "destination":"stdout", "optional_file_destination":"experimental_linux_windows_ntfs_or_macos_apfs_atomic_no_replace"}));
    value["verification"]["routes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"from":["csv","tsv"],"to":["md"],"value_policy":"same_as_conversion"}));
    value["xlsx_markdown"] = json!({"command":"convert/verify --format xlsx --to md --sheet NAME|--sheet-index N", "dialect":"gfm", "explicit_single_sheet":true, "all_sheets_supported":true, "optional_range":true, "includes_selected_hidden_sheets":true, "range_privacy_boundary":false, "source_header_inferred":false, "active_source_links":false, "prompt_injection_sanitized":false, "formula_execution":false, "default_value_policy":"reject_formula_like", "preserve_policy":"explicit_with_warning", "max_output_bytes":xlsx_table::MAX_OUTPUT_BYTES});
    value["xlsx_all_sheets_markdown"] = json!({"option":"--all-sheets", "command":"convert/verify --format xlsx --to md --all-sheets", "includes_hidden_and_very_hidden":true, "includes_empty_sheets":true, "range_privacy_boundary":false, "default_value_policy":"reject_formula_like", "max_total_rectangular_cells":xlsx_markdown::MAX_TOTAL_CELLS, "max_output_bytes":xlsx_markdown::MAX_OUTPUT_BYTES, "max_json_bytes":xlsx_markdown::MAX_JSON_BYTES, "prompt_injection_sanitized":false});
    value["conversions"].as_array_mut().unwrap().push(json!({"from":["xlsx"],"to":["md"],"all_sheets_required":true,"optional_range":true,"value_policy":"uniform_across_all_sheets","includes_hidden_and_very_hidden":true,"max_total_rectangular_cells":xlsx_markdown::MAX_TOTAL_CELLS,"max_output_bytes":xlsx_markdown::MAX_OUTPUT_BYTES,"max_json_bytes":xlsx_markdown::MAX_JSON_BYTES,"destination":"stdout","optional_file_destination":"experimental_linux_windows_ntfs_or_macos_apfs_atomic_no_replace"}));
    value["verification"]["routes"].as_array_mut().unwrap().push(json!({"from":["xlsx"],"to":["md"],"all_sheets":true,"optional_range":true,"value_policy":"same_as_conversion"}));
    value["xlsx_all_sheets_html"] = json!({"option":"--all-sheets", "command":"convert --format xlsx --to html --all-sheets", "verification":true, "default":false, "includes_hidden_and_very_hidden":true, "includes_empty_sheets":true, "sheet_order":"workbook_source_order", "range_scope":"all_sheets_after_full_workbook_parse_not_privacy_boundary", "conflicts_with":["--sheet","--sheet-index","--value-policy"], "max_total_rectangular_cells":xlsx_html::MAX_TOTAL_CELLS, "max_output_bytes":xlsx_html::MAX_OUTPUT_BYTES, "max_json_bytes":xlsx_html::MAX_JSON_BYTES, "rendering_performed":false, "calculation_performed":false});
    value["verification"]["routes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"from":["xlsx"], "to":["html"], "all_sheets":true, "optional_range":true}));
    value["pptx_image_export"] = json!({"command":"extract-image", "format":"pptx", "image_formats":["png", "jpeg_baseline_single_scan"], "image_format":"png_or_baseline_jpeg", "selection":"original_one_based_picture_index", "output":"explicit_single_file_only", "structure_checked":true, "image_decoded":false, "pixel_data_validated":false, "sanitized":false, "max_image_bytes":fileforge_core::pptx_image::MAX_IMAGE_BYTES, "max_png_metadata_bytes":fileforge_core::pptx_image::MAX_METADATA_BYTES, "max_png_chunks":fileforge_core::pptx_image::MAX_CHUNKS, "max_dimension":fileforge_core::pptx_image::MAX_DIMENSION, "max_pixels":fileforge_core::pptx_image::MAX_PIXELS, "max_report_bytes":fileforge_core::pptx_image::MAX_REPORT_BYTES});
    value["pptx_image_export"]["jpeg"] = json!({"coding":"8bit_baseline_single_frame_single_scan_no_restarts", "max_markers":fileforge_core::jpeg_structure::MAX_MARKERS, "max_metadata_bytes":fileforge_core::jpeg_structure::MAX_METADATA_BYTES, "entropy_data_validated":false, "metadata_interpreted":false});
    value["docx_inline_pictures"] = json!({"option":"--include-pictures", "default":false, "conflicts_with":["--to", "--include-headers-footers"], "scope":"body_inline_drawingml_only", "order":"source_xml_not_visual", "offsets":"paragraph_local_half_open_utf8_bytes_of_generated_marker", "max_pictures":docx::images::MAX_PICTURES, "max_reference_metadata_bytes":docx::images::MAX_METADATA_BYTES, "max_total_xml_nodes":docx::stories::MAX_TOTAL_XML_NODES, "image_payload_verified":false, "image_decoded":false, "export_command":"extract-image --format docx --picture N --output-root DIR --output LEAF"});
    value["pptx_image_export"]["source_formats"] = json!(["pptx", "docx"]);
    value["pptx_image_export"]["default_source_format"] = json!("pptx");
    value["docx_header_footer_stories"] = json!({
        "option":"--include-headers-footers", "default":false, "conflicts_with":["--to"],
        "representation":"separate_stored_stories_with_source_references", "body_outputs_unchanged":true,
        "page_or_section_application_computed":false, "external_relationships_fetched":false,
        "max_unique_parts":docx::stories::MAX_STORY_PARTS, "max_references":docx::stories::MAX_STORY_REFERENCES,
        "max_total_xml_nodes":docx::stories::MAX_TOTAL_XML_NODES,
        "max_reference_metadata_bytes":docx::stories::MAX_STORY_METADATA_BYTES,
        "content_budgets":"shared_with_body", "part_order":"lexical_package_path",
        "paragraph_styles":"direct_references_with_primary_style_presence_only",
        "max_shared_style_reference_bytes":docx::stories::MAX_STYLE_REFERENCE_BYTES,
        "root_mc_ignorable":"declared_prefix_metadata_only_never_skips_content",
        "max_ignorable_bytes":docx::stories::MAX_IGNORABLE_BYTES,
        "max_ignorable_prefixes":docx::stories::MAX_IGNORABLE_PREFIXES,
        "stored_complex_fields":["PAGE","NUMPAGES"], "field_execution":false,
        "field_scope":"auxiliary_stories_only_same_paragraph_no_nesting",
        "max_fields":docx::fields::MAX_FIELDS, "max_instruction_bytes":docx::fields::MAX_INSTRUCTION_BYTES,
        "max_total_field_metadata_bytes":docx::fields::MAX_FIELD_METADATA_BYTES,
        "field_cache_freshness":"unknown"
    });
    value["docx_table_formatting"] = json!({
        "accepted_containers": ["tblBorders", "tcBorders", "tblCellMar", "tcMar"],
        "interpretation": "admitted_declarations_ignored_in_text_and_markdown",
        "rendered": false, "margins": "explicit_dxa_integer_0_to_31680_only",
        "border_sizes": "integer_0_to_96", "border_spacing": "integer_0_to_31",
        "unknown_nodes_or_attributes": "rejected", "budget": "existing_source_wide_xml_and_docx_limits"
    });
    value["docx_layout_breaks"] = json!({
        "source_types": ["page", "column"], "text_replacement": "LF",
        "metadata": "document.layout_breaks", "max_occurrences": docx::MAX_LAYOUT_BREAKS,
        "offset_scope": "zero_based_utf8_bytes_in_paragraph_text_at_replacement_lf",
        "paragraph_index": "zero_based_including_table_cell_paragraphs",
        "actual_pagination_computed": false, "column_layout_computed": false
    });
    value["docx_selected_output"] = json!({
        "command":"extract --format docx --to text|md",
        "targets":["text","md"],"default_without_to":"full_extraction_report",
        "representation":"stored_body_text_in_xml_order","rendering_performed":false,
        "generated_list_labels":false,"effective_styles_computed":false,
        "omitted_metadata":["blocks","hyperlink_targets","numbering_and_style_declarations","layout_breaks"],
        "markdown":"escaped_text_and_html_tables_not_live_links",
        "raw_stdout":"exact_utf8_artifact_bytes","raw_warnings_and_digest":"stderr",
        "json_fields":{"target":"output_format","text":"text","md":"markdown","digest":"output_sha256"},
        "failure_content":null,"max_output_bytes":docx::MAX_OUTPUT_BYTES,
        "max_json_bytes":docx::MAX_JSON_BYTES,
        "optional_file_output":{"paired_flags":["--output-root","--output"],"requires_to":true,"content_in_report":false,"metadata_field":"conversion","digest_field":"publication.sha256","policy":"same_as_file_publication"}
    });
    value["pptx_support"]["hyperlinks"] = json!({"metadata":"slides[].hyperlinks","context":"direct_slide_local_text_run_click_only","relationship_type":"hyperlink","target_mode":"External","targets":"untrusted_inert_raw_strings_may_contain_secrets","targets_fetched":false,"targets_executed":false,"url_safety_checked":false,"active_output_links":false,"target_metadata_in_text_html_markdown":false,"unused_relationships":"rejected","internal_navigation":"unsupported","max_occurrences":pptx::MAX_HYPERLINKS,"max_copied_metadata_bytes":pptx::MAX_HYPERLINK_METADATA_BYTES,"budgets_before_slide_selection":true});
    value["pptx_cached_fields"] = json!({
        "scope": "slide_local_stored_cache_only", "types": ["slidenum", "datetime1", "datetime2", "datetime3", "datetime4", "datetime5", "datetime6", "datetime7", "datetime8", "datetime9", "datetime10", "datetime11", "datetime12", "datetime13"],
        "metadata": "slides[].cached_fields", "max_occurrences": pptx::MAX_CACHED_FIELDS,
        "paragraph_index": "zero_based_per_slide_including_table_cell_paragraphs",
        "span": "half_open_utf8_bytes_in_paragraph_text", "values_evaluated": false,
        "cache_freshness_verified": false, "inherited_fields_resolved": false
    });
    value["pptx_slide_selection"] = json!({
        "flag":"--slides", "syntax":"1,3-5", "indices":"one_based_original",
        "output_order":"source_order", "duplicates_and_overlaps":"rejected",
        "parsing_scope":"full_presentation", "full_source_core_budgets_before_filtering":true,
        "emitted_json_budget":"after_selection", "includes_selected_hidden_and_blank_slides":true,
        "picture_indices":"original_global_occurrence", "max_expression_bytes":pptx::MAX_SELECTION_BYTES,
        "max_terms":pptx::MAX_SELECTION_TERMS,
        "summary_fields":{"default":"presentation.selection","text_json":"selection","file_receipt":"conversion.selection"}
    });
    value["pptx_selected_output"] = json!({
        "command":"extract --format pptx --to text",
        "targets":["text"],"default_without_to":"full_extraction_report",
        "representation":"slide_local_stored_text_and_generated_markers",
        "includes_hidden_and_blank_slides":true,"rendering_performed":false,
        "complete_presentation_content":false,"markdown_supported":false,
        "omitted_metadata":["structured_slides","paragraph_and_table_blocks","picture_references","picture_names_titles_and_alt_descriptions","cached_fields","hyperlink_targets_and_spans"],
        "plain_text_markers":"generated_slide_and_picture_markers_not_picture_alt_text",
        "raw_stdout":"exact_utf8_artifact_bytes","raw_warnings_and_digest":"stderr",
        "json_fields":{"target":"output_format","text":"text","digest":"output_sha256"},
        "failure_content":null,"max_output_bytes":pptx::MAX_OUTPUT_BYTES,
        "max_json_bytes":pptx::MAX_JSON_BYTES,
        "optional_file_output":{"paired_flags":["--output-root","--output"],"requires_to":true,"content_in_report":false,"metadata_field":"conversion","digest_field":"publication.sha256","policy":"same_as_file_publication"}
    });
    value["document_navigation"] = json!({
        "formats": ["docx"],
        "outline_command": "document-outline",
        "block_command": "document-blocks",
        "unit_kind": "body_block",
        "index_base": 1,
        "max_outline_entries": docx::navigation::MAX_OUTLINE_ENTRIES,
        "max_window_blocks": docx::navigation::MAX_WINDOW_BLOCKS,
        "max_window_block_payload_bytes": docx::navigation::MAX_WINDOW_BYTES,
        "continuation_input_sha256_flag": "--expect-sha256",
        "selection_scope": "after_bounded_package_and_body_admission",
        "physical_pagination": false,
        "cached_pagination_basis": "cached_producer"
    });
    value["document_info"] = json!({
        "command": "document-info",
        "formats": ["pdf"],
        "pagination_basis": "verified_page_tree",
        "metadata_decodes_page_content": false,
        "source_sha256_flag": "--sha256",
        "whole_input_buffered": true,
        "max_input_bytes": pdf_text::MAX_INFO_INPUT_BYTES,
        "max_pages": pdf_text::MAX_PAGES,
        "sample_pages_flag": "--sample-pages",
        "max_sample_pages": pdf_text::MAX_INFO_SAMPLE_PAGES,
        "source_text_returned": false
    });
    value["mcp"] = json!({
        "experimental":true,"build_feature":"mcp","enabled":cfg!(feature = "mcp"),
        "command":"serve mcp","transport":"stdio_json_rpc","explicit_root_required":true,
        "document_tool":"fileforge_document",
        "document_info_tool":"fileforge_document_info",
        "client_root_expansion":false,"read_only":true,"max_launch_input_bytes":DEFAULT_MAX_BYTES,
        "stdout":"protocol_only","json_flag_supported":false
    });
    value["file_publication"] = json!({
        "experimental":true, "implemented_platforms":["linux","windows","macos"],
        "current_platform_implemented":cfg!(any(target_os = "linux", target_os = "macos", windows)),
        "runtime_support":"not_probed_requires_supported_kernel_filesystem_and_permissions",
        "command":"convert", "commands":["convert","extract --format docx --to text|md","extract --format pptx --to text"], "paired_flags":["--output-root","--output"],
        "leaf_only":true,"overwrite":false,"report_contains_content":false,
        "filesystem_allowlist":{"linux":["ext-family","xfs","btrfs","tmpfs"],"windows":["local_ntfs"],"macos":["local_apfs_ownership_enforced"]},
        "durability":{
            "linux":"file_and_directory_sync_not_persistence_guarantee",
            "windows":"file_sync_then_published_not_durable_directory_sync_unconfirmed",
            "macos":"file_sync_then_published_not_durable_directory_crash_durability_unconfirmed"
        },
        "windows_successful_publication_exit_code":1,
        "macos_successful_publication_exit_code":1,
        "macos_root_requirements":{
            "effective_user_owned":true,"group_other_writable":false,
            "extended_acl_entries":false,"symlink_components":false,
            "mount_ignores_ownership":false,
            "same_uid_privileged_actors_and_permission_changes":"outside_threat_model"
        },
        "macos_staging":"named_private_0700_directory_and_0600_file_cleanup_best_effort_no_crash_janitor",
        "windows_staging":"exclusive_named_delete_on_close_inherits_trusted_root_acl",
        "publication_unknown":"published_and_byte_count_null_no_digest_reconcile_before_further_action",
        "network_filesystems":"rejected",
        "persistence_guaranteed":false,
        "unsupported_platforms":"fail_closed_no_fallback"
    });
    value["conversions"].as_array_mut().expect("static conversion array").push(json!({
        "from":["csv","tsv"],"to":["csv","tsv"],"explicit_format_required":true,
        "destination":"stdout","optional_file_destination":"experimental_linux_windows_ntfs_or_macos_apfs_atomic_no_replace",
        "encoding":"utf-8","bom":false,"record_ending":"crlf",
        "quoting":"all_fields_double_quotes","ragged_rows":"preserved",
        "same_dialect_normalization":true,"all_source_cells_are_strings":true,
        "default_value_policy":"reject_formula_like","preserve_policy":"explicit_with_warning",
        "negative_numeric_text_requires_preserve":true,"embedded_field_newlines":"unchanged",
        "max_output_bytes":delimited_table::MAX_OUTPUT_BYTES,
        "max_json_bytes":delimited_table::MAX_JSON_BYTES
    }));
    value["verification"]["routes"][0]["to"] = json!(["csv", "tsv", "html"]);
    value["features"]
        .as_array_mut()
        .expect("static feature array")
        .push(json!("bounded_csv_tsv_reencoding"));
    value["conversion_output_hash"] = json!({
        "algorithm":"sha256",
        "scope":"exact_converted_content_utf8_bytes_not_json_framing",
        "stdout_json_field":"output_sha256",
        "file_receipt_field":"publication.sha256",
        "raw_stdout_digest_channel":"stderr_after_successful_write_and_flush",
        "prepublication_failure_digest":false,
        "published_not_durable_retains_digest":true,
        "authenticity_or_durability_guarantee":false
    });
    emit(&value, as_json, "Render trusted Office/PDF pages with the separate render command and configured local executables. See render --help.\nImplemented: prefix and bounded ZIP metadata inspection, OOXML family candidates, read-only planning, bounded inspection batch, JSON reports.\nPDF inspection reports header declaration evidence only in input.pdf_header; no PDF text extraction, rendering, document validation or safety scan. Inspection is implemented on Unix and Windows. Windows requires drive-letter roots and rejects reparse points and alternate data streams; network-backed filesystems are unverified. Prefer relative input paths. Inspect does not validate ZIP payloads, CRCs, XML or relationships. OOXML candidates do not confirm exact Office subtypes. search-text streams at most 16 MiB for exact overlapping UTF-8 literals, emits bounded offset matches only and validates the entire scan range even when result limits are reached; not regex or a stable snapshot. Literal CLI arguments may be locally visible. read-text provides bounded local UTF-8 byte windows up to 1 MiB with at most 3 lookahead bytes; explicit max-bytes still bounds entire file size. Unread bytes are unvalidated, pagination is not a stable snapshot, and human output is ASCII-escaped. Explicit text extraction reads complete bounded UTF-8, removes one initial BOM with metadata, preserves CR/LF, and rejects ASCII controls except TAB/CR/LF. Non-JSON output is an ASCII-escaped JSON report; convert/verify --format text --to html|md uses escaped pre/code or a bounded Markdown fence, not prompt-injection sanitization. CSV/TSV UTF-8 table extraction is available with an explicit dialect and hard limits. Explicit XLSX subset extraction preserves stored cells, normal formula text, shared anchors/followers and array anchors/ranges/members. Merged ranges are metadata only; stored cells are not filled or altered. Number formats are declarations only, not effective formats; inheritance and locale are unresolved, with no display rendering or date-serial conversion. Formula caches may be absent or stale. No formula translation, calculation or rendering is performed. Optional inspect --sha256 streams a complete-input hash within --max-bytes; concurrent file changes are not prevented. DOCX extract --to text|md selects exact UTF-8 text/escaped Markdown output; blocks, hyperlink targets and numbering/style metadata are omitted. Default extraction remains the full report. Raw output sends warnings and SHA-256 to stderr; JSON uses output_format plus text/markdown and output_sha256. Paired output flags publish the selected artifact with the same experimental platform/root/no-overwrite restrictions as convert. Explicit DOCX extraction preserves stored body paragraphs and simple rectangular tables in XML order, not rendered/visible text. Styles and visibility are unresolved; inherited hidden text may be included. Numbering and primary-style declarations are metadata only; effective styles and list counters are not computed, and list labels are not generated. Unsupported objects, revisions, fields, notes, headers and footers fail the entire extraction. Markdown escapes source text and uses HTML tables. Hyperlink targets are untrusted inert metadata, never fetched, safety-checked or emitted as live Markdown links; anchors are unresolved. DOCX HTML --include-pictures explicitly accepts supported body-inline references as fixed missing-image markers; no image pixels, source alt/name/URL, decoding or visual reconstruction, default still rejects pictures. DOCX body to standalone offline HTML conversion is available with convert --format docx --to html: escaped paragraphs/tables only, no active links, external resources, pagination, styles or numbering reconstruction; not visual fidelity. CSV/TSV to file-only explicit-text XLSX (fixed Sheet1, no formulas, consumer/copy-paste risks), CSV/TSV/HTML/Markdown and selected XLSX sheet to CSV/TSV/HTML conversion are available. Delimited Markdown pads ragged rows with empty cells (lossy; row_widths retained in metadata), uses generated labels and escaped GFM cells; source text remains untrusted, not prompt-injection sanitized. Delimited re-encoding preserves decoded strings and ragged rows, quotes every field, emits UTF-8 without BOM and CRLF records, and retains embedded field newlines. Every delimited source cell is text, so negative numeric text also requires explicit preserve. XLSX single-sheet Markdown uses generated column labels and escaped GFM cells, not prompt-injection sanitization; default text-value screening still applies. XLSX requires an explicit sheet, or --all-sheets for HTML/Markdown including hidden/veryHidden and empty sheets; optional range is not a privacy boundary. Stored values only, no recalculation; absent formula caches fail. CSV/TSV rejects recognized formula-like text by default; explicit preserve retains injection risk. Stdout by default. Paired --output-root DIR --output LEAF enables experimental atomic no-replace files on allowlisted Linux filesystems, Windows local NTFS or macOS local APFS; supported kernel/filesystem/permissions required. Windows and macOS successful publication returns published_not_durable and exit 1: file sync completed but directory durability is unconfirmed. Windows staging is exclusively held, named, and inherits the trusted root ACL. macOS requires an effective-user-owned root with no group/other write permission, no extended ACL entries, no symlink components, and a mount that enforces ownership. Same-UID or privileged interference and permission changes are outside its threat model. macOS named staging uses a private 0700 directory and 0600 file; cleanup is best effort with no crash janitor. Network filesystems and other platforms fail closed. Unknown publication outcomes require reconciliation, not retry or deletion. File mode emits metadata, not converted content. Conversion SHA-256 identifies exact UTF-8 artifact bytes, not JSON framing or source authenticity. JSON reports use output_sha256; published file receipts use publication.sha256, including unconfirmed durability. Raw stdout remains the artifact; its digest goes to stderr after write and flush. Sync completion does not guarantee persistence on volatile storage. DOCX --include-pictures explicitly admits body-inline references with generated markers in a full report only, conflicting with --to/--include-headers-footers. extract-image --format docx exports one admitted body-inline original image; source defaults to pptx. PPTX extract-image exports one original PNG or limited baseline JPEG by --picture index to mandatory --output-root/--output only; structural checks without pixel decoding or sanitization. PPTX to offline HTML also supports --slides, source-order sections with hidden markers and fixed missing-image placeholders, without visual restoration. PPTX convert --to md produces fenced paragraphs and escaped GFM tables with no active source links, not trusted or prompt-injection sanitized content. Verify supports DOCX/PPTX to HTML and PPTX to Markdown with the same options. Verify checks exact regenerated bytes for explicit CSV/TSV to CSV/TSV/HTML and selected XLSX to CSV/TSV/HTML routes, not semantic equivalence or Office validation; read-only, no generated content, mismatch exit 6. PPTX extraction provides slide-local stored paragraphs, simple tables and untrusted PNG/JPEG picture references, including hidden/blank slides, without payload verification, decoding, OCR, image export, template text inheritance or rendering; unsupported slide-local content fails entirely. PPTX extract --to text selects exact UTF-8 slide-local text with generated slide/picture markers, including hidden and blank slides; structured slides/blocks and picture-reference names, titles and alt descriptions are omitted. PPTX Markdown is available via convert --format pptx --to md (not extract --to md); source content remains untrusted, not prompt-injection sanitized. Optional --slides 1,3-5 filters after full presentation validation and core budgets; source order and original slide/picture indices are retained. Raw warnings and SHA-256 go to stderr; JSON uses output_format, text and output_sha256. Paired output flags use the same experimental publication restrictions and metadata-only receipts as convert.")?;
    Ok(0)
}

fn emit_formats(as_json: bool) -> io::Result<u8> {
    let formats = [
        "png",
        "jpeg",
        "gif",
        "webp",
        "pdf",
        "zip",
        "ooxml_word",
        "ooxml_spreadsheet",
        "ooxml_presentation",
        "gzip",
        "ole2",
        "rtf",
        "odf",
        "epub",
        "utf8_text",
    ];
    let value = json!({"pdf_inspection": pdf_header_capability(), "pdf_extraction": pdf_extraction_capability(), "schema_version": SCHEMA_VERSION, "detection": formats, "detection_method": "prefix_and_bounded_zip_metadata", "family_candidates": ["ooxml_word", "ooxml_spreadsheet", "ooxml_presentation"], "metadata_checks": ["zip_directory_and_local_headers"], "extraction_formats": ["text", "csv", "tsv", "xlsx", "docx", "pptx", "pdf", "doc", "xls", "ppt", "odt", "ods", "odp", "rtf", "epub"], "extraction_method": "explicit_format_reader_selection", "text_search_command":"search-text --literal TEXT --offset N --scan-bytes N (bounded offsets only; not a snapshot)", "text_window_command":"read-text --offset N --length N (local UTF-8; full file size limited by max-bytes, not a snapshot)", "pptx_slide_selection": "--slides 1,3-5 (original source order; entire presentation parsed)", "pptx_output_targets": ["text"], "pptx_output_command": "extract --format pptx --to text", "docx_output_targets": ["text", "md"], "docx_output_command": "extract --format docx --to text|md", "docx_merged_cells":"--include-merged-cells (full report only, blank covered grid positions)", "docx_header_footer_stories": "--include-headers-footers (full report only)", "docx_inline_pictures":"extract --include-pictures (full report only, body-inline subset)", "image_export_source_formats":["pptx","docx"], "xlsx_all_sheets_html":"convert/verify --format xlsx --to html --all-sheets (includes hidden/veryHidden)", "render_command": "render", "reformat_command": "reformat", "conversion_targets_scope": "convert_only_not_render_reformat_or_image", "conversion_input": ["text", "csv", "tsv", "xlsx", "docx", "pptx"], "delimited_conversion_output":["csv","tsv","html","md","xlsx"], "xlsx_binary_output":"CSV/TSV only; mandatory output-root/output, metadata-only receipt", "xlsx_conversion_output":["csv","tsv","html","md"], "pptx_conversion_output": ["html", "md"], "docx_conversion_output": ["html"], "docx_html_inline_picture_option":"--include-pictures (fixed missing-image markers only)", "conversion_output": ["csv", "tsv", "html", "md", "xlsx"], "verification": "exact_generated_bytes_for_explicit_conversion_routes_only", "validation": [], "unknown_fallback": true});
    emit(
        &value,
        as_json,
        &format!(
            "Detection labels: {}\nPDF inspection reports header declaration evidence only in input.pdf_header; no PDF text extraction, rendering, document validation or safety scan.\nPDF extraction is separate: extract --format pdf --to text|md for stored text; add --pdf-tables to the full JSON report to read a subset of ruled tables.\nOOXML labels are family candidates based on bounded ZIP metadata, not confirmed Office subtypes.\nText search: search-text returns bounded exact literal match offsets for read-text; max 16 MiB scan, no snippets, not whole-file validation or a snapshot. Text windows: read-text with physical byte offset/length, whole-file max-bytes enforced; only local UTF-8 validated, no stable snapshot. Text extraction: complete bounded UTF-8 with one initial BOM removed; no encoding guessing, ASCII controls except TAB/CR/LF rejected. Non-JSON is an escaped report; text convert/verify supports HTML/Markdown, not prompt-injection sanitization.\nCSV/TSV extraction: explicit dialect and encoding (UTF-8 by default), bounded.\nXLSX extraction: bounded stored-cell subset, no calculation or rendering.\nDOCX extraction: optional --include-headers-footers adds separate stored stories to the full report only, never computes pagination. Bounded stored-body-text subset, unresolved styles/visibility/list labels, no rendering; unsupported content fails entirely. Optional --to text|md selects only text/escaped Markdown, omits structured metadata, and supports paired experimental --output-root/--output publication.\nPPTX extraction: slide-local stored paragraphs/tables and untrusted PNG/JPEG picture references, no payload verification, decoding, OCR, image export, template text inheritance or rendering. Optional --to text selects exact UTF-8 text with generated slide/picture markers, omitting structured slide/paragraph/table and picture-reference metadata; PPTX Markdown uses convert --format pptx --to md, not extract --to md. Optional --slides 1,3-5 retains source order and original indices after full presentation parsing. Paired experimental output flags use the same publication restrictions and metadata-only receipts.\nConversion: CSV/TSV to one XLSX Sheet1 of explicit text cells requires output flags; no formulas/type inference, no binary stdout. Consumer interpretation and later copying/export can change text safety. DOCX body (optional --include-pictures gives fixed missing-image markers, never pixels/alt/names/URLs) or PPTX slide-local text to offline HTML (not visual fidelity; PPTX supports --slides); explicit CSV/TSV or selected XLSX sheet to CSV/TSV/HTML/Markdown; delimited Markdown pads ragged rows and retains row_widths only in metadata; XLSX --all-sheets HTML/Markdown includes hidden/veryHidden/empty sheets and supports verify, range is not a privacy boundary; stdout by default, optional experimental no-replace output files on allowlisted Linux filesystems, Windows local NTFS or owner-controlled macOS local APFS (no group/other writes, extended ACL entries or ownership-ignoring mounts). Windows/macOS publication reports unconfirmed directory durability with exit 1. Page images and PDF: render with an explicit local backend; PPTX/PPT to PNG/JPG is supported through the configured backend, all pages by default. Editable document routes: reformat. These routes are separate from convert target names; consult capabilities.rendering/reformat. Optional bitmap processing: image. Full binary structural/payload validation by inspect: none",
            formats.join(", ")
        ),
    )?;
    Ok(0)
}

fn run(cli: Cli) -> io::Result<u8> {
    if matches!(
        cli.command,
        Command::Serve {
            command: ServeCommand::Mcp
        }
    ) {
        if !cli.root_explicit {
            eprintln!("invalid_arguments: MCP requires an explicitly supplied --root (including --root .)");
            return Ok(2);
        }
        if cli.json {
            eprintln!("invalid_arguments: MCP stdout is JSON-RPC protocol; do not use --json");
            return Ok(2);
        }
        if cli.max_bytes > DEFAULT_MAX_BYTES {
            eprintln!("invalid_arguments: MCP --max-bytes must be 1..={DEFAULT_MAX_BYTES}");
            return Ok(2);
        }
        #[cfg(feature = "mcp")]
        {
            return Ok(match fileforge_mcp::serve(&cli.root, cli.max_bytes) {
                Ok(()) => 0,
                Err(error) => {
                    eprintln!("mcp_error: {error}");
                    1
                }
            });
        }
        #[cfg(not(feature = "mcp"))]
        {
            eprintln!(
                "mcp_unavailable: this build does not enable MCP; rebuild with --features mcp"
            );
            return Ok(3);
        }
    }
    match &cli.command {
        Command::Workflow(WorkflowCommand::EnginePreflight(args)) => {
            return emit_local_job(
                engine_preflight::execute(args),
                cli.json,
                engine_preflight::summary,
            );
        }
        Command::Capabilities => return emit_capabilities(cli.json),
        Command::Formats => return emit_formats(cli.json),
        _ => (),
    }
    if let Command::Extract(ExtractArgs {
        format,
        encoding,
        delimiter,
        allow_partial_pdf_pages,
        pdf_tables,
        pages,
        output_root,
        sheet,
        sheet_index,
        range,
        defined_name,
        to,
        slides,
        include_headers_footers,
        include_pictures,
        include_merged_cells,
        ..
    }) = &cli.command
    {
        if *allow_partial_pdf_pages && (!cli.json || !matches!(format, ExtractionFormat::Pdf)) {
            return emit_local_job(
                Err(fileforge_core::Error {
                    code: "invalid_arguments",
                    message: "--allow-partial-pdf-pages requires --json and --format pdf".into(),
                    exit_code: 2,
                }),
                cli.json,
                |_| String::new(),
            );
        }
        if matches!(format, ExtractionFormat::Pdf) && output_root.is_some() {
            return emit_local_job(
                Err(fileforge_core::Error {
                    code: "invalid_arguments",
                    message: "PDF extraction writes to stdout only; --output-root and --output are not supported".into(),
                    exit_code: 2,
                }),
                cli.json,
                |_| String::new(),
            );
        }
        if *pdf_tables && (!cli.json || !matches!(format, ExtractionFormat::Pdf) || to.is_some()) {
            return emit_local_job(
                Err(fileforge_core::Error {
                    code: "invalid_arguments",
                    message: "--pdf-tables requires --json --format pdf without --to".into(),
                    exit_code: 2,
                }),
                cli.json,
                |_| String::new(),
            );
        }
        if pages.is_some() && (!cli.json || !matches!(format, ExtractionFormat::Pdf)) {
            return emit_local_job(
                Err(fileforge_core::Error {
                    code: "invalid_arguments",
                    message: "extract --pages requires --json and --format pdf".into(),
                    exit_code: 2,
                }),
                cli.json,
                |_| String::new(),
            );
        }
        if (encoding.is_some() || delimiter.is_some())
            && !matches!(format, ExtractionFormat::Csv | ExtractionFormat::Tsv)
        {
            return emit_local_job(
                Err(fileforge_core::Error {
                    code: "invalid_arguments",
                    message: "--encoding and --delimiter require --format csv or tsv".into(),
                    exit_code: 2,
                }),
                cli.json,
                |_| String::new(),
            );
        }
        if *include_merged_cells
            && (!matches!(format, ExtractionFormat::Docx)
                || to.is_some()
                || *include_pictures
                || *include_headers_footers)
        {
            let message = "--include-merged-cells requires --format docx and a full report without --to, --include-pictures or --include-headers-footers";
            if cli.json {
                emit(&error_value("invalid_arguments", message, 2), true, "")?;
            } else {
                eprintln!("invalid_arguments: {message}");
            }
            return Ok(2);
        }
        if *include_pictures
            && (!matches!(format, ExtractionFormat::Docx)
                || to.is_some()
                || *include_headers_footers)
        {
            let message = "--include-pictures requires --format docx and a full report without --to or --include-headers-footers";
            if cli.json {
                emit(&error_value("invalid_arguments", message, 2), true, "")?;
            } else {
                eprintln!("invalid_arguments: {message}");
            }
            return Ok(2);
        }
        if *include_headers_footers && (!matches!(format, ExtractionFormat::Docx) || to.is_some()) {
            let message =
                "--include-headers-footers requires --format docx and a full report without --to";
            if cli.json {
                emit(&error_value("invalid_arguments", message, 2), true, "")?;
            } else {
                eprintln!("invalid_arguments: {message}");
            }
            return Ok(2);
        }

        if slides.is_some() && !matches!(format, ExtractionFormat::Pptx) {
            let message = "--slides requires --format pptx";
            if cli.json {
                emit(&error_value("invalid_arguments", message, 2), true, "")?;
            } else {
                eprintln!("invalid_arguments: {message}");
            }
            return Ok(2);
        }
        let target_problem = match (format, to) {
            (ExtractionFormat::Docx, _)
            | (_, None)
            | (ExtractionFormat::Pptx, Some(DocumentTarget::Text))
            | (ExtractionFormat::Pdf, _)
            | (
                ExtractionFormat::Doc
                | ExtractionFormat::Xls
                | ExtractionFormat::Ppt
                | ExtractionFormat::Odt
                | ExtractionFormat::Ods
                | ExtractionFormat::Odp
                | ExtractionFormat::Rtf
                | ExtractionFormat::Epub,
                Some(DocumentTarget::Text),
            ) => None,
            (ExtractionFormat::Pptx, Some(DocumentTarget::Md)) => {
                Some("PPTX extraction supports only --to text")
            }
            (
                ExtractionFormat::Doc
                | ExtractionFormat::Xls
                | ExtractionFormat::Ppt
                | ExtractionFormat::Odt
                | ExtractionFormat::Ods
                | ExtractionFormat::Odp
                | ExtractionFormat::Rtf
                | ExtractionFormat::Epub,
                Some(DocumentTarget::Md),
            ) => Some("Stored-text extraction supports only --to text"),
            _ => Some("extract --to requires --format docx, pptx or pdf"),
        };
        if let Some(message) = target_problem {
            if cli.json {
                emit(&error_value("invalid_arguments", message, 2), true, "")?;
            } else {
                eprintln!("invalid_arguments: {message}");
            }
            return Ok(2);
        }
        if defined_name.is_some() && !matches!(format, ExtractionFormat::Xlsx) {
            return emit_local_job(
                Err(fileforge_core::Error {
                    code: "invalid_arguments",
                    message: "--name requires --format xlsx".into(),
                    exit_code: 2,
                }),
                cli.json,
                |_| String::new(),
            );
        }
        if !matches!(format, ExtractionFormat::Xlsx)
            && (sheet.is_some() || sheet_index.is_some() || range.is_some())
        {
            let message = "--sheet, --sheet-index and --range require --format xlsx";
            if to.is_some() && !cli.json {
                eprintln!("invalid_arguments: {message}");
            } else {
                emit(
                    &error_value("invalid_arguments", message, 2),
                    cli.json,
                    &format!("invalid_arguments: {message}"),
                )?;
            }
            return Ok(2);
        }
    }
    if let Command::Convert {
        include_pictures,
        include_merged_cells,
        format,
        to,
        sheet,
        sheet_index,
        range,
        value_policy,
        slides,
        all_sheets,
        ..
    }
    | Command::Verify {
        include_pictures,
        include_merged_cells,
        format,
        to,
        sheet,
        sheet_index,
        range,
        value_policy,
        slides,
        all_sheets,
        ..
    } = &cli.command
    {
        let problem = if *include_merged_cells
            && (*include_pictures
                || !matches!(
                    (format, to),
                    (ConversionFormat::Docx, ConversionTarget::Html)
                )) {
            Some("--include-merged-cells requires DOCX to HTML conversion/verification without --include-pictures")
        } else if *include_pictures
            && !(matches!(format, ConversionFormat::Docx) && matches!(to, ConversionTarget::Html))
        {
            Some("--include-pictures requires DOCX to HTML conversion/verification; only missing-image markers are produced")
        } else if matches!(to, ConversionTarget::Xlsx)
            && (!matches!(format, ConversionFormat::Csv | ConversionFormat::Tsv)
                || value_policy.is_some())
        {
            Some("XLSX output requires CSV/TSV input; --value-policy is not used because every cell is explicit text")
        } else if slides.is_some() && !matches!(format, ConversionFormat::Pptx) {
            Some("--slides requires --format pptx")
        } else if matches!(to, ConversionTarget::Md)
            && !matches!(
                format,
                ConversionFormat::Pptx
                    | ConversionFormat::Xlsx
                    | ConversionFormat::Csv
                    | ConversionFormat::Tsv
                    | ConversionFormat::Text
            )
        {
            Some("--to md requires --format text, csv, tsv, pptx or xlsx")
        } else if matches!(format, ConversionFormat::Text)
            && (!matches!(to, ConversionTarget::Html | ConversionTarget::Md)
                || value_policy.is_some())
        {
            Some("Text conversion requires --to html|md and does not accept --value-policy")
        } else if *all_sheets
            && (!matches!(format, ConversionFormat::Xlsx)
                || !matches!(to, ConversionTarget::Html | ConversionTarget::Md))
        {
            Some("--all-sheets requires --format xlsx --to html|md")
        } else if *all_sheets && matches!(to, ConversionTarget::Html) && value_policy.is_some() {
            Some("--value-policy is not used for --all-sheets HTML")
        } else if matches!(format, ConversionFormat::Xlsx) {
            if sheet.is_none() && sheet_index.is_none() && !*all_sheets {
                Some("XLSX conversion requires --sheet, --sheet-index or explicit --all-sheets for HTML/Markdown")
            } else {
                None
            }
        } else if sheet.is_some() || sheet_index.is_some() || range.is_some() {
            Some("--sheet, --sheet-index and --range require --format xlsx")
        } else if matches!(format, ConversionFormat::Docx | ConversionFormat::Pptx)
            && !(matches!(to, ConversionTarget::Html)
                || matches!((format, to), (ConversionFormat::Pptx, ConversionTarget::Md)))
        {
            Some("DOCX conversion supports --to html; PPTX supports --to html|md")
        } else if (matches!(to, ConversionTarget::Html)
            || (matches!(to, ConversionTarget::Md) && matches!(format, ConversionFormat::Pptx)))
            && value_policy.is_some()
        {
            Some("--value-policy is not used for HTML or Markdown")
        } else {
            None
        };
        if let Some(message) = problem {
            if cli.json {
                emit(&error_value("invalid_arguments", message, 2), true, "")?;
            } else {
                eprintln!("invalid_arguments: {message}");
            }
            return Ok(2);
        }
    }
    if let Command::Convert {
        to: ConversionTarget::Xlsx,
        output_root,
        output,
        ..
    } = &cli.command
    {
        if output_root.is_none() || output.is_none() {
            let message = "Binary XLSX requires explicit --output-root and --output; never emitted to stdout or JSON";
            if cli.json {
                emit(&error_value("invalid_arguments", message, 2), true, "")?;
            } else {
                eprintln!("invalid_arguments: {message}");
            }
            return Ok(2);
        }
    }
    let converting = matches!(
        cli.command,
        Command::Convert { .. }
            | Command::Verify { .. }
            | Command::Extract(ExtractArgs { to: Some(_), .. })
            | Command::ExtractImage { .. }
            | Command::ReadText { .. }
            | Command::SearchText { .. }
    );
    let policy = match Policy::with_options(
        &cli.root,
        cli.max_bytes,
        PolicyOptions {
            include_transient: cli.include_transient,
            ooxml_compatibility: cli.ooxml_compatibility.into_core(),
        },
    ) {
        Ok(policy) => policy,
        Err(error) => {
            if converting && !cli.json {
                eprintln!("{}: {}", error.code, error.message);
                return Ok(error.exit_code);
            }
            emit(
                &error_value(error.code, &error.message, error.exit_code),
                cli.json
                    || matches!(
                        cli.command,
                        Command::Workflow(WorkflowCommand::DocumentOutline { .. })
                            | Command::Workflow(WorkflowCommand::DocumentBlocks { .. })
                    ),
                &format!("{}: {}", error.code, error.message),
            )?;
            return Ok(error.exit_code);
        }
    };
    match cli.command {
        #[cfg(feature = "image-processing")]
        Command::Image { command } => image_cli::run(command, &policy, cli.json),
        Command::SearchText {
            input,
            literal,
            offset,
            scan_bytes,
            max_results,
        } => {
            let result = fileforge_core::text_search::search(
                &policy,
                &input,
                &literal,
                offset,
                scan_bytes,
                max_results as usize,
            );
            let limit = fileforge_core::text_search::MAX_JSON_BYTES;
            let Some(encoded) = bounded_json(&result, limit) else {
                if cli.json {
                    emit(
                        &error_value(
                            "security_rejected",
                            "Text search report exceeds byte budget",
                            4,
                        ),
                        true,
                        "",
                    )?;
                } else {
                    eprintln!("security_rejected: text search report exceeds byte budget");
                }
                return Ok(4);
            };
            if cli.json {
                io::stdout().lock().write_all(&encoded)?;
            } else if result.search.is_some() {
                let preamble=b"Local exact UTF-8 literal search; offsets only, not a snapshot. ASCII-escaped report.\n";
                let Some(safe) = ascii_json(&encoded, limit.saturating_sub(preamble.len())) else {
                    eprintln!("security_rejected: escaped search report exceeds byte budget");
                    return Ok(4);
                };
                let mut out = io::stdout().lock();
                out.write_all(preamble)?;
                out.write_all(&safe)?;
            } else {
                eprintln!("Text search failed; use --json for structured diagnostics.");
            }
            Ok(result.report.exit_code)
        }
        Command::ReadText {
            input,
            offset,
            length,
        } => {
            let result =
                fileforge_core::text_window::read(&policy, &input, offset, length as usize);
            let limit = fileforge_core::text_window::MAX_JSON_BYTES;
            let Some(encoded) = bounded_json(&result, limit) else {
                if cli.json {
                    emit(
                        &error_value(
                            "security_rejected",
                            "Text window report exceeds byte budget",
                            4,
                        ),
                        true,
                        "",
                    )?;
                } else {
                    eprintln!("security_rejected: text window report exceeds byte budget");
                }
                return Ok(4);
            };
            if cli.json {
                io::stdout().lock().write_all(&encoded)?;
            } else if result.page.is_some() {
                let preamble=b"Local UTF-8 byte window only; unread bytes unvalidated, not a stable snapshot. ASCII-escaped report, not raw text.\n";
                let Some(safe) = ascii_json(&encoded, limit.saturating_sub(preamble.len())) else {
                    eprintln!("security_rejected: escaped text window report exceeds byte budget");
                    return Ok(4);
                };
                let mut stdout = io::stdout().lock();
                stdout.write_all(preamble)?;
                stdout.write_all(&safe)?;
            } else {
                eprintln!("Text window read failed; use --json for structured diagnostics.");
            }
            Ok(result.report.exit_code)
        }
        Command::ExtractImage {
            input,
            format,
            picture,
            output_root,
            output,
        } => {
            if matches!(format, ImageSource::Docx) {
                let extracted =
                    fileforge_core::docx_image::extract(&policy, &input, picture as usize);
                let metadata =
                    serde_json::to_value(&extracted.metadata).map_err(io::Error::other)?;
                return file_output::bytes_to_file(
                    extracted.report,
                    extracted.bytes.as_deref(),
                    metadata,
                    &output_root,
                    &output,
                    fileforge_core::embedded_image::MAX_IMAGE_BYTES,
                    fileforge_core::embedded_image::MAX_REPORT_BYTES,
                )?
                .emit(cli.json);
            }
            let extracted = fileforge_core::pptx_image::extract(&policy, &input, picture as usize);
            let metadata = serde_json::to_value(&extracted.metadata).map_err(io::Error::other)?;
            file_output::bytes_to_file(
                extracted.report,
                extracted.bytes.as_deref(),
                metadata,
                &output_root,
                &output,
                fileforge_core::pptx_image::MAX_IMAGE_BYTES,
                fileforge_core::pptx_image::MAX_REPORT_BYTES,
            )?
            .emit(cli.json)
        }

        Command::Verify {
            include_pictures,
            include_merged_cells,
            input,
            format,
            to,
            against,
            slides,
            sheet,
            all_sheets,
            sheet_index,
            range,
            value_policy,
        } => {
            let route = match format {
                ConversionFormat::Text => verify::Route::PlainText {
                    target: if matches!(to, ConversionTarget::Md) {
                        plain_text::Target::Md
                    } else {
                        plain_text::Target::Html
                    },
                },
                ConversionFormat::Pptx => {
                    if matches!(to, ConversionTarget::Md) {
                        verify::Route::PptxMarkdown {
                            selection: pptx::Selection { slides },
                        }
                    } else {
                        verify::Route::PptxHtml {
                            selection: pptx::Selection { slides },
                        }
                    }
                }
                ConversionFormat::Docx => {
                    if include_merged_cells {
                        verify::Route::DocxHtmlMergedCells
                    } else if include_pictures {
                        verify::Route::DocxHtmlPictures
                    } else {
                        verify::Route::DocxHtml
                    }
                }
                ConversionFormat::Csv | ConversionFormat::Tsv => {
                    let format = if matches!(format, ConversionFormat::Csv) {
                        Delimiter::Csv
                    } else {
                        Delimiter::Tsv
                    };
                    match to {
                        ConversionTarget::Xlsx => verify::Route::DelimitedXlsx { format },
                        ConversionTarget::Md => verify::Route::DelimitedMarkdown {
                            format,
                            value_policy: match value_policy
                                .unwrap_or(ValuePolicy::RejectFormulaLike)
                            {
                                ValuePolicy::RejectFormulaLike => {
                                    delimited_markdown::ValuePolicy::RejectFormulaLike
                                }
                                ValuePolicy::Preserve => delimited_markdown::ValuePolicy::Preserve,
                            },
                        },
                        ConversionTarget::Html => verify::Route::DelimitedHtml { format },
                        ConversionTarget::Csv | ConversionTarget::Tsv => verify::Route::Delimited {
                            format,
                            target: if matches!(to, ConversionTarget::Csv) {
                                Delimiter::Csv
                            } else {
                                Delimiter::Tsv
                            },
                            value_policy: match value_policy
                                .unwrap_or(ValuePolicy::RejectFormulaLike)
                            {
                                ValuePolicy::RejectFormulaLike => {
                                    delimited_table::ValuePolicy::RejectFormulaLike
                                }
                                ValuePolicy::Preserve => delimited_table::ValuePolicy::Preserve,
                            },
                        },
                    }
                }
                ConversionFormat::Xlsx if all_sheets => {
                    if matches!(to, ConversionTarget::Md) {
                        verify::Route::XlsxAllMarkdown {
                            range,
                            value_policy: match value_policy
                                .unwrap_or(ValuePolicy::RejectFormulaLike)
                            {
                                ValuePolicy::RejectFormulaLike => {
                                    xlsx_markdown::ValuePolicy::RejectFormulaLike
                                }
                                ValuePolicy::Preserve => xlsx_markdown::ValuePolicy::Preserve,
                            },
                        }
                    } else {
                        verify::Route::XlsxAllHtml { range }
                    }
                }
                ConversionFormat::Xlsx => verify::Route::Xlsx {
                    selection: xlsx::Selection {
                        sheet: sheet.map(xlsx::SheetSelector::Name).or_else(|| {
                            sheet_index.map(|index| xlsx::SheetSelector::Index(index as usize))
                        }),
                        range,
                    },
                    target: match to {
                        ConversionTarget::Csv => xlsx_table::Target::Csv,
                        ConversionTarget::Tsv => xlsx_table::Target::Tsv,
                        ConversionTarget::Html => xlsx_table::Target::Html,
                        ConversionTarget::Md => xlsx_table::Target::Md,
                        ConversionTarget::Xlsx => unreachable!("invalid source/target rejected"),
                    },
                    value_policy: match value_policy.unwrap_or(ValuePolicy::RejectFormulaLike) {
                        ValuePolicy::RejectFormulaLike => {
                            xlsx_table::ValuePolicy::RejectFormulaLike
                        }
                        ValuePolicy::Preserve => xlsx_table::ValuePolicy::Preserve,
                    },
                },
            };
            let result = verify::verify(&policy, &input, &against, &route);
            let Some(encoded) = bounded_json(&result, MAX_VERIFY_REPORT_BYTES) else {
                if cli.json {
                    emit(
                        &error_value(
                            "security_rejected",
                            "Verification report exceeds output budget; no evidence emitted",
                            4,
                        ),
                        true,
                        "",
                    )?;
                } else {
                    eprintln!("security_rejected: verification report exceeds output budget; no evidence emitted");
                }
                return Ok(4);
            };
            if cli.json {
                io::stdout().lock().write_all(&encoded)?;
            } else if let Some(evidence) = &result.verification {
                let summary = format!("{}: exact regenerated bytes\nExpected: {} bytes; SHA-256 {}\nActual: {} bytes; SHA-256 {}\nRead-only observed-byte comparison, not semantic equivalence, Office validation, or a stable snapshot.\n", if evidence.matches { "Match" } else { "Mismatch" }, evidence.expected_bytes, evidence.expected_sha256, evidence.actual_bytes, evidence.actual_sha256);
                io::stdout().lock().write_all(summary.as_bytes())?;
                for warning in &result.report.warnings {
                    eprintln!("{}: {}", warning.code, warning.message);
                }
            } else {
                for diagnostic in &result.report.diagnostics {
                    eprintln!("{}: {}", diagnostic.code, diagnostic.message);
                }
            }
            Ok(result.report.exit_code)
        }
        Command::Workflow(WorkflowCommand::PdfTablesXlsx {
            input,
            pages,
            output_root,
            output,
        }) => {
            use fileforge_core::delimited_xlsx;
            let result = delimited_xlsx::pdf_tables::convert(&policy, &input, pages.as_deref());
            file_output::bytes_to_file(
                result.report,
                result.bytes.as_deref(),
                serde_json::to_value(&result.metadata).map_err(io::Error::other)?,
                &output_root,
                &output,
                delimited_xlsx::MAX_OUTPUT_BYTES,
                delimited_xlsx::MAX_JSON_BYTES,
            )?
            .emit(cli.json)
        }
        Command::Convert {
            input,
            format,
            to: ConversionTarget::Xlsx,
            output_root,
            output,
            ..
        } => {
            let source = if matches!(format, ConversionFormat::Csv) {
                Delimiter::Csv
            } else {
                Delimiter::Tsv
            };
            let result = fileforge_core::delimited_xlsx::convert(&policy, &input, source);
            let metadata = serde_json::to_value(&result.metadata).map_err(io::Error::other)?;
            file_output::bytes_to_file(
                result.report,
                result.bytes.as_deref(),
                metadata,
                output_root.as_deref().expect("validated destination"),
                output.as_deref().expect("validated destination"),
                fileforge_core::delimited_xlsx::MAX_OUTPUT_BYTES,
                fileforge_core::delimited_xlsx::MAX_JSON_BYTES,
            )?
            .emit(cli.json)
        }
        Command::Convert {
            input,
            format: ConversionFormat::Xlsx,
            all_sheets: true,
            to: ConversionTarget::Md,
            value_policy,
            range,
            output_root,
            output,
            ..
        } => {
            let result = xlsx_markdown::convert(
                &policy,
                &input,
                range,
                match value_policy.unwrap_or(ValuePolicy::RejectFormulaLike) {
                    ValuePolicy::RejectFormulaLike => xlsx_markdown::ValuePolicy::RejectFormulaLike,
                    ValuePolicy::Preserve => xlsx_markdown::ValuePolicy::Preserve,
                },
            );
            if let (Some(root), Some(name)) = (&output_root, &output) {
                let metadata = result
                    .conversion
                    .as_ref()
                    .map(|table| {
                        json!({
                            "format":table.format, "scope":table.scope, "sheets":table.sheets, "value_policy":table.value_policy
                        })
                    })
                    .unwrap_or(serde_json::Value::Null);
                return file_output::convert_to_file(
                    result.report,
                    result.conversion.as_ref().map(|t| t.content.as_str()),
                    metadata,
                    root,
                    name,
                    xlsx_markdown::MAX_OUTPUT_BYTES,
                    xlsx_markdown::MAX_JSON_BYTES,
                )?
                .emit(cli.json);
            }
            if cli.json {
                let hashed = HashedConversion {
                    conversion: &result,
                    output_sha256: result
                        .conversion
                        .as_ref()
                        .filter(|_| result.report.exit_code == 0)
                        .map(|table| fileforge_core::sha256_bytes(table.content.as_bytes())),
                };
                let Some(encoded) = bounded_json(&hashed, xlsx_markdown::MAX_JSON_BYTES) else {
                    emit(
                        &error_value(
                            "security_rejected",
                            "Conversion exceeds JSON output budget; no table emitted",
                            4,
                        ),
                        true,
                        "",
                    )?;
                    return Ok(4);
                };
                io::stdout().lock().write_all(&encoded)?;
            } else if let Some(table) = &result.conversion {
                if table.content.len() > xlsx_markdown::MAX_OUTPUT_BYTES {
                    eprintln!(
                        "security_rejected: conversion exceeds output budget; no table emitted"
                    );
                    return Ok(4);
                }
                for warning in &result.report.warnings {
                    eprintln!("{}: {}", warning.code, warning.message);
                }
                emit_raw_conversion(&table.content)?;
            } else {
                for diagnostic in &result.report.diagnostics {
                    eprintln!("{}: {}", diagnostic.code, diagnostic.message);
                }
            }
            Ok(result.report.exit_code)
        }
        Command::Convert {
            input,
            format: ConversionFormat::Xlsx,
            all_sheets: true,
            to: ConversionTarget::Html,
            range,
            output_root,
            output,
            ..
        } => {
            let result = xlsx_html::convert(&policy, &input, range);
            if let (Some(root), Some(name)) = (&output_root, &output) {
                let metadata = result
                    .conversion
                    .as_ref()
                    .map(|table| {
                        json!({
                            "format":table.format, "scope":table.scope, "sheets":table.sheets
                        })
                    })
                    .unwrap_or(serde_json::Value::Null);
                return file_output::convert_to_file(
                    result.report,
                    result.conversion.as_ref().map(|t| t.content.as_str()),
                    metadata,
                    root,
                    name,
                    xlsx_html::MAX_OUTPUT_BYTES,
                    xlsx_html::MAX_JSON_BYTES,
                )?
                .emit(cli.json);
            }
            if cli.json {
                let hashed = HashedConversion {
                    conversion: &result,
                    output_sha256: result
                        .conversion
                        .as_ref()
                        .filter(|_| result.report.exit_code == 0)
                        .map(|table| fileforge_core::sha256_bytes(table.content.as_bytes())),
                };
                let Some(encoded) = bounded_json(&hashed, xlsx_html::MAX_JSON_BYTES) else {
                    emit(
                        &error_value(
                            "security_rejected",
                            "Conversion exceeds JSON output budget; no table emitted",
                            4,
                        ),
                        true,
                        "",
                    )?;
                    return Ok(4);
                };
                io::stdout().lock().write_all(&encoded)?;
            } else if let Some(table) = &result.conversion {
                if table.content.len() > xlsx_html::MAX_OUTPUT_BYTES {
                    eprintln!(
                        "security_rejected: conversion exceeds output budget; no table emitted"
                    );
                    return Ok(4);
                }
                for warning in &result.report.warnings {
                    eprintln!("{}: {}", warning.code, warning.message);
                }
                emit_raw_conversion(&table.content)?;
            } else {
                for diagnostic in &result.report.diagnostics {
                    eprintln!("{}: {}", diagnostic.code, diagnostic.message);
                }
            }
            Ok(result.report.exit_code)
        }
        Command::Convert {
            input,
            format: ConversionFormat::Xlsx,
            include_pictures: _,
            include_merged_cells: _,
            slides: _,
            all_sheets: false,
            to,
            sheet,
            sheet_index,
            range,
            value_policy,
            output_root,
            output,
        } => {
            let selection = xlsx::Selection {
                sheet: sheet.map(xlsx::SheetSelector::Name).or_else(|| {
                    sheet_index.map(|index| xlsx::SheetSelector::Index(index as usize))
                }),
                range,
            };
            let target = match to {
                ConversionTarget::Csv => xlsx_table::Target::Csv,
                ConversionTarget::Tsv => xlsx_table::Target::Tsv,
                ConversionTarget::Html => xlsx_table::Target::Html,
                ConversionTarget::Md => xlsx_table::Target::Md,
                ConversionTarget::Xlsx => unreachable!("invalid source/target rejected"),
            };
            let value_policy = match value_policy.unwrap_or(ValuePolicy::RejectFormulaLike) {
                ValuePolicy::RejectFormulaLike => xlsx_table::ValuePolicy::RejectFormulaLike,
                ValuePolicy::Preserve => xlsx_table::ValuePolicy::Preserve,
            };
            let result = xlsx_table::convert(&policy, &input, &selection, target, value_policy);
            if let (Some(root), Some(name)) = (&output_root, &output) {
                let metadata = result
                    .conversion
                    .as_ref()
                    .map(|table| {
                        let mut metadata = json!({
                            "format":table.format, "sheet_name":table.sheet_name,
                            "range":table.range, "row_count":table.row_count,
                            "column_count":table.column_count, "value_policy":table.value_policy
                        });
                        if let Some(visibility) = &table.sheet_visibility {
                            metadata["sheet_visibility"] = json!(visibility);
                        }
                        metadata
                    })
                    .unwrap_or(serde_json::Value::Null);
                return file_output::convert_to_file(
                    result.report,
                    result.conversion.as_ref().map(|t| t.content.as_str()),
                    metadata,
                    root,
                    name,
                    xlsx_table::MAX_OUTPUT_BYTES,
                    xlsx_table::MAX_JSON_BYTES,
                )?
                .emit(cli.json);
            }
            if cli.json {
                let hashed = HashedConversion {
                    conversion: &result,
                    output_sha256: result
                        .conversion
                        .as_ref()
                        .filter(|_| result.report.exit_code == 0)
                        .map(|table| fileforge_core::sha256_bytes(table.content.as_bytes())),
                };
                let Some(encoded) = bounded_json(&hashed, xlsx_table::MAX_JSON_BYTES) else {
                    emit(
                        &error_value(
                            "security_rejected",
                            "Conversion exceeds JSON output budget; no table emitted",
                            4,
                        ),
                        true,
                        "",
                    )?;
                    return Ok(4);
                };
                io::stdout().lock().write_all(&encoded)?;
            } else if let Some(table) = &result.conversion {
                if table.content.len() > xlsx_table::MAX_OUTPUT_BYTES {
                    eprintln!(
                        "security_rejected: conversion exceeds output budget; no table emitted"
                    );
                    return Ok(4);
                }
                for warning in &result.report.warnings {
                    eprintln!("{}: {}", warning.code, warning.message);
                }
                emit_raw_conversion(&table.content)?;
            } else {
                for diagnostic in &result.report.diagnostics {
                    eprintln!("{}: {}", diagnostic.code, diagnostic.message);
                }
            }
            Ok(result.report.exit_code)
        }
        Command::Convert {
            input,
            format: ConversionFormat::Text,
            to,
            output_root,
            output,
            ..
        } => {
            let target = if matches!(to, ConversionTarget::Md) {
                plain_text::Target::Md
            } else {
                plain_text::Target::Html
            };
            let result = plain_text::convert(&policy, &input, target);
            if let (Some(root), Some(name)) = (&output_root, &output) {
                let metadata = result
                    .conversion
                    .as_ref()
                    .map(|t| {
                        json!({"format":t.format,"encoding":t.encoding,"has_utf8_bom":t.has_utf8_bom,"source_bytes":t.source_bytes,"text_bytes":t.text_bytes})
                    })
                    .unwrap_or(serde_json::Value::Null);
                return file_output::convert_to_file(
                    result.report,
                    result.conversion.as_ref().map(|t| t.content.as_str()),
                    metadata,
                    root,
                    name,
                    plain_text::MAX_OUTPUT_BYTES,
                    plain_text::MAX_JSON_BYTES,
                )?
                .emit(cli.json);
            }
            if cli.json {
                let hashed = HashedConversion {
                    conversion: &result,
                    output_sha256: result
                        .conversion
                        .as_ref()
                        .filter(|_| result.report.exit_code == 0)
                        .map(|t| fileforge_core::sha256_bytes(t.content.as_bytes())),
                };
                let Some(encoded) = bounded_json(&hashed, plain_text::MAX_JSON_BYTES) else {
                    emit(
                        &error_value(
                            "security_rejected",
                            "Conversion exceeds JSON output budget; no table emitted",
                            4,
                        ),
                        true,
                        "",
                    )?;
                    return Ok(4);
                };
                io::stdout().lock().write_all(&encoded)?;
            } else if let Some(table) = &result.conversion {
                for warning in &result.report.warnings {
                    eprintln!("{}: {}", warning.code, warning.message);
                }
                emit_raw_conversion(&table.content)?;
            } else {
                for diagnostic in &result.report.diagnostics {
                    eprintln!("{}: {}", diagnostic.code, diagnostic.message);
                }
            }
            Ok(result.report.exit_code)
        }
        Command::Convert {
            input,
            format: format @ (ConversionFormat::Csv | ConversionFormat::Tsv),
            to: ConversionTarget::Md,
            value_policy,
            output_root,
            output,
            ..
        } => {
            let source = match format {
                ConversionFormat::Csv => Delimiter::Csv,
                ConversionFormat::Tsv => Delimiter::Tsv,
                ConversionFormat::Xlsx
                | ConversionFormat::Docx
                | ConversionFormat::Pptx
                | ConversionFormat::Text => {
                    unreachable!()
                }
            };
            let value_policy = match value_policy.unwrap_or(ValuePolicy::RejectFormulaLike) {
                ValuePolicy::RejectFormulaLike => {
                    delimited_markdown::ValuePolicy::RejectFormulaLike
                }
                ValuePolicy::Preserve => delimited_markdown::ValuePolicy::Preserve,
            };
            let result = delimited_markdown::convert(&policy, &input, source, value_policy);
            if let (Some(root), Some(name)) = (&output_root, &output) {
                let metadata = result
                    .conversion
                    .as_ref()
                    .map(|t| {
                        json!({
                            "source_format":t.source_format,"format":t.format,"encoding":t.encoding,
                            "record_ending":t.record_ending,"row_count":t.row_count,
                            "column_count":t.column_count,"row_widths":t.row_widths,"padded_cell_count":t.padded_cell_count,"value_policy":t.value_policy
                        })
                    })
                    .unwrap_or(serde_json::Value::Null);
                return file_output::convert_to_file(
                    result.report,
                    result.conversion.as_ref().map(|t| t.content.as_str()),
                    metadata,
                    root,
                    name,
                    delimited_markdown::MAX_OUTPUT_BYTES,
                    delimited_markdown::MAX_JSON_BYTES,
                )?
                .emit(cli.json);
            }
            if cli.json {
                let hashed = HashedConversion {
                    conversion: &result,
                    output_sha256: result
                        .conversion
                        .as_ref()
                        .filter(|_| result.report.exit_code == 0)
                        .map(|t| fileforge_core::sha256_bytes(t.content.as_bytes())),
                };
                let Some(encoded) = bounded_json(&hashed, delimited_markdown::MAX_JSON_BYTES)
                else {
                    emit(
                        &error_value(
                            "security_rejected",
                            "Conversion exceeds JSON output budget; no table emitted",
                            4,
                        ),
                        true,
                        "",
                    )?;
                    return Ok(4);
                };
                io::stdout().lock().write_all(&encoded)?;
            } else if let Some(table) = &result.conversion {
                for warning in &result.report.warnings {
                    eprintln!("{}: {}", warning.code, warning.message);
                }
                emit_raw_conversion(&table.content)?;
            } else {
                for diagnostic in &result.report.diagnostics {
                    eprintln!("{}: {}", diagnostic.code, diagnostic.message);
                }
            }
            Ok(result.report.exit_code)
        }
        Command::Convert {
            input,
            format,
            to: ConversionTarget::Md,
            slides,
            output_root,
            output,
            ..
        } => {
            let (report, document) =
                pptx_markdown::convert(&policy, &input, &pptx::Selection { slides });
            if let (Some(root), Some(name)) = (&output_root, &output) {
                return file_output::convert_to_file(
                    report,
                    document.as_deref(),
                    json!({"format":"md"}),
                    root,
                    name,
                    pptx_markdown::MAX_OUTPUT_BYTES,
                    pptx_markdown::MAX_JSON_BYTES,
                )?
                .emit(cli.json);
            }
            if cli.json {
                #[derive(Serialize)]
                struct Conversion<'a> {
                    #[serde(flatten)]
                    report: &'a fileforge_core::Report,
                    markdown: &'a Option<String>,
                }
                let Some(encoded) = bounded_json(
                    &HashedConversion {
                        conversion: &Conversion {
                            report: &report,
                            markdown: &document,
                        },
                        output_sha256: document
                            .as_ref()
                            .filter(|_| report.exit_code == 0)
                            .map(|content| fileforge_core::sha256_bytes(content.as_bytes())),
                    },
                    pptx_markdown::MAX_JSON_BYTES,
                ) else {
                    emit(
                        &error_value(
                            "security_rejected",
                            "Conversion exceeds JSON output budget; no Markdown emitted",
                            4,
                        ),
                        true,
                        "",
                    )?;
                    return Ok(4);
                };
                io::stdout().lock().write_all(&encoded)?;
            } else if let Some(document) = document {
                if matches!(format, ConversionFormat::Docx | ConversionFormat::Pptx) {
                    for warning in &report.warnings {
                        eprintln!("{}: {}", warning.code, warning.message);
                    }
                }
                emit_raw_conversion(&document)?;
            } else {
                for diagnostic in &report.diagnostics {
                    eprintln!("{}: {}", diagnostic.code, diagnostic.message);
                }
            }
            Ok(report.exit_code)
        }
        Command::Convert {
            input,
            format,
            to: ConversionTarget::Html,
            include_pictures,
            include_merged_cells,
            slides,
            output_root,
            output,
            ..
        } => {
            let (report, document) = match format {
                ConversionFormat::Docx if include_merged_cells => {
                    docx_html::convert_with_merged_cells(&policy, &input)
                }
                ConversionFormat::Docx => {
                    docx_html::convert_with_pictures(&policy, &input, include_pictures)
                }
                ConversionFormat::Pptx => {
                    pptx_html::convert(&policy, &input, &pptx::Selection { slides })
                }
                ConversionFormat::Csv => html::convert(&policy, &input, Delimiter::Csv),
                ConversionFormat::Tsv => html::convert(&policy, &input, Delimiter::Tsv),
                ConversionFormat::Xlsx | ConversionFormat::Text => unreachable!(),
            };
            if let (Some(root), Some(name)) = (&output_root, &output) {
                let settings = if include_pictures {
                    json!({
                        "format": "html",
                        "include_pictures": true,
                        "picture_content": "omitted_fixed_text_markers_only"
                    })
                } else if include_merged_cells {
                    json!({"format": "html", "include_merged_cells": true})
                } else {
                    json!({"format": "html"})
                };
                return file_output::convert_to_file(
                    report,
                    document.as_deref(),
                    settings,
                    root,
                    name,
                    html::MAX_HTML_BYTES,
                    html::MAX_JSON_BYTES,
                )?
                .emit(cli.json);
            }
            if cli.json {
                #[derive(Serialize)]
                struct Conversion<'a> {
                    #[serde(flatten)]
                    report: &'a fileforge_core::Report,
                    html: &'a Option<String>,
                }
                let Some(encoded) = bounded_json(
                    &HashedConversion {
                        conversion: &Conversion {
                            report: &report,
                            html: &document,
                        },
                        output_sha256: document
                            .as_ref()
                            .filter(|_| report.exit_code == 0)
                            .map(|content| fileforge_core::sha256_bytes(content.as_bytes())),
                    },
                    html::MAX_JSON_BYTES,
                ) else {
                    emit(
                        &error_value(
                            "security_rejected",
                            "Conversion exceeds JSON output budget; no HTML emitted",
                            4,
                        ),
                        true,
                        "",
                    )?;
                    return Ok(4);
                };
                io::stdout().lock().write_all(&encoded)?;
            } else if let Some(document) = document {
                if matches!(format, ConversionFormat::Docx | ConversionFormat::Pptx) {
                    for warning in &report.warnings {
                        eprintln!("{}: {}", warning.code, warning.message);
                    }
                }
                emit_raw_conversion(&document)?;
            } else {
                for diagnostic in &report.diagnostics {
                    eprintln!("{}: {}", diagnostic.code, diagnostic.message);
                }
            }
            Ok(report.exit_code)
        }
        Command::Convert {
            input,
            format,
            to,
            value_policy,
            output_root,
            output,
            ..
        } => {
            let source = match format {
                ConversionFormat::Csv => Delimiter::Csv,
                ConversionFormat::Tsv => Delimiter::Tsv,
                ConversionFormat::Xlsx
                | ConversionFormat::Docx
                | ConversionFormat::Pptx
                | ConversionFormat::Text => {
                    unreachable!()
                }
            };
            let target = match to {
                ConversionTarget::Csv => Delimiter::Csv,
                ConversionTarget::Tsv => Delimiter::Tsv,
                ConversionTarget::Html | ConversionTarget::Md | ConversionTarget::Xlsx => {
                    unreachable!()
                }
            };
            let value_policy = match value_policy.unwrap_or(ValuePolicy::RejectFormulaLike) {
                ValuePolicy::RejectFormulaLike => delimited_table::ValuePolicy::RejectFormulaLike,
                ValuePolicy::Preserve => delimited_table::ValuePolicy::Preserve,
            };
            let result = delimited_table::convert(&policy, &input, source, target, value_policy);
            if let (Some(root), Some(name)) = (&output_root, &output) {
                let metadata = result
                    .conversion
                    .as_ref()
                    .map(|t| {
                        json!({
                            "source_format":t.source_format,"format":t.format,"encoding":t.encoding,
                            "record_ending":t.record_ending,"row_count":t.row_count,
                            "column_count":t.column_count,"value_policy":t.value_policy
                        })
                    })
                    .unwrap_or(serde_json::Value::Null);
                return file_output::convert_to_file(
                    result.report,
                    result.conversion.as_ref().map(|t| t.content.as_str()),
                    metadata,
                    root,
                    name,
                    delimited_table::MAX_OUTPUT_BYTES,
                    delimited_table::MAX_JSON_BYTES,
                )?
                .emit(cli.json);
            }
            if cli.json {
                let hashed = HashedConversion {
                    conversion: &result,
                    output_sha256: result
                        .conversion
                        .as_ref()
                        .filter(|_| result.report.exit_code == 0)
                        .map(|t| fileforge_core::sha256_bytes(t.content.as_bytes())),
                };
                let Some(encoded) = bounded_json(&hashed, delimited_table::MAX_JSON_BYTES) else {
                    emit(
                        &error_value(
                            "security_rejected",
                            "Conversion exceeds JSON output budget; no table emitted",
                            4,
                        ),
                        true,
                        "",
                    )?;
                    return Ok(4);
                };
                io::stdout().lock().write_all(&encoded)?;
            } else if let Some(table) = &result.conversion {
                for warning in &result.report.warnings {
                    eprintln!("{}: {}", warning.code, warning.message);
                }
                emit_raw_conversion(&table.content)?;
            } else {
                for diagnostic in &result.report.diagnostics {
                    eprintln!("{}: {}", diagnostic.code, diagnostic.message);
                }
            }
            Ok(result.report.exit_code)
        }
        Command::Extract(ExtractArgs {
            input,
            format: ExtractionFormat::Pptx,
            to: Some(DocumentTarget::Text),
            output_root,
            output,
            slides,
            ..
        }) => {
            let mut result =
                pptx::extract_with_selection(&policy, &input, &pptx::Selection { slides });
            if result.presentation.is_some() {
                result.report.notices.push(fileforge_core::Diagnostic {
                    code: "pptx_selected_representation".into(),
                    message: "Selected output includes only slide-local stored text and generated slide/picture markers. Structured slide, paragraph/table and picture-reference metadata (including untrusted names, titles and alt descriptions) are omitted; use extraction without --to for those metadata. Hyperlink destinations/spans and cached-field source metadata are also omitted; included field text may be stale or arbitrary and is never refreshed. Hidden and blank slides remain included. This is not PowerPoint rendering or complete presentation content.".into(),
                });
            }
            let content = result
                .presentation
                .as_ref()
                .map(|presentation| presentation.text.as_str());
            if content.is_some_and(|content| content.len() > pptx::MAX_OUTPUT_BYTES) {
                if cli.json {
                    emit(
                        &error_value(
                            "security_rejected",
                            "Extraction exceeds output budget; no presentation emitted",
                            4,
                        ),
                        true,
                        "",
                    )?;
                } else {
                    eprintln!(
                        "security_rejected: extraction exceeds output budget; no presentation emitted"
                    );
                }
                return Ok(4);
            }
            if let (Some(root), Some(name)) = (&output_root, &output) {
                return file_output::convert_to_file(
                    result.report,
                    content,
                    {
                        let mut metadata = json!({"format": "text", "representation": "slide_local_stored_text_and_generated_markers", "rendering_performed": false});
                        if let Some(selection) = result.presentation.as_ref().and_then(|p| p.selection.as_ref()) {
                            metadata["selection"] = serde_json::to_value(selection).map_err(io::Error::other)?;
                        }
                        metadata
                    },
                    root,
                    name,
                    pptx::MAX_OUTPUT_BYTES,
                    pptx::MAX_JSON_BYTES,
                )?.emit(cli.json);
            }
            if cli.json {
                // Prepare all bytes before stdout. JSON framing is not part of the artifact digest.
                let mut value = serde_json::to_value(&result.report).map_err(io::Error::other)?;
                value["output_format"] = json!("text");
                value["text"] = json!(content);
                if let Some(selection) = result
                    .presentation
                    .as_ref()
                    .and_then(|p| p.selection.as_ref())
                {
                    value["selection"] =
                        serde_json::to_value(selection).map_err(io::Error::other)?;
                }
                if let Some(content) = content.filter(|_| result.report.exit_code == 0) {
                    value["output_sha256"] =
                        json!(fileforge_core::sha256_bytes(content.as_bytes()));
                }
                let Some(encoded) = bounded_json(&value, pptx::MAX_JSON_BYTES) else {
                    emit(
                        &error_value(
                            "security_rejected",
                            "Extraction exceeds output budget; no presentation emitted",
                            4,
                        ),
                        true,
                        "",
                    )?;
                    return Ok(4);
                };
                io::stdout().lock().write_all(&encoded)?;
            } else if let Some(content) = content.filter(|_| result.report.exit_code == 0) {
                for warning in &result.report.warnings {
                    eprintln!("{}: {}", warning.code, warning.message);
                }
                emit_raw_conversion(content)?;
            } else {
                for diagnostic in &result.report.diagnostics {
                    eprintln!("{}: {}", diagnostic.code, diagnostic.message);
                }
            }
            Ok(result.report.exit_code)
        }
        Command::Extract(ExtractArgs {
            input,
            format: ExtractionFormat::Pptx,
            slides,
            ..
        }) => {
            let report = pptx::extract_with_selection(&policy, &input, &pptx::Selection { slides });
            let preamble = if cli.json {
                ""
            } else {
                "PPTX slide-local stored text and picture-reference metadata only, in presentation relationship order and shape XML order, including blank and hidden slides. Not complete presentation content or rendered/visible text. Layout/master/theme text, template prompts, placeholders, inheritance, visibility, styling, visual reading order and generated bullets/numbering are not resolved. Picture references admit declared PNG/JPEG MIME only; image payloads are not verified, decoded, exported or rendered, and no OCR is performed. Names, titles and alt descriptions are untrusted structured metadata only; plain text uses generated picture markers. Supported field text is stored cache only and is never refreshed; notes, comments, unsupported field types, linked/external images, charts, diagrams, media, embedded objects and external links are unsupported; unsupported slide-local content fails the entire extraction. Structured blocks preserve paragraph/table boundaries; flattened table text uses tabs. No rendering or source authenticity validation.\n"
            };
            let Some(encoded) =
                bounded_json(&report, pptx::MAX_JSON_BYTES.saturating_sub(preamble.len()))
            else {
                if cli.json {
                    emit(
                        &error_value(
                            "security_rejected",
                            "Extraction exceeds output budget; no presentation emitted",
                            4,
                        ),
                        true,
                        "",
                    )?;
                } else {
                    eprintln!("security_rejected: extraction exceeds output budget; no presentation emitted");
                }
                return Ok(4);
            };
            if cli.json || report.presentation.is_some() {
                let mut out = io::stdout().lock();
                out.write_all(preamble.as_bytes())?;
                out.write_all(&encoded)?;
            } else {
                for diagnostic in &report.report.diagnostics {
                    eprintln!("{}: {}", diagnostic.code, diagnostic.message);
                }
            }
            Ok(report.report.exit_code)
        }
        Command::Extract(ExtractArgs {
            input,
            format: ExtractionFormat::Docx,
            to: Some(target),
            output_root,
            output,
            ..
        }) => {
            let representation = match target {
                DocumentTarget::Text => docx::Representation::Text,
                DocumentTarget::Md => docx::Representation::Markdown,
            };
            let (mut report, selected_content) =
                docx::extract_representation(&policy, &input, representation);
            if selected_content.is_some() {
                report.notices.push(fileforge_core::Diagnostic {
                    code: "docx_selected_representation".into(),
                    message: "Selected output includes only stored body text or escaped Markdown. Structured blocks, hyperlink targets, numbering/style declarations and explicit layout-break metadata are omitted; use extraction without --to for those metadata. This is not Word rendering or complete formatting.".into(),
                });
            }
            let (format, field) = match target {
                DocumentTarget::Text => ("text", "text"),
                DocumentTarget::Md => ("md", "markdown"),
            };
            let content = selected_content.as_deref();
            if content.is_some_and(|content| content.len() > docx::MAX_OUTPUT_BYTES) {
                if cli.json {
                    emit(
                        &error_value(
                            "security_rejected",
                            "Extraction exceeds output budget; no document emitted",
                            4,
                        ),
                        true,
                        "",
                    )?;
                } else {
                    eprintln!(
                        "security_rejected: extraction exceeds output budget; no document emitted"
                    );
                }
                return Ok(4);
            }
            if let (Some(root), Some(name)) = (&output_root, &output) {
                return file_output::convert_to_file(
                    report,
                    content,
                    json!({"format": format, "representation": "stored_body_text_in_xml_order", "rendering_performed": false}),
                    root,
                    name,
                    docx::MAX_OUTPUT_BYTES,
                    docx::MAX_JSON_BYTES,
                )?.emit(cli.json);
            }
            if cli.json {
                // Prepare all bytes before stdout. JSON framing is not part of the artifact digest.
                let mut value = serde_json::to_value(&report).map_err(io::Error::other)?;
                value["output_format"] = json!(format);
                value[field] = json!(content);
                if let Some(content) = content.filter(|_| report.exit_code == 0) {
                    value["output_sha256"] =
                        json!(fileforge_core::sha256_bytes(content.as_bytes()));
                }
                let Some(encoded) = bounded_json(&value, docx::MAX_JSON_BYTES) else {
                    emit(
                        &error_value(
                            "security_rejected",
                            "Extraction exceeds output budget; no document emitted",
                            4,
                        ),
                        true,
                        "",
                    )?;
                    return Ok(4);
                };
                io::stdout().lock().write_all(&encoded)?;
            } else if let Some(content) = content.filter(|_| report.exit_code == 0) {
                for warning in &report.warnings {
                    eprintln!("{}: {}", warning.code, warning.message);
                }
                emit_raw_conversion(content)?;
            } else {
                for diagnostic in &report.diagnostics {
                    eprintln!("{}: {}", diagnostic.code, diagnostic.message);
                }
            }
            Ok(report.exit_code)
        }
        Command::Extract(ExtractArgs {
            input,
            format: ExtractionFormat::Docx,
            include_headers_footers,
            include_pictures,
            include_merged_cells,
            ..
        }) => {
            let report = if include_merged_cells {
                docx::extract_with_merged_cells(&policy, &input)
            } else if include_pictures {
                docx::extract_with_pictures(&policy, &input)
            } else {
                docx::extract_with_stories(&policy, &input, include_headers_footers)
            };
            // Serialize the complete report before touching stdout, including disclosures.
            let preamble = if cli.json {
                ""
            } else if include_merged_cells {
                "DOCX body merge geometry with zero-based anchors and spans. Rows, text and Markdown use blank covered grid positions; Markdown does not render merged geometry. Not visual layout or visible-text reconstruction. See warnings.\n"
            } else if include_pictures {
                "DOCX stored body text plus explicit inline picture references and generated missing-image markers in XML order, not visual order or rendering. Images are not decoded; names and alt text remain untrusted metadata. Layout/crop/visibility are not applied. Unsupported content fails entirely.\n"
            } else if include_headers_footers {
                "DOCX body plus separate stored header/footer stories; body representations remain body-only. Source references are declarations, not page or section application. No rendering, inheritance or visual order is computed; unsupported content fails entirely. See warnings and per-part metadata.\n"
            } else {
                "DOCX stored body text in XML order, not visible/rendered text. Styles and visibility are unresolved; inherited hidden text may be included. Numbering and primary-style declarations are metadata only; effective styles and list counters are not computed, and list labels are not generated. Paragraphs and simple rectangular tables only; unsupported content fails entirely. Markdown escapes source text and uses HTML tables. Hyperlink targets are untrusted inert metadata, never fetched, safety-checked or emitted as live Markdown links; anchors are unresolved.\n"
            };
            let Some(encoded) =
                bounded_json(&report, docx::MAX_JSON_BYTES.saturating_sub(preamble.len()))
            else {
                emit(
                    &error_value(
                        "security_rejected",
                        "Extraction exceeds output budget; no document emitted",
                        4,
                    ),
                    cli.json,
                    "security_rejected: extraction exceeds output budget; no document emitted",
                )?;
                return Ok(4);
            };
            let mut out = io::stdout().lock();
            out.write_all(preamble.as_bytes())?;
            out.write_all(&encoded)?;
            Ok(report.report.exit_code)
        }
        Command::Extract(ExtractArgs {
            input,
            format: ExtractionFormat::Xlsx,
            sheet,
            sheet_index,
            range,
            defined_name,
            expect_sha256,
            cell_offset,
            max_cells,
            cell_pages,
            ..
        }) => {
            let sheet = sheet
                .map(xlsx::SheetSelector::Name)
                .or_else(|| sheet_index.map(|index| xlsx::SheetSelector::Index(index as usize)));
            let report = if let Some(name) = defined_name {
                let page = max_cells.map(|max_cells| xlsx::NamedRangeCellPage {
                    offset: cell_offset.unwrap_or(0) as usize,
                    max_cells: max_cells as usize,
                });
                if let (Some(first), Some(pages)) = (page, cell_pages) {
                    xlsx::extract_named_range_with_pages(
                        &policy,
                        &input,
                        &name,
                        sheet,
                        expect_sha256.as_deref(),
                        first,
                        pages as usize,
                    )
                } else {
                    xlsx::extract_named_range_with_page(
                        &policy,
                        &input,
                        &name,
                        sheet,
                        expect_sha256.as_deref(),
                        page,
                    )
                }
            } else {
                xlsx::extract_selected(&policy, &input, &xlsx::Selection { sheet, range })
            };
            // Prepare and validate the entire representation before touching stdout.
            let Some(encoded) = bounded_json(&report, xlsx::MAX_JSON_BYTES) else {
                emit(
                    &error_value(
                        "security_rejected",
                        "Extraction JSON exceeds 16 MiB output budget; no workbook emitted",
                        4,
                    ),
                    cli.json,
                    "security_rejected: extraction exceeds JSON output budget",
                )?;
                return Ok(4);
            };
            if cli.json {
                io::stdout().lock().write_all(&encoded)?;
            } else if let Some(workbook) = &report.workbook {
                // JSON escaping keeps worksheet names, formulas and text terminal-safe.
                let mut human = format!("{} sheets; stored cells only; formulas not evaluated; cached values may be stale or absent\nShared followers and array members are formula cells even when formula is null; consult formula_metadata. Shared formulas are not translated; array ranges do not materialize missing cells.\nMerged ranges are metadata only; stored cells are not filled or altered. Number formats are declarations only, not effective formats; inheritance and locale are unresolved, with no display rendering or date-serial conversion.\n", workbook.sheets.len()).into_bytes();
                if workbook.selection.is_some() {
                    human.extend_from_slice(b"Selection filters returned cells only; the entire workbook was parsed. Metadata and formula-only anchors may refer outside the range. Selection is not a privacy boundary; absent cells remain absent.\n");
                }
                human.extend_from_slice(
                    &bounded_json(workbook, xlsx::MAX_JSON_BYTES)
                        .expect("workbook is smaller than its report"),
                );
                if human.len() > xlsx::MAX_JSON_BYTES {
                    emit(
                        &error_value(
                            "security_rejected",
                            "Extraction exceeds output budget; no workbook emitted",
                            4,
                        ),
                        false,
                        "security_rejected: extraction exceeds output budget",
                    )?;
                    return Ok(4);
                }
                io::stdout().lock().write_all(&human)?;
            } else {
                for diagnostic in &report.report.diagnostics {
                    eprintln!("{}: {}", diagnostic.code, diagnostic.message);
                }
            }
            Ok(report.report.exit_code)
        }
        // Every non-OOXML stored-text reader answers with the same envelope, so
        // one arm covers the whole family and the --to text path stays uniform.
        Command::Extract(ExtractArgs {
            input,
            format:
                format @ (ExtractionFormat::Doc
                | ExtractionFormat::Xls
                | ExtractionFormat::Ppt
                | ExtractionFormat::Odt
                | ExtractionFormat::Ods
                | ExtractionFormat::Odp
                | ExtractionFormat::Rtf
                | ExtractionFormat::Epub),
            to,
            ..
        }) => {
            let kind = match format {
                ExtractionFormat::Doc => Some(fileforge_core::legacy::Kind::Doc),
                ExtractionFormat::Xls => Some(fileforge_core::legacy::Kind::Xls),
                ExtractionFormat::Ppt => Some(fileforge_core::legacy::Kind::Ppt),
                _ => None,
            };
            let result = match kind {
                Some(kind) => fileforge_core::legacy::extract(&policy, &input, kind),
                None => match format {
                    ExtractionFormat::Odt | ExtractionFormat::Ods | ExtractionFormat::Odp => {
                        fileforge_core::odf::extract(&policy, &input)
                    }
                    ExtractionFormat::Rtf => fileforge_core::rtf::extract(&policy, &input),
                    _ => fileforge_core::epub::extract(&policy, &input),
                },
            };
            let budget = fileforge_core::stored::MAX_JSON_BYTES;
            if matches!(to, Some(DocumentTarget::Text)) {
                match &result.document {
                    Some(document) => {
                        let mut stdout = io::stdout().lock();
                        stdout.write_all(document.text.as_bytes())?;
                        writeln!(stdout)?;
                    }
                    None => {
                        for diagnostic in &result.report.diagnostics {
                            eprintln!("{}: {}", diagnostic.code, diagnostic.message);
                        }
                    }
                }
                return Ok(result.report.exit_code);
            }
            let Some(encoded) = bounded_json(&result, budget) else {
                emit(
                    &error_value(
                        "security_rejected",
                        "Stored-text extraction report exceeds the JSON byte budget",
                        4,
                    ),
                    cli.json,
                    "security_rejected: stored-text extraction report exceeds budget",
                )?;
                return Ok(4);
            };
            if cli.json {
                io::stdout().lock().write_all(&encoded)?;
            } else if result.document.is_some() {
                let preamble: &[u8] = match format {
                    ExtractionFormat::Doc | ExtractionFormat::Xls | ExtractionFormat::Ppt => {
                        b"Stored legacy Office text only; no layout, styling, macros or OLE objects. Escaped report, not raw text.\n"
                    }
                    ExtractionFormat::Odt | ExtractionFormat::Ods | ExtractionFormat::Odp => {
                        b"Stored OpenDocument text only; no layout, styling, formula results or drawings. Escaped report, not raw text.\n"
                    }
                    ExtractionFormat::Rtf => {
                        b"Stored RTF text only; no fonts, tables, fields or embedded objects. Escaped report, not raw text.\n"
                    }
                    _ => {
                        b"Stored EPUB text only, in declared spine order; no styling, images or rendering. Escaped report, not raw text.\n"
                    }
                };
                let Some(safe) = ascii_json(&encoded, budget.saturating_sub(preamble.len())) else {
                    eprintln!("security_rejected: escaped stored-text report exceeds byte budget");
                    return Ok(4);
                };
                let mut stdout = io::stdout().lock();
                stdout.write_all(preamble)?;
                stdout.write_all(&safe)?;
            } else {
                for diagnostic in &result.report.diagnostics {
                    eprintln!("{}: {}", diagnostic.code, diagnostic.message);
                }
            }
            Ok(result.report.exit_code)
        }
        Command::Extract(ExtractArgs {
            input,
            format: ExtractionFormat::Pdf,
            to,
            allow_partial_pdf_pages,
            pdf_tables,
            pages,
            ..
        }) => {
            use fileforge_core::pdf_text;
            let options = pdf_text::ExtractOptions {
                allow_partial_pages: allow_partial_pdf_pages,
                pages: pages.as_deref(),
            };
            let result = if pdf_tables {
                pdf_text::extract_with_tables(&policy, &input, options)
            } else {
                pdf_text::extract_with_options(&policy, &input, options)
            };
            if let (Some(DocumentTarget::Md), Some(document)) = (to, &result.document) {
                let markdown = match document.markdown() {
                    Ok(markdown) => markdown,
                    Err(error) => return emit_local_job(Err(error), cli.json, |_| String::new()),
                };
                let output_sha256 = fileforge_core::sha256_bytes(markdown.as_bytes());
                if cli.json {
                    #[derive(serde::Serialize)]
                    struct PdfMarkdown<'a> {
                        #[serde(flatten)]
                        report: &'a pdf_text::ExtractionReport,
                        output_format: &'static str,
                        output_sha256: String,
                        markdown: &'a str,
                    }
                    let selected = PdfMarkdown {
                        report: &result,
                        output_format: "markdown",
                        output_sha256,
                        markdown: &markdown,
                    };
                    let Some(encoded) = bounded_json(&selected, pdf_text::MAX_JSON_BYTES) else {
                        return emit_local_job(
                            Err(fileforge_core::Error {
                                code: "security_rejected",
                                message: "PDF Markdown report exceeds the JSON byte budget".into(),
                                exit_code: 4,
                            }),
                            true,
                            |_| String::new(),
                        );
                    };
                    io::stdout().lock().write_all(&encoded)?;
                } else {
                    let mut out = io::stdout().lock();
                    out.write_all(markdown.as_bytes())?;
                    out.flush()?;
                    for warning in &result.report.warnings {
                        eprintln!("{}: {}", warning.code, warning.message);
                    }
                    eprintln!("output_sha256: {output_sha256}");
                }
                return Ok(result.report.exit_code);
            }
            if matches!(to, Some(DocumentTarget::Text)) && !cli.json {
                let Some(document) = &result.document else {
                    for diagnostic in &result.report.diagnostics {
                        eprintln!("{}: {}", diagnostic.code, diagnostic.message);
                    }
                    return Ok(result.report.exit_code);
                };
                let bytes = document.text.as_bytes();
                if bytes.len() > fileforge_core::pdf_text::MAX_OUTPUT_CHARS {
                    emit(
                        &error_value(
                            "security_rejected",
                            "PDF text exceeds the output byte budget",
                            4,
                        ),
                        cli.json,
                        "security_rejected: PDF text exceeds the output byte budget",
                    )?;
                    return Ok(4);
                }
                let mut out = io::stdout().lock();
                out.write_all(bytes)?;
                out.write_all(b"\n")?;
                return Ok(result.report.exit_code);
            }
            let Some(encoded) = bounded_json(&result, fileforge_core::pdf_text::MAX_JSON_BYTES)
            else {
                emit(
                    &error_value(
                        "security_rejected",
                        "PDF extraction report exceeds the JSON byte budget",
                        4,
                    ),
                    cli.json,
                    "security_rejected: PDF extraction report exceeds budget",
                )?;
                return Ok(4);
            };
            if cli.json {
                io::stdout().lock().write_all(&encoded)?;
            } else if let Some(document) = &result.document {
                let preamble = b"Stored PDF text layer only; no rendering, OCR or layout reconstruction. Escaped report, not raw text.\n";
                let Some(safe) = ascii_json(
                    &encoded,
                    fileforge_core::pdf_text::MAX_JSON_BYTES.saturating_sub(preamble.len()),
                ) else {
                    eprintln!("security_rejected: escaped PDF report exceeds byte budget");
                    return Ok(4);
                };
                let mut stdout = io::stdout().lock();
                stdout.write_all(preamble)?;
                stdout.write_all(&safe)?;
                let _ = document;
            } else {
                for diagnostic in &result.report.diagnostics {
                    eprintln!("{}: {}", diagnostic.code, diagnostic.message);
                }
            }
            Ok(result.report.exit_code)
        }
        Command::Extract(ExtractArgs {
            input,
            format: ExtractionFormat::Text,
            ..
        }) => {
            let result = plain_text::extract(&policy, &input);
            let Some(encoded) = bounded_json(&result, plain_text::MAX_EXTRACTION_JSON_BYTES) else {
                if cli.json {
                    emit(
                        &error_value(
                            "security_rejected",
                            "Text extraction exceeds report byte budget",
                            4,
                        ),
                        true,
                        "",
                    )?;
                } else {
                    eprintln!("security_rejected: text extraction exceeds report byte budget");
                }
                return Ok(4);
            };
            if cli.json {
                io::stdout().lock().write_all(&encoded)?;
            } else if result.document.is_some() {
                let preamble=b"Complete UTF-8 text subset; initial BOM removed if present. Escaped report, not raw text. Source content is untrusted.\n";
                let Some(safe) = ascii_json(
                    &encoded,
                    plain_text::MAX_EXTRACTION_JSON_BYTES.saturating_sub(preamble.len()),
                ) else {
                    eprintln!("security_rejected: escaped text report exceeds byte budget");
                    return Ok(4);
                };
                io::stdout().lock().write_all(preamble)?;
                io::stdout().lock().write_all(&safe)?;
            } else {
                eprintln!("Text extraction failed; use --json for structured diagnostics.");
            }
            Ok(result.report.exit_code)
        }
        Command::Render(args) => emit_local_job(
            render::execute(args, &policy, cli.max_bytes),
            cli.json,
            |report| {
                format!(
                    "Rendered artifacts saved in {}",
                    report["output_dir"].as_str().unwrap_or_default()
                )
            },
        ),
        Command::Workflow(WorkflowCommand::BatchRender(args)) => {
            match render::batch::execute(args, &policy, cli.max_bytes) {
                Ok(report) => {
                    emit(&report, cli.json, &report.summary("render"))?;
                    Ok(report.exit_code)
                }
                Err(error) => emit_local_job(Err(error), cli.json, |_| String::new()),
            }
        }
        Command::Workflow(WorkflowCommand::PdfSlice(args)) => emit_local_job(
            pdf_slice::execute(args, &policy, cli.max_bytes),
            cli.json,
            |report| {
                format!(
                    "Selected PDF saved in {}",
                    report["output_dir"].as_str().unwrap_or_default()
                )
            },
        ),
        Command::Workflow(WorkflowCommand::PptxSlice(args)) => emit_local_job(
            pptx_slice::execute(args, &policy, cli.max_bytes),
            cli.json,
            |report| {
                format!(
                    "Selected PPTX saved in {}",
                    report["output_dir"].as_str().unwrap_or_default()
                )
            },
        ),
        Command::Reformat(args) => emit_local_job(
            reformat::execute(args, &policy, cli.max_bytes),
            cli.json,
            |report| {
                format!(
                    "Converted artifact saved in {}",
                    report["output_dir"].as_str().unwrap_or_default()
                )
            },
        ),
        Command::Workflow(WorkflowCommand::XlsDates { input }) => {
            use fileforge_core::legacy::xls_dates;
            let result = xls_dates::extract(&policy, &input);
            let Some(bytes) = bounded_json(&result, xls_dates::MAX_REPORT_BYTES) else {
                return emit_local_job(
                    Err(fileforge_core::Error {
                        code: "security_rejected",
                        message: "XLS date report exceeds its output budget".into(),
                        exit_code: 4,
                    }),
                    cli.json,
                    |_| String::new(),
                );
            };
            if cli.json {
                io::stdout().lock().write_all(&bytes)?;
            } else if let Some(dates) = result.xls_dates {
                let count: usize = dates.sheets.iter().map(|sheet| sheet.cells.len()).sum();
                writeln!(
                    io::stdout().lock(),
                    "{count} date-formatted cells, Excel {} date system; use --json for cells",
                    dates.date_system
                )?;
            } else {
                for diagnostic in result.report.diagnostics {
                    eprintln!("{}: {}", diagnostic.code, diagnostic.message);
                }
            }
            Ok(result.report.exit_code)
        }
        Command::Workflow(WorkflowCommand::PptxNotes { input, slides }) => {
            let result = pptx::notes::extract(&policy, &input, &pptx::Selection { slides });
            let Some(bytes) = bounded_json(&result, pptx::MAX_JSON_BYTES) else {
                let error = error_value(
                    "security_rejected",
                    "PPTX speaker notes report exceeds output budget",
                    4,
                );
                emit(&error, true, "")?;
                return Ok(4);
            };
            io::stdout().lock().write_all(&bytes)?;
            Ok(result.report.exit_code)
        }
        Command::Workflow(WorkflowCommand::OfficeInventory {
            input,
            format,
            include_defined_names,
        }) => {
            use fileforge_core::office_inventory;
            let as_json = cli.json || include_defined_names;
            let result = if include_defined_names {
                if !matches!(format, InventoryFormat::Xlsx) {
                    let error = error_value(
                        "invalid_arguments",
                        "--include-defined-names requires --format xlsx",
                        2,
                    );
                    emit(&error, as_json, "")?;
                    return Ok(2);
                }
                office_inventory::inspect_xlsx_with_defined_names(&policy, &input)
            } else {
                office_inventory::inspect(&policy, &input, format.into())
            };
            let Some(bytes) = bounded_json(&result, office_inventory::MAX_REPORT_BYTES) else {
                let error = error_value(
                    "security_rejected",
                    "Office inventory report exceeds output budget",
                    4,
                );
                emit(
                    &error,
                    as_json,
                    "Office inventory report exceeds output budget",
                )?;
                return Ok(4);
            };
            if as_json {
                io::stdout().lock().write_all(&bytes)?;
            } else {
                if let Some(inventory) = result.office_inventory {
                    println!("{} {} entries", inventory.unit_count, inventory.unit_kind);
                    match inventory.entries {
                        office_inventory::Entries::Presentation { slides } => {
                            for slide in slides {
                                println!(
                                    "{}: {}{}",
                                    slide.index,
                                    slide.id,
                                    if slide.hidden { " (hidden)" } else { "" }
                                );
                            }
                        }
                        office_inventory::Entries::Workbook { sheets } => {
                            for sheet in sheets {
                                println!(
                                    "{}: {:?} ({})",
                                    sheet.index, sheet.name, sheet.visibility
                                );
                            }
                        }
                    }
                }
                for diagnostic in result.report.diagnostics {
                    eprintln!("{}: {}", diagnostic.code, diagnostic.message);
                }
            }
            Ok(result.report.exit_code)
        }
        Command::Workflow(WorkflowCommand::DocumentOutline {
            input,
            start_block,
            max_entries,
            expect_sha256,
        }) => {
            let result = docx::navigation::outline(
                &policy,
                &input,
                docx::navigation::OutlineOptions {
                    start_block,
                    max_entries,
                    expect_sha256: expect_sha256.as_deref(),
                },
            );
            emit(&result, true, "")?;
            Ok(result.report.exit_code)
        }
        Command::Workflow(WorkflowCommand::DocumentBlocks {
            input,
            start_block,
            max_blocks,
            max_output_bytes,
            expect_sha256,
        }) => {
            let result = docx::navigation::blocks(
                &policy,
                &input,
                docx::navigation::WindowOptions {
                    start_block,
                    max_blocks,
                    max_output_bytes,
                    expect_sha256: expect_sha256.as_deref(),
                },
            );
            emit(&result, true, "")?;
            Ok(result.report.exit_code)
        }
        Command::Workflow(WorkflowCommand::DocumentInfo {
            input,
            sample_pages,
            sha256,
        }) => {
            let result =
                pdf_text::document_info_with_hash(&policy, &input, sample_pages.as_deref(), sha256);
            let exit_code = result.report.exit_code;
            if cli.json {
                emit(&result, true, "")?;
            } else {
                if let Some(info) = result.document_info {
                    let mut stdout = io::stdout().lock();
                    writeln!(stdout, "PDF pages: {}", info.pagination.count)?;
                    if let Some(digest) = result.report.input.sha256 {
                        writeln!(stdout, "Source SHA-256: {digest}")?;
                    }
                    for sample in info.sampled_pages {
                        writeln!(stdout, "Page {}: {}", sample.page, sample.status)?;
                        if let Some(diagnostic) = sample.diagnostic {
                            eprintln!("{}: {}", diagnostic.code, diagnostic.message);
                        }
                    }
                }
                for diagnostic in result.report.diagnostics {
                    eprintln!("{}: {}", diagnostic.code, diagnostic.message);
                }
            }
            Ok(exit_code)
        }
        Command::Workflow(WorkflowCommand::WechatExport {
            input,
            expect_sha256,
        }) => {
            let result =
                fileforge_core::wechat_export::extract(&policy, &input, expect_sha256.as_deref());
            let Some(encoded) =
                bounded_json(&result, fileforge_core::wechat_export::MAX_REPORT_BYTES)
            else {
                emit(
                    &error_value(
                        "security_rejected",
                        "WeChat export report exceeds the JSON byte budget",
                        4,
                    ),
                    true,
                    "",
                )?;
                return Ok(4);
            };
            io::stdout().lock().write_all(&encoded)?;
            Ok(result.report.exit_code)
        }
        Command::Document {
            input,
            to,
            no_sections,
            docx_body,
            revision_view,
            include_speaker_notes,
            slides,
            sections_only,
            expect_sha256,
            allow_partial_pdf_pages,
            pages,
        } => {
            if docx_body && !cli.json {
                eprintln!("invalid_arguments: --docx-body requires --json");
                return Ok(2);
            }
            if include_speaker_notes && !cli.json {
                eprintln!("invalid_arguments: --include-speaker-notes requires --json");
                return Ok(2);
            }
            if expect_sha256.is_some() && !docx_body && !sections_only && !include_speaker_notes {
                let message = "--expect-sha256 requires --docx-body, --sections-only or --include-speaker-notes";
                if cli.json {
                    emit(&error_value("invalid_arguments", message, 2), true, "")?;
                } else {
                    eprintln!("invalid_arguments: {message}");
                }
                return Ok(2);
            }
            if sections_only && !cli.json {
                eprintln!("invalid_arguments: --sections-only requires --json");
                return Ok(2);
            }
            if allow_partial_pdf_pages && !cli.json {
                eprintln!("invalid_arguments: --allow-partial-pdf-pages requires --json");
                return Ok(2);
            }
            if pages.is_some() && !cli.json {
                eprintln!("invalid_arguments: document --pages requires --json");
                return Ok(2);
            }
            if matches!(to, Some(DocumentTarget::Md)) {
                let message =
                    "document --to supports only text; Markdown is a conversion target, not a read";
                if cli.json {
                    emit(&error_value("invalid_arguments", message, 2), true, "")?;
                } else {
                    eprintln!("invalid_arguments: {message}");
                }
                return Ok(2);
            }
            let raw_text = matches!(to, Some(DocumentTarget::Text)) && !cli.json;
            let options = fileforge_core::document::DocumentOptions {
                allow_partial_pdf_pages,
                omit_sections: no_sections || raw_text,
                pages: pages.as_deref(),
            };
            let result = if docx_body {
                fileforge_core::document::extract_docx_body_with_view(
                    &policy,
                    &input,
                    no_sections,
                    expect_sha256.as_deref(),
                    revision_view.map(RevisionViewArg::into_core),
                )
            } else if include_speaker_notes {
                fileforge_core::document::extract_selected_pptx_with_speaker_notes(
                    &policy,
                    &input,
                    no_sections,
                    &pptx::Selection { slides },
                    expect_sha256.as_deref(),
                )
            } else if sections_only {
                fileforge_core::document::extract_pdf_sections_with_revision(
                    &policy,
                    &input,
                    options,
                    expect_sha256.as_deref(),
                )
            } else {
                fileforge_core::document::extract_with_options(&policy, &input, options)
            };
            if raw_text {
                if result.exit_code == 0 {
                    let mut stdout = io::stdout().lock();
                    stdout.write_all(result.text.as_bytes())?;
                    writeln!(stdout)?;
                } else {
                    for diagnostic in &result.diagnostics {
                        eprintln!("{}: {}", diagnostic.code, diagnostic.message);
                    }
                }
                return Ok(result.exit_code);
            }
            let Some(encoded) = bounded_json(&result, fileforge_core::document::MAX_JSON_BYTES)
            else {
                emit(
                    &error_value(
                        "security_rejected",
                        "Document report exceeds the JSON byte budget",
                        4,
                    ),
                    cli.json,
                    "security_rejected: document report exceeds budget",
                )?;
                return Ok(4);
            };
            if cli.json {
                io::stdout().lock().write_all(&encoded)?;
            } else if result.exit_code == 0 {
                let preamble = format!(
                    "Format: {}; source: {}; {} characters, {} sections. Stored text only: no rendering, OCR or network. Escaped report, not raw text.\n",
                    result.format,
                    result.source,
                    result.text_chars,
                    result.sections.len()
                );
                let Some(safe) = ascii_json(
                    &encoded,
                    fileforge_core::document::MAX_JSON_BYTES.saturating_sub(preamble.len()),
                ) else {
                    eprintln!("security_rejected: escaped document report exceeds byte budget");
                    return Ok(4);
                };
                let mut stdout = io::stdout().lock();
                stdout.write_all(preamble.as_bytes())?;
                stdout.write_all(&safe)?;
            } else {
                for diagnostic in &result.diagnostics {
                    eprintln!("{}: {}", diagnostic.code, diagnostic.message);
                }
            }
            Ok(result.exit_code)
        }
        Command::Extract(ExtractArgs {
            input,
            format,
            encoding,
            delimiter,
            ..
        }) => {
            let format = match format {
                ExtractionFormat::Csv => Delimiter::Csv,
                ExtractionFormat::Tsv => Delimiter::Tsv,
                ExtractionFormat::Xlsx
                | ExtractionFormat::Docx
                | ExtractionFormat::Pptx
                | ExtractionFormat::Pdf
                | ExtractionFormat::Doc
                | ExtractionFormat::Xls
                | ExtractionFormat::Ppt
                | ExtractionFormat::Odt
                | ExtractionFormat::Ods
                | ExtractionFormat::Odp
                | ExtractionFormat::Rtf
                | ExtractionFormat::Epub
                | ExtractionFormat::Text => {
                    unreachable!()
                }
            };
            let report = delimited::extract_with_options(
                &policy,
                &input,
                format,
                delimited::ExtractOptions {
                    encoding: encoding.unwrap_or(TableEncoding::Utf8).into(),
                    delimiter: delimiter.map(Into::into),
                },
            );
            // Serialize before writing anything: oversized output must not leak a partial table.
            let encoded = serde_json::to_vec(&report).map_err(io::Error::other)?;
            if encoded.len() + 1 > delimited::MAX_JSON_BYTES {
                emit(
                    &error_value(
                        "security_rejected",
                        "Extraction JSON exceeds 16 MiB output budget; no table emitted",
                        4,
                    ),
                    cli.json,
                    "security_rejected: extraction exceeds JSON output budget",
                )?;
                return Ok(4);
            }
            if cli.json {
                let mut out = io::stdout().lock();
                out.write_all(&encoded)?;
                writeln!(out)?;
            } else if let Some(table) = &report.table {
                // Escaped JSON rows keep control characters from becoming terminal commands.
                let mut out = io::stdout().lock();
                writeln!(
                    out,
                    "{} rows; maximum {} columns; all cells are strings",
                    table.row_count, table.column_count
                )?;
                for row in &table.rows {
                    serde_json::to_writer(&mut out, row).map_err(io::Error::other)?;
                    writeln!(out)?;
                }
            } else {
                for diagnostic in &report.report.diagnostics {
                    eprintln!("{}: {}", diagnostic.code, diagnostic.message);
                }
            }
            Ok(report.report.exit_code)
        }
        Command::Inspect { input, sha256 } => {
            let report = inspect_with_options(&policy, &input, InspectOptions { sha256 });
            let mut summary = format!(
                "{}: {} ({})",
                input.display(),
                report.status,
                report.input.detected_format.map_or("unknown", |f| f.name())
            );
            if let Some(digest) = &report.input.sha256 {
                summary.push_str(&format!("\nSHA-256: {digest}\nBytes hashed: {}\nThe hash is not a stable snapshot; concurrent changes are not prevented.", report.input.bytes_hashed.unwrap_or(0)));
            }
            emit(&report, cli.json, &summary)?;
            if !cli.json {
                for diagnostic in &report.diagnostics {
                    eprintln!("{}: {}", diagnostic.code, diagnostic.message);
                }
            }
            Ok(report.exit_code)
        }
        Command::Plan { input, to, format } => {
            let report = match (format, to.as_str()) {
                (Some(PlanFormat::Text), "html" | "md") => {
                    let target = if to == "html" {
                        plain_text::Target::Html
                    } else {
                        plain_text::Target::Md
                    };
                    // Validate the actual bounded conversion and discard the
                    // artifact. No destination is opened and no content is emitted.
                    plain_text::convert(&policy, &input, target).report
                }
                _ => match (to.as_str(), format.and_then(PlanFormat::delimiter)) {
                    ("csv" | "tsv", Some(source)) => {
                        let target = if to == "csv" {
                            delimited::Delimiter::Csv
                        } else {
                            delimited::Delimiter::Tsv
                        };
                        // Validate with the same converter and default policy as convert;
                        // retain only its report, never its generated cell content.
                        delimited_table::convert(
                            &policy,
                            &input,
                            source,
                            target,
                            delimited_table::ValuePolicy::RejectFormulaLike,
                        )
                        .report
                    }
                    ("html", Some(source)) => html::convert(&policy, &input, source).0,
                    ("md", Some(source)) => {
                        // Keep the default delimited policy identical to convert.
                        delimited_markdown::convert(
                            &policy,
                            &input,
                            source,
                            delimited_markdown::ValuePolicy::RejectFormulaLike,
                        )
                        .report
                    }
                    _ => plan(&policy, &input, &to),
                },
            };
            emit(
                &report,
                cli.json,
                &format!(
                    "{} -> {to}: {}. Planning only; no output was written.",
                    input.display(),
                    report.status
                ),
            )?;
            Ok(report.exit_code)
        }
        Command::Batch { inputs, jobs } => match batch_with_policy(
            &policy,
            &inputs,
            usize::from(jobs),
            BatchOptions {
                include_transient: cli.include_transient,
            },
        ) {
            Ok(report) => {
                emit(
                    &report,
                    cli.json,
                    &format!(
                        "{}: {} files inspected, {} skipped with {} workers",
                        report.status,
                        report.reports.len(),
                        report.skipped.len(),
                        report.jobs
                    ),
                )?;
                Ok(report.exit_code)
            }
            Err(error) => {
                emit(
                    &error_value(error.code, &error.message, error.exit_code),
                    cli.json,
                    &error.message,
                )?;
                Ok(error.exit_code)
            }
        },
        Command::Workflow(WorkflowCommand::BatchDocument(args)) => {
            match batch_document::execute(args, &policy) {
                Ok(report) => {
                    emit(&report, cli.json, &report.summary("document"))?;
                    Ok(report.exit_code)
                }
                Err(error) => emit_local_job(Err(error), cli.json, |_| String::new()),
            }
        }
        Command::Workflow(WorkflowCommand::EnginePreflight(_))
        | Command::Capabilities
        | Command::Formats
        | Command::Serve { .. } => unreachable!(),
    }
}
// Classify only the requested top-level command, not a root/path value named serve.
fn invokes_mcp(args: &[std::ffi::OsString]) -> bool {
    let mut args = args.iter().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--root" || arg == "--max-bytes" {
            args.next();
        } else if !arg.to_string_lossy().starts_with('-') {
            return arg == "serve";
        }
    }
    false
}
fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().collect();
    #[cfg(embedded_notices)]
    if args.len() == 2 && args[1] == "--licenses" {
        let mut bytes = &include_bytes!(concat!(env!("OUT_DIR"), "/notices.br"))[..];
        let mut out = io::BufWriter::new(io::stdout().lock());
        return match brotli::BrotliDecompress(&mut bytes, &mut out).and_then(|_| out.flush()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("output_error: {err}");
                ExitCode::FAILURE
            }
        };
    }
    let wants_json = args.iter().any(|arg| arg == "--json");
    let mcp_requested = invokes_mcp(&args);
    let parsed = Cli::command()
        .try_get_matches_from(args)
        .and_then(|matches| {
            let mut cli = Cli::from_arg_matches(&matches)?;
            cli.root_explicit =
                matches.value_source("root") == Some(clap::parser::ValueSource::CommandLine);
            Ok(cli)
        });
    let cli = match parsed {
        Ok(cli) => cli,
        Err(error) => {
            let help = matches!(
                error.kind(),
                clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion
            );
            if mcp_requested {
                if writeln!(io::stderr().lock(), "{error}").is_err() {
                    return ExitCode::from(1);
                }
            } else if wants_json && !help {
                if emit(
                    &error_value("invalid_arguments", &error.to_string(), 2),
                    true,
                    "",
                )
                .is_err()
                {
                    return ExitCode::from(1);
                }
            } else if error.print().is_err() {
                return ExitCode::from(1);
            }
            return ExitCode::from(if help { 0 } else { 2 });
        }
    };
    match run(cli) {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("output_error: {error}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ascii_json_preserves_ascii_and_encodes_unicode_exactly() {
        let ascii: Vec<u8> = (0..=126).collect();
        assert_eq!(ascii_json(&ascii, ascii.len()), Some(ascii.clone()));
        assert!(ascii_json(&ascii, ascii.len() - 1).is_none());
        for (text, expected) in [
            ("", ""),
            ("Hello, 123!", "Hello, 123!"),
            ("\u{7f}", r"\u007f"),
            ("é雪", r"\u00e9\u96ea"),
            ("\u{ffff}", r"\uffff"),
            ("\u{10000}", r"\ud800\udc00"),
            ("\u{10ffff}", r"\udbff\udfff"),
            ("a😀z", r"a\ud83d\ude00z"),
        ] {
            assert_eq!(
                ascii_json(text.as_bytes(), expected.len()),
                Some(expected.as_bytes().to_vec())
            );
            for limit in 0..expected.len() {
                assert!(ascii_json(text.as_bytes(), limit).is_none());
            }
        }
        assert!(ascii_json(&[0xff], usize::MAX).is_none());
    }

    #[test]
    fn ascii_json_budget_includes_serialized_newline() {
        for (text, expected) in [
            ("雪", "\"\\u96ea\"\n"),
            ("😀", "\"\\ud83d\\ude00\"\n"),
            ("\u{7f}", "\"\\u007f\"\n"),
        ] {
            let serialized = bounded_json(&text, expected.len()).unwrap();
            assert_eq!(
                ascii_json(&serialized, expected.len()),
                Some(expected.as_bytes().to_vec())
            );
            assert!(ascii_json(&serialized, expected.len() - 1).is_none());
        }
    }

    #[test]
    fn bounded_json_checks_escaping_and_newline() {
        assert_eq!(bounded_json(&"a", 4), Some(b"\"a\"\n".to_vec()));
        assert!(bounded_json(&"a", 3).is_none());
        assert!(bounded_json(&"\u{1b}".repeat(100), 500).is_none());
        assert!(bounded_json(&"", 0).is_none());
    }
}
