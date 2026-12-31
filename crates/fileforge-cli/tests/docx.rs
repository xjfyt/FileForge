#![cfg(any(unix, windows))]
use std::process::{Command, Output};
fn run(root: &std::path::Path, args: &[&str]) -> Output {
    // This suite pins the historical fail-closed DOCX subset. The CLI default
    // is the explicitly-declared `lossy` policy, so opt back into `strict`
    // here; lossy behaviour has its own dedicated tests below.
    run_with_policy(root, "strict", args)
}
fn run_with_policy(root: &std::path::Path, policy: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .arg("--root")
        .arg(root)
        .arg("--ooxml-compatibility")
        .arg(policy)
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
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

#[test]
fn navigation_preserves_outline_levels_cached_count_blocks_and_revision() {
    const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    const PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
    const PROPS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/extended-properties";
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("guide.docx");
    let heading = "雪".repeat(260);
    let body = format!(
        r#"<w:p><w:pPr><w:pStyle w:val="Derived"/></w:pPr><w:r><w:t>{heading}</w:t></w:r></w:p>
        <w:tbl><w:tr><w:tc><w:p><w:r><w:t>cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
        <w:p><w:pPr><w:pStyle w:val="Derived"/><w:outlineLvl w:val="9"/></w:pPr><w:r><w:t>private body marker</w:t></w:r></w:p>
        <w:p><w:pPr><w:outlineLvl w:val="1"/></w:pPr><w:r><w:t>Direct</w:t></w:r></w:p>"#
    );
    let parts = [
        ("[Content_Types].xml".into(), r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/><Override PartName="/meta/cache.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/></Types>"#.into()),
        ("_rels/.rels".into(), format!(r#"<Relationships xmlns="{PACKAGE}"><Relationship Id="doc" Type="{R}/officeDocument" Target="word/document.xml"/><Relationship Id="p" Type="{R}/extended-properties" Target="meta/cache.xml"/></Relationships>"#)),
        ("word/_rels/document.xml.rels".into(), format!(r#"<Relationships xmlns="{PACKAGE}"><Relationship Id="s" Type="{R}/styles" Target="styles.xml"/></Relationships>"#)),
        ("word/document.xml".into(), format!(r#"<w:document xmlns:w="{W}"><w:body>{body}</w:body></w:document>"#)),
        ("word/styles.xml".into(), format!(r#"<w:styles xmlns:w="{W}"><w:style w:type="paragraph" w:styleId="Derived"><w:basedOn w:val="Base"/></w:style><w:style w:type="paragraph" w:styleId="Base"><w:pPr><w:outlineLvl w:val="2"/></w:pPr></w:style></w:styles>"#)),
        ("meta/cache.xml".into(), format!(r#"<Properties xmlns="{PROPS}"><Pages>7</Pages></Properties>"#)),
    ];
    std::fs::write(&source, archive(&parts)).unwrap();

    let out = run(
        dir.path(),
        &[
            "--json",
            "document-outline",
            "guide.docx",
            "--max-entries",
            "1",
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let first = json(&out);
    let info = &first["document_outline"];
    assert_eq!(info["block_count"], 4);
    assert_eq!(info["next_block"], 4);
    assert_eq!(
        info["pagination"],
        serde_json::json!({"count":7,"basis":"cached_producer","freshness":"unknown"})
    );
    assert_eq!(
        info["headings"][0],
        serde_json::json!({"block":1,"level":3,"text":"雪".repeat(256),"text_truncated":true})
    );
    assert!(!String::from_utf8_lossy(&out.stdout).contains("private body marker"));
    let digest = first["input"]["sha256"].as_str().unwrap();

    let out = run(
        dir.path(),
        &[
            "--json",
            "document-outline",
            "guide.docx",
            "--start-block",
            "4",
            "--expect-sha256",
            digest,
        ],
    );
    assert!(out.status.success());
    assert_eq!(
        json(&out)["document_outline"]["headings"],
        serde_json::json!([{"block":4,"level":2,"text":"Direct","text_truncated":false}])
    );

    let out = run(
        dir.path(),
        &[
            "--json",
            "document-blocks",
            "guide.docx",
            "--start-block",
            "2",
            "--max-output-bytes",
            "60",
            "--expect-sha256",
            digest,
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let report = json(&out);
    let result = &report["document_blocks"];
    assert_eq!(
        result["blocks"],
        serde_json::json!([{"block":2,"kind":"table","rows":[[["cell"]]]}])
    );
    assert_eq!(result["next_block"], 3);
    assert_eq!(
        result["block_payload_bytes"],
        serde_json::to_vec(&result["blocks"]).unwrap().len()
    );

    let out = run(
        dir.path(),
        &[
            "--json",
            "document-blocks",
            "guide.docx",
            "--max-output-bytes",
            "60",
        ],
    );
    assert_eq!(out.status.code(), Some(4));
    assert!(json(&out)["document_blocks"].is_null());

    let mut modified = parts;
    modified[5].1 = modified[5].1.replace("7", "8");
    std::fs::write(&source, archive(&modified)).unwrap();
    let out = run(
        dir.path(),
        &[
            "--json",
            "document-blocks",
            "guide.docx",
            "--start-block",
            "3",
            "--expect-sha256",
            digest,
        ],
    );
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        json(&out)["diagnostics"][0]["code"],
        "document_source_changed"
    );
}

fn fixture(body: &str) -> Vec<u8> {
    fixture_with_relationships(body, "")
}
fn fixture_with_relationships(body: &str, relationships: &str) -> Vec<u8> {
    let mut parts = vec![
        ("[Content_Types].xml".into(), r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#.into()),
        ("_rels/.rels".into(), r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="doc" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.into()),
        ("word/document.xml".into(), format!(r#"<w:document xmlns:w="{W}" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body>{body}</w:body></w:document>"#)),
    ];
    if !relationships.is_empty() {
        parts.push(("word/_rels/document.xml.rels".into(), format!(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{relationships}</Relationships>"#)));
    }
    archive(&parts)
}

#[test]
fn document_docx_body_binds_the_ordinary_text_and_navigation_to_source_bytes() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("guide.bin");
    let bytes = fixture("<w:p><w:r><w:t>正文雪</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>");
    std::fs::write(&input, &bytes).unwrap();
    let baseline = json(&run(directory.path(), &["--json", "document", "guide.bin"]));
    assert!(baseline["input"].get("sha256").is_none());
    assert!(baseline.get("revision_view").is_none());
    let digest = fileforge_core::sha256_bytes(&bytes);
    let receipt = json(&run(
        directory.path(),
        &["--json", "document", "guide.bin", "--docx-body"],
    ));
    assert_eq!(receipt["schema_version"], "1.0");
    assert!(receipt.get("revision_view").is_none());
    for field in [
        "format",
        "source",
        "fidelity",
        "text",
        "text_chars",
        "sections",
        "warnings",
        "losses",
        "diagnostics",
    ] {
        assert_eq!(receipt[field], baseline[field], "{field}");
    }
    assert_eq!(receipt["status"], "success");
    assert_eq!(receipt["engine"], "fileforge-docx-subset");
    let message = |value: &serde_json::Value| {
        value["notices"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["code"] == "docx_subset")
            .unwrap()["message"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let concise = message(&receipt);
    assert!(concise.len() <= 384);
    assert!(concise.contains("XML order") && concise.contains("Hidden text"));
    assert!(!concise.contains("Markdown"));
    assert!(message(&baseline).contains("Markdown"));
    assert_eq!(receipt["input"]["sha256"], digest);
    assert_eq!(receipt["input"]["bytes_hashed"], bytes.len());
    assert_eq!(receipt["input"]["size_bytes"], bytes.len());
    assert_eq!(receipt["input"]["detected_format"], "ooxml_word");
    assert_eq!(
        receipt["sections"],
        serde_json::json!([{"name":"Body","text":"正文雪\n\ncell"}])
    );
    assert_eq!(receipt["pages"], serde_json::Value::Null);
    assert_eq!(receipt["needs_ocr"], false);

    let without_sections = run(
        directory.path(),
        &[
            "--json",
            "document",
            "guide.bin",
            "--docx-body",
            "--no-sections",
            "--expect-sha256",
            &digest.to_uppercase(),
        ],
    );
    assert!(without_sections.status.success());
    let without_sections = json(&without_sections);
    assert_eq!(without_sections["sections"], serde_json::json!([]));
    assert_eq!(without_sections["text"], receipt["text"]);
    assert_eq!(without_sections["input"]["sha256"], digest);
    assert_eq!(without_sections["notices"], receipt["notices"]);

    let blocks = run(
        directory.path(),
        &[
            "--json",
            "document-blocks",
            "guide.bin",
            "--start-block",
            "2",
            "--expect-sha256",
            &digest,
        ],
    );
    assert!(blocks.status.success());
    let blocks = json(&blocks);
    assert_eq!(blocks["input"]["sha256"], digest);
    assert_eq!(
        blocks["document_blocks"]["blocks"],
        serde_json::json!([
            {"block":2,"kind":"table","rows":[[["cell"]]]}
        ])
    );
    assert_eq!(std::fs::read(input).unwrap(), bytes);
}

#[test]
fn document_docx_body_revision_view_is_read_only_and_bound_to_the_original() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("tracked.docx");
    let bytes = fixture(concat!(
        "<w:p><w:r><w:t>交付</w:t></w:r>",
        r#"<w:del w:id="1" w:author="A"><w:r><w:delText>周一</w:delText></w:r></w:del>"#,
        r#"<w:ins w:id="2" w:author="B"><w:r><w:t>周三</w:t></w:r></w:ins>"#,
        "<w:r><w:t>。</w:t></w:r></w:p>"
    ));
    std::fs::write(&source, &bytes).unwrap();
    let digest = fileforge_core::sha256_bytes(&bytes);
    let args = ["--json", "document", "tracked.docx", "--docx-body"];
    for policy in ["strict", "lossy"] {
        let original = run_with_policy(directory.path(), policy, &args);
        assert_eq!(original.status.code(), Some(3));
        let original = json(&original);
        assert_eq!(original["diagnostics"][0]["code"], "unsupported_docx");
        assert_eq!(original["text"], "");
        assert!(original.get("revision_view").is_none());
        for (view, expected) in [("accepted", "交付周三。"), ("rejected", "交付周一。")] {
            let mut selected = args.to_vec();
            selected.extend(["--revision-view", view, "--expect-sha256", &digest]);
            if policy == "lossy" {
                selected.push("--no-sections");
            }
            let output = run_with_policy(directory.path(), policy, &selected);
            assert!(output.status.success(), "{output:?}");
            let report = json(&output);
            assert_eq!(report["revision_view"], view);
            assert!(report["notices"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["code"] == "docx_revision_view"));
            assert_eq!(report["text"], expected);
            assert_eq!(report["text_chars"], expected.chars().count());
            assert_eq!(report["input"]["sha256"], digest);
            assert_eq!(report["input"]["bytes_hashed"], bytes.len());
            let sections = if policy == "lossy" {
                serde_json::json!([])
            } else {
                serde_json::json!([{"name":"Body", "text":expected}])
            };
            assert_eq!(report["sections"], sections);
            assert_eq!(std::fs::read(&source).unwrap(), bytes);
        }
    }
    let mut stale = args.to_vec();
    let wrong = "0".repeat(64);
    stale.extend(["--revision-view", "accepted", "--expect-sha256", &wrong]);
    let output = run(directory.path(), &stale);
    assert_eq!(output.status.code(), Some(2));
    let report = json(&output);
    assert_eq!(report["diagnostics"][0]["code"], "document_source_changed");
    assert_eq!(report["text"], "");
    assert!(report.get("revision_view").is_none());
}

#[test]
fn revision_view_keeps_compatibility_losses_and_rejects_complex_hidden_changes() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("x");
    let args = ["--json", "document", "x", "--docx-body", "--revision-view"];
    let mut selected = args.to_vec();
    selected.push("accepted");
    let body = r#"<w:p><w:pPr><w:rPr/></w:pPr><w:ins w:id="1" w:author="A"><w:r><w:t>新增</w:t></w:r></w:ins></w:p>"#;
    std::fs::write(&source, fixture(body)).unwrap();
    let output = run_with_policy(directory.path(), "lossy", &selected);
    assert!(output.status.success(), "{output:?}");
    let report = json(&output);
    assert_eq!(report["text"], "新增");
    assert_eq!(report["revision_view"], "accepted");
    assert_eq!(report["fidelity"], "lossy_partial_content");
    for (field, code) in [
        ("losses", "ooxml_omitted_markup"),
        ("warnings", "ooxml_compatibility_policy"),
    ] {
        assert!(report[field]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["code"] == code));
    }

    for (change, exit) in [
        (
            r#"<w:del w:id="1" w:author="A"><w:ins w:id="2" w:author="B"><w:r><w:t>nested</w:t></w:r></w:ins></w:del>"#,
            3,
        ),
        (
            r#"<w:moveTo w:id="3" w:author="A"><w:r><w:t>moved</w:t></w:r></w:moveTo>"#,
            3,
        ),
        (
            r#"<w:del w:id="4"><w:r><w:t>wrong-deletion-child</w:t></w:r></w:del>"#,
            3,
        ),
        (r#"<w:ins><w:r><w:t>missing-id</w:t></w:r></w:ins>"#, 2),
        (r#"<w:ins w:id="5"/>"#, 3),
        (
            r#"<w:r><w:rPr><w:rPrChange w:id="6"><w:rPr/></w:rPrChange></w:rPr><w:t>format</w:t></w:r>"#,
            3,
        ),
    ] {
        let complex = fixture(&format!("<w:p><w:r><w:t>prefix</w:t></w:r>{change}</w:p>"));
        std::fs::write(&source, complex).unwrap();
        for policy in ["strict", "lossy"] {
            for view in ["accepted", "rejected"] {
                let mut selected = args.to_vec();
                selected.push(view);
                let output = run_with_policy(directory.path(), policy, &selected);
                assert_eq!(output.status.code(), Some(exit), "{change}: {output:?}");
                let report = json(&output);
                assert_eq!(report["text"], "");
                assert_eq!(report["sections"], serde_json::json!([]));
                let code = if exit == 2 {
                    "invalid_docx"
                } else {
                    "unsupported_docx"
                };
                assert_eq!(report["diagnostics"][0]["code"], code);
                assert!(report.get("revision_view").is_none());
            }
        }
    }
}

#[test]
fn revision_view_requires_json_docx_body_and_an_explicit_known_value() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("x"), fixture("<w:p/>")).unwrap();
    for args in [
        &["document", "x", "--docx-body"][..],
        &["--json", "document", "x"],
        &["--json", "document", "x", "--include-speaker-notes"],
        &["--json", "document", "x", "--sections-only"],
        &["--json", "document", "x", "--docx-body", "--pages", "1"],
        &["--json", "extract", "x", "--format", "docx"],
        &["--json", "document-blocks", "x"],
    ] {
        let mut invalid = args.to_vec();
        invalid.extend(["--revision-view", "accepted"]);
        let output = run(dir.path(), &invalid);
        assert_eq!(output.status.code(), Some(2), "{invalid:?}");
    }
    let output = run(
        dir.path(),
        &[
            "--json",
            "document",
            "x",
            "--docx-body",
            "--revision-view",
            "both",
        ],
    );
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn document_docx_body_rejects_mismatches_before_decoding_and_never_emits_partial_text() {
    let directory = tempfile::tempdir().unwrap();
    let name = "broken.docx";
    let bytes = fixture("<w:p><w:r><w:t>header</w:t></w:r></w:p><w:p>");
    std::fs::write(directory.path().join(name), &bytes).unwrap();
    let bad = run(
        directory.path(),
        &[
            "--json",
            "document",
            name,
            "--docx-body",
            "--expect-sha256",
            &"0".repeat(64),
        ],
    );
    assert_eq!(bad.status.code(), Some(2));
    let bad = json(&bad);
    assert_eq!(bad["diagnostics"][0]["code"], "document_source_changed");
    assert!(bad["input"].get("sha256").is_none());
    assert_eq!(bad["text"], "");
    assert_eq!(bad["sections"], serde_json::json!([]));

    let correct = fileforge_core::sha256_bytes(&bytes);
    let invalid = run(
        directory.path(),
        &[
            "--json",
            "document",
            name,
            "--docx-body",
            "--expect-sha256",
            &correct,
        ],
    );
    assert!(!invalid.status.success());
    let invalid = json(&invalid);
    assert_eq!(invalid["diagnostics"][0]["code"], "invalid_docx");
    assert_eq!(invalid["text"], "");
    assert_eq!(invalid["sections"], serde_json::json!([]));

    let invalid_digest = run(
        directory.path(),
        &[
            "--json",
            "document",
            "missing.docx",
            "--docx-body",
            "--expect-sha256",
            "not-a-digest",
        ],
    );
    assert_eq!(invalid_digest.status.code(), Some(2));
    assert_eq!(
        json(&invalid_digest)["diagnostics"][0]["code"],
        "invalid_arguments"
    );
    let conflict = run(
        directory.path(),
        &["--json", "document", name, "--docx-body", "--pages", "1"],
    );
    assert_eq!(conflict.status.code(), Some(2));
    let without_json = run(directory.path(), &["document", name, "--docx-body"]);
    assert_eq!(without_json.status.code(), Some(2));
    assert!(without_json.stdout.is_empty());
    let resource = run(
        directory.path(),
        &[
            "--json",
            "--max-bytes",
            "8",
            "document",
            name,
            "--docx-body",
        ],
    );
    assert_eq!(resource.status.code(), Some(4));
    assert_eq!(json(&resource)["text"], "");

    let empty = fixture("");
    std::fs::write(directory.path().join("empty.docx"), empty).unwrap();
    let output = run(
        directory.path(),
        &["--json", "document", "empty.docx", "--docx-body"],
    );
    assert!(output.status.success());
    let output = json(&output);
    assert_eq!(output["text"], "");
    assert_eq!(
        output["sections"],
        serde_json::json!([{"name":"Body","text":""}])
    );
}

#[test]
fn docx_complete_safe_output_and_input_preservation() {
    let dir = tempfile::tempdir().unwrap();
    let bytes = fixture("<w:p><w:r><w:t># [x](javascript:bad) &lt;script&gt;雪</w:t><w:tab/><w:t>end</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>&lt;img&gt;&amp;</w:t></w:r></w:p></w:tc></w:tr></w:tbl>");
    let path = dir.path().join("document.bin");
    std::fs::write(&path, &bytes).unwrap();
    let out = run(
        dir.path(),
        &["--json", "extract", "document.bin", "--format", "docx"],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(out.stderr.is_empty());
    let report = json(&out);
    assert_eq!(report["document"]["blocks"].as_array().unwrap().len(), 2);
    assert_eq!(
        report["document"]["text"],
        "# [x](javascript:bad) <script>雪\tend\n\n<img>&"
    );
    let md = report["document"]["markdown"].as_str().unwrap();
    assert!(md.contains("&lt;script&gt;"));
    assert!(md.contains("&lt;img&gt;&amp;"));
    assert!(!md.contains("<script>"));
    assert!(!md.contains("<img>"));
    assert!(!md.contains("<th>"));
    assert!(md.contains(r"\[x\]\(javascript\:bad\)"));
    assert_eq!(report["outputs"], serde_json::json!([]));
    assert_eq!(report["fidelity"], "body_text_only");
    assert!(report["notices"]
        .as_array()
        .unwrap()
        .iter()
        .any(|x| x["code"] == "docx_subset"));
    let human = run(dir.path(), &["extract", "document.bin", "--format", "docx"]);
    assert!(human.status.success());
    let text = String::from_utf8(human.stdout).unwrap();
    assert!(text.contains("not visible/rendered text"));
    assert!(text.contains("inherited hidden text"));
    let encoded = text.split_once('\n').unwrap().1;
    assert!(serde_json::from_str::<serde_json::Value>(encoded).unwrap()["document"].is_object());
    assert_eq!(std::fs::read(path).unwrap(), bytes);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}
#[test]
fn docx_unsupported_and_limits_have_no_partial_document() {
    let dir = tempfile::tempdir().unwrap();
    for body in [
        "<w:p><w:r><w:t>earlier</w:t><w:drawing/></w:r></w:p>",
        "<w:p><w:pPr><w:numPr><w:numberingChange/></w:numPr></w:pPr><w:r><w:t>list</w:t></w:r></w:p>",
    ] {
        std::fs::write(dir.path().join("x"), fixture(body)).unwrap();
        let out = run(dir.path(), &["--json", "extract", "x", "--format", "docx"]);
        assert_eq!(out.status.code(), Some(3));
        assert!(out.stderr.is_empty());
        assert!(json(&out)["document"].is_null());
        let human = run(dir.path(), &["extract", "x", "--format", "docx"]);
        assert_eq!(human.status.code(), Some(3));
        assert!(!String::from_utf8(human.stdout).unwrap().contains("earlier"));
    }
    for args in [
        vec![
            "--json",
            "--max-bytes",
            "1",
            "extract",
            "x",
            "--format",
            "docx",
        ],
        vec!["--json", "extract", "../x", "--format", "docx"],
    ] {
        let out = run(dir.path(), &args);
        assert_eq!(out.status.code(), Some(4));
        assert!(json(&out)["document"].is_null());
    }
}
#[test]
fn docx_capabilities_and_explicit_format() {
    let dir = tempfile::tempdir().unwrap();
    let caps = json(&run(dir.path(), &["--json", "capabilities"]));
    assert!(caps["extraction_formats"]
        .as_array()
        .unwrap()
        .contains(&serde_json::json!("docx")));
    assert_eq!(caps["docx_support"]["styles_resolved"], false);
    assert_eq!(caps["docx_support"]["rendering_performed"], false);
    assert_eq!(
        caps["docx_extraction_limits"]["max_json_bytes"],
        16 * 1024 * 1024
    );
    let out = run(dir.path(), &["--json", "extract", "x.docx"]);
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn docx_json_expansion_is_bounded_before_any_stdout() {
    let dir = tempfile::tempdir().unwrap();
    let paragraph = format!("<w:p><w:r><w:t>{}</w:t></w:r></w:p>", "#".repeat(60_000));
    let bytes = fixture(&paragraph.repeat(60));
    assert!(bytes.len() < 4 * 1024 * 1024);
    std::fs::write(dir.path().join("x"), bytes).unwrap();
    // Core can extract this input, but JSON escaping of Markdown crosses 16 MiB.
    let policy = fileforge_core::Policy::new(dir.path(), 4 * 1024 * 1024).unwrap();
    assert!(
        fileforge_core::docx::extract(&policy, std::path::Path::new("x"))
            .document
            .is_some()
    );
    for json_mode in [true, false] {
        let mut args = vec!["extract", "x", "--format", "docx"];
        if json_mode {
            args.push("--json");
        }
        let out = run(dir.path(), &args);
        assert_eq!(out.status.code(), Some(4));
        assert!(out.stdout.len() < 2000);
        assert!(out.stderr.is_empty());
        if json_mode {
            assert!(json(&out)["document"].is_null());
            assert_eq!(json(&out)["diagnostics"][0]["code"], "security_rejected");
        }
        assert!(!out.stdout.windows(100).any(|w| w == [b'#'; 100]));
    }
}

#[test]
fn docx_hyperlinks_are_inert_metadata_in_both_modes() {
    let dir = tempfile::tempdir().unwrap();
    let body = r#"<w:p><w:r><w:t>雪</w:t></w:r><w:hyperlink r:id="link" w:anchor="missing"><w:r><w:t>[click]&lt;img&gt;😀</w:t></w:r></w:hyperlink></w:p><w:tbl><w:tr><w:tc><w:p/><w:p><w:hyperlink w:anchor="bookmark"><w:r><w:t>inside</w:t></w:r></w:hyperlink></w:p></w:tc></w:tr></w:tbl>"#;
    let relations = r#"<Relationship Id="link" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="javascript:alert(1)&amp;x=&lt;script&gt;&#xA;next" TargetMode="External"/>"#;
    std::fs::write(
        dir.path().join("x"),
        fixture_with_relationships(body, relations),
    )
    .unwrap();
    let body_only = json(&run(
        dir.path(),
        &["--json", "document", "x", "--docx-body"],
    ));
    assert!(body_only["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|warning| warning["code"] == "docx_hyperlinks"));
    for json_mode in [true, false] {
        let mut args = vec!["extract", "x", "--format", "docx"];
        if json_mode {
            args.push("--json");
        }
        let out = run(dir.path(), &args);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
        assert!(out.stderr.is_empty());
        let output = String::from_utf8(out.stdout).unwrap();
        let report: serde_json::Value = if json_mode {
            serde_json::from_str(&output).unwrap()
        } else {
            assert!(output.contains("untrusted inert metadata"));
            assert!(output.contains("never fetched, safety-checked"));
            serde_json::from_str(output.split_once('\n').unwrap().1).unwrap()
        };
        let doc = &report["document"];
        assert_eq!(doc["hyperlinks"][0]["start_byte"], 3);
        assert_eq!(doc["hyperlinks"][0]["end_byte"], 3 + "[click]<img>😀".len());
        assert_eq!(
            doc["hyperlinks"][0]["target"],
            "javascript:alert(1)&x=<script>\nnext"
        );
        assert_eq!(doc["hyperlinks"][0]["target_mode"], "External");
        assert_eq!(doc["hyperlinks"][1]["paragraph_index"], 2);
        assert!(doc["hyperlinks"][1]["target"].is_null());
        let md = doc["markdown"].as_str().unwrap();
        assert!(!md.contains("javascript:"));
        assert!(!md.contains("<img>"));
        assert!(md.contains(r"\[click\]"));
        assert!(!output.contains("<script>\nnext"));
    }
    let caps = json(&run(dir.path(), &["--json", "capabilities"]));
    assert_eq!(caps["docx_support"]["hyperlinks"]["targets_fetched"], false);
    assert_eq!(
        caps["docx_support"]["hyperlinks"]["targets_safety_checked"],
        false
    );
    assert_eq!(
        caps["docx_support"]["hyperlinks"]["anchors_resolved"],
        false
    );
    assert_eq!(caps["docx_extraction_limits"]["max_hyperlinks"], 10_000);
}
#[test]
fn docx_missing_hyperlink_relationship_returns_no_partial_document() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("x"), fixture(r#"<w:p><w:r><w:t>prefix</w:t></w:r><w:hyperlink r:id="missing"><w:r><w:t>link</w:t></w:r></w:hyperlink></w:p>"#)).unwrap();
    let out = run(dir.path(), &["--json", "extract", "x", "--format", "docx"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(json(&out)["document"].is_null());
    assert!(!String::from_utf8(out.stdout).unwrap().contains("prefix"));
}

#[test]
fn docx_numbering_is_declared_metadata_not_generated_labels() {
    let dir = tempfile::tempdir().unwrap();
    let bytes = include_bytes!("../../fileforge-core/tests/fixtures/python-docx-lists.docx");
    std::fs::write(dir.path().join("x"), bytes).unwrap();
    for json_mode in [true, false] {
        let mut args = vec!["extract", "x", "--format", "docx"];
        if json_mode {
            args.push("--json");
        }
        let out = run(dir.path(), &args);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
        assert!(out.stderr.is_empty());
        let output = String::from_utf8(out.stdout).unwrap();
        let report: serde_json::Value = if json_mode {
            serde_json::from_str(&output).unwrap()
        } else {
            assert!(output.contains("declarations are metadata only"));
            assert!(output.contains("list labels are not generated"));
            serde_json::from_str(output.split_once('\n').unwrap().1).unwrap()
        };
        let doc = &report["document"];
        assert_eq!(doc["text"], "First item\n\nSecond item\n\nDirect item");
        assert_eq!(doc["markdown"], doc["text"]);
        let num = &doc["numbering"];
        assert_eq!(
            num["interpretation"],
            "declared_only_labels_and_effective_styles_unresolved"
        );
        assert_eq!(num["source_part"], "word/numbering.xml");
        assert_eq!(num["styles_source_part"], "word/styles.xml");
        assert_eq!(num["paragraph_styles"][0]["style_id"], "ListNumber");
        assert_eq!(num["paragraph_styles"][0]["primary_style_exists"], true);
        assert_eq!(num["paragraphs"][0]["paragraph_index"], 2);
        assert_eq!(num["paragraphs"][0]["number_id"], 7);
        assert!(num["paragraphs"][0]["level"].is_null());
        assert!(!num["instances"].as_array().unwrap().is_empty());
        assert!(!num["abstract_numbers"].as_array().unwrap().is_empty());
        assert!(!num["style_declarations"].as_array().unwrap().is_empty());
    }
    assert_eq!(std::fs::read(dir.path().join("x")).unwrap(), bytes);
    let caps = json(&run(dir.path(), &["--json", "capabilities"]));
    let support = &caps["docx_support"]["numbering"];
    assert_eq!(support["effective_styles_computed"], false);
    assert_eq!(support["list_counters_computed"], false);
    assert_eq!(support["list_labels_generated"], false);
    assert_eq!(
        caps["docx_extraction_limits"]["max_numbering_metadata_bytes"],
        1024 * 1024
    );
}
#[test]
fn docx_invalid_numbering_never_leaks_partial_text() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("x"), fixture(r#"<w:p><w:r><w:t>prefix</w:t></w:r></w:p><w:p><w:pPr><w:numPr><w:ilvl w:val="9"/></w:numPr></w:pPr><w:r><w:t>bad</w:t></w:r></w:p>"#)).unwrap();
    let out = run(dir.path(), &["--json", "extract", "x", "--format", "docx"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(json(&out)["document"].is_null());
    assert!(!String::from_utf8(out.stdout).unwrap().contains("prefix"));
}

#[test]
fn explicit_docx_outputs_are_exact_hashed_and_keep_default_report() {
    let dir = tempfile::tempdir().unwrap();
    let bytes = fixture("<w:p><w:r><w:t># 雪 &lt;script&gt; &amp; [link]</w:t><w:tab/><w:t>end</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>");
    std::fs::write(dir.path().join("doc"), &bytes).unwrap();
    let default = json(&run(
        dir.path(),
        &["--json", "extract", "doc", "--format", "docx"],
    ));
    assert!(default.get("output_format").is_none());
    for (target, field) in [("text", "text"), ("md", "markdown")] {
        let expected = default["document"][field].as_str().unwrap();
        let raw = run(
            dir.path(),
            &["extract", "doc", "--format", "docx", "--to", target],
        );
        assert!(raw.status.success());
        assert_eq!(raw.stdout, expected.as_bytes());
        let digest = fileforge_core::sha256_bytes(&raw.stdout);
        let diagnostics = String::from_utf8(raw.stderr).unwrap();
        assert!(!diagnostics.contains("not visible/rendered text"));
        assert!(diagnostics.contains(&format!("Output SHA-256: {digest}")));
        let structured = run(
            dir.path(),
            &[
                "--json", "extract", "doc", "--format", "docx", "--to", target,
            ],
        );
        assert!(structured.status.success());
        assert!(structured.stderr.is_empty());
        let value = json(&structured);
        assert_eq!(value["output_format"], target);
        assert_eq!(value[field], expected);
        assert_eq!(value["output_sha256"], digest);
        assert!(value.get("document").is_none());
        assert!(value["notices"]
            .as_array()
            .unwrap()
            .iter()
            .any(|warning| warning["code"] == "docx_selected_representation"
                && warning["message"].as_str().unwrap().contains("are omitted")));
    }
    assert_eq!(std::fs::read(dir.path().join("doc")).unwrap(), bytes);
}

#[test]
fn explicit_docx_failures_emit_no_artifact_and_validate_before_access() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("bad"),
        fixture("<w:p><w:r><w:t>prefix must not leak</w:t></w:r></w:p><w:altChunk/>"),
    )
    .unwrap();
    for target in ["text", "md"] {
        let raw = run(
            dir.path(),
            &["extract", "bad", "--format", "docx", "--to", target],
        );
        assert!(!raw.status.success());
        assert!(raw.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&raw.stderr).contains("prefix must not leak"));
        let structured = json(&run(
            dir.path(),
            &[
                "--json", "extract", "bad", "--format", "docx", "--to", target,
            ],
        ));
        assert!(structured.get("output_sha256").is_none());
        assert!(structured[if target == "md" { "markdown" } else { "text" }].is_null());
    }
    for format in ["csv", "tsv", "xlsx"] {
        let raw = run(
            dir.path(),
            &["extract", "missing", "--format", format, "--to", "text"],
        );
        assert_eq!(raw.status.code(), Some(2));
        assert!(raw.stdout.is_empty());
        assert!(String::from_utf8_lossy(&raw.stderr).contains("requires --format docx"));
    }
    let raw = run(
        &dir.path().join("missing-root"),
        &["extract", "missing", "--format", "docx", "--to", "text"],
    );
    assert!(!raw.status.success());
    assert!(raw.stdout.is_empty());
}

#[test]
fn explicit_docx_file_output_preserves_exact_bytes_or_fails_closed() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("doc"),
        fixture("<w:p><w:r><w:t>雪 &amp; safe</w:t></w:r></w:p>"),
    )
    .unwrap();
    for (command, target) in [("extract", "text"), ("extract", "md"), ("convert", "html")] {
        let name = format!("out.{target}");
        let raw = run(
            dir.path(),
            &[command, "doc", "--format", "docx", "--to", target],
        );
        let published = run(
            dir.path(),
            &[
                "--json",
                command,
                "doc",
                "--format",
                "docx",
                "--to",
                target,
                "--output-root",
                dir.path().to_str().unwrap(),
                "--output",
                &name,
            ],
        );
        let receipt = json(&published);
        assert!(!receipt["notices"].as_array().unwrap().is_empty());
        let destination = dir.path().join(&name);
        if destination.exists() {
            assert_eq!(receipt["publication"]["published"], true);
            let state = receipt["publication"]["state"].as_str().unwrap();
            assert!(matches!(state, "published" | "published_not_durable"));
            assert_eq!(
                published.status.code(),
                Some(if state == "published" { 0 } else { 1 })
            );
            assert_eq!(std::fs::read(&destination).unwrap(), raw.stdout);
            assert_eq!(
                receipt["publication"]["sha256"],
                fileforge_core::sha256_bytes(&raw.stdout)
            );
            assert!(receipt.get("text").is_none());
            assert!(receipt.get("markdown").is_none());
            assert!(receipt.get("html").is_none());
            let collision = run(
                dir.path(),
                &[
                    "--json",
                    command,
                    "doc",
                    "--format",
                    "docx",
                    "--to",
                    target,
                    "--output-root",
                    dir.path().to_str().unwrap(),
                    "--output",
                    &name,
                ],
            );
            assert!(!collision.status.success());
            assert_eq!(std::fs::read(destination).unwrap(), raw.stdout);
        } else {
            assert!(!published.status.success());
            assert_eq!(receipt["publication"]["published"], false);
            assert_eq!(receipt["publication"]["state"], "not_published");
            assert!(receipt["publication"]["sha256"].is_null());
        }
    }
}

#[test]
fn unsupported_docx_never_publishes_selected_file() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("bad"),
        fixture("<w:p><w:r><w:t>must not publish</w:t></w:r></w:p><w:altChunk/>"),
    )
    .unwrap();
    for target in ["text", "md"] {
        let out = run(
            dir.path(),
            &[
                "--json",
                "extract",
                "bad",
                "--format",
                "docx",
                "--to",
                target,
                "--output-root",
                dir.path().to_str().unwrap(),
                "--output",
                "out",
            ],
        );
        assert!(!out.status.success());
        let value = json(&out);
        assert_eq!(value["publication"]["state"], "not_published");
        assert_eq!(value["publication"]["published"], false);
        assert!(value["publication"]["sha256"].is_null());
        assert!(!dir.path().join("out").exists());
        assert!(!String::from_utf8_lossy(&out.stdout).contains("must not publish"));
    }
}

#[test]
fn explicit_layout_breaks_are_lossy_text_with_source_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let bytes = fixture(
        r#"<w:p><w:r><w:t>雪😀</w:t><w:br w:type="page"/><w:t>next</w:t><w:br w:type="column"/><w:t>end</w:t></w:r></w:p>"#,
    );
    std::fs::write(dir.path().join("breaks.docx"), &bytes).unwrap();
    let out = run(
        dir.path(),
        &["--json", "extract", "breaks.docx", "--format", "docx"],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let value = json(&out);
    assert_eq!(value["document"]["text"], "雪😀\nnext\nend");
    assert_eq!(
        value["document"]["layout_breaks"],
        serde_json::json!([
            {"paragraph_index":0,"byte_offset":7,"kind":"page"},
            {"paragraph_index":0,"byte_offset":12,"kind":"column"}
        ])
    );
    for (target, expected) in [("text", "雪😀\nnext\nend"), ("md", "雪😀  \nnext  \nend")] {
        let raw = run(
            dir.path(),
            &["extract", "breaks.docx", "--format", "docx", "--to", target],
        );
        assert!(raw.status.success());
        assert_eq!(raw.stdout, expected.as_bytes());
        assert!(!String::from_utf8_lossy(&raw.stderr).contains("actual pagination"));
        assert!(!String::from_utf8_lossy(&raw.stderr).contains("layout-break metadata are omitted"));
    }
    assert_eq!(
        std::fs::read(dir.path().join("breaks.docx")).unwrap(),
        bytes
    );
}

#[test]
fn unsupported_layout_break_returns_no_partial_selected_output() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("bad.docx"),
        fixture(r#"<w:p><w:r><w:t>prefix</w:t><w:br w:type="invalid"/></w:r></w:p>"#),
    )
    .unwrap();
    let raw = run(
        dir.path(),
        &["extract", "bad.docx", "--format", "docx", "--to", "text"],
    );
    assert_eq!(raw.status.code(), Some(3));
    assert!(raw.stdout.is_empty());
    let structured = run(
        dir.path(),
        &["--json", "extract", "bad.docx", "--format", "docx"],
    );
    assert_eq!(structured.status.code(), Some(3));
    assert!(json(&structured)["document"].is_null());
}

#[test]
fn layout_break_budget_is_global_and_never_emits_partial_text() {
    let dir = tempfile::tempdir().unwrap();
    let breaks = r#"<w:br w:type="page"/>"#.repeat(fileforge_core::docx::MAX_LAYOUT_BREAKS);
    let source = fixture(&format!("<w:p><w:r>{breaks}</w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:br w:type=\"column\"/></w:r></w:p></w:tc></w:tr></w:tbl>"));
    std::fs::write(dir.path().join("large.docx"), source).unwrap();
    let out = run(
        dir.path(),
        &["extract", "large.docx", "--format", "docx", "--to", "text"],
    );
    assert_eq!(out.status.code(), Some(4));
    assert!(out.stdout.is_empty());
    let out = run(
        dir.path(),
        &["--json", "extract", "large.docx", "--format", "docx"],
    );
    assert_eq!(out.status.code(), Some(4));
    assert!(json(&out)["document"].is_null());
}

#[test]
fn bordered_table_text_is_extracted_without_reproducing_formatting() {
    let dir = tempfile::tempdir().unwrap();
    let body = r#"<w:tbl><w:tblPr><w:tblBorders><w:top w:val="single" w:sz="8" w:color="auto"/></w:tblBorders><w:tblCellMar><w:left w:w="120" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tr><w:tc><w:tcPr><w:tcBorders><w:bottom w:val="double"/></w:tcBorders><w:tcMar><w:right w:w="0" w:type="dxa"/></w:tcMar></w:tcPr><w:p><w:r><w:t>雪 &amp; é</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
    std::fs::write(dir.path().join("table.docx"), fixture(body)).unwrap();
    let out = run(
        dir.path(),
        &["--json", "extract", "table.docx", "--format", "docx"],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert_eq!(json(&out)["document"]["text"], "雪 & é");
    assert!(json(&out)["notices"]
        .to_string()
        .contains("borders and explicit dxa margins"));
    let raw = run(
        dir.path(),
        &["extract", "table.docx", "--format", "docx", "--to", "text"],
    );
    assert!(raw.status.success());
    assert_eq!(raw.stdout, "雪 & é".as_bytes());
    assert!(!String::from_utf8_lossy(&raw.stderr).contains("not reproduced"));
    let bad = body.replace("w:w=\"120\"", "w:w=\"120\" w:unknown=\"x\"");
    std::fs::write(dir.path().join("bad.docx"), fixture(&bad)).unwrap();
    let out = run(
        dir.path(),
        &["extract", "bad.docx", "--format", "docx", "--to", "text"],
    );
    assert_eq!(out.status.code(), Some(3));
    assert!(out.stdout.is_empty());
    let out = run(
        dir.path(),
        &["--json", "extract", "bad.docx", "--format", "docx"],
    );
    assert!(json(&out)["document"].is_null());
}

#[test]
fn table_formatting_still_obeys_source_wide_xml_budget() {
    let dir = tempfile::tempdir().unwrap();
    let table = r#"<w:tbl><w:tblPr><w:tblBorders><w:top w:val="single"/><w:left w:val="single"/><w:bottom w:val="single"/><w:right w:val="single"/><w:insideH w:val="single"/><w:insideV w:val="single"/></w:tblBorders></w:tblPr><w:tr><w:tc><w:tcPr/><w:p><w:r><w:t>x</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
    let bytes = fixture(&table.repeat(7000));
    assert!(bytes.len() < fileforge_core::docx::MAX_INPUT_BYTES as usize);
    std::fs::write(dir.path().join("budget.docx"), bytes).unwrap();
    let out = run(
        dir.path(),
        &["extract", "budget.docx", "--format", "docx", "--to", "text"],
    );
    assert_eq!(out.status.code(), Some(4));
    assert!(out.stdout.is_empty());
}

fn header_fixture(header: &str, reference: &str, target: &str) -> Vec<u8> {
    let r = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    archive(&[
        ("[Content_Types].xml".into(), r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/header.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/></Types>"#.into()),
        ("_rels/.rels".into(), format!(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="doc" Type="{r}/officeDocument" Target="word/document.xml"/></Relationships>"#)),
        ("word/_rels/document.xml.rels".into(),format!(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="h" Type="{r}/header" Target="{target}"/></Relationships>"#)),
        ("word/document.xml".into(),format!(r#"<w:document xmlns:w="{W}" xmlns:r="{r}"><w:body><w:p><w:r><w:t>body</w:t></w:r></w:p><w:sectPr>{reference}</w:sectPr></w:body></w:document>"#)),
        ("word/header.xml".into(),format!(r#"<w:hdr xmlns:w="{W}">{header}</w:hdr>"#)),
    ])
}
#[test]
fn header_footer_opt_in_keeps_body_and_source_stories_separate() {
    let dir = tempfile::tempdir().unwrap();
    let refs = r#"<w:headerReference w:type="default" r:id="h"/><w:headerReference w:type="first" r:id="h"/>"#;
    std::fs::write(
        dir.path().join("header.docx"),
        header_fixture(
            "<w:p><w:r><w:t>雪 header</w:t></w:r></w:p>",
            refs,
            "header.xml",
        ),
    )
    .unwrap();
    let default = run(
        dir.path(),
        &["--json", "extract", "header.docx", "--format", "docx"],
    );
    assert_eq!(default.status.code(), Some(3));
    let out = run(
        dir.path(),
        &[
            "--json",
            "extract",
            "header.docx",
            "--format",
            "docx",
            "--include-headers-footers",
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let v = json(&out);
    assert_eq!(v["document"]["text"], "body");
    assert_eq!(v["document"]["markdown"], "body");
    let stories = v["document"]["header_footer_stories"].as_array().unwrap();
    assert_eq!(stories.len(), 1);
    assert_eq!(stories[0]["part"], "word/header.xml");
    assert_eq!(stories[0]["text"], "雪 header");
    assert_eq!(stories[0]["references"].as_array().unwrap().len(), 2);
    assert_eq!(stories[0]["references"][0]["section_declaration_index"], 0);
    assert!(v["warnings"].to_string().contains("page counts"));
    std::fs::write(dir.path().join("body.docx"), fixture("<w:p/>")).unwrap();
    let default = run(
        dir.path(),
        &["--json", "extract", "body.docx", "--format", "docx"],
    );
    assert!(json(&default)["document"]
        .get("header_footer_stories")
        .is_none());
    let enabled = run(
        dir.path(),
        &[
            "--json",
            "extract",
            "body.docx",
            "--format",
            "docx",
            "--include-headers-footers",
        ],
    );
    assert_eq!(
        json(&enabled)["document"]["header_footer_stories"],
        serde_json::json!([])
    );
}
#[test]
fn header_footer_conflicts_and_malicious_content_never_emit_partial_document() {
    let dir = tempfile::tempdir().unwrap();
    for args in [
        vec![
            "--json",
            "extract",
            "missing",
            "--format",
            "csv",
            "--include-headers-footers",
        ],
        vec![
            "--json",
            "extract",
            "missing",
            "--format",
            "docx",
            "--include-headers-footers",
            "--to",
            "text",
        ],
    ] {
        let out = run(dir.path(), &args);
        assert_eq!(out.status.code(), Some(2));
        assert!(json(&out).to_string().contains("requires --format docx"));
    }
    let refs = r#"<w:headerReference w:type="default" r:id="h"/>"#;
    for (content, target) in [
        ("<w:p/>", "../../outside.xml"),
        (
            "<w:p><w:r><w:instrText>PAGE</w:instrText></w:r></w:p>",
            "header.xml",
        ),
        ("<w:p/>", "https://example.invalid/x"),
    ] {
        std::fs::write(
            dir.path().join("bad.docx"),
            header_fixture(content, refs, target),
        )
        .unwrap();
        let out = run(
            dir.path(),
            &[
                "--json",
                "extract",
                "bad.docx",
                "--format",
                "docx",
                "--include-headers-footers",
            ],
        );
        assert!(!out.status.success());
        assert!(json(&out)["document"].is_null());
    }
    let caps = run(dir.path(), &["--json", "capabilities"]);
    assert_eq!(json(&caps)["docx_header_footer_stories"]["default"], false);
    let help = run(dir.path(), &["extract", "--help"]);
    assert!(String::from_utf8_lossy(&help.stdout).contains("--include-headers-footers"));
}

#[test]
fn common_header_footer_style_text_is_available_but_not_visually_resolved() {
    let dir = tempfile::tempdir().unwrap();
    let refs = r#"<w:headerReference w:type="default" r:id="h"/>"#;
    for style in ["Header", "Footer"] {
        let content = format!(
            r#"<w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr><w:r><w:t>雪 {style}</w:t></w:r></w:p>"#
        );
        std::fs::write(
            dir.path().join("common.docx"),
            header_fixture(&content, refs, "header.xml"),
        )
        .unwrap();
        let out = run(
            dir.path(),
            &[
                "--json",
                "extract",
                "common.docx",
                "--format",
                "docx",
                "--include-headers-footers",
            ],
        );
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
        let v = json(&out);
        let story = &v["document"]["header_footer_stories"][0];
        assert_eq!(story["text"], format!("雪 {style}"));
        assert_eq!(story["paragraph_styles"][0]["style_id"], style);
        assert_eq!(story["paragraph_styles"][0]["primary_style_exists"], false);
        assert_eq!(v["document"]["text"], "body");
        let bad = content.replace(" w:val=", " unknown=\"x\" w:val=");
        std::fs::write(
            dir.path().join("bad.docx"),
            header_fixture(&bad, refs, "header.xml"),
        )
        .unwrap();
        let out = run(
            dir.path(),
            &[
                "--json",
                "extract",
                "bad.docx",
                "--format",
                "docx",
                "--include-headers-footers",
            ],
        );
        assert!(!out.status.success());
        assert!(json(&out)["document"].is_null());
    }
}

#[test]
fn auxiliary_page_field_uses_only_stale_stored_cache_and_reports_source() {
    let dir = tempfile::tempdir().unwrap();
    let refs = r#"<w:headerReference w:type="default" r:id="h"/>"#;
    let field = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> PAGE \* MERGEFORMAT </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>999</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
    let source = format!("<w:p><w:r><w:t>雪😀</w:t></w:r>{field}</w:p>");
    std::fs::write(
        dir.path().join("page.docx"),
        header_fixture(&source, refs, "header.xml"),
    )
    .unwrap();
    let out = run(
        dir.path(),
        &[
            "--json",
            "extract",
            "page.docx",
            "--format",
            "docx",
            "--include-headers-footers",
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let v = json(&out);
    let story = &v["document"]["header_footer_stories"][0];
    assert_eq!(story["text"], "雪😀999");
    assert_eq!(v["document"]["text"], "body");
    let f = &story["cached_fields"][0];
    assert_eq!(f["field_type"], "PAGE");
    assert_eq!(f["start_byte"], 7);
    assert_eq!(f["end_byte"], 10);
    assert_eq!(f["cache_refreshed"], false);
    assert!(v["warnings"]
        .to_string()
        .contains("may be stale or arbitrary"));
    for bad in [
        source.replace(
            "PAGE \\* MERGEFORMAT",
            "INCLUDETEXT https://example.invalid",
        ),
        source.replace("<w:t>999</w:t>", ""),
        source.replace("w:fldCharType=\"end\"", "w:fldCharType=\"begin\""),
    ] {
        std::fs::write(
            dir.path().join("bad.docx"),
            header_fixture(&bad, refs, "header.xml"),
        )
        .unwrap();
        let out = run(
            dir.path(),
            &[
                "--json",
                "extract",
                "bad.docx",
                "--format",
                "docx",
                "--include-headers-footers",
            ],
        );
        assert!(!out.status.success());
        assert!(json(&out)["document"].is_null());
    }
}

#[test]
fn docx_offline_html_conversion_and_exact_verification() {
    let dir = tempfile::tempdir().unwrap();
    let body = r#"<w:p><w:r><w:t>&lt;script&gt;雪😀&amp;&quot;'&#13;</w:t><w:br/></w:r><w:hyperlink r:id="link"><w:r><w:t>label</w:t></w:r></w:hyperlink></w:p><w:tbl><w:tr><w:tc><w:p/><w:p><w:r><w:t>cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
    let bytes = fixture_with_relationships(
        body,
        r#"<Relationship Id="link" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="javascript:alert(1)?secret=yes" TargetMode="External"/>"#,
    );
    std::fs::write(dir.path().join("doc"), &bytes).unwrap();
    let args = ["convert", "doc", "--format", "docx", "--to", "html"];
    let output = run(dir.path(), &args);
    assert_eq!(output.status.code(), Some(0), "{:?}", output);
    let warnings = String::from_utf8_lossy(&output.stderr);
    assert!(!warnings.contains("docx_html_subset"));
    assert!(!warnings.contains("inherited hidden text"));
    assert!(warnings.contains("Output SHA-256"));
    let html = String::from_utf8(output.stdout.clone()).unwrap();
    assert!(html.starts_with("<!doctype html>\n"));
    assert!(html.contains("&lt;script&gt;雪😀&amp;&quot;&#39;&#13;\nlabel"));
    assert!(html.contains("<td><p></p>\n<p>cell</p>\n</td>"));
    for forbidden in ["<script>", "javascript:", "secret=yes", "href=", "src="] {
        assert!(!html.contains(forbidden));
    }
    assert!(html.contains("default-src 'none'"));
    let mut json_args = args.to_vec();
    json_args.push("--json");
    let report = json(&run(dir.path(), &json_args));
    assert_eq!(report["html"], html);
    assert_eq!(
        report["output_sha256"],
        fileforge_core::sha256_bytes(&output.stdout)
    );
    assert_eq!(report["requested_target"], "html");
    std::fs::write(dir.path().join("artifact.html"), &output.stdout).unwrap();
    let verify = [
        "verify",
        "doc",
        "--format",
        "docx",
        "--to",
        "html",
        "--against",
        "artifact.html",
        "--json",
    ];
    let matched = run(dir.path(), &verify);
    assert_eq!(matched.status.code(), Some(0));
    assert_eq!(json(&matched)["verification"]["matches"], true);
    std::fs::write(dir.path().join("artifact.html"), format!("{html}x")).unwrap();
    let mismatched = run(dir.path(), &verify);
    assert_eq!(mismatched.status.code(), Some(6));
    assert_eq!(json(&mismatched)["verification"]["matches"], false);
    let same = run(
        dir.path(),
        &[
            "verify",
            "doc",
            "--format",
            "docx",
            "--to",
            "html",
            "--against",
            "doc",
            "--json",
        ],
    );
    assert_eq!(same.status.code(), Some(4));
    assert!(json(&same)["verification"].is_null());
    assert_eq!(std::fs::read(dir.path().join("doc")).unwrap(), bytes);
}

#[test]
fn docx_html_preserves_explicit_table_spans_and_verifies_exactly() {
    let dir = tempfile::tempdir().unwrap();
    let body = r#"<w:tbl>
        <w:tr>
            <w:tc><w:tcPr><w:gridSpan w:val="2"/><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>A &lt; B</w:t></w:r></w:p></w:tc>
            <w:tc><w:p><w:r><w:t>right 1</w:t></w:r></w:p></w:tc>
        </w:tr>
        <w:tr>
            <w:tc><w:tcPr><w:gridSpan w:val="2"/><w:vMerge/></w:tcPr><w:p/></w:tc>
            <w:tc><w:p><w:r><w:t>right 2</w:t></w:r></w:p></w:tc>
        </w:tr>
        <w:tr>
            <w:tc><w:p><w:r><w:t>left 3</w:t></w:r></w:p></w:tc>
            <w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p><w:r><w:t>right 3</w:t></w:r></w:p></w:tc>
        </w:tr>
    </w:tbl>"#;
    let source = dir.path().join("doc");
    std::fs::write(&source, fixture(body)).unwrap();
    let base = ["convert", "doc", "--format", "docx", "--to", "html"];
    let default = run(dir.path(), &base);
    assert!(!default.status.success());
    assert!(default.stdout.is_empty());

    let mut args = base.to_vec();
    args.push("--include-merged-cells");
    let output = run(dir.path(), &args);
    assert!(output.status.success(), "{:?}", output);
    let html = std::str::from_utf8(&output.stdout).unwrap();
    assert!(html.contains(concat!(
        "<tr><td rowspan=\"2\" colspan=\"2\"><p>A &lt; B</p>\n</td><td><p>right 1</p>\n</td></tr>\n",
        "<tr><td><p>right 2</p>\n</td></tr>\n",
        "<tr><td><p>left 3</p>\n</td><td colspan=\"2\"><p>right 3</p>\n</td></tr>\n",
    )));
    std::fs::write(dir.path().join("artifact.html"), &output.stdout).unwrap();
    let matched = run(
        dir.path(),
        &[
            "verify",
            "doc",
            "--format",
            "docx",
            "--to",
            "html",
            "--include-merged-cells",
            "--against",
            "artifact.html",
            "--json",
        ],
    );
    assert_eq!(matched.status.code(), Some(0), "{:?}", matched);
    assert_eq!(json(&matched)["verification"]["matches"], true);

    let invalid = body.replace(
        "<w:vMerge/></w:tcPr><w:p/>",
        "<w:vMerge/></w:tcPr><w:p><w:r><w:t>unexpected continuation text</w:t></w:r></w:p>",
    );
    std::fs::write(&source, fixture(&invalid)).unwrap();
    let rejected = run(dir.path(), &args);
    assert!(!rejected.status.success());
    assert!(rejected.stdout.is_empty());
}

#[test]
fn docx_html_rejects_column_spans_a_browser_would_shorten() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("doc");
    for columns in [1000, 1001] {
        let body = format!(
            r#"<w:tbl><w:tr><w:tc><w:tcPr><w:gridSpan w:val="{columns}"/></w:tcPr><w:p/></w:tc></w:tr></w:tbl>"#
        );
        std::fs::write(&source, fixture(&body)).unwrap();
        let result = run(
            dir.path(),
            &[
                "convert",
                "doc",
                "--format",
                "docx",
                "--to",
                "html",
                "--include-merged-cells",
            ],
        );
        if columns == 1000 {
            assert!(result.status.success(), "{:?}", result);
            assert!(String::from_utf8_lossy(&result.stdout).contains("colspan=\"1000\""));
        } else {
            assert_eq!(result.status.code(), Some(3));
            assert!(result.stdout.is_empty());
            assert!(String::from_utf8_lossy(&result.stderr).contains("HTML colspan limit"));
        }
    }
}

#[test]
fn docx_html_invalid_options_and_content_emit_no_partial_artifact() {
    let dir = tempfile::tempdir().unwrap();
    for extra in [
        vec!["--to", "csv"],
        vec!["--to", "tsv"],
        vec!["--to", "html", "--sheet-index", "1"],
        vec!["--to", "html", "--range", "A1"],
        vec!["--to", "html", "--value-policy", "preserve"],
        vec!["--to", "html", "--include-headers-footers"],
    ] {
        let mut args = vec!["convert", "missing", "--format", "docx"];
        args.extend(extra);
        let out = run(dir.path(), &args);
        assert_eq!(out.status.code(), Some(2), "{:?}", args);
        assert!(out.stdout.is_empty());
    }
    for body in [
        "<w:p><w:r><w:t>prefix</w:t><w:drawing/></w:r></w:p>",
        "<w:tbl/>",
        "<w:tbl><w:tr/></w:tbl>",
    ] {
        std::fs::write(dir.path().join("doc"), fixture(body)).unwrap();
        let out = run(
            dir.path(),
            &["convert", "doc", "--format", "docx", "--to", "html"],
        );
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
        let out = run(
            dir.path(),
            &[
                "convert", "doc", "--format", "docx", "--to", "html", "--json",
            ],
        );
        assert!(json(&out)["html"].is_null());
        assert!(json(&out)["output_sha256"].is_null());
    }
    std::fs::write(dir.path().join("doc"), fixture("<w:p/>")).unwrap();
    let out = run(
        dir.path(),
        &["convert", "doc", "--format", "docx", "--to", "html"],
    );
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8(out.stdout).unwrap().contains("<p></p>"));
}

#[test]
fn docx_html_escape_expansion_is_bounded_before_publication() {
    let dir = tempfile::tempdir().unwrap();
    // Apostrophes do not expand in XML or the existing plain/Markdown representations,
    // but their HTML entity is five bytes. The source remains below 4 MiB.
    let text = "'".repeat(60_000);
    let body = format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>").repeat(57);
    let bytes = fixture(&body);
    assert!(bytes.len() < 4 * 1024 * 1024);
    std::fs::write(dir.path().join("doc"), bytes).unwrap();
    let raw = run(
        dir.path(),
        &["convert", "doc", "--format", "docx", "--to", "html"],
    );
    assert_eq!(raw.status.code(), Some(4));
    assert!(raw.stdout.is_empty());
    let out = run(
        dir.path(),
        &[
            "--json",
            "convert",
            "doc",
            "--format",
            "docx",
            "--to",
            "html",
            "--output-root",
            dir.path().to_str().unwrap(),
            "--output",
            "out.html",
        ],
    );
    assert_eq!(out.status.code(), Some(4));
    assert!(!dir.path().join("out.html").exists());
    assert_eq!(json(&out)["publication"]["published"], false);
    assert!(String::from_utf8(out.stdout)
        .unwrap()
        .contains("Office HTML exceeds"));
}

#[test]
fn explicit_inline_picture_catalog_and_original_file_export() {
    let dir = tempfile::tempdir().unwrap();
    let fixture =
        include_bytes!("../../fileforge-core/tests/fixtures/python-docx-inline-pictures.docx");
    std::fs::write(dir.path().join("doc"), fixture).unwrap();
    let default = run(
        dir.path(),
        &["--json", "extract", "doc", "--format", "docx"],
    );
    assert!(!default.status.success());
    assert!(json(&default)["document"].is_null());
    let out = run(
        dir.path(),
        &[
            "--json",
            "extract",
            "doc",
            "--format",
            "docx",
            "--include-pictures",
        ],
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let doc = json(&out);
    let pictures = doc["document"]["pictures"].as_array().unwrap();
    assert_eq!(pictures.len(), 2);
    assert_eq!(pictures[0]["start_byte"], 7);
    assert_eq!(pictures[1]["paragraph_index"], 1);
    assert_eq!(pictures[0]["part"], pictures[1]["part"]);
    assert_eq!(pictures[0]["image_decoded"], false);
    let args = [
        "--json",
        "extract-image",
        "doc",
        "--format",
        "docx",
        "--picture",
        "2",
        "--output-root",
        dir.path().to_str().unwrap(),
        "--output",
        "chosen.png",
    ];
    let out = run(dir.path(), &args);
    let receipt = json(&out);
    assert_eq!(
        receipt["conversion"]["references"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(receipt["conversion"]["png"]["pixel_data_validated"], false);
    assert!(!out.stdout.windows(8).any(|w| w == b"\x89PNG\r\n\x1a\n"));
    let path = dir.path().join("chosen.png");
    if path.exists() {
        let bytes = std::fs::read(&path).unwrap();
        assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(
            receipt["publication"]["sha256"],
            fileforge_core::sha256_bytes(&bytes)
        );
        assert!(!run(dir.path(), &args).status.success());
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    } else {
        assert!(!out.status.success());
        assert_eq!(receipt["publication"]["published"], false);
    }
    assert_eq!(std::fs::read(dir.path().join("doc")).unwrap(), fixture);
}
#[test]
fn inline_picture_options_are_explicit_and_cannot_change_existing_conversions() {
    let dir = tempfile::tempdir().unwrap();
    for extra in [
        vec!["--to", "text"],
        vec!["--to", "md"],
        vec!["--include-headers-footers"],
    ] {
        let mut args = vec![
            "extract",
            "missing",
            "--format",
            "docx",
            "--include-pictures",
        ];
        args.extend(extra);
        assert_eq!(run(dir.path(), &args).status.code(), Some(2));
    }
    for format in ["pptx", "xlsx", "csv", "tsv"] {
        assert_eq!(
            run(
                dir.path(),
                &[
                    "extract",
                    "missing",
                    "--format",
                    format,
                    "--include-pictures"
                ]
            )
            .status
            .code(),
            Some(2)
        );
    }
    std::fs::write(
        dir.path().join("doc"),
        include_bytes!("../../fileforge-core/tests/fixtures/python-docx-inline-pictures.docx"),
    )
    .unwrap();
    let convert = run(
        dir.path(),
        &["convert", "doc", "--format", "docx", "--to", "html"],
    );
    assert!(!convert.status.success());
    assert!(convert.stdout.is_empty());
    let caps = json(&run(dir.path(), &["--json", "capabilities"]));
    assert_eq!(caps["docx_inline_pictures"]["default"], false);
    assert_eq!(caps["pptx_image_export"]["default_source_format"], "pptx");
}

#[test]
fn docx_html_explicit_picture_markers_and_same_option_verify() {
    let dir = tempfile::tempdir().unwrap();
    let bytes =
        include_bytes!("../../fileforge-core/tests/fixtures/python-docx-inline-pictures.docx");
    std::fs::write(dir.path().join("doc"), bytes).unwrap();
    let args = [
        "convert",
        "doc",
        "--format",
        "docx",
        "--to",
        "html",
        "--include-pictures",
    ];
    let out = run(dir.path(), &args);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let html = String::from_utf8(out.stdout.clone()).unwrap();
    assert!(html.contains("[Picture 1: image content not extracted]"));
    assert!(html.contains("[Picture 2: image content not extracted]"));
    assert!(html.find("[Picture 1:").unwrap() < html.find("[Picture 2:").unwrap());
    for text in ["<img", "data:image", "word/media/", "src="] {
        assert!(!html.contains(text));
    }
    assert!(String::from_utf8(out.stderr)
        .unwrap()
        .contains("docx_html_missing_pictures"));
    let mut json_args = vec!["--json"];
    json_args.extend(args);
    let value = json(&run(dir.path(), &json_args));
    assert_eq!(value["html"], html);
    assert!(value["losses"]
        .to_string()
        .contains("2 inline picture occurrences"));
    std::fs::write(dir.path().join("expected"), &html).unwrap();
    let verify = [
        "--json",
        "verify",
        "doc",
        "--format",
        "docx",
        "--to",
        "html",
        "--include-pictures",
        "--against",
        "expected",
    ];
    let matched = run(dir.path(), &verify);
    assert!(matched.status.success());
    assert_eq!(json(&matched)["verification"]["matches"], true);
    let no_flag = run(
        dir.path(),
        &[
            "--json",
            "verify",
            "doc",
            "--format",
            "docx",
            "--to",
            "html",
            "--against",
            "expected",
        ],
    );
    assert!(!no_flag.status.success());
    assert!(json(&no_flag)["verification"].is_null());
    std::fs::write(dir.path().join("expected"), html + " ").unwrap();
    assert_eq!(run(dir.path(), &verify).status.code(), Some(6));
    assert_eq!(std::fs::read(dir.path().join("doc")).unwrap(), bytes);
}
#[test]
fn docx_html_picture_option_is_narrow_and_file_receipts_are_explicit() {
    let dir = tempfile::tempdir().unwrap();
    for format in ["text", "pptx", "xlsx", "csv", "tsv"] {
        let o = run(
            dir.path(),
            &[
                "convert",
                "missing",
                "--format",
                format,
                "--to",
                "html",
                "--include-pictures",
            ],
        );
        assert_eq!(o.status.code(), Some(2));
        assert!(o.stdout.is_empty());
        let o = run(
            dir.path(),
            &[
                "verify",
                "missing",
                "--format",
                format,
                "--to",
                "html",
                "--include-pictures",
                "--against",
                "other",
            ],
        );
        assert_eq!(o.status.code(), Some(2));
    }
    for extra in [
        vec!["--sheet-index", "1"],
        vec!["--range", "A1"],
        vec!["--all-sheets"],
        vec!["--slides", "1"],
        vec!["--value-policy", "preserve"],
        vec!["--include-headers-footers"],
    ] {
        let mut args = vec![
            "convert",
            "missing",
            "--format",
            "docx",
            "--to",
            "html",
            "--include-pictures",
        ];
        args.extend(extra);
        assert_eq!(run(dir.path(), &args).status.code(), Some(2));
    }
    std::fs::write(
        dir.path().join("doc"),
        include_bytes!("../../fileforge-core/tests/fixtures/python-docx-inline-pictures.docx"),
    )
    .unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let args = [
        "--json",
        "convert",
        "doc",
        "--format",
        "docx",
        "--to",
        "html",
        "--include-pictures",
        "--output-root",
        root.to_str().unwrap(),
        "--output",
        "out.html",
    ];
    let result = run(dir.path(), &args);
    let v = json(&result);
    assert_eq!(v["conversion"]["include_pictures"], true);
    assert_eq!(
        v["conversion"]["picture_content"],
        "omitted_fixed_text_markers_only"
    );
    assert!(v.get("html").is_none());
    if v["publication"]["published"] == true {
        let original = std::fs::read(root.join("out.html")).unwrap();
        assert_eq!(
            v["publication"]["sha256"],
            fileforge_core::sha256_bytes(&original)
        );
        let again = json(&run(dir.path(), &args));
        assert_eq!(again["publication"]["published"], false);
        assert_eq!(std::fs::read(root.join("out.html")).unwrap(), original);
    } else {
        assert!(std::env::var_os("FILEFORGE_REQUIRE_ATOMIC_OUTPUT").is_none());
        assert!(!root.join("out.html").exists());
    }
    let caps = json(&run(dir.path(), &["--json", "capabilities"]));
    assert_eq!(
        caps["docx_html_inline_pictures"]["image_content_included"],
        false
    );
    assert_eq!(caps["docx_html_inline_pictures"]["default"], false);
}
#[test]
fn docx_html_picture_mode_retains_the_output_expansion_budget() {
    let dir = tempfile::tempdir().unwrap();
    let drawing = r#"<w:drawing xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><wp:inline><wp:extent cx="914400" cy="457200"/><wp:docPr id="1" name="PRIVATE_NAME" descr="PRIVATE_ALT"/><wp:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"/></wp:graphic></wp:inline></w:drawing>"#;
    // Match the existing supported DrawingML graph, not a permissive image bypass.
    let drawing=drawing.replace("<wp:graphic>","<a:graphic>").replace("</wp:graphic>","</a:graphic>").replace("<a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"/>","<a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic><pic:nvPicPr><pic:cNvPr id=\"0\" name=\"PRIVATE_PICTURE\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed=\"img\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData>");
    let quote = "'".repeat(60000);
    let body = format!("<w:p><w:r><w:t>{quote}</w:t></w:r></w:p>").repeat(57)
        + &format!("<w:p><w:r>{drawing}</w:r></w:p>");
    let parts=vec![
        ("[Content_Types].xml".into(),r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/media/a.bin" ContentType="image/png"/></Types>"#.into()),
        ("_rels/.rels".into(),r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="doc" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.into()),
        ("word/_rels/document.xml.rels".into(),r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="img" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/a.bin"/></Relationships>"#.into()),
        ("word/document.xml".into(),format!("<w:document xmlns:w=\"{W}\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><w:body>{body}</w:body></w:document>")),
        ("word/media/a.bin".into(),"image payload deliberately not decoded".into()),
    ];
    std::fs::write(dir.path().join("doc"), archive(&parts)).unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let out = run(
        dir.path(),
        &[
            "--json",
            "convert",
            "doc",
            "--format",
            "docx",
            "--to",
            "html",
            "--include-pictures",
            "--output-root",
            root.to_str().unwrap(),
            "--output",
            "out.html",
        ],
    );
    assert_eq!(
        out.status.code(),
        Some(4),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(!root.join("out.html").exists());
    assert_eq!(json(&out)["publication"]["published"], false);
    assert!(String::from_utf8(out.stdout)
        .unwrap()
        .contains("Office HTML exceeds"));
}

#[test]
fn docx_selected_text_and_html_ignore_unused_markdown_budget_but_validate_all_input() {
    let dir = tempfile::tempdir().unwrap();
    let paragraph = format!(
        "<w:p><w:r><w:t><![CDATA[{}]]></w:t></w:r></w:p>",
        "&".repeat(60_000)
    );
    let body = paragraph.repeat(40);
    let path = dir.path().join("large.docx");
    std::fs::write(&path, fixture(&body)).unwrap();
    let text = run(
        dir.path(),
        &["extract", "large.docx", "--format", "docx", "--to", "text"],
    );
    assert!(
        text.status.success(),
        "{}",
        String::from_utf8_lossy(&text.stderr)
    );
    assert_eq!(
        text.stdout,
        vec!["&".repeat(60_000); 40].join("\n\n").as_bytes()
    );
    let html = run(
        dir.path(),
        &["convert", "large.docx", "--format", "docx", "--to", "html"],
    );
    assert!(
        html.status.success(),
        "{}",
        String::from_utf8_lossy(&html.stderr)
    );
    assert_eq!(
        String::from_utf8(html.stdout)
            .unwrap()
            .matches("&amp;")
            .count(),
        2_400_000
    );
    // Full extraction and selected Markdown keep their unchanged 8 MiB limit.
    for args in [
        vec!["--json", "extract", "large.docx", "--format", "docx"],
        vec![
            "--json",
            "extract",
            "large.docx",
            "--format",
            "docx",
            "--to",
            "md",
        ],
    ] {
        let output = run(dir.path(), &args);
        assert_eq!(output.status.code(), Some(4));
        assert_eq!(json(&output)["status"], "failed");
    }
    // A late unsupported object still rejects the whole selected output.
    std::fs::write(
        &path,
        fixture(&format!("{body}<w:p><w:r><w:drawing/></w:r></w:p>")),
    )
    .unwrap();
    for args in [
        vec!["extract", "large.docx", "--format", "docx", "--to", "text"],
        vec!["convert", "large.docx", "--format", "docx", "--to", "html"],
    ] {
        let output = run(dir.path(), &args);
        assert_eq!(output.status.code(), Some(3));
        assert!(output.stdout.is_empty());
    }
}

#[test]
fn non_xml_structural_text_never_returns_or_publishes_partial_docx() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("expected"), b"earlier valid text").unwrap();
    for text in ["\u{00a0}", "\u{2028}", "&#160;", "<![CDATA[\u{2028}]]>"] {
        let source = format!("<w:p><w:r><w:t>earlier valid text</w:t></w:r></w:p><w:p><w:r>{text}<w:t>later</w:t></w:r></w:p>");
        std::fs::write(dir.path().join("book"), fixture(&source)).unwrap();
        for options in [
            vec![],
            vec!["--include-headers-footers"],
            vec!["--include-pictures"],
        ] {
            let args = [
                &["--json", "extract", "book", "--format", "docx"][..],
                &options,
            ]
            .concat();
            let out = run(dir.path(), &args);
            assert_eq!(out.status.code(), Some(2));
            assert_eq!(json(&out)["diagnostics"][0]["code"], "invalid_docx");
            assert!(json(&out)["document"].is_null());
        }
        for (command, target) in [("extract", "text"), ("extract", "md"), ("convert", "html")] {
            let args = [command, "book", "--format", "docx", "--to", target];
            let out = run(dir.path(), &args);
            assert_eq!(out.status.code(), Some(2));
            assert!(out.stdout.is_empty());
            let file = [
                &["--json"][..],
                &args,
                &[
                    "--output-root",
                    dir.path().to_str().unwrap(),
                    "--output",
                    "never-published",
                ],
            ]
            .concat();
            let out = run(dir.path(), &file);
            assert_eq!(out.status.code(), Some(2));
            assert_eq!(json(&out)["publication"]["published"], false);
            assert!(!dir.path().join("never-published").exists());
        }
        let out = run(
            dir.path(),
            &[
                "--json",
                "verify",
                "book",
                "--format",
                "docx",
                "--to",
                "html",
                "--against",
                "expected",
            ],
        );
        assert_eq!(out.status.code(), Some(2));
        assert!(json(&out)["verification"].is_null());
    }
}

#[test]
fn custom_tab_stops_preserve_tabs_and_fail_before_output_on_late_bad_declarations() {
    let dir = tempfile::tempdir().unwrap();
    let good = r#"<w:tabs><w:tab w:val="right" w:pos="1440" w:leader="dot"/></w:tabs>"#;
    let source =
        format!("<w:p><w:pPr>{good}</w:pPr><w:r><w:t>A</w:t><w:tab/><w:t>B</w:t></w:r></w:p>");
    std::fs::write(dir.path().join("good"), fixture(&source)).unwrap();
    let out = run(
        dir.path(),
        &["--json", "extract", "good", "--format", "docx"],
    );
    assert!(out.status.success());
    let report = json(&out);
    assert_eq!(report["document"]["text"], "A\tB");
    assert!(report["notices"]
        .as_array()
        .unwrap()
        .iter()
        .any(|w| w["message"].as_str().unwrap().contains(
            "custom tab stop positions, alignment and leaders are validated but ignored"
        )));
    let raw = run(
        dir.path(),
        &["extract", "good", "--format", "docx", "--to", "text"],
    );
    assert!(raw.status.success());
    assert_eq!(raw.stdout, b"A\tB");
    for bad in [
        good.replace("<w:tabs>", "<w:tabs>&#160;"),
        good.replace("w:pos=", "r:id=\"evil\" w:pos="),
        good.replace("/>", "><w:t>HIDDEN</w:t></w:tab>"),
        good.replace("1440", "31681"),
    ] {
        let source = format!(
            "<w:p><w:r><w:t>FIRST_PRIVATE</w:t></w:r></w:p><w:p><w:pPr>{bad}</w:pPr></w:p>"
        );
        std::fs::write(dir.path().join("bad"), fixture(&source)).unwrap();
        let out = run(
            dir.path(),
            &["--json", "extract", "bad", "--format", "docx"],
        );
        assert!(!out.status.success());
        assert!(json(&out)["document"].is_null());
        assert!(!String::from_utf8(out.stdout)
            .unwrap()
            .contains("FIRST_PRIVATE"));
        for args in [
            vec!["extract", "bad", "--format", "docx", "--to", "text"],
            vec!["extract", "bad", "--format", "docx", "--to", "md"],
            vec!["convert", "bad", "--format", "docx", "--to", "html"],
        ] {
            let out = run(dir.path(), &args);
            assert!(!out.status.success());
            assert!(out.stdout.is_empty());
            let mut file_args = args.clone();
            file_args.extend([
                "--output-root",
                dir.path().to_str().unwrap(),
                "--output",
                "must-not-exist",
            ]);
            let out = run(dir.path(), &file_args);
            assert!(!out.status.success());
            assert!(!dir.path().join("must-not-exist").exists());
        }
    }
    let caps = json(&run(dir.path(), &["--json", "capabilities"]));
    assert_eq!(
        caps["docx_support"]["custom_tab_stops"]["positions_alignment_leaders_rendered"],
        false
    );
    assert_eq!(
        caps["docx_support"]["custom_tab_stops"]["position_min"],
        -31680
    );
    assert_eq!(
        caps["docx_support"]["custom_tab_stops"]["position_max"],
        31680
    );
}

#[test]
fn body_paragraph_sections_export_body_only_and_fail_before_partial_output() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sections.docx");
    std::fs::write(
        &path,
        include_bytes!("../../fileforge-core/tests/fixtures/python-docx-sections.docx"),
    )
    .unwrap();
    let full = json(&run(
        dir.path(),
        &["--json", "extract", "sections.docx", "--format", "docx"],
    ));
    assert_eq!(full["status"], "success");
    assert!(full["document"].get("header_footer_stories").is_none());
    assert!(full["document"]["layout_breaks"]
        .as_array()
        .unwrap()
        .is_empty());
    assert!(full["notices"]
        .as_array()
        .unwrap()
        .iter()
        .any(|w| w["message"]
            .as_str()
            .unwrap()
            .contains("section settings are validated and ignored")));
    for (command, target, key) in [
        ("extract", "text", "text"),
        ("extract", "md", "markdown"),
        ("convert", "html", "html"),
    ] {
        let out = run(
            dir.path(),
            &[
                "--json",
                command,
                "sections.docx",
                "--format",
                "docx",
                "--to",
                target,
            ],
        );
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
        let report = json(&out);
        if target != "html" {
            assert_eq!(report[key], full["document"][key]);
        }
        assert!(report[key]
            .as_str()
            .unwrap()
            .contains("Table stays in body order"));
    }
    let caps = json(&run(dir.path(), &["--json", "capabilities"]));
    assert_eq!(
        caps["docx_support"]["body_paragraph_sections"]["references"],
        "unsupported"
    );
    assert_eq!(
        caps["docx_support"]["body_paragraph_sections"]["auxiliary_story_extraction_enabled"],
        false
    );
    for bad in [
        r#"<w:sectPr r:id="hidden"/>"#,
        r#"<w:sectPr><w:headerReference w:type="default" r:id="h"/></w:sectPr>"#,
        r#"<w:sectPr><w:type w:val="not-a-section"/></w:sectPr>"#,
        "<w:sectPr>\u{00a0}</w:sectPr>",
    ] {
        let body = format!(
            "<w:p><w:r><w:t>Do not publish prefix</w:t></w:r></w:p><w:p><w:pPr>{bad}</w:pPr></w:p>"
        );
        std::fs::write(&path, fixture(&body)).unwrap();
        let out = run(
            dir.path(),
            &["--json", "extract", "sections.docx", "--format", "docx"],
        );
        assert!(!out.status.success());
        assert!(json(&out)["document"].is_null());
        for (command, target) in [("extract", "text"), ("extract", "md"), ("convert", "html")] {
            let out = run(
                dir.path(),
                &[command, "sections.docx", "--format", "docx", "--to", target],
            );
            assert!(!out.status.success());
            assert!(out.stdout.is_empty());
            let out = run(
                dir.path(),
                &[
                    "--json",
                    command,
                    "sections.docx",
                    "--format",
                    "docx",
                    "--to",
                    target,
                    "--output-root",
                    dir.path().to_str().unwrap(),
                    "--output",
                    "not-created",
                ],
            );
            assert!(!out.status.success());
            assert!(!dir.path().join("not-created").exists());
        }
    }
}

#[test]
fn no_proof_keeps_text_and_never_admits_nested_content_or_partial_outputs() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("real.docx"),
        include_bytes!("../../fileforge-core/tests/fixtures/python-docx-no-proof.docx"),
    )
    .unwrap();
    let full = run(
        dir.path(),
        &["--json", "extract", "real.docx", "--format", "docx"],
    );
    assert!(full.status.success());
    let full = json(&full);
    assert!(full["document"]["text"]
        .as_str()
        .unwrap()
        .contains("code_identifier <&>\tproofing enabled"));
    assert!(full["notices"]
        .as_array()
        .unwrap()
        .iter()
        .any(|w| w["message"]
            .as_str()
            .unwrap()
            .contains("spelling and grammar checks are not performed")));
    for (command, target, key) in [
        ("extract", "text", "text"),
        ("extract", "md", "markdown"),
        ("convert", "html", "html"),
    ] {
        let raw = run(
            dir.path(),
            &[command, "real.docx", "--format", "docx", "--to", target],
        );
        assert!(raw.status.success());
        let report = json(&run(
            dir.path(),
            &[
                "--json",
                command,
                "real.docx",
                "--format",
                "docx",
                "--to",
                target,
            ],
        ));
        assert_eq!(raw.stdout, report[key].as_str().unwrap().as_bytes());
        assert!(String::from_utf8_lossy(&raw.stdout).contains("proofing enabled"));
    }
    for hint in [
        "<w:noProof r:id=\"missing\"/>",
        "<w:noProof><w:t>private</w:t></w:noProof>",
        "<w:noProof>&#160;</w:noProof>",
        "<w:noProof/><w:vanish/>",
    ] {
        let body = format!("<w:p><w:r><w:t>safe first</w:t></w:r></w:p><w:p><w:r><w:rPr>{hint}</w:rPr><w:t>later text</w:t></w:r></w:p>");
        std::fs::write(dir.path().join("bad.docx"), fixture(&body)).unwrap();
        for option in [
            None,
            Some("--include-pictures"),
            Some("--include-headers-footers"),
        ] {
            let mut args = vec!["--json", "extract", "bad.docx", "--format", "docx"];
            if let Some(option) = option {
                args.push(option);
            }
            let out = run(dir.path(), &args);
            assert!(!out.status.success());
            assert!(json(&out)["document"].is_null());
        }
        for (command, target) in [("extract", "text"), ("extract", "md"), ("convert", "html")] {
            let out = run(
                dir.path(),
                &[command, "bad.docx", "--format", "docx", "--to", target],
            );
            assert!(!out.status.success());
            assert!(out.stdout.is_empty());
            let out = run(
                dir.path(),
                &[
                    "--json",
                    command,
                    "bad.docx",
                    "--format",
                    "docx",
                    "--to",
                    target,
                    "--output-root",
                    dir.path().to_str().unwrap(),
                    "--output",
                    "rejected",
                ],
            );
            assert!(!out.status.success());
            assert!(!dir.path().join("rejected").exists());
        }
    }
}
