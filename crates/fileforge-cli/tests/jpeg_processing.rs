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
    let dir = image_publication::tempdir();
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
    image_publication::assert_json(&out);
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
    image_publication::assert_rejected(&run(dir.path(), &args));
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
    image_publication::assert_json(&out);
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
    image_publication::assert_rejected(&out);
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
    image_publication::assert_rejected(&out);
    assert!(!dir.path().join("wrong.png").exists());
    assert_eq!(
        std::fs::read(dir.path().join("source.png")).unwrap(),
        SAMPLE
    );
}

#[test]
fn transcode_reports_only_actual_jpeg_exif_and_comment_removal() {
    use fileforge_core::jpeg_processing::{self as jpeg, Format, Options, Sampling};
    let dir = image_publication::tempdir();
    let root = dir.path().to_str().unwrap();
    std::fs::write(dir.path().join("seed.png"), SAMPLE).unwrap();
    let policy = fileforge_core::Policy::new(dir.path(), 8 * 1024 * 1024).unwrap();
    let clean = jpeg::transcode(
        &policy,
        Path::new("seed.png"),
        Options {
            source: Format::Png,
            target: Format::Jpeg,
            quality: Some(90),
            sampling: Some(Sampling::S444),
            background: Some([255; 3]),
            webp: None,
        },
    )
    .unwrap()
    .bytes;
    fn segment(source: &[u8], marker: u8, payload: &[u8]) -> Vec<u8> {
        let mut bytes = source[..2].to_vec();
        bytes.extend([0xff, marker]);
        bytes.extend(((payload.len() + 2) as u16).to_be_bytes());
        bytes.extend(payload);
        bytes.extend(&source[2..]);
        bytes
    }
    // Ordinary little-endian TIFF with a single identity orientation tag.
    let exif = b"Exif\0\0II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x01\0\0\0\0\0\0\0";
    let tagged = segment(&clean, 0xe1, exif);
    let comments = segment(&clean, 0xfe, b"private-jpeg-comment-marker");
    let both = segment(&tagged, 0xfe, b"private-jpeg-comment-marker");
    for (name, bytes, has_exif, comment_count) in [
        ("clean.jpg", &clean, false, 0),
        ("identity.jpg", &tagged, true, 0),
        ("comments.jpg", &comments, false, 1),
        ("both.jpg", &both, true, 1),
    ] {
        std::fs::write(dir.path().join(name), bytes).unwrap();
        for target in ["png", "webp", "jpeg"] {
            let leaf = format!("{name}.{target}");
            let mut args = vec![
                "--json",
                "image",
                "transcode",
                name,
                "--format",
                "jpeg",
                "--to",
                target,
                "--output-root",
                root,
                "--output",
                &leaf,
            ];
            if target == "jpeg" {
                args.extend(["--quality", "90", "--sampling", "s444"]);
            }
            let out = run(dir.path(), &args);
            image_publication::assert_json(&out);
            assert!(
                out.stdout.len() <= 64 * 1024,
                "existing report budget must hold"
            );
            let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            let losses = value["losses"].as_array().unwrap();
            assert_eq!(
                losses
                    .iter()
                    .filter(|l| l["code"] == "jpeg_exif_removed")
                    .count(),
                usize::from(has_exif)
            );
            assert_eq!(
                losses
                    .iter()
                    .filter(|l| l["code"] == "jpeg_comments_removed")
                    .count(),
                usize::from(comment_count > 0)
            );
            let metadata = &value["conversion"]["image"];
            if has_exif || comment_count > 0 {
                assert_eq!(metadata["jpeg_metadata_removed"]["exif_removed"], has_exif);
                assert_eq!(
                    metadata["jpeg_metadata_removed"]["comment_segments_removed"],
                    comment_count
                );
            } else {
                assert!(metadata.get("jpeg_metadata_removed").is_none());
                if target != "jpeg" {
                    assert!(losses.is_empty());
                }
            }
            assert!(!String::from_utf8_lossy(&out.stdout).contains("private-jpeg-comment-marker"));
            assert_eq!(metadata["sanitized"], false);
        }
        assert_eq!(std::fs::read(dir.path().join(name)).unwrap(), *bytes);
    }
    // The bounded target-size path must carry the selected transcode's loss evidence.
    let out = run(
        dir.path(),
        &[
            "--json",
            "image",
            "transcode",
            "both.jpg",
            "--format",
            "jpeg",
            "--to",
            "jpeg",
            "--quality",
            "90",
            "--sampling",
            "s444",
            "--target-bytes",
            "100000",
            "--min-quality",
            "80",
            "--output-root",
            root,
            "--output",
            "target.jpg",
        ],
    );
    image_publication::assert_json(&out);
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    for code in ["jpeg_exif_removed", "jpeg_comments_removed"] {
        assert!(value["losses"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["code"] == code));
    }
    assert!(!value.to_string().contains("private-jpeg-comment-marker"));
}
