//! CLI adapter for the experimental, fail-closed output publisher.
//! Every possible completion report is bounded and serialized before publication.
use fileforge_core::output::{OutputRoot, PublishError};
use fileforge_core::Report;
use serde_json::{json, Value};
use std::io::{self, Write};
use std::path::Path;

#[derive(Clone, Copy, Debug)]
enum Outcome {
    ConversionFailed,
    Published,
    PublishedNotDurable,
    PublicationUnknown,
    Collision,
    InvalidTarget,
    Unsupported,
    IoError,
}
impl Outcome {
    const ALL: [Self; 8] = [
        Self::ConversionFailed,
        Self::Published,
        Self::PublishedNotDurable,
        Self::PublicationUnknown,
        Self::Collision,
        Self::InvalidTarget,
        Self::Unsupported,
        Self::IoError,
    ];
    fn published(self) -> bool {
        matches!(self, Self::Published | Self::PublishedNotDurable)
    }
    fn diagnostic(self) -> Option<(&'static str, &'static str, u8)> {
        match self {
            Self::ConversionFailed | Self::Published => None,
            Self::PublishedNotDurable => Some(("output_published_not_durable", "The complete output was published, but directory durability could not be confirmed. Durability is unconfirmed; do not blindly retry or delete the destination.", 1)),
            Self::PublicationUnknown => Some(("output_publication_unknown", "Publication outcome is unknown; the complete destination may exist. Reconcile the destination before any further action. Do not retry or delete the destination based on this result.", 1)),
            Self::Collision => Some(("output_exists", "The destination already exists. It was not overwritten; no new output was published.", 1)),
            Self::InvalidTarget => Some(("invalid_output_path", "Output requires an existing root without parent traversal and a single normal leaf name without separators or NUL. No output was published.", 2)),
            Self::Unsupported => Some(("output_unsupported", unsupported_message(), 3)),
            Self::IoError => Some(("output_io_error", "Opening, writing, syncing or linking the experimental output failed. No output was published by this operation. Check root/leaf paths, permissions, filesystem and kernel support.", 1)),
        }
    }
}
// Keep the advice platform-specific and bounded before any publication attempt.
// This is guidance, not a claim that every Unsupported error means overlayfs:
// allowed Linux filesystems still require the kernel's secure publication APIs.
fn unsupported_message() -> &'static str {
    #[cfg(target_os = "linux")]
    {
        "Experimental output publication is unavailable on this Linux filesystem or kernel. Linux output requires an ext-family, XFS, Btrfs or tmpfs directory with secure atomic publication support; overlayfs, FUSE and network filesystems are deliberately unsupported. Choose an existing output directory on a supported filesystem; tmpfs is temporary, not persistent storage. No fallback or output was created."
    }
    #[cfg(not(target_os = "linux"))]
    {
        "Experimental output publication is unavailable on this platform or filesystem. No fallback or output was created."
    }
}

fn classify(result: Result<(), PublishError>) -> Outcome {
    match result {
        Ok(()) => Outcome::Published,
        Err(PublishError::PublishedNotDurable(_)) => Outcome::PublishedNotDurable,
        Err(PublishError::PublicationUnknown(_)) => Outcome::PublicationUnknown,
        Err(PublishError::NotPublished(e)) => match e.kind() {
            io::ErrorKind::AlreadyExists => Outcome::Collision,
            io::ErrorKind::InvalidInput => Outcome::InvalidTarget,
            io::ErrorKind::Unsupported => Outcome::Unsupported,
            _ => Outcome::IoError,
        },
    }
}

pub(super) struct Completion {
    encoded: Vec<u8>,
    summary: String,
    exit_code: u8,
    published: bool,
    publication_unknown: bool,
}
impl Completion {
    pub(super) fn emit(self, as_json: bool) -> io::Result<u8> {
        self.emit_to(as_json, &mut io::stdout().lock())
    }
    fn emit_to(self, as_json: bool, output: &mut dyn Write) -> io::Result<u8> {
        let result = if as_json {
            output.write_all(&self.encoded)
        } else {
            writeln!(output, "{}", self.summary)
        };
        let result = result.and_then(|()| output.flush());
        if let Err(error) = result {
            if self.publication_unknown {
                return Err(io::Error::other(format!(
                    "Publication outcome remains unknown, and the completion report could not be written ({error}). Do not retry or delete the destination; reconcile it first. {}", self.summary
                )));
            }
            if self.published {
                return Err(io::Error::other(format!(
                    "Output was published, but the completion report could not be written ({error}). Do not blindly retry; inspect the destination. {}", self.summary
                )));
            }
            return Err(error);
        }
        Ok(self.exit_code)
    }
}

// Human-only image detail. Read fixed numeric fields and known encoding labels;
// never copy private source metadata or alter the serialized receipt/state.
fn image_summary(value: &Value, published_bytes: usize) -> Option<String> {
    if value["engine"] == "fileforge-image-measurement" {
        let measurement = &value["conversion"]["measurement"];
        if value["conversion"]["operation"] == "measure_crop" {
            return Some(format!(
                "Measured crop is {}x{} pixels at {}x scale. Clipped to image bounds: {}.",
                measurement["width"].as_u64()?,
                measurement["height"].as_u64()?,
                measurement["scale"].as_u64()?,
                measurement["clamped"].as_bool()?
            ));
        }
        return Some(format!(
            "Pixel difference: {:.2}%; rebuilt image resampled: {}; returned regions: {}.",
            measurement["overall_difference_pct"].as_f64()?,
            measurement["scaled"].as_bool()?,
            measurement["worst_regions"].as_array()?.len()
        ));
    }
    let image = &value["conversion"]["image"];
    let (width, height, encoding) = match value["engine"].as_str()? {
        "fileforge-image-transcode" => (
            image["width"].as_u64()?,
            image["height"].as_u64()?,
            match image["output_encoding"].as_str()? {
                "lossless_png" => "lossless PNG",
                "lossless_webp" => "lossless WebP",
                "lossy_jpeg" => "lossy JPEG",
                "lossy_webp" => "lossy WebP",
                _ => return None,
            },
        ),
        "fileforge-png-processing" => (
            image["output_width"].as_u64()?,
            image["output_height"].as_u64()?,
            "lossless PNG",
        ),
        _ => return None,
    };
    let input = image["input_bytes"].as_u64()?;
    let output = image["output_bytes"].as_u64()?;
    if width == 0 || height == 0 || input == 0 || output != published_bytes as u64 {
        return None;
    }
    let change = if input == output {
        "unchanged size".into()
    } else {
        let delta = input.abs_diff(output);
        // Integer tenths of a percent, rounded; no overflow for u64 byte counts.
        let tenths = (u128::from(delta) * 1000 + u128::from(input) / 2) / u128::from(input);
        format!(
            "{delta} bytes {}, {}.{}% {}",
            if output > input { "larger" } else { "smaller" },
            tenths / 10,
            tenths % 10,
            if output > input {
                "increase"
            } else {
                "reduction"
            }
        )
    };
    let mut summary = format!(
        "Image: {width}x{height} pixels; {encoding}. Size: {input} -> {output} bytes ({change})."
    );
    if output > input && encoding.starts_with("lossless") {
        summary.push_str(" Lossless encoding does not guarantee a smaller file.");
    }
    Some(summary)
}

/// Only the publish closure performs filesystem effects. This boundary also lets
/// tests inject publication outcomes without runtime failure-injection switches.
#[allow(clippy::too_many_arguments)]
fn prepare_and_publish<F>(
    report: Report,
    content: Option<&str>,
    metadata: Value,
    root: &Path,
    name: &Path,
    content_limit: usize,
    json_limit: usize,
    publish: F,
) -> io::Result<Completion>
where
    F: FnOnce(&Path, &Path, &[u8]) -> Result<(), PublishError>,
{
    prepare_bytes_and_publish(
        report,
        content.map(str::as_bytes),
        metadata,
        root,
        name,
        content_limit,
        json_limit,
        publish,
    )
}
#[allow(clippy::too_many_arguments)]
fn prepare_bytes_and_publish<F>(
    mut report: Report,
    content: Option<&[u8]>,
    metadata: Value,
    root: &Path,
    name: &Path,
    content_limit: usize,
    json_limit: usize,
    publish: F,
) -> io::Result<Completion>
where
    F: FnOnce(&Path, &Path, &[u8]) -> Result<(), PublishError>,
{
    if report.exit_code == 0 && content.is_none() {
        report.status = "failed";
        report.exit_code = 1;
        report.diagnostics.push(fileforge_core::Diagnostic {
            code: "missing_conversion_output".into(),
            message: "Conversion returned no content; no output published".into(),
        });
    }
    let conversion_ok = report.exit_code == 0 && content.is_some();
    if content.is_some_and(|s| s.len() > content_limit) {
        report.status = "failed";
        report.exit_code = 4;
        report.diagnostics.push(fileforge_core::Diagnostic {
            code: "security_rejected".into(),
            message: "Conversion exceeds output byte budget; no output published".into(),
        });
    }
    let conversion_ok = conversion_ok && report.exit_code == 0;
    // Reuse Report's native-path serialization, including non-Unicode paths.
    report.outputs = vec![root.join(name)];
    let destinations = serde_json::to_value(&report).map_err(io::Error::other)?["outputs"].clone();
    report.outputs.clear();
    let mut base = serde_json::to_value(&report).map_err(io::Error::other)?;
    base["conversion"] = metadata;
    let bytes = content.map_or(0, <[u8]>::len);
    // Small fixed-size digest only; borrow the same bytes passed to publish.
    let digest = content
        .filter(|_| conversion_ok)
        .map(fileforge_core::sha256_bytes);
    let mut completions = Vec::new();
    for outcome in Outcome::ALL {
        let mut value = base.clone();
        let published = outcome.published();
        let unknown = matches!(outcome, Outcome::PublicationUnknown);
        let synced = matches!(outcome, Outcome::Published);
        let state = if unknown {
            "publication_unknown"
        } else if synced {
            "published"
        } else if published {
            "published_not_durable"
        } else {
            "not_published"
        };
        value["publication"] = json!({
            "experimental": true,
            "backend": if cfg!(windows) { "windows_ntfs_atomic_no_replace" } else if cfg!(target_os = "macos") { "macos_apfs_atomic_no_replace" } else { "linux_atomic_no_replace" },
            "state": state,
            "published": if unknown { None } else { Some(published) },
            "requested_destination": destinations[0],
            "file_sync_completed": if published { Some(true) } else { None },
            "directory_sync_completed": if published { Some(synced) } else { None },
            "durability": if synced { "sync_completed_not_a_persistence_guarantee" } else if published { "unconfirmed" } else if unknown { "unknown" } else { "not_applicable" },
            "bytes_published": if unknown { None } else { Some(if published { bytes } else { 0 }) },
            "overwrite": false,
            "destination_identity": "opened_directory_handle_not_current_pathname"
        });
        if published {
            value["publication"]["sha256"] = json!(digest);
        }
        value["outputs"] = if published {
            destinations.clone()
        } else {
            json!([])
        };
        if let Some((code, message, exit_code)) = outcome.diagnostic() {
            value["status"] = json!("failed");
            value["exit_code"] = json!(exit_code);
            value["diagnostics"]
                .as_array_mut()
                .expect("Report diagnostics array")
                .push(json!({"code":code,"message":message}));
        }
        let bytes_summary = if unknown {
            "unknown".into()
        } else {
            (if published { bytes } else { 0 }).to_string()
        };
        let mut summary = format!("Output: {state}. Bytes published: {bytes_summary}. Experimental atomic no-replace publication. Sync success does not guarantee persistence on volatile storage.");
        if published && conversion_ok {
            if let Some(image) = image_summary(&value, bytes) {
                summary.push('\n');
                summary.push_str(&image);
            }
        }
        summary.push_str(&format!(
            "\nRequested destination (path may have changed): {}",
            destinations[0]
        ));
        if published {
            if let Some(digest) = &digest {
                summary.push_str(&format!("\nOutput SHA-256: {digest}"));
            }
        }
        for field in ["warnings", "losses", "diagnostics"] {
            for diagnostic in value[field].as_array().expect("Report diagnostic array") {
                summary.push_str(&format!(
                    "\n{}: {}",
                    diagnostic["code"].as_str().unwrap_or("diagnostic"),
                    diagnostic["message"].as_str().unwrap_or("")
                ));
            }
        }
        let Some(encoded) = crate::bounded_json(&value, json_limit) else {
            // A metadata-budget error precedes opening the output root, including
            // in text mode. The error report itself is small and has no content.
            let mut error = crate::error_value(
                "security_rejected",
                "File completion metadata exceeds JSON budget; no output published",
                4,
            );
            error["publication"] = json!({"experimental":true,"state":"not_published","published":false,"bytes_published":0});
            let mut encoded = serde_json::to_vec(&error).map_err(io::Error::other)?;
            encoded.push(b'\n');
            return Ok(Completion {
                encoded,
                summary: "security_rejected: file completion metadata exceeds budget; no output published".into(),
                exit_code: 4,
                published: false,
                publication_unknown: false,
            });
        };
        completions.push(Completion {
            encoded,
            summary,
            exit_code: value["exit_code"].as_u64().unwrap_or(1) as u8,
            published,
            publication_unknown: unknown,
        });
    }
    let outcome = if conversion_ok {
        classify(publish(root, name, content.expect("checked conversion")))
    } else {
        Outcome::ConversionFailed
    };
    Ok(completions.swap_remove(outcome as usize))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn convert_to_file(
    report: Report,
    content: Option<&str>,
    metadata: Value,
    root: &Path,
    name: &Path,
    content_limit: usize,
    json_limit: usize,
) -> io::Result<Completion> {
    prepare_and_publish(
        report,
        content,
        metadata,
        root,
        name,
        content_limit,
        json_limit,
        |root, name, bytes| {
            let output = OutputRoot::open(root).map_err(PublishError::NotPublished)?;
            output.publish(name, |writer| writer.write_all(bytes))
        },
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn bytes_to_file(
    report: Report,
    content: Option<&[u8]>,
    metadata: Value,
    root: &Path,
    name: &Path,
    content_limit: usize,
    json_limit: usize,
) -> io::Result<Completion> {
    prepare_bytes_and_publish(
        report,
        content,
        metadata,
        root,
        name,
        content_limit,
        json_limit,
        |root, name, bytes| {
            let output = OutputRoot::open(root).map_err(PublishError::NotPublished)?;
            output.publish(name, |writer| writer.write_all(bytes))
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn report() -> Report {
        // Trusted test fixtures only. Obtain the existing complete report schema.
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("input"), "a,b").unwrap();
        let policy = fileforge_core::Policy::new(dir.path(), 1024).unwrap();
        fileforge_core::html::convert(
            &policy,
            Path::new("input"),
            fileforge_core::delimited::Delimiter::Csv,
        )
        .0
    }
    #[test]
    fn image_summary_uses_final_dimensions_and_is_read_only() {
        let value = json!({"engine":"fileforge-image-transcode", "conversion":{"image":{
            "width":240,"height":320,"input_bytes":100,"output_bytes":150,
            "output_encoding":"lossless_webp", "geometry":{"output_width":480,"output_height":640}
        }}});
        let before = serde_json::to_vec(&value).unwrap();
        let summary = image_summary(&value, 150).unwrap();
        assert!(summary.contains("240x320 pixels; lossless WebP"));
        assert!(summary.contains("100 -> 150 bytes (50 bytes larger, 50.0% increase)"));
        assert!(summary.contains("does not guarantee a smaller file"));
        assert!(!summary.contains("480x640"));
        assert_eq!(serde_json::to_vec(&value).unwrap(), before);
        assert!(image_summary(&value, 149).is_none());
        let mut png = json!({"engine":"fileforge-png-processing", "conversion":{"image":{
            "output_width":2,"output_height":3,"input_bytes":150,"output_bytes":100
        }}});
        assert!(image_summary(&png, 100)
            .unwrap()
            .contains("50 bytes smaller, 33.3% reduction"));
        png["conversion"]["image"]["input_bytes"] = json!(100);
        assert!(image_summary(&png, 100).unwrap().contains("unchanged size"));
        png["conversion"]["image"]["input_bytes"] = json!(0);
        assert!(image_summary(&png, 100).is_none());
        assert!(image_summary(&Value::Null, 0).is_none());
    }
    #[test]
    fn image_summary_never_claims_failed_or_unknown_publication() {
        for outcome in [
            Outcome::Published,
            Outcome::PublishedNotDurable,
            Outcome::PublicationUnknown,
            Outcome::Collision,
            Outcome::ConversionFailed,
        ] {
            let mut report = report();
            report.engine = "fileforge-image-transcode";
            if matches!(outcome, Outcome::ConversionFailed) {
                report.exit_code = 2;
                report.status = "failed";
            }
            let metadata = json!({"image":{"width":2,"height":3,"input_bytes":6,"output_bytes":3,"output_encoding":"lossless_png"}});
            let completion = prepare_bytes_and_publish(
                report,
                Some(b"abc"),
                metadata,
                Path::new("root"),
                Path::new("out.png"),
                100,
                100_000,
                |_, _, _| match outcome {
                    Outcome::Published => Ok(()),
                    Outcome::PublishedNotDurable => Err(PublishError::PublishedNotDurable(
                        io::Error::other("injected"),
                    )),
                    Outcome::PublicationUnknown => Err(PublishError::PublicationUnknown(
                        io::Error::other("injected"),
                    )),
                    Outcome::Collision => Err(PublishError::NotPublished(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        "injected",
                    ))),
                    _ => panic!("conversion failure must not publish"),
                },
            )
            .unwrap();
            assert_eq!(
                completion.summary.contains("Image: 2x3"),
                outcome.published()
            );
            let value: Value = serde_json::from_slice(&completion.encoded).unwrap();
            assert_eq!(
                value["publication"]["bytes_published"],
                if matches!(outcome, Outcome::PublicationUnknown) {
                    Value::Null
                } else {
                    json!(if outcome.published() { 3 } else { 0 })
                }
            );
            assert_eq!(
                completion.exit_code,
                if matches!(outcome, Outcome::Published) {
                    0
                } else if matches!(outcome, Outcome::ConversionFailed) {
                    2
                } else {
                    1
                }
            );
        }
    }
    #[test]
    fn publication_states_are_truthful_and_content_is_absent() {
        for (result, published, state, code) in [
            (Ok(()), true, "published", 0),
            (
                Err(PublishError::NotPublished(io::Error::other("injected"))),
                false,
                "not_published",
                1,
            ),
            (
                Err(PublishError::PublishedNotDurable(io::Error::other(
                    "injected",
                ))),
                true,
                "published_not_durable",
                1,
            ),
        ] {
            let completion = prepare_and_publish(
                report(),
                Some("PRIVATE_CONTENT"),
                json!({"format":"html"}),
                Path::new("root"),
                Path::new("out"),
                100,
                100_000,
                |_, _, _| result,
            )
            .unwrap();
            let value: Value = serde_json::from_slice(&completion.encoded).unwrap();
            assert_eq!(value["publication"]["published"], published);
            assert_eq!(value["publication"]["state"], state);
            assert_eq!(
                value["outputs"].as_array().unwrap().len(),
                usize::from(published)
            );
            assert_eq!(completion.exit_code, code);
            if published {
                assert_eq!(
                    value["publication"]["sha256"],
                    fileforge_core::sha256_bytes(b"PRIVATE_CONTENT")
                );
                assert!(completion.summary.contains("Output SHA-256:"));
            } else {
                assert!(value["publication"].get("sha256").is_none());
                assert!(!completion.summary.contains("SHA-256"));
            }
            assert!(!String::from_utf8_lossy(&completion.encoded).contains("PRIVATE_CONTENT"));
        }
    }
    #[test]
    fn unknown_publication_never_claims_absence_or_digest() {
        for as_json in [true, false] {
            let completion = prepare_and_publish(
                report(),
                Some("PRIVATE_CONTENT"),
                json!({"format":"html"}),
                Path::new("root"),
                Path::new("out"),
                100,
                100_000,
                |_, _, _| {
                    Err(PublishError::PublicationUnknown(io::Error::other(
                        "injected",
                    )))
                },
            )
            .unwrap();
            let value: Value = serde_json::from_slice(&completion.encoded).unwrap();
            assert_eq!(value["publication"]["state"], "publication_unknown");
            assert!(value["publication"]["published"].is_null());
            assert!(value["publication"]["bytes_published"].is_null());
            assert!(value["publication"]["file_sync_completed"].is_null());
            assert!(value["publication"]["directory_sync_completed"].is_null());
            assert_eq!(value["publication"]["durability"], "unknown");
            assert!(value["publication"].get("sha256").is_none());
            assert_eq!(
                value["publication"]["requested_destination"],
                serde_json::to_value(Path::new("root").join("out")).unwrap()
            );
            assert_eq!(
                value["diagnostics"][0]["code"],
                "output_publication_unknown"
            );
            assert_eq!(completion.exit_code, 1);
            let mut output = Vec::new();
            assert_eq!(completion.emit_to(as_json, &mut output).unwrap(), 1);
            let output = String::from_utf8(output).unwrap();
            assert!(!output.contains("not_published"));
            assert!(!output.contains("No output was published"));
            assert!(!output.contains("PRIVATE_CONTENT"));
            assert!(!output.contains("SHA-256"));
            assert!(output.contains("Do not retry or delete"));
        }
    }
    #[test]
    fn unknown_publication_report_write_failure_preserves_uncertainty() {
        struct Failing;
        impl Write for Failing {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::Error::other("broken pipe"))
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        for as_json in [true, false] {
            let completion = prepare_and_publish(
                report(),
                Some("content"),
                Value::Null,
                Path::new("root"),
                Path::new("out"),
                100,
                100_000,
                |_, _, _| {
                    Err(PublishError::PublicationUnknown(io::Error::other(
                        "injected",
                    )))
                },
            )
            .unwrap();
            let message = completion
                .emit_to(as_json, &mut Failing)
                .unwrap_err()
                .to_string();
            assert!(message.contains("outcome remains unknown"));
            assert!(message.contains("Do not retry or delete"));
            assert!(!message.contains("No output was published"));
        }
    }
    #[test]
    fn partial_and_flush_report_errors_retain_publication_state() {
        struct Failing {
            partial: bool,
            written: usize,
        }
        impl Write for Failing {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                if self.partial && self.written > 0 {
                    return Err(io::Error::other("partial write failed"));
                }
                let n = if self.partial {
                    bytes.len().min(1)
                } else {
                    bytes.len()
                };
                self.written += n;
                Ok(n)
            }
            fn flush(&mut self) -> io::Result<()> {
                Err(io::Error::other("flush failed"))
            }
        }
        for as_json in [true, false] {
            for partial in [true, false] {
                for unknown in [true, false] {
                    let completion = prepare_and_publish(
                        report(),
                        Some("content"),
                        Value::Null,
                        Path::new("root"),
                        Path::new("out"),
                        100,
                        100_000,
                        |_, _, _| {
                            if unknown {
                                Err(PublishError::PublicationUnknown(io::Error::other(
                                    "injected",
                                )))
                            } else {
                                Ok(())
                            }
                        },
                    )
                    .unwrap();
                    let mut output = Failing {
                        partial,
                        written: 0,
                    };
                    let message = completion
                        .emit_to(as_json, &mut output)
                        .unwrap_err()
                        .to_string();
                    assert!(output.written > 0);
                    assert!(message.contains(if partial {
                        "partial write failed"
                    } else {
                        "flush failed"
                    }));
                    assert!(message.contains(if unknown {
                        "outcome remains unknown"
                    } else {
                        "Output was published"
                    }));
                    assert!(message.contains(if unknown {
                        "Do not retry or delete"
                    } else {
                        "Do not blindly retry"
                    }));
                    assert!(!message.contains("No output was published"));
                }
            }
        }
    }
    #[test]
    fn unsupported_output_advice_preserves_status_in_json_and_text() {
        for as_json in [true, false] {
            let completion = prepare_and_publish(
                report(),
                Some("content"),
                Value::Null,
                Path::new("root"),
                Path::new("out"),
                100,
                100_000,
                |_, _, _| {
                    Err(PublishError::NotPublished(io::Error::new(
                        io::ErrorKind::Unsupported,
                        "untrusted detail must not enter the diagnostic",
                    )))
                },
            )
            .unwrap();
            let value: Value = serde_json::from_slice(&completion.encoded).unwrap();
            assert_eq!(value["publication"]["state"], "not_published");
            assert_eq!(value["publication"]["published"], false);
            assert_eq!(value["publication"]["bytes_published"], 0);
            assert_eq!(value["outputs"], json!([]));
            assert_eq!(value["diagnostics"][0]["code"], "output_unsupported");
            assert_eq!(value["diagnostics"][0]["message"], unsupported_message());
            let mut emitted = Vec::new();
            assert_eq!(completion.emit_to(as_json, &mut emitted).unwrap(), 3);
            let emitted = String::from_utf8(emitted).unwrap();
            assert!(emitted.contains("No fallback or output was created."));
            assert!(!emitted.contains("untrusted detail"));
            #[cfg(target_os = "linux")]
            {
                assert!(emitted.contains("overlayfs, FUSE and network filesystems"));
                assert!(emitted.contains("ext-family, XFS, Btrfs or tmpfs"));
                assert!(emitted.contains("tmpfs is temporary, not persistent storage"));
            }
            #[cfg(not(target_os = "linux"))]
            {
                assert!(!emitted.contains("Linux"));
                assert!(!emitted.contains("overlayfs"));
            }
        }
    }
    #[test]
    fn unconfirmed_directory_durability_does_not_claim_sync_failed() {
        let completion = prepare_and_publish(
            report(),
            Some("content"),
            Value::Null,
            Path::new("root"),
            Path::new("out"),
            100,
            100_000,
            |_, _, _| {
                Err(PublishError::PublishedNotDurable(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "directory durability not confirmed",
                )))
            },
        )
        .unwrap();
        let value: Value = serde_json::from_slice(&completion.encoded).unwrap();
        assert_eq!(completion.exit_code, 1);
        assert_eq!(value["publication"]["published"], true);
        assert_eq!(value["publication"]["bytes_published"], 7);
        assert_eq!(
            value["publication"]["sha256"],
            fileforge_core::sha256_bytes(b"content")
        );
        assert_eq!(value["publication"]["file_sync_completed"], true);
        assert_eq!(value["publication"]["directory_sync_completed"], false);
        assert!(completion
            .summary
            .contains("durability could not be confirmed"));
        assert!(!completion.summary.contains("sync failed"));
    }
    #[test]
    fn budgets_and_failed_conversion_never_invoke_publisher() {
        for (content_limit, json_limit) in [(1, 100_000), (100, 1)] {
            let completion = prepare_and_publish(
                report(),
                Some("content"),
                json!({"format":"html"}),
                Path::new("root"),
                Path::new("out"),
                content_limit,
                json_limit,
                |_, _, _| panic!("must not publish"),
            )
            .unwrap();
            assert_eq!(completion.exit_code, 4);
            assert!(!completion.published);
            let value: Value = serde_json::from_slice(&completion.encoded).unwrap();
            assert!(value["publication"].get("sha256").is_none());
        }
        let mut failed = report();
        failed.status = "failed";
        failed.exit_code = 3;
        let completion = prepare_and_publish(
            failed,
            None,
            Value::Null,
            Path::new("root"),
            Path::new("out"),
            100,
            100_000,
            |_, _, _| panic!("must not publish"),
        )
        .unwrap();
        assert_eq!(completion.exit_code, 3);
        assert!(!completion.published);
    }
}
