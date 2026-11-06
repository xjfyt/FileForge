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
