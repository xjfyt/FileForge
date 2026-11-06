#![cfg(all(
    feature = "image-processing",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]

#[path = "support/image_publication.rs"]
mod image_publication;
// Ordinary trusted fixtures: require successful publication on the native
// supported filesystem. Never skip unsupported output or treat refusal as pass.

use fileforge_core::{image_processing as png, Policy};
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
fn json(output: &Output) -> serde_json::Value {
    serde_json::from_slice(&output.stdout).unwrap()
}
#[test]
fn ordinary_png_info_and_all_operations_publish_exact_core_bytes() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("input.png"), SAMPLE).unwrap();
    let root = dir.path().to_str().unwrap();
    let info = run(
        dir.path(),
        &["--json", "image", "info", "input.png", "--format", "png"],
    );
    assert!(info.status.success(), "{:?}", info);
    assert_eq!(json(&info)["image"]["width"], 2);
    assert_eq!(json(&info)["image"]["height"], 3);
    assert_eq!(json(&info)["image"]["channels"], 4);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    let policy = Policy::new(dir.path(), 8 * 1024 * 1024).unwrap();
    for (n, command, params, operation) in [
        (0, "reencode", vec![], png::Operation::Reencode),
        (
            7,
            "resize",
            vec!["--max-width", "1", "--max-height", "2"],
            png::Operation::Resize {
                algorithm: png::ResizeAlgorithm::Lanczos3,
                max_width: 1,
                max_height: 2,
                allow_upscale: false,
            },
        ),
        (
            8,
            "resize",
            vec![
                "--max-width",
                "4",
                "--max-height",
                "6",
                "--allow-upscale",
                "--algorithm",
                "nearest",
            ],
            png::Operation::Resize {
                algorithm: png::ResizeAlgorithm::Nearest,
                max_width: 4,
                max_height: 6,
                allow_upscale: true,
            },
        ),
        (
            5,
            "optimize",
            vec![],
            png::Operation::Optimize { effort: 2 },
        ),
        (
            6,
            "optimize",
            vec!["--effort", "0"],
            png::Operation::Optimize { effort: 0 },
        ),
        (
            1,
            "rotate",
            vec!["--degrees", "90"],
            png::Operation::Rotate90,
        ),
        (
            2,
            "rotate",
            vec!["--degrees", "180"],
            png::Operation::Rotate180,
        ),
        (
            3,
            "rotate",
            vec!["--degrees", "270"],
            png::Operation::Rotate270,
        ),
        (
            4,
            "crop",
            vec!["--x", "1", "--y", "1", "--width", "1", "--height", "2"],
            png::Operation::Crop {
                x: 1,
                y: 1,
                width: 1,
                height: 2,
            },
        ),
    ] {
        let filename = format!("out-{n}.png");
        let mut args = vec![
            "--json",
            "image",
            command,
            "input.png",
            "--format",
            "png",
            "--output-root",
            root,
            "--output",
            &filename,
        ];
        args.extend(params);
        let out = run(dir.path(), &args);
        image_publication::assert_json(&out);
        assert!(out.stderr.is_empty());
        assert_eq!(json(&out)["input"]["detected_format"], "png");
        let receipt = json(&out);
        let metadata = &receipt["conversion"]["image"];
        assert_eq!(metadata["output_matches_expected_pixels"], true);
        assert!(metadata.get("pixels_equal_verified").is_none());
        let expected_source = if matches!(
            operation,
            png::Operation::Reencode | png::Operation::Optimize { .. }
        ) {
            "input_stored_samples"
        } else if matches!(operation, png::Operation::Resize { .. }) {
            "resampled_stored_samples"
        } else {
            "transformed_stored_samples"
        };
        assert_eq!(metadata["expected_pixels_source"], expected_source);
        let expected = png::process_png(&policy, Path::new("input.png"), operation).unwrap();
        assert_eq!(
            std::fs::read(dir.path().join(&filename)).unwrap(),
            expected.bytes
        );
        assert_eq!(
            json(&out)["conversion"]["image"]["output_sha256"],
            expected.metadata.output_sha256
        );
        let again = run(dir.path(), &args);
        image_publication::assert_rejected(&again);
        assert_eq!(
            std::fs::read(dir.path().join(&filename)).unwrap(),
            expected.bytes
        );
        assert_eq!(std::fs::read(dir.path().join("input.png")).unwrap(), SAMPLE);
    }
}
#[test]
fn explicit_format_limits_arguments_and_existing_source_are_preserved() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("input.png"), SAMPLE).unwrap();
    let root = dir.path().to_str().unwrap();
    for args in [
        vec!["--json", "image", "info", "input.png"],
        vec!["--json", "image", "info", "input.png", "--format", "jpeg"],
        vec![
            "--json",
            "--max-bytes",
            "1",
            "image",
            "info",
            "input.png",
            "--format",
            "png",
        ],
        vec![
            "--json",
            "image",
            "crop",
            "input.png",
            "--format",
            "png",
            "--output-root",
            root,
            "--output",
            "out.png",
            "--x",
            "2",
            "--y",
            "0",
            "--width",
            "1",
            "--height",
            "1",
        ],
        vec![
            "--json",
            "image",
            "reencode",
            "input.png",
            "--format",
            "png",
            "--output-root",
            root,
            "--output",
            "input.png",
        ],
        vec![
            "--json",
            "image",
            "reencode",
            "input.png",
            "--format",
            "png",
            "--output-root",
            root,
            "--output",
            "out.jpg",
        ],
    ] {
        let out = run(dir.path(), &args);
        image_publication::assert_rejected(&out);
        assert_ne!(json(&out)["exit_code"], 0);
        assert_eq!(std::fs::read(dir.path().join("input.png")).unwrap(), SAMPLE);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
    let human = run(
        dir.path(),
        &["image", "info", "input.png", "--format", "png"],
    );
    assert!(human.status.success());
    assert!(String::from_utf8(human.stdout).unwrap().contains("PNG 2x3"));
    let caps = run(dir.path(), &["--json", "capabilities"]);
    assert_eq!(json(&caps)["png_processing"]["available"], true);
    assert_eq!(json(&caps)["png_processing"]["jpeg"], false);
}

#[test]
fn ordinary_crop_reports_losses_in_human_and_json_modes() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("input.png"), SAMPLE).unwrap();
    let root = dir.path().to_str().unwrap();
    let args = [
        "image",
        "crop",
        "input.png",
        "--format",
        "png",
        "--output-root",
        root,
        "--output",
        "crop-human.png",
        "--x",
        "1",
        "--y",
        "1",
        "--width",
        "1",
        "--height",
        "2",
    ];
    let human = run(dir.path(), &args);
    image_publication::assert_human(&human, &dir.path().join("crop-human.png"));
    let summary = String::from_utf8(human.stdout).unwrap();
    assert!(
        summary.contains("crop_discarded_pixels: Crop discarded 4 stored pixels"),
        "{summary}"
    );
    let mut json_args = vec!["--json"];
    json_args.extend(args);
    let output_index = json_args
        .iter()
        .position(|v| *v == "crop-human.png")
        .unwrap();
    json_args[output_index] = "crop-json.png";
    let output = run(dir.path(), &json_args);
    image_publication::assert_json(&output);
    let value = json(&output);
    assert_eq!(value["input"]["detected_format"], "png");
    assert_eq!(value["losses"][0]["code"], "crop_discarded_pixels");
    assert_eq!(
        value["losses"][0]["message"],
        "Crop discarded 4 stored pixels outside the selected rectangle"
    );
    assert_eq!(
        std::fs::read(dir.path().join("crop-human.png")).unwrap(),
        std::fs::read(dir.path().join("crop-json.png")).unwrap()
    );
    assert_eq!(std::fs::read(dir.path().join("input.png")).unwrap(), SAMPLE);
}

#[test]
fn optimize_receipt_and_argument_contract() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("input.png"), SAMPLE).unwrap();
    let root = dir.path().to_str().unwrap();
    let args = [
        "--json",
        "image",
        "optimize",
        "input.png",
        "--format",
        "png",
        "--output-root",
        root,
        "--output",
        "optimized.png",
    ];
    let output = run(dir.path(), &args);
    image_publication::assert_json(&output);
    let value = json(&output);
    let image = &value["conversion"]["image"];
    assert_eq!(value["conversion"]["operation"], "optimize");
    assert_eq!(image["optimization"]["backend"], "oxipng");
    assert_eq!(image["optimization"]["effort"], 2);
    assert_eq!(image["optimization"]["no_larger_than_input"], true);
    assert_eq!(image["optimization"]["hard_memory_or_time_bound"], false);
    assert_eq!(image["output_matches_expected_pixels"], true);
    assert_eq!(image["expected_pixels_source"], "input_stored_samples");
    assert_eq!(image["color_type_preserved"], true);
    assert_eq!(
        image["metadata_policy"],
        "preserve_color_text_and_density_swap_density_axes_on_quarter_turn_no_privacy_cleanup"
    );
    assert_eq!(image["sanitized"], false);
    assert!(image["bytes_saved"].as_i64().unwrap() >= 0);
    assert!(
        std::fs::read(dir.path().join("optimized.png"))
            .unwrap()
            .len()
            <= SAMPLE.len()
    );
    for flag in [["--effort", "7"], ["--quality", "80"]] {
        let mut invalid = args.to_vec();
        invalid.extend(flag);
        let rejected = run(dir.path(), &invalid);
        image_publication::assert_rejected(&rejected);
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
}
#[test]
fn ordinary_resize_contract_and_noop() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("input.png"), SAMPLE).unwrap();
    let root = dir.path().to_str().unwrap();
    let base = [
        "--json",
        "image",
        "resize",
        "input.png",
        "--format",
        "png",
        "--output-root",
        root,
        "--output",
        "noop.png",
    ];
    let mut args = base.to_vec();
    args.extend(["--max-width", "20", "--max-height", "20"]);
    let output = run(dir.path(), &args);
    image_publication::assert_json(&output);
    let v = json(&output);
    assert_eq!(v["conversion"]["image"]["resize"]["algorithm"], "lanczos3");
    assert_eq!(v["conversion"]["image"]["resize"]["applied"], false);
    assert_eq!(
        v["conversion"]["image"]["resize"]["alpha_policy"],
        "preserve_all_input_stored_samples_including_hidden_rgb"
    );
    assert_eq!(
        v["conversion"]["image"]["expected_pixels_source"],
        "input_stored_samples"
    );
    assert!(v["conversion"]["image"]["warning"]
        .as_str()
        .unwrap()
        .contains("Resize was not applied"));
    assert_eq!(v["conversion"]["image"]["resize"]["allow_upscale"], false);
    assert_eq!(v["conversion"]["image"]["output_width"], 2);
    assert_eq!(v["conversion"]["image"]["output_height"], 3);
    assert!(v["losses"].as_array().unwrap().is_empty());
    for params in [
        vec!["--max-width", "0", "--max-height", "2"],
        vec!["--max-width", "2"],
        vec![
            "--max-width",
            "2",
            "--max-height",
            "2",
            "--algorithm",
            "unknown",
        ],
    ] {
        let mut args = base.to_vec();
        args.extend(params);
        image_publication::assert_rejected(&run(dir.path(), &args));
    }
    let output = run(
        dir.path(),
        &[
            "--json",
            "image",
            "resize",
            "input.png",
            "--format",
            "jpeg",
            "--output-root",
            root,
            "--output",
            "jpeg.png",
            "--max-width",
            "1",
            "--max-height",
            "1",
        ],
    );
    assert_eq!(
        json(&output)["diagnostics"][0]["code"],
        "unsupported_jpeg_operation"
    );
    assert!(!dir.path().join("jpeg.png").exists());
}

#[test]
fn ordinary_png_human_output_discloses_retained_text_policy() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("input.png"), SAMPLE).unwrap();
    let info = run(
        dir.path(),
        &["image", "info", "input.png", "--format", "png"],
    );
    assert!(info.status.success());
    assert!(String::from_utf8_lossy(&info.stdout)
        .contains("tEXt metadata is retained by processing and may contain private information"));
    for (i, op, args) in [
        (0, "reencode", vec![]),
        (1, "rotate", vec!["--degrees", "90"]),
        (
            2,
            "crop",
            vec!["--x", "0", "--y", "0", "--width", "1", "--height", "1"],
        ),
        (3, "resize", vec!["--max-width", "1", "--max-height", "1"]),
    ] {
        let target = format!("warning-{i}.png");
        let mut command = vec!["image", op, "input.png", "--format", "png"];
        command.extend(args);
        command.extend([
            "--output-root",
            dir.path().to_str().unwrap(),
            "--output",
            &target,
        ]);
        let output = run(dir.path(), &command);
        image_publication::assert_human(&output, &dir.path().join(&target));
        assert!(
            String::from_utf8_lossy(&output.stdout)
                .contains("tEXt metadata is retained and may contain private information"),
            "{:?}",
            output
        );
    }
}
