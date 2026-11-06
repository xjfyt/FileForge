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
