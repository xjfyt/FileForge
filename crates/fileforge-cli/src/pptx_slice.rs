use super::render::{invalid, io_error, keep_manifest, publish, read_bounded};
use clap::Args;
use fileforge_core::{
    pptx::{slice, MAX_SLIDES},
    Error, Policy,
};
use serde_json::{json, Value};
use std::{path::PathBuf, time::Instant};

#[derive(Args)]
pub(super) struct SliceArgs {
    input: PathBuf,
    /// Distinct one-based source slides or inclusive ranges, for example 1,3-5.
    #[arg(long)]
    slides: String,
    /// Require the SHA-256 of the exact source bytes.
    #[arg(long)]
    expect_sha256: Option<String>,
    /// Existing operator-controlled parent directory for the new job directory.
    #[arg(long)]
    output_dir: PathBuf,
}

pub(super) fn capabilities() -> Value {
    json!({
        "available": true,
        "command": "pptx-slice",
        "from": "pptx",
        "to": "pptx",
        "backend": "native_ooxml",
        "requires": ["--slides", "--output-dir"],
        "order": "source_slide_order",
        "external_processes": false,
        "expected_source_sha256_flag": "--expect-sha256",
        "max_input_bytes": slice::MAX_INPUT_BYTES,
        "max_output_bytes": slice::MAX_OUTPUT_BYTES,
        "max_source_slides": MAX_SLIDES,
        "mcp_available": false,
        "redaction": false
    })
}

pub(super) fn execute(args: SliceArgs, policy: &Policy, max_bytes: u64) -> Result<Value, Error> {
    let started = Instant::now();
    if let Some(expected) = args.expect_sha256.as_deref() {
        fileforge_core::validate_expected_sha256(expected)?;
    }
    let root = std::path::absolute(&args.output_dir).map_err(io_error)?;
    if args.input.to_str().is_none() || root.to_str().is_none() {
        return Err(invalid(
            "PPTX slice input and output paths must be valid Unicode",
        ));
    }
    if !root.is_dir() {
        return Err(invalid("--output-dir must be an existing directory"));
    }
    let bytes = read_bounded(
        policy.open(&args.input)?,
        max_bytes.min(slice::MAX_INPUT_BYTES),
    )?;
    let input_size = bytes.len();
    let sha256 = fileforge_core::sha256_bytes(&bytes);
    if let Some(expected) = args.expect_sha256.as_deref() {
        fileforge_core::check_expected_sha256(expected, &sha256)?;
    }
    let subset = slice::export(bytes, &args.slides)?;
    let output = tempfile::Builder::new()
        .prefix("fileforge-pptx-slice-")
        .tempdir_in(root)
        .map_err(io_error)?;
    let artifact = publish(output.path(), "selected.pptx", &subset.bytes, None, None)?;
    let slide_map: Vec<_> = subset
        .slides
        .iter()
        .enumerate()
        .map(|(index, source_slide)| json!({"source_slide": source_slide, "output_slide": index + 1}))
        .collect();
    let mut losses = Vec::new();
    for (count, code, message) in [
        (subset.dropped_root_relationships, "pptx_slice_package_properties", "Document-level metadata, thumbnails or signatures were omitted."),
        (subset.dropped_presentation_settings, "pptx_slice_presentation_settings", "Document-wide slide sections, custom shows or presentation/view settings were omitted."),
        (subset.dropped_slide_relationships, "pptx_slice_unselected_slide_links", "Relationships from retained parts to discarded slides were removed."),
    ] {
        if count != 0 {
            losses.push(json!({"code": code, "message": message, "count": count}));
        }
    }
    let report = json!({
        "schema_version": fileforge_core::SCHEMA_VERSION,
        "job_id": fileforge_core::new_job_id(),
        "status": "success",
        "engine": "native_ooxml",
        "input": {"path": args.input, "format": "pptx", "sha256": sha256, "size_bytes": input_size},
        "output_format": "pptx",
        "output_dir": output.path(),
        "outputs": [artifact],
        "source_slide_count": subset.source_slide_count,
        "output_slide_count": subset.slides.len(),
        "slides_selected": subset.slides,
        "slide_map": slide_map,
        "slide_numbering": "one_based_source_and_output_pptx",
        "fidelity": if subset.slides.len() == subset.source_slide_count { "source_bytes_preserved" } else { "retained_slide_parts_preserved_except_removed_links" },
        "notices": [
            {"code": "pptx_slice_validation", "message": "ZIP admission, required PPTX relationships and source slide selection were checked. Visual fidelity requires rendering in a presentation application."}
        ],
        "warnings": [
            {"code": "pptx_slice_not_redaction", "message": "Retained parts can contain shared media, notes, external references and embedded objects."}
        ],
        "losses": losses,
        "diagnostics": [],
        "duration_ms": started.elapsed().as_millis(),
        "exit_code": 0
    });
    keep_manifest(output, &report)?;
    Ok(report)
}
