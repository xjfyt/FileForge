//! Finite lossy quality sampling with a cooperative wall-clock budget.
//! No resizing, monotonicity assumption, hard CPU/memory limit, or metadata-policy change.
use crate::{image_processing as png, jpeg_processing as jpeg, Error, Policy};
use serde::Serialize;
use std::{path::Path, time::Instant};

pub const WARNING: &str = "Target size samples at most 8 qualities at fixed dimensions, sampling and effort; selects the highest tested quality that fits, not a global or perceptual optimum. Minimum quality is an encoder parameter, not a perceptual guarantee. Soft elapsed-time budget includes reads and repeated decode/encode/verification, not CPU time; a single call cannot be interrupted and can exceed it. No hard memory or time bound. Existing transcode metadata/ICC/orientation and explicit alpha-background policies still apply; this is not metadata preservation or privacy scrubbing.";

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Options {
    /// Complete encoded file size, including headers/metadata, in bytes.
    pub target_bytes: u64,
    pub min_quality: u8,
    /// 1..=8. One attempt tests only the supplied quality ceiling.
    pub max_attempts: u8,
    /// 1..=60,000 milliseconds. Cooperative wall clock, NOT a CPU limit.
    pub soft_timeout_ms: u64,
}
#[derive(Debug, Serialize)]
pub struct Attempt {
    pub quality: u8,
    pub output_bytes: usize,
}
#[derive(Debug, Serialize)]
pub struct SearchReport {
    pub options: Options,
    pub max_quality: u8,
    pub attempts: Vec<Attempt>,
    pub target_met: bool,
    pub selected_quality: Option<u8>,
    pub smallest_tested_bytes: Option<usize>,
    pub stop_reason: &'static str,
    pub elapsed_ms: u128,
    pub soft_budget_exceeded: bool,
    pub hard_memory_or_time_bound: bool,
    pub warning: &'static str,
}
pub struct Outcome {
    /// None means no candidate met the target; do not publish a fallback file.
    pub output: Option<jpeg::Processed>,
    pub search: SearchReport,
}
fn invalid(message: &str) -> Error {
    Error {
        code: "invalid_target_size_options",
        message: message.into(),
        exit_code: 2,
    }
}
fn validate(options: jpeg::Options, search: Options) -> Result<u8, Error> {
    if search.target_bytes == 0
        || !(1..=8).contains(&search.max_attempts)
        || !(1..=60_000).contains(&search.soft_timeout_ms)
    {
        return Err(invalid(
            "Target bytes must be positive; attempts 1..8; soft timeout 1..60000 ms",
        ));
    }
    let max = match options.target {
        jpeg::Format::Jpeg => {
            if options.webp.is_some() || options.sampling.is_none() {
                return Err(invalid(
                    "JPEG target requires explicit sampling and no WebP options",
                ));
            }
            let quality = options
                .quality
                .ok_or_else(|| invalid("JPEG target requires a quality ceiling"))?;
            if quality == 0 || search.min_quality == 0 {
                return Err(invalid("JPEG quality range is 1..100"));
            }
            quality
        }
        jpeg::Format::Webp => {
            if options.quality.is_some()
                || options.sampling.is_some()
                || options.background.is_some()
            {
                return Err(invalid(
                    "WebP target rejects JPEG quality, sampling and background",
                ));
            }
            let webp = options.webp.ok_or_else(|| {
                invalid("Target size requires explicit native lossy WebP options")
            })?;
            if !webp.lossy {
                return Err(invalid("Target size does not support lossless WebP"));
            }
            crate::webp_processing::validate_options(webp)?;
            webp.quality
        }
        jpeg::Format::Png => {
            return Err(invalid(
                "Target size supports JPEG and native lossy WebP only",
            ))
        }
    };
    if max > 100 || search.min_quality > max {
        return Err(invalid(
            "Minimum quality must not exceed the quality ceiling (at most 100)",
        ));
    }
    Ok(max)
}
fn qualities(min: u8, max: u8, attempts: u8) -> Vec<u8> {
    let n = u16::from(attempts).min(u16::from(max - min) + 1);
    if n == 1 {
        return vec![max];
    }
    (0..n)
        .rev()
        .map(|i| min + (u16::from(max - min) * i / (n - 1)) as u8)
        .collect()
}
// Inject elapsed time and encoding for deterministic tests, including non-monotonic sizes.
fn search<T>(
    options: Options,
    max: u8,
    mut elapsed: impl FnMut() -> u128,
    mut encode: impl FnMut(u8) -> Result<(T, usize), Error>,
) -> Result<(Option<T>, SearchReport), Error> {
    let mut report = SearchReport {
        options,
        max_quality: max,
        attempts: Vec::new(),
        target_met: false,
        selected_quality: None,
        smallest_tested_bytes: None,
        stop_reason: "sample_plan_exhausted",
        elapsed_ms: 0,
        soft_budget_exceeded: false,
        hard_memory_or_time_bound: false,
        warning: WARNING,
    };
    let mut selected = None;
    for quality in qualities(options.min_quality, max, options.max_attempts) {
        if elapsed() >= u128::from(options.soft_timeout_ms) {
            report.stop_reason = "soft_timeout";
            break;
        }
        let (candidate, bytes) = encode(quality)?;
        report.attempts.push(Attempt {
            quality,
            output_bytes: bytes,
        });
        report.smallest_tested_bytes = Some(
            report
                .smallest_tested_bytes
                .map_or(bytes, |old| old.min(bytes)),
        );
        if bytes as u64 <= options.target_bytes {
            // Descending fixed samples: no untested monotonicity inference is needed.
            report.target_met = true;
            report.selected_quality = Some(quality);
            report.stop_reason = "target_met";
            selected = Some(candidate);
            break;
        }
        // Drop the failed candidate before another encode; never accumulate encoded buffers.
        drop(candidate);
    }
    report.elapsed_ms = elapsed();
    report.soft_budget_exceeded = report.elapsed_ms >= u128::from(options.soft_timeout_ms);
    if !report.target_met && report.soft_budget_exceeded {
        report.stop_reason = "soft_timeout";
    }
    Ok((selected, report))
}
/// Existing transcode source admission, metadata losses and explicit alpha compositing apply.
/// Reads the source once, then re-decodes/encodes each trial; never resizes or publishes.
/// A completed fitting candidate is usable even if that call exceeded the soft budget;
/// this is reported with `soft_budget_exceeded`, never represented as a hard limit.
pub fn transcode_to_size(
    policy: &Policy,
    path: &Path,
    options: jpeg::Options,
    target: Options,
) -> Result<Outcome, Error> {
    let start = Instant::now();
    let max = validate(options, target)?;
    let input = png::read_png(policy, path)?;
    let (output, search) = search(
        target,
        max,
        || start.elapsed().as_millis(),
        |quality| {
            let mut trial = options;
            if let Some(webp) = &mut trial.webp {
                webp.quality = quality;
            } else {
                trial.quality = Some(quality);
            }
            let result = jpeg::process_bytes(&input, trial)?;
            let bytes = result.bytes.len();
            Ok((result, bytes))
        },
    )?;
    Ok(Outcome { output, search })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn options() -> Options {
        Options {
            target_bytes: 100,
            min_quality: 40,
            max_attempts: 8,
            soft_timeout_ms: 5000,
        }
    }
    #[test]
    fn finite_plan_includes_endpoints_and_deduplicates() {
        assert_eq!(qualities(40, 95, 8), [95, 87, 79, 71, 63, 55, 47, 40]);
        assert_eq!(qualities(99, 100, 8), [100, 99]);
        assert_eq!(qualities(0, 0, 8), [0]);
        assert_eq!(qualities(40, 95, 1), [95]);
    }
    #[test]
    fn non_monotonic_sizes_do_not_prune_lower_candidates() {
        let (selected, r) = search(
            options(),
            95,
            || 0,
            |q| {
                Ok((
                    q,
                    match q {
                        95 => 101,
                        87 => 150,
                        79 => 99,
                        _ => 1,
                    },
                ))
            },
        )
        .unwrap();
        assert_eq!(selected, Some(79));
        assert_eq!(r.selected_quality, Some(79));
        assert_eq!(r.attempts.len(), 3);
        let (selected, r) = search(options(), 95, || 0, |q| Ok((q, 99))).unwrap();
        assert_eq!(selected, Some(95));
        assert_eq!(r.attempts.len(), 1);
    }
    #[test]
    fn unreachable_and_soft_deadline_are_distinct() {
        let (selected, r) = search(options(), 95, || 0, |q| Ok((q, 200))).unwrap();
        assert!(selected.is_none());
        assert_eq!(r.attempts.len(), 8);
        assert_eq!(r.smallest_tested_bytes, Some(200));
        assert_eq!(r.stop_reason, "sample_plan_exhausted");
        let (_, r) = search::<()>(options(), 95, || 5000, |_| panic!("must not encode")).unwrap();
        assert!(r.attempts.is_empty());
        assert_eq!(r.stop_reason, "soft_timeout");
        let clock = std::cell::Cell::new(0);
        let (selected, r) = search(
            options(),
            95,
            || clock.get(),
            |q| {
                clock.set(6000);
                Ok((q, 99))
            },
        )
        .unwrap();
        assert_eq!(selected, Some(95));
        assert!(r.soft_budget_exceeded);
        assert_eq!(r.stop_reason, "target_met");
        clock.set(0);
        let (_, r) = search(
            options(),
            95,
            || clock.get(),
            |q| {
                clock.set(6000);
                Ok((q, 101))
            },
        )
        .unwrap();
        assert_eq!(r.attempts.len(), 1);
        assert_eq!(r.stop_reason, "soft_timeout");
    }
    #[test]
    fn option_validation_rejects_invalid_ranges_and_modes() {
        let jpeg = jpeg::Options {
            source: jpeg::Format::Png,
            target: jpeg::Format::Jpeg,
            quality: Some(95),
            sampling: Some(jpeg::Sampling::S444),
            background: None,
            webp: None,
        };
        assert_eq!(validate(jpeg, options()).unwrap(), 95);
        for s in [
            Options {
                target_bytes: 0,
                ..options()
            },
            Options {
                min_quality: 96,
                ..options()
            },
            Options {
                min_quality: 0,
                ..options()
            },
            Options {
                max_attempts: 0,
                ..options()
            },
            Options {
                max_attempts: 9,
                ..options()
            },
            Options {
                soft_timeout_ms: 0,
                ..options()
            },
            Options {
                soft_timeout_ms: 60_001,
                ..options()
            },
        ] {
            assert!(validate(jpeg, s).is_err());
        }
        assert!(validate(
            jpeg::Options {
                target: jpeg::Format::Png,
                ..jpeg
            },
            options()
        )
        .is_err());
        assert!(validate(
            jpeg::Options {
                target: jpeg::Format::Webp,
                quality: None,
                sampling: None,
                ..jpeg
            },
            options()
        )
        .is_err());
    }
}
