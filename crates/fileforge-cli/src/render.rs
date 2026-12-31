//! Explicit, operator-managed local rendering. This is not a sandbox.
pub(super) mod batch;
#[cfg(feature = "pptx-render-native")]
mod font_check;
#[cfg(any(feature = "word-render-native", feature = "pptx-render-native"))]
pub(super) mod native_office;
#[cfg(feature = "pdf-render-native")]
mod native_pdf;

use clap::{Args, ValueEnum};
use fileforge_core::{
    cfb::Cfb, detect, inspect_with_options, legacy, sha256_bytes, standard_office_package, Error,
    Format, InspectOptions, Policy,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Cursor, Read, Seek, Write};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub(super) const MAX_INPUT_BYTES: u64 = 64 * 1024 * 1024;
pub(super) const MAX_PDF_BYTES: u64 = 128 * 1024 * 1024;
const MAX_OUTPUT_BYTES: u64 = 256 * 1024 * 1024;
const DEFAULT_OUTPUT_BYTES: u64 = 128 * 1024 * 1024;
const DEFAULT_TOTAL_PIXELS: u64 = 256_000_000;
const MAX_TOTAL_PIXELS: u64 = 1_000_000_000;
pub(super) const MAX_SOURCE_PDF_PAGES: u32 = 5000;
pub(super) const MAX_SELECTED_PAGES: u32 = 256;
const MAX_SIDE: u32 = 4096;
const DEFAULT_SIDE: u32 = 1600;
const DEFAULT_JPEG_QUALITY: u8 = 90;
const MAX_BATCH_PAGES: u32 = 8;
const MAX_BATCH_PIXELS: u64 = 24 * 1024 * 1024;
const POPPLER_PNG_WORKERS: u8 = if cfg!(target_os = "macos") { 2 } else { 1 };
const MACOS_YAHEI_FALLBACKS: [&str; 2] = ["Hiragino Sans GB", "PingFang SC"];
const PRESENTATION_FONT_FORMATS: [&str; 3] = ["ppt", "pptx", "odp"];
const NATIVE_CACHE_PAGES: usize = 8;
const MAX_MISSING_FAMILIES: usize = 16;
const MAX_FAMILY_CHARS: usize = 100;
const DEFAULT_PDF_TIMEOUT_SECS: u64 = 90;
const DEFAULT_OFFICE_TIMEOUT_SECS: u64 = 120;

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum Backend {
    Wordcraft,
    Deckcraft,
    WordcraftNative,
    DeckcraftNative,
    Libreoffice,
    Poppler,
    Hayro,
}

impl Backend {
    fn name(self) -> &'static str {
        match self {
            Self::Wordcraft => "wordcraft",
            Self::Deckcraft => "deckcraft",
            Self::WordcraftNative => "wordcraft-native",
            Self::DeckcraftNative => "deckcraft-native",
            Self::Libreoffice => "libreoffice",
            Self::Poppler => "poppler",
            Self::Hayro => "hayro",
        }
    }

    fn is_native_office(self) -> bool {
        matches!(self, Self::WordcraftNative | Self::DeckcraftNative)
    }
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum Target {
    Png,
    Jpg,
    Pdf,
}

impl Target {
    fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpg => "jpg",
            Self::Pdf => "pdf",
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum OfficeRasterizer {
    Hayro,
}

#[derive(Args)]
pub(super) struct RenderArgs {
    input: PathBuf,
    /// Select a backend explicitly. Native backends require their named build features.
    #[arg(long, value_enum)]
    backend: Backend,
    /// Absolute path to wordcraft-cli, deckcraft-cli or soffice (soffice.com on Windows).
    #[arg(long)]
    office_exe: Option<PathBuf>,
    /// Require a WordCraft build whose convert command supports --strict.
    #[arg(long)]
    wordcraft_strict: bool,
    /// Absolute directory containing pdfinfo and, for page images, pdftoppm. Poppler routes only.
    #[arg(long, required_if_eq_any = [("backend", "wordcraft"), ("backend", "deckcraft"), ("backend", "poppler")])]
    poppler_bin: Option<PathBuf>,
    /// Use Hayro for LibreOffice PNG/JPG, without Poppler (pdf-render-native build).
    #[arg(long, value_enum)]
    rasterizer: Option<OfficeRasterizer>,
    /// Existing operator-controlled parent directory for the new job directory.
    #[arg(long)]
    output_dir: PathBuf,
    /// Acknowledge that external renderers run with your OS permissions.
    #[arg(long)]
    trusted_input: bool,
    #[arg(long, value_enum, default_value = "png")]
    to: Target,
    /// Exact visible worksheet name. LibreOffice XLSX only.
    #[arg(long)]
    sheet: Option<String>,
    /// Print an in-bounds A1 cell or rectangle such as A1:B10. Requires --sheet.
    #[arg(long, requires = "sheet")]
    range: Option<String>,
    /// LibreOffice Calc only. Export one page per sheet, including hidden sheets.
    #[arg(long, conflicts_with_all = ["sheet", "range"])]
    whole_sheet: bool,
    /// One-based pages of the exported PDF, e.g. 1,3-5. Omit or use all for every page. PNG/JPG only.
    #[arg(long)]
    pages: Option<String>,
    /// Hayro PDF input only. Size images in page-box coordinates, ignoring PDF UserUnit.
    #[arg(long)]
    pdf_box_units: bool,
    /// Hayro PDF input only. Limit the full document before page selection (default 5000).
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..=i64::from(MAX_SOURCE_PDF_PAGES)))]
    max_source_pages: Option<u32>,
    /// DeckCraft native PNG/JPG only. Use original slide numbers, including hidden slides.
    #[arg(long)]
    original_slides: bool,
    /// Require this SHA-256 for the staged source bytes before starting a renderer.
    #[arg(long)]
    expect_sha256: Option<String>,
    #[command(flatten)]
    limits: RenderLimits,
    /// Total render budget (default 90 seconds for PDF input, 120 for Office).
    #[arg(long, value_parser = clap::value_parser!(u64).range(1..=600))]
    timeout_secs: Option<u64>,
}

#[derive(Args, Clone, Copy)]
struct RenderLimits {
    /// Longest image edge in pixels, preserving the PDF page aspect ratio (default 1600).
    #[arg(long, value_parser = clap::value_parser!(u32).range(64..=i64::from(MAX_SIDE)))]
    max_side: Option<u32>,
    /// JPEG quality from 1 to 100 (default 90, JPG output only).
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=100))]
    jpeg_quality: Option<u8>,
    /// Cumulative pixels across images in one input (default 256000000).
    #[arg(long, value_parser = clap::value_parser!(u64).range(1..=MAX_TOTAL_PIXELS))]
    max_total_pixels: Option<u64>,
    /// Cumulative artifact bytes in one input (default 134217728).
    #[arg(long, value_parser = clap::value_parser!(u64).range(1..=MAX_OUTPUT_BYTES))]
    max_output_bytes: Option<u64>,
}

impl RenderLimits {
    fn validate(self, target: Target) -> Result<(), Error> {
        if self.jpeg_quality.is_some() && target != Target::Jpg {
            return Err(invalid("--jpeg-quality requires --to jpg"));
        }
        if target == Target::Pdf && (self.max_side.is_some() || self.max_total_pixels.is_some()) {
            return Err(invalid(
                "--max-side and --max-total-pixels apply to PNG/JPG only",
            ));
        }
        Ok(())
    }
}

fn render_limit_capabilities() -> Value {
    json!({
        "max_side": {"default": DEFAULT_SIDE, "min": 64, "max": MAX_SIDE},
        "jpeg_quality": {"default": DEFAULT_JPEG_QUALITY, "min": 1, "max": 100},
        "max_total_pixels": {"default": DEFAULT_TOTAL_PIXELS, "min": 1, "max": MAX_TOTAL_PIXELS},
        "max_output_bytes": {"default": DEFAULT_OUTPUT_BYTES, "min": 1, "max": MAX_OUTPUT_BYTES}
    })
}

pub(super) fn capabilities() -> Value {
    let mut report = json!({
        "available": cfg!(any(unix, windows)),
        "command": "render",
        "document_to_image": cfg!(any(unix, windows)),
        "document_to_pdf": cfg!(any(unix, windows)),
        "pdf_to_image": cfg!(any(unix, windows)),
        "page_rasterization": cfg!(any(unix, windows)),
        "office_visual_fidelity": false,
        "html_conversion_is_rendering": false,
        "text_extraction_is_rendering": false,
        "extract_image_is_rendering": false,
        "extract_image_contract": "original_embedded_bytes_structure_only",
        "external_process_or_network_used": cfg!(any(unix, windows)),
        "external_processes": true,
        "process_lifetime": process_lifetime(),
        "libreoffice_font_policy": if cfg!(target_os = "macos") { "respect_FONTCONFIG_FILE_else_native_system_directories" } else { "engine_default" },
        "sandboxed": false,
        "automatic_fallback": false,
        "spreadsheet_whole_sheet": {
            "flag": "--whole-sheet",
            "backend": "libreoffice",
            "from": ["xls", "xlsx", "ods"],
            "to": ["png", "jpg", "pdf"],
            "includes_hidden_sheets": true,
            "conflicts_with": ["--sheet", "--range"]
        },
        "required_flag": "--trusted-input",
        "backends": [
            {"name": "wordcraft", "from": ["doc", "docx"], "to": ["png", "jpg", "pdf"], "strict_flag": "--wordcraft-strict"},
            {"name": "deckcraft", "from": ["pptx"], "to": ["png", "jpg", "pdf"]},
            {"name": "libreoffice", "from": ["doc", "docx", "ppt", "pptx", "xls", "xlsx", "odt", "odp", "ods", "rtf"], "to": ["png", "jpg", "pdf"], "spreadsheet_page_policy": "calc_print_layout", "xlsx_print_selection": {"sheet_flag": "--sheet", "range_flag": "--range", "max_area_cells": fileforge_core::xlsx::print::MAX_PRINT_CELLS}},
            {"name": "poppler", "from": ["pdf"], "to": ["png", "jpg"]}
        ],
        "native_pdf": {
            "available": cfg!(feature = "pdf-render-native"),
            "feature": "pdf-render-native",
            "backend": "hayro",
            "backend_version": "0.8.0",
            "from": ["pdf"],
            "to": ["png", "jpg"],
            "external_processes": false,
            "required_flags": ["--output-dir"],
            "max_upscale": 2,
            "background": "white",
            "timeout_scope": "before_and_after_each_synchronous_stage",
            "page_order": "source_order",
            "office_exports": {
                "available": cfg!(feature = "pdf-render-native"),
                "backend": "libreoffice",
                "rasterizer_flag": "--rasterizer",
                "rasterizer": "hayro",
                "to": ["png", "jpg"],
                "requires_poppler": false
            }
        },
        "native_office": [
            {"name": "wordcraft-native", "feature": "word-render-native", "available": cfg!(feature = "word-render-native"), "from": ["doc", "docx"], "to": ["png", "jpg", "pdf"], "external_processes": false, "required_flag": "--trusted-input"},
            {"name": "deckcraft-native", "feature": "pptx-render-native", "available": cfg!(feature = "pptx-render-native"), "from": ["pptx"], "to": ["png", "jpg", "pdf"], "external_processes": false, "required_flag": "--trusted-input", "original_slide_flag": "--original-slides",
             "font_check": {"scope": "selected_slide_text_and_tables", "max_missing_families": MAX_MISSING_FAMILIES, "max_family_chars": MAX_FAMILY_CHARS, "glyph_coverage_checked": false}}
        ],
        "dependency_probe_performed": false,
        "mcp_available": false,
        "consumer_guidance": "Use render with explicit, trusted local executables. Page numbers refer to the exported PDF.",
        "max_input_bytes": MAX_INPUT_BYTES,
        "max_pdf_bytes": MAX_PDF_BYTES,
        "max_output_bytes": MAX_OUTPUT_BYTES,
        "max_pages": MAX_SELECTED_PAGES,
        "max_source_pdf_pages": MAX_SOURCE_PDF_PAGES,
        "max_selected_pages": MAX_SELECTED_PAGES,
        "expected_source_sha256_flag": "--expect-sha256",
        "max_side": MAX_SIDE,
        "output_controls": render_limit_capabilities(),
        "timeout_secs_defaults": {"poppler": DEFAULT_PDF_TIMEOUT_SECS, "hayro": DEFAULT_PDF_TIMEOUT_SECS, "office": DEFAULT_OFFICE_TIMEOUT_SECS},
        "page_selection": {"default": "all", "all_value": "all", "order": "exported_pdf_source_order", "one_job_multiple_outputs": true}
    });
    report["libreoffice_macos_yahei_fallbacks"] = if cfg!(target_os = "macos") {
        json!({"from": PRESENTATION_FONT_FORMATS, "families": MACOS_YAHEI_FALLBACKS})
    } else {
        Value::Null
    };
    report["poppler_max_png_workers_per_document"] = json!(POPPLER_PNG_WORKERS);
    report["native_pdf"]["max_pages_per_render_cache"] =
        json!(cfg!(feature = "pdf-render-native").then_some(NATIVE_CACHE_PAGES));
    report["native_pdf"]["pdf_box_units_flag"] = json!("--pdf-box-units");
    report["native_pdf"]["max_source_pages_flag"] = json!("--max-source-pages");
    report
}

#[derive(Serialize)]
pub(super) struct Artifact {
    source_page: Option<u32>,
    path: PathBuf,
    width: Option<u32>,
    height: Option<u32>,
    size_bytes: usize,
    sha256: String,
}

fn error(code: &'static str, message: impl Into<String>, exit_code: u8) -> Error {
    Error {
        code,
        message: message.into(),
        exit_code,
    }
}

pub(super) fn invalid(message: impl Into<String>) -> Error {
    error("invalid_arguments", message, 2)
}

pub(super) fn io_error(err: io::Error) -> Error {
    error("render_io_error", err.to_string(), 1)
}

fn limit(message: impl Into<String>) -> Error {
    error("security_rejected", message, 4)
}

pub(super) fn bad_artifact(message: impl Into<String>) -> Error {
    error("invalid_render_artifact", message, 2)
}

pub(super) fn read_bounded(file: File, cap: u64) -> Result<Vec<u8>, Error> {
    if file.metadata().map_err(io_error)?.len() > cap {
        return Err(limit("File exceeds its byte budget"));
    }
    let mut bytes = Vec::new();
    file.take(cap + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() as u64 > cap {
        return Err(limit("File exceeds its byte budget"));
    }
    Ok(bytes)
}

pub(super) fn artifact_file(path: &Path) -> Result<File, Error> {
    let meta = fs::symlink_metadata(path)
        .map_err(|_| bad_artifact("Renderer did not produce the expected file"))?;
    if !meta.is_file() {
        return Err(bad_artifact("Expected a regular renderer output file"));
    }
    File::open(path).map_err(io_error)
}

fn staged_input(
    policy: &Policy,
    input: &Path,
    cap: u64,
    scratch: &Path,
) -> Result<(&'static str, PathBuf, String), Error> {
    let mut source = policy.open(input)?;
    let mut header = [0; 5];
    let is_pdf = match source.read_exact(&mut header) {
        Ok(()) => &header == b"%PDF-",
        Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => false,
        Err(err) => return Err(io_error(err)),
    };
    source.rewind().map_err(io_error)?;
    if is_pdf {
        let (path, digest) = stage_pdf(source, cap, scratch)?;
        return Ok(("pdf", path, digest));
    }
    let bytes = read_bounded(source, cap)?;
    let path = scratch.join("input");
    let sha256 = sha256_bytes(&bytes);
    fs::write(&path, &bytes).map_err(io_error)?;
    let format = match detect(&bytes) {
        Format::Pdf => "pdf",
        Format::Rtf => "rtf",
        Format::Zip => standard_office_package(&bytes)?.unwrap_or_default(),
        Format::Ole2 => legacy_format(bytes)?.unwrap_or_default(),
        _ => "",
    };
    if format.is_empty() {
        return Err(error(
            "unsupported_render_format",
            "Expected DOC, DOCX, PPT, PPTX, XLS, XLSX, ODT, ODP, ODS, RTF or PDF",
            3,
        ));
    }
    let named = path.with_extension(format);
    fs::rename(path, &named).map_err(io_error)?;
    Ok((format, named, sha256))
}

pub(super) fn stage_pdf(
    source: File,
    cap: u64,
    scratch: &Path,
) -> Result<(PathBuf, String), Error> {
    // Avoid holding an otherwise unused input-sized buffer while copying.
    let leaf = Path::new("input.pdf");
    let path = scratch.join(leaf);
    if source.metadata().map_err(io_error)?.len() > cap {
        return Err(limit("File exceeds its byte budget"));
    }
    let mut snapshot = File::create_new(&path).map_err(io_error)?;
    let copied = io::copy(&mut source.take(cap + 1), &mut snapshot).map_err(io_error)?;
    drop(snapshot);
    if copied > cap {
        return Err(limit("File exceeds its byte budget"));
    }
    let report = inspect_with_options(
        &Policy::new(scratch, cap)?,
        leaf,
        InspectOptions { sha256: true },
    );
    if let Some(diagnostic) = report.diagnostics.first() {
        return Err(error(
            "render_pdf_stage_failed",
            &diagnostic.message,
            report.exit_code,
        ));
    }
    if report.input.detected_format != Some(Format::Pdf) {
        return Err(error("unsupported_pdf_input", "Expected a PDF input", 3));
    }
    let digest = report
        .input
        .sha256
        .ok_or_else(|| bad_artifact("Missing staged PDF digest"))?;
    Ok((path, digest))
}

pub(super) fn legacy_format(bytes: Vec<u8>) -> Result<Option<&'static str>, Error> {
    let cfb = Cfb::open(bytes)?;
    if cfb.stream("EncryptedPackage").is_some() && cfb.stream("EncryptionInfo").is_some() {
        return Err(error("encrypted_document", "Encrypted Office package", 3));
    }
    Ok(match legacy::kind_of(&cfb) {
        Some(legacy::Kind::Doc) => Some("doc"),
        Some(legacy::Kind::Ppt) => Some("ppt"),
        Some(legacy::Kind::Xls) => {
            let workbook = cfb.stream("Workbook").or_else(|| cfb.stream("Book"));
            let workbook = workbook.ok_or_else(|| invalid("Expected an XLS workbook stream"))?;
            check_xls_globals(&cfb.stream_bytes(workbook)?)?;
            Some("xls")
        }
        None => None,
    })
}

fn check_xls_globals(mut workbook: &[u8]) -> Result<(), Error> {
    let invalid_workbook = || error("invalid_xls_workbook", "Malformed XLS workbook globals", 2);
    if !workbook.starts_with(&[0x09, 0x08]) {
        return Err(invalid_workbook());
    }
    // FILEPASS and VBA project or macro-sheet declarations occur in globals,
    // before the first EOF. Leave sheet data and layout to Calc.
    while let Some(header) = workbook.get(..4) {
        let id = u16::from_le_bytes([header[0], header[1]]);
        let len = usize::from(u16::from_le_bytes([header[2], header[3]]));
        let end = 4 + len;
        let body = workbook.get(4..end).ok_or_else(invalid_workbook)?;
        match id {
            0x000a => return Ok(()),
            0x002f => return Err(error("encrypted_document", "Encrypted XLS workbook", 3)),
            0x00d3 => {
                return Err(error(
                    "unsupported_macro_workbook",
                    "XLS workbook declares a VBA project",
                    3,
                ))
            }
            0x0085 if matches!(body.get(5).copied(), Some(0x01 | 0x06)) => {
                return Err(error(
                    "unsupported_macro_workbook",
                    "XLS workbook declares a macro sheet",
                    3,
                ));
            }
            _ => {}
        }
        workbook = &workbook[end..];
    }
    Err(invalid_workbook())
}

pub(super) fn executable(path: &Path, label: &str) -> Result<PathBuf, Error> {
    if !path.is_absolute() {
        return Err(invalid(format!(
            "{label} requires an absolute executable path"
        )));
    }
    #[cfg(windows)]
    if !path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe") || ext.eq_ignore_ascii_case("com"))
    {
        return Err(invalid(format!("{label} requires a Windows .exe or .com")));
    }
    if !path.is_file() {
        return Err(error(
            "render_dependency_missing",
            format!("{label} executable does not exist"),
            3,
        ));
    }
    Ok(path.to_path_buf())
}

pub(super) fn poppler_path(bin: &Path, name: &str) -> Result<PathBuf, Error> {
    executable(
        &bin.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)),
        name,
    )
}

pub(super) fn process_lifetime() -> &'static str {
    if cfg!(windows) {
        "windows_job_object"
    } else if cfg!(unix) {
        "unix_process_group_on_exit"
    } else {
        "direct_process_only"
    }
}

pub(super) fn run_process(
    command: Command,
    label: &str,
    scratch: &Path,
    deadline: Instant,
    stdout: Stdio,
) -> Result<(), Error> {
    run_process_with_stdio(command, label, scratch, deadline, stdout, Stdio::null())
}

pub(super) fn run_process_with_stdio(
    mut command: Command,
    label: &str,
    scratch: &Path,
    deadline: Instant,
    stdout: Stdio,
    stderr: Stdio,
) -> Result<(), Error> {
    if Instant::now() >= deadline {
        return Err(error("render_timeout", "Render deadline exceeded", 1));
    }
    command
        .current_dir(scratch)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stderr(stderr)
        .stdout(stdout);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let start_error = |err| {
        error(
            "render_process_start_failed",
            format!("Could not start {label}: {err}"),
            1,
        )
    };
    #[cfg(windows)]
    let (mut child, job) = super::windows_job::Job::spawn(&mut command).map_err(start_error)?;
    #[cfg(not(windows))]
    let mut child = command.spawn().map_err(start_error)?;
    drop(command);
    let (result, exited) = loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break (Ok(()), true),
            Ok(Some(status)) => {
                break (
                    Err(error(
                        "render_process_failed",
                        format!("{label} exited with {status}"),
                        1,
                    )),
                    true,
                )
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(15)),
            Ok(None) => {
                break (
                    Err(error(
                        "render_timeout",
                        format!("{label} exceeded the render deadline"),
                        1,
                    )),
                    false,
                )
            }
            Err(err) => break (Err(io_error(err)), false),
        }
    };
    #[cfg(windows)]
    {
        job.finish().map_err(|err| {
            error(
                "render_process_cleanup_failed",
                format!("Could not confirm that {label} stopped: {err}"),
                1,
            )
        })?;
        if !exited {
            child.wait().map_err(io_error)?;
        }
    }
    #[cfg(unix)]
    {
        // Always close the group we created, including descendants left behind
        // by an engine that has already exited successfully or with an error.
        // Descendants that created a new session/group require host supervision.
        let stopped = unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
        if stopped != 0 && io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH) {
            return Err(error(
                "render_process_cleanup_failed",
                format!(
                    "Could not stop {label}'s process group: {}",
                    io::Error::last_os_error()
                ),
                1,
            ));
        }
    }
    #[cfg(not(windows))]
    if !exited {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

fn profile_uri(path: &Path) -> Result<String, Error> {
    let raw = path
        .to_str()
        .ok_or_else(|| invalid("LibreOffice profile path must be UTF-8"))?;
    #[cfg(windows)]
    let raw = raw.strip_prefix(r"\\?\").unwrap_or(raw).replace('\\', "/");
    #[cfg(windows)]
    let mut uri = String::from("file:///");
    #[cfg(not(windows))]
    let mut uri = String::from("file://");
    use std::fmt::Write as _;
    for byte in raw.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' | b':' => {
                uri.push(char::from(byte))
            }
            _ => write!(uri, "%{byte:02X}").expect("writing to String"),
        }
    }
    Ok(uri)
}

pub(super) fn setup_libreoffice(
    command: &mut Command,
    scratch: &Path,
    presentation_fonts: bool,
) -> Result<(), Error> {
    let profile = scratch.join("profile");
    fs::create_dir_all(profile.join("user")).map_err(io_error)?;
    fs::write(
        profile.join("user/registrymodifications.xcu"),
        r#"<?xml version="1.0" encoding="UTF-8"?>
<oor:items xmlns:oor="http://openoffice.org/2001/registry">
<item oor:path="/org.openoffice.Office.Common/Security/Scripting"><prop oor:name="MacroSecurityLevel" oor:op="fuse"><value>3</value></prop></item>
</oor:items>"#,
    ).map_err(io_error)?;
    #[cfg(target_os = "macos")]
    if std::env::var_os("FONTCONFIG_FILE").is_none() {
        let cache = macos_font_cache().unwrap_or_else(|| scratch.join("font-cache"));
        command.env(
            "FONTCONFIG_FILE",
            macos_fontconfig(scratch, &cache, presentation_fonts)?,
        );
    }
    #[cfg(not(target_os = "macos"))]
    let _ = presentation_fonts;
    command
        .arg(format!("-env:UserInstallation={}", profile_uri(&profile)?))
        .args(["--headless", "--nologo", "--nodefault", "--norestore"]);
    Ok(())
}

#[cfg(target_os = "macos")]
fn macos_font_cache() -> Option<PathBuf> {
    use std::ffi::{CStr, OsStr};
    use std::os::unix::ffi::OsStrExt;

    let mut path = [0; libc::PATH_MAX as usize];
    // confstr returns the required capacity, including the trailing NUL.
    let len = unsafe {
        libc::confstr(
            libc::_CS_DARWIN_USER_CACHE_DIR,
            path.as_mut_ptr().cast(),
            path.len(),
        )
    };
    let dir = CStr::from_bytes_with_nul(path.get(..len)?).ok()?;
    // Darwin returns a trailing slash. Strip it before inspecting the entry.
    let root = PathBuf::from_iter(Path::new(OsStr::from_bytes(dir.to_bytes())).components());
    private_font_cache(&root)
}

#[cfg(target_os = "macos")]
fn private_font_cache(root: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};

    let uid = unsafe { libc::geteuid() };
    let private_directory = |path: &Path| {
        fs::symlink_metadata(path).is_ok_and(|metadata| {
            metadata.is_dir() && metadata.uid() == uid && metadata.mode() & 0o777 == 0o700
        })
    };
    if !root.is_absolute() || root.to_str().is_none() || !private_directory(root) {
        return None;
    }
    let cache = root.join("com.fileforge.fontconfig");
    match fs::DirBuilder::new().mode(0o700).create(&cache) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
        Err(_) => return None,
    }
    private_directory(&cache).then_some(cache)
}

#[cfg(target_os = "macos")]
fn macos_fontconfig(
    scratch: &Path,
    cache: &Path,
    presentation_fonts: bool,
) -> Result<PathBuf, Error> {
    fn escaped(path: &Path) -> String {
        path.to_string_lossy()
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&apos;")
    }
    let mut directories = vec![
        PathBuf::from("/System/Library/Fonts"),
        PathBuf::from("/Library/Fonts"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        directories.push(PathBuf::from(home).join("Library/Fonts"));
    }
    if let Ok(entries) = fs::read_dir("/System/Library/AssetsV2") {
        directories.extend(entries.flatten().filter_map(|entry| {
            (entry
                .file_name()
                .to_string_lossy()
                .starts_with("com_apple_MobileAsset_Font")
                && entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .then(|| entry.path())
        }));
    }
    directories.sort();
    let mut xml = String::from("<?xml version=\"1.0\"?><!DOCTYPE fontconfig SYSTEM \"urn:fontconfig:fonts.dtd\"><fontconfig>");
    for directory in directories.into_iter().filter(|path| path.is_dir()) {
        xml.push_str(&format!("<dir>{}</dir>", escaped(&directory)));
    }
    if presentation_fonts {
        // Keep the requested family first. Scope the fallback to presentation
        // rendering because it can change the pagination of printed sheets.
        let [primary, secondary] = MACOS_YAHEI_FALLBACKS;
        for family in ["Microsoft YaHei", "微软雅黑"] {
            xml.push_str(&format!(
                r#"<alias binding="same"><family>{family}</family><accept><family>{primary}</family><family>{secondary}</family></accept></alias>"#
            ));
        }
    }
    xml.push_str(&format!(
        "<cachedir>{}</cachedir></fontconfig>",
        escaped(cache)
    ));
    let config = scratch.join("fonts.conf");
    fs::write(&config, xml).map_err(io_error)?;
    Ok(config)
}

fn libreoffice_command(
    command: &mut Command,
    input: &Path,
    format: &str,
    scratch: &Path,
    whole_sheet: bool,
) -> Result<(), Error> {
    const WRITER: &str = "pdf:writer_pdf_Export";
    const IMPRESS: &str =
        r#"pdf:impress_pdf_Export:{"ExportHiddenSlides":{"type":"boolean","value":"true"}}"#;
    const CALC: &str =
        r#"pdf:calc_pdf_Export:{"SinglePageSheets":{"type":"boolean","value":"false"}}"#;
    const CALC_WHOLE_SHEET: &str =
        r#"pdf:calc_pdf_Export:{"SinglePageSheets":{"type":"boolean","value":"true"}}"#;
    let calc = if whole_sheet { CALC_WHOLE_SHEET } else { CALC };
    let (input_filter, output_filter) = match format {
        "doc" => ("MS Word 97", WRITER),
        "docx" => ("Office Open XML Text", WRITER),
        "odt" => ("writer8", WRITER),
        "rtf" => ("Rich Text Format", WRITER),
        "ppt" => ("MS PowerPoint 97", IMPRESS),
        "pptx" => ("Impress MS PowerPoint 2007 XML", IMPRESS),
        "odp" => ("impress8", IMPRESS),
        "xls" => ("MS Excel 97", calc),
        "xlsx" => ("Calc Office Open XML", calc),
        "ods" => ("calc8", calc),
        _ => unreachable!("backend admission checked above"),
    };
    setup_libreoffice(
        command,
        scratch,
        PRESENTATION_FONT_FORMATS.contains(&format),
    )?;
    command
        .arg(format!("--infilter={input_filter}"))
        .args(["--convert-to", output_filter, "--outdir"])
        .arg(scratch)
        .arg(input);
    Ok(())
}

pub(super) fn pdf_pages(
    pdf: &Path,
    info: &Path,
    scratch: &Path,
    deadline: Instant,
) -> Result<u32, Error> {
    let file = artifact_file(pdf)?;
    if file.metadata().map_err(io_error)?.len() > MAX_PDF_BYTES {
        return Err(limit("Intermediate PDF exceeds its byte budget"));
    }
    let mut header = [0; 5];
    if (&file).read_exact(&mut header).is_err() || &header != b"%PDF-" {
        return Err(bad_artifact("Expected a PDF header"));
    }
    drop(file);
    let log = scratch.join("pdfinfo.txt");
    let mut command = Command::new(info);
    command.arg(pdf);
    run_process(
        command,
        "pdfinfo",
        scratch,
        deadline,
        File::create(&log).map_err(io_error)?.into(),
    )?;
    let bytes = read_bounded(File::open(log).map_err(io_error)?, 256 * 1024)?;
    let output = String::from_utf8_lossy(&bytes);
    let field = |name: &str| {
        output
            .lines()
            .rev()
            .find_map(|line| line.strip_prefix(name).map(str::trim))
    };
    if field("Encrypted:") != Some("no") {
        return Err(error(
            "encrypted_or_unknown_pdf",
            "Expected an unencrypted PDF",
            3,
        ));
    }
    let count = field("Pages:")
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|&n| n != 0)
        .ok_or_else(|| bad_artifact("pdfinfo did not report a positive page count"))?;
    if count > MAX_SOURCE_PDF_PAGES {
        return Err(limit(format!(
            "The source PDF exceeds the {MAX_SOURCE_PDF_PAGES}-page budget"
        )));
    }
    Ok(count)
}

pub(super) fn selected_pages(spec: Option<&str>, count: u32) -> Result<Vec<u32>, Error> {
    let spec = spec.filter(|value| *value != "all");
    let too_many = || {
        limit(format!(
            "At most {MAX_SELECTED_PAGES} PDF pages may be selected in one job"
        ))
    };
    let Some(spec) = spec else {
        if count > MAX_SELECTED_PAGES {
            return Err(too_many());
        }
        return Ok((1..=count).collect());
    };
    let invalid_selection =
        || invalid("Use distinct one-based PDF page numbers or ranges such as 1,3-5");
    let mut pages = BTreeSet::new();
    let parse = |s: &str| {
        s.parse::<u32>()
            .ok()
            .filter(|&n| n > 0 && n <= count && s == n.to_string())
            .ok_or_else(invalid_selection)
    };
    for range in spec.split(',') {
        let (first, last) = match range.split_once('-') {
            Some((first, last)) => (parse(first)?, parse(last)?),
            None => (parse(range)?, parse(range)?),
        };
        if first > last {
            return Err(invalid_selection());
        }
        for page in first..=last {
            if !pages.insert(page) {
                return Err(invalid_selection());
            }
            if pages.len() > MAX_SELECTED_PAGES as usize {
                return Err(too_many());
            }
        }
    }
    Ok(pages.into_iter().collect())
}

fn png_dimensions(bytes: &[u8], max_side: u32) -> Result<(u32, u32), Error> {
    let invalid_png = |_| bad_artifact("Invalid PNG image data");
    let mut reader = png::Decoder::new(Cursor::new(bytes))
        .read_info()
        .map_err(invalid_png)?;
    let info = reader.info();
    let (width, height) = (info.width, info.height);
    if width == 0
        || height == 0
        || width > max_side
        || height > max_side
        || info.animation_control.is_some()
    {
        return Err(bad_artifact(
            "PNG dimensions exceed the requested bounds or output is animated",
        ));
    }
    while reader.next_row().map_err(invalid_png)?.is_some() {}
    reader.finish().map_err(invalid_png)?;
    Ok((width, height))
}

fn jpeg_dimensions(bytes: &[u8], max_side: u32) -> Result<(u32, u32), Error> {
    let evidence = fileforge_core::jpeg_structure::check(bytes).map_err(|err| {
        if err.exit_code == 4 {
            err
        } else {
            bad_artifact("Poppler returned an invalid or unsupported JPEG")
        }
    })?;
    let dimensions = (u32::from(evidence.width), u32::from(evidence.height));
    if dimensions.0 > max_side || dimensions.1 > max_side {
        return Err(bad_artifact("JPEG dimensions exceed the requested bounds"));
    }
    Ok(dimensions)
}

pub(super) fn publish(
    directory: &Path,
    leaf: &str,
    bytes: &[u8],
    page: Option<u32>,
    dimensions: Option<(u32, u32)>,
) -> Result<Artifact, Error> {
    let path = directory.join(leaf);
    File::create_new(&path)
        .and_then(|mut file| file.write_all(bytes))
        .map_err(io_error)?;
    Ok(Artifact {
        source_page: page,
        path,
        width: dimensions.map(|(width, _)| width),
        height: dimensions.map(|(_, height)| height),
        size_bytes: bytes.len(),
        sha256: sha256_bytes(bytes),
    })
}

fn raster_batches(pages: &[u32], max_side: u32) -> impl Iterator<Item = RangeInclusive<u32>> + '_ {
    // Budget against square pages so changes in page size or rotation cannot
    // raise the worst-case staging cost within a batch.
    let page_pixels = u64::from(max_side).pow(2);
    let batch_limit = (MAX_BATCH_PIXELS / page_pixels).min(u64::from(MAX_BATCH_PAGES)) as u32;
    let mut pages = pages.iter().copied().peekable();
    std::iter::from_fn(move || {
        let first = pages.next()?;
        let mut last = first;
        while last - first + 1 < batch_limit && pages.peek() == Some(&(last + 1)) {
            last += 1;
            let _ = pages.next();
        }
        Some(first..=last)
    })
}

#[derive(Clone, Copy)]
enum RasterFormat {
    Png,
    Jpeg { quality: u8 },
}

fn rasterize_batch(
    rasterizer: &Path,
    pdf: &Path,
    prefix: &Path,
    pages: &RangeInclusive<u32>,
    max_side: u32,
    format: RasterFormat,
    deadline: Instant,
) -> Result<(), Error> {
    let scratch = prefix
        .parent()
        .ok_or_else(|| invalid("Missing raster output parent"))?;
    let render = |range: &RangeInclusive<u32>| {
        let mut command = Command::new(rasterizer);
        match format {
            RasterFormat::Png => {
                command.arg("-png");
            }
            RasterFormat::Jpeg { quality } => {
                command
                    .args(["-jpeg", "-jpegopt"])
                    .arg(format!("quality={quality}"));
            }
        }
        if range.start() == range.end() {
            command.arg("-singlefile");
        }
        command
            .arg("-f")
            .arg(range.start().to_string())
            .arg("-l")
            .arg(range.end().to_string())
            .arg("-scale-to")
            .arg(max_side.to_string())
            .arg(pdf)
            .arg(prefix);
        run_process(command, "pdftoppm", scratch, deadline, Stdio::null())
    };

    let (first, last) = (*pages.start(), *pages.end());
    if POPPLER_PNG_WORKERS > 1
        && matches!(format, RasterFormat::Png)
        && last - first >= 3
        && std::thread::available_parallelism().is_ok_and(|cpus| cpus.get() > 1)
    {
        // Each range has at least two pages, so Poppler uses disjoint numbered
        // filenames in the same staging directory. The original batch budget
        // and the deadline cover both halves.
        let middle = first + (last - first) / 2;
        return std::thread::scope(|scope| {
            let left =
                std::thread::Builder::new().spawn_scoped(scope, || render(&(first..=middle)));
            let Ok(left) = left else {
                return render(pages);
            };
            let right = render(&(middle + 1..=last));
            left.join().map_err(|_| {
                error("render_process_failed", "Poppler render worker panicked", 1)
            })??;
            right
        });
    }
    render(pages)
}

fn raster_outputs(
    directory: &Path,
    suffix: &str,
    pages: &RangeInclusive<u32>,
) -> Result<BTreeMap<u32, PathBuf>, Error> {
    let invalid_output = || bad_artifact("Unexpected raster output filename or page number");
    let extension = format!(".{suffix}");
    let mut outputs = BTreeMap::new();
    for entry in fs::read_dir(directory).map_err(io_error)? {
        let entry = entry.map_err(io_error)?;
        let name = entry.file_name();
        let stem = name
            .to_str()
            .and_then(|name| name.strip_suffix(&extension))
            .ok_or_else(invalid_output)?;
        let page = if pages.start() == pages.end() && stem == "page" {
            *pages.start()
        } else {
            // Poppler pads to the document page-count width, not the width
            // of this batch's last page.
            stem.strip_prefix("page-")
                .filter(|digits| digits.bytes().all(|byte| byte.is_ascii_digit()))
                .and_then(|digits| digits.parse().ok())
                .filter(|page| pages.contains(page))
                .ok_or_else(invalid_output)?
        };
        if outputs.insert(page, entry.path()).is_some() {
            return Err(invalid_output());
        }
    }
    if outputs.len() != pages.clone().count() {
        return Err(bad_artifact(
            "Raster output is missing one or more selected pages",
        ));
    }
    Ok(outputs)
}

fn output_root(args: &RenderArgs) -> Result<PathBuf, Error> {
    let root = std::path::absolute(&args.output_dir).map_err(io_error)?;
    if args.input.to_str().is_none() || root.to_str().is_none() {
        return Err(invalid(
            "Render input and output paths must be valid Unicode",
        ));
    }
    if !root.is_dir() {
        return Err(invalid("--output-dir must be an existing directory"));
    }
    Ok(root)
}

struct Rendered {
    count: u32,
    pages: Vec<u32>,
    artifacts: Vec<Artifact>,
    total_pixels: u64,
    total_output_bytes: u64,
}

pub(super) fn execute(args: RenderArgs, policy: &Policy, max_bytes: u64) -> Result<Value, Error> {
    if let Some(expected) = args.expect_sha256.as_deref() {
        fileforge_core::validate_expected_sha256(expected)?;
    }
    if args.backend != Backend::Hayro && (args.pdf_box_units || args.max_source_pages.is_some()) {
        return Err(invalid(
            "--pdf-box-units and --max-source-pages require --backend hayro",
        ));
    }
    if args.backend != Backend::Hayro && !args.trusted_input {
        return Err(invalid(
            "Office and Poppler rendering require --trusted-input",
        ));
    }
    if args.wordcraft_strict && args.backend != Backend::Wordcraft {
        return Err(invalid("--wordcraft-strict requires --backend wordcraft"));
    }
    if args.sheet.is_some() && args.backend != Backend::Libreoffice {
        return Err(invalid("--sheet and --range require --backend libreoffice"));
    }
    if args.whole_sheet && args.backend != Backend::Libreoffice {
        return Err(invalid("--whole-sheet requires --backend libreoffice"));
    }
    args.limits.validate(args.to)?;
    if args.original_slides && (args.backend != Backend::DeckcraftNative || args.to == Target::Pdf)
    {
        return Err(invalid(
            "--original-slides requires deckcraft-native PNG/JPG rendering",
        ));
    }
    let native_office = args.backend.is_native_office();
    let missing_feature = match args.backend {
        Backend::WordcraftNative if !cfg!(feature = "word-render-native") => {
            Some("word-render-native")
        }
        Backend::DeckcraftNative if !cfg!(feature = "pptx-render-native") => {
            Some("pptx-render-native")
        }
        _ => None,
    };
    if let Some(feature) = missing_feature {
        return Err(error(
            "render_backend_unavailable",
            format!("{} requires the {feature} feature", args.backend.name()),
            3,
        ));
    }
    if native_office && (args.office_exe.is_some() || args.poppler_bin.is_some()) {
        return Err(invalid(
            "Native Office rendering does not take external executable options",
        ));
    }
    if args.rasterizer.is_some() {
        if args.backend != Backend::Libreoffice
            || args.to == Target::Pdf
            || args.poppler_bin.is_some()
        {
            return Err(invalid(
                "--rasterizer hayro requires LibreOffice PNG/JPG output without --poppler-bin",
            ));
        }
        #[cfg(not(feature = "pdf-render-native"))]
        return Err(error(
            "render_backend_unavailable",
            "Hayro requires a pdf-render-native build",
            3,
        ));
    }
    let office_hayro = native_office || args.rasterizer.is_some();
    if args.backend == Backend::Hayro {
        if args.to == Target::Pdf || args.office_exe.is_some() || args.poppler_bin.is_some() {
            return Err(invalid(
                "Hayro requires PNG/JPG output and does not take external executable options",
            ));
        }
        #[cfg(feature = "pdf-render-native")]
        return native_pdf::execute(args, policy, max_bytes);
        #[cfg(not(feature = "pdf-render-native"))]
        return Err(error(
            "render_backend_unavailable",
            "Hayro requires a pdf-render-native build",
            3,
        ));
    }
    if args.to == Target::Pdf && (args.pages.is_some() || args.backend == Backend::Poppler) {
        return Err(invalid(
            "PDF output requires an Office backend; --pages applies to PNG/JPG only",
        ));
    }
    let office = match (args.backend, args.office_exe.as_deref()) {
        (Backend::Poppler, None) => None,
        (Backend::WordcraftNative | Backend::DeckcraftNative, None) => None,
        (Backend::Poppler, Some(_)) => return Err(invalid("Poppler does not take --office-exe")),
        (_, Some(path)) => Some(executable(path, "--office-exe")?),
        (_, None) => return Err(invalid("Office rendering requires --office-exe")),
    };
    let (info, rasterizer) = if office_hayro {
        (None, None)
    } else {
        let poppler_bin = args
            .poppler_bin
            .as_deref()
            .ok_or_else(|| invalid("Poppler rendering requires --poppler-bin"))?;
        let info = poppler_path(poppler_bin, "pdfinfo")?;
        let rasterizer = if args.to != Target::Pdf {
            Some(poppler_path(poppler_bin, "pdftoppm")?)
        } else {
            None
        };
        (Some(info), rasterizer)
    };
    let root = output_root(&args)?;
    let started = Instant::now();
    let timeout_secs = args
        .timeout_secs
        .unwrap_or(if args.backend == Backend::Poppler {
            DEFAULT_PDF_TIMEOUT_SECS
        } else {
            DEFAULT_OFFICE_TIMEOUT_SECS
        });
    let deadline = started + Duration::from_secs(timeout_secs);
    let temp_root = std::path::absolute(std::env::temp_dir()).map_err(io_error)?;
    let scratch = tempfile::Builder::new()
        .prefix("fileforge-render-work-")
        .tempdir_in(temp_root)
        .map_err(io_error)?;
    let input_cap = max_bytes.min(MAX_INPUT_BYTES);
    let ((format, input, input_sha256), selection) = if let Some(sheet) = args.sheet.as_deref() {
        // Prepare directly from the bounded snapshot. The engine only needs the
        // rewritten archive, so do not stage a second full copy of the source.
        let bytes = read_bounded(policy.open(&args.input)?, input_cap)?;
        if detect(&bytes) != Format::Zip {
            return Err(error(
                "unsupported_xlsx_print_selection",
                "--sheet and --range require XLSX input",
                3,
            ));
        }
        let digest = sha256_bytes(&bytes);
        if let Some(expected) = args.expect_sha256.as_deref() {
            fileforge_core::check_expected_sha256(expected, &digest)?;
        }
        let selected = scratch.path().join("selected.xlsx");
        let output = File::create_new(&selected).map_err(io_error)?;
        let selection =
            fileforge_core::xlsx::print::prepare(&bytes, sheet, args.range.as_deref(), output)?;
        (("xlsx", selected, digest), Some(selection))
    } else {
        (
            staged_input(policy, &args.input, input_cap, scratch.path())?,
            None,
        )
    };
    if let Some(expected) = args.expect_sha256.as_deref() {
        fileforge_core::check_expected_sha256(expected, &input_sha256)?;
    }
    if args.whole_sheet && !matches!(format, "xls" | "xlsx" | "ods") {
        return Err(invalid("--whole-sheet requires XLS, XLSX or ODS input"));
    }
    match (args.backend, format) {
        (Backend::Wordcraft | Backend::WordcraftNative, "doc" | "docx")
        | (Backend::Deckcraft | Backend::DeckcraftNative, "pptx")
        | (
            Backend::Libreoffice,
            "doc" | "docx" | "ppt" | "pptx" | "xls" | "xlsx" | "odt" | "odp" | "ods" | "rtf",
        )
        | (Backend::Poppler, "pdf") => {}
        _ => {
            return Err(error(
                "unsupported_render_route",
                format!("{} does not support {format} input", args.backend.name()),
                3,
            ))
        }
    }

    let pdf = input.with_extension("pdf");
    if let Some(office) = office {
        let mut command = Command::new(office);
        match args.backend {
            Backend::Libreoffice => libreoffice_command(
                &mut command,
                &input,
                format,
                scratch.path(),
                args.whole_sheet,
            )?,
            Backend::Wordcraft => {
                command.env_remove("WORDCRAFT_PASSWORD");
                command.arg("convert").arg(&input).arg(&pdf);
                if args.wordcraft_strict {
                    command.arg("--strict");
                }
            }
            Backend::Deckcraft => {
                command.arg("convert").arg(&input).arg(&pdf);
            }
            Backend::Poppler
            | Backend::Hayro
            | Backend::WordcraftNative
            | Backend::DeckcraftNative => {
                unreachable!("This backend has no external Office executable")
            }
        }
        run_process(
            command,
            args.backend.name(),
            scratch.path(),
            deadline,
            Stdio::null(),
        )?;
    }
    let output = tempfile::Builder::new()
        .prefix("fileforge-render-")
        .tempdir_in(root)
        .map_err(io_error)?;
    let max_side = args.limits.max_side.unwrap_or(DEFAULT_SIDE);
    let jpeg_quality = args.limits.jpeg_quality.unwrap_or(DEFAULT_JPEG_QUALITY);
    let max_total_pixels = args.limits.max_total_pixels.unwrap_or(DEFAULT_TOTAL_PIXELS);
    let max_output_bytes = args.limits.max_output_bytes.unwrap_or(DEFAULT_OUTPUT_BYTES);
    let mut warnings = Vec::new();
    #[cfg(feature = "pptx-render-native")]
    let mut font_check = None;
    #[cfg(not(feature = "pptx-render-native"))]
    let font_check = Value::Null;
    let Rendered {
        count,
        pages,
        artifacts,
        total_pixels,
        total_output_bytes,
    } = if let Some(info) = info.as_deref() {
        let count = pdf_pages(&pdf, info, scratch.path(), deadline)?;
        let pages = selected_pages(args.pages.as_deref(), count)?;
        let mut artifacts = Vec::new();
        let mut total_pixels = 0;
        let mut total_output_bytes = 0;
        if let Some(rasterizer) = rasterizer.as_deref() {
            let format = match args.to {
                Target::Png => RasterFormat::Png,
                Target::Jpg => RasterFormat::Jpeg {
                    quality: jpeg_quality,
                },
                Target::Pdf => unreachable!("rasterizer selected for an image target"),
            };
            // A Poppler PNG has bounded pixel data and only small format overhead.
            // JPEG already has an 8 MiB structural admission limit.
            let page_bytes = match format {
                RasterFormat::Png => 4 * u64::from(max_side).pow(2) + 256 * 1024,
                RasterFormat::Jpeg { .. } => fileforge_core::embedded_image::MAX_IMAGE_BYTES as u64,
            };
            let raster_dir = scratch.path().join("rasterized");
            fs::create_dir(&raster_dir).map_err(io_error)?;
            let page_prefix = raster_dir.join("page");
            let suffix = args.to.extension();
            for batch in raster_batches(&pages, max_side) {
                rasterize_batch(
                    rasterizer,
                    &pdf,
                    &page_prefix,
                    &batch,
                    max_side,
                    format,
                    deadline,
                )?;
                for (page, image) in raster_outputs(&raster_dir, suffix, &batch)? {
                    let remaining_output_bytes = max_output_bytes - total_output_bytes;
                    let bytes = read_bounded(
                        artifact_file(&image)?,
                        remaining_output_bytes.min(page_bytes),
                    )?;
                    fs::remove_file(&image).map_err(io_error)?;
                    let dimensions = match format {
                        RasterFormat::Png => png_dimensions(&bytes, max_side)?,
                        RasterFormat::Jpeg { .. } => jpeg_dimensions(&bytes, max_side)?,
                    };
                    total_pixels += u64::from(dimensions.0) * u64::from(dimensions.1);
                    if total_pixels > max_total_pixels {
                        return Err(limit("Page images exceed their cumulative pixel budget"));
                    }
                    total_output_bytes += bytes.len() as u64;
                    artifacts.push(publish(
                        output.path(),
                        &format!("page-{page:04}.{suffix}"),
                        &bytes,
                        Some(page),
                        Some(dimensions),
                    )?);
                }
            }
        } else {
            let bytes = read_bounded(artifact_file(&pdf)?, max_output_bytes.min(MAX_PDF_BYTES))?;
            total_output_bytes = bytes.len() as u64;
            artifacts.push(publish(output.path(), "document.pdf", &bytes, None, None)?);
        }
        Rendered {
            count,
            pages,
            artifacts,
            total_pixels,
            total_output_bytes,
        }
    } else {
        #[cfg(feature = "pdf-render-native")]
        {
            native_pdf::check_deadline(deadline)?;
            let (bytes, page_selection) = match args.backend {
                #[cfg(feature = "word-render-native")]
                Backend::WordcraftNative => (
                    native_office::word_export(
                        &read_bounded(artifact_file(&input)?, input_cap)?,
                        format,
                        "pdf",
                    )
                    .map_err(|err| error("native_office_render_failed", err.to_string(), 3))?,
                    None,
                ),
                #[cfg(feature = "pptx-render-native")]
                Backend::DeckcraftNative => {
                    let rendered = native_office::presentation_pdf(
                        &read_bounded(artifact_file(&input)?, input_cap)?,
                        &args,
                        &mut warnings,
                    )?;
                    font_check = Some(rendered.font_check);
                    (rendered.pdf, rendered.mapping)
                }
                _ => (read_bounded(artifact_file(&pdf)?, MAX_PDF_BYTES)?, None),
            };
            if bytes.len() as u64 > MAX_PDF_BYTES {
                return Err(limit("Generated PDF exceeds the staging byte budget"));
            }
            if !bytes.starts_with(b"%PDF-") {
                return Err(bad_artifact("Expected a PDF header"));
            }
            native_pdf::render_pdf(bytes, &args, output.path(), deadline, page_selection)?
        }
        #[cfg(not(feature = "pdf-render-native"))]
        unreachable!("disabled Hayro backend accepted above")
    };
    let mut notices = vec![
        json!({"code": "render_fidelity_unverified", "message": "Layout and fonts depend on the selected backend and installed fonts."}),
    ];
    if !native_office {
        notices.push(json!({"code": "render_trusted_input", "message": "External processes run without FileForge filesystem or network isolation."}));
    }
    if args.backend == Backend::Deckcraft {
        warnings.push(json!({"code": "deckcraft_pdf_hidden_slides_omitted", "message": "DeckCraft's PDF export can omit hidden slides; exported PDF page numbers may differ from source slide indices."}));
    }
    if matches!(format, "xls" | "xlsx" | "ods") {
        notices.push(json!({"code": "calc_print_layout", "message": "Calc applies workbook print settings, including print areas, page breaks and sheet visibility. The page count describes printed pages."}));
    }
    if selection.is_some() {
        warnings.push(json!({"code": "xlsx_print_selection", "message": "Selection applies to a private workbook copy. Calc may evaluate formulas that refer outside the selection and include print headers, footers and objects that intersect the print area."}));
    }
    if args.whole_sheet {
        warnings.push(json!({"code": "whole_sheet_includes_hidden_sheets", "message": "Calc whole-sheet export includes hidden sheets and ignores existing print areas."}));
    }
    if office_hayro {
        notices.push(native_pdf_deadline_notice());
    } else if args.to == Target::Jpg {
        notices.push(json!({"code": "jpeg_marker_structure_only", "message": "JPEG validation checks marker structure and dimensions. The compressed pixels were not decoded."}));
    }
    let report = json!({
        "schema_version": fileforge_core::SCHEMA_VERSION,
        "job_id": fileforge_core::new_job_id(),
        "status": "success",
        "engine": args.backend.name(),
        "wordcraft_strict": (args.backend == Backend::Wordcraft).then_some(args.wordcraft_strict),
        "rasterizer": (args.to != Target::Pdf).then_some(if office_hayro { "hayro" } else { "poppler" }),
        "input": {"path": args.input, "format": format, "sha256": input_sha256},
        "xlsx_print_selection": selection,
        "font_check": font_check,
        "output_format": args.to.extension(),
        "output_controls": {
            "max_side": (args.to != Target::Pdf).then_some(max_side),
            "jpeg_quality": (args.to == Target::Jpg).then_some(jpeg_quality),
            "max_total_pixels": (args.to != Target::Pdf).then_some(max_total_pixels),
            "max_output_bytes": if args.to == Target::Pdf { max_output_bytes.min(MAX_PDF_BYTES) } else { max_output_bytes },
            "total_pixels": (args.to != Target::Pdf).then_some(total_pixels),
            "total_output_bytes": total_output_bytes
        },
        "output_dir": output.path(),
        "page_count": count,
        "page_numbering": if args.original_slides { "one_based_original_slide" } else { "one_based_exported_pdf" },
        "timeout_secs": timeout_secs,
        "outputs": artifacts,
        "fidelity": "backend_rendered_unverified_against_source",
        "notices": notices,
        "warnings": warnings,
        "pages_selected": pages,
        "diagnostics": [],
        "duration_ms": started.elapsed().as_millis(),
        "exit_code": 0
    });
    keep_manifest(output, &report)?;
    Ok(report)
}

fn native_pdf_deadline_notice() -> Value {
    json!({"code": "render_synchronous_deadline", "message": "A synchronous parse or render call can only be checked before and after it runs."})
}

pub(super) fn keep_manifest(output: tempfile::TempDir, report: &Value) -> Result<(), Error> {
    let pending = output.path().join(".manifest.pending");
    let mut manifest = File::create_new(&pending).map_err(io_error)?;
    serde_json::to_writer_pretty(&mut manifest, report)
        .map_err(io::Error::other)
        .map_err(io_error)?;
    manifest.write_all(b"\n").map_err(io_error)?;
    drop(manifest);
    fs::rename(&pending, output.path().join("manifest.json")).map_err(io_error)?;
    let _ = output.keep();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calc_exports_whole_sheets_only_when_requested() {
        let scratch = tempfile::tempdir().unwrap();
        for format in ["xls", "xlsx", "ods"] {
            for whole_sheet in [false, true] {
                let mut command = Command::new("soffice");
                let source = scratch.path().join(format!("book.{format}"));
                libreoffice_command(&mut command, &source, format, scratch.path(), whole_sheet)
                    .unwrap();
                let args: Vec<_> = command.get_args().collect();
                let filter = args
                    .windows(2)
                    .find(|pair| pair[0] == "--convert-to")
                    .unwrap()[1]
                    .to_str()
                    .unwrap();
                let options: Value =
                    serde_json::from_str(filter.strip_prefix("pdf:calc_pdf_Export:").unwrap())
                        .unwrap();
                assert_eq!(
                    options["SinglePageSheets"]["value"],
                    whole_sheet.to_string()
                );
            }
        }
    }

    #[test]
    fn page_selection_preserves_export_order() {
        assert_eq!(selected_pages(Some("5,2-3,1"), 5).unwrap(), [1, 2, 3, 5]);
        assert_eq!(selected_pages(None, 3).unwrap(), [1, 2, 3]);
        assert_eq!(selected_pages(Some("all"), 3).unwrap(), [1, 2, 3]);
        for invalid in ["0", "6", "01", "1,1-3", "3-2", "1,", "1, 3", ""] {
            assert!(selected_pages(Some(invalid), 5).is_err(), "{invalid}");
        }
    }

    #[test]
    fn page_selection_bounds_outputs_independently_of_source_page_count() {
        assert_eq!(selected_pages(Some("257,5000"), 5000).unwrap(), [257, 5000]);
        assert_eq!(selected_pages(Some("4745-5000"), 5000).unwrap().len(), 256);
        for selection in [None, Some("all"), Some("4744-5000")] {
            assert_eq!(
                selected_pages(selection, 5000).unwrap_err().code,
                "security_rejected"
            );
        }
        assert_eq!(
            selected_pages(Some("5001"), 5000).unwrap_err().code,
            "invalid_arguments"
        );
    }

    #[cfg(unix)]
    #[test]
    fn unix_group_stops_descendants_after_success_failure_and_timeout() {
        let dir = tempfile::tempdir().unwrap();
        for mode in ["success", "failure", "timeout"] {
            let pid_file = dir.path().join(mode);
            let mut command = Command::new("/bin/sh");
            command.arg("-c").arg("sleep 30 & echo $! > \"$PID_FILE\"; case \"$MODE\" in success) exit 0;; failure) exit 7;; *) wait;; esac")
                .env("PID_FILE", &pid_file).env("MODE", mode);
            let result = run_process(
                command,
                "test engine",
                dir.path(),
                Instant::now() + Duration::from_secs(2),
                Stdio::null(),
            );
            match mode {
                "success" => assert!(result.is_ok()),
                "failure" => assert_eq!(result.unwrap_err().code, "render_process_failed"),
                _ => assert_eq!(result.unwrap_err().code, "render_timeout"),
            }
            let pid: i32 = fs::read_to_string(pid_file)
                .unwrap()
                .trim()
                .parse()
                .unwrap();
            let stopped = || {
                if unsafe { libc::kill(pid, 0) } != 0 {
                    return io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
                }
                // Container PID 1 may retain a zombie: it cannot run or hold files.
                Command::new("ps")
                    .args(["-p", &pid.to_string(), "-o", "stat="])
                    .output()
                    .is_ok_and(|out| String::from_utf8_lossy(&out.stdout).trim().starts_with('Z'))
            };
            let deadline = Instant::now() + Duration::from_secs(2);
            while !stopped() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            if !stopped() {
                unsafe {
                    libc::kill(pid, libc::SIGKILL);
                }
                panic!("{mode} left its ordinary descendant running");
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn native_fontconfig_uses_system_fonts_and_escaped_private_cache() {
        let dir = tempfile::tempdir().unwrap();
        let scratch = dir.path().join("中文 & fonts");
        fs::create_dir(&scratch).unwrap();
        let cache = scratch.join("font-cache");
        let config = macos_fontconfig(&scratch, &cache, true).unwrap();
        let xml = fs::read_to_string(config).unwrap();
        assert!(xml.contains("<dir>/System/Library/Fonts</dir>"));
        assert!(xml.contains("中文 &amp; fonts/font-cache</cachedir>"));
        assert!(xml.contains("<family>Microsoft YaHei</family><accept><family>Hiragino Sans GB</family><family>PingFang SC</family>"));
        assert!(xml.contains("<family>微软雅黑</family><accept>"));
        let config = macos_fontconfig(&scratch, &cache, false).unwrap();
        assert!(!fs::read_to_string(config).unwrap().contains("<alias"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn native_font_cache_reuses_private_directory_and_rejects_unsafe_paths() {
        use std::os::unix::fs::{symlink, PermissionsExt};

        let root = tempfile::tempdir().unwrap();
        fs::set_permissions(root.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let cache = private_font_cache(root.path()).unwrap();
        assert_eq!(private_font_cache(root.path()), Some(cache.clone()));
        fs::set_permissions(&cache, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(private_font_cache(root.path()).is_none());
        fs::remove_dir(&cache).unwrap();
        let other = tempfile::tempdir().unwrap();
        symlink(other.path(), &cache).unwrap();
        assert!(private_font_cache(root.path()).is_none());
        fs::remove_file(&cache).unwrap();
        assert_eq!(private_font_cache(root.path()), Some(cache));
        fs::set_permissions(root.path(), fs::Permissions::from_mode(0o755)).unwrap();
        assert!(private_font_cache(root.path()).is_none());
    }

    #[test]
    fn raster_batches_preserve_gaps_and_bound_staging_pixels() {
        let pages: Vec<_> = (1..=11).chain(14..=18).collect();
        assert_eq!(
            raster_batches(&pages, 1600).collect::<Vec<_>>(),
            [1..=8, 9..=11, 14..=18]
        );
        assert_eq!(
            raster_batches(&pages, 2048).collect::<Vec<_>>(),
            [1..=6, 7..=11, 14..=18]
        );
        assert!(raster_batches(&pages, 4096).eq(pages.iter().map(|&page| page..=page)));
    }

    #[test]
    fn raster_outputs_reject_missing_duplicate_and_extra_pages() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str| {
            let path = dir.path().join(name);
            fs::write(&path, []).unwrap();
            path
        };
        let collect = || raster_outputs(dir.path(), "png", &(9..=10));
        let last = write("page-010.png");
        assert!(collect().is_err());
        let first = write("page-009.png");
        assert_eq!(
            collect().unwrap().into_iter().collect::<Vec<_>>(),
            [(9, first), (10, last)]
        );
        let duplicate = write("page-9.png");
        assert!(collect().is_err());
        fs::remove_file(duplicate).unwrap();
        write("page-011.png");
        assert!(collect().is_err());

        let single = tempfile::tempdir().unwrap();
        let image = single.path().join("page.jpg");
        fs::write(&image, []).unwrap();
        assert_eq!(
            raster_outputs(single.path(), "jpg", &(101..=101)).unwrap()[&101],
            image
        );
    }

    #[test]
    fn stages_pdf_digest_from_the_bounded_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let policy = Policy::new(dir.path(), 1024).unwrap();
        let input = Path::new("misleading.txt");
        let pdf = b"%PDF-1.7\nStaged bytes for the input hash";
        fs::write(dir.path().join(input), pdf).unwrap();
        let (format, path, digest) =
            staged_input(&policy, input, pdf.len() as u64, scratch.path()).unwrap();
        assert_eq!(format, "pdf");
        assert_eq!(path, scratch.path().join("input.pdf"));
        assert_eq!(fs::read(path).unwrap(), pdf);
        assert_eq!(digest, sha256_bytes(pdf));
        let limit = staged_input(&policy, input, pdf.len() as u64 - 1, scratch.path()).unwrap_err();
        assert_eq!(limit.code, "security_rejected");
    }

    #[test]
    fn profile_uri_encodes_whitespace_and_non_ascii() {
        #[cfg(windows)]
        let (path, expected) = (
            r"C:\a b\中文#%",
            "file:///C:/a%20b/%E4%B8%AD%E6%96%87%23%25",
        );
        #[cfg(not(windows))]
        let (path, expected) = ("/a b/中文#%", "file:///a%20b/%E4%B8%AD%E6%96%87%23%25");
        assert_eq!(profile_uri(Path::new(path)).unwrap(), expected);
    }

    #[test]
    fn validates_png_pixels_and_dimensions() {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, 2, 1);
        encoder.set_color(png::ColorType::Rgb);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&[255, 0, 0, 0, 255, 0])
            .unwrap();
        assert_eq!(png_dimensions(&bytes, 2).unwrap(), (2, 1));
        assert!(png_dimensions(&bytes, 1).is_err());
        assert!(png_dimensions(&bytes[..bytes.len() / 2], 2).is_err());
    }

    #[test]
    fn xls_globals_reject_encryption_and_macro_declarations() {
        let bof = [0x09, 0x08, 4, 0, 0, 6, 5, 0];
        let eof = [0x0a, 0, 0, 0];
        assert!(check_xls_globals(&[&bof[..], &eof].concat()).is_ok());
        for (record, code) in [
            (&[0x2f, 0, 2, 0, 0, 0][..], "encrypted_document"),
            (&[0xd3, 0, 0, 0][..], "unsupported_macro_workbook"),
            (
                &[0x85, 0, 6, 0, 0, 0, 0, 0, 1, 1][..],
                "unsupported_macro_workbook",
            ),
        ] {
            let bytes = [&bof[..], record, &eof].concat();
            assert_eq!(check_xls_globals(&bytes).unwrap_err().code, code);
        }
        assert_eq!(
            check_xls_globals(&bof).unwrap_err().code,
            "invalid_xls_workbook"
        );
    }

    #[test]
    fn rendered_jpeg_checks_baseline_markers_and_dimensions() {
        let baseline = include_bytes!("../../fileforge-core/tests/fixtures/pillow-baseline-s0.jpg");
        let progressive =
            include_bytes!("../../fileforge-core/tests/fixtures/pillow-progressive-s0.jpg");
        assert!(jpeg_dimensions(baseline, 4096).is_ok());
        assert!(jpeg_dimensions(baseline, 1).is_err());
        assert!(jpeg_dimensions(&baseline[..baseline.len() / 2], 4096).is_err());
        assert!(jpeg_dimensions(progressive, 4096).is_err());
    }
}
