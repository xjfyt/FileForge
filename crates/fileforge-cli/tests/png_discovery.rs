use std::process::Command;
#[test]
fn png_capability_matches_compiled_feature() {
    let output = Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .args(["--json", "capabilities"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        value["png_processing"]["available"],
        cfg!(feature = "image-processing")
    );
    let png = &value["png_processing"];
    assert!(png["operations"]
        .as_array()
        .unwrap()
        .iter()
        .any(|op| op == "optimize"));
    assert_eq!(png["resize"], true);
    assert_eq!(png["resizing"]["default_algorithm"], "lanczos3");
    assert_eq!(png["resizing"]["default_allow_upscale"], false);
    assert_eq!(png["optimization"]["backend"], "oxipng");
    assert_eq!(png["optimization"]["no_larger_than_input"], true);
    assert_eq!(png["optimization"]["quality_parameter"], false);
    assert_eq!(png["optimization"]["hard_memory_or_time_bound"], false);
    let help = Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .args(["image", "--help"])
        .output()
        .unwrap();
    assert_eq!(help.status.success(), cfg!(feature = "image-processing"));
}

#[test]
fn image_help_matches_feature_boundaries_and_transcode_capabilities() {
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_fileforge"))
            .args(args)
            .output()
            .unwrap()
    };
    let enabled = cfg!(feature = "image-processing");
    let top = run(&["--help"]);
    assert!(top.status.success());
    let top = String::from_utf8(top.stdout).unwrap();
    let image_line = top
        .lines()
        .find(|line| line.split_whitespace().next() == Some("image"));
    assert_eq!(image_line.is_some(), enabled);
    let help = run(&["image", "--help"]);
    let transcode = run(&["image", "transcode", "--help"]);
    assert_eq!(help.status.success(), enabled);
    assert_eq!(transcode.status.success(), enabled);
    let capabilities = run(&["--json", "capabilities"]);
    assert!(capabilities.status.success());
    let value: serde_json::Value = serde_json::from_slice(&capabilities.stdout).unwrap();
    for name in [
        "png_processing",
        "jpeg_processing",
        "webp_processing",
        "image_transcode_resize",
        "image_transcode_geometry",
    ] {
        assert_eq!(value[name]["available"], enabled, "{name}");
    }
    assert_eq!(
        value["webp_processing"]["native_webp_available"],
        cfg!(feature = "native-webp")
    );
    if !enabled {
        return;
    }
    assert!(image_line.unwrap().contains("PNG/JPEG/WebP"));
    let help = String::from_utf8(help.stdout).unwrap();
    assert!(help.contains("PNG/JPEG/WebP info/transcode with resize/crop/rotate/flip"));
    assert!(help.contains("PNG-only editing"));
    assert!(help.contains("Requires image-processing"));
    assert!(help.contains("native WebP encoding additionally requires native-webp"));
    assert!(!help.contains("No JPEG or resizing"));
    for operation in [
        "info",
        "transcode",
        "resize",
        "rotate",
        "crop",
        "optimize",
        "reencode",
    ] {
        assert!(
            help.lines()
                .any(|line| line.split_whitespace().next() == Some(operation)),
            "missing {operation}"
        );
    }
    let transcode = String::from_utf8(transcode.stdout).unwrap();
    for flag in [
        "--crop",
        "--rotate",
        "--flip",
        "--max-width",
        "--max-height",
        "--resize-algorithm",
        "--target-bytes",
        "--png-common",
        "--webp-mode",
    ] {
        assert!(transcode.contains(flag), "missing {flag}");
    }
    assert_eq!(
        value["image_transcode_geometry"]["target_bytes_compatible"],
        false
    );
    assert_eq!(value["image_transcode_resize"]["allow_upscale"], false);
}
