use std::process::Command;
#[test]
fn docx_selected_output_discovery_is_precise() {
    let output = Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .args(["--json", "capabilities"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let scope = &value["docx_selected_output"];
    assert_eq!(scope["targets"], serde_json::json!(["text", "md"]));
    assert_eq!(scope["default_without_to"], "full_extraction_report");
    assert_eq!(scope["rendering_performed"], false);
    assert_eq!(scope["generated_list_labels"], false);
    assert_eq!(scope["effective_styles_computed"], false);
    assert_eq!(scope["max_output_bytes"], 8 * 1024 * 1024);
    assert_eq!(scope["max_json_bytes"], 16 * 1024 * 1024);
    assert_eq!(scope["json_fields"]["md"], "markdown");
    assert_eq!(scope["optional_file_output"]["content_in_report"], false);
    assert_eq!(scope["optional_file_output"]["requires_to"], true);
    assert_eq!(
        scope["optional_file_output"]["metadata_field"],
        "conversion"
    );
    assert!(value["file_publication"]["commands"]
        .as_array()
        .unwrap()
        .contains(&serde_json::json!("extract --format docx --to text|md")));
    let output = Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .args(["--json", "formats"])
        .output()
        .unwrap();
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        value["docx_output_targets"],
        serde_json::json!(["text", "md"])
    );
    assert_eq!(value["docx_conversion_output"], serde_json::json!(["html"]));
    // Text/Markdown remain extraction targets; DOCX conversion is HTML only.
    assert_eq!(
        value["conversion_input"],
        serde_json::json!(["text", "csv", "tsv", "xlsx", "docx", "pptx"])
    );
}
#[test]
fn docx_output_help_discloses_omissions_and_durability() {
    let output = Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .args(["extract", "--help"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    for phrase in [
        "--to",
        "text, md",
        "Omits blocks",
        "no Word rendering",
        "SHA-256",
        "published_not_durable returns exit 1",
    ] {
        assert!(text.contains(phrase), "{phrase}: {text}");
    }
}
