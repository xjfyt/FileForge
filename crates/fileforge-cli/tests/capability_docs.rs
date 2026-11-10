//! Keep the public task guide aligned with actual discovery and probe behavior.
use serde_json::Value;
use std::collections::BTreeSet;
use std::process::Command;

const GUIDE: &str = include_str!("../../../docs/capabilities.md");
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
    assert_eq!(
        documented("render", true),
        advertised(&caps["rendering"]["backends"], Some("name"))
    );
    assert_eq!(
        documented("reformat", true),
        advertised(&caps["reformat"]["routes"], Some("backend"))
    );
    assert_eq!(
        caps["workflow_routing"]["document_page_images_or_pdf"],
        "render"
    );
    assert_eq!(caps["rendering"]["page_selection"]["default"], "all");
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
