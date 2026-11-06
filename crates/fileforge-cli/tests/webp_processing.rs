#![cfg(all(feature = "image-processing", target_os = "linux"))]
use std::{
    path::Path,
    process::{Command, Output},
};
fn run(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .arg("--root")
        .arg(root)
        .arg("--json")
        .args(args)
        .output()
        .unwrap()
}
#[test]
fn webp_transcode_info_parameters_and_no_replace() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_str().unwrap();
    let src = include_bytes!("fixtures/png/rgba-2x3.png");
    std::fs::write(dir.path().join("source.png"), src).unwrap();
    let args = [
        "image",
        "transcode",
        "source.png",
        "--format",
        "png",
        "--to",
        "webp",
        "--output-root",
        root,
        "--output",
        "out.webp",
    ];
    let out = run(dir.path(), &args);
    assert!(out.status.success(), "{out:?}");
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["conversion"]["image"]["lossy"], false);
    assert_eq!(
        report["conversion"]["image"]["output_encoding"],
        "lossless_webp"
    );
    let original = std::fs::read(dir.path().join("out.webp")).unwrap();
    assert!(!run(dir.path(), &args).status.success());
    assert_eq!(
        std::fs::read(dir.path().join("out.webp")).unwrap(),
        original
    );
    let info = run(
        dir.path(),
        &["image", "info", "out.webp", "--format", "webp"],
    );
    assert!(info.status.success(), "{info:?}");
    let value: serde_json::Value = serde_json::from_slice(&info.stdout).unwrap();
    assert_eq!(value["image"]["source_lossy"], false);
    let out = run(
        dir.path(),
        &[
            "image",
            "transcode",
            "out.webp",
            "--format",
            "webp",
            "--to",
            "png",
            "--output-root",
            root,
            "--output",
            "roundtrip.png",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    for extras in [
        vec!["--quality", "80"],
        vec!["--sampling", "s444"],
        vec!["--background", "ffffff"],
    ] {
        let mut invalid = args.to_vec();
        invalid.extend(extras);
        let out = run(dir.path(), &invalid);
        assert!(!out.status.success(), "{out:?}");
        let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(value["diagnostics"][0]["code"], "invalid_image_options");
    }
    assert_eq!(std::fs::read(dir.path().join("source.png")).unwrap(), src);
}

#[test]
fn unsupported_webp_operations_have_webp_diagnostic() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_str().unwrap();
    for operation in ["reencode", "optimize"] {
        let out = run(
            dir.path(),
            &[
                "image",
                operation,
                "unused.webp",
                "--format",
                "webp",
                "--output-root",
                root,
                "--output",
                "out.webp",
            ],
        );
        assert_eq!(out.status.code(), Some(3));
        let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(
            value["diagnostics"][0]["code"],
            "unsupported_webp_operation"
        );
    }
}

#[test]
fn webp_ordinary_input_low_budget_keeps_security_exit_code() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_str().unwrap();
    std::fs::write(
        dir.path().join("source.png"),
        include_bytes!("fixtures/png/rgba-2x3.png"),
    )
    .unwrap();
    let out = run(
        dir.path(),
        &[
            "image",
            "transcode",
            "source.png",
            "--format",
            "png",
            "--to",
            "webp",
            "--output-root",
            root,
            "--output",
            "out.webp",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    for tail in [
        vec!["info", "out.webp", "--format", "webp"],
        vec![
            "transcode",
            "out.webp",
            "--format",
            "webp",
            "--to",
            "png",
            "--output-root",
            root,
            "--output",
            "refused.png",
        ],
    ] {
        let mut args = vec!["--max-bytes", "1", "image"];
        args.extend(tail);
        let out = run(dir.path(), &args);
        assert_eq!(out.status.code(), Some(4));
        let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(value["diagnostics"][0]["code"], "security_rejected");
        assert!(!value["diagnostics"][0]["message"]
            .as_str()
            .unwrap()
            .contains("PNG"));
        assert!(!dir.path().join("refused.png").exists());
    }
}
