#![cfg(all(
    feature = "image-processing",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]

#[path = "support/image_publication.rs"]
mod image_publication;
use std::{
    path::Path,
    process::{Command, Output},
};
fn run(root: &Path, name: &str, format: &str, extra: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .args([
            "--root",
            root.to_str().unwrap(),
            "--json",
            "image",
            "transcode",
            "source.png",
            "--format",
            "png",
            "--to",
            format,
            "--output-root",
            root.to_str().unwrap(),
            "--output",
            name,
        ])
        .args(extra)
        .output()
        .unwrap()
}
fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("source.png"),
        include_bytes!("fixtures/png/rgba-2x3.png"),
    )
    .unwrap();
    dir
}
fn value(p: &Output) -> serde_json::Value {
    serde_json::from_slice(&p.stdout).unwrap()
}
const JPEG: &[&str] = &[
    "--quality",
    "95",
    "--sampling",
    "s444",
    "--background",
    "ffffff",
];
#[test]
fn target_jpeg_success_unreachable_and_no_replace() {
    let dir = fixture();
    let root = dir.path();
    let source = std::fs::read(root.join("source.png")).unwrap();
    let mut args = JPEG.to_vec();
    args.extend(["--target-bytes", "10000", "--min-quality", "40"]);
    let p = run(root, "out.jpg", "jpeg", &args);
    image_publication::assert_json(&p);
    let v = value(&p);
    let s = &v["conversion"]["target_size"];
    assert_eq!(s["target_met"], true);
    assert_eq!(s["selected_quality"], 95);
    assert_eq!(s["attempts"].as_array().unwrap().len(), 1);
    assert_eq!(s["hard_memory_or_time_bound"], false);
    assert_eq!(v["conversion"]["image"]["width"], 2);
    assert_eq!(v["conversion"]["image"]["height"], 3);
    assert_eq!(v["conversion"]["image"]["alpha_composited"], true);
    let bytes = std::fs::read(root.join("out.jpg")).unwrap();
    assert!(bytes.len() <= 10000);
    let p = run(root, "out.jpg", "jpeg", &args);
    image_publication::assert_rejected(&p);
    assert_eq!(std::fs::read(root.join("out.jpg")).unwrap(), bytes);
    let mut args = JPEG.to_vec();
    args.extend(["--target-bytes", "1", "--min-quality", "40"]);
    let p = run(root, "miss.jpg", "jpeg", &args);
    image_publication::assert_rejected(&p);
    let v = value(&p);
    let s = &v["conversion"]["target_size"];
    assert_eq!(s["target_met"], false);
    assert_eq!(s["stop_reason"], "sample_plan_exhausted");
    assert_eq!(s["attempts"].as_array().unwrap().len(), 8);
    assert!(s["smallest_tested_bytes"].as_u64().unwrap() > 1);
    assert!(!root.join("miss.jpg").exists());
    assert_eq!(std::fs::read(root.join("source.png")).unwrap(), source);
    // Legacy invocation remains a single transcode without new JSON fields.
    let p = run(root, "old.jpg", "jpeg", JPEG);
    image_publication::assert_json(&p);
    assert!(value(&p)["conversion"].get("target_size").is_none());
}
#[test]
fn target_rejects_ranges_resize_and_missing_consent() {
    let dir = fixture();
    let root = dir.path();
    for extra in [
        vec!["--target-bytes", "1"],
        vec!["--min-quality", "40"],
        vec!["--target-bytes", "0", "--min-quality", "40"],
        vec!["--target-bytes", "10000", "--min-quality", "96"],
        vec!["--target-bytes", "10000", "--min-quality", "0"],
        vec![
            "--target-bytes",
            "10000",
            "--min-quality",
            "40",
            "--max-attempts",
            "9",
        ],
        vec![
            "--target-bytes",
            "10000",
            "--min-quality",
            "40",
            "--soft-timeout-ms",
            "0",
        ],
        vec![
            "--target-bytes",
            "10000",
            "--min-quality",
            "40",
            "--max-width",
            "1",
            "--max-height",
            "1",
        ],
        vec![
            "--target-bytes",
            "10000",
            "--min-quality",
            "40",
            "--png-common",
        ],
    ] {
        let mut args = JPEG.to_vec();
        args.extend(extra);
        let p = run(root, "bad.jpg", "jpeg", &args);
        image_publication::assert_rejected(&p);
        assert!(!root.join("bad.jpg").exists());
    }
    let p = run(
        root,
        "alpha.jpg",
        "jpeg",
        &[
            "--quality",
            "95",
            "--sampling",
            "s444",
            "--target-bytes",
            "10000",
            "--min-quality",
            "40",
        ],
    );
    image_publication::assert_rejected(&p);
    assert!(!root.join("alpha.jpg").exists());
    for (name, format, args) in [
        (
            "bad.png",
            "png",
            vec!["--target-bytes", "10000", "--min-quality", "40"],
        ),
        (
            "bad.webp",
            "webp",
            vec!["--target-bytes", "10000", "--min-quality", "40"],
        ),
        (
            "bad.webp",
            "webp",
            vec![
                "--target-bytes",
                "10000",
                "--min-quality",
                "40",
                "--webp-mode",
                "lossless",
            ],
        ),
    ] {
        let p = run(root, name, format, &args);
        image_publication::assert_rejected(&p);
        assert!(!root.join(name).exists());
    }
}
#[cfg(feature = "native-webp")]
#[test]
fn target_native_webp_zero_quality_and_alpha() {
    let dir = fixture();
    let root = dir.path();
    let p = run(
        root,
        "out.webp",
        "webp",
        &[
            "--webp-mode",
            "lossy",
            "--webp-quality",
            "0",
            "--target-bytes",
            "10000",
            "--min-quality",
            "0",
        ],
    );
    image_publication::assert_json(&p);
    let v = value(&p);
    assert_eq!(v["conversion"]["target_size"]["selected_quality"], 0);
    assert_eq!(v["conversion"]["image"]["alpha_composited"], false);
    assert_eq!(v["conversion"]["image"]["width"], 2);
    assert_eq!(v["conversion"]["image"]["height"], 3);
    let p = run(
        root,
        "miss.webp",
        "webp",
        &[
            "--webp-mode",
            "lossy",
            "--webp-quality",
            "95",
            "--target-bytes",
            "1",
            "--min-quality",
            "0",
            "--max-attempts",
            "2",
        ],
    );
    image_publication::assert_rejected(&p);
    let v = value(&p);
    assert_eq!(
        v["conversion"]["target_size"]["attempts"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(!root.join("miss.webp").exists());
}
#[cfg(not(feature = "native-webp"))]
#[test]
fn target_native_feature_is_required() {
    let dir = fixture();
    let p = run(
        dir.path(),
        "out.webp",
        "webp",
        &[
            "--webp-mode",
            "lossy",
            "--target-bytes",
            "10000",
            "--min-quality",
            "40",
        ],
    );
    image_publication::assert_rejected(&p);
    assert_eq!(
        value(&p)["diagnostics"][0]["code"],
        "native_webp_unavailable"
    );
    assert!(!dir.path().join("out.webp").exists());
}
