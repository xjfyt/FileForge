//! Batch the existing PDF-to-image renderer over an explicit path list.
use super::{
    error, execute as render, invalid, io_error, poppler_path, render_limit_capabilities,
    selected_pages, Backend, RenderArgs, RenderLimits, Target, DEFAULT_PDF_TIMEOUT_SECS,
    MAX_SELECTED_PAGES, MAX_SOURCE_PDF_PAGES,
};
use crate::batch_jobs::{self, BatchReport};
use clap::{Args, ValueEnum};
use fileforge_core::{Error, Policy};
use serde_json::{json, Value};
use std::path::PathBuf;

const MAX_FILES: usize = 8;
const MAX_JOBS: u8 = 2;

#[derive(Clone, Copy, ValueEnum)]
enum ImageTarget {
    Png,
    Jpg,
}

#[derive(Clone, Copy, ValueEnum)]
enum PdfBackend {
    Poppler,
    Hayro,
}

#[derive(Args)]
pub(crate) struct BatchArgs {
    /// Explicit PDF input paths in report order.
    #[arg(required = true, num_args = 1..)]
    inputs: Vec<PathBuf>,
    /// Distinct one-based pages or ranges applied to each input, for example 1,3-5.
    #[arg(long)]
    pages: String,
    /// PDF rasterizer. Hayro requires the pdf-render-native feature.
    #[arg(long, value_enum, default_value = "poppler")]
    backend: PdfBackend,
    /// Absolute directory containing pdfinfo and pdftoppm for Poppler.
    #[arg(long, required_if_eq("backend", "poppler"))]
    poppler_bin: Option<PathBuf>,
    /// Existing operator-controlled parent directory for per-file jobs.
    #[arg(long)]
    output_dir: PathBuf,
    /// Acknowledge that external renderers run with your OS permissions.
    #[arg(long)]
    trusted_input: bool,
    #[arg(long, value_enum, default_value = "png")]
    to: ImageTarget,
    #[command(flatten)]
    limits: RenderLimits,
    /// Deadline per PDF, shared by its external commands (default 90).
    #[arg(long, value_parser = clap::value_parser!(u64).range(1..=600))]
    timeout_secs: Option<u64>,
    /// Maximum concurrent render jobs.
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u8).range(1..=i64::from(MAX_JOBS)))]
    jobs: u8,
}

pub(crate) fn capabilities() -> Value {
    json!({
        "available": cfg!(any(unix, windows)),
        "command": "batch-render",
        "from": ["pdf"],
        "to": ["png", "jpg"],
        "backend": "poppler",
        "requires": ["--pages", "--poppler-bin", "--output-dir", "--trusted-input"],
        "native_pdf": {
            "available": cfg!(feature = "pdf-render-native"),
            "backend": "hayro",
            "backend_flag": "--backend",
            "requires": ["--pages", "--output-dir"],
            "external_processes": false
        },
        "max_files": MAX_FILES,
        "max_jobs": MAX_JOBS,
        "max_source_pdf_pages": MAX_SOURCE_PDF_PAGES,
        "max_selected_pages_per_input": MAX_SELECTED_PAGES,
        "output_controls_per_input": render_limit_capabilities(),
        "timeout_secs_default": DEFAULT_PDF_TIMEOUT_SECS,
        "input_order_preserved": true,
        "index_base": 0,
        "writes_files": true,
        "automatic_fallback": false,
        "dependency_probe_performed": false,
        "mcp_available": false
    })
}

pub(crate) fn execute(
    args: BatchArgs,
    policy: &Policy,
    max_bytes: u64,
) -> Result<BatchReport<Value>, Error> {
    if args.inputs.len() > MAX_FILES {
        return Err(invalid(format!(
            "batch-render accepts at most {MAX_FILES} explicit PDF files"
        )));
    }
    let backend = match args.backend {
        PdfBackend::Poppler => {
            if !args.trusted_input {
                return Err(invalid("batch-render requires --trusted-input; external processes run with your OS permissions"));
            }
            Backend::Poppler
        }
        PdfBackend::Hayro => {
            if args.poppler_bin.is_some() {
                return Err(invalid("Hayro does not take --poppler-bin"));
            }
            if !cfg!(feature = "pdf-render-native") {
                return Err(error(
                    "render_backend_unavailable",
                    "Hayro requires a pdf-render-native build",
                    3,
                ));
            }
            Backend::Hayro
        }
    };
    if args.pages == "all" {
        return Err(invalid(
            "batch-render requires explicit source pages or ranges",
        ));
    }
    let target = match args.to {
        ImageTarget::Png => Target::Png,
        ImageTarget::Jpg => Target::Jpg,
    };
    args.limits.validate(target)?;
    selected_pages(Some(&args.pages), MAX_SOURCE_PDF_PAGES)?;
    if backend == Backend::Poppler {
        let bin = args
            .poppler_bin
            .as_deref()
            .ok_or_else(|| invalid("Poppler rendering requires --poppler-bin"))?;
        poppler_path(bin, "pdfinfo")?;
        poppler_path(bin, "pdftoppm")?;
    }
    let output_dir = std::path::absolute(&args.output_dir).map_err(io_error)?;
    if output_dir.to_str().is_none() || !output_dir.is_dir() {
        return Err(invalid(
            "--output-dir must be an existing directory with a Unicode path",
        ));
    }
    let jobs = usize::from(args.jobs).min(args.inputs.len());
    batch_jobs::execute(
        &args.inputs,
        jobs,
        |input| {
            let result = render(
                RenderArgs {
                    input: input.to_path_buf(),
                    backend,
                    office_exe: None,
                    wordcraft_strict: false,
                    poppler_bin: args.poppler_bin.clone(),
                    rasterizer: None,
                    output_dir: output_dir.clone(),
                    trusted_input: args.trusted_input,
                    to: target,
                    sheet: None,
                    range: None,
                    whole_sheet: false,
                    pages: Some(args.pages.clone()),
                    pdf_box_units: false,
                    max_source_pages: None,
                    original_slides: false,
                    expect_sha256: None,
                    limits: args.limits,
                    timeout_secs: args.timeout_secs,
                },
                policy,
                max_bytes,
            );
            match result {
                Ok(report) => (report, 0),
                Err(error) => (
                    crate::error_value(error.code, &error.message, error.exit_code),
                    error.exit_code,
                ),
            }
        },
        || crate::error_value("worker_failed", "a render worker panicked", 1),
    )
}
