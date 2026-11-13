//! Bounded concurrent stored-text reads with one report per submitted path.
use super::batch_jobs::{self, BatchReport};
use clap::Args;
use fileforge_core::{document, Error, Policy};
use serde::Serialize;
use serde_json::{json, Value};
use std::path::PathBuf;

const MAX_FILES: usize = 32;
const MAX_JOBS: u8 = 4;
const MIN_REPORT_BYTES: u32 = 4 * 1024;
const MAX_REPORT_BYTES: u32 = 1024 * 1024;
const DEFAULT_REPORT_BYTES: u32 = 128 * 1024;

#[derive(Args)]
pub(super) struct BatchArgs {
    /// Explicit input paths in the order the reports should be returned.
    #[arg(required = true, num_args = 1..)]
    inputs: Vec<PathBuf>,
    /// Maximum number of concurrent readers.
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u8).range(1..=i64::from(MAX_JOBS)))]
    jobs: u8,
    /// Include section text in addition to the unified text.
    #[arg(long)]
    include_sections: bool,
    /// Maximum serialized document report bytes per input.
    #[arg(long, default_value_t = DEFAULT_REPORT_BYTES, value_parser = clap::value_parser!(u32).range(i64::from(MIN_REPORT_BYTES)..=i64::from(MAX_REPORT_BYTES)))]
    max_report_bytes: u32,
}

pub(super) fn capabilities() -> Value {
    json!({
        "available": cfg!(any(unix, windows)),
        "command": "batch-document",
        "max_files": MAX_FILES,
        "max_jobs": MAX_JOBS,
        "min_report_bytes": MIN_REPORT_BYTES,
        "max_report_bytes": MAX_REPORT_BYTES,
        "default_report_bytes": DEFAULT_REPORT_BYTES,
        "input_order_preserved": true,
        "index_base": 0,
        "default_include_sections": false,
        "per_item_report_limit_code": "batch_document_report_limit",
        "writes_files": false,
        "mcp_available": false
    })
}

#[derive(Serialize)]
#[serde(untagged)]
pub(super) enum ItemReport {
    Document(Box<document::DocumentText>),
    Error(Value),
}

pub(super) fn execute(args: BatchArgs, policy: &Policy) -> Result<BatchReport<ItemReport>, Error> {
    if args.inputs.len() > MAX_FILES {
        return Err(Error {
            code: "invalid_batch_document",
            message: format!("batch-document accepts at most {MAX_FILES} explicit files"),
            exit_code: 2,
        });
    }

    let jobs = usize::from(args.jobs).min(args.inputs.len());
    let options = document::DocumentOptions {
        omit_sections: !args.include_sections,
        ..Default::default()
    };
    let report_limit = args.max_report_bytes as usize;
    batch_jobs::execute(
        &args.inputs,
        jobs,
        |input| {
            let document = document::extract_with_options(policy, input, options);
            if super::bounded_json(&document, report_limit).is_some() {
                let exit_code = document.exit_code;
                return (ItemReport::Document(Box::new(document)), exit_code);
            }
            (
                ItemReport::Error(super::error_value(
                    "batch_document_report_limit",
                    "Document report exceeds the per-file JSON budget; read it separately or select a PDF page range",
                    4,
                )),
                4,
            )
        },
        || {
            ItemReport::Error(super::error_value(
                "worker_failed",
                "a document reader panicked",
                1,
            ))
        },
    )
}
