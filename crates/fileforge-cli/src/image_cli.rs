use clap::{Args, Subcommand, ValueEnum};
use fileforge_core::{image_processing as png, Policy};
use serde_json::json;
use std::{io, path::PathBuf, time::Instant};

#[derive(Clone, Copy, ValueEnum)]
pub(super) enum Format {
    Png,
}
#[derive(Args)]
pub(super) struct Input {
    input: PathBuf,
    /// Required; only static non-interlaced metadata-free 8-bit RGB/RGBA PNG.
    #[arg(long, value_enum)]
    format: Format,
}
#[derive(Args)]
pub(super) struct Output {
    /// Existing trusted output directory; never overwrites. Platform restrictions apply.
    #[arg(long)]
    output_root: PathBuf,
    /// Single leaf filename ending in .png. Binary output is never written to stdout.
    #[arg(long)]
    output: PathBuf,
}
#[derive(Subcommand)]
pub(super) enum Command {
    /// Decode and report stored dimensions/channels; no output file or reencoding.
    Info {
        #[command(flatten)]
        input: Input,
    },
    /// Lossless stored samples, not guaranteed smaller; not metadata or privacy scrubbing.
    Reencode {
        #[command(flatten)]
        input: Input,
        #[command(flatten)]
        output: Output,
    },
    /// Lossless optimization, never larger; effort controls computation, not quality.
    Optimize {
        #[command(flatten)]
        input: Input,
        #[command(flatten)]
        output: Output,
        #[arg(long, default_value_t = 2, value_parser=clap::value_parser!(u8).range(0..=6))]
        effort: u8,
    },
    /// Clockwise rotation of stored pixels, including alpha and hidden RGB.
    Rotate {
        #[command(flatten)]
        input: Input,
        #[command(flatten)]
        output: Output,
        #[arg(long, value_parser = ["90", "180", "270"])]
        degrees: String,
    },
    /// Zero-based rectangle in stored pixels; removes pixels outside the rectangle.
    Crop {
        #[command(flatten)]
        input: Input,
        #[command(flatten)]
        output: Output,
        #[arg(long)]
        x: u32,
        #[arg(long)]
        y: u32,
        #[arg(long, value_parser=clap::value_parser!(u32).range(1..))]
        width: u32,
        #[arg(long, value_parser=clap::value_parser!(u32).range(1..))]
        height: u32,
    },
}
fn error(error: fileforge_core::Error, as_json: bool) -> io::Result<u8> {
    if as_json {
        super::emit(
            &super::error_value(error.code, &error.message, error.exit_code),
            true,
            "",
        )?;
    } else {
        eprintln!("{}: {}", error.code, error.message);
    }
    Ok(error.exit_code)
}
pub(super) fn run(command: Command, policy: &Policy, as_json: bool) -> io::Result<u8> {
    let (input, output, operation, name) = match command {
        Command::Info { input } => {
            return match png::info_png(policy, &input.input) {
                Ok(info) => {
                    let value = json!({"schema_version":fileforge_core::SCHEMA_VERSION,"status":"success","exit_code":0,"image":info,"outputs":[],"warning":"Stored pixel information only; not privacy scrubbing, color management or a security scan. No hard process-memory or time bound."});
                    super::emit(
                        &value,
                        as_json,
                        &format!(
                            "PNG {}x{}, {} channels, 8-bit; {} input bytes; decoded, not sanitized",
                            info.width, info.height, info.channels, info.input_bytes
                        ),
                    )?;
                    Ok(0)
                }
                Err(e) => error(e, as_json),
            }
        }
        Command::Reencode { input, output } => {
            (input, output, png::Operation::Reencode, "reencode")
        }
        Command::Optimize {
            input,
            output,
            effort,
        } => (
            input,
            output,
            png::Operation::Optimize { effort },
            "optimize",
        ),
        Command::Rotate {
            input,
            output,
            degrees,
        } => {
            let operation = match degrees.as_str() {
                "90" => png::Operation::Rotate90,
                "180" => png::Operation::Rotate180,
                "270" => png::Operation::Rotate270,
                _ => unreachable!("clap validates degrees"),
            };
            (input, output, operation, "rotate")
        }
        Command::Crop {
            input,
            output,
            x,
            y,
            width,
            height,
        } => (
            input,
            output,
            png::Operation::Crop {
                x,
                y,
                width,
                height,
            },
            "crop",
        ),
    };
    if !output
        .output
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("png"))
    {
        return error(
            fileforge_core::Error {
                code: "invalid_arguments",
                message: "PNG output requires a .png filename".into(),
                exit_code: 2,
            },
            as_json,
        );
    }
    let start = Instant::now();
    let result = png::process_png(policy, &input.input, operation);
    let mut report = png::processing_report(&input.input, &result);
    report.duration_ms = start.elapsed().as_millis();
    let metadata = json!({"operation":name,"parameters":operation,"image":result.as_ref().ok().map(|p| &p.metadata)});
    super::file_output::bytes_to_file(
        report,
        result.as_ref().ok().map(|p| p.bytes.as_slice()),
        metadata,
        &output.output_root,
        &output.output,
        png::MAX_OUTPUT_BYTES,
        64 * 1024,
    )?
    .emit(as_json)
}
