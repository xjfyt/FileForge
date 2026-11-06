use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn merged_cells_are_an_explicit_full_report_option() {
    let output = run(&["--json", "capabilities"]);
    assert!(output.status.success());
    let caps: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let merges = &caps["docx_merged_cells"];
    assert_eq!(merges["default"], false);
    assert_eq!(merges["full_report_only"], true);
    assert_eq!(merges["markdown_renders_spans"], false);
    assert_eq!(merges["cell_budget"], "expanded_grid_positions");
    let output = run(&["extract", "--help"]);
    assert!(output.status.success());
    assert!(String::from_utf8(output.stdout)
        .unwrap()
        .contains("--include-merged-cells"));
}

#[test]
fn merged_cell_option_conflicts_are_checked_before_opening_input() {
    for tail in [
        vec!["--format", "docx", "--to", "text"],
        vec!["--format", "docx", "--to", "md"],
        vec!["--format", "docx", "--include-pictures"],
        vec!["--format", "docx", "--include-headers-footers"],
        vec!["--format", "pptx"],
    ] {
        let mut args = vec![
            "--json",
            "extract",
            "missing.docx",
            "--include-merged-cells",
        ];
        args.extend(tail);
        let output = run(&args);
        assert_eq!(output.status.code(), Some(2));
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["diagnostics"][0]["code"], "invalid_arguments");
    }
}
