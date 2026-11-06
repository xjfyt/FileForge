#![cfg(all(
    feature = "image-processing",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
// Ordinary trusted fixtures: require successful publication on the native
// supported filesystem. Never skip unsupported output or treat refusal as pass.
use std::{
    path::Path,
    process::{Command, Output},
};
const SAMPLE: &[u8] = include_bytes!("fixtures/png/rgba-2x3.png");
fn run(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .arg("--root")
        .arg(root)
        .args(args)
        .output()
        .unwrap()
}
#[test]
fn ordinary_transcode_info_no_replace_and_errors() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_str().unwrap();
    std::fs::write(dir.path().join("source.png"), SAMPLE).unwrap();
    let args = [
        "--json",
        "image",
        "transcode",
        "source.png",
        "--format",
        "png",
        "--to",
        "jpeg",
        "--quality",
        "90",
        "--sampling",
        "s444",
        "--background",
        "ffffff",
        "--output-root",
        root,
        "--output",
        "out.jpg",
    ];
    let out = run(dir.path(), &args);
    assert!(out.status.success(), "{out:?}");
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["conversion"]["image"]["lossy"], true);
    let losses = report["losses"].as_array().unwrap();
    assert_eq!(losses.len(), 2);
    assert_eq!(losses[0]["code"], "lossy_jpeg_encoding");
    assert_eq!(
        losses[0]["message"],
        "JPEG quantization and color conversion change samples even at quality 100"
    );
    assert_eq!(losses[1]["code"], "alpha_composited");

    assert_eq!(report["conversion"]["image"]["alpha_composited"], true);
    let original = std::fs::read(dir.path().join("out.jpg")).unwrap();
    assert!(!run(dir.path(), &args).status.success());
    assert_eq!(std::fs::read(dir.path().join("out.jpg")).unwrap(), original);
    let info = run(
        dir.path(),
        &["--json", "image", "info", "out.jpg", "--format", "jpeg"],
    );
    assert!(info.status.success(), "{info:?}");
    let info: serde_json::Value = serde_json::from_slice(&info.stdout).unwrap();
    assert_eq!(info["image"]["width"], 2);
    assert_eq!(info["image"]["height"], 3);
    let out = run(
        dir.path(),
        &[
            "--json",
            "image",
            "transcode",
            "out.jpg",
            "--format",
            "jpeg",
            "--to",
            "png",
            "--output-root",
            root,
            "--output",
            "back.png",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    let out = run(
        dir.path(),
        &[
            "--json",
            "image",
            "transcode",
            "source.png",
            "--format",
            "png",
            "--to",
            "jpeg",
            "--quality",
            "85",
            "--sampling",
            "s420",
            "--output-root",
            root,
            "--output",
            "missing-bg.jpg",
        ],
    );
    assert!(!out.status.success());
    assert!(!dir.path().join("missing-bg.jpg").exists());
    let out = run(
        dir.path(),
        &[
            "--json",
            "image",
            "reencode",
            "out.jpg",
            "--format",
            "jpeg",
            "--output-root",
            root,
            "--output",
            "wrong.png",
        ],
    );
    assert!(!out.status.success());
    assert!(!dir.path().join("wrong.png").exists());
    assert_eq!(
        std::fs::read(dir.path().join("source.png")).unwrap(),
        SAMPLE
    );
}
