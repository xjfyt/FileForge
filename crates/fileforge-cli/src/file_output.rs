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
    Collision,
    InvalidTarget,
    Unsupported,
    IoError,
}
impl Outcome {
    const ALL: [Self; 7] = [
        Self::ConversionFailed,
        Self::Published,
        Self::PublishedNotDurable,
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
            Self::PublishedNotDurable => Some(("output_published_not_durable", "The complete output was published, but directory sync failed. Durability is unconfirmed; do not blindly retry or delete the destination.", 1)),
            Self::Collision => Some(("output_exists", "The destination already exists. It was not overwritten; no new output was published.", 1)),
            Self::InvalidTarget => Some(("invalid_output_path", "Output requires an existing root without parent traversal and a single normal leaf name without separators or NUL. No output was published.", 2)),
            Self::Unsupported => Some(("output_unsupported", "Experimental output publication is unavailable on this platform or filesystem. No fallback or output was created.", 3)),
            Self::IoError => Some(("output_io_error", "Opening, writing, syncing or linking the experimental output failed. No output was published by this operation. Check root/leaf paths, permissions, filesystem and kernel support.", 1)),
        }
    }
}
fn classify(result: Result<(), PublishError>) -> Outcome {
    match result {
        Ok(()) => Outcome::Published,
        Err(PublishError::PublishedNotDurable(_)) => Outcome::PublishedNotDurable,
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
}
impl Completion {
    pub(super) fn emit(self, as_json: bool) -> io::Result<u8> {
        let result = if as_json {
            io::stdout().lock().write_all(&self.encoded)
        } else {
            writeln!(io::stdout().lock(), "{}", self.summary)
        };
        if let Err(error) = result {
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

/// Only the publish closure performs filesystem effects. This boundary also lets
/// tests inject publication outcomes without runtime failure-injection switches.
#[allow(clippy::too_many_arguments)]
fn prepare_and_publish<F>(
    mut report: Report,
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
    let bytes = content.map_or(0, str::len);
    // Small fixed-size digest only; borrow the same UTF-8 bytes passed to publish.
    let digest = content
        .filter(|_| conversion_ok)
        .map(|content| fileforge_core::sha256_bytes(content.as_bytes()));
    let mut completions = Vec::new();
    for outcome in Outcome::ALL {
        let mut value = base.clone();
        let published = outcome.published();
        let synced = matches!(outcome, Outcome::Published);
        let state = if synced {
            "published"
        } else if published {
            "published_not_durable"
        } else {
            "not_published"
        };
        value["publication"] = json!({
            "experimental": true,
            "backend": "linux_atomic_no_replace",
            "state": state,
            "published": published,
            "file_sync_completed": if published { Some(true) } else { None },
            "directory_sync_completed": if published { Some(synced) } else { None },
            "durability": if synced { "sync_completed_not_a_persistence_guarantee" } else if published { "unconfirmed" } else { "not_applicable" },
            "bytes_published": if published { bytes } else { 0 },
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
        let mut summary = format!("Output: {state}. Bytes published: {}. Experimental Linux atomic no-replace publication. Sync success does not guarantee persistence on volatile storage.", if published { bytes } else { 0 });
        if published {
            if let Some(digest) = &digest {
                summary.push_str(&format!("\nOutput SHA-256: {digest}"));
            }
        }
        for field in ["warnings", "diagnostics"] {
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
            });
        };
        completions.push(Completion {
            encoded,
            summary,
            exit_code: value["exit_code"].as_u64().unwrap_or(1) as u8,
            published,
        });
    }
    let outcome = if conversion_ok {
        classify(publish(
            root,
            name,
            content.expect("checked conversion").as_bytes(),
        ))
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
