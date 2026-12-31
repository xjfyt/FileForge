//! Keep the public task guide aligned with actual discovery and probe behavior.
use serde_json::Value;
use std::collections::BTreeSet;
use std::process::Command;

const GUIDE: &str = include_str!("../../../docs/capabilities.md");

#[test]
fn notice_option_matches_the_embedded_distribution() {
    let exe = env!("CARGO_BIN_EXE_fileforge");
    let help = Command::new(exe).arg("--help").output().unwrap();
    assert!(help.status.success());
    let advertised = String::from_utf8(help.stdout)
        .unwrap()
        .contains("--licenses");
    let notices = Command::new(exe).arg("--licenses").output().unwrap();
    match option_env!("FILEFORGE_NOTICES") {
        Some(bundle) => {
            assert!(advertised && notices.status.success());
            assert!(notices.stdout == std::fs::read(bundle).unwrap());
        }
        None => {
            assert!(!advertised && !notices.status.success());
            assert!(notices.stdout.is_empty());
        }
    }
}

fn run(args: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}
fn list(value: &Value) -> Vec<&str> {
    match value {
        Value::String(s) => vec![s.as_str()],
        Value::Array(values) => values.iter().map(|v| v.as_str().unwrap()).collect(),
        _ => panic!("Expected format string or list: {value}"),
    }
}
fn table(name: &str) -> Vec<Vec<&str>> {
    let marker = format!("<!-- capability-table: {name} -->");
    let (_, section) = GUIDE.split_once(&marker).expect("missing capability table");
    section
        .trim_start()
        .lines()
        .take_while(|line| line.starts_with('|'))
        .skip(2)
        .map(|line| line.trim_matches('|').split('|').map(str::trim).collect())
        .collect()
}
fn documented(name: &str, backend: bool) -> BTreeSet<String> {
    let mut routes = BTreeSet::new();
    for columns in table(name) {
        let offset = usize::from(backend);
        let prefix = if backend { columns[0] } else { "" };
        for from in columns[offset].split(',').map(str::trim) {
            for to in columns[offset + 1].split(',').map(str::trim) {
                assert!(
                    routes.insert(format!("{prefix}:{from}>{to}")),
                    "duplicate documented route"
                );
            }
        }
    }
    routes
}
fn advertised(rows: &Value, backend_key: Option<&str>) -> BTreeSet<String> {
    let mut routes = BTreeSet::new();
    for row in rows.as_array().unwrap() {
        let prefix = backend_key.map_or("", |key| row[key].as_str().unwrap());
        for from in list(&row["from"]) {
            for to in list(&row["to"]) {
                routes.insert(format!("{prefix}:{from}>{to}"));
            }
        }
    }
    routes
}
#[test]
fn task_guide_has_exact_native_conversion_and_verification_routes() {
    let caps = run(&["--json", "capabilities"]);
    let expected = documented("convert", false);
    assert_eq!(expected.len(), 19);
    assert_eq!(expected, advertised(&caps["conversions"], None));
    assert_eq!(expected, advertised(&caps["verification"]["routes"], None));
}
#[test]
fn task_guide_has_exact_render_and_reformat_backend_routes() {
    let caps = run(&["--json", "capabilities"]);
    assert_eq!(caps["reformat"]["default_backend"], "native");
    assert_eq!(
        caps["reformat"]["native_document"]["available"],
        cfg!(any(unix, windows))
    );
    assert_eq!(
        documented("render", true),
        advertised(&caps["rendering"]["backends"], Some("name"))
    );
    assert_eq!(
        documented("reformat", true),
        advertised(&caps["reformat"]["routes"], Some("backend"))
    );
    let native_office = &caps["rendering"]["native_office"];
    assert_eq!(
        documented("native-office", true),
        advertised(native_office, Some("name"))
    );
    assert_eq!(
        native_office[0]["available"],
        cfg!(feature = "word-render-native")
    );
    assert_eq!(
        native_office[1]["available"],
        cfg!(feature = "pptx-render-native")
    );
    assert!(native_office[0].get("font_check").is_none());
    let fonts = &native_office[1]["font_check"];
    assert_eq!(fonts["max_missing_families"], 16);
    assert_eq!(fonts["max_family_chars"], 100);
    assert_eq!(fonts["glyph_coverage_checked"], false);
    assert!(GUIDE.contains("font_check"));
    let optional_reformats = &caps["reformat"]["optional_routes"];
    assert_eq!(
        documented("optional-reformat", true),
        advertised(optional_reformats, Some("backend"))
    );
    for route in optional_reformats.as_array().unwrap() {
        let (available, external) = match route["backend"].as_str().unwrap() {
            "onlyoffice" => (cfg!(target_os = "linux"), true),
            "wordcraft-native" => (cfg!(feature = "word-render-native"), false),
            "html-native" => (cfg!(feature = "html-word-native"), false),
            "native" => {
                assert!(route["required_flag"].is_null());
                (cfg!(any(unix, windows)), false)
            }
            backend => panic!("Unexpected backend: {backend}"),
        };
        assert_eq!(route["available"], available);
        assert_eq!(route["external_processes"], external);
    }
    assert_eq!(
        caps["workflow_routing"]["document_page_images_or_pdf"],
        "render"
    );
    assert_eq!(caps["rendering"]["page_selection"]["default"], "all");
    let native_pdf = &caps["rendering"]["native_pdf"];
    for key in ["pdf_box_units_flag", "max_source_pages_flag"] {
        assert!(GUIDE.contains(native_pdf[key].as_str().unwrap()));
    }
    let office_hayro = &native_pdf["office_exports"];
    assert_eq!(
        office_hayro["available"],
        cfg!(feature = "pdf-render-native")
    );
    assert_eq!(office_hayro["rasterizer_flag"], "--rasterizer");
    assert_eq!(office_hayro["rasterizer"], "hayro");
    assert_eq!(office_hayro["requires_poppler"], false);
    assert!(GUIDE.contains("--rasterizer hayro"));
    let sheets = &caps["rendering"]["spreadsheet_whole_sheet"];
    assert_eq!(sheets["flag"], "--whole-sheet");
    assert_eq!(list(&sheets["from"]), ["xls", "xlsx", "ods"]);
    assert_eq!(sheets["includes_hidden_sheets"], true);
    assert!(GUIDE.contains("--whole-sheet"));
    assert_eq!(
        caps["workflow_routing"]["original_embedded_image"],
        "extract-image"
    );
}
#[test]
fn format_discovery_includes_actual_non_ooxml_probe_results() {
    let formats = run(&["formats", "--json"]);
    let declared = list(&formats["detection"]);
    let dir = tempfile::tempdir().unwrap();
    for (label, bytes) in [
        ("ole2", b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1".as_slice()),
        (
            "rtf",
            include_bytes!("fixtures/markup/letter.rtf").as_slice(),
        ),
        (
            "odf",
            include_bytes!("fixtures/markup/report.odt").as_slice(),
        ),
        (
            "epub",
            include_bytes!("fixtures/markup/book.epub").as_slice(),
        ),
    ] {
        std::fs::write(dir.path().join("sample"), bytes).unwrap();
        let report = run(&[
            "--root",
            dir.path().to_str().unwrap(),
            "--json",
            "inspect",
            "sample",
        ]);
        assert_eq!(report["input"]["detected_format"], label);
        assert!(
            declared.contains(&label),
            "{label} is implemented but absent from discovery"
        );
    }
    assert_eq!(
        formats["conversion_targets_scope"],
        "convert_only_not_render_reformat_or_image"
    );
    let caps = run(&["--json", "capabilities"]);
    for field in ["notices", "losses", "warnings", "diagnostics"] {
        assert!(list(&caps["document"]["envelope"]).contains(&field));
    }
}

#[test]
fn docx_revision_views_are_explicit_body_only_projections() {
    let caps = run(&["--json", "capabilities"]);
    let body = &caps["document"]["docx_body"];
    assert_eq!(body["flag"], "--docx-body");
    assert_eq!(body["requires_json"], true);
    let view = &body["revision_view"];
    assert_eq!(view["flag"], "--revision-view");
    assert_eq!(list(&view["values"]), ["accepted", "rejected"]);
    assert_eq!(view["default"], false);
    assert_eq!(
        view["scope"],
        "simple_inline_w_ins_w_del_in_body_paragraphs"
    );
    assert_eq!(view["unsupported_revisions"], "fail_entire_extraction");
    assert_eq!(view["result_field"], "revision_view");
    assert_eq!(view["writes_source"], false);
    let help = Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .args(["document", "--help"])
        .output()
        .unwrap();
    assert!(help.status.success());
    let text = String::from_utf8(help.stdout).unwrap();
    for term in ["--docx-body", "--revision-view", "accepted", "rejected"] {
        assert!(text.contains(term) && GUIDE.contains(term), "{term}");
    }
}

#[test]
fn pdf_markdown_and_ruled_tables_have_separate_discovered_routes() {
    let caps = run(&["--json", "capabilities"]);
    let formats = run(&["--json", "formats"]);
    assert_eq!(caps["pdf_extraction"], formats["pdf_extraction"]);
    assert_eq!(
        list(&caps["pdf_extraction"]["output_targets"]),
        ["text", "md"]
    );
    assert_eq!(caps["pdf_extraction"]["tables"]["flag"], "--pdf-tables");
    assert_eq!(caps["pdf_extraction"]["tables"]["requires_json"], true);
    assert_eq!(
        caps["pdf_extraction"]["tables"]["single_row_painted_cells"],
        true
    );
    assert_eq!(caps["pdf_extraction"]["tables"]["external_engine"], false);
    assert_eq!(
        caps["workflow_routing"]["pdf_markdown"],
        "extract --format pdf --to md"
    );
    assert!(GUIDE.contains("extract --format pdf --to md"));
    assert!(GUIDE.contains("--pdf-tables"));
}

#[test]
fn agent_document_routes_have_capability_and_help_entries() {
    let caps = run(&["--json", "capabilities"]);
    for (key, command) in [
        ("document_metadata", "document-info"),
        ("docx_outline", "document-outline"),
        ("docx_body_blocks", "document-blocks"),
        ("batch_stored_document_text", "batch-document"),
        ("batch_pdf_page_images", "batch-render"),
        ("pdf_selected_pages_artifact", "pdf-slice"),
        ("pptx_selected_slides_artifact", "pptx-slice"),
        ("pdf_ruled_tables_workbook", "pdf-tables-xlsx"),
        ("xls_builtin_dates", "xls-dates"),
        ("pptx_speaker_notes", "pptx-notes"),
    ] {
        let route = caps["workflow_routing"][key].as_str().unwrap_or_default();
        assert!(route.starts_with(command), "{key}: {route}");
        assert!(
            GUIDE.contains(command),
            "missing documented route {command}"
        );
        let help = Command::new(env!("CARGO_BIN_EXE_fileforge"))
            .args([command, "--help"])
            .output()
            .unwrap();
        assert!(help.status.success(), "{command}: {:?}", help.stderr);
    }
    let native_batch = &caps["batch_render"]["native_pdf"];
    assert_eq!(
        native_batch["available"],
        cfg!(feature = "pdf-render-native")
    );
    assert_eq!(native_batch["backend_flag"], "--backend");
    assert_eq!(list(&native_batch["requires"]), ["--pages", "--output-dir"]);
    assert!(GUIDE.contains("batch-render --backend hayro"));
    let subset = &caps["pptx_slice"];
    assert_eq!(subset["command"], "pptx-slice");
    assert_eq!(subset["external_processes"], false);
    assert_eq!(subset["order"], "source_slide_order");
    assert_eq!(list(&subset["requires"]), ["--slides", "--output-dir"]);
    assert_eq!(caps["engine_preflight"]["command"], "engine-preflight");
    assert!(GUIDE.contains("engine-preflight"));
    assert_eq!(caps["office_inventory"]["command"], "office-inventory");
    assert!(GUIDE.contains("office-inventory"));
    assert_eq!(
        caps["office_inventory"]["xlsx_defined_names"]["flag"],
        "--include-defined-names"
    );
    assert_eq!(
        caps["office_inventory"]["xlsx_defined_names"]["default"],
        false
    );
    assert!(GUIDE.contains("--include-defined-names"));
    assert_eq!(
        caps["xlsx_named_range"]["command"],
        "extract --format xlsx --name"
    );
    assert!(GUIDE.contains("extract --format xlsx --name"));
    assert_eq!(caps["xlsx_named_range"]["source_sha256"], true);
    assert_eq!(
        caps["xlsx_named_range"]["cell_pagination"]["max_cells"],
        2000
    );
    assert_eq!(
        caps["xlsx_named_range"]["cell_pagination"]["scope"],
        "selected_sparse_cells"
    );
    assert_eq!(
        caps["xlsx_named_range"]["cell_pagination"]["output_only"],
        true
    );
    assert!(GUIDE.contains("--max-cells"));
    let batch = &caps["xlsx_named_range"]["cell_pagination"]["batch"];
    assert_eq!(batch["pages_flag"], "--cell-pages");
    assert_eq!(batch["workbook_validations"], 1);
    assert_eq!(batch["max_pages"], 8);
    assert_eq!(batch["max_requested_cells"], 8000);
    assert!(GUIDE.contains("--cell-pages"));
    assert_eq!(
        caps["xlsx_named_range"]["expected_source_sha256_flag"],
        "--expect-sha256"
    );
    let slides = &caps["document"]["pptx_speaker_notes"]["slide_selection"];
    assert_eq!(slides["flag"], "--slides");
    assert_eq!(slides["index_base"], 1);
    assert_eq!(slides["source_count_field"], "source_slide_count");
    assert_eq!(
        slides["scope"],
        "output_only_after_full_presentation_admission"
    );
    let help = Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .args(["document", "--help"])
        .output()
        .unwrap();
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("--slides"));
    assert!(GUIDE.contains("--slides 1,3-5"));
    assert_eq!(caps["rendering"]["max_source_pdf_pages"], 5000);
    assert_eq!(caps["rendering"]["max_selected_pages"], 256);
}
