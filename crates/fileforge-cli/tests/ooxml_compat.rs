//! Contract tests for the explicit OOXML compatibility policy and transient
//! file exclusion. These are deliberately separate from `docx.rs` / `pptx.rs`,
//! which pin the historical strict subset via `--ooxml-compatibility strict`.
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
fn archive(parts: &[(&str, &str)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut directory = Vec::new();
    for (name, text) in parts {
        let bytes = text.as_bytes();
        let offset = out.len();
        let mut local = vec![0u8; 30];
        local[..4].copy_from_slice(b"PK\x03\x04");
        local[8..10].copy_from_slice(&0u16.to_le_bytes());
        local[14..18].copy_from_slice(&crc32(bytes).to_le_bytes());
        local[18..22].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
        local[22..26].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
        local[26..28].copy_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend(&local);
        out.extend(name.as_bytes());
        out.extend(bytes);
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
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
fn docx(body: &str) -> Vec<u8> {
    archive(&[
        (
            "[Content_Types].xml",
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="doc" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        (
            "word/document.xml",
            &format!(
                r#"<w:document xmlns:w="{W}" xmlns:v="urn:schemas-microsoft-com:vml"><w:body>{body}</w:body></w:document>"#
            ),
        ),
    ])
}

#[test]
fn default_policy_is_lossy_and_every_omission_is_declared() {
    let dir = tempfile::tempdir().unwrap();
    // `w:pPr/w:rPr` is a paragraph-mark property, not body text. The strict
    // subset rejects it; the compatibility policy omits it and says so.
    let body = "<w:p><w:pPr><w:rPr/></w:pPr><w:r><w:t>正文ABC</w:t></w:r></w:p>";
    std::fs::write(dir.path().join("x"), docx(body)).unwrap();

    let strict = run(
        dir.path(),
        &[
            "--ooxml-compatibility",
            "strict",
            "--json",
            "extract",
            "x",
            "--format",
            "docx",
        ],
    );
    assert_eq!(strict.status.code(), Some(3));
    assert_eq!(json(&strict)["diagnostics"][0]["code"], "unsupported_docx");

    let lossy = run(dir.path(), &["--json", "extract", "x", "--format", "docx"]);
    assert_eq!(lossy.status.code(), Some(0), "{lossy:?}");
    let doc = json(&lossy);
    assert_eq!(doc["status"], "success");
    assert_eq!(doc["fidelity"], "lossy_partial_content");
    assert!(
        doc["document"]["text"]
            .as_str()
            .unwrap()
            .contains("正文ABC"),
        "body text must never be omitted"
    );
    let codes: Vec<&str> = doc["losses"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|d| d["code"].as_str())
        .collect();
    assert!(codes.contains(&"ooxml_omitted_markup"), "{codes:?}");
    let body_only = json(&run(
        dir.path(),
        &["--json", "document", "x", "--docx-body"],
    ));
    for key in ["fidelity", "losses", "warnings", "diagnostics"] {
        assert_eq!(body_only[key], doc[key], "{key}");
    }
    assert!(
        doc["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["code"] == "ooxml_compatibility_policy"),
        "a successful lossy result must also warn in the report"
    );
    let converted = run(
        dir.path(),
        &["--json", "convert", "x", "--format", "docx", "--to", "html"],
    );
    assert_eq!(converted.status.code(), Some(0), "{converted:?}");
    let converted = json(&converted);
    assert_eq!(converted["fidelity"], "lossy_partial_content");
    assert_eq!(converted["losses"], doc["losses"]);
    assert!(converted["html"].as_str().unwrap().contains("正文ABC"));
    assert!(converted["notices"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n["code"] == "docx_html_subset"));
}

#[test]
fn lossy_docx_omits_inert_section_page_numbering_and_records_the_loss() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("word.docx");
    let paragraph = "<w:p><w:r><w:t>正文</w:t></w:r></w:p>";
    let write_section = |property: &str| {
        std::fs::write(
            &source,
            docx(&format!("{paragraph}<w:sectPr>{property}</w:sectPr>")),
        )
        .unwrap();
    };
    write_section(r#"<w:pgNumType w:fmt="decimal" w:start="3"/>"#);
    let lossy = run(dir.path(), &["--json", "document", "word.docx"]);
    assert_eq!(lossy.status.code(), Some(0), "{}", json(&lossy));
    let report = json(&lossy);
    assert_eq!(report["text"], "正文");
    assert_eq!(report["fidelity"], "lossy_partial_content");
    assert_eq!(report["losses"][0]["code"], "ooxml_omitted_markup");
    assert!(report["losses"][0]["message"]
        .as_str()
        .unwrap()
        .contains("sectPr/pgNumType"));
    let strict = run(
        dir.path(),
        &[
            "--ooxml-compatibility",
            "strict",
            "--json",
            "document",
            "word.docx",
        ],
    );
    assert_eq!(strict.status.code(), Some(3));
    for markup in [
        "<w:pgNumType>意外文本</w:pgNumType>",
        "<w:pgNumType><w:t>意外文本</w:t></w:pgNumType>",
        "<v:pgNumType/>",
        r#"<w:pgNumType v:id="unexpected"/>"#,
    ] {
        write_section(markup);
        let rejected = run(dir.path(), &["--json", "document", "word.docx"]);
        assert_eq!(rejected.status.code(), Some(3), "{}", json(&rejected));
        assert!(json(&rejected)["text"].as_str().is_none_or(str::is_empty));
    }
    let caps = json(&run(dir.path(), &["--json", "capabilities"]));
    assert_eq!(
        caps["ooxml_compatibility"]["lossy"]["docx_omits_section_page_numbering"],
        true
    );
}

#[test]
fn clean_text_and_ooxml_keep_scope_information_without_false_warnings() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("text"), "普通正文\n").unwrap();
    std::fs::write(
        dir.path().join("word"),
        docx("<w:p><w:r><w:t>正文</w:t></w:r></w:p>"),
    )
    .unwrap();
    for args in [
        vec!["--json", "document", "text"],
        vec!["--json", "extract", "word", "--format", "docx"],
        vec![
            "--json", "convert", "word", "--format", "docx", "--to", "html",
        ],
    ] {
        let output = run(dir.path(), &args);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        let report = json(&output);
        assert_eq!(report["warnings"], serde_json::json!([]));
        assert_eq!(report["losses"], serde_json::json!([]));
        assert!(!report["notices"].as_array().unwrap().is_empty());
        assert!(output.stderr.is_empty());
    }
}

#[test]
fn vml_textbox_text_is_linearized_and_never_silently_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let body = concat!(
        "<w:p><w:r>",
        "<w:pict><v:shape><v:textbox><w:txbxContent>",
        "<w:p><w:r><w:t>文本框里的字</w:t></w:r></w:p>",
        "<w:p><w:r><w:t>第二段</w:t></w:r></w:p>",
        "</w:txbxContent></v:textbox></v:shape></w:pict>",
        "<w:t>正文</w:t></w:r></w:p>"
    );
    std::fs::write(dir.path().join("x"), docx(body)).unwrap();
    let out = run(dir.path(), &["--json", "extract", "x", "--format", "docx"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let doc = json(&out);
    let text = doc["document"]["text"].as_str().unwrap();
    assert!(text.contains("文本框里的字"), "{text:?}");
    assert!(text.contains("第二段"), "{text:?}");
    assert!(text.contains("正文"), "{text:?}");
    let codes: Vec<&str> = doc["losses"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|d| d["code"].as_str())
        .collect();
    assert!(codes.contains(&"ooxml_textbox_linearized"), "{codes:?}");
}

#[test]
fn coordinate_numbers_are_not_treated_as_body_text() {
    let dir = tempfile::tempdir().unwrap();
    // `wp:posOffset` holds layout coordinates as element text. It must not
    // keep an otherwise-inert drawing alive under the compatibility policy.
    let body = concat!(
        "<w:p><w:r>",
        "<w:drawing><wp:anchor xmlns:wp=\"urn:wp\"><wp:positionH><wp:posOffset>16535409</wp:posOffset></wp:positionH></wp:anchor></w:drawing>",
        "<w:t>保留</w:t></w:r></w:p>"
    );
    std::fs::write(dir.path().join("x"), docx(body)).unwrap();
    let out = run(dir.path(), &["--json", "extract", "x", "--format", "docx"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let doc = json(&out);
    assert!(doc["document"]["text"].as_str().unwrap().contains("保留"));
}

#[test]
fn transient_files_are_excluded_and_can_be_opted_back_in() {
    let dir = tempfile::tempdir().unwrap();
    let names = [
        "~$报告.docx",
        ".~lock.草稿.docx#",
        ".~中文.docx",
        "draft.tmp",
        "Thumbs.db",
    ];
    for name in names {
        std::fs::write(dir.path().join(name), b"not a zip").unwrap();
    }
    std::fs::write(dir.path().join("real.txt"), b"hello").unwrap();

    for name in names {
        let out = run(dir.path(), &["--json", "extract", name, "--format", "docx"]);
        assert_eq!(out.status.code(), Some(3), "{name}: {out:?}");
        assert_eq!(
            json(&out)["diagnostics"][0]["code"],
            "transient_file_excluded",
            "{name}"
        );
    }
    // Explicit opt-in reaches the real extraction path (and reports the real
    // reason for failure instead of the exclusion).
    let included = run(
        dir.path(),
        &[
            "--include-transient",
            "--json",
            "extract",
            "~$报告.docx",
            "--format",
            "docx",
        ],
    );
    assert_ne!(
        json(&included)["diagnostics"][0]["code"],
        "transient_file_excluded"
    );

    // Batch keeps the original index/path/reason in a `skipped` array and
    // still inspects the ordinary file.
    let batch = run(
        dir.path(),
        &[
            "--json",
            "batch",
            "~$报告.docx",
            "real.txt",
            "draft.tmp",
            "Thumbs.db",
        ],
    );
    let value = json(&batch);
    assert_eq!(value["reports"].as_array().unwrap().len(), 1);
    let skipped = value["skipped"].as_array().unwrap();
    assert_eq!(skipped.len(), 3);
    assert_eq!(skipped[0]["index"], 0);
    assert_eq!(skipped[0]["reason"], "office_lock_sidecar");
    assert_eq!(skipped[1]["index"], 2);
    assert_eq!(skipped[1]["reason"], "temporary_file");
    assert_eq!(skipped[2]["reason"], "system_metadata_file");
}

#[test]
fn non_zip_container_is_classified_accurately_and_security_budget_still_holds() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("fake.xlsx"), b"\x89\x7d\x1c\x00 not a zip").unwrap();
    let out = run(
        dir.path(),
        &["--json", "extract", "fake.xlsx", "--format", "xlsx"],
    );
    assert_eq!(out.status.code(), Some(3));
    assert_eq!(
        json(&out)["diagnostics"][0]["code"],
        "ooxml_container_mismatch"
    );

    // The compatibility policy raises the format ceiling but never overrides
    // an explicit `--max-bytes`; security rejection keeps exit code 4.
    std::fs::write(dir.path().join("small.docx"), docx("<w:p/>")).unwrap();
    for policy in ["strict", "lossy"] {
        let limited = run(
            dir.path(),
            &[
                "--ooxml-compatibility",
                policy,
                "--max-bytes",
                "1",
                "--json",
                "extract",
                "small.docx",
                "--format",
                "docx",
            ],
        );
        assert_eq!(limited.status.code(), Some(4), "{policy}: {limited:?}");
        assert_eq!(
            json(&limited)["diagnostics"][0]["code"],
            "security_rejected"
        );
    }
}

#[test]
fn capabilities_advertise_both_new_policies() {
    let dir = tempfile::tempdir().unwrap();
    let caps = json(&run(dir.path(), &["--json", "capabilities"]));
    assert_eq!(caps["ooxml_compatibility"]["default"], "lossy");
    assert_eq!(
        caps["ooxml_compatibility"]["lossy"]["security_checks_relaxed"],
        false
    );
    let loss_codes = caps["ooxml_compatibility"]["lossy"]["loss_codes"]
        .as_array()
        .unwrap();
    for expected in [
        "ooxml_omitted_markup",
        "ooxml_omitted_shape",
        "ooxml_omitted_orphan_part",
        "ooxml_textbox_linearized",
    ] {
        assert!(
            loss_codes.iter().any(|v| v.as_str() == Some(expected)),
            "missing {expected} in capabilities"
        );
    }
    assert_eq!(caps["transient_file_exclusion"]["default_excludes"], true);
    assert_eq!(
        caps["transient_file_exclusion"]["scope"],
        "leaf_filename_only"
    );
}
