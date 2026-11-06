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
    assert_eq!(v["jpeg_processing"]["max_pixels"], 12 * 1024 * 1024);
    assert_eq!(v["jpeg_processing"]["max_scans"], 16);
    assert_eq!(
        v["jpeg_processing"]["max_coefficient_storage_bytes"],
        80 * 1024 * 1024
    );
    assert_eq!(
        v["jpeg_processing"]["max_scan_coefficient_work"],
        192 * 1024 * 1024
    );
    assert_eq!(
        v["jpeg_processing"]["max_estimated_working_bytes"],
        224 * 1024 * 1024
    );
    assert_eq!(v["jpeg_processing"]["max_output_bytes"], 8 * 1024 * 1024);
    assert_eq!(v["png_processing"]["max_pixels"], 4 * 1024 * 1024);
    assert_eq!(v["png_processing"]["resize"], true);
    assert_eq!(
        v["jpeg_processing"]["jpeg_to_webp_max_pixels"],
        12 * 1024 * 1024
    );
    assert_eq!(v["webp_processing"]["max_pixels"], 12 * 1024 * 1024);
}
