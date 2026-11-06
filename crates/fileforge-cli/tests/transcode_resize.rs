#![cfg(all(
    feature = "image-processing",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
use std::process::Command;
#[test]
fn ordinary_transcode_resize_cli_and_no_replace() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_str().unwrap();
    std::fs::write(
        dir.path().join("source.png"),
        include_bytes!("fixtures/png/rgba-2x3.png"),
    )
    .unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_fileforge"))
            .args(["--root", root, "--json", "image", "transcode"])
            .args(args)
            .output()
            .unwrap()
    };
    let first = run(&[
        "source.png",
        "--format",
        "png",
        "--to",
        "webp",
        "--output-root",
        root,
        "--output",
        "source.webp",
    ]);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stdout)
    );
    let args = [
        "source.webp",
        "--format",
        "webp",
        "--to",
        "png",
        "--max-width",
        "1",
        "--max-height",
        "2",
        "--output-root",
        root,
        "--output",
        "small.png",
    ];
    let resized = run(&args);
    assert!(
        resized.status.success(),
        "{}",
        String::from_utf8_lossy(&resized.stdout)
    );
    let v: serde_json::Value = serde_json::from_slice(&resized.stdout).unwrap();
    assert_eq!(v["conversion"]["image"]["width"], 1);
    assert_eq!(v["conversion"]["image"]["height"], 1);
    assert_eq!(v["conversion"]["image"]["resize"]["applied"], true);
    assert_eq!(v["conversion"]["image"]["lossy"], false);
    let saved = std::fs::read(dir.path().join("small.png")).unwrap();
    assert!(!run(&args).status.success());
    assert_eq!(std::fs::read(dir.path().join("small.png")).unwrap(), saved);
    for tail in [
        vec!["--max-width", "1"],
        vec!["--max-height", "1"],
        vec!["--resize-algorithm", "nearest"],
        vec!["--max-width", "0", "--max-height", "2"],
        vec!["--allow-upscale"],
    ] {
        let mut args = vec![
            "source.webp",
            "--format",
            "webp",
            "--to",
            "png",
            "--output-root",
            root,
            "--output",
            "invalid.png",
        ];
        args.extend(tail);
        assert!(!run(&args).status.success());
        assert!(!dir.path().join("invalid.png").exists());
    }
}

fn geometry_run(
    root: &std::path::Path,
    input: &str,
    format: &str,
    target: &str,
    output: &str,
    extra: &[&str],
) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .arg("--root")
        .arg(root)
        .args([
            "--json",
            "image",
            "transcode",
            input,
            "--format",
            format,
            "--to",
            target,
            "--output-root",
        ])
        .arg(root)
        .args(["--output", output])
        .args(extra)
        .output()
        .unwrap()
}
fn geometry_success(output: std::process::Output) -> serde_json::Value {
    assert!(
        output.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn ordinary_geometry_cli_exact_crop_rotate_flip_alpha_and_noop() {
    // Independent Pillow-generated expected pixels, including nonzero RGB at alpha zero.
    // Canonicalize both through the same encoder only; expected files never use geometry.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(
        root.join("source.png"),
        include_bytes!("fixtures/geometry/source.png"),
    )
    .unwrap();
    geometry_success(geometry_run(
        root,
        "source.png",
        "png",
        "webp",
        "source.webp",
        &[],
    ));
    let cases: [(&str, &str, &[u8]); 3] = [
        (
            "90",
            "horizontal",
            include_bytes!("fixtures/geometry/expected-90-h.png"),
        ),
        (
            "180",
            "vertical",
            include_bytes!("fixtures/geometry/expected-180-v.png"),
        ),
        (
            "270",
            "horizontal",
            include_bytes!("fixtures/geometry/expected-270-h.png"),
        ),
    ];
    for (i, (rotate, flip, expected)) in cases.iter().enumerate() {
        let expected_name = format!("expected-{i}.png");
        let canonical = format!("canonical-{i}.png");
        std::fs::write(root.join(&expected_name), expected).unwrap();
        geometry_success(geometry_run(
            root,
            &expected_name,
            "png",
            "png",
            &canonical,
            &[],
        ));
        for format in ["png", "webp"] {
            let input = format!("source.{format}");
            let out = format!("actual-{i}-{format}.png");
            let extra = ["--crop", "1,0,3,2", "--rotate", rotate, "--flip", flip];
            let report = geometry_success(geometry_run(root, &input, format, "png", &out, &extra));
            assert_eq!(
                std::fs::read(root.join(&out)).unwrap(),
                std::fs::read(root.join(&canonical)).unwrap()
            );
            assert_eq!(
                report["conversion"]["image"]["geometry"]["discarded_pixels"],
                6
            );
            assert!(report["losses"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["code"] == "crop_discarded_pixels"));
            let saved = std::fs::read(root.join(&out)).unwrap();
            assert!(!geometry_run(root, &input, format, "png", &out, &extra)
                .status
                .success());
            assert_eq!(std::fs::read(root.join(&out)).unwrap(), saved);
        }
    }
    geometry_success(geometry_run(
        root,
        "source.png",
        "png",
        "png",
        "baseline.png",
        &[],
    ));
    let report = geometry_success(geometry_run(
        root,
        "source.png",
        "png",
        "png",
        "noop.png",
        &["--crop", "0,0,4,3"],
    ));
    assert_eq!(
        std::fs::read(root.join("baseline.png")).unwrap(),
        std::fs::read(root.join("noop.png")).unwrap()
    );
    assert_eq!(
        report["conversion"]["image"]["geometry"]["discarded_pixels"],
        0
    );
    assert!(!report["losses"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["code"] == "crop_discarded_pixels"));
    let report = geometry_success(geometry_run(
        root,
        "source.png",
        "png",
        "png",
        "resized.png",
        &[
            "--crop",
            "1,0,3,2",
            "--rotate",
            "90",
            "--max-width",
            "1",
            "--max-height",
            "2",
            "--resize-algorithm",
            "nearest",
        ],
    ));
    assert_eq!(report["conversion"]["image"]["width"], 1);
    assert_eq!(report["conversion"]["image"]["height"], 1);
    assert_eq!(report["conversion"]["image"]["geometry"]["output_width"], 2);
    assert_eq!(
        report["conversion"]["image"]["geometry"]["output_height"],
        3
    );
}

#[test]
fn ordinary_geometry_cli_visual_jpeg_coordinates_and_error_boundaries() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(
        root.join("source.jpg"),
        include_bytes!("fixtures/geometry/orientation6.jpg"),
    )
    .unwrap();
    std::fs::write(
        root.join("source.png"),
        include_bytes!("fixtures/geometry/source.png"),
    )
    .unwrap();
    let report = geometry_success(geometry_run(
        root,
        "source.jpg",
        "jpeg",
        "png",
        "oriented.png",
        &["--crop", "0,0,3,4", "--rotate", "90"],
    ));
    let geometry = &report["conversion"]["image"]["geometry"];
    assert_eq!(geometry["oriented_input_width"], 3);
    assert_eq!(geometry["oriented_input_height"], 4);
    assert_eq!(geometry["output_width"], 4);
    assert_eq!(geometry["output_height"], 3);
    // The rectangle fits stored dimensions but not EXIF-oriented visual dimensions.
    assert!(!geometry_run(
        root,
        "source.jpg",
        "jpeg",
        "png",
        "invalid.png",
        &["--crop", "0,0,4,3"]
    )
    .status
    .success());
    for extra in [
        vec!["--crop", "0,0,0,1"],
        vec!["--crop", "4294967295,0,2,2"],
        vec!["--crop", "0,0,5,3"],
        vec!["--rotate", "45"],
        vec!["--flip", "both"],
        vec![
            "--rotate",
            "90",
            "--target-bytes",
            "10000",
            "--min-quality",
            "10",
        ],
    ] {
        assert!(
            !geometry_run(root, "source.png", "png", "png", "invalid.png", &extra)
                .status
                .success()
        );
        assert!(!root.join("invalid.png").exists());
    }
    assert!(!geometry_run(
        root,
        "source.png",
        "png",
        "jpeg",
        "invalid.jpg",
        &["--rotate", "90", "--quality", "90", "--sampling", "s444"]
    )
    .status
    .success());
    assert!(!root.join("invalid.jpg").exists());
    let report = geometry_success(geometry_run(
        root,
        "source.png",
        "png",
        "jpeg",
        "composited.jpg",
        &[
            "--rotate",
            "90",
            "--quality",
            "90",
            "--sampling",
            "s444",
            "--background",
            "ffffff",
        ],
    ));
    assert_eq!(report["conversion"]["image"]["alpha_composited"], true);
}

#[test]
fn ordinary_image_human_summary_reports_final_size_without_changing_pixels() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(
        root.join("source.png"),
        include_bytes!("fixtures/geometry/source.png"),
    )
    .unwrap();
    let extra = [
        "--crop",
        "1,0,3,2",
        "--rotate",
        "90",
        "--max-width",
        "1",
        "--max-height",
        "2",
        "--resize-algorithm",
        "nearest",
    ];
    let report = geometry_success(geometry_run(
        root,
        "source.png",
        "png",
        "png",
        "json.png",
        &extra,
    ));
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_fileforge"))
            .arg("--root")
            .arg(root)
            .args([
                "image",
                "transcode",
                "source.png",
                "--format",
                "png",
                "--to",
                "png",
                "--output-root",
            ])
            .arg(root)
            .args(["--output", "human.png"])
            .args(extra)
            .output()
            .unwrap()
    };
    let human = run();
    assert!(human.status.success(), "{human:?}");
    let text = String::from_utf8(human.stdout).unwrap();
    let image = &report["conversion"]["image"];
    assert!(text.contains("Image: 1x1 pixels; lossless PNG"), "{text}");
    assert!(!text.contains("Image: 2x3"));
    assert!(text.contains(&format!(
        "Size: {} -> {} bytes",
        image["input_bytes"], image["output_bytes"]
    )));
    assert!(text.contains("crop_discarded_pixels"));
    assert!(text.contains("resize_resampled_pixels"));
    let saved = std::fs::read(root.join("human.png")).unwrap();
    assert_eq!(saved, std::fs::read(root.join("json.png")).unwrap());
    let collision = run();
    assert!(!collision.status.success());
    let text = String::from_utf8(collision.stdout).unwrap();
    assert!(!text.contains("Image: "));
    assert!(text.contains("not_published"));
    assert_eq!(saved, std::fs::read(root.join("human.png")).unwrap());
}
