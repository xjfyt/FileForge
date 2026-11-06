use std::process::Command;
#[test]
fn jpeg_capability_matches_compiled_feature() {
    let out = Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .args(["--json", "capabilities"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        v["jpeg_processing"]["available"],
        cfg!(feature = "image-processing")
    );
    assert_eq!(v["jpeg_processing"]["color_management"], false);
}
