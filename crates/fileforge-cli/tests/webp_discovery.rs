use std::process::Command;

#[test]
fn webp_capability_matches_compiled_features() {
    let output = Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .args(["--json", "capabilities"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let webp = &value["webp_processing"];
    assert_eq!(webp["available"], cfg!(feature = "image-processing"));
    assert_eq!(webp["native_webp_available"], cfg!(feature = "native-webp"));
    assert_eq!(webp["backend"], "image-webp 0.2.4 (pure Rust)");
    assert_eq!(
        webp["native_webp_options"]["mode"],
        serde_json::json!(["lossless", "lossy"])
    );
}
