#![cfg(any(unix, windows))]
use std::process::{Command, Output};
fn run(root: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .arg("--root")
        .arg(root)
        .args(args)
        .output()
        .unwrap()
}
fn json(out: &Output) -> serde_json::Value {
    serde_json::from_slice(&out.stdout).unwrap()
}
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}
const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const OFFICE_REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const TYPES: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const BOOK_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml";
const SHEET_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml";

fn archive(parts: &[(String, String)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut directory = Vec::new();
    for (name, text) in parts {
        let bytes = text.as_bytes();
        let offset = out.len();
        let data = bytes.to_vec();
        let mut local = vec![0u8; 30];
        local[..4].copy_from_slice(b"PK\x03\x04");
        local[8..10].copy_from_slice(&0u16.to_le_bytes());
        local[14..18].copy_from_slice(&crc32(bytes).to_le_bytes());
        local[18..22].copy_from_slice(&(data.len() as u32).to_le_bytes());
        local[22..26].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
        local[26..28].copy_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend(&local);
        out.extend(name.as_bytes());
        out.extend(&data);
        let mut central = vec![0u8; 46];
        central[..4].copy_from_slice(b"PK\x01\x02");
        central[10..12].copy_from_slice(&local[8..10]);
        central[16..28].copy_from_slice(&local[14..26]);
        central[28..30].copy_from_slice(&(name.len() as u16).to_le_bytes());
        central[42..46].copy_from_slice(&(offset as u32).to_le_bytes());
        directory.extend(central);
        directory.extend(name.as_bytes());
    }
    let mut end = vec![0u8; 22];
    end[..4].copy_from_slice(b"PK\x05\x06");
    end[8..10].copy_from_slice(&(parts.len() as u16).to_le_bytes());
    end[10..12].copy_from_slice(&(parts.len() as u16).to_le_bytes());
    end[12..16].copy_from_slice(&(directory.len() as u32).to_le_bytes());
    end[16..20].copy_from_slice(&(out.len() as u32).to_le_bytes());
    out.extend(directory);
    out.extend(end);
    out
}
fn fixture(cells: &str) -> Vec<(String, String)> {
    vec![
        (
            "[Content_Types].xml".into(),
            format!(
                r#"<Types xmlns="{TYPES}"><Override PartName="/xl/workbook.xml" ContentType="{BOOK_TYPE}"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="{SHEET_TYPE}"/></Types>"#
            ),
        ),
        (
            "_rels/.rels".into(),
            format!(
                r#"<Relationships xmlns="{REL}"><Relationship Id="book" Type="{OFFICE_REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#
            ),
        ),
        (
            "xl/workbook.xml".into(),
            format!(
                r#"<workbook xmlns="{MAIN}" xmlns:r="{OFFICE_REL}"><workbookPr date1904="1"/><sheets><sheet name="雪" sheetId="1" state="hidden" r:id="sheet"/></sheets></workbook>"#
            ),
        ),
        (
            "xl/_rels/workbook.xml.rels".into(),
            format!(
                r#"<Relationships xmlns="{REL}"><Relationship Id="sheet" Type="{OFFICE_REL}/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#
            ),
        ),
        (
            "xl/worksheets/sheet1.xml".into(),
            format!(
                r#"<worksheet xmlns="{MAIN}"><dimension ref="A1:XFD1048576"/><sheetData>{cells}</sheetData></worksheet>"#
            ),
        ),
    ]
}

#[test]
fn inventory_preserves_workbook_order_and_skips_worksheet_payloads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("book.xlsx");
    let mut parts =
        fixture(r#"<row r="1"><c r="A1" t="inlineStr"><is><t>UNREAD_CELL</t></is></c></row>"#);
    let (mut content_types, mut relations) = (String::new(), String::new());
    for number in [2, 3] {
        content_types.push_str(&format!(
            r#"<Override PartName="/xl/worksheets/sheet{number}.xml" ContentType="{SHEET_TYPE}"/>"#
        ));
        relations.push_str(&format!(
            r#"<Relationship Id="r{number}" Type="{OFFICE_REL}/worksheet" Target="worksheets/sheet{number}.xml"/>"#
        ));
        parts.push((
            format!("xl/worksheets/sheet{number}.xml"),
            format!(r#"<worksheet xmlns="{MAIN}"><sheetData/></worksheet>"#),
        ));
    }
    parts[0].1 = parts[0]
        .1
        .replace("</Types>", &(content_types + "</Types>"));
    parts[2].1 = parts[2].1.replace("<sheets>", r#"<sheets><sheet name="分析" sheetId="9" r:id="r3" state="veryHidden"/><sheet name="Summary &amp; totals" sheetId="4" r:id="r2"/>"#);
    parts[2].1 = parts[2].1.replace("</workbook>", r#"<definedNames><definedName name="金额">'Summary &amp; totals'!$A$1</definedName><definedName name="金额" localSheetId="0" hidden="1">[Other.xlsx]Data!$B$1</definedName><definedName name="_xlnm.Print_Area" localSheetId="2" hidden="false">'雪'!$A$1:$B$3</definedName></definedNames></workbook>"#);
    parts[3].1 = parts[3]
        .1
        .replace("</Relationships>", &(relations + "</Relationships>"));
    let mut corrupt = archive(&parts);
    let index = corrupt
        .windows(11)
        .position(|part| part == b"UNREAD_CELL")
        .unwrap();
    corrupt[index] = b'X';
    std::fs::write(&path, &corrupt).unwrap();
    let args = [
        "--json",
        "office-inventory",
        "book.xlsx",
        "--format",
        "xlsx",
    ];
    let output = run(dir.path(), &args);
    let value = json(&output);
    assert!(output.status.success(), "{value}");
    let inventory = &value["office_inventory"];
    assert_eq!(inventory["unit_count"], 3);
    assert_eq!(inventory["checked_payloads"], 4);
    assert_eq!(
        inventory["sheets"],
        serde_json::json!([
            {"index": 1, "id": 9, "name": "分析", "visibility": "veryHidden"},
            {"index": 2, "id": 4, "name": "Summary & totals", "visibility": "visible"},
            {"index": 3, "id": 1, "name": "雪", "visibility": "hidden"}
        ])
    );
    assert!(!value.to_string().contains("UNREAD_CELL"));
    assert!(inventory.get("defined_names").is_none());
    let named = run(
        dir.path(),
        &[
            "office-inventory",
            "book.xlsx",
            "--format",
            "xlsx",
            "--include-defined-names",
        ],
    );
    assert!(
        named.status.success(),
        "{}",
        String::from_utf8_lossy(&named.stdout)
    );
    let named = json(&named);
    assert_eq!(
        named["fidelity"],
        "stored_office_directory_and_defined_names"
    );
    let inventory = &named["office_inventory"];
    assert_eq!(inventory["checked_payloads"], 4);
    assert_eq!(
        inventory["defined_names"],
        serde_json::json!([
            {"name": "金额", "expression": "'Summary & totals'!$A$1", "local_sheet_index": null, "hidden": null},
            {"name": "金额", "expression": "[Other.xlsx]Data!$B$1", "local_sheet_index": 1, "hidden": true},
            {"name": "_xlnm.Print_Area", "expression": "'雪'!$A$1:$B$3", "local_sheet_index": 3, "hidden": false}
        ])
    );
    assert!(!run(
        dir.path(),
        &["--json", "extract", "book.xlsx", "--format", "xlsx"]
    )
    .status
    .success());
    assert_eq!(std::fs::read(&path).unwrap(), corrupt);
    parts[3].1 = parts[3]
        .1
        .replace("worksheets/sheet3.xml", "../../outside.xml");
    std::fs::write(&path, archive(&parts)).unwrap();
    assert!(!run(dir.path(), &args).status.success());
}

#[test]
fn defined_name_inventory_is_opt_in_and_rejects_malformed_or_over_budget_declarations() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("names.xlsx");
    let explicit = [
        "office-inventory",
        "names.xlsx",
        "--format",
        "xlsx",
        "--include-defined-names",
    ];
    std::fs::write(&source, archive(&fixture(""))).unwrap();
    let empty = run(dir.path(), &explicit);
    assert!(empty.status.success());
    assert_eq!(
        json(&empty)["office_inventory"]["defined_names"],
        serde_json::json!([])
    );

    for (names, exit_code) in [
        (r#"<definedNames><definedName name="Invalid" localSheetId="1">A1</definedName></definedNames>"#.to_owned(), 2),
        (r#"<definedNames><definedName>A1</definedName></definedNames>"#.to_owned(), 2),
        (r#"<definedNames><definedName name="Invalid" hidden="maybe">A1</definedName></definedNames>"#.to_owned(), 2),
        (r#"<definedNames><definedName name="Invalid"><unexpected/></definedName></definedNames>"#.to_owned(), 2),
        ("<definedNames/><definedNames/>".to_owned(), 2),
        (format!("<definedNames>{}</definedNames>", r#"<definedName name="Repeated">A1</definedName>"#.repeat(513)), 4),
        (format!(r#"<definedNames><definedName name="Big">{}</definedName></definedNames>"#, "a".repeat(16385)), 4),
    ] {
        let mut parts = fixture("");
        parts[2].1 = parts[2].1.replace("</workbook>", &(names + "</workbook>"));
        let bytes = archive(&parts);
        std::fs::write(&source, &bytes).unwrap();
        let output = run(dir.path(), &explicit);
        let report = json(&output);
        assert_eq!(output.status.code(), Some(exit_code), "{report}");
        assert_eq!(report["office_inventory"], serde_json::Value::Null);
        let old = run(dir.path(), &["--json", "office-inventory", "names.xlsx", "--format", "xlsx"]);
        assert!(old.status.success());
        assert!(json(&old)["office_inventory"].get("defined_names").is_none());
        assert_eq!(std::fs::read(&source).unwrap(), bytes);
    }
    let incompatible = run(
        dir.path(),
        &[
            "office-inventory",
            "missing.pptx",
            "--format",
            "pptx",
            "--include-defined-names",
        ],
    );
    assert_eq!(incompatible.status.code(), Some(2));
    assert_eq!(
        json(&incompatible)["diagnostics"][0]["code"],
        "invalid_arguments"
    );
}

#[test]
fn explicit_xlsx_preserves_sparse_cells_and_input() {
    let dir = tempfile::tempdir().unwrap();
    let bytes = archive(&fixture(
        r#"<row r="1"><c r="A1" t="inlineStr"><is><t>雪_x001B_</t></is></c><c r="B1"><f>1+1</f><v>2</v></c><c r="C1"><f>1+2</f></c></row><row r="1048576"><c r="XFD1048576"><v>001.00</v></c></row>"#,
    ));
    std::fs::write(dir.path().join("book.bin"), &bytes).unwrap();
    let output = run(
        dir.path(),
        &["--json", "extract", "book.bin", "--format", "xlsx"],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(output.stderr.is_empty());
    let r = json(&output);
    assert_eq!(r["workbook"]["calculation_performed"], false);
    assert_eq!(r["workbook"]["cached_values_freshness"], "unknown");
    let cells = &r["workbook"]["sheets"][0]["cells"];
    assert_eq!(cells.as_array().unwrap().len(), 4);
    assert_eq!(cells[1]["formula"], "1+1");
    assert_eq!(cells[1]["value"]["value"], "2");
    assert!(cells[2]["value"].is_null());
    assert_eq!(cells[3]["row"], 1048576);
    assert_eq!(cells[3]["column"], 16384);
    assert_eq!(r["outputs"], serde_json::json!([]));
    let human = run(dir.path(), &["extract", "book.bin", "--format", "xlsx"]);
    assert!(human.status.success());
    assert!(!human.stdout.contains(&0x1b));
    assert!(String::from_utf8(human.stdout).unwrap().contains("\\u001b"));
    assert_eq!(std::fs::read(dir.path().join("book.bin")).unwrap(), bytes);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}
#[test]
fn malformed_unsupported_and_security_emit_no_workbook() {
    let dir = tempfile::tempdir().unwrap();
    for (cells, code) in [
        (
            r#"<row r="1"><c r="A1"><v>NaN</v></c></row>"#.to_string(),
            2,
        ),
        (
            r#"<row r="1"><c r="A1"><f t="dataTable">A2</f></c></row>"#.to_string(),
            3,
        ),
        (
            format!(
                r#"<row r="1"><c r="A1" t="inlineStr"><is><t>{}</t></is></c></row>"#,
                "x".repeat(65537)
            ),
            4,
        ),
    ] {
        std::fs::write(dir.path().join("x"), archive(&fixture(&cells))).unwrap();
        let out = run(dir.path(), &["--json", "extract", "x", "--format", "xlsx"]);
        assert_eq!(
            out.status.code(),
            Some(code),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
        assert!(out.stderr.is_empty());
        assert!(json(&out)["workbook"].is_null());
        let human = run(dir.path(), &["extract", "x", "--format", "xlsx"]);
        assert!(human.stdout.is_empty());
        assert!(!human.stderr.is_empty());
    }
    for args in [
        vec!["--json", "extract", "../x", "--format", "xlsx"],
        vec![
            "--json",
            "--max-bytes",
            "1",
            "extract",
            "x",
            "--format",
            "xlsx",
        ],
    ] {
        let out = run(dir.path(), &args);
        assert_eq!(out.status.code(), Some(4));
        assert!(json(&out)["workbook"].is_null());
    }
    let out = run(
        dir.path(),
        &["--json", "extract", "missing", "--format", "xlsx"],
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(json(&out)["workbook"].is_null());
}
#[test]
fn discovery_lists_bounded_xlsx_and_conversion_routes() {
    let dir = tempfile::tempdir().unwrap();
    for cmd in ["formats", "capabilities"] {
        let out = run(dir.path(), &["--json", cmd]);
        assert!(out.status.success());
        assert_eq!(
            json(&out)["extraction_formats"],
            serde_json::json!([
                "text", "csv", "tsv", "xlsx", "docx", "pptx", "pdf", "doc", "xls", "ppt", "odt",
                "ods", "odp", "rtf", "epub"
            ])
        );
    }
    let caps = json(&run(dir.path(), &["--json", "capabilities"]));
    assert_eq!(
        caps["xlsx_extraction_limits"]["max_json_bytes"],
        16 * 1024 * 1024
    );
    assert_eq!(
        caps["conversions"][0]["from"],
        serde_json::json!(["csv", "tsv"])
    );
}
#[cfg(unix)]
#[test]
fn xlsx_rejects_symlink_without_reading_target() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("x"), archive(&fixture(""))).unwrap();
    std::os::unix::fs::symlink("x", dir.path().join("link")).unwrap();
    let out = run(
        dir.path(),
        &["--json", "extract", "link", "--format", "xlsx"],
    );
    assert_eq!(out.status.code(), Some(4));
    assert!(json(&out)["workbook"].is_null());
}

#[test]
fn xlsx_json_expansion_budget_never_emits_partial_workbook() {
    let dir = tempfile::tempdir().unwrap();
    // Small shared-string input expands when reused and JSON-escaped.
    let rows = (1..=500)
        .map(|r| format!(r#"<row r="{r}"><c r="A{r}" t="s"><v>0</v></c></row>"#))
        .collect::<String>();
    let mut parts = fixture(&rows);
    parts[0].1 = parts[0].1.replace("</Types>", r#"<Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/></Types>"#);
    parts[3].1 = parts[3].1.replace("</Relationships>", &format!(r#"<Relationship Id="strings" Type="{OFFICE_REL}/sharedStrings" Target="sharedStrings.xml"/></Relationships>"#));
    parts.push((
        "xl/sharedStrings.xml".into(),
        format!(
            r#"<sst xmlns="{MAIN}"><si><t>{}</t></si></sst>"#,
            "_x001B_".repeat(6000)
        ),
    ));
    std::fs::write(dir.path().join("x"), archive(&parts)).unwrap();
    for json_mode in [true, false] {
        let mut args = vec!["extract", "x", "--format", "xlsx"];
        if json_mode {
            args.insert(0, "--json");
        }
        let out = run(dir.path(), &args);
        assert_eq!(out.status.code(), Some(4));
        assert!(out.stdout.len() < 2048);
        assert!(!out.stdout.contains(&0x1b));
        if json_mode {
            assert_eq!(json(&out)["diagnostics"][0]["code"], "security_rejected");
            assert!(json(&out)["workbook"].is_null());
        }
    }
}

#[test]
fn shared_and_array_formula_metadata_remains_visible_in_both_modes() {
    let dir = tempfile::tempdir().unwrap();
    let cells = r#"<row r="1"><c r="A1"><f t="shared" si="0" ref="A1:B1">C1+1</f><v>2</v></c><c r="B1"><f t="shared" si="0"/><v>3</v></c></row><row r="2"><c r="A2"><f t="array" ref="A2:C2">ROW(A2:C2)</f><v>2</v></c><c r="B2"><v>2</v></c></row>"#;
    std::fs::write(dir.path().join("x"), archive(&fixture(cells))).unwrap();
    for json_mode in [true, false] {
        let mut args = vec!["extract", "x", "--format", "xlsx"];
        if json_mode {
            args.insert(0, "--json");
        }
        let out = run(dir.path(), &args);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
        assert!(out.stderr.is_empty());
        let workbook = if json_mode {
            json(&out)["workbook"].clone()
        } else {
            let text = String::from_utf8(out.stdout).unwrap();
            assert!(text.contains(
                "Shared followers and array members are formula cells even when formula is null"
            ));
            assert!(text.contains("Shared formulas are not translated"));
            serde_json::from_str::<serde_json::Value>(text.lines().last().unwrap()).unwrap()
        };
        let sheet = &workbook["sheets"][0];
        let cells = sheet["cells"].as_array().unwrap();
        assert_eq!(cells.len(), 4); // C2 remains absent, not expanded from array range.
        assert_eq!(cells[0]["formula"], "C1+1");
        assert_eq!(cells[0]["formula_metadata"]["kind"], "shared_anchor");
        assert!(cells[1]["formula"].is_null());
        assert_eq!(cells[1]["formula_metadata"]["kind"], "shared_follower");
        assert_eq!(cells[1]["formula_metadata"]["anchor_column"], 1);
        assert_eq!(
            cells[1]["formula_metadata"]["anchor_precedes_follower"],
            true
        );
        assert_eq!(cells[1]["value"]["value"], "3");
        assert_eq!(cells[2]["formula_metadata"]["kind"], "array_anchor");
        assert!(cells[3]["formula"].is_null());
        assert_eq!(cells[3]["formula_metadata"]["kind"], "array_member");
        assert_eq!(sheet["array_formulas"][0]["range"]["end_column"], 3);
        assert_eq!(workbook["calculation_performed"], false);
    }
}

#[test]
fn discovery_describes_formula_metadata_without_claiming_evaluation() {
    let dir = tempfile::tempdir().unwrap();
    let out = run(dir.path(), &["--json", "capabilities"]);
    let caps = json(&out);
    assert_eq!(
        caps["xlsx_extraction_limits"]["max_shared_formula_groups_per_sheet"],
        1024
    );
    assert_eq!(
        caps["xlsx_extraction_limits"]["max_array_formulas_per_sheet"],
        128
    );
    assert_eq!(
        caps["xlsx_formula_support"]["shared"],
        "anchor_text_and_follower_metadata"
    );
    assert_eq!(
        caps["xlsx_formula_support"]["array"],
        "anchor_text_range_and_member_metadata"
    );
    assert_eq!(caps["xlsx_formula_support"]["translation_performed"], false);
    assert_eq!(caps["xlsx_formula_support"]["calculation_performed"], false);
    assert_eq!(caps["xlsx_formula_support"]["data_tables"], "unsupported");
}

#[test]
fn merged_ranges_are_metadata_without_filling_or_overwriting_cells() {
    let dir = tempfile::tempdir().unwrap();
    let mut parts = fixture(
        r#"<row r="1"><c r="A1" t="inlineStr"><is><t>anchor</t></is></c><c r="B1"><v>42</v></c></row>"#,
    );
    parts[4].1 = parts[4].1.replace("</worksheet>", r#"<mergeCells count="2"><mergeCell ref="A1:B2"/><mergeCell ref="D4:XFD1048576"/></mergeCells></worksheet>"#);
    std::fs::write(dir.path().join("x"), archive(&parts)).unwrap();
    for json_mode in [true, false] {
        let mut args = vec!["extract", "x", "--format", "xlsx"];
        if json_mode {
            args.insert(0, "--json");
        }
        let out = run(dir.path(), &args);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
        assert!(out.stderr.is_empty());
        let workbook = if json_mode {
            json(&out)["workbook"].clone()
        } else {
            let text = String::from_utf8(out.stdout).unwrap();
            assert!(text.contains(
                "Merged ranges are metadata only; stored cells are not filled or altered"
            ));
            serde_json::from_str::<serde_json::Value>(text.lines().last().unwrap()).unwrap()
        };
        let sheet = &workbook["sheets"][0];
        assert_eq!(sheet["cells"].as_array().unwrap().len(), 2);
        assert_eq!(sheet["cells"][0]["value"]["value"], "anchor");
        assert_eq!(sheet["cells"][1]["value"]["value"], "42");
        assert_eq!(
            sheet["merged_ranges"],
            serde_json::json!([
                {"start_row":1,"start_column":1,"end_row":2,"end_column":2},
                {"start_row":4,"start_column":4,"end_row":1048576,"end_column":16384}
            ])
        );
    }
    let caps = json(&run(dir.path(), &["--json", "capabilities"]));
    assert_eq!(
        caps["xlsx_extraction_limits"]["max_merged_ranges_per_sheet"],
        1024
    );
    assert_eq!(
        caps["xlsx_merge_support"]["representation"],
        "merged_ranges_metadata"
    );
    assert_eq!(caps["xlsx_merge_support"]["fills_missing_cells"], false);
    assert_eq!(caps["xlsx_merge_support"]["alters_stored_cells"], false);
}

#[test]
fn invalid_or_over_budget_merges_emit_no_partial_cells() {
    let dir = tempfile::tempdir().unwrap();
    let over_budget = (1..=1025)
        .map(|r| format!(r#"<mergeCell ref="A{r}:B{r}"/>"#))
        .collect::<String>();
    for (merges, exit_code) in [
        (
            r#"<mergeCells><mergeCell ref="A1:B2"/><mergeCell ref="B2:C3"/></mergeCells>"#
                .to_owned(),
            2,
        ),
        (format!("<mergeCells>{over_budget}</mergeCells>"), 4),
    ] {
        let mut parts = fixture(r#"<row r="1"><c r="A1"><v>42</v></c></row>"#);
        parts[4].1 = parts[4]
            .1
            .replace("</worksheet>", &format!("{merges}</worksheet>"));
        std::fs::write(dir.path().join("x"), archive(&parts)).unwrap();
        let out = run(dir.path(), &["--json", "extract", "x", "--format", "xlsx"]);
        assert_eq!(out.status.code(), Some(exit_code));
        assert!(json(&out)["workbook"].is_null());
        let out = run(dir.path(), &["extract", "x", "--format", "xlsx"]);
        assert_eq!(out.status.code(), Some(exit_code));
        assert!(out.stdout.is_empty());
    }
}

fn fixture_styles(cells: &str, styles: &str) -> Vec<(String, String)> {
    let mut parts = fixture(cells);
    parts[0].1 = parts[0].1.replace("</Types>", r#"<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/></Types>"#);
    parts[3].1 = parts[3].1.replace("</Relationships>", &format!(r#"<Relationship Id="styles" Type="{OFFICE_REL}/styles" Target="styles.xml"/></Relationships>"#));
    parts.push((
        "xl/styles.xml".into(),
        format!(r#"<styleSheet xmlns="{MAIN}">{styles}</styleSheet>"#),
    ));
    parts
}

#[test]
fn number_formats_preserve_declarations_without_computing_display_values() {
    let dir = tempfile::tempdir().unwrap();
    let parts = fixture_styles(
        r#"<row r="1"><c r="A1" s="1"><v>001.00</v></c><c r="B1" s="2"><v>45000</v></c></row>"#,
        r#"<numFmts count="1"><numFmt numFmtId="164" formatCode="_x001B_0.00"/></numFmts><cellStyleXfs count="1"><xf numFmtId="14"/></cellStyleXfs><cellXfs count="3"><xf/><xf numFmtId="164" xfId="0" applyNumberFormat="false"/><xf numFmtId="14" xfId="0" applyNumberFormat="1"/></cellXfs>"#,
    );
    std::fs::write(dir.path().join("x"), archive(&parts)).unwrap();
    for json_mode in [true, false] {
        let mut args = vec!["extract", "x", "--format", "xlsx"];
        if json_mode {
            args.insert(0, "--json");
        }
        let out = run(dir.path(), &args);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
        assert!(out.stderr.is_empty());
        assert!(!out.stdout.contains(&0x1b));
        let workbook = if json_mode {
            json(&out)["workbook"].clone()
        } else {
            let text = String::from_utf8(out.stdout).unwrap();
            assert!(text.contains("Number formats are declarations only, not effective formats"));
            assert!(text.contains("no display rendering or date-serial conversion"));
            serde_json::from_str::<serde_json::Value>(text.lines().last().unwrap()).unwrap()
        };
        let metadata = &workbook["number_format_metadata"];
        assert_eq!(metadata["interpretation"], "declared_only_not_effective");
        assert_eq!(metadata["declared_codes_preserved"], true);
        assert_eq!(metadata["custom_number_formats"][0]["code"], "\u{1b}0.00");
        assert_eq!(
            metadata["custom_number_formats"][0]["declared_code"],
            "_x001B_0.00"
        );
        assert_eq!(metadata["base_style_count"], 1);
        assert!(metadata["cell_formats"][0]["number_format_id"].is_null());
        assert!(metadata["cell_formats"][0]["apply_number_format"].is_null());
        assert_eq!(metadata["cell_formats"][1]["number_format_id"], 164);
        assert_eq!(metadata["cell_formats"][1]["apply_number_format"], false);
        assert_eq!(metadata["cell_formats"][2]["apply_number_format"], true);
        let cells = &workbook["sheets"][0]["cells"];
        assert_eq!(cells[0]["style_index"], 1);
        assert_eq!(cells[0]["value"]["value"], "001.00");
        assert_eq!(cells[1]["value"]["type"], "number");
        assert_eq!(cells[1]["value"]["value"], "45000");
    }
    let caps = json(&run(dir.path(), &["--json", "capabilities"]));
    assert_eq!(caps["xlsx_extraction_limits"]["max_cell_formats"], 4096);
    assert_eq!(
        caps["xlsx_extraction_limits"]["max_custom_number_formats"],
        1024
    );
    assert_eq!(
        caps["xlsx_number_format_support"]["effective_format_computed"],
        false
    );
    assert_eq!(
        caps["xlsx_number_format_support"]["display_rendering_performed"],
        false
    );
    assert_eq!(
        caps["xlsx_number_format_support"]["date_serial_conversion_performed"],
        false
    );
}

#[test]
fn invalid_and_over_budget_styles_emit_no_workbook() {
    let dir = tempfile::tempdir().unwrap();
    for (styles, code) in [
        ("<cellXfs><xf/></cellXfs>".to_owned(), 2),
        (format!("<cellXfs>{}</cellXfs>", "<xf/>".repeat(4097)), 4),
    ] {
        let parts = fixture_styles(r#"<row r="1"><c r="A1" s="1"><v>42</v></c></row>"#, &styles);
        std::fs::write(dir.path().join("x"), archive(&parts)).unwrap();
        let out = run(dir.path(), &["--json", "extract", "x", "--format", "xlsx"]);
        assert_eq!(out.status.code(), Some(code));
        assert!(json(&out)["workbook"].is_null());
        let out = run(dir.path(), &["extract", "x", "--format", "xlsx"]);
        assert_eq!(out.status.code(), Some(code));
        assert!(out.stdout.is_empty());
    }
}

fn two_sheet_fixture() -> Vec<(String, String)> {
    let mut parts = fixture(r#"<row r="1"><c r="A1"><v>11</v></c><c r="B1"><v>12</v></c></row>"#);
    parts[0].1 = parts[0].1.replace(
        "</Types>",
        &format!(
            r#"<Override PartName="/xl/worksheets/sheet2.xml" ContentType="{SHEET_TYPE}"/></Types>"#
        ),
    );
    parts[2].1 = parts[2].1.replace(
        "</sheets>",
        r#"<sheet name="Other" sheetId="2" r:id="second"/></sheets>"#,
    );
    parts[3].1 = parts[3].1.replace("</Relationships>", &format!(r#"<Relationship Id="second" Type="{OFFICE_REL}/worksheet" Target="worksheets/sheet2.xml"/></Relationships>"#));
    parts.push(("xl/worksheets/sheet2.xml".into(), format!(r#"<worksheet xmlns="{MAIN}"><sheetData><row r="1"><c r="A1"><v>21</v></c><c r="B1"><v>22</v></c></row></sheetData></worksheet>"#)));
    parts
}

#[test]
fn sheet_and_range_selection_is_explicit_sparse_and_full_parse() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("x"), archive(&two_sheet_fixture())).unwrap();
    let base = ["--json", "extract", "x", "--format", "xlsx"];
    let default = json(&run(dir.path(), &base));
    assert!(default["workbook"].get("selection").is_none());
    for selector in [["--sheet", "Other"], ["--sheet-index", "2"]] {
        let args = [base.as_slice(), &selector, &["--range", "B1"]].concat();
        let out = run(dir.path(), &args);
        assert!(out.status.success());
        let book = &json(&out)["workbook"];
        assert_eq!(book["sheets"].as_array().unwrap().len(), 1);
        assert_eq!(book["sheets"][0]["name"], "Other");
        assert_eq!(book["sheets"][0]["cells"].as_array().unwrap().len(), 1);
        assert_eq!(book["sheets"][0]["cells"][0]["value"]["value"], "22");
        assert_eq!(book["selection"]["parsing_scope"], "entire_workbook");
        assert_eq!(book["selection"]["source_cell_count"], 4);
        assert_eq!(book["selection"]["returned_cell_count"], 1);
    }
    let args = [base.as_slice(), &["--range", "B1"]].concat();
    let book = json(&run(dir.path(), &args))["workbook"].clone();
    assert_eq!(book["sheets"].as_array().unwrap().len(), 2);
    assert_eq!(book["selection"]["returned_cell_count"], 2);
    let args = [
        base.as_slice(),
        &["--sheet", "雪", "--range", "D4:XFD1048576"],
    ]
    .concat();
    let book = json(&run(dir.path(), &args))["workbook"].clone();
    assert!(book["sheets"][0]["cells"].as_array().unwrap().is_empty());
    // A bad unselected worksheet must still fail, not bypass validation.
    let mut parts = two_sheet_fixture();
    parts[5].1 = parts[5].1.replace("<v>21</v>", "<v>NaN</v>");
    std::fs::write(dir.path().join("x"), archive(&parts)).unwrap();
    let out = run(
        dir.path(),
        &[
            "--json",
            "extract",
            "x",
            "--format",
            "xlsx",
            "--sheet-index",
            "1",
        ],
    );
    assert_eq!(out.status.code(), Some(2));
    assert!(json(&out)["workbook"].is_null());
}

#[test]
fn selected_formula_members_include_only_outside_anchor_formula_context() {
    let dir = tempfile::tempdir().unwrap();
    let parts = fixture(
        r#"<row r="1"><c r="A1"><f t="shared" si="0" ref="A1:B1">C1+1</f><v>987654321</v></c><c r="B1"><f t="shared" si="0"/><v>3</v></c></row><row r="2"><c r="A2"><f t="array" ref="A2:B2">ROW(A2:B2)</f><v>876543219</v></c><c r="B2"><v>2</v></c></row>"#,
    );
    std::fs::write(dir.path().join("x"), archive(&parts)).unwrap();
    for json_mode in [true, false] {
        let mut args = vec!["extract", "x", "--format", "xlsx", "--range", "B1:B2"];
        if json_mode {
            args.insert(0, "--json");
        }
        let out = run(dir.path(), &args);
        assert!(out.status.success());
        let text = String::from_utf8(out.stdout.clone()).unwrap();
        assert!(!text.contains("987654321"));
        assert!(!text.contains("876543219"));
        let book = if json_mode {
            json(&out)["workbook"].clone()
        } else {
            assert!(text.contains("Selection is not a privacy boundary"));
            serde_json::from_str::<serde_json::Value>(text.lines().last().unwrap()).unwrap()
        };
        let sheet = &book["sheets"][0];
        assert_eq!(sheet["cells"].as_array().unwrap().len(), 2);
        let anchors = sheet["formula_anchors"].as_array().unwrap();
        assert_eq!(anchors.len(), 2);
        for anchor in anchors {
            assert_eq!(anchor["outside_selected_range"], true);
            assert!(anchor.get("value").is_none());
            assert!(anchor.get("style_index").is_none());
            assert_eq!(anchor["column"], 1);
            assert!(anchor["formula"].is_string());
            assert!(anchor["formula_metadata"].is_object());
        }
        assert_eq!(book["selection"]["formula_anchor_count"], 2);
    }
}

#[test]
fn selection_errors_are_exact_and_non_xlsx_options_fail_before_open() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("x"), archive(&two_sheet_fixture())).unwrap();
    for (option, value, code) in [
        ("--sheet", "other", "xlsx_sheet_not_found"),
        ("--sheet-index", "3", "invalid_xlsx_selection"),
        ("--range", "b1", "invalid_xlsx_selection"),
        ("--range", "B2:A1", "invalid_xlsx_selection"),
    ] {
        let out = run(
            dir.path(),
            &["--json", "extract", "x", "--format", "xlsx", option, value],
        );
        assert_eq!(out.status.code(), Some(2));
        assert_eq!(json(&out)["diagnostics"][0]["code"], code);
        assert!(json(&out)["workbook"].is_null());
    }
    for format in ["csv", "tsv", "docx"] {
        let out = run(
            dir.path(),
            &[
                "--json", "extract", "missing", "--format", format, "--range", "A1",
            ],
        );
        assert_eq!(out.status.code(), Some(2));
        assert_eq!(json(&out)["diagnostics"][0]["code"], "invalid_arguments");
    }
    for options in [
        vec!["--sheet-index", "0"],
        vec!["--sheet", ""],
        vec!["--sheet", "雪", "--sheet-index", "1"],
    ] {
        let args = [
            vec!["--json", "extract", "missing", "--format", "xlsx"],
            options,
        ]
        .concat();
        let out = run(dir.path(), &args);
        assert_eq!(out.status.code(), Some(2));
        assert_eq!(json(&out)["diagnostics"][0]["code"], "invalid_arguments");
    }
    let caps = json(&run(dir.path(), &["--json", "capabilities"]));
    assert_eq!(caps["xlsx_selection"]["privacy_boundary"], false);
    assert_eq!(caps["xlsx_selection"]["parsing_scope"], "entire_workbook");
}

#[test]
fn xlsx_converts_selected_stored_values_to_csv_tsv_and_html() {
    let dir = tempfile::tempdir().unwrap();
    let parts = fixture(
        r#"<row r="1"><c r="A1" t="inlineStr"><is><t>&lt;script&gt;,&quot;雪</t></is></c><c r="C1"><v>001.00</v></c></row><row r="2"><c r="A2" t="b"><v>1</v></c><c r="B2"><f>1+1</f><v>2</v></c></row>"#,
    );
    let bytes = archive(&parts);
    std::fs::write(dir.path().join("x"), &bytes).unwrap();
    for (target, expected) in [
        (
            "csv",
            "\"<script>,\"\"雪\",\"\",\"001.00\"\r\n\"TRUE\",\"2\",\"\"\r\n",
        ),
        (
            "tsv",
            "\"<script>,\"\"雪\"\t\"\"\t\"001.00\"\r\n\"TRUE\"\t\"2\"\t\"\"\r\n",
        ),
    ] {
        let out = run(
            dir.path(),
            &[
                "convert", "x", "--format", "xlsx", "--sheet", "雪", "--to", target,
            ],
        );
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(String::from_utf8(out.stdout).unwrap(), expected);
        let out = run(
            dir.path(),
            &[
                "--json",
                "convert",
                "x",
                "--format",
                "xlsx",
                "--sheet-index",
                "1",
                "--to",
                target,
            ],
        );
        assert!(out.status.success());
        assert!(out.stderr.is_empty());
        let report = json(&out);
        assert_eq!(report["conversion"]["content"], expected);
        assert_eq!(
            report["output_sha256"],
            fileforge_core::sha256_bytes(expected.as_bytes())
        );
        assert_eq!(report["conversion"]["row_count"], 2);
        assert_eq!(report["conversion"]["column_count"], 3);
        assert_eq!(report["outputs"], serde_json::json!([]));
    }
    let out = run(
        dir.path(),
        &[
            "convert",
            "x",
            "--format",
            "xlsx",
            "--sheet-index",
            "1",
            "--range",
            "A1:C1",
            "--to",
            "html",
        ],
    );
    assert!(out.status.success());
    let html = String::from_utf8(out.stdout).unwrap();
    assert!(html.starts_with("<!doctype html>"));
    assert!(html.contains("&lt;script&gt;,&quot;雪"));
    assert!(!html.contains("<script>"));
    assert!(!html.contains("TRUE"));
    assert_eq!(std::fs::read(dir.path().join("x")).unwrap(), bytes);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn xlsx_conversion_injection_requires_explicit_preserve_and_missing_caches_fail() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("x"),
        archive(&fixture(
            r#"<row r="1"><c r="A1" t="inlineStr"><is><t>=1+1</t></is></c></row>"#,
        )),
    )
    .unwrap();
    for target in ["csv", "tsv"] {
        let base = [
            "convert",
            "x",
            "--format",
            "xlsx",
            "--sheet-index",
            "1",
            "--to",
            target,
        ];
        let out = run(dir.path(), &base);
        assert_eq!(out.status.code(), Some(3));
        assert!(out.stdout.is_empty());
        assert!(String::from_utf8(out.stderr)
            .unwrap()
            .contains("xlsx_formula_injection_risk"));
        let args = [base.as_slice(), &["--value-policy", "preserve"]].concat();
        let out = run(dir.path(), &args);
        assert!(out.status.success());
        assert_eq!(out.stdout, b"\"=1+1\"\r\n");
        assert!(String::from_utf8(out.stderr)
            .unwrap()
            .contains("spreadsheet_import_risk"));
        let args = [&["--json"][..], args.as_slice()].concat();
        let out = run(dir.path(), &args);
        assert!(out.status.success());
        assert_eq!(json(&out)["conversion"]["value_policy"], "preserve");
        assert!(json(&out)["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["code"] == "spreadsheet_import_risk"));
    }
    let out = run(
        dir.path(),
        &[
            "convert",
            "x",
            "--format",
            "xlsx",
            "--sheet-index",
            "1",
            "--to",
            "html",
        ],
    );
    assert!(out.status.success());
    assert!(String::from_utf8(out.stdout)
        .unwrap()
        .contains("<td>=1+1</td>"));
    std::fs::write(
        dir.path().join("x"),
        archive(&fixture(r#"<row r="1"><c r="A1"><f>1+1</f></c></row>"#)),
    )
    .unwrap();
    for target in ["csv", "tsv", "html"] {
        let out = run(
            dir.path(),
            &[
                "--json",
                "convert",
                "x",
                "--format",
                "xlsx",
                "--sheet-index",
                "1",
                "--to",
                target,
            ],
        );
        assert_eq!(out.status.code(), Some(3));
        assert_eq!(
            json(&out)["diagnostics"][0]["code"],
            "xlsx_missing_formula_cache"
        );
        assert!(json(&out)["conversion"].is_null());
    }
}

#[test]
fn xlsx_conversion_options_fail_before_open_and_sheet_errors_are_reported() {
    let dir = tempfile::tempdir().unwrap();
    for options in [
        vec!["--format", "xlsx", "--to", "csv"],
        vec![
            "--format",
            "xlsx",
            "--to",
            "csv",
            "--sheet",
            "雪",
            "--sheet-index",
            "1",
        ],
        vec!["--format", "xlsx", "--to", "csv", "--sheet-index", "0"],
        vec!["--format", "xlsx", "--to", "csv", "--sheet", ""],
        vec!["--format", "csv", "--to", "html", "--sheet-index", "1"],
        vec![
            "--format",
            "tsv",
            "--to",
            "html",
            "--value-policy",
            "preserve",
        ],
        vec!["--format", "csv", "--to", "csv", "--range", "A1"],
    ] {
        let args = [vec!["convert", "missing"], options].concat();
        let raw = run(dir.path(), &args);
        assert_eq!(raw.status.code(), Some(2));
        assert!(raw.stdout.is_empty());
        let args = [vec!["--json"], args].concat();
        let out = run(dir.path(), &args);
        assert_eq!(out.status.code(), Some(2));
        assert_eq!(json(&out)["diagnostics"][0]["code"], "invalid_arguments");
    }
    std::fs::write(dir.path().join("x"), archive(&fixture(""))).unwrap();
    for (option, value, code) in [
        ("--sheet", "missing", "xlsx_sheet_not_found"),
        ("--sheet-index", "2", "invalid_xlsx_selection"),
    ] {
        let out = run(
            dir.path(),
            &[
                "--json", "convert", "x", "--format", "xlsx", "--to", "csv", option, value,
            ],
        );
        assert_eq!(out.status.code(), Some(2));
        assert_eq!(json(&out)["diagnostics"][0]["code"], code);
        assert!(json(&out)["conversion"].is_null());
    }
    let out = run(
        dir.path(),
        &[
            "convert",
            "x",
            "--format",
            "xlsx",
            "--to",
            "csv",
            "--sheet-index",
            "1",
            "--range",
            "A1:XFD1048576",
        ],
    );
    assert_eq!(out.status.code(), Some(4));
    assert!(out.stdout.is_empty());
}

fn repeated_shared_text_fixture(text: &str, rows: usize) -> Vec<u8> {
    let rows = (1..=rows)
        .map(|r| format!(r#"<row r="{r}"><c r="A{r}" t="s"><v>0</v></c></row>"#))
        .collect::<String>();
    let mut parts = fixture(&rows);
    parts[0].1 = parts[0].1.replace("</Types>", r#"<Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/></Types>"#);
    parts[3].1 = parts[3].1.replace("</Relationships>", &format!(r#"<Relationship Id="strings" Type="{OFFICE_REL}/sharedStrings" Target="sharedStrings.xml"/></Relationships>"#));
    parts.push((
        "xl/sharedStrings.xml".into(),
        format!(r#"<sst xmlns="{MAIN}"><si><t>{text}</t></si></sst>"#),
    ));
    archive(&parts)
}

#[test]
fn xlsx_conversion_raw_and_json_budgets_never_emit_partial_content() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("x"),
        repeated_shared_text_fixture(&"&amp;".repeat(7000), 500),
    )
    .unwrap();
    for json_mode in [false, true] {
        let mut args = vec![
            "convert",
            "x",
            "--format",
            "xlsx",
            "--sheet-index",
            "1",
            "--to",
            "html",
        ];
        if json_mode {
            args.insert(0, "--json");
        }
        let out = run(dir.path(), &args);
        assert_eq!(out.status.code(), Some(4));
        if json_mode {
            assert!(json(&out)["conversion"].is_null());
            assert!(json(&out).get("output_sha256").is_none());
        } else {
            assert!(out.stdout.is_empty());
            assert!(!String::from_utf8_lossy(&out.stderr).contains("SHA-256"));
        }
    }
    std::fs::write(
        dir.path().join("x"),
        repeated_shared_text_fixture(&"_x001B_".repeat(6000), 1000),
    )
    .unwrap();
    let out = run(
        dir.path(),
        &[
            "--json",
            "convert",
            "x",
            "--format",
            "xlsx",
            "--sheet-index",
            "1",
            "--to",
            "csv",
        ],
    );
    assert_eq!(out.status.code(), Some(4));
    assert!(out.stdout.len() < 2048);
    assert!(json(&out)["conversion"].is_null());
    assert!(json(&out).get("output_sha256").is_none());
    assert_eq!(json(&out)["diagnostics"][0]["code"], "security_rejected");
}

#[cfg(target_os = "linux")]
#[test]
fn xlsx_file_outputs_preserve_metadata_warnings_and_reject_missing_caches() {
    let dir = tempfile::tempdir().unwrap();
    let root = fileforge_core::output::OutputRoot::open(dir.path()).unwrap();
    match root.publish(std::path::Path::new("probe"), |_| Ok(())) {
        Ok(()) => std::fs::remove_file(dir.path().join("probe")).unwrap(),
        Err(fileforge_core::output::PublishError::NotPublished(e))
            if matches!(
                e.kind(),
                std::io::ErrorKind::PermissionDenied
                    | std::io::ErrorKind::NotFound
                    | std::io::ErrorKind::Unsupported
            ) =>
        {
            assert_ne!(
                std::env::var("FILEFORGE_REQUIRE_ATOMIC_OUTPUT").as_deref(),
                Ok("1"),
                "native output support required: {e}"
            );
            eprintln!("SKIP native XLSX publication assertions: {e}");
            return;
        }
        other => panic!("unexpected output probe result: {other:?}"),
    }
    std::fs::write(
        dir.path().join("x"),
        archive(&fixture(
            r#"<row r="1"><c r="A1" t="inlineStr"><is><t>=PRIVATE_CELL</t></is></c></row>"#,
        )),
    )
    .unwrap();
    for target in ["csv", "tsv", "html"] {
        let name = format!("out.{target}");
        let args = [
            "--json",
            "convert",
            "x",
            "--format",
            "xlsx",
            "--sheet-index",
            "1",
            "--to",
            target,
            "--value-policy",
            "preserve",
            "--output-root",
            dir.path().to_str().unwrap(),
            "--output",
            &name,
        ];
        let output = run(dir.path(), &args);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
        let report = json(&output);
        assert_eq!(report["publication"]["state"], "published");
        assert_eq!(
            report["publication"]["sha256"],
            fileforge_core::sha256_bytes(&std::fs::read(dir.path().join(&name)).unwrap())
        );
        assert_eq!(report["conversion"]["sheet_name"], "雪");
        assert_eq!(report["conversion"]["row_count"], 1);
        assert_eq!(report["conversion"]["value_policy"], "preserve");
        assert!(report["conversion"].get("content").is_none());
        assert!(!report["warnings"].as_array().unwrap().is_empty());
        assert!(!String::from_utf8_lossy(&output.stdout).contains("PRIVATE_CELL"));
        assert!(std::fs::read_to_string(dir.path().join(&name))
            .unwrap()
            .contains("PRIVATE_CELL"));
    }
    std::fs::write(
        dir.path().join("x"),
        archive(&fixture(r#"<row r="1"><c r="A1"><f>1+1</f></c></row>"#)),
    )
    .unwrap();
    let output = run(
        dir.path(),
        &[
            "--json",
            "convert",
            "x",
            "--format",
            "xlsx",
            "--sheet-index",
            "1",
            "--to",
            "csv",
            "--output-root",
            dir.path().to_str().unwrap(),
            "--output",
            "missing.csv",
        ],
    );
    assert_eq!(output.status.code(), Some(3));
    assert_eq!(json(&output)["publication"]["published"], false);
    assert!(!dir.path().join("missing.csv").exists());
}

#[test]
fn empty_selected_sheet_hashes_empty_artifact_not_json_framing() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("x"), archive(&fixture(""))).unwrap();
    let args = [
        "convert",
        "x",
        "--format",
        "xlsx",
        "--sheet-index",
        "1",
        "--to",
        "csv",
    ];
    let raw = run(dir.path(), &args);
    assert!(raw.status.success());
    assert!(raw.stdout.is_empty());
    let digest = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    assert!(String::from_utf8_lossy(&raw.stderr).contains(digest));
    let out = run(dir.path(), &[&["--json"][..], &args].concat());
    assert!(out.status.success());
    assert_eq!(json(&out)["output_sha256"], digest);
    assert_eq!(json(&out)["conversion"]["content"], "");
}

#[test]
fn verify_xlsx_regenerates_only_the_explicit_sheet_range_and_value_policy() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("source"), archive(&two_sheet_fixture())).unwrap();
    let options = [
        "--format", "xlsx", "--to", "csv", "--sheet", "Other", "--range", "B1",
    ];
    let convert_args = [&["convert", "source"][..], &options].concat();
    let artifact = run(dir.path(), &convert_args);
    assert!(artifact.status.success());
    std::fs::write(dir.path().join("artifact"), &artifact.stdout).unwrap();
    let verify_args = [
        &["--json", "verify", "source", "--against", "artifact"][..],
        &options,
    ]
    .concat();
    let out = run(dir.path(), &verify_args);
    assert!(out.status.success());
    assert_eq!(json(&out)["verification"]["matches"], true);
    assert!(json(&out).get("conversion").is_none());
    let out = run(
        dir.path(),
        &[
            "--json",
            "verify",
            "source",
            "--format",
            "xlsx",
            "--to",
            "csv",
            "--sheet-index",
            "1",
            "--range",
            "B1",
            "--against",
            "artifact",
        ],
    );
    assert_eq!(out.status.code(), Some(6));
    std::fs::write(
        dir.path().join("source"),
        archive(&fixture(
            r#"<row r="1"><c r="A1" t="inlineStr"><is><t>=1+1</t></is></c></row>"#,
        )),
    )
    .unwrap();
    std::fs::write(dir.path().join("artifact"), b"\"=1+1\"\r\n").unwrap();
    let base = [
        "--json",
        "verify",
        "source",
        "--format",
        "xlsx",
        "--to",
        "csv",
        "--sheet-index",
        "1",
        "--against",
        "artifact",
    ];
    let out = run(dir.path(), &base);
    assert_eq!(out.status.code(), Some(3));
    assert!(json(&out)["verification"].is_null());
    let out = run(
        dir.path(),
        &[base.as_slice(), &["--value-policy", "preserve"]].concat(),
    );
    assert!(out.status.success());
    assert_eq!(json(&out)["verification"]["matches"], true);
}

#[test]
fn all_sheets_html_preserves_order_hidden_empty_names_and_exact_verify() {
    let dir = tempfile::tempdir().unwrap();
    let mut parts = two_sheet_fixture();
    parts[2].1 = parts[2]
        .1
        .replace("name=\"雪\"", "name=\"雪😀&lt;script&gt;&amp;&quot;\"")
        .replace("name=\"Other\"", "name=\"Other\" state=\"veryHidden\"");
    parts.last_mut().unwrap().1 = format!(r#"<worksheet xmlns="{MAIN}"><sheetData/></worksheet>"#);
    std::fs::write(dir.path().join("book"), archive(&parts)).unwrap();
    let args = [
        "convert",
        "book",
        "--format",
        "xlsx",
        "--to",
        "html",
        "--all-sheets",
    ];
    let raw = run(dir.path(), &args);
    assert!(
        raw.status.success(),
        "{}",
        String::from_utf8_lossy(&raw.stderr)
    );
    let html = String::from_utf8(raw.stdout.clone()).unwrap();
    assert!(html.contains("雪😀&lt;script&gt;&amp;&quot;"));
    assert!(!html.contains("<script>"));
    assert!(html.contains("Visibility: hidden (included)"));
    assert!(html.contains("Visibility: veryHidden (included)"));
    assert!(html.find("Sheet 1").unwrap() < html.find("Sheet 2").unwrap());
    assert!(html.contains("<table><tbody>\n</tbody></table>"));
    assert!(String::from_utf8_lossy(&raw.stderr).contains("Hidden data"));
    assert!(String::from_utf8_lossy(&raw.stderr).contains("not a privacy"));
    let mut json_args = vec!["--json"];
    json_args.extend(args);
    let out = run(dir.path(), &json_args);
    let v = json(&out);
    assert_eq!(v["conversion"]["content"], html);
    assert_eq!(v["conversion"]["sheets"][1]["visibility"], "veryHidden");
    assert_eq!(v["conversion"]["sheets"][1]["row_count"], 0);
    assert_eq!(
        v["output_sha256"],
        fileforge_core::sha256_bytes(&raw.stdout)
    );
    std::fs::write(dir.path().join("expected"), &raw.stdout).unwrap();
    let verify = [
        "--json",
        "verify",
        "book",
        "--format",
        "xlsx",
        "--to",
        "html",
        "--all-sheets",
        "--against",
        "expected",
    ];
    assert_eq!(run(dir.path(), &verify).status.code(), Some(0));
    let mut changed = verify.to_vec();
    changed.extend(["--range", "A1"]);
    let mismatch = run(dir.path(), &changed);
    assert_eq!(mismatch.status.code(), Some(6));
    assert_eq!(json(&mismatch)["verification"]["matches"], false);
    json_args.extend([
        "--output-root",
        dir.path().to_str().unwrap(),
        "--output",
        "published.html",
    ]);
    let published = run(dir.path(), &json_args);
    let p = json(&published);
    let path = dir.path().join("published.html");
    if path.exists() {
        assert_eq!(p["publication"]["published"], true);
        assert_eq!(std::fs::read(&path).unwrap(), raw.stdout);
        assert!(!run(dir.path(), &json_args).status.success());
        assert_eq!(std::fs::read(&path).unwrap(), raw.stdout);
    } else {
        assert!(!published.status.success());
        assert_eq!(p["publication"]["published"], false);
    }
    assert!(p["conversion"].get("content").is_none());
}
#[test]
fn all_sheets_html_options_are_explicit_and_conflicts_fail_before_open() {
    let dir = tempfile::tempdir().unwrap();
    for command in ["convert", "verify"] {
        for extra in [
            vec!["--format", "csv", "--to", "html"],
            vec!["--format", "docx", "--to", "html"],
            vec!["--format", "pptx", "--to", "html"],
            vec!["--format", "xlsx", "--to", "csv"],
            vec!["--format", "xlsx", "--to", "tsv"],
            vec!["--format", "xlsx", "--to", "html", "--sheet", "x"],
            vec!["--format", "xlsx", "--to", "html", "--sheet-index", "1"],
            vec![
                "--format",
                "xlsx",
                "--to",
                "html",
                "--value-policy",
                "preserve",
            ],
            vec!["--format", "xlsx", "--to", "html", "--slides", "1"],
        ] {
            let mut args = vec![command, "missing", "--all-sheets"];
            args.extend(extra);
            if command == "verify" {
                args.extend(["--against", "missing2"]);
            }
            let out = run(dir.path(), &args);
            assert_eq!(out.status.code(), Some(2), "{args:?}");
            assert!(out.stdout.is_empty());
        }
        let help = run(dir.path(), &[command, "--help"]);
        assert!(String::from_utf8_lossy(&help.stdout).contains("hidden and veryHidden"));
    }
    assert_eq!(
        run(
            dir.path(),
            &["extract", "missing", "--format", "xlsx", "--all-sheets"]
        )
        .status
        .code(),
        Some(2)
    );
    let caps = json(&run(dir.path(), &["--json", "capabilities"]));
    assert_eq!(
        caps["xlsx_all_sheets_html"]["includes_hidden_and_very_hidden"],
        true
    );
    assert_eq!(caps["xlsx_all_sheets_html"]["default"], false);
}
#[test]
fn all_sheets_html_missing_cache_or_unselected_bad_data_never_publish() {
    let dir = tempfile::tempdir().unwrap();
    for (cells, range) in [
        (r#"<row r="1"><c r="A1"><f>1+1</f></c></row>"#, None),
        (
            r#"<row r="200"><c r="Z200" t="invalid"><v>2</v></c></row>"#,
            Some("A1"),
        ),
    ] {
        let mut parts = two_sheet_fixture();
        parts.last_mut().unwrap().1 =
            format!(r#"<worksheet xmlns="{MAIN}"><sheetData>{cells}</sheetData></worksheet>"#);
        std::fs::write(dir.path().join("book"), archive(&parts)).unwrap();
        let mut args = vec![
            "--json",
            "convert",
            "book",
            "--format",
            "xlsx",
            "--to",
            "html",
            "--all-sheets",
            "--output-root",
            dir.path().to_str().unwrap(),
            "--output",
            "bad.html",
        ];
        if let Some(range) = range {
            args.extend(["--range", range]);
        }
        let out = run(dir.path(), &args);
        assert!(!out.status.success());
        assert_eq!(json(&out)["publication"]["published"], false);
        assert!(!dir.path().join("bad.html").exists());
        let mut raw = vec![
            "convert",
            "book",
            "--format",
            "xlsx",
            "--to",
            "html",
            "--all-sheets",
        ];
        if let Some(range) = range {
            raw.extend(["--range", range]);
        }
        assert!(run(dir.path(), &raw).stdout.is_empty());
    }
}
#[test]
fn all_sheets_html_rectangles_share_a_global_cell_budget() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("book"), archive(&two_sheet_fixture())).unwrap();
    for (range, exit) in [("A1:J5000", 0), ("A1:J5001", 4)] {
        let out = run(
            dir.path(),
            &[
                "--json",
                "convert",
                "book",
                "--format",
                "xlsx",
                "--to",
                "html",
                "--all-sheets",
                "--range",
                range,
            ],
        );
        assert_eq!(out.status.code(), Some(exit));
        let v = json(&out);
        if exit == 0 {
            assert_eq!(v["conversion"]["sheets"][0]["row_count"], 5000);
            assert_eq!(v["conversion"]["sheets"][1]["column_count"], 10);
        } else {
            assert!(v["conversion"].is_null());
        }
    }
}
#[test]
fn all_sheets_html_escaped_output_budget_is_shared_across_sheets() {
    let dir = tempfile::tempdir().unwrap();
    let mut parts = two_sheet_fixture();
    let rows = (1..=300)
        .map(|r| format!(r#"<row r="{r}"><c r="A{r}" t="s"><v>0</v></c></row>"#))
        .collect::<String>();
    for (name, data) in &mut parts {
        if name.starts_with("xl/worksheets/") {
            *data =
                format!(r#"<worksheet xmlns="{MAIN}"><sheetData>{rows}</sheetData></worksheet>"#);
        }
    }
    parts[0].1=parts[0].1.replace("</Types>",r#"<Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/></Types>"#);
    parts[3].1=parts[3].1.replace("</Relationships>",&format!(r#"<Relationship Id="strings" Type="{OFFICE_REL}/sharedStrings" Target="sharedStrings.xml"/></Relationships>"#));
    parts.push((
        "xl/sharedStrings.xml".into(),
        format!(
            r#"<sst xmlns="{MAIN}"><si><t>{}</t></si></sst>"#,
            "&amp;".repeat(7000)
        ),
    ));
    std::fs::write(dir.path().join("book"), archive(&parts)).unwrap();
    for index in ["1", "2"] {
        assert!(run(
            dir.path(),
            &[
                "convert",
                "book",
                "--format",
                "xlsx",
                "--to",
                "html",
                "--sheet-index",
                index
            ]
        )
        .status
        .success());
    }
    let out = run(
        dir.path(),
        &[
            "--json",
            "convert",
            "book",
            "--format",
            "xlsx",
            "--to",
            "html",
            "--all-sheets",
            "--output-root",
            dir.path().to_str().unwrap(),
            "--output",
            "large.html",
        ],
    );
    assert_eq!(out.status.code(), Some(4));
    assert_eq!(json(&out)["publication"]["published"], false);
    assert!(!dir.path().join("large.html").exists());
    let raw = run(
        dir.path(),
        &[
            "convert",
            "book",
            "--format",
            "xlsx",
            "--to",
            "html",
            "--all-sheets",
        ],
    );
    assert_eq!(raw.status.code(), Some(4));
    assert!(raw.stdout.is_empty());
}

#[test]
fn markdown_xlsx_escaped_values_hidden_sheet_verify_and_publication() {
    let dir = tempfile::tempdir().unwrap();
    let parts = fixture(
        r#"<row r="1"><c r="A1" t="inlineStr"><is><t>雪😀|&lt;script&gt;&amp;amp;[x](https://evil.invalid)`x`&#13;&#10;&#9;</t></is></c><c r="B1"><v>-12</v></c><c r="C1"><f>1+1</f><v>2</v></c></row>"#,
    );
    std::fs::write(dir.path().join("book"), archive(&parts)).unwrap();
    let args = [
        "convert",
        "book",
        "--format",
        "xlsx",
        "--to",
        "md",
        "--sheet-index",
        "1",
    ];
    let raw = run(dir.path(), &args);
    assert!(
        raw.status.success(),
        "{}",
        String::from_utf8_lossy(&raw.stderr)
    );
    let md = String::from_utf8(raw.stdout.clone()).unwrap();
    assert!(md.contains("Visibility: hidden (included)"));
    assert!(md.contains("| Column 1 | Column 2 | Column 3 |"));
    assert!(md.contains("雪😀&#124;&#60;script&#62;&#38;amp&#59;&#91;x&#93;&#40;https&#58;&#47;&#47;evil&#46;invalid&#41;&#96;x&#96;&#13;&#10;&#9; | &#45;12 | 2 |"));
    assert!(!md.contains("1+1"));
    assert!(!md.contains("<script>"));
    assert!(!md.contains("https://"));
    assert!(!String::from_utf8_lossy(&raw.stderr).contains("xlsx_markdown_subset"));
    assert!(String::from_utf8_lossy(&raw.stderr).contains("hidden/veryHidden"));
    let mut args_json = vec!["--json"];
    args_json.extend(args);
    let v = json(&run(dir.path(), &args_json));
    assert_eq!(v["conversion"]["format"], "md");
    assert_eq!(v["conversion"]["sheet_visibility"], "hidden");
    assert_eq!(v["conversion"]["content"], md);
    assert_eq!(
        v["output_sha256"],
        fileforge_core::sha256_bytes(&raw.stdout)
    );
    std::fs::write(dir.path().join("artifact"), &raw.stdout).unwrap();
    let verify = [
        "--json",
        "verify",
        "book",
        "--format",
        "xlsx",
        "--to",
        "md",
        "--sheet",
        "雪",
        "--against",
        "artifact",
    ];
    assert_eq!(run(dir.path(), &verify).status.code(), Some(0));
    let mut range = verify.to_vec();
    range.extend(["--range", "A1"]);
    assert_eq!(run(dir.path(), &range).status.code(), Some(6));
    args_json.extend([
        "--output-root",
        dir.path().to_str().unwrap(),
        "--output",
        "table.md",
    ]);
    let out = run(dir.path(), &args_json);
    let v = json(&out);
    assert_eq!(v["conversion"]["sheet_visibility"], "hidden");
    let path = dir.path().join("table.md");
    if path.exists() {
        assert_eq!(std::fs::read(&path).unwrap(), raw.stdout);
        assert!(!run(dir.path(), &args_json).status.success());
        assert_eq!(std::fs::read(&path).unwrap(), raw.stdout);
    } else {
        assert!(!out.status.success());
        assert_eq!(v["publication"]["published"], false);
    }
}
#[test]
fn markdown_xlsx_value_policy_empty_table_and_missing_cache_are_explicit() {
    let dir = tempfile::tempdir().unwrap();
    for text in ["-12", "=1+1", "_x0009_plain"] {
        std::fs::write(
            dir.path().join("book"),
            archive(&fixture(&format!(
                r#"<row r="1"><c r="A1" t="inlineStr"><is><t>{text}</t></is></c></row>"#
            ))),
        )
        .unwrap();
        let args = [
            "--json",
            "convert",
            "book",
            "--format",
            "xlsx",
            "--to",
            "md",
            "--sheet-index",
            "1",
        ];
        let fail = run(dir.path(), &args);
        assert_eq!(fail.status.code(), Some(3));
        assert!(json(&fail)["conversion"].is_null());
        let mut preserve = args.to_vec();
        preserve.extend(["--value-policy", "preserve"]);
        let out = run(dir.path(), &preserve);
        assert!(out.status.success());
        assert_eq!(json(&out)["conversion"]["value_policy"], "preserve");
    }
    for cells in [
        "",
        r#"<row r="1"><c r="A1" t="inlineStr"><is><t/></is></c></row>"#,
    ] {
        std::fs::write(dir.path().join("book"), archive(&fixture(cells))).unwrap();
        let out = run(
            dir.path(),
            &[
                "convert",
                "book",
                "--format",
                "xlsx",
                "--to",
                "md",
                "--sheet-index",
                "1",
            ],
        );
        assert!(out.status.success());
        let md = String::from_utf8(out.stdout).unwrap();
        assert!(md.contains(if cells.is_empty() {
            "[Empty table]"
        } else {
            "| Column 1 |\n| --- |\n|  |"
        }));
    }
    for cells in [
        r#"<row r="1"><c r="A1"><f>1+1</f></c></row>"#,
        r#"<row r="1"><c r="A1" t="inlineStr"><is><t>_x0000_</t></is></c></row>"#,
    ] {
        std::fs::write(dir.path().join("book"), archive(&fixture(cells))).unwrap();
        let out = run(
            dir.path(),
            &[
                "--json",
                "convert",
                "book",
                "--format",
                "xlsx",
                "--to",
                "md",
                "--sheet-index",
                "1",
                "--output-root",
                dir.path().to_str().unwrap(),
                "--output",
                "bad.md",
            ],
        );
        assert!(!out.status.success());
        assert_eq!(json(&out)["publication"]["published"], false);
        assert!(!dir.path().join("bad.md").exists());
    }
}
#[test]
fn markdown_xlsx_conflicts_and_full_parse_are_enforced() {
    let dir = tempfile::tempdir().unwrap();
    for command in ["convert", "verify"] {
        for extra in [
            vec![],
            vec!["--all-sheets", "--sheet-index", "1"],
            vec!["--sheet-index", "1", "--sheet", "x"],
            vec!["--sheet-index", "1", "--slides", "1"],
        ] {
            let mut args = vec![command, "missing", "--format", "xlsx", "--to", "md"];
            args.extend(extra);
            if command == "verify" {
                args.extend(["--against", "missing2"]);
            }
            assert_eq!(run(dir.path(), &args).status.code(), Some(2));
        }
    }
    let mut parts = two_sheet_fixture();
    parts.last_mut().unwrap().1 = parts
        .last()
        .unwrap()
        .1
        .replace("<v>21</v>", "<v>invalid</v>");
    std::fs::write(dir.path().join("book"), archive(&parts)).unwrap();
    let out = run(
        dir.path(),
        &[
            "--json",
            "convert",
            "book",
            "--format",
            "xlsx",
            "--to",
            "md",
            "--sheet-index",
            "1",
        ],
    );
    assert!(!out.status.success());
    assert!(json(&out)["conversion"].is_null());
    let caps = json(&run(dir.path(), &["--json", "capabilities"]));
    assert_eq!(caps["xlsx_markdown"]["prompt_injection_sanitized"], false);
    assert_eq!(
        caps["xlsx_markdown"]["default_value_policy"],
        "reject_formula_like"
    );
}
#[test]
fn markdown_xlsx_output_expansion_budget_fails_without_partial_publication() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("book"),
        repeated_shared_text_fixture(&"&amp;".repeat(7000), 500),
    )
    .unwrap();
    let args = [
        "convert",
        "book",
        "--format",
        "xlsx",
        "--to",
        "md",
        "--sheet-index",
        "1",
    ];
    let out = run(dir.path(), &args);
    assert_eq!(out.status.code(), Some(4));
    assert!(out.stdout.is_empty());
    let mut file = vec!["--json"];
    file.extend(args);
    file.extend([
        "--output-root",
        dir.path().to_str().unwrap(),
        "--output",
        "large.md",
    ]);
    let out = run(dir.path(), &file);
    assert_eq!(out.status.code(), Some(4));
    assert_eq!(json(&out)["publication"]["published"], false);
    assert!(!dir.path().join("large.md").exists());
}
#[test]
fn all_sheets_markdown_preserves_order_hidden_empty_names_and_exact_verify() {
    let dir = tempfile::tempdir().unwrap();
    let mut parts = two_sheet_fixture();
    parts[2].1 = parts[2]
        .1
        .replace("name=\"雪\"", "name=\"雪😀&#60;script&#62;&#38;&#34;\"")
        .replace("name=\"Other\"", "name=\"Other\" state=\"veryHidden\"");
    parts.last_mut().unwrap().1 = format!(r#"<worksheet xmlns="{MAIN}"><sheetData/></worksheet>"#);
    std::fs::write(dir.path().join("book"), archive(&parts)).unwrap();
    let args = [
        "convert",
        "book",
        "--format",
        "xlsx",
        "--to",
        "md",
        "--all-sheets",
    ];
    let raw = run(dir.path(), &args);
    assert!(
        raw.status.success(),
        "{}",
        String::from_utf8_lossy(&raw.stderr)
    );
    let html = String::from_utf8(raw.stdout.clone()).unwrap();
    assert!(html.contains("雪😀&#60;script&#62;&#38;&#34;"));
    assert!(!html.contains("<script>"));
    assert!(html.contains("Visibility: hidden (included)"));
    assert!(html.contains("Visibility: veryHidden (included)"));
    assert!(html.find("Sheet 1").unwrap() < html.find("Sheet 2").unwrap());
    assert!(html.contains("[Empty table]"));
    assert!(String::from_utf8_lossy(&raw.stderr).contains("Hidden data"));
    assert!(String::from_utf8_lossy(&raw.stderr).contains("not a privacy"));
    let mut json_args = vec!["--json"];
    json_args.extend(args);
    let out = run(dir.path(), &json_args);
    let v = json(&out);
    assert_eq!(v["conversion"]["content"], html);
    assert_eq!(v["conversion"]["sheets"][1]["visibility"], "veryHidden");
    assert_eq!(v["conversion"]["sheets"][1]["row_count"], 0);
    assert_eq!(
        v["output_sha256"],
        fileforge_core::sha256_bytes(&raw.stdout)
    );
    std::fs::write(dir.path().join("expected"), &raw.stdout).unwrap();
    let verify = [
        "--json",
        "verify",
        "book",
        "--format",
        "xlsx",
        "--to",
        "md",
        "--all-sheets",
        "--against",
        "expected",
    ];
    assert_eq!(run(dir.path(), &verify).status.code(), Some(0));
    let mut changed = verify.to_vec();
    changed.extend(["--range", "A1"]);
    let mismatch = run(dir.path(), &changed);
    assert_eq!(mismatch.status.code(), Some(6));
    assert_eq!(json(&mismatch)["verification"]["matches"], false);
    json_args.extend([
        "--output-root",
        dir.path().to_str().unwrap(),
        "--output",
        "published.md",
    ]);
    let published = run(dir.path(), &json_args);
    let p = json(&published);
    let path = dir.path().join("published.md");
    if path.exists() {
        assert_eq!(p["publication"]["published"], true);
        assert_eq!(std::fs::read(&path).unwrap(), raw.stdout);
        assert!(!run(dir.path(), &json_args).status.success());
        assert_eq!(std::fs::read(&path).unwrap(), raw.stdout);
    } else {
        assert!(!published.status.success());
        assert_eq!(p["publication"]["published"], false);
    }
    assert!(p["conversion"].get("content").is_none());
}
#[test]
fn all_sheets_markdown_options_are_explicit_and_conflicts_fail_before_open() {
    let dir = tempfile::tempdir().unwrap();
    for command in ["convert", "verify"] {
        for extra in [
            vec!["--format", "csv", "--to", "md"],
            vec!["--format", "docx", "--to", "md"],
            vec!["--format", "pptx", "--to", "md"],
            vec!["--format", "xlsx", "--to", "csv"],
            vec!["--format", "xlsx", "--to", "tsv"],
            vec!["--format", "xlsx", "--to", "md", "--sheet", "x"],
            vec!["--format", "xlsx", "--to", "md", "--sheet-index", "1"],
            vec!["--format", "xlsx", "--to", "md", "--slides", "1"],
        ] {
            let mut args = vec![command, "missing", "--all-sheets"];
            args.extend(extra);
            if command == "verify" {
                args.extend(["--against", "missing2"]);
            }
            let out = run(dir.path(), &args);
            assert_eq!(out.status.code(), Some(2), "{args:?}");
            assert!(out.stdout.is_empty());
        }
        let help = run(dir.path(), &[command, "--help"]);
        assert!(String::from_utf8_lossy(&help.stdout).contains("hidden and veryHidden"));
    }
    assert_eq!(
        run(
            dir.path(),
            &["extract", "missing", "--format", "xlsx", "--all-sheets"]
        )
        .status
        .code(),
        Some(2)
    );
    let caps = json(&run(dir.path(), &["--json", "capabilities"]));
    assert_eq!(
        caps["xlsx_all_sheets_html"]["includes_hidden_and_very_hidden"],
        true
    );
    assert_eq!(caps["xlsx_all_sheets_html"]["default"], false);
}
#[test]
fn all_sheets_markdown_missing_cache_or_unselected_bad_data_never_publish() {
    let dir = tempfile::tempdir().unwrap();
    for (cells, range) in [
        (r#"<row r="1"><c r="A1"><f>1+1</f></c></row>"#, None),
        (
            r#"<row r="200"><c r="Z200" t="invalid"><v>2</v></c></row>"#,
            Some("A1"),
        ),
    ] {
        let mut parts = two_sheet_fixture();
        parts.last_mut().unwrap().1 =
            format!(r#"<worksheet xmlns="{MAIN}"><sheetData>{cells}</sheetData></worksheet>"#);
        std::fs::write(dir.path().join("book"), archive(&parts)).unwrap();
        let mut args = vec![
            "--json",
            "convert",
            "book",
            "--format",
            "xlsx",
            "--to",
            "md",
            "--all-sheets",
            "--output-root",
            dir.path().to_str().unwrap(),
            "--output",
            "bad.md",
        ];
        if let Some(range) = range {
            args.extend(["--range", range]);
        }
        let out = run(dir.path(), &args);
        assert!(!out.status.success());
        assert_eq!(json(&out)["publication"]["published"], false);
        assert!(!dir.path().join("bad.md").exists());
        let mut raw = vec![
            "convert",
            "book",
            "--format",
            "xlsx",
            "--to",
            "md",
            "--all-sheets",
        ];
        if let Some(range) = range {
            raw.extend(["--range", range]);
        }
        assert!(run(dir.path(), &raw).stdout.is_empty());
    }
}
#[test]
fn all_sheets_markdown_rectangles_share_a_global_cell_budget() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("book"), archive(&two_sheet_fixture())).unwrap();
    for (range, exit) in [("A1:J5000", 0), ("A1:J5001", 4)] {
        let out = run(
            dir.path(),
            &[
                "--json",
                "convert",
                "book",
                "--format",
                "xlsx",
                "--to",
                "md",
                "--all-sheets",
                "--range",
                range,
            ],
        );
        assert_eq!(out.status.code(), Some(exit));
        let v = json(&out);
        if exit == 0 {
            assert_eq!(v["conversion"]["sheets"][0]["row_count"], 5000);
            assert_eq!(v["conversion"]["sheets"][1]["column_count"], 10);
        } else {
            assert!(v["conversion"].is_null());
        }
    }
}
#[test]
fn all_sheets_markdown_escaped_output_budget_is_shared_across_sheets() {
    let dir = tempfile::tempdir().unwrap();
    let mut parts = two_sheet_fixture();
    let rows = (1..=300)
        .map(|r| format!(r#"<row r="{r}"><c r="A{r}" t="s"><v>0</v></c></row>"#))
        .collect::<String>();
    for (name, data) in &mut parts {
        if name.starts_with("xl/worksheets/") {
            *data =
                format!(r#"<worksheet xmlns="{MAIN}"><sheetData>{rows}</sheetData></worksheet>"#);
        }
    }
    parts[0].1=parts[0].1.replace("</Types>",r#"<Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/></Types>"#);
    parts[3].1=parts[3].1.replace("</Relationships>",&format!(r#"<Relationship Id="strings" Type="{OFFICE_REL}/sharedStrings" Target="sharedStrings.xml"/></Relationships>"#));
    parts.push((
        "xl/sharedStrings.xml".into(),
        format!(
            r#"<sst xmlns="{MAIN}"><si><t>{}</t></si></sst>"#,
            "&amp;".repeat(7000)
        ),
    ));
    std::fs::write(dir.path().join("book"), archive(&parts)).unwrap();
    for index in ["1", "2"] {
        assert!(run(
            dir.path(),
            &[
                "convert",
                "book",
                "--format",
                "xlsx",
                "--to",
                "md",
                "--sheet-index",
                index
            ]
        )
        .status
        .success());
    }
    let out = run(
        dir.path(),
        &[
            "--json",
            "convert",
            "book",
            "--format",
            "xlsx",
            "--to",
            "md",
            "--all-sheets",
            "--output-root",
            dir.path().to_str().unwrap(),
            "--output",
            "large.md",
        ],
    );
    assert_eq!(out.status.code(), Some(4));
    assert_eq!(json(&out)["publication"]["published"], false);
    assert!(!dir.path().join("large.md").exists());
    let raw = run(
        dir.path(),
        &[
            "convert",
            "book",
            "--format",
            "xlsx",
            "--to",
            "md",
            "--all-sheets",
        ],
    );
    assert_eq!(raw.status.code(), Some(4));
    assert!(raw.stdout.is_empty());
}

#[test]
fn all_sheets_markdown_value_policy_and_range_apply_uniformly() {
    let dir = tempfile::tempdir().unwrap();
    let mut parts = two_sheet_fixture();
    let last = parts.last_mut().unwrap();
    last.1 = last.1.replace(
        r#"<c r="A1"><v>21</v></c>"#,
        r#"<c r="A1" t="inlineStr"><is><t>-12</t></is></c>"#,
    );
    std::fs::write(dir.path().join("book"), archive(&parts)).unwrap();
    let base = [
        "convert",
        "book",
        "--format",
        "xlsx",
        "--to",
        "md",
        "--all-sheets",
    ];
    let out = run(dir.path(), &base);
    assert_eq!(out.status.code(), Some(3));
    assert!(out.stdout.is_empty());
    let mut preserve = base.to_vec();
    preserve.extend(["--value-policy", "preserve"]);
    let out = run(dir.path(), &preserve);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("&#45;12"));
    std::fs::write(dir.path().join("artifact"), out.stdout).unwrap();
    let verify = [
        "--json",
        "verify",
        "book",
        "--format",
        "xlsx",
        "--to",
        "md",
        "--all-sheets",
        "--against",
        "artifact",
    ];
    let out = run(dir.path(), &verify);
    assert_eq!(out.status.code(), Some(3));
    assert!(json(&out)["verification"].is_null());
    let mut allowed = verify.to_vec();
    allowed.extend(["--value-policy", "preserve"]);
    assert_eq!(run(dir.path(), &allowed).status.code(), Some(0));
    let mut range = base.to_vec();
    range.extend(["--range", "B1", "--json"]);
    let out = run(dir.path(), &range);
    assert!(out.status.success());
    let v = json(&out);
    assert_eq!(v["conversion"]["value_policy"], "reject_formula_like");
    for sheet in v["conversion"]["sheets"].as_array().unwrap() {
        assert_eq!(sheet["range"]["start_column"], 2);
        assert_eq!(sheet["column_count"], 1);
    }
}

#[test]
fn blank_inline_strings_preserve_sparse_json_and_match_blank_conversion_and_verify() {
    let dir = tempfile::tempdir().unwrap();
    for (name, middle) in [
        ("inline", r#"<c r="B1" t="inlineStr"/>"#),
        ("blank", r#"<c r="B1"/>"#),
        ("string", r#"<c r="B1" t="inlineStr"><is><t/></is></c>"#),
    ] {
        let cells = format!(
            r#"<row r="1"><c r="A1" t="inlineStr"><is><t>left</t></is></c>{middle}<c r="C1" t="inlineStr"><is><t>right</t></is></c></row>"#
        );
        std::fs::write(dir.path().join(name), archive(&fixture(&cells))).unwrap();
        let out = run(
            dir.path(),
            &[
                "--json",
                "extract",
                name,
                "--format",
                "xlsx",
                "--sheet-index",
                "1",
                "--range",
                "B1",
            ],
        );
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
        let result = json(&out);
        let book = &result["workbook"];
        assert_eq!(book["selection"]["source_cell_count"], 3);
        assert_eq!(book["selection"]["returned_cell_count"], 1);
        let cell = &book["sheets"][0]["cells"][0];
        assert_eq!(cell["row"], 1);
        assert_eq!(cell["column"], 2);
        if name == "string" {
            assert_eq!(
                cell["value"],
                serde_json::json!({"type": "string", "value": ""})
            );
        } else {
            assert!(cell["value"].is_null());
        }
    }
    for target in ["csv", "tsv", "html", "md"] {
        for range in ["A1:C1", "B1"] {
            let baseline = run(
                dir.path(),
                &[
                    "convert",
                    "blank",
                    "--format",
                    "xlsx",
                    "--sheet-index",
                    "1",
                    "--range",
                    range,
                    "--to",
                    target,
                ],
            );
            assert!(baseline.status.success());
            std::fs::write(dir.path().join("expected"), &baseline.stdout).unwrap();
            for name in ["inline", "string"] {
                let raw = run(
                    dir.path(),
                    &[
                        "convert",
                        name,
                        "--format",
                        "xlsx",
                        "--sheet-index",
                        "1",
                        "--range",
                        range,
                        "--to",
                        target,
                    ],
                );
                assert!(raw.status.success());
                assert_eq!(raw.stdout, baseline.stdout);
                let out = run(
                    dir.path(),
                    &[
                        "--json",
                        "convert",
                        name,
                        "--format",
                        "xlsx",
                        "--sheet-index",
                        "1",
                        "--range",
                        range,
                        "--to",
                        target,
                    ],
                );
                assert!(out.status.success());
                assert_eq!(
                    json(&out)["conversion"]["content"],
                    String::from_utf8(raw.stdout).unwrap()
                );
                let verified = run(
                    dir.path(),
                    &[
                        "--json",
                        "verify",
                        name,
                        "--format",
                        "xlsx",
                        "--sheet-index",
                        "1",
                        "--range",
                        range,
                        "--to",
                        target,
                        "--against",
                        "expected",
                    ],
                );
                assert!(verified.status.success());
                assert_eq!(json(&verified)["verification"]["matches"], true);
            }
        }
    }
}

#[test]
fn blank_inline_strings_cannot_hide_invalid_unselected_cells_or_publish_partial_output() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("expected"), b"not a conversion").unwrap();
    for invalid_cell in [
        r#"<c r="A1" t="inlineStr"><v/></c>"#,
        r#"<c r="A1" t="inlineStr"><f>1+1</f></c>"#,
        r#"<c r="A1" t="inlineStr"><f t="shared" si="1"/></c>"#,
        r#"<c r="A1" t="inlineStr"><is/><is/></c>"#,
        r#"<c r="A1" t="inlineStr">hidden text</c>"#,
        "<c r=\"A1\" t=\"inlineStr\">\u{00a0}</c>",
        "<c r=\"A1\" t=\"inlineStr\">\u{2028}</c>",
        r#"<c r="A1" t="inlineStr">&#160;</c>"#,
        "<c r=\"A1\" t=\"inlineStr\"><![CDATA[\u{2028}]]></c>",
        r#"<c r="A1" t="inlineStr" cm="0"/>"#,
        r#"<c r="A1" t="inlineStr" s="999"/>"#,
    ] {
        let mut parts = two_sheet_fixture();
        parts[4].1 = format!(
            r#"<worksheet xmlns="{MAIN}"><sheetData><row r="1"><c r="A1" t="inlineStr"/></row></sheetData></worksheet>"#
        );
        parts[2].1 = parts[2]
            .1
            .replace("name=\"Other\"", "name=\"Other\" state=\"veryHidden\"");
        parts.last_mut().unwrap().1 = format!(
            r#"<worksheet xmlns="{MAIN}"><sheetData><row r="1">{invalid_cell}</row></sheetData></worksheet>"#
        );
        std::fs::write(dir.path().join("book"), archive(&parts)).unwrap();
        let out = run(
            dir.path(),
            &[
                "--json",
                "extract",
                "book",
                "--format",
                "xlsx",
                "--sheet-index",
                "1",
                "--range",
                "A1",
            ],
        );
        assert!(!out.status.success(), "{invalid_cell}");
        assert!(json(&out)["workbook"].is_null());
        for target in ["csv", "tsv", "html", "md"] {
            let base = [
                "convert",
                "book",
                "--format",
                "xlsx",
                "--sheet-index",
                "1",
                "--range",
                "A1",
                "--to",
                target,
            ];
            let raw = run(dir.path(), &base);
            assert!(!raw.status.success(), "{invalid_cell}");
            assert!(raw.stdout.is_empty());
            let args = [
                &["--json"][..],
                &base,
                &[
                    "--output-root",
                    dir.path().to_str().unwrap(),
                    "--output",
                    "never-published",
                ],
            ]
            .concat();
            let out = run(dir.path(), &args);
            assert!(!out.status.success());
            assert_eq!(json(&out)["publication"]["published"], false);
            assert!(!dir.path().join("never-published").exists());
            let verify = run(
                dir.path(),
                &[
                    "--json",
                    "verify",
                    "book",
                    "--format",
                    "xlsx",
                    "--sheet-index",
                    "1",
                    "--range",
                    "A1",
                    "--to",
                    target,
                    "--against",
                    "expected",
                ],
            );
            assert!(!verify.status.success());
            assert!(json(&verify)["verification"].is_null());
        }
    }
}

#[test]
fn blank_inline_array_member_keeps_formula_metadata_and_missing_cache_rejection() {
    let dir = tempfile::tempdir().unwrap();
    let cells = r#"<row r="1"><c r="A1"><f t="array" ref="A1:B1">1+1</f><v>2</v></c><c r="B1" t="inlineStr"/></row>"#;
    std::fs::write(dir.path().join("book"), archive(&fixture(cells))).unwrap();
    let out = run(
        dir.path(),
        &[
            "--json", "extract", "book", "--format", "xlsx", "--range", "B1",
        ],
    );
    assert!(out.status.success());
    let result = json(&out);
    let cell = &result["workbook"]["sheets"][0]["cells"][0];
    assert_eq!(cell["formula_metadata"]["kind"], "array_member");
    assert!(cell["value"].is_null());
    assert_eq!(result["workbook"]["selection"]["formula_anchor_count"], 1);
    for target in ["csv", "tsv", "html", "md"] {
        let out = run(
            dir.path(),
            &[
                "--json",
                "convert",
                "book",
                "--format",
                "xlsx",
                "--sheet-index",
                "1",
                "--range",
                "B1",
                "--to",
                target,
            ],
        );
        assert_eq!(out.status.code(), Some(3));
        assert_eq!(
            json(&out)["diagnostics"][0]["code"],
            "xlsx_missing_formula_cache"
        );
        assert!(json(&out)["conversion"].is_null());
    }
}

#[test]
fn non_xml_cell_structure_fails_closed_in_hidden_and_unselected_data() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("expected"), b"not an artifact").unwrap();
    for (bad_cell, bad_shared_string) in [
        ("<c r=\"A1\">\u{00a0}</c>", None),
        ("<c r=\"A1\">\u{2028}<v>1</v></c>", None),
        ("<c r=\"A1\" t=\"b\">&#160;<v>1</v></c>", None),
        (
            "<c r=\"A1\" t=\"inlineStr\">\u{2028}<is><t>x</t></is></c>",
            None,
        ),
        ("<c r=\"A1\" t=\"inlineStr\"><is>\u{00a0}</is></c>", None),
        (
            "<c r=\"A1\" t=\"inlineStr\"><is><r><![CDATA[\u{2028}]]><t>x</t></r></is></c>",
            None,
        ),
        (
            r#"<c r="A1" t="s"><v>0</v></c>"#,
            Some("<si>\u{00a0}<t>x</t></si>"),
        ),
        (
            r#"<c r="A1" t="s"><v>0</v></c>"#,
            Some("<si><r>\u{2028}<t>x</t></r></si>"),
        ),
    ] {
        let mut parts = two_sheet_fixture();
        parts[2].1 = parts[2]
            .1
            .replace("name=\"Other\"", "name=\"Other\" state=\"veryHidden\"");
        parts.last_mut().unwrap().1 = format!(
            r#"<worksheet xmlns="{MAIN}"><sheetData><row r="1">{bad_cell}</row></sheetData></worksheet>"#
        );
        if let Some(si) = bad_shared_string {
            parts[0].1 = parts[0].1.replace("</Types>", r#"<Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/></Types>"#);
            parts[3].1 = parts[3].1.replace("</Relationships>", &format!(r#"<Relationship Id="strings" Type="{OFFICE_REL}/sharedStrings" Target="sharedStrings.xml"/></Relationships>"#));
            parts.push((
                "xl/sharedStrings.xml".into(),
                format!(r#"<sst xmlns="{MAIN}">{si}</sst>"#),
            ));
        }
        std::fs::write(dir.path().join("book"), archive(&parts)).unwrap();
        for selection in [
            vec![],
            vec!["--sheet-index", "1", "--range", "A1"],
            vec!["--range", "XFD1048576"],
        ] {
            let args = [
                &["--json", "extract", "book", "--format", "xlsx"][..],
                &selection,
            ]
            .concat();
            let out = run(dir.path(), &args);
            assert_eq!(out.status.code(), Some(2));
            assert_eq!(json(&out)["diagnostics"][0]["code"], "invalid_xlsx");
            assert!(json(&out)["workbook"].is_null());
        }
        for target in ["csv", "tsv", "html", "md"] {
            let base = [
                "convert",
                "book",
                "--format",
                "xlsx",
                "--sheet-index",
                "1",
                "--range",
                "A1",
                "--to",
                target,
            ];
            let out = run(dir.path(), &base);
            assert_eq!(out.status.code(), Some(2));
            assert!(out.stdout.is_empty());
            let args = [
                &["--json"][..],
                &base,
                &[
                    "--output-root",
                    dir.path().to_str().unwrap(),
                    "--output",
                    "never-published",
                ],
            ]
            .concat();
            let out = run(dir.path(), &args);
            assert_eq!(out.status.code(), Some(2));
            assert_eq!(json(&out)["publication"]["published"], false);
            assert!(!dir.path().join("never-published").exists());
            let out = run(
                dir.path(),
                &[
                    "--json",
                    "verify",
                    "book",
                    "--format",
                    "xlsx",
                    "--sheet-index",
                    "1",
                    "--range",
                    "A1",
                    "--to",
                    target,
                    "--against",
                    "expected",
                ],
            );
            assert_eq!(out.status.code(), Some(2));
            assert!(json(&out)["verification"].is_null());
        }
    }
}

fn write_named_ranges(root: &std::path::Path, names: &str) -> Vec<u8> {
    let mut parts = fixture(r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>8</v></c></row>"#);
    parts[0].1 = parts[0].1.replace(
        "</Types>",
        &format!(
            r#"<Override PartName="/xl/worksheets/sheet2.xml" ContentType="{SHEET_TYPE}"/></Types>"#
        ),
    );
    parts[2].1 = parts[2].1.replace("</sheets></workbook>", &format!(r#"<sheet name="O&apos;Brien! Data" sheetId="19" r:id="r2"/></sheets><definedNames>{names}</definedNames></workbook>"#));
    parts[3].1 = parts[3].1.replace("</Relationships>", &format!(r#"<Relationship Id="r2" Type="{OFFICE_REL}/worksheet" Target="worksheets/sheet2.xml"/></Relationships>"#));
    parts.push(("xl/worksheets/sheet2.xml".into(), format!(r#"<worksheet xmlns="{MAIN}"><sheetData><row r="1"><c r="A1"><v>11</v></c><c r="C1"><v>13</v></c></row><row r="2"><c r="B2"><v>22</v></c></row></sheetData></worksheet>"#)));
    let bytes = archive(&parts);
    std::fs::write(root.join("named.xlsx"), &bytes).unwrap();
    bytes
}

#[test]
fn named_range_uses_source_scope_and_applies_existing_sparse_selection() {
    let root = tempfile::tempdir().unwrap();
    let bytes = write_named_ranges(
        root.path(),
        r#"<definedName name="Totals">雪!$B$1</definedName><definedName name="Totals" localSheetId="1">='O''Brien! Data'!$A$1:B$2</definedName><definedName name="Unique">'O''Brien! Data'!$B2</definedName>"#,
    );
    let query = |name, extra: &[&str]| {
        let mut args = vec![
            "--json",
            "extract",
            "named.xlsx",
            "--format",
            "xlsx",
            "--name",
            name,
        ];
        args.extend_from_slice(extra);
        run(root.path(), &args)
    };
    let selected = query("Totals", &["--sheet-index", "2"]);
    let report = json(&selected);
    assert!(selected.status.success(), "{report}");
    let selected = &report["workbook"];
    assert_eq!(
        selected["selection"]["defined_name"],
        serde_json::json!({"requested_name": "Totals", "local_sheet_index": 2, "resolved_sheet_index": 2})
    );
    assert_eq!(
        selected["selection"]["range"],
        serde_json::json!({"start_row": 1, "start_column": 1, "end_row": 2, "end_column": 2})
    );
    assert_eq!(selected["sheets"].as_array().unwrap().len(), 1);
    assert_eq!(selected["sheets"][0]["name"], "O'Brien! Data");
    assert_eq!(selected["sheets"][0]["cells"].as_array().unwrap().len(), 2);
    assert_eq!(selected["sheets"][0]["cells"][0]["value"]["value"], "11");
    assert_eq!(selected["sheets"][0]["cells"][1]["value"]["value"], "22");

    let workbook_scoped = query("Totals", &["--sheet", "雪"]);
    let report = json(&workbook_scoped);
    assert!(workbook_scoped.status.success(), "{report}");
    assert_eq!(
        report["workbook"]["sheets"][0]["cells"][0]["value"]["value"],
        "8"
    );
    assert_eq!(
        report["workbook"]["selection"]["defined_name"]["local_sheet_index"],
        serde_json::Value::Null
    );

    let unique = query("Unique", &[]);
    let report = json(&unique);
    assert!(unique.status.success(), "{report}");
    assert_eq!(
        report["workbook"]["sheets"][0]["cells"][0]["value"]["value"],
        "22"
    );
    assert_eq!(
        report["workbook"]["selection"]["defined_name"]["resolved_sheet_index"],
        2
    );

    for (name, expected) in [
        ("Totals", "xlsx_defined_name_ambiguous"),
        ("totals", "xlsx_defined_name_not_found"),
    ] {
        let failure = query(name, &[]);
        assert_eq!(failure.status.code(), Some(2));
        let report = json(&failure);
        assert_eq!(report["workbook"], serde_json::Value::Null);
        assert_eq!(report["diagnostics"][0]["code"], expected);
    }
    let mut corrupt = bytes.clone();
    let value_offset = corrupt
        .windows(b"<v>8</v>".len())
        .position(|segment| segment == b"<v>8</v>")
        .unwrap();
    corrupt[value_offset + 3] = b'9';
    std::fs::write(root.path().join("named.xlsx"), corrupt).unwrap();
    let invalid = query("Totals", &["--sheet-index", "2"]);
    assert!(
        !invalid.status.success(),
        "unselected bad payload was ignored"
    );
    assert_eq!(json(&invalid)["workbook"], serde_json::Value::Null);
    std::fs::write(root.path().join("named.xlsx"), &bytes).unwrap();

    let legacy = run(
        root.path(),
        &[
            "--json",
            "extract",
            "named.xlsx",
            "--format",
            "xlsx",
            "--sheet",
            "雪",
            "--range",
            "B1",
        ],
    );
    assert!(legacy.status.success());
    assert!(json(&legacy)["workbook"]["selection"]
        .get("defined_name")
        .is_none());
    assert_eq!(
        std::fs::read(root.path().join("named.xlsx")).unwrap(),
        bytes
    );
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
}

#[test]
fn named_range_declines_dynamic_external_unions_and_ambiguous_scope() {
    let root = tempfile::tempdir().unwrap();
    let args = [
        "--json",
        "extract",
        "named.xlsx",
        "--format",
        "xlsx",
        "--name",
        "Named",
        "--sheet",
        "雪",
    ];
    for expression in [
        "OFFSET(雪!$A$1,0,0,2,2)",
        "[Other.xlsx]雪!$A$1",
        "'[Other.xlsx]雪'!$A$1",
        "雪!$A$1,雪!$A$2",
        "雪!$A:$C",
        "雪!$B$1:$A$1",
        "雪!$XFE$1",
        "雪!A$$1",
        "雪!A01",
        "'O''Brien! Data'!A1",
        "'O'Brien! Data'!A1",
        "[Name]",
        "1",
        "Unknown!A1",
    ] {
        write_named_ranges(
            root.path(),
            &format!(r#"<definedName name="Named">{expression}</definedName>"#),
        );
        let output = run(root.path(), &args);
        let report = json(&output);
        assert_eq!(output.status.code(), Some(3), "{expression}: {report}");
        assert_eq!(
            report["diagnostics"][0]["code"], "xlsx_defined_name_unsupported",
            "{expression}"
        );
        assert_eq!(report["workbook"], serde_json::Value::Null);
    }
    write_named_ranges(
        root.path(),
        r#"<definedName name="Named" localSheetId="0">雪!A1</definedName><definedName name="Named" localSheetId="0">雪!B1</definedName>"#,
    );
    let duplicate = run(root.path(), &args);
    assert_eq!(duplicate.status.code(), Some(2));
    assert_eq!(
        json(&duplicate)["diagnostics"][0]["code"],
        "xlsx_defined_name_ambiguous"
    );

    for extra in [
        vec!["--format", "docx"],
        vec!["--format", "xlsx", "--range", "A1"],
    ] {
        let mut args = vec!["--json", "extract", "absent", "--name", "Named"];
        args.extend(extra);
        let output = run(root.path(), &args);
        assert_eq!(output.status.code(), Some(2));
        assert_eq!(json(&output)["diagnostics"][0]["code"], "invalid_arguments");
    }
}

#[test]
fn named_range_binds_the_same_bounded_bytes_before_the_zip_decoder() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("named.xlsx");
    let bytes = write_named_ranges(
        root.path(),
        r#"<definedName name="Amount">雪!$B$1</definedName>"#,
    );
    let digest = fileforge_core::sha256_bytes(&bytes);
    let base = [
        "--json",
        "extract",
        "named.xlsx",
        "--format",
        "xlsx",
        "--name",
        "Amount",
    ];
    let checked = |expectation: &str| {
        let mut args = base.to_vec();
        args.extend(["--expect-sha256", expectation]);
        run(root.path(), &args)
    };
    for output in [run(root.path(), &base), checked(&digest.to_uppercase())] {
        let report = json(&output);
        assert!(output.status.success(), "{report}");
        assert_eq!(report["input"]["sha256"], digest);
        assert_eq!(report["input"]["bytes_hashed"], bytes.len());
        assert_eq!(report["input"]["size_bytes"], bytes.len());
        assert_eq!(
            report["workbook"]["selection"]["defined_name"]["requested_name"],
            "Amount"
        );
        assert_eq!(
            report["workbook"]["sheets"][0]["cells"][0]["value"]["value"],
            "8"
        );
    }
    assert_eq!(std::fs::read(&source).unwrap(), bytes);

    let normal = run(
        root.path(),
        &["--json", "extract", "named.xlsx", "--format", "xlsx"],
    );
    assert!(normal.status.success());
    let normal = json(&normal);
    assert!(normal["input"].get("sha256").is_none());
    assert!(normal["input"].get("bytes_hashed").is_none());
    let non_named = run(
        root.path(),
        &[
            "--json",
            "extract",
            "named.xlsx",
            "--format",
            "xlsx",
            "--expect-sha256",
            &digest,
        ],
    );
    assert_eq!(non_named.status.code(), Some(2));
    assert_eq!(
        json(&non_named)["diagnostics"][0]["code"],
        "invalid_arguments"
    );

    // A revision mismatch must short-circuit before the ZIP parser even when
    // the changed bytes cannot be opened as an OOXML package.
    let changed = b"not an OOXML package";
    std::fs::write(&source, changed).unwrap();
    let failure = checked(&digest);
    let report = json(&failure);
    assert_eq!(failure.status.code(), Some(2), "{report}");
    assert_eq!(report["diagnostics"][0]["code"], "document_source_changed");
    assert_eq!(report["workbook"], serde_json::Value::Null);
    assert!(report["input"].get("sha256").is_none());
    assert_eq!(report["input"]["bytes_hashed"], changed.len());
    let parse_failure = checked(&fileforge_core::sha256_bytes(changed));
    assert_eq!(parse_failure.status.code(), Some(3));
    assert_eq!(
        json(&parse_failure)["diagnostics"][0]["code"],
        "ooxml_container_mismatch"
    );
    assert_eq!(std::fs::read(&source).unwrap(), changed);

    std::fs::remove_file(&source).unwrap();
    let invalid_argument = checked("malformed digest");
    let report = json(&invalid_argument);
    assert_eq!(invalid_argument.status.code(), Some(2));
    assert_eq!(report["diagnostics"][0]["code"], "invalid_arguments");
    assert_eq!(report["input"]["bytes_probed"], 0);
}

#[test]
fn named_range_cell_pages_report_exact_sparse_counts_and_revision() {
    let root = tempfile::tempdir().unwrap();
    let bytes = write_named_ranges(
        root.path(),
        r#"<definedName name="Ledger">'O''Brien! Data'!A1:C2</definedName>"#,
    );
    let digest = fileforge_core::sha256_bytes(&bytes);
    let base = [
        "--json",
        "extract",
        "named.xlsx",
        "--format",
        "xlsx",
        "--name",
        "Ledger",
    ];
    let full = run(root.path(), &base);
    let full_report = json(&full);
    assert!(full.status.success(), "{full_report}");
    assert!(full_report["workbook"]["selection"]
        .get("cell_page")
        .is_none());
    let selected = &full_report["workbook"]["sheets"][0]["cells"];
    assert_eq!(selected.as_array().unwrap().len(), 3);

    for offset in 0..=3 {
        let offset_str = offset.to_string();
        let mut args = base.to_vec();
        args.extend(["--max-cells", "1", "--expect-sha256", &digest]);
        if offset != 0 {
            args.extend(["--cell-offset", &offset_str]);
        }
        let output = run(root.path(), &args);
        let report = json(&output);
        assert!(output.status.success(), "{report}");
        assert_eq!(report["input"]["sha256"], digest);
        let workbook = &report["workbook"];
        let count = usize::from(offset < 3);
        let end = offset + count;
        assert_eq!(workbook["selection"]["source_cell_count"], 5);
        assert_eq!(workbook["selection"]["source_sheet_count"], 2);
        assert_eq!(workbook["selection"]["returned_sheet_count"], 1);
        assert_eq!(workbook["selection"]["returned_cell_count"], count);
        assert_eq!(
            workbook["selection"]["cell_page"],
            serde_json::json!({
                "offset": offset, "max_cells": 1, "total_cells": 3, "returned_cells": count,
                "next_offset": (end < 3).then_some(end), "complete": end == 3,
            })
        );
        let only = &workbook["sheets"][0]["cells"];
        assert_eq!(only.as_array().unwrap().len(), count);
        if count == 1 {
            assert_eq!(only[0], selected[offset]);
        }
    }

    for (offset, max, pages, end, expected) in [
        (0, 1, 2, 2, vec![(0, 1, Some(1)), (1, 1, Some(2))]),
        (1, 1, 3, 3, vec![(1, 1, Some(2)), (2, 1, None)]),
        (3, 1, 2, 3, vec![(3, 0, None)]),
    ] {
        let mut args = base.to_vec();
        let (offset_arg, max_arg, pages_arg) =
            (offset.to_string(), max.to_string(), pages.to_string());
        args.extend([
            "--cell-offset",
            &offset_arg,
            "--max-cells",
            &max_arg,
            "--cell-pages",
            &pages_arg,
            "--expect-sha256",
            &digest,
        ]);
        let output = run(root.path(), &args);
        let report = json(&output);
        assert!(output.status.success(), "{report}");
        assert_eq!(report["input"]["sha256"], digest);
        let workbook = &report["workbook"];
        assert!(workbook["selection"].get("cell_page").is_none());
        let summaries: Vec<_> = expected
            .into_iter()
            .map(|(offset, count, next)| {
                serde_json::json!({
                    "offset": offset, "max_cells": max, "total_cells": 3,
                    "returned_cells": count, "next_offset": next, "complete": next.is_none(),
                })
            })
            .collect();
        assert_eq!(
            workbook["selection"]["cell_pages"],
            serde_json::json!(summaries)
        );
        assert_eq!(workbook["selection"]["returned_cell_count"], end - offset);
        assert_eq!(
            workbook["sheets"][0]["cells"].as_array().unwrap(),
            &selected.as_array().unwrap()[offset..end]
        );
    }
    let mut oversized = base.to_vec();
    oversized.extend(["--max-cells", "2000", "--cell-pages", "5"]);
    let error = run(root.path(), &oversized);
    assert_eq!(error.status.code(), Some(2));
    assert_eq!(
        json(&error)["diagnostics"][0]["code"],
        "invalid_xlsx_selection"
    );

    let mut out_of_range = base.to_vec();
    out_of_range.extend(["--cell-offset", "4", "--max-cells", "1"]);
    let error = run(root.path(), &out_of_range);
    let report = json(&error);
    assert_eq!(error.status.code(), Some(2));
    assert_eq!(report["diagnostics"][0]["code"], "invalid_xlsx_selection");
    assert_eq!(report["workbook"], serde_json::Value::Null);

    let mut stale = base.to_vec();
    stale.extend([
        "--cell-offset",
        "1",
        "--max-cells",
        "1",
        "--expect-sha256",
        "0000000000000000000000000000000000000000000000000000000000000000",
    ]);
    let error = run(root.path(), &stale);
    assert_eq!(error.status.code(), Some(2));
    assert_eq!(
        json(&error)["diagnostics"][0]["code"],
        "document_source_changed"
    );
    assert_eq!(
        std::fs::read(root.path().join("named.xlsx")).unwrap(),
        bytes
    );

    for invalid in [
        vec!["--cell-offset", "1"],
        vec!["--max-cells", "0"],
        vec!["--max-cells", "2001"],
        vec!["--cell-pages", "2"],
        vec!["--cell-pages", "9", "--max-cells", "1"],
        vec!["--cell-offset", "100001", "--max-cells", "1"],
    ] {
        let mut args = base.to_vec();
        args.extend(invalid);
        let error = run(root.path(), &args);
        assert_eq!(error.status.code(), Some(2));
        assert_eq!(json(&error)["diagnostics"][0]["code"], "invalid_arguments");
    }
    let error = run(
        root.path(),
        &[
            "--json",
            "extract",
            "absent",
            "--format",
            "xlsx",
            "--max-cells",
            "1",
        ],
    );
    assert_eq!(error.status.code(), Some(2));
    assert_eq!(json(&error)["diagnostics"][0]["code"], "invalid_arguments");

    let mut corrupt = bytes;
    let position = corrupt
        .windows(b"<v>8</v>".len())
        .position(|segment| segment == b"<v>8</v>")
        .unwrap();
    corrupt[position + 3] = b'9';
    std::fs::write(root.path().join("named.xlsx"), &corrupt).unwrap();
    for flags in [
        vec!["--max-cells", "1"],
        vec!["--max-cells", "1", "--cell-pages", "2"],
    ] {
        let mut args = base.to_vec();
        args.extend(flags);
        let error = run(root.path(), &args);
        let report = json(&error);
        assert!(
            !error.status.success(),
            "pagination omitted unselected-sheet validation: {report}"
        );
        assert_eq!(report["workbook"], serde_json::Value::Null);
    }
    assert_eq!(
        std::fs::read(root.path().join("named.xlsx")).unwrap(),
        corrupt
    );
}

#[test]
fn named_range_cell_pages_keep_formula_only_context_for_omitted_anchors() {
    let root = tempfile::tempdir().unwrap();
    let mut parts = fixture(
        r#"<row r="1"><c r="A1"><f t="shared" si="7" ref="A1:A2">3+2</f><v>5</v></c><c r="B1"><f t="array" ref="B1:B2">6+1</f><v>7</v></c></row><row r="2"><c r="A2"><f t="shared" si="7"/><v>9</v></c><c r="B2"><v>11</v></c></row>"#,
    );
    parts[2].1 = parts[2].1.replace("</workbook>", r#"<definedNames><definedName name="Full">雪!A1:B2</definedName><definedName name="OnlyMembers">雪!A2:B2</definedName></definedNames></workbook>"#);
    let bytes = archive(&parts);
    let source = root.path().join("named.xlsx");
    std::fs::write(&source, &bytes).unwrap();
    for (name, offset, outside) in [("Full", "2", false), ("OnlyMembers", "0", true)] {
        let output = run(
            root.path(),
            &[
                "--json",
                "extract",
                "named.xlsx",
                "--format",
                "xlsx",
                "--name",
                name,
                "--cell-offset",
                offset,
                "--max-cells",
                "2",
            ],
        );
        let report = json(&output);
        assert!(output.status.success(), "{report}");
        let workbook = &report["workbook"];
        let sheet = &workbook["sheets"][0];
        assert_eq!(workbook["selection"]["formula_anchor_count"], 2);
        assert_eq!(sheet["cells"][0]["row"], 2);
        assert_eq!(sheet["cells"][1]["row"], 2);
        for (anchor, formula) in sheet["formula_anchors"]
            .as_array()
            .unwrap()
            .iter()
            .zip(["3+2", "6+1"])
        {
            assert_eq!(anchor["row"], 1);
            assert_eq!(anchor["formula"], formula);
            assert_eq!(anchor["outside_selected_range"], outside);
            assert!(anchor.get("value").is_none());
            assert!(anchor.get("style_index").is_none());
        }
    }
    let first = run(
        root.path(),
        &[
            "--json",
            "extract",
            "named.xlsx",
            "--format",
            "xlsx",
            "--name",
            "Full",
            "--max-cells",
            "2",
        ],
    );
    assert!(first.status.success());
    assert_eq!(
        json(&first)["workbook"]["selection"]["formula_anchor_count"],
        0
    );
    let batch = run(
        root.path(),
        &[
            "--json",
            "extract",
            "named.xlsx",
            "--format",
            "xlsx",
            "--name",
            "Full",
            "--cell-offset",
            "1",
            "--max-cells",
            "1",
            "--cell-pages",
            "3",
        ],
    );
    let report = json(&batch);
    assert!(batch.status.success(), "{report}");
    let workbook = &report["workbook"];
    assert_eq!(workbook["selection"]["returned_cell_count"], 3);
    assert_eq!(workbook["selection"]["formula_anchor_count"], 1);
    assert_eq!(
        workbook["sheets"][0]["formula_anchors"][0]["formula"],
        "3+2"
    );
    assert_eq!(std::fs::read(&source).unwrap(), bytes);
}
