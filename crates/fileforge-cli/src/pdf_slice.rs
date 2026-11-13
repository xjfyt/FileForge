//! Build a selected-page PDF with an explicitly configured local qpdf.
use super::render::{
    artifact_file, bad_artifact, executable, invalid, io_error, keep_manifest, pdf_pages,
    poppler_path, process_lifetime, publish, read_bounded, run_process, selected_pages, stage_pdf,
    MAX_INPUT_BYTES, MAX_PDF_BYTES, MAX_SELECTED_PAGES, MAX_SOURCE_PDF_PAGES,
};
use clap::Args;
use fileforge_core::{Error, Policy};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Args)]
pub(super) struct SliceArgs {
    input: PathBuf,
    /// Distinct one-based source pages or ranges, for example 1,3-5.
    #[arg(long)]
    pages: String,
    /// Require this SHA-256 for the staged source PDF before starting qpdf or pdfinfo.
    #[arg(long)]
    expect_sha256: Option<String>,
    /// Absolute path to a locally installed qpdf executable.
    #[arg(long)]
    qpdf_exe: PathBuf,
    /// Absolute directory containing Poppler's pdfinfo.
    #[arg(long)]
    poppler_bin: PathBuf,
    /// Existing operator-controlled parent directory for the new job directory.
    #[arg(long)]
    output_dir: PathBuf,
    /// Acknowledge that local tools run with your OS permissions.
    #[arg(long)]
    trusted_input: bool,
    /// Total deadline shared by the external commands.
    #[arg(long, default_value_t = 120, value_parser = clap::value_parser!(u64).range(1..=600))]
    timeout_secs: u64,
}

pub(super) fn capabilities() -> Value {
    json!({
        "available": cfg!(any(unix, windows)),
        "command": "pdf-slice",
        "from": "pdf",
        "to": "pdf",
        "backend": "qpdf",
        "validator": "pdfinfo",
        "requires": ["--pages", "--qpdf-exe", "--poppler-bin", "--trusted-input", "--output-dir"],
        "order": "source_page_order",
        "external_processes": true,
        "process_lifetime": process_lifetime(),
        "dependency_probe_performed": false,
        "automatic_fallback": false,
        "redaction": false,
        "max_input_bytes": MAX_INPUT_BYTES,
        "max_output_bytes": MAX_PDF_BYTES,
        "max_source_pdf_pages": MAX_SOURCE_PDF_PAGES,
        "max_selected_pages": MAX_SELECTED_PAGES,
        "expected_source_sha256_flag": "--expect-sha256",
        "mcp_available": false
    })
}

pub(super) fn execute(args: SliceArgs, policy: &Policy, max_bytes: u64) -> Result<Value, Error> {
    if let Some(expected) = args.expect_sha256.as_deref() {
        fileforge_core::validate_expected_sha256(expected)?;
    }
    if !args.trusted_input {
        return Err(invalid(
            "pdf-slice requires --trusted-input; external processes run with your OS permissions",
        ));
    }
    if args.pages == "all" {
        return Err(invalid(
            "pdf-slice requires explicit source pages or ranges",
        ));
    }
    let qpdf = executable(&args.qpdf_exe, "--qpdf-exe")?;
    let pdfinfo = poppler_path(&args.poppler_bin, "pdfinfo")?;
    let root = std::path::absolute(&args.output_dir).map_err(io_error)?;
    if args.input.to_str().is_none() || root.to_str().is_none() {
        return Err(invalid(
            "PDF slice input and output paths must be valid Unicode",
        ));
    }
    if !root.is_dir() {
        return Err(invalid("--output-dir must be an existing directory"));
    }
    let started = Instant::now();
    let deadline = started + Duration::from_secs(args.timeout_secs);
    let temp_root = std::path::absolute(std::env::temp_dir()).map_err(io_error)?;
    let scratch = tempfile::Builder::new()
        .prefix("fileforge-pdf-slice-work-")
        .tempdir_in(temp_root)
        .map_err(io_error)?;
    let (source, sha256) = stage_pdf(
        policy.open(&args.input)?,
        max_bytes.min(MAX_INPUT_BYTES),
        scratch.path(),
    )?;
    if let Some(expected) = args.expect_sha256.as_deref() {
        fileforge_core::check_expected_sha256(expected, &sha256)?;
    }
    let count = pdf_pages(&source, &pdfinfo, scratch.path(), deadline)?;
    let pages = selected_pages(Some(&args.pages), count)?;
    let range = pages
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let subset = scratch.path().join("selected.pdf");
    let mut command = Command::new(qpdf);
    command
        .args([
            "--empty",
            "--suppress-recovery",
            "--stream-data=preserve",
            "--pages",
        ])
        .arg(&source)
        .arg(range)
        .arg("--")
        .arg(&subset);
    run_process(command, "qpdf", scratch.path(), deadline, Stdio::null())?;
    let output_count = pdf_pages(&subset, &pdfinfo, scratch.path(), deadline)?;
    if output_count as usize != pages.len() {
        return Err(bad_artifact(
            "Selected PDF page count does not match the request",
        ));
    }
    let bytes = read_bounded(artifact_file(&subset)?, MAX_PDF_BYTES)?;
    let output = tempfile::Builder::new()
        .prefix("fileforge-pdf-slice-")
        .tempdir_in(root)
        .map_err(io_error)?;
    let artifact = publish(output.path(), "selected.pdf", &bytes, None, None)?;
    let page_map: Vec<_> = pages
        .iter()
        .enumerate()
        .map(|(index, source_page)| json!({"source_page": source_page, "output_page": index + 1}))
        .collect();
    let report = json!({
        "schema_version": fileforge_core::SCHEMA_VERSION,
        "job_id": fileforge_core::new_job_id(),
        "status": "success",
        "engine": "qpdf",
        "input": {"path": args.input, "format": "pdf", "sha256": sha256},
        "output_format": "pdf",
        "output_dir": output.path(),
        "outputs": [artifact],
        "page_count": count,
        "output_page_count": output_count,
        "page_numbering": "one_based_source_and_output_pdf",
        "pages_selected": pages,
        "page_map": page_map,
        "fidelity": "page_subset_unverified_against_source",
        "notices": [
            {"code": "pdf_slice_validation", "message": "The output PDF header, encryption state and expected page count were checked. Visual fidelity was not checked."},
            {"code": "render_trusted_input", "message": "External processes run without FileForge filesystem or network isolation."}
        ],
        "warnings": [
            {"code": "pdf_slice_not_redaction", "message": "Selected pages can retain shared resources, annotations, attachments or active content. This output is not redacted or sanitized."}
        ],
        "losses": [
            {"code": "pdf_slice_document_structure", "message": "A new PDF is assembled from selected pages without carrying over the original document catalog. Bookmarks, tags and metadata may be absent. Form behavior, link destinations and signatures are not guaranteed to survive."}
        ],
        "diagnostics": [],
        "duration_ms": started.elapsed().as_millis(),
        "exit_code": 0
    });
    keep_manifest(output, &report)?;
    Ok(report)
}
