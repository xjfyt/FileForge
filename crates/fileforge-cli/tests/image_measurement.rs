use serde_json::{json, Value};
use std::{
    path::Path,
    process::{Command, Output},
};

#[cfg(feature = "image-processing")]
#[path = "support/image_publication.rs"]
mod image_publication;

fn run(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .arg("--root")
        .arg(root)
        .arg("--json")
        .args(args)
        .output()
        .unwrap()
}

fn report(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|e| panic!("{e}: {output:?}"))
}

#[test]
fn measurement_discovery_matches_build_and_docs() {
    let root = tempfile::tempdir().unwrap();
    let output = run(root.path(), &["capabilities"]);
    assert!(output.status.success());
    let caps = &report(&output)["image_measurement"];
    assert_eq!(caps["available"], cfg!(feature = "image-processing"));
    assert_eq!(
        caps["source_formats"],
        json!(["png", "jpeg", "webp", "bmp", "gif"])
    );
    assert_eq!(caps["gif"]["frame_selection"], "first_frame_only");
    assert_eq!(caps["gif"]["frames_decoded"], 1);
    assert_eq!(
        caps["commands"],
        json!([
            "image pixel-diff",
            "image dominant-colors",
            "image measure-crop"
        ])
    );
    assert_eq!(caps["miwork_comparison"]["value"], "miwork");
    assert_eq!(caps["pixel_diff_defaults"], json!({"grid":8,"top":6}));
    assert_eq!(caps["dominant_colors_defaults"]["top"], 5);
    assert_eq!(caps["measured_crop"]["default_scale"], 1);
    let help = include_str!("../../../docs/capabilities.md");
    for capability in caps["commands"].as_array().unwrap() {
        let name = capability.as_str().unwrap();
        assert!(help.contains(name));
        let mut args: Vec<_> = name.split(' ').collect();
        args.push("--help");
        assert_eq!(
            run(root.path(), &args).status.success(),
            cfg!(feature = "image-processing")
        );
    }
}

#[cfg(feature = "image-processing")]
mod enabled {
    use super::*;

    fn png(path: &Path, width: u32, height: u32, samples: &[u8]) {
        let file = std::fs::File::create(path).unwrap();
        let mut encoder = png::Encoder::new(file, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(samples)
            .unwrap();
    }

    // 24-bit BGR BMP, one row, red and white with 4-byte row padding.
    fn red_white_bmp() -> Vec<u8> {
        let mut bytes = vec![0; 62];
        bytes[..2].copy_from_slice(b"BM");
        bytes[2..6].copy_from_slice(&62u32.to_le_bytes());
        bytes[10..14].copy_from_slice(&54u32.to_le_bytes());
        bytes[14..18].copy_from_slice(&40u32.to_le_bytes());
        bytes[18..22].copy_from_slice(&2i32.to_le_bytes());
        bytes[22..26].copy_from_slice(&1i32.to_le_bytes());
        bytes[26..28].copy_from_slice(&1u16.to_le_bytes());
        bytes[28..30].copy_from_slice(&24u16.to_le_bytes());
        bytes[34..38].copy_from_slice(&8u32.to_le_bytes());
        bytes[54..62].copy_from_slice(&[0, 0, 255, 255, 255, 255, 0, 0]);
        bytes
    }

    // 2x1 canvas, first 1x1 frame paints red at x=0, second frame paints blue
    // across the canvas. The uncovered first-frame pixel composites to white.
    fn red_then_blue_gif() -> Vec<u8> {
        let mut bytes = b"GIF89a\x02\x00\x01\x00\x80\x00\x00\xff\x00\x00\x00\x00\xff".to_vec();
        bytes.extend([0x21, 0xfe, 2, b'o', b'k', 0]);
        bytes.extend([0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x44, 0x01, 0]);
        bytes.extend([0x2c, 0, 0, 0, 0, 2, 0, 1, 0, 0, 2, 2, 0x4c, 0x0a, 0, 0x3b]);
        bytes
    }

    #[test]
    fn gif_first_frame_and_bmp_measurement_match_without_animation_or_writes() {
        let root = image_publication::tempdir();
        let gif = red_then_blue_gif();
        let bmp = red_white_bmp();
        let gif_path = root.path().join("animated.gif");
        let bmp_path = root.path().join("ordinary.bmp");
        std::fs::write(&gif_path, &gif).unwrap();
        std::fs::write(&bmp_path, &bmp).unwrap();
        let output = run(
            root.path(),
            &[
                "image",
                "pixel-diff",
                "ordinary.bmp",
                "animated.gif",
                "--format",
                "bmp",
                "--rebuilt-format",
                "gif",
            ],
        );
        let value = report(&output);
        assert!(output.status.success(), "{value}");
        assert_eq!(value["input"]["detected_format"], "bmp");
        let difference = &value["conversion"]["measurement"];
        assert_eq!(difference["overall_difference_pct"], 0.0);
        assert_eq!(
            difference["original"]["sha256"],
            fileforge_core::sha256_bytes(&bmp)
        );
        assert!(difference["original"].get("frame_selection").is_none());
        assert_eq!(
            difference["rebuilt"]["sha256"],
            fileforge_core::sha256_bytes(&gif)
        );
        assert_eq!(difference["rebuilt"]["frame_selection"], "first_frame_only");
        assert_eq!(difference["rebuilt"]["frames_decoded"], 1);
        assert_eq!(difference["rebuilt"]["width"], 2);
        assert_eq!(difference["rebuilt"]["height"], 1);
        let outcome = run(
            root.path(),
            &[
                "image",
                "dominant-colors",
                "animated.gif",
                "--format",
                "gif",
                "--region",
                "0,0,1,1",
                "--top",
                "1",
            ],
        );
        let value = report(&outcome);
        assert!(outcome.status.success(), "{value}");
        assert_eq!(value["input"]["detected_format"], "gif");
        assert_eq!(value["notices"][0]["code"], "gif_first_frame_only");
        let color = &value["conversion"]["measurement"]["colors"][0];
        assert_eq!(
            color["hex"].as_str().unwrap().to_ascii_lowercase(),
            "#f80808"
        );
        assert_eq!(color["pixels"], 1);
        assert_eq!(std::fs::read(&gif_path).unwrap(), gif);
        assert_eq!(std::fs::read(&bmp_path).unwrap(), bmp);
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 2);
    }

    #[test]
    fn measured_crop_publishes_bmp_and_gif_first_frame_pixels() {
        let root = image_publication::tempdir();
        std::fs::write(root.path().join("animated.gif"), red_then_blue_gif()).unwrap();
        std::fs::write(root.path().join("ordinary.bmp"), red_white_bmp()).unwrap();
        for (format, input, output) in [
            ("gif", "animated.gif", "gif-crop.png"),
            ("bmp", "ordinary.bmp", "bmp-crop.png"),
        ] {
            let result = run(
                root.path(),
                &[
                    "image",
                    "measure-crop",
                    input,
                    "--format",
                    format,
                    "--region",
                    "0,0,2,1",
                    "--output-root",
                    root.path().to_str().unwrap(),
                    "--output",
                    output,
                ],
            );
            let receipt = report(&result);
            let cropped = root.path().join(output);
            if cfg!(target_os = "linux")
                && receipt["diagnostics"][0]["code"] == "output_unsupported"
            {
                assert_ne!(
                    std::env::var("FILEFORGE_REQUIRE_ATOMIC_OUTPUT").as_deref(),
                    Ok("1")
                );
                assert!(!cropped.exists());
                return;
            }
            assert_eq!(
                result.status.code(),
                Some(if cfg!(target_os = "linux") { 0 } else { 1 })
            );
            assert_eq!(receipt["publication"]["published"], true);
            let bytes = std::fs::read(cropped).unwrap();
            assert_eq!(
                receipt["publication"]["sha256"],
                fileforge_core::sha256_bytes(&bytes)
            );
            let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
            let mut reader = decoder.read_info().unwrap();
            let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
            let frame = reader.next_frame(&mut pixels).unwrap();
            assert_eq!((frame.width, frame.height), (2, 1));
            assert_eq!(pixels, [255, 0, 0, 255, 255, 255]);
        }
    }

    #[test]
    fn gif_and_bmp_dimensions_are_admitted_before_pixel_decode() {
        let root = image_publication::tempdir();
        let gif = red_then_blue_gif();
        let descriptor = gif.iter().position(|byte| *byte == 0x2c).unwrap();
        let mut canvas = gif.clone();
        canvas[6..8].copy_from_slice(&4097u16.to_le_bytes());
        let mut frame = gif.clone();
        frame[descriptor + 5..descriptor + 7].copy_from_slice(&4097u16.to_le_bytes());
        let mut outside_canvas = gif.clone();
        outside_canvas[descriptor + 1..descriptor + 3].copy_from_slice(&2u16.to_le_bytes());
        let mut oversized_bmp = red_white_bmp();
        oversized_bmp[18..22].copy_from_slice(&4097i32.to_le_bytes());
        for (format, bytes, diagnostic, code) in [
            ("gif", canvas, "security_rejected", 4),
            ("gif", frame, "security_rejected", 4),
            ("gif", outside_canvas, "invalid_gif", 2),
            ("bmp", oversized_bmp, "security_rejected", 4),
            ("bmp", gif, "invalid_bmp", 2),
        ] {
            std::fs::write(root.path().join("input"), bytes).unwrap();
            let output = run(
                root.path(),
                &["image", "dominant-colors", "input", "--format", format],
            );
            let value = report(&output);
            assert_eq!(output.status.code(), Some(code), "{value}");
            assert_eq!(value["diagnostics"][0]["code"], diagnostic, "{value}");
            assert!(value.get("conversion").is_none());
        }
        std::fs::write(root.path().join("input"), red_white_bmp()).unwrap();
        let over = run(
            root.path(),
            &[
                "--max-bytes",
                "16",
                "image",
                "dominant-colors",
                "input",
                "--format",
                "bmp",
            ],
        );
        assert_eq!(over.status.code(), Some(4));
        assert_eq!(report(&over)["diagnostics"][0]["code"], "security_rejected");
        let other = run(root.path(), &["image", "info", "input", "--format", "bmp"]);
        assert_eq!(other.status.code(), Some(2));
        assert_eq!(
            report(&other)["diagnostics"][0]["code"],
            "invalid_arguments"
        );
    }

    #[test]
    fn diff_preserves_source_hash_and_nonempty_regions_and_publishes_heatmap() {
        let root = image_publication::tempdir();
        let original = root.path().join("original.png");
        png(&original, 2, 1, &[0, 40, 70, 0, 255, 255, 255, 255]);
        png(
            &root.path().join("other.png"),
            2,
            1,
            &[255, 255, 255, 255, 0, 0, 0, 255],
        );
        let args = [
            "image",
            "pixel-diff",
            "original.png",
            "other.png",
            "--format",
            "png",
            "--rebuilt-format",
            "png",
            "--grid",
            "8",
        ];
        let output = run(root.path(), &args);
        assert!(output.status.success(), "{output:?}");
        let value = report(&output);
        let diff = &value["conversion"]["measurement"];
        assert_eq!(diff["overall_difference_pct"], 50.0);
        assert_eq!(diff["grid_columns"], 2);
        assert_eq!(diff["grid_rows"], 1);
        assert_eq!(
            diff["worst_regions"],
            json!([
                {"region":{"x1":1,"y1":0,"x2":2,"y2":1},"difference_pct":100.0},
                {"region":{"x1":0,"y1":0,"x2":1,"y2":1},"difference_pct":0.0}
            ])
        );
        assert_eq!(
            diff["original"]["sha256"],
            fileforge_core::sha256_bytes(&std::fs::read(&original).unwrap())
        );
        assert_eq!(value["outputs"], json!([]));

        let mut publication_args = args.to_vec();
        publication_args.extend([
            "--output-root",
            root.path().to_str().unwrap(),
            "--output",
            "heat.png",
        ]);
        let output = run(root.path(), &publication_args);
        let receipt = report(&output);
        let heatmap = root.path().join("heat.png");
        if cfg!(target_os = "linux") && receipt["diagnostics"][0]["code"] == "output_unsupported" {
            assert_ne!(
                std::env::var("FILEFORGE_REQUIRE_ATOMIC_OUTPUT").as_deref(),
                Ok("1")
            );
            assert!(!heatmap.exists());
            return;
        }
        assert_eq!(
            output.status.code(),
            Some(if cfg!(target_os = "linux") { 0 } else { 1 })
        );
        let bytes = std::fs::read(&heatmap).unwrap();
        assert_eq!(
            receipt["publication"]["sha256"],
            fileforge_core::sha256_bytes(&bytes)
        );
        let mut png = png::Decoder::new(std::io::Cursor::new(&bytes))
            .read_info()
            .unwrap();
        let mut decoded = vec![0; png.output_buffer_size().unwrap()];
        png.next_frame(&mut decoded).unwrap();
        assert_eq!(decoded, [0, 0, 0, 255, 0, 0]);
        assert_eq!(
            report(&run(root.path(), &publication_args))["diagnostics"][0]["code"],
            "output_exists"
        );
        assert_eq!(std::fs::read(&heatmap).unwrap(), bytes);

        let webp = run(
            root.path(),
            &[
                "image",
                "transcode",
                "original.png",
                "--format",
                "png",
                "--to",
                "webp",
                "--output-root",
                root.path().to_str().unwrap(),
                "--output",
                "same.webp",
            ],
        );
        image_publication::assert_json(&webp);
        let cross_format = run(
            root.path(),
            &[
                "image",
                "pixel-diff",
                "original.png",
                "same.webp",
                "--format",
                "png",
                "--rebuilt-format",
                "webp",
            ],
        );
        assert!(cross_format.status.success(), "{cross_format:?}");
        let comparison = report(&cross_format);
        assert_eq!(
            comparison["conversion"]["measurement"]["rebuilt"]["format"],
            "webp"
        );
        assert_eq!(
            comparison["conversion"]["measurement"]["overall_difference_pct"],
            0.0
        );
    }

    #[test]
    fn palette_clusters_quantized_neighbors_and_refuses_outside_region() {
        let root = image_publication::tempdir();
        png(
            &root.path().join("input.png"),
            4,
            1,
            &[32, 0, 0, 255, 32, 0, 0, 255, 48, 0, 0, 255, 0, 0, 0, 0],
        );
        let base = ["image", "dominant-colors", "input.png", "--format", "png"];
        let output = run(root.path(), &base);
        assert!(output.status.success(), "{output:?}");
        let value = report(&output);
        assert_eq!(
            value["conversion"]["measurement"]["colors"],
            json!([
                {"hex":"#280808","pixels":3,"percentage":75.0},
                {"hex":"#F8F8F8","pixels":1,"percentage":25.0}
            ])
        );
        assert_eq!(value["outputs"], json!([]));
        let mut args = base.to_vec();
        args.extend(["--region", "3,0,4,1"]);
        assert_eq!(
            report(&run(root.path(), &args))["conversion"]["measurement"]["sampled_pixels"],
            1
        );
        *args.last_mut().unwrap() = "3,0,5,1";
        let outside = run(root.path(), &args);
        assert_eq!(outside.status.code(), Some(2));
        assert_eq!(
            report(&outside)["diagnostics"][0]["code"],
            "image_region_out_of_bounds"
        );
        std::fs::write(root.path().join("input.png"), b"not a PNG").unwrap();
        assert!(!run(root.path(), &base).status.success());
    }

    #[test]
    fn size_mismatch_requires_explicit_resampling_and_jpeg_orientation_is_applied() {
        let root = image_publication::tempdir();
        png(
            &root.path().join("a.png"),
            2,
            1,
            &[0, 0, 0, 255, 0, 0, 0, 255],
        );
        png(&root.path().join("b.png"), 1, 1, &[0, 0, 0, 255]);
        let mut args = vec![
            "image",
            "pixel-diff",
            "a.png",
            "b.png",
            "--format",
            "png",
            "--rebuilt-format",
            "png",
        ];
        let output = run(root.path(), &args);
        assert_eq!(output.status.code(), Some(2));
        assert_eq!(
            report(&output)["diagnostics"][0]["code"],
            "image_dimension_mismatch"
        );
        args.push("--resize-rebuilt");
        let resized = run(root.path(), &args);
        assert!(resized.status.success(), "{resized:?}");
        let receipt = report(&resized);
        assert_eq!(receipt["conversion"]["measurement"]["scaled"], true);
        assert_eq!(
            receipt["conversion"]["measurement"]["overall_difference_pct"],
            0.0
        );
        assert_eq!(receipt["losses"][0]["code"], "rebuilt_image_resampled");
        assert!(receipt["conversion"]["comparison_profile"].is_null());

        args.pop();
        args.extend(["--comparison-profile", "miwork"]);
        let profiled = run(root.path(), &args);
        assert!(profiled.status.success(), "{profiled:?}");
        let profiled = report(&profiled);
        assert_eq!(profiled["conversion"]["comparison_profile"], "miwork");
        assert_eq!(
            profiled["conversion"]["measurement"],
            receipt["conversion"]["measurement"]
        );
        assert_eq!(profiled["losses"], receipt["losses"]);

        let samples = vec![255; 4096 * 4];
        png(&root.path().join("a.png"), 1, 4096, &samples);
        png(&root.path().join("b.png"), 4096, 1, &samples);
        let over_budget = run(root.path(), &args);
        assert_eq!(over_budget.status.code(), Some(4));
        let failure = report(&over_budget);
        assert_eq!(failure["diagnostics"][0]["code"], "security_rejected");
        assert!(failure["diagnostics"][0]["message"]
            .as_str()
            .unwrap()
            .contains("intermediate"));

        std::fs::write(
            root.path().join("oriented.jpg"),
            include_bytes!("fixtures/geometry/orientation6.jpg"),
        )
        .unwrap();
        let info = report(&run(
            root.path(),
            &["image", "info", "oriented.jpg", "--format", "jpeg"],
        ));
        let output = run(
            root.path(),
            &[
                "image",
                "dominant-colors",
                "oriented.jpg",
                "--format",
                "jpeg",
            ],
        );
        assert!(output.status.success(), "{output:?}");
        let value = report(&output);
        let image = &value["conversion"]["measurement"]["image"];
        assert_eq!(image["width"], info["image"]["height"]);
        assert_eq!(image["height"], info["image"]["width"]);
    }

    #[test]
    fn measured_crop_clips_zooms_and_publishes_normalized_pixels() {
        let root = image_publication::tempdir();
        let original = root.path().join("input.png");
        png(&original, 2, 1, &[0, 40, 70, 0, 255, 0, 0, 255]);
        let before = std::fs::read(&original).unwrap();
        let mut args = vec![
            "image",
            "measure-crop",
            "input.png",
            "--format",
            "png",
            "--region",
            "-1,0,1,1",
            "--output-root",
            root.path().to_str().unwrap(),
            "--output",
            "crop.png",
        ];
        let output = run(root.path(), &args);
        let receipt = report(&output);
        let crop = root.path().join("crop.png");
        if cfg!(target_os = "linux") && receipt["diagnostics"][0]["code"] == "output_unsupported" {
            assert_ne!(
                std::env::var("FILEFORGE_REQUIRE_ATOMIC_OUTPUT").as_deref(),
                Ok("1")
            );
            assert!(!crop.exists());
            return;
        }
        assert_eq!(
            output.status.code(),
            Some(if cfg!(target_os = "linux") { 0 } else { 1 })
        );
        assert_eq!(receipt["publication"]["published"], true);
        assert_eq!(
            receipt["input"]["sha256"],
            fileforge_core::sha256_bytes(&before)
        );
        let measurement = &receipt["conversion"]["measurement"];
        assert_eq!(
            measurement["requested_region"],
            json!({"x1":-1,"y1":0,"x2":1,"y2":1})
        );
        assert_eq!(
            measurement["applied_region"],
            json!({"x1":0,"y1":0,"x2":1,"y2":1})
        );
        assert_eq!(measurement["clamped"], true);
        assert_eq!(measurement["scale"], 1);
        assert_eq!(receipt["losses"], json!([]));

        let cropped_bytes = std::fs::read(&crop).unwrap();
        assert_eq!(
            receipt["publication"]["sha256"],
            fileforge_core::sha256_bytes(&cropped_bytes)
        );
        let decoder = png::Decoder::new(std::io::Cursor::new(&cropped_bytes));
        let mut reader = decoder.read_info().unwrap();
        let mut samples = vec![0; reader.output_buffer_size().unwrap()];
        let frame = reader.next_frame(&mut samples).unwrap();
        assert_eq!((frame.width, frame.height), (1, 1));
        assert_eq!(samples, [255, 255, 255]);
        assert_eq!(
            report(&run(root.path(), &args))["diagnostics"][0]["code"],
            "output_exists"
        );
        assert_eq!(std::fs::read(&crop).unwrap(), cropped_bytes);
        assert_eq!(std::fs::read(&original).unwrap(), before);

        *args.last_mut().unwrap() = "zoom.png";
        args.extend(["--scale", "2"]);
        let zoomed = report(&run(root.path(), &args));
        assert_eq!(zoomed["publication"]["published"], true);
        let measurement = &zoomed["conversion"]["measurement"];
        assert_eq!(
            (
                measurement["width"].as_u64(),
                measurement["height"].as_u64()
            ),
            (Some(2), Some(2))
        );
        assert_eq!(zoomed["losses"][0]["code"], "crop_image_resampled");
    }

    #[test]
    fn measured_crop_rejects_empty_and_oversized_output() {
        let root = image_publication::tempdir();
        png(&root.path().join("wide.png"), 513, 1, &vec![255; 513 * 4]);
        let mut args = [
            "image",
            "measure-crop",
            "wide.png",
            "--format",
            "png",
            "--scale",
            "8",
            "--output-root",
            root.path().to_str().unwrap(),
            "--output",
            "none.png",
            "--region",
            "0,0,513,1",
        ];
        let oversized = run(root.path(), &args);
        assert_eq!(oversized.status.code(), Some(4));
        assert_eq!(
            report(&oversized)["diagnostics"][0]["code"],
            "security_rejected"
        );
        *args.last_mut().unwrap() = "999,0,1000,1";
        let outside = run(root.path(), &args);
        assert_eq!(outside.status.code(), Some(2));
        assert_eq!(
            report(&outside)["diagnostics"][0]["code"],
            "image_region_out_of_bounds"
        );
        assert!(!root.path().join("none.png").exists());
    }
}
