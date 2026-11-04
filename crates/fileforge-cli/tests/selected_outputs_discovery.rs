use std::process::{Command, Output};
fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .args(args)
        .output()
        .unwrap()
}
fn json(out: &Output) -> serde_json::Value {
    serde_json::from_slice(&out.stdout).unwrap()
}
#[test]
fn pptx_selected_output_capabilities_are_text_only_and_disclose_omissions() {
    let out = run(&["--json", "capabilities"]);
    assert!(out.status.success());
    let caps = json(&out);
    let selected = &caps["pptx_selected_output"];
    assert_eq!(selected["targets"], serde_json::json!(["text"]));
    assert_eq!(selected["command"], "extract --format pptx --to text");
    assert_eq!(selected["markdown_supported"], false);
    assert_eq!(selected["rendering_performed"], false);
    assert_eq!(selected["complete_presentation_content"], false);
    assert_eq!(selected["includes_hidden_and_blank_slides"], true);
    assert_eq!(selected["default_without_to"], "full_extraction_report");
    assert!(selected["omitted_metadata"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v == "picture_names_titles_and_alt_descriptions"));
    assert_eq!(selected["raw_warnings_and_digest"], "stderr");
    assert_eq!(selected["json_fields"]["text"], "text");
    assert_eq!(selected["max_output_bytes"], 8 * 1024 * 1024);
    assert_eq!(selected["max_json_bytes"], 16 * 1024 * 1024);
    assert_eq!(selected["optional_file_output"]["content_in_report"], false);
    assert_eq!(
        selected["optional_file_output"]["policy"],
        "same_as_file_publication"
    );
    assert!(caps["file_publication"]["commands"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v == "extract --format pptx --to text"));
    assert_eq!(
        caps["docx_selected_output"]["targets"],
        serde_json::json!(["text", "md"])
    );
    assert!(caps["conversions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|route| route["from"] == serde_json::json!(["pptx"])
            && route["to"] == serde_json::json!(["md"])
            && route["prompt_injection_sanitized"] == false));
    let formats = json(&run(&["--json", "formats"]));
    assert_eq!(
        formats["pptx_conversion_output"],
        serde_json::json!(["html", "md"])
    );
    assert_eq!(formats["pptx_output_targets"], serde_json::json!(["text"]));
    assert_eq!(
        formats["pptx_output_command"],
        "extract --format pptx --to text"
    );
    assert_eq!(
        formats["docx_output_targets"],
        serde_json::json!(["text", "md"])
    );
}
#[test]
fn human_discovery_distinguishes_pptx_markdown_conversion_from_text_extraction() {
    for command in ["capabilities", "formats"] {
        let out = run(&[command]);
        assert!(out.status.success());
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(text.contains("--to text"));
        assert!(text.contains("generated slide/picture markers"));
        assert!(text.contains("metadata-only receipts"));
        assert!(text.contains("PPTX Markdown"));
        assert!(text.contains("convert --format pptx --to md"));
    }
    let out = run(&["extract", "--help"]);
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("PPTX: slide-local text (--to text only)"));
    assert!(text.contains("PPTX includes hidden/blank slides"));
    assert!(text.contains("no Markdown target"));
    let out = run(&[
        "--json",
        "extract",
        "missing.pptx",
        "--format",
        "pptx",
        "--to",
        "md",
    ]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json(&out)["diagnostics"][0]["code"], "invalid_arguments");
}
