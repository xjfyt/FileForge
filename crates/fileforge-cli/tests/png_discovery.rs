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
    let help = Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .args(["image", "--help"])
        .output()
        .unwrap();
    assert_eq!(help.status.success(), cfg!(feature = "image-processing"));
}
