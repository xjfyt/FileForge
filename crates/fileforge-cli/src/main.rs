use clap::{Parser, Subcommand};
use fileforge_core::{batch, inspect, plan, Policy, DEFAULT_MAX_BYTES, SCHEMA_VERSION};
use serde::Serialize;
use serde_json::json;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(
    name = "fileforge",
    version,
    about = "Bounded, read-only file inspection and conversion planning"
)]
struct Cli {
    /// Emit one JSON document on stdout. Diagnostics never mix with JSON.
    #[arg(long, global = true)]
    json: bool,
    /// Allowed input root; relative inputs are resolved beneath this directory.
    #[arg(long, global = true, default_value = ".")]
    root: PathBuf,
    /// Maximum accepted input size in bytes (inspection reads at most 8192 bytes).
    #[arg(long, global = true, default_value_t = DEFAULT_MAX_BYTES, value_parser = clap::value_parser!(u64).range(1..))]
    max_bytes: u64,
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    /// Report implemented features and explicit limitations.
    Capabilities,
    /// List formats recognized from byte prefixes, not conversion support.
    Formats,
    /// Inspect a regular file without changing it.
    Inspect { input: PathBuf },
    /// Inspect input and report whether a conversion route exists (none yet).
    Plan {
        input: PathBuf,
        #[arg(long)]
        to: String,
    },
    /// Inspect explicit files with bounded parallelism and ordered results.
    Batch {
        #[arg(required = true, num_args = 1..)]
        inputs: Vec<PathBuf>,
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u8).range(1..=32))]
        jobs: u8,
    },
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
fn error_value(code: &str, message: &str, exit_code: u8) -> serde_json::Value {
    json!({ "schema_version": SCHEMA_VERSION, "job_id": fileforge_core::new_job_id(), "status": "failed", "input": null, "outputs": [], "engine": "fileforge", "fidelity": "not_applicable", "warnings": [], "losses": [], "diagnostics": [{"code": code, "message": message}], "duration_ms": 0, "exit_code": exit_code })
}
fn run(cli: Cli) -> io::Result<u8> {
    match &cli.command {
        Command::Capabilities => {
            let value = json!({"schema_version": SCHEMA_VERSION, "version": env!("CARGO_PKG_VERSION"), "inspection_available": cfg!(any(unix, windows)), "features": ["prefix_detection", "read_only_plan", "bounded_batch", "json_reports"], "conversions": [], "security": {"descriptor_relative_no_follow": cfg!(unix), "handle_relative_no_follow": cfg!(windows), "max_batch_files": fileforge_core::MAX_BATCH_FILES, "max_jobs": fileforge_core::MAX_JOBS, "probe_bytes": 8192}, "limitations": ["Unix and Windows inspection implemented; other platforms fail closed", "Windows requires drive-letter roots and rejects reparse points and alternate data streams; network-backed filesystems are unverified", "Windows absolute inputs require the same lexical root spelling; prefer relative inputs", "No conversion, decoding, extraction, structural validation or output writes", "ZIP subtypes are not inferred", "No timeout or cancellation enforcement", "Concurrent changes to file contents are not prevented"]});
            emit(&value, cli.json, "Implemented: prefix inspection, read-only planning, bounded inspection batch, JSON reports.\nInspection is implemented on Unix and Windows. Windows requires drive-letter roots and rejects reparse points and alternate data streams; network-backed filesystems are unverified. Prefer relative input paths. No conversion, extraction or output writes are implemented.")?;
            return Ok(0);
        }
        Command::Formats => {
            let formats = [
                "png",
                "jpeg",
                "gif",
                "webp",
                "pdf",
                "zip",
                "gzip",
                "utf8_text",
            ];
            let value = json!({"schema_version": SCHEMA_VERSION, "detection": formats, "detection_method": "prefix_only", "conversion_input": [], "conversion_output": [], "validation": [], "unknown_fallback": true});
            emit(
                &value,
                cli.json,
                &format!(
                    "Prefix detection: {}\nConversion and structural validation: none",
                    formats.join(", ")
                ),
            )?;
            return Ok(0);
        }
        _ => (),
    }
    let policy = match Policy::new(&cli.root, cli.max_bytes) {
        Ok(policy) => policy,
        Err(error) => {
            emit(
                &error_value(error.code, &error.message, error.exit_code),
                cli.json,
                &format!("{}: {}", error.code, error.message),
            )?;
            return Ok(error.exit_code);
        }
    };
    match cli.command {
        Command::Inspect { input } => {
            let report = inspect(&policy, &input);
            let summary = format!(
                "{}: {} ({})",
                input.display(),
                report.status,
                report.input.detected_format.map_or("unknown", |f| f.name())
            );
            emit(&report, cli.json, &summary)?;
            if !cli.json {
                for diagnostic in &report.diagnostics {
                    eprintln!("{}: {}", diagnostic.code, diagnostic.message);
                }
            }
            Ok(report.exit_code)
        }
        Command::Plan { input, to } => {
            let report = plan(&policy, &input, &to);
            emit(
                &report,
                cli.json,
                &format!(
                    "{} -> {to}: {}. No conversion engine is installed.",
                    input.display(),
                    report.status
                ),
            )?;
            Ok(report.exit_code)
        }
        Command::Batch { inputs, jobs } => match batch(&policy, &inputs, usize::from(jobs)) {
            Ok(report) => {
                emit(
                    &report,
                    cli.json,
                    &format!(
                        "{}: {} files inspected with {} workers",
                        report.status,
                        report.reports.len(),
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
        Command::Capabilities | Command::Formats => unreachable!(),
    }
}
fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().collect();
    let wants_json = args.iter().any(|arg| arg == "--json");
    let cli = match Cli::try_parse_from(args) {
        Ok(cli) => cli,
        Err(error) => {
            let help = matches!(
                error.kind(),
                clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion
            );
            if wants_json && !help {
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
