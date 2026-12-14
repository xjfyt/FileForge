//! Read-only, bounded foundation. Detection is not decoding or validation.
pub mod cfb;
mod container;
pub use container::standard_office_package;
pub mod delimited;
pub mod delimited_markdown;
pub mod delimited_table;
pub mod delimited_xlsx;
pub mod document;
pub mod docx;
pub mod docx_html;
pub mod docx_image;
pub mod embedded_image;
pub mod epub;
pub mod file_filter;
mod hash;
pub mod jpeg_structure;
mod markdown;
pub mod office_inventory;
mod offline_html;
pub mod ooxml_compat;
pub mod plain_text;
pub mod pptx;
pub mod pptx_html;
pub mod pptx_image;
pub mod pptx_markdown;
pub mod text_search;
pub mod text_window;
pub use hash::{check_expected_sha256, sha256_bytes, validate_expected_sha256};
pub mod html;
#[cfg(feature = "image-processing")]
pub mod image_measurement;
#[cfg(feature = "image-processing")]
pub mod image_processing;
#[cfg(feature = "image-processing")]
pub mod image_target_size;
#[cfg(feature = "image-processing")]
pub mod jpeg_processing;
pub mod legacy;
pub mod markup;
pub mod odf;
pub mod output;
pub mod pdf;
pub mod pdf_text;
pub mod rtf;
pub mod stored;
#[cfg(test)]
mod testzip;
pub mod textutil;
pub mod verify;
#[cfg(feature = "image-processing")]
pub mod webp_budget;
#[cfg(feature = "image-processing")]
pub mod webp_processing;
pub mod wechat_export;
#[cfg(windows)]
mod windows;
#[cfg(test)]
mod workflow_quality_tests;
pub mod xlsx;
pub mod xlsx_html;
pub mod xlsx_markdown;
pub mod xlsx_table;

use serde::Serialize;
#[cfg(any(not(windows), test))]
use std::fs;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

pub const SCHEMA_VERSION: &str = "1.0";
pub const DEFAULT_MAX_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_BATCH_FILES: usize = 1024;
pub const MAX_JOBS: usize = 32;
const PROBE_BYTES: u64 = 8192;
/// Generate a collision-resistant identifier across processes and batch workers.
pub fn new_job_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Png,
    Jpeg,
    Gif,
    /// Explicit BMP measurement input. Prefix detection does not guess BMP.
    Bmp,
    Webp,
    Pdf,
    Zip,
    OoxmlWord,
    OoxmlSpreadsheet,
    OoxmlPresentation,
    Gzip,
    /// OLE2 compound file; the family (Word/Excel/PowerPoint) needs the
    /// directory, so prefix detection cannot narrow it further.
    Ole2,
    LegacyWord,
    LegacySpreadsheet,
    LegacyPresentation,
    Rtf,
    /// OpenDocument package; the flavour (text/spreadsheet/presentation) needs
    /// the package contents, so the container alone cannot narrow it further.
    Odf,
    /// EPUB publication package, read in spine order.
    Epub,
    Utf8Text,
    Unknown,
}
impl Format {
    pub fn name(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpeg",
            Self::Gif => "gif",
            Self::Bmp => "bmp",
            Self::Webp => "webp",
            Self::Pdf => "pdf",
            Self::Zip => "zip",
            Self::OoxmlWord => "ooxml_word",
            Self::OoxmlSpreadsheet => "ooxml_spreadsheet",
            Self::OoxmlPresentation => "ooxml_presentation",
            Self::Gzip => "gzip",
            Self::Ole2 => "ole2",
            Self::LegacyWord => "legacy_word",
            Self::LegacySpreadsheet => "legacy_spreadsheet",
            Self::LegacyPresentation => "legacy_presentation",
            Self::Rtf => "rtf",
            Self::Odf => "odf",
            Self::Epub => "epub",
            Self::Utf8Text => "utf8_text",
            Self::Unknown => "unknown",
        }
    }
}
/// Prefix-only evidence. A signature does not establish structural validity.
pub fn detect(bytes: &[u8]) -> Format {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Format::Png
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Format::Jpeg
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Format::Gif
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Format::Webp
    } else if bytes.starts_with(b"%PDF-") {
        Format::Pdf
    } else if bytes.starts_with(b"PK\x03\x04")
        || bytes.starts_with(b"PK\x05\x06")
        || bytes.starts_with(b"PK\x07\x08")
    {
        Format::Zip
    } else if bytes.starts_with(b"\x1f\x8b\x08") {
        Format::Gzip
    } else if bytes.starts_with(&crate::cfb::SIGNATURE) {
        Format::Ole2
    } else if bytes.starts_with(b"{\\rtf") {
        Format::Rtf
    } else if !bytes.is_empty()
        && std::str::from_utf8(bytes).is_ok()
        && !bytes
            .iter()
            .any(|b| *b < 0x20 && !matches!(*b, b'\n' | b'\r' | b'\t'))
    {
        Format::Utf8Text
    } else {
        Format::Unknown
    }
}

/// Preserve ordinary UTF-8 paths as strings and native non-Unicode identities
/// as explicitly tagged values. Never use display()/to_string_lossy() for JSON.
fn serialize_path<S: serde::Serializer>(path: &Path, serializer: S) -> Result<S::Ok, S::Error> {
    if let Some(text) = path.to_str() {
        return serializer.serialize_str(text);
    }
    use serde::ser::SerializeStruct;
    let mut value = serializer.serialize_struct("NativePath", 2)?;
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        value.serialize_field("encoding", "windows_utf16")?;
        value.serialize_field("value", &path.as_os_str().encode_wide().collect::<Vec<_>>())?;
    }
    #[cfg(not(windows))]
    {
        #[cfg(unix)]
        let (encoding, bytes) = {
            use std::os::unix::ffi::OsStrExt;
            ("unix_bytes_hex", path.as_os_str().as_bytes())
        };
        #[cfg(not(unix))]
        let (encoding, bytes) = (
            "os_str_encoded_bytes_hex",
            path.as_os_str().as_encoded_bytes(),
        );
        let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        value.serialize_field("encoding", encoding)?;
        value.serialize_field("value", &hex)?;
    }
    value.end()
}
struct SerializablePath<'a>(&'a Path);
impl Serialize for SerializablePath<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serialize_path(self.0, serializer)
    }
}
fn serialize_paths<S: serde::Serializer>(
    paths: &[PathBuf],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeSeq;
    let mut values = serializer.serialize_seq(Some(paths.len()))?;
    for path in paths {
        values.serialize_element(&SerializablePath(path))?;
    }
    values.end()
}

#[derive(Clone, Debug, Serialize)]
pub struct Diagnostic {
    pub code: String,
    pub message: String,
}
#[derive(Debug, Serialize)]
pub struct Input {
    #[serde(serialize_with = "serialize_path")]
    pub path: PathBuf,
    pub size_bytes: Option<u64>,
    pub bytes_probed: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes_hashed: Option<u64>,
    pub detected_format: Option<Format>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pdf_header: Option<pdf::HeaderEvidence>,
    pub evidence: Option<&'static str>,
}
#[derive(Debug, Serialize)]
pub struct Report {
    pub schema_version: &'static str,
    pub job_id: String,
    pub status: &'static str,
    pub input: Input,
    #[serde(serialize_with = "serialize_paths")]
    pub outputs: Vec<PathBuf>,
    pub engine: &'static str,
    pub fidelity: &'static str,
    /// Expected operating scope, distinct from input-specific problems or losses.
    pub notices: Vec<Diagnostic>,
    pub warnings: Vec<Diagnostic>,
    pub losses: Vec<Diagnostic>,
    pub diagnostics: Vec<Diagnostic>,
    pub duration_ms: u128,
    pub exit_code: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requested_target: Option<String>,
}
impl Report {
    fn new(path: &Path) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            job_id: new_job_id(),
            status: "success",
            input: Input {
                path: path.to_owned(),
                size_bytes: None,
                bytes_probed: 0,
                sha256: None,
                bytes_hashed: None,
                detected_format: None,
                pdf_header: None,
                evidence: None,
            },
            outputs: vec![],
            engine: "fileforge-prefix-probe",
            fidelity: "not_applicable",
            notices: vec![],
            warnings: vec![],
            losses: vec![],
            diagnostics: vec![],
            duration_ms: 0,
            exit_code: 0,
            requested_target: None,
        }
    }

    /// A representation change must not erase an extraction's loss declaration.
    pub(crate) fn set_representation_fidelity(&mut self, fidelity: &'static str) {
        if self.fidelity != "lossy_partial_content" {
            self.fidelity = fidelity;
        }
    }
}
#[derive(Debug)]
pub struct Error {
    pub code: &'static str,
    pub message: String,
    pub exit_code: u8,
}
impl Error {
    fn security(message: impl Into<String>) -> Self {
        Self {
            code: "security_rejected",
            message: message.into(),
            exit_code: 4,
        }
    }
    fn io(e: io::Error) -> Self {
        Self {
            code: "io_error",
            message: e.to_string(),
            exit_code: 1,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Policy {
    root: PathBuf,
    max_bytes: u64,
    /// Explicit opt-in that admits transient/owner-lock files as normal inputs.
    /// Off by default: see `file_filter` for the name rules and `batch.skipped`.
    include_transient: bool,
    /// OOXML admission policy applied by every extractor called through this
    /// handle. Library callers default to the historical strict subset.
    ooxml_compatibility: ooxml_compat::OoxmlCompatibility,
    #[cfg(any(unix, windows))]
    root_handle: std::sync::Arc<File>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PolicyOptions {
    pub include_transient: bool,
    pub ooxml_compatibility: ooxml_compat::OoxmlCompatibility,
}

impl Policy {
    pub fn new(root: &Path, max_bytes: u64) -> Result<Self, Error> {
        Self::with_options(root, max_bytes, PolicyOptions::default())
    }
    /// Constructor used by the CLI for `--include-transient` and
    /// `--ooxml-compatibility`. Both flags are explicit: no library caller
    /// silently changes admission behaviour by upgrading FileForge.
    pub fn with_options(
        root: &Path,
        max_bytes: u64,
        options: PolicyOptions,
    ) -> Result<Self, Error> {
        if max_bytes == 0 {
            return Err(Error::security("max_bytes must be positive"));
        }
        #[cfg(windows)]
        let (root, root_handle) = windows::open_root(root)?;
        #[cfg(not(windows))]
        let root = fs::canonicalize(root).map_err(Error::io)?;
        #[cfg(not(windows))]
        if !root.is_dir() {
            return Err(Error::security("root must be a directory"));
        }
        #[cfg(unix)]
        let root_handle = {
            use std::os::unix::fs::OpenOptionsExt;
            std::sync::Arc::new(
                fs::OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
                    .open(&root)
                    .map_err(Error::io)?,
            )
        };
        Ok(Self {
            root,
            max_bytes,
            include_transient: options.include_transient,
            ooxml_compatibility: options.ooxml_compatibility,
            #[cfg(any(unix, windows))]
            root_handle,
        })
    }
    pub fn includes_transient(&self) -> bool {
        self.include_transient
    }
    pub fn ooxml_compatibility(&self) -> ooxml_compat::OoxmlCompatibility {
        self.ooxml_compatibility
    }
    /// Effective OOXML options for an extraction through this handle.
    pub fn ooxml_options(&self) -> ooxml_compat::OoxmlOptions {
        match self.ooxml_compatibility {
            ooxml_compat::OoxmlCompatibility::Strict => {
                ooxml_compat::OoxmlOptions::strict_with_max(self.max_bytes)
            }
            ooxml_compat::OoxmlCompatibility::Lossy => {
                ooxml_compat::OoxmlOptions::lossy(self.max_bytes)
            }
        }
    }
    fn relative(&self, input: &Path) -> Result<PathBuf, Error> {
        let path = if input.is_absolute() {
            input
                .strip_prefix(&self.root)
                .map_err(|_| Error::security("input is outside the allowed root"))?
        } else {
            input
        };
        let mut rel = PathBuf::new();
        for part in path.components() {
            match part {
                Component::Normal(p) => rel.push(p),
                Component::CurDir => (),
                _ => {
                    return Err(Error::security(
                        "parent traversal and path prefixes are forbidden",
                    ))
                }
            }
        }
        if rel.as_os_str().is_empty() {
            return Err(Error::security("input must name a regular file"));
        }
        // A single explicit transient input is never parsed as a document. It is
        // reported with a dedicated diagnostic rather than a misleading
        // `security_rejected`/`unsupported_*` from the OOXML container layer.
        if !self.include_transient {
            if let Some(reason) = file_filter::transient_reason(&rel) {
                return Err(Error {
                    code: "transient_file_excluded",
                    message: format!(
                        "Input is a transient/owner-lock file ({reason}) and is excluded by default; use --include-transient to inspect it explicitly"
                    ),
                    exit_code: 3,
                });
            }
        }
        Ok(rel)
    }
    /// Unix uses descriptor-relative, no-follow opens for every component.
    /// Windows uses handle-relative, no-follow opens for every component.
    /// Windows absolute inputs must match the stored root lexical spelling,
    /// including case and normal/verbatim drive prefix; prefer relative inputs.
    /// No filesystem case folding or absolute-path canonicalization is attempted.
    /// Unsupported platforms fail closed.
    pub fn open(&self, input: &Path) -> Result<File, Error> {
        self.open_classified(input)
            .map_err(ConfinedOpenError::into_error)
    }

    /// Uses the same confined open as [`Self::open`]. Only a filesystem
    /// not-found response returns `None`; permission and policy errors propagate.
    pub fn open_optional(&self, input: &Path) -> Result<Option<File>, Error> {
        match self.open_classified(input) {
            Ok(file) => Ok(Some(file)),
            Err(ConfinedOpenError::Missing(_)) => Ok(None),
            Err(ConfinedOpenError::Other(error)) => Err(error),
        }
    }

    fn open_classified(&self, input: &Path) -> Result<File, ConfinedOpenError> {
        let relative = self.relative(input)?;
        #[cfg(unix)]
        {
            open_confined(&self.root_handle, &relative)
        }
        #[cfg(windows)]
        {
            windows::open_confined(&self.root_handle, &relative)
        }
        #[cfg(not(any(unix, windows)))]
        {
            open_confined(&self.root, &relative)
        }
    }
}

#[derive(Debug)]
enum ConfinedOpenError {
    Missing(io::Error),
    Other(Error),
}

impl ConfinedOpenError {
    #[cfg(any(unix, windows))]
    fn from_open(error: io::Error) -> Self {
        if error.kind() == io::ErrorKind::NotFound {
            Self::Missing(error)
        } else {
            Self::Other(Error::io(error))
        }
    }

    fn into_error(self) -> Error {
        match self {
            Self::Missing(error) => Error::io(error),
            Self::Other(error) => error,
        }
    }
}

impl From<Error> for ConfinedOpenError {
    fn from(error: Error) -> Self {
        Self::Other(error)
    }
}

#[cfg(unix)]
fn open_confined(root: &File, relative: &Path) -> Result<File, ConfinedOpenError> {
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    let mut current = root.try_clone().map_err(Error::io)?;
    let parts: Vec<_> = relative.components().collect();
    for (index, part) in parts.iter().enumerate() {
        let name = CString::new(part.as_os_str().as_bytes())
            .map_err(|_| Error::security("NUL in path"))?;
        let flags = libc::O_RDONLY
            | libc::O_NOFOLLOW
            | libc::O_CLOEXEC
            | libc::O_NONBLOCK
            | if index + 1 < parts.len() {
                libc::O_DIRECTORY
            } else {
                0
            };
        // SAFETY: current owns a live directory fd and name is NUL terminated.
        let fd = unsafe { libc::openat(current.as_raw_fd(), name.as_ptr(), flags) };
        if fd < 0 {
            let err = io::Error::last_os_error();
            return Err(
                if matches!(err.raw_os_error(), Some(libc::ELOOP) | Some(libc::ENOTDIR)) {
                    Error::security("symlink or non-directory path component rejected").into()
                } else {
                    ConfinedOpenError::from_open(err)
                },
            );
        }
        // SAFETY: successful openat returns a fresh owned descriptor.
        current = unsafe { File::from_raw_fd(fd) };
    }
    if !current.metadata().map_err(Error::io)?.is_file() {
        return Err(Error::security("only regular files are accepted").into());
    }
    Ok(current)
}
#[cfg(not(any(unix, windows)))]
fn open_confined(_root: &Path, _relative: &Path) -> Result<File, ConfinedOpenError> {
    Err(Error::security("secure file inspection is unsupported on this platform").into())
}

/// Full-input hashing is opt-in and bounded by `Policy::max_bytes`.
#[derive(Clone, Copy, Debug, Default)]
pub struct InspectOptions {
    pub sha256: bool,
}

pub fn inspect(policy: &Policy, path: &Path) -> Report {
    inspect_with_options(policy, path, InspectOptions::default())
}

pub fn inspect_with_options(policy: &Policy, path: &Path, options: InspectOptions) -> Report {
    let start = Instant::now();
    let mut report = Report::new(path);
    let result = (|| -> Result<(), Error> {
        let mut file = policy.open(path)?;
        let size = file.metadata().map_err(Error::io)?.len();
        report.input.size_bytes = Some(size);
        if size > policy.max_bytes {
            return Err(Error::security("input exceeds max_bytes budget"));
        }
        let mut bytes = Vec::new();
        (&mut file)
            .take(PROBE_BYTES.min(policy.max_bytes))
            .read_to_end(&mut bytes)
            .map_err(Error::io)?;
        report.input.bytes_probed = bytes.len();
        let mut format = detect(&bytes);
        report.input.evidence = Some("prefix_only");
        if format == Format::Zip {
            format = container::inspect(&mut file, size, &mut report.input.bytes_probed)?;
            report.input.evidence = Some("zip_directory_and_local_headers");
            report.engine = "fileforge-container-probe";
            report.warnings.push(Diagnostic {
                code: "payloads_not_validated".into(),
                message: "ZIP metadata only: payloads, CRCs, XML and relationships are not validated or decompressed. Office labels are family candidates, not confirmed DOCX/XLSX/PPTX types.".into(),
            });
        } else {
            report.warnings.push(Diagnostic { code: "not_validated".into(), message: "Prefix detection only; file structure and full text encoding are not validated.".into() });
        }
        if format == Format::Pdf {
            report.input.pdf_header = pdf::header_evidence(&bytes);
            report.warnings.push(Diagnostic {
                code: "pdf_header_only".into(),
                message: "PDF header evidence only, not document validation or effective version. Objects, pages, text, encryption, signatures and active content are not inspected; a recognized header does not establish safety or readability.".into(),
            });
        }
        report.input.detected_format = Some(format);
        if options.sha256 {
            use std::io::{Seek, SeekFrom};
            file.seek(SeekFrom::Start(0)).map_err(Error::io)?;
            let (digest, bytes_hashed) = hash::sha256_bounded(&mut file, policy.max_bytes)?;
            report.input.sha256 = Some(digest);
            report.input.bytes_hashed = Some(bytes_hashed);
            report.warnings.push(Diagnostic {
                code: "hash_source_not_snapshot".into(),
                message: "SHA-256 covers the bytes observed during the bounded hash read, not an atomic snapshot. Concurrent source changes may make detection, size metadata and digest inconsistent.".into(),
            });
        }
        Ok(())
    })();
    if let Err(e) = result {
        report.status = "failed";
        report.exit_code = e.exit_code;
        report.diagnostics.push(Diagnostic {
            code: e.code.into(),
            message: e.message,
        });
    }
    report.duration_ms = start.elapsed().as_millis();
    report
}
pub fn plan(policy: &Policy, path: &Path, target: &str) -> Report {
    let mut report = inspect(policy, path);
    report.requested_target = Some(target.to_owned());
    if report.exit_code == 0 {
        report.status = "unsupported";
        report.exit_code = 3;
        report.diagnostics.push(Diagnostic {
            code: "no_conversion_engine".into(),
            message: "No conversion route was selected. CSV/TSV to HTML requires an explicit dialect. No output was created.".into(),
        });
    }
    report
}
/// A batch input excluded before any worker started. Always reported, so an
/// automatic exclusion is never an invisible change to the result set.
#[derive(Debug, Serialize)]
pub struct SkippedInput {
    pub index: usize,
    #[serde(serialize_with = "serialize_path")]
    pub path: PathBuf,
    pub reason: &'static str,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct BatchOptions {
    /// Admit transient/owner-lock files instead of excluding them.
    pub include_transient: bool,
}

#[derive(Serialize)]
pub struct BatchReport {
    pub schema_version: &'static str,
    pub status: &'static str,
    pub jobs: usize,
    pub reports: Vec<Report>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<SkippedInput>,
    pub exit_code: u8,
}
pub fn batch(policy: &Policy, paths: &[PathBuf], jobs: usize) -> Result<BatchReport, Error> {
    batch_with_options(policy, paths, jobs, BatchOptions::default(), |_| Ok(()))
}
/// Batch with explicit transient-file admission (CLI `--include-transient`).
pub fn batch_with_policy(
    policy: &Policy,
    paths: &[PathBuf],
    jobs: usize,
    options: BatchOptions,
) -> Result<BatchReport, Error> {
    batch_with_options(policy, paths, jobs, options, |_| Ok(()))
}
#[cfg(test)]
fn batch_with_spawn_gate(
    policy: &Policy,
    paths: &[PathBuf],
    jobs: usize,
    before_spawn: impl Fn(usize) -> io::Result<()>,
) -> Result<BatchReport, Error> {
    batch_with_options(policy, paths, jobs, BatchOptions::default(), before_spawn)
}
fn batch_with_options(
    policy: &Policy,
    paths: &[PathBuf],
    jobs: usize,
    options: BatchOptions,
    before_spawn: impl Fn(usize) -> io::Result<()>,
) -> Result<BatchReport, Error> {
    if jobs == 0 || jobs > MAX_JOBS || paths.is_empty() || paths.len() > MAX_BATCH_FILES {
        return Err(Error {
            code: "invalid_batch",
            message: format!("batch requires 1..={MAX_BATCH_FILES} files and 1..={MAX_JOBS} jobs"),
            exit_code: 2,
        });
    }
    // Exclusion happens on the caller's path list, before any worker starts and
    // before the confined handle is opened. It is a classification, not an I/O
    // operation: no file is touched, moved or removed.
    let mut skipped = Vec::new();
    let mut active: Vec<PathBuf> = Vec::new();
    for (index, path) in paths.iter().enumerate() {
        if !options.include_transient {
            if let Some(reason) = file_filter::transient_reason(path) {
                skipped.push(SkippedInput {
                    index,
                    path: path.clone(),
                    reason,
                });
                continue;
            }
        }
        active.push(path.clone());
    }
    if active.is_empty() {
        return Ok(BatchReport {
            schema_version: SCHEMA_VERSION,
            status: "success",
            jobs: 0,
            reports: vec![],
            skipped,
            exit_code: 0,
        });
    }
    let next = AtomicUsize::new(0);
    let workers = jobs.min(active.len());
    // Scoped workers borrow the filtered list; it outlives every join.
    let active: &[PathBuf] = &active;
    let mut indexed = std::thread::scope(|scope| {
        let mut handles = Vec::new();
        let mut worker_error = None;
        for worker in 0..workers {
            let next = &next;
            let spawned = before_spawn(worker).and_then(|()| {
                std::thread::Builder::new()
                    .name(format!("fileforge-inspect-{worker}"))
                    .spawn_scoped(scope, move || {
                        let mut results = Vec::new();
                        loop {
                            let index = next.fetch_add(1, Ordering::Relaxed);
                            if index >= active.len() {
                                break;
                            }
                            results.push((index, inspect(policy, &active[index])));
                        }
                        results
                    })
            });
            match spawned {
                Ok(handle) => handles.push(handle),
                Err(error) => {
                    worker_error = Some(Error {
                        code: "worker_start_failed",
                        message: format!("could not start inspection worker: {error}"),
                        exit_code: 1,
                    });
                    break;
                }
            }
        }
        let mut results = Vec::new();
        // Join every started worker even on failures so scope cannot re-panic
        // because an unjoined worker also failed.
        for handle in handles {
            match handle.join() {
                Ok(worker_results) => results.extend(worker_results),
                Err(_) => {
                    worker_error.get_or_insert(Error {
                        code: "worker_failed",
                        message: "inspection worker panicked".into(),
                        exit_code: 1,
                    });
                }
            }
        }
        match worker_error {
            Some(error) => Err(error),
            None => Ok(results),
        }
    })?;
    indexed.sort_by_key(|(index, _)| *index);
    let reports: Vec<_> = indexed.into_iter().map(|(_, report)| report).collect();
    let successes = reports.iter().filter(|r| r.exit_code == 0).count();
    let exit_code = if successes == reports.len() {
        0
    } else if successes > 0 {
        5
    } else if reports.iter().all(|r| r.exit_code == 4) {
        4
    } else {
        1
    };
    Ok(BatchReport {
        schema_version: SCHEMA_VERSION,
        status: if exit_code == 0 {
            "success"
        } else if exit_code == 5 {
            "partial"
        } else {
            "failed"
        },
        jobs: workers,
        reports,
        skipped,
        exit_code,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn magic_precedes_filename() {
        assert_eq!(detect(b"%PDF-1.7"), Format::Pdf);
        assert_eq!(detect(b"PK\x03\x04word/document.xml"), Format::Zip);
        assert_eq!(detect(b"\0unknown"), Format::Unknown);
        assert_eq!(detect(b""), Format::Unknown);
    }
    #[test]
    fn signatures() {
        for (bytes, expected) in [
            (b"\x89PNG\r\n\x1a\n".as_slice(), Format::Png),
            (b"\xff\xd8\xff", Format::Jpeg),
            (b"GIF89a", Format::Gif),
            (b"RIFF0000WEBP", Format::Webp),
            (b"\x1f\x8b\x08", Format::Gzip),
            (b"hello\n", Format::Utf8Text),
        ] {
            assert_eq!(detect(bytes), expected);
        }
    }
    #[test]
    fn traversal_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let policy = Policy::new(dir.path(), 1024).unwrap();
        assert_eq!(inspect(&policy, Path::new("../secret")).exit_code, 4);
    }
    #[cfg(any(unix, windows))]
    #[test]
    fn regular_inspection_and_budget() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("fake.jpg"), b"%PDF-1.7").unwrap();
        let policy = Policy::new(dir.path(), 1024).unwrap();
        let report = inspect(&policy, Path::new("fake.jpg"));
        assert_eq!(report.input.detected_format, Some(Format::Pdf));
        assert_eq!(report.exit_code, 0);
        assert!(report.outputs.is_empty());
        let strict = Policy::new(dir.path(), 2).unwrap();
        assert_eq!(inspect(&strict, Path::new("fake.jpg")).exit_code, 4);
        assert_eq!(plan(&policy, Path::new("fake.jpg"), "png").exit_code, 3);
    }
    #[cfg(unix)]
    #[test]
    fn symlinks_and_directories_rejected() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("file"), b"ok").unwrap();
        symlink("file", dir.path().join("link")).unwrap();
        symlink(".", dir.path().join("linked_dir")).unwrap();
        let policy = Policy::new(dir.path(), 1024).unwrap();
        for path in ["link", "linked_dir/file", "."] {
            assert_eq!(inspect(&policy, Path::new(path)).exit_code, 4);
        }
    }
    #[cfg(any(unix, windows))]
    #[test]
    fn bounded_batch_preserves_order_and_partial_status() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a"), b"hi").unwrap();
        let policy = Policy::new(dir.path(), 1024).unwrap();
        let paths = vec![PathBuf::from("a"), PathBuf::from("missing")];
        let report = batch(&policy, &paths, 2).unwrap();
        assert_eq!(report.exit_code, 5);
        assert_eq!(report.reports[0].input.path, Path::new("a"));
        assert!(batch(&policy, &paths, 0).is_err());
        assert!(batch(&policy, &paths, MAX_JOBS + 1).is_err());
        assert!(batch(&policy, &vec![PathBuf::from("a"); MAX_BATCH_FILES + 1], 1).is_err());
    }
    #[cfg(unix)]
    #[test]
    fn root_handle_survives_path_replacement() {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("root");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("file"), b"%PDF-1.7").unwrap();
        let policy = Policy::new(&root, 1024).unwrap();
        fs::rename(&root, parent.path().join("old_root")).unwrap();
        fs::create_dir(&root).unwrap();
        fs::write(root.join("file"), b"GIF89a").unwrap();
        assert_eq!(
            inspect(&policy, Path::new("file")).input.detected_format,
            Some(Format::Pdf)
        );
    }
    #[cfg(any(unix, windows))]
    #[test]
    fn probe_is_bounded_and_outside_absolute_path_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("large"), vec![b'x'; 100_000]).unwrap();
        let policy = Policy::new(dir.path(), 100_000).unwrap();
        assert_eq!(
            inspect(&policy, Path::new("large")).input.bytes_probed,
            8192
        );
        let outside = tempfile::NamedTempFile::new().unwrap();
        assert_eq!(inspect(&policy, outside.path()).exit_code, 4);
    }
    #[cfg(unix)]
    #[test]
    fn fifo_is_rejected_without_blocking() {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let dir = tempfile::tempdir().unwrap();
        let name = CString::new(dir.path().join("pipe").as_os_str().as_bytes()).unwrap();
        // SAFETY: name is a valid NUL-terminated path in an owned test directory.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let policy = Policy::new(dir.path(), 1024).unwrap();
        assert_eq!(inspect(&policy, Path::new("pipe")).exit_code, 4);
    }
    #[test]
    fn thread_start_failures_return_errors_without_panicking() {
        let dir = tempfile::tempdir().unwrap();
        let policy = Policy::new(dir.path(), 1024).unwrap();
        let paths = vec![PathBuf::from("missing"); 2];
        // Covers failure before any worker and after one worker has started.
        for fail_at in [0, 1] {
            let outcome = batch_with_spawn_gate(&policy, &paths, 2, |worker| {
                if worker == fail_at {
                    Err(io::Error::other("injected thread resource exhaustion"))
                } else {
                    Ok(())
                }
            });
            let error = match outcome {
                Err(error) => error,
                Ok(_) => panic!("expected injected failure"),
            };
            assert_eq!(error.code, "worker_start_failed");
            assert_eq!(error.exit_code, 1);
        }
    }
}
