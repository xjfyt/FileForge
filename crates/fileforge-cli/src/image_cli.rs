use clap::{Args, Subcommand, ValueEnum};
use fileforge_core::{
    image_processing as png, image_target_size as target_size, jpeg_processing as jpeg,
    webp_processing as webp, Policy,
};
use serde_json::json;
use std::{io, path::PathBuf, time::Instant};

#[derive(Clone, Copy, ValueEnum)]
pub(super) enum Format {
    Png,
    Jpeg,
    Webp,
}
impl Format {
    fn core(self) -> jpeg::Format {
        match self {
            Self::Png => jpeg::Format::Png,
            Self::Jpeg => jpeg::Format::Jpeg,
            Self::Webp => jpeg::Format::Webp,
        }
    }
}
#[derive(Clone, Copy, ValueEnum)]
pub(super) enum Sampling {
    S444,
    S420,
}
fn crop_rectangle(s: &str) -> Result<[u32; 4], String> {
    let values = s
        .split(',')
        .map(str::parse::<u32>)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "Expected x,y,width,height as unsigned integers")?;
    let values: [u32; 4] = values.try_into().map_err(|_| "Expected x,y,width,height")?;
    if values[2] == 0 || values[3] == 0 {
        return Err("Crop width and height must be positive".into());
    }
    Ok(values)
}
fn background(s: &str) -> Result<[u8; 3], String> {
    if s.len() != 6 || !s.is_ascii() {
        return Err("Expected six hexadecimal RGB digits, e.g. ffffff".into());
    }
    let mut rgb = [0; 3];
    for (i, c) in rgb.iter_mut().enumerate() {
        *c = u8::from_str_radix(&s[2 * i..2 * i + 2], 16)
            .map_err(|_| "Expected six hexadecimal RGB digits")?;
    }
    Ok(rgb)
}
#[derive(Args)]
pub(super) struct Input {
    input: PathBuf,
    /// Required source format. PNG-only supports grayscale/palette/RGB/RGBA; transcode defaults to metadata-free RGB/RGBA8 (see --png-common).
    #[arg(long, value_enum)]
    format: Format,
}
#[derive(Args)]
pub(super) struct Output {
    /// Existing trusted output directory; never overwrites. Platform restrictions apply.
    #[arg(long)]
    output_root: PathBuf,
    /// Single leaf filename matching the target format. Binary output is never written to stdout.
    #[arg(long)]
    output: PathBuf,
}
#[derive(Subcommand)]
pub(super) enum Command {
    /// Explicit PNG/JPEG/WebP transcoding. WebP defaults to pure-Rust lossless; native modes require native-webp.
    Transcode {
        #[command(flatten)]
        input: Input,
        #[command(flatten)]
        output: Output,
        #[arg(long, value_enum)]
        to: Format,
        /// Opt in for common PNG input: expand grayscale/palette, REMOVE text and physical density/aspect.
        /// Requires sRGB-tagged or untagged color; rejects ICC/gamma-only. WebP output assumes sRGB.
        #[arg(long)]
        png_common: bool,
        /// Crop x,y,width,height in EXIF-oriented visual coordinates, BEFORE rotate/flip/resize.
        #[arg(long, value_parser=crop_rectangle)]
        crop: Option<[u32; 4]>,
        /// Clockwise quarter turns AFTER crop, BEFORE flip and resize.
        #[arg(long, value_parser=["90", "180", "270"])]
        rotate: Option<String>,
        /// Flip AFTER crop and rotation, BEFORE resize; preserves alpha and hidden RGB.
        #[arg(long, value_parser=["horizontal", "vertical"])]
        flip: Option<String>,
        /// Optional aspect-preserving fit after ICC conversion/EXIF orientation. Never upscales.
        #[arg(long, requires="max_height", value_parser=clap::value_parser!(u32).range(1..))]
        max_width: Option<u32>,
        /// Resize output limited to 4,194,304 pixels and 4096 per side; source budgets unchanged.
        #[arg(long, requires="max_width", value_parser=clap::value_parser!(u32).range(1..))]
        max_height: Option<u32>,
        /// Resampling changes samples, even with a lossless target encoder.
        #[arg(long, requires="max_width", value_parser=["lanczos3", "nearest"])]
        resize_algorithm: Option<String>,
        /// Explicit native WebP mode (requires native-webp build).
        #[arg(long, value_parser=["lossless", "lossy"])]
        webp_mode: Option<String>,
        /// Native WebP quality 0..100: lossy visual target, lossless compression search.
        #[arg(long, requires="webp_mode", value_parser=clap::value_parser!(u8).range(0..=100))]
        webp_quality: Option<u8>,
        /// Native WebP method 0..6: computation/size tradeoff, not quality.
        #[arg(long, requires="webp_mode", value_parser=clap::value_parser!(u8).range(0..=6))]
        webp_effort: Option<u8>,
        /// Optional complete-file byte target for JPEG/native lossy WebP. No implicit resize.
        /// Existing metadata removal/ICC/orientation and explicit background policies still apply.
        #[arg(long, requires="min_quality", conflicts_with_all=["max_width", "max_height", "resize_algorithm", "png_common", "crop", "rotate", "flip"], value_parser=clap::value_parser!(u64).range(1..))]
        target_bytes: Option<u64>,
        /// Lowest encoder quality to sample; not a perceptual guarantee. Ceiling is --quality/--webp-quality.
        #[arg(long, requires="target_bytes", value_parser=clap::value_parser!(u8).range(0..=100))]
        min_quality: Option<u8>,
        /// Target mode only: at most 8 distinct samples (default 8); 1 tests only the ceiling.
        #[arg(long, requires="target_bytes", value_parser=clap::value_parser!(u8).range(1..=8))]
        max_attempts: Option<u8>,
        /// Target mode only: soft elapsed-time budget, default 5000 ms. NOT CPU or a hard timeout.
        /// Checked between calls; one decode/encode/verification can exceed it and still return a fit.
        #[arg(long, requires="target_bytes", value_parser=clap::value_parser!(u64).range(1..=60000))]
        soft_timeout_ms: Option<u64>,
        /// Required for JPEG output; never inferred from the source.
        #[arg(long, value_parser=clap::value_parser!(u8).range(1..=100))]
        quality: Option<u8>,
        /// JPEG-only: s444 retains chroma resolution; s420 trades resolution for size.
        #[arg(long, value_enum)]
        sampling: Option<Sampling>,
        /// Six hex RGB digits; required for RGBA -> JPEG, blended in stored sample space.
        #[arg(long, value_parser=background)]
        background: Option<[u8; 3]>,
    },
    /// Decode and report stored dimensions/channels; no output file or reencoding.
    Info {
        #[command(flatten)]
        input: Input,
    },
    /// Exact expanded PNG pixels; grayscale/palette may become RGB/RGBA. Not guaranteed smaller or privacy scrubbed.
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
    /// PNG-only aspect-preserving fit inside a box; no crop/pad, no upscale by default.
    Resize {
        #[command(flatten)]
        input: Input,
        #[command(flatten)]
        output: Output,
        #[arg(long, value_parser=clap::value_parser!(u32).range(1..))]
        max_width: u32,
        #[arg(long, value_parser=clap::value_parser!(u32).range(1..))]
        max_height: u32,
        /// Explicit opt-in; output still obeys PNG dimension and pixel budgets.
        #[arg(long)]
        allow_upscale: bool,
        /// Lanczos3: assume sRGB, linear-light premultiplied alpha. Nearest: fast, can alias.
        #[arg(long, default_value="lanczos3", value_parser=["lanczos3", "nearest"])]
        algorithm: String,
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
        Command::Transcode {
            input,
            output,
            to,
            png_common,
            crop,
            rotate,
            flip,
            max_width,
            max_height,
            resize_algorithm,
            webp_mode,
            webp_quality,
            webp_effort,
            quality,
            sampling,
            background,
            target_bytes,
            min_quality,
            max_attempts,
            soft_timeout_ms,
        } => {
            let ext = output
                .output
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("");
            let valid = match to {
                Format::Png => ext.eq_ignore_ascii_case("png"),
                Format::Webp => ext.eq_ignore_ascii_case("webp"),
                Format::Jpeg => ext.eq_ignore_ascii_case("jpg") || ext.eq_ignore_ascii_case("jpeg"),
            };
            if !valid {
                return error(
                    fileforge_core::Error {
                        code: "invalid_arguments",
                        message: "Output extension must match target format".into(),
                        exit_code: 2,
                    },
                    as_json,
                );
            }
            let options = jpeg::Options {
                webp: webp_mode.map(|m| webp::EncodeOptions {
                    lossy: m == "lossy",
                    quality: webp_quality.unwrap_or(75),
                    effort: webp_effort.unwrap_or(4),
                }),
                source: input.format.core(),
                target: to.core(),
                quality,
                sampling: sampling.map(|s| match s {
                    Sampling::S444 => jpeg::Sampling::S444,
                    Sampling::S420 => jpeg::Sampling::S420,
                }),
                background,
            };
            let start = Instant::now();
            let resize =
                max_width
                    .zip(max_height)
                    .map(|(max_width, max_height)| jpeg::ResizeOptions {
                        max_width,
                        max_height,
                        algorithm: if resize_algorithm.as_deref() == Some("nearest") {
                            png::ResizeAlgorithm::Nearest
                        } else {
                            png::ResizeAlgorithm::Lanczos3
                        },
                    });
            let (result, target_report) = if let Some(target_bytes) = target_bytes {
                match target_size::transcode_to_size(
                    policy,
                    &input.input,
                    options,
                    target_size::Options {
                        target_bytes,
                        min_quality: min_quality.expect("clap requires min_quality"),
                        max_attempts: max_attempts.unwrap_or(8),
                        soft_timeout_ms: soft_timeout_ms.unwrap_or(5000),
                    },
                ) {
                    Ok(outcome) => {
                        let result = outcome.output.ok_or_else(|| fileforge_core::Error {
                            code: if outcome.search.stop_reason == "soft_timeout" { "target_size_soft_timeout" } else { "target_size_not_reached" },
                            message: format!("No tested candidate met {} bytes; smallest tested: {}; stop: {}. No output produced. Untested qualities may differ; this does not prove the target impossible.", target_bytes, outcome.search.smallest_tested_bytes.map(|bytes| format!("{bytes} bytes")).unwrap_or_else(|| "none".into()), outcome.search.stop_reason),
                            exit_code: 1,
                        });
                        (result, Some(outcome.search))
                    }
                    Err(e) => (Err(e), None),
                }
            } else {
                (
                    if crop.is_some() || rotate.is_some() || flip.is_some() {
                        jpeg::transcode_geometry(
                            policy,
                            &input.input,
                            options,
                            resize,
                            png_common,
                            jpeg::GeometryOptions {
                                crop,
                                rotate: rotate
                                    .as_deref()
                                    .map(|v| v.parse().expect("clap rotation")),
                                flip: flip.as_deref().map(|v| {
                                    if v == "horizontal" {
                                        jpeg::Flip::Horizontal
                                    } else {
                                        jpeg::Flip::Vertical
                                    }
                                }),
                            },
                        )
                    } else if png_common {
                        jpeg::transcode_png_common(policy, &input.input, options, resize)
                    } else if let Some(resize) = resize {
                        jpeg::transcode_resized(policy, &input.input, options, resize)
                    } else {
                        jpeg::transcode(policy, &input.input, options)
                    },
                    None,
                )
            };
            let mut report = jpeg::processing_report(&input.input, &result);
            report.duration_ms = start.elapsed().as_millis();
            let mut metadata =
                json!({"operation":"transcode","image":result.as_ref().ok().map(|p|&p.metadata)});
            if let Some(search) = target_report {
                report.warnings.push(fileforge_core::Diagnostic {
                    code: "target_size_limits".into(),
                    message: target_size::WARNING.into(),
                });
                metadata["target_size"] = json!(search);
            }
            return super::file_output::bytes_to_file(
                report,
                result.as_ref().ok().map(|p| p.bytes.as_slice()),
                metadata,
                &output.output_root,
                &output.output,
                png::MAX_OUTPUT_BYTES,
                64 * 1024,
            )?
            .emit(as_json);
        }
        Command::Info { input } if matches!(input.format, Format::Webp) => {
            return match webp::info_webp(policy, &input.input) {
                Ok(info) => {
                    let value = json!({"schema_version":fileforge_core::SCHEMA_VERSION,"status":"success","exit_code":0,"image":info,"outputs":[]});
                    super::emit(
                        &value,
                        as_json,
                        &format!(
                            "WebP {}x{}, {} channels; source lossy: {}; decoded, not sanitized",
                            info.width, info.height, info.channels, info.source_lossy
                        ),
                    )?;
                    Ok(0)
                }
                Err(e) => error(e, as_json),
            }
        }
        Command::Info { input } if matches!(input.format, Format::Jpeg) => {
            return match jpeg::info_jpeg(policy, &input.input) {
                Ok(info) => {
                    let value = json!({"schema_version":fileforge_core::SCHEMA_VERSION,"status":"success","exit_code":0,"image":info,"outputs":[],"warning":"Bounded baseline/progressive JPEG subset; EXIF orientation reported and applied on transcode; EXIF/comments removed on transcode; Bounded RGB matrix/TRC ICC converted to sRGB on transcode (JPEG embeds destination ICC; PNG/WebP remain untagged); complex ICC/Adobe/unknown APP metadata rejected; no sanitization or hard process-memory/time bound."});
                    super::emit(
                        &value,
                        as_json,
                        &format!(
                            "JPEG {}x{}, decoded RGB channels: {}; {} input bytes; not sanitized",
                            info.width, info.height, info.channels, info.input_bytes
                        ),
                    )?;
                    Ok(0)
                }
                Err(e) => error(e, as_json),
            }
        }
        Command::Info { input } => {
            return match png::info_png(policy, &input.input) {
                Ok(info) => {
                    let value = json!({"schema_version":fileforge_core::SCHEMA_VERSION,"status":"success","exit_code":0,"image":info,"outputs":[],"warning":"PNG tEXt metadata is retained by processing and may contain private information. Stored pixel information only; not privacy scrubbing, color management or a security scan. No hard process-memory or time bound."});
                    super::emit(
                        &value,
                        as_json,
                        &format!(
                            "PNG {}x{}, {} stored channels, {}-bit; {} decoded channels; {} input bytes; decoded, not sanitized. PNG tEXt metadata is retained by processing and may contain private information.",
                            info.width, info.height, info.channels, info.bit_depth, info.decoded_channels, info.input_bytes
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
        Command::Resize {
            input,
            output,
            max_width,
            max_height,
            allow_upscale,
            algorithm,
        } => (
            input,
            output,
            png::Operation::Resize {
                algorithm: if algorithm == "nearest" {
                    png::ResizeAlgorithm::Nearest
                } else {
                    png::ResizeAlgorithm::Lanczos3
                },
                max_width,
                max_height,
                allow_upscale,
            },
            "resize",
        ),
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
    if !matches!(input.format, Format::Png) {
        let (code, message) = match input.format {
            Format::Jpeg => ("unsupported_jpeg_operation", "JPEG supports info and transcode only; use transcode --to jpeg with explicit quality and sampling for lossy recompression"),
            Format::Webp => ("unsupported_webp_operation", "WebP supports info and transcode only; --to webp defaults to lossless encoding, not optimization; native modes require explicit --webp-mode. Resize/rotate/crop/reencode/optimize remain PNG-only"),
            Format::Png => unreachable!(),
        };
        return error(
            fileforge_core::Error {
                code,
                message: message.into(),
                exit_code: 3,
            },
            as_json,
        );
    }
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
