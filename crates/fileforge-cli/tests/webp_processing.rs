#![cfg(all(
    feature = "image-processing",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]

#[path = "support/image_publication.rs"]
mod image_publication;
// Ordinary trusted fixtures: require successful publication on the native
// supported filesystem. Never skip unsupported output or treat refusal as pass.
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
    let dir = image_publication::tempdir();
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
    image_publication::assert_json(&out);
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["conversion"]["image"]["lossy"], false);
    assert_eq!(
        report["conversion"]["image"]["output_encoding"],
        "lossless_webp"
    );
    let original = std::fs::read(dir.path().join("out.webp")).unwrap();
    image_publication::assert_rejected(&run(dir.path(), &args));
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
    image_publication::assert_json(&out);
    for extras in [
        vec!["--quality", "80"],
        vec!["--sampling", "s444"],
        vec!["--background", "ffffff"],
    ] {
        let mut invalid = args.to_vec();
        invalid.extend(extras);
        let out = run(dir.path(), &invalid);
        image_publication::assert_rejected(&out);
        let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(value["diagnostics"][0]["code"], "invalid_image_options");
    }
    assert_eq!(std::fs::read(dir.path().join("source.png")).unwrap(), src);
}

#[test]
fn unsupported_webp_operations_have_webp_diagnostic() {
    let dir = image_publication::tempdir();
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
    let dir = image_publication::tempdir();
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
    image_publication::assert_json(&out);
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

#[cfg(feature = "native-webp")]
#[test]
fn native_webp_modes_receipts_and_no_replace() {
    let dir = image_publication::tempdir();
    let root = dir.path().to_str().unwrap();
    std::fs::write(
        dir.path().join("source.png"),
        include_bytes!("fixtures/png/rgba-2x3.png"),
    )
    .unwrap();
    for mode in ["lossless", "lossy"] {
        let name = format!("{mode}.webp");
        let args = [
            "image",
            "transcode",
            "source.png",
            "--format",
            "png",
            "--to",
            "webp",
            "--webp-mode",
            mode,
            "--webp-quality",
            "80",
            "--webp-effort",
            "4",
            "--output-root",
            root,
            "--output",
            &name,
        ];
        let out = run(dir.path(), &args);
        image_publication::assert_json(&out);
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v["conversion"]["image"]["lossy"], mode == "lossy");
        assert_eq!(v["conversion"]["image"]["options"]["webp"]["effort"], 4);
        let losses = v["losses"].as_array().unwrap();
        if mode == "lossy" {
            assert_eq!(losses.len(), 1);
            assert_eq!(losses[0]["code"], "lossy_webp_encoding");
            assert_eq!(losses[0]["message"], "Lossy WebP encoding can change RGB samples, including hidden RGB, even at quality 100; alpha is preserved");
        } else {
            assert!(losses.is_empty());
        }

        let bytes = std::fs::read(dir.path().join(&name)).unwrap();
        image_publication::assert_rejected(&run(dir.path(), &args));
        assert_eq!(std::fs::read(dir.path().join(&name)).unwrap(), bytes);
    }
}

#[cfg(not(feature = "native-webp"))]
#[test]
fn native_mode_is_never_silently_downgraded() {
    let dir = image_publication::tempdir();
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
            "--webp-mode",
            "lossy",
            "--output-root",
            root,
            "--output",
            "out.webp",
        ],
    );
    image_publication::assert_rejected(&out);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["diagnostics"][0]["code"], "native_webp_unavailable");
    assert!(!dir.path().join("out.webp").exists());
}

#[cfg(feature = "native-webp")]
#[test]
fn jpeg_options_are_rejected_for_both_native_webp_modes() {
    let dir = image_publication::tempdir();
    let root = dir.path().to_str().unwrap();
    std::fs::write(
        dir.path().join("source.png"),
        include_bytes!("fixtures/png/rgba-2x3.png"),
    )
    .unwrap();
    for mode in ["lossless", "lossy"] {
        for extra in [
            ["--quality", "80"],
            ["--sampling", "s444"],
            ["--background", "ffffff"],
        ] {
            let mut args = vec![
                "image",
                "transcode",
                "source.png",
                "--format",
                "png",
                "--to",
                "webp",
                "--webp-mode",
                mode,
                "--output-root",
                root,
                "--output",
                "refused.webp",
            ];
            args.extend(extra);
            let out = run(dir.path(), &args);
            image_publication::assert_rejected(&out);
            let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(v["diagnostics"][0]["code"], "invalid_image_options");
            assert_eq!(v["diagnostics"][0]["message"], "JPEG quality, sampling and background options cannot be used for PNG or WebP output");
            assert!(!dir.path().join("refused.webp").exists());
        }
    }
}
