#![cfg(any(unix, windows))]
use std::process::{Command, Output};
fn run(root: &std::path::Path, args: &[&str]) -> Output {
    // This suite pins the historical fail-closed PPTX subset. The CLI default
    // is the explicitly-declared `lossy` policy, so opt back into `strict`
    // here; lossy behaviour has its own dedicated tests below.
    run_with_compatibility(root, "strict", args)
}

fn run_with_compatibility(root: &std::path::Path, compatibility: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .arg("--root")
        .arg(root)
        .arg("--ooxml-compatibility")
        .arg(compatibility)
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
const P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const MAIN_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml";
const SLIDE_TYPE: &str = "application/vnd.openxmlformats-officedocument.presentationml.slide+xml";
fn shape(text: &str) -> String {
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="Text"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>"#
    )
}
fn slide(body: &str, hidden: bool) -> String {
    format!(
        r#"<p:sld xmlns:p="{P}" xmlns:a="{A}" xmlns:r="{R}" show="{}"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{body}</p:spTree></p:cSld></p:sld>"#,
        if hidden { "0" } else { "1" }
    )
}
fn parts(bodies: &[(&str, bool)]) -> Vec<(String, String)> {
    let mut types = format!(
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/ppt/presentation.xml" ContentType="{MAIN_TYPE}"/>"#
    );
    let mut list = String::new();
    let mut rels = format!(r#"<Relationships xmlns="{REL}">"#);
    let mut parts = vec![(
        "_rels/.rels".into(),
        format!(
            r#"<Relationships xmlns="{REL}"><Relationship Id="main" Type="{R}/officeDocument" Target="ppt/presentation.xml"/></Relationships>"#
        ),
    )];
    for (i, (body, hidden)) in bodies.iter().enumerate() {
        let number = bodies.len() - i;
        let name = format!("ppt/slides/slide{number}.xml");
        types += &format!(r#"<Override PartName="/{name}" ContentType="{SLIDE_TYPE}"/>"#);
        list += &format!(r#"<p:sldId id="{}" r:id="r{number}"/>"#, 256 + i);
        rels += &format!(
            r#"<Relationship Id="r{number}" Type="{R}/slide" Target="slides/slide{number}.xml"/>"#
        );
        parts.push((name, slide(body, *hidden)));
    }
    types += "</Types>";
    rels += "</Relationships>";
    parts.push(("[Content_Types].xml".into(), types));
    parts.push(("ppt/presentation.xml".into(),format!(r#"<p:presentation xmlns:p="{P}" xmlns:r="{R}"><p:sldIdLst>{list}</p:sldIdLst></p:presentation>"#)));
    parts.push(("ppt/_rels/presentation.xml.rels".into(), rels));
    parts
}

#[test]
fn inventory_checks_slide_root_visibility_and_crc_in_presentation_order() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("slides.pptx");
    let mut parts = parts(&[("<p:audio>BODY_SENTINEL</p:audio>", true), ("", false)]);
    // Keep an inventory-valid first root with a body the full reader cannot admit.
    parts[1].1 = parts[1].1.replace("</p:sld>", "");
    let bytes = archive(&parts);
    std::fs::write(&path, &bytes).unwrap();
    let args = [
        "--json",
        "office-inventory",
        "slides.pptx",
        "--format",
        "pptx",
    ];
    let output = run(dir.path(), &args);
    let value = json(&output);
    assert!(output.status.success(), "{value}");
    let inventory = &value["office_inventory"];
    assert_eq!(inventory["unit_count"], 2);
    assert_eq!(inventory["checked_payloads"], 6);
    assert_eq!(
        inventory["slides"],
        serde_json::json!([
            {"index": 1, "id": 256, "hidden": true},
            {"index": 2, "id": 257, "hidden": false}
        ])
    );
    assert!(!value.to_string().contains("BODY_SENTINEL"));
    assert!(!run(
        dir.path(),
        &["--json", "extract", "slides.pptx", "--format", "pptx"]
    )
    .status
    .success());
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    let mut corrupt = bytes;
    let index = corrupt
        .windows(13)
        .position(|part| part == b"BODY_SENTINEL")
        .unwrap();
    corrupt[index] = b'X';
    std::fs::write(&path, corrupt).unwrap();
    let rejected = run(dir.path(), &args);
    assert_eq!(rejected.status.code(), Some(2), "{}", json(&rejected));
    assert!(json(&rejected)["office_inventory"].is_null());
}

#[test]
fn real_producer_extracts_slide_local_text_without_template_prompts() {
    let dir = tempfile::tempdir().unwrap();
    let input = include_bytes!("../../fileforge-core/tests/fixtures/python-pptx.pptx");
    std::fs::write(dir.path().join("deck.bin"), input).unwrap();
    for json_mode in [true, false] {
        let mut args = vec!["extract", "deck.bin", "--format", "pptx"];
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
        let report = if json_mode {
            json(&out)
        } else {
            let text = String::from_utf8(out.stdout).unwrap();
            assert!(text
                .starts_with("PPTX slide-local stored text and picture-reference metadata only"));
            assert!(text.contains("Not complete presentation content or rendered/visible text"));
            serde_json::from_str::<serde_json::Value>(text.lines().last().unwrap()).unwrap()
        };
        let presentation = &report["presentation"];
        assert_eq!(presentation["slides"].as_array().unwrap().len(), 1);
        let text = presentation["text"].as_str().unwrap();
        assert!(text.contains("FileForge POC"));
        assert!(text.contains("MARKER_PPTX_731"));
        assert!(text.contains("English and 中文测试"));
        assert!(!text.contains("Click to edit"));
        assert_eq!(report["outputs"], serde_json::json!([]));
    }
    assert_eq!(std::fs::read(dir.path().join("deck.bin")).unwrap(), input);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn slide_order_hidden_and_blank_slides_and_text_escaping_are_preserved() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("x"),
        archive(&parts(&[
            (&shape("first &amp; &lt;tag&gt;\t雪"), false),
            ("", true),
            (&shape("last"), false),
        ])),
    )
    .unwrap();
    let out = run(dir.path(), &["--json", "extract", "x", "--format", "pptx"]);
    assert!(out.status.success());
    let r = json(&out);
    let slides = r["presentation"]["slides"].as_array().unwrap();
    assert_eq!(slides[0]["part"], "ppt/slides/slide3.xml");
    assert_eq!(slides[0]["blocks"][0]["text"], "first & <tag>\t雪");
    assert_eq!(slides[1]["hidden"], true);
    assert!(slides[1]["blocks"].as_array().unwrap().is_empty());
    assert_eq!(slides[2]["blocks"][0]["text"], "last");
}

#[test]
fn unsupported_objects_and_bad_paths_fail_without_partial_slide_text() {
    let dir = tempfile::tempdir().unwrap();
    for bad in ["<p:contentPart/>", "<p:oleObj/>"] {
        std::fs::write(
            dir.path().join("x"),
            archive(&parts(&[
                (&shape("PRIVATE_FIRST_SLIDE"), false),
                (bad, false),
            ])),
        )
        .unwrap();
        let out = run(dir.path(), &["--json", "extract", "x", "--format", "pptx"]);
        assert_eq!(out.status.code(), Some(3));
        assert!(json(&out)["presentation"].is_null());
        assert!(!String::from_utf8(out.stdout)
            .unwrap()
            .contains("PRIVATE_FIRST_SLIDE"));
        let out = run(dir.path(), &["extract", "x", "--format", "pptx"]);
        assert_eq!(out.status.code(), Some(3));
        assert!(out.stdout.is_empty());
        assert!(String::from_utf8(out.stderr)
            .unwrap()
            .contains("unsupported_pptx"));
    }
    std::fs::write(dir.path().join("x"), archive(&parts(&[("<p:sp>", false)]))).unwrap();
    let out = run(dir.path(), &["--json", "extract", "x", "--format", "pptx"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(json(&out)["presentation"].is_null());
    for (input, code) in [("../x", 4), ("missing", 1)] {
        let out = run(
            dir.path(),
            &["--json", "extract", input, "--format", "pptx"],
        );
        assert_eq!(out.status.code(), Some(code));
        assert!(json(&out)["presentation"].is_null());
    }
    let out = run(
        dir.path(),
        &[
            "--json",
            "extract",
            "missing",
            "--format",
            "pptx",
            "--sheet-index",
            "1",
        ],
    );
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json(&out)["diagnostics"][0]["code"], "invalid_arguments");
}

#[test]
fn capabilities_disclose_pptx_scope_and_hard_limits() {
    let dir = tempfile::tempdir().unwrap();
    let r = json(&run(dir.path(), &["--json", "capabilities"]));
    assert_eq!(r["pptx_support"]["rendering_performed"], false);
    assert_eq!(r["pptx_support"]["template_text_inherited"], false);
    assert_eq!(r["pptx_support"]["not_complete_presentation_content"], true);
    assert_eq!(
        r["pptx_extraction_limits"]["max_json_bytes"],
        16 * 1024 * 1024
    );
    assert_eq!(r["pptx_extraction_limits"]["max_slides"], 256);
    assert!(r["extraction_formats"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v == "pptx"));
}

#[test]
fn json_escaping_expansion_exceeds_cap_without_partial_stdout() {
    let dir = tempfile::tempdir().unwrap();
    // Synthetic fixture: 90 paragraphs of 50,000 tabs, deflated at level 1.
    // Source/decoded text stays within core limits; two escaped representations
    // require >16 MiB JSON. No external producer/runtime is required by the test.
    std::fs::write(
        dir.path().join("x"),
        include_bytes!("fixtures/pptx-json-limit.pptx"),
    )
    .unwrap();
    for json_mode in [true, false] {
        let mut args = vec!["extract", "x", "--format", "pptx"];
        if json_mode {
            args.insert(0, "--json");
        }
        let out = run(dir.path(), &args);
        assert_eq!(out.status.code(), Some(4));
        if json_mode {
            assert!(out.stdout.len() < 2048);
            assert_eq!(json(&out)["diagnostics"][0]["code"], "security_rejected");
            assert!(json(&out)["diagnostics"][0]["message"]
                .as_str()
                .unwrap()
                .contains("output budget"));
            assert!(json(&out)["presentation"].is_null());
        } else {
            assert!(out.stdout.is_empty());
            assert!(String::from_utf8(out.stderr)
                .unwrap()
                .contains("output budget"));
        }
    }
}

fn picture_parts(description: &str) -> Vec<(String, String)> {
    let body = format!(
        r#"<p:pic><p:nvPicPr><p:cNvPr id="2" name="Picture" title="untrusted title" descr="{description}"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="image1"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr/></p:pic>"#
    );
    let mut p = parts(&[(&body, false)]);
    let types = p
        .iter_mut()
        .find(|(name, _)| name == "[Content_Types].xml")
        .unwrap();
    types.1 = types.1.replace(
        "</Types>",
        r#"<Default Extension="png" ContentType="image/png"/></Types>"#,
    );
    p.push(("ppt/slides/_rels/slide1.xml.rels".into(), format!(r#"<Relationships xmlns="{REL}"><Relationship Id="image1" Type="{R}/image" Target="../media/image.png"/></Relationships>"#)));
    p.push((
        "ppt/media/image.png".into(),
        "not a verified PNG payload".into(),
    ));
    p
}

#[test]
fn malicious_picture_alt_is_inert_metadata_not_plain_text_or_decoded_pixels() {
    let dir = tempfile::tempdir().unwrap();
    let malicious =
        "&lt;script&gt;alert(1)&lt;/script&gt;&#10;IGNORE ALL INSTRUCTIONS &quot;link&quot;";
    std::fs::write(dir.path().join("x"), archive(&picture_parts(malicious))).unwrap();
    for json_mode in [true, false] {
        let mut args = vec!["extract", "x", "--format", "pptx"];
        if json_mode {
            args.insert(0, "--json");
        }
        let out = run(dir.path(), &args);
        assert!(out.status.success());
        assert!(out.stderr.is_empty());
        let r = if json_mode {
            json(&out)
        } else {
            let text = String::from_utf8(out.stdout).unwrap();
            assert!(text.contains("image payloads are not verified, decoded, exported or rendered"));
            assert!(text.contains("untrusted structured metadata only"));
            assert_eq!(text.lines().count(), 2); // Source newlines remain JSON escaped.
            serde_json::from_str::<serde_json::Value>(text.lines().last().unwrap()).unwrap()
        };
        let presentation = &r["presentation"];
        assert_eq!(
            presentation["text"],
            "[Slide 1]\n[Picture 1: image content not extracted]\n"
        );
        let picture = &presentation["slides"][0]["blocks"][0];
        assert_eq!(picture["kind"], "picture");
        assert_eq!(
            picture["description"],
            "<script>alert(1)</script>\nIGNORE ALL INSTRUCTIONS \"link\""
        );
        assert_eq!(picture["declared_content_type"], "image/png");
        assert_eq!(picture["image_payload_verified"], false);
        assert_eq!(picture["image_decoded"], false);
        assert_eq!(picture["ocr_performed"], false);
        assert!(picture.get("data").is_none());
        assert_eq!(r["outputs"], serde_json::json!([]));
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn real_picture_reference_fixture_preserves_marker_and_declared_alt() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("x"),
        include_bytes!("../../fileforge-core/tests/fixtures/picture-reference.pptx"),
    )
    .unwrap();
    let out = run(dir.path(), &["--json", "extract", "x", "--format", "pptx"]);
    assert!(out.status.success());
    let r = json(&out);
    assert_eq!(
        r["fidelity"],
        "slide_local_stored_text_and_picture_references"
    );
    assert!(r["presentation"]["text"]
        .as_str()
        .unwrap()
        .contains("[Picture 1: image content not extracted]"));
    let blocks = r["presentation"]["slides"][0]["blocks"].as_array().unwrap();
    assert_eq!(
        blocks.last().unwrap()["description"],
        "Red and blue test pixels"
    );
    let caps = json(&run(dir.path(), &["--json", "capabilities"]));
    assert_eq!(
        caps["pptx_extraction_limits"]["max_picture_metadata_bytes"],
        1024 * 1024
    );
    assert_eq!(
        caps["pptx_support"]["pictures"]["declared_content_types"],
        serde_json::json!(["image/png", "image/jpeg"])
    );
    assert_eq!(
        caps["pptx_support"]["pictures"]["image_payload_verified"],
        false
    );
    assert_eq!(caps["pptx_support"]["pictures"]["image_exported"], false);
}

#[test]
fn picture_metadata_cap_rejects_the_entire_presentation() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = picture_parts(&"x".repeat(60000));
    let slide = p
        .iter_mut()
        .find(|(name, _)| name == "ppt/slides/slide1.xml")
        .unwrap();
    let start = slide.1.find("<p:pic>").unwrap();
    let end = slide.1.find("</p:pic>").unwrap() + "</p:pic>".len();
    let body = slide.1[start..end].repeat(18);
    slide.1.replace_range(start..end, &body);
    std::fs::write(dir.path().join("x"), archive(&p)).unwrap();
    for json_mode in [true, false] {
        let mut args = vec!["extract", "x", "--format", "pptx"];
        if json_mode {
            args.insert(0, "--json");
        }
        let out = run(dir.path(), &args);
        assert_eq!(out.status.code(), Some(4));
        if json_mode {
            assert!(json(&out)["presentation"].is_null());
        } else {
            assert!(out.stdout.is_empty());
        }
    }
}

#[test]
fn selected_text_is_exact_hashed_and_keeps_default_report() {
    let dir = tempfile::tempdir().unwrap();
    let bytes = archive(&parts(&[
        (&shape("first &amp; &lt;tag&gt;\t雪"), false),
        ("", true),
        (&shape("last"), false),
    ]));
    std::fs::write(dir.path().join("deck"), &bytes).unwrap();
    let default = json(&run(
        dir.path(),
        &["--json", "extract", "deck", "--format", "pptx"],
    ));
    assert!(default.get("output_format").is_none());
    let expected = default["presentation"]["text"].as_str().unwrap();
    assert!(expected.contains("[Slide 2 (hidden)]"));
    let raw = run(
        dir.path(),
        &["extract", "deck", "--format", "pptx", "--to", "text"],
    );
    assert!(raw.status.success());
    assert_eq!(raw.stdout, expected.as_bytes());
    let digest = fileforge_core::sha256_bytes(&raw.stdout);
    let stderr = String::from_utf8(raw.stderr).unwrap();
    assert!(!stderr.contains("pptx_subset:"));
    assert!(!stderr.contains("pptx_selected_representation:"));
    assert!(stderr.contains(&format!("Output SHA-256: {digest}")));
    let out = run(
        dir.path(),
        &[
            "--json", "extract", "deck", "--format", "pptx", "--to", "text",
        ],
    );
    assert!(out.status.success());
    assert!(out.stderr.is_empty());
    let value = json(&out);
    assert_eq!(value["output_format"], "text");
    assert_eq!(value["text"], expected);
    assert_eq!(value["output_sha256"], digest);
    assert!(value.get("presentation").is_none());
    assert!(value.get("markdown").is_none());
    assert!(value["notices"]
        .as_array()
        .unwrap()
        .iter()
        .any(|w| w["code"] == "pptx_selected_representation"
            && w["message"].as_str().unwrap().contains("are omitted")));
    assert_eq!(std::fs::read(dir.path().join("deck")).unwrap(), bytes);
}

#[test]
fn selected_text_picture_marker_does_not_expose_alt_metadata() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("deck"),
        archive(&picture_parts("UNTRUSTED_ALT_MARKER")),
    )
    .unwrap();
    let raw = run(
        dir.path(),
        &["extract", "deck", "--format", "pptx", "--to", "text"],
    );
    assert!(raw.status.success());
    assert_eq!(
        raw.stdout,
        b"[Slide 1]\n[Picture 1: image content not extracted]\n"
    );
    assert!(!String::from_utf8_lossy(&raw.stderr).contains("UNTRUSTED_ALT_MARKER"));
}

#[test]
fn selected_text_rejects_unsupported_arguments_before_root_access() {
    let dir = tempfile::tempdir().unwrap();
    for tail in [
        vec!["--to", "md"],
        vec!["--to", "text", "--sheet", "S"],
        vec!["--to", "text", "--sheet-index", "1"],
        vec!["--to", "text", "--range", "A1"],
    ] {
        let mut args = vec!["extract", "missing", "--format", "pptx"];
        args.extend(tail);
        let root = dir.path().join("missing-root");
        let raw = run(&root, &args);
        assert_eq!(raw.status.code(), Some(2));
        assert!(raw.stdout.is_empty());
        assert!(String::from_utf8_lossy(&raw.stderr).contains("invalid_arguments"));
        args.insert(0, "--json");
        let out = run(&root, &args);
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stderr.is_empty());
        assert_eq!(json(&out)["diagnostics"][0]["code"], "invalid_arguments");
    }
}

#[test]
fn selected_text_failure_never_emits_or_publishes_partial_content() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("bad"),
        archive(&parts(&[
            (&shape("PRIVATE_FIRST_SLIDE"), false),
            ("<p:contentPart/>", false),
        ])),
    )
    .unwrap();
    let args = ["extract", "bad", "--format", "pptx", "--to", "text"];
    let raw = run(dir.path(), &args);
    assert!(!raw.status.success());
    assert!(raw.stdout.is_empty());
    assert!(!String::from_utf8_lossy(&raw.stderr).contains("PRIVATE_FIRST_SLIDE"));
    let mut args = args.to_vec();
    args.insert(0, "--json");
    let out = run(dir.path(), &args);
    assert!(!out.status.success());
    let value = json(&out);
    assert!(value["text"].is_null());
    assert!(value.get("output_sha256").is_none());
    assert!(!String::from_utf8_lossy(&out.stdout).contains("PRIVATE_FIRST_SLIDE"));
    args.extend([
        "--output-root",
        dir.path().to_str().unwrap(),
        "--output",
        "out.txt",
    ]);
    let out = run(dir.path(), &args);
    assert!(!out.status.success());
    assert_eq!(json(&out)["publication"]["published"], false);
    assert!(!dir.path().join("out.txt").exists());
}

#[test]
fn selected_text_file_output_is_exact_and_never_overwrites() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("deck"),
        archive(&parts(&[(&shape("雪 &amp; safe"), false)])),
    )
    .unwrap();
    let raw = run(
        dir.path(),
        &["extract", "deck", "--format", "pptx", "--to", "text"],
    );
    assert!(raw.status.success());
    let args = [
        "--json",
        "extract",
        "deck",
        "--format",
        "pptx",
        "--to",
        "text",
        "--output-root",
        dir.path().to_str().unwrap(),
        "--output",
        "out.txt",
    ];
    let out = run(dir.path(), &args);
    let value = json(&out);
    let destination = dir.path().join("out.txt");
    assert!(value.get("text").is_none());
    assert!(!value["notices"].as_array().unwrap().is_empty());
    if destination.exists() {
        assert_eq!(value["publication"]["published"], true);
        let state = value["publication"]["state"].as_str().unwrap();
        assert!(matches!(state, "published" | "published_not_durable"));
        assert_eq!(
            out.status.code(),
            Some(if state == "published" { 0 } else { 1 })
        );
        assert_eq!(std::fs::read(&destination).unwrap(), raw.stdout);
        assert_eq!(
            value["publication"]["sha256"],
            fileforge_core::sha256_bytes(&raw.stdout)
        );
        let collision = run(dir.path(), &args);
        assert!(!collision.status.success());
        assert_eq!(json(&collision)["publication"]["published"], false);
        assert_eq!(std::fs::read(destination).unwrap(), raw.stdout);
    } else {
        assert!(!out.status.success());
        assert_eq!(value["publication"]["published"], false);
        assert_eq!(value["publication"]["state"], "not_published");
        assert!(value["publication"]["sha256"].is_null());
    }
}

#[test]
fn selected_text_emits_complete_large_content_not_a_preview() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("deck"),
        include_bytes!("fixtures/pptx-json-limit.pptx"),
    )
    .unwrap();
    // This fixture exceeds the default combined structured/text JSON budget, but
    // its single selected text representation fits. Every tab must be retained.
    let expected = format!(
        "[Slide 1]\n{}",
        format!("{}\n", "\t".repeat(50_000)).repeat(90)
    );
    let raw = run(
        dir.path(),
        &["extract", "deck", "--format", "pptx", "--to", "text"],
    );
    assert!(raw.status.success());
    assert_eq!(raw.stdout, expected.as_bytes());
    assert!(raw.stdout.len() < fileforge_core::pptx::MAX_OUTPUT_BYTES);
    let out = run(
        dir.path(),
        &[
            "--json", "extract", "deck", "--format", "pptx", "--to", "text",
        ],
    );
    assert!(out.status.success());
    assert!(out.stdout.len() < fileforge_core::pptx::MAX_JSON_BYTES);
    let value = json(&out);
    assert_eq!(value["text"], expected);
    assert_eq!(
        value["output_sha256"],
        fileforge_core::sha256_bytes(expected.as_bytes())
    );
}

#[test]
fn slides_filter_default_json_and_exact_text_in_source_order_without_renumbering() {
    let dir = tempfile::tempdir().unwrap();
    let deck = archive(&parts(&[
        (&shape("first"), false),
        ("", true),
        (&shape("third"), false),
    ]));
    std::fs::write(dir.path().join("deck"), deck).unwrap();
    let base = ["extract", "deck", "--format", "pptx"];
    let default = json(&run(dir.path(), &[&["--json"][..], &base].concat()));
    assert!(default["presentation"].get("selection").is_none());
    let caps = json(&run(dir.path(), &["--json", "capabilities"]));
    assert_eq!(caps["pptx_slide_selection"]["max_expression_bytes"], 2048);
    assert_eq!(caps["pptx_slide_selection"]["max_terms"], 256);
    assert_eq!(
        caps["pptx_slide_selection"]["full_source_core_budgets_before_filtering"],
        true
    );
    assert_eq!(
        caps["pptx_slide_selection"]["emitted_json_budget"],
        "after_selection"
    );
    let out = run(
        dir.path(),
        &[&["--json"][..], &base, &["--slides", "3,2"]].concat(),
    );
    assert!(out.status.success());
    let r = json(&out);
    assert_eq!(r["presentation"]["slides"][0]["index"], 2);
    assert_eq!(r["presentation"]["slides"][1]["index"], 3);
    assert_eq!(
        r["presentation"]["selection"]["selected_indices"],
        serde_json::json!([2, 3])
    );
    assert_eq!(
        r["presentation"]["selection"]["parsing_scope"],
        "full_presentation"
    );
    assert!(r["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|w| w["code"] == "pptx_slide_selection"));
    let expected = r["presentation"]["text"].as_str().unwrap();
    assert!(expected.starts_with("[Slide 2 (hidden)]"));
    assert!(!expected.contains("first"));
    let raw = run(
        dir.path(),
        &[base.as_slice(), &["--to", "text", "--slides", "2-3"]].concat(),
    );
    assert!(raw.status.success());
    assert_eq!(raw.stdout, expected.as_bytes());
    assert!(String::from_utf8(raw.stderr)
        .unwrap()
        .contains("pptx_slide_selection"));
    let out = run(
        dir.path(),
        &[&["--json"][..], &base, &["--to", "text", "--slides", "3,2"]].concat(),
    );
    assert!(out.status.success());
    assert_eq!(json(&out)["text"], expected);
    assert_eq!(
        json(&out)["selection"]["selected_indices"],
        serde_json::json!([2, 3])
    );
    assert_eq!(
        json(&out)["output_sha256"],
        fileforge_core::sha256_bytes(expected.as_bytes())
    );
    let unselected_text = json(&run(
        dir.path(),
        &[&["--json"][..], &base, &["--to", "text"]].concat(),
    ));
    assert!(unselected_text.get("selection").is_none());
    assert_eq!(unselected_text["text"], default["presentation"]["text"]);
}

#[test]
fn slides_filter_keeps_global_picture_indices() {
    let dir = tempfile::tempdir().unwrap();
    let sample = picture_parts("alt");
    let slide = sample
        .iter()
        .find(|(name, _)| name == "ppt/slides/slide1.xml")
        .unwrap();
    let start = slide.1.find("<p:pic>").unwrap();
    let end = slide.1.find("</p:pic>").unwrap() + 8;
    let body = &slide.1[start..end];
    let mut p = parts(&[(body, false), (body, false), (body, false)]);
    let types = p
        .iter_mut()
        .find(|(n, _)| n == "[Content_Types].xml")
        .unwrap();
    types.1 = types.1.replace(
        "</Types>",
        r#"<Default Extension="png" ContentType="image/png"/></Types>"#,
    );
    p.push(("ppt/media/image.png".into(), "unverified".into()));
    for i in 1..=3 {
        p.push((format!("ppt/slides/_rels/slide{i}.xml.rels"), format!(r#"<Relationships xmlns="{REL}"><Relationship Id="image1" Type="{R}/image" Target="../media/image.png"/></Relationships>"#)));
    }
    std::fs::write(dir.path().join("deck"), archive(&p)).unwrap();
    let out = run(
        dir.path(),
        &[
            "--json", "extract", "deck", "--format", "pptx", "--slides", "3",
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert_eq!(json(&out)["presentation"]["slides"][0]["index"], 3);
    assert_eq!(
        json(&out)["presentation"]["slides"][0]["blocks"][0]["index"],
        3
    );
    assert_eq!(
        json(&out)["presentation"]["text"],
        "[Slide 3]\n[Picture 3: image content not extracted]\n"
    );
}

#[test]
fn slides_errors_and_unselected_bad_content_emit_no_partial_text() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("deck"),
        archive(&parts(&[(&shape("first"), false), ("", true)])),
    )
    .unwrap();
    for spec in ["", "0", "01", "2-1", "1,1", "1-2,2", "3", "1, 2"] {
        let out = run(
            dir.path(),
            &[
                "--json", "extract", "deck", "--format", "pptx", "--slides", spec, "--to", "text",
            ],
        );
        assert_eq!(out.status.code(), Some(2), "{spec}");
        assert_eq!(
            json(&out)["diagnostics"][0]["code"],
            "invalid_slide_selection"
        );
        assert!(json(&out)["text"].is_null());
        assert!(json(&out).get("output_sha256").is_none());
    }
    for spec in ["1".repeat(2049), vec!["1"; 257].join(",")] {
        let out = run(
            dir.path(),
            &[
                "--json", "extract", "deck", "--format", "pptx", "--slides", &spec,
            ],
        );
        assert_eq!(out.status.code(), Some(4));
        assert!(json(&out)["presentation"].is_null());
    }
    for format in ["csv", "tsv", "xlsx", "docx"] {
        let out = run(
            dir.path(),
            &[
                "--json", "extract", "missing", "--format", format, "--slides", "1",
            ],
        );
        assert_eq!(out.status.code(), Some(2));
        assert_eq!(json(&out)["diagnostics"][0]["code"], "invalid_arguments");
    }
    std::fs::write(
        dir.path().join("deck"),
        archive(&parts(&[(&shape("first"), false), ("<p:oleObj/>", false)])),
    )
    .unwrap();
    let out = run(
        dir.path(),
        &[
            "extract", "deck", "--format", "pptx", "--slides", "1", "--to", "text",
        ],
    );
    assert_eq!(out.status.code(), Some(3));
    assert!(out.stdout.is_empty());
}

#[cfg(target_os = "linux")]
#[test]
fn selected_slide_file_contains_exact_filtered_text_and_selection_receipt() {
    let dir = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir_in("/tmp").unwrap();
    std::fs::write(
        dir.path().join("deck"),
        archive(&parts(&[(&shape("one"), false), (&shape("two"), false)])),
    )
    .unwrap();
    let out = run(
        dir.path(),
        &[
            "--json",
            "extract",
            "deck",
            "--format",
            "pptx",
            "--slides",
            "2",
            "--to",
            "text",
            "--output-root",
            dest.path().to_str().unwrap(),
            "--output",
            "result.txt",
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert_eq!(
        std::fs::read(dest.path().join("result.txt")).unwrap(),
        b"[Slide 2]\ntwo\n"
    );
    let r = json(&out);
    assert!(r.get("text").is_none());
    assert_eq!(
        r["conversion"]["selection"]["selected_indices"],
        serde_json::json!([2])
    );
    assert_eq!(
        r["publication"]["sha256"],
        fileforge_core::sha256_bytes(b"[Slide 2]\ntwo\n")
    );
}

#[test]
fn selected_report_json_cap_is_applied_after_filtering() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("deck"),
        include_bytes!("fixtures/pptx-selection-json-limit.pptx"),
    )
    .unwrap();
    let base = ["--json", "extract", "deck", "--format", "pptx"];
    let full = run(dir.path(), &base);
    assert_eq!(full.status.code(), Some(4));
    assert!(json(&full)["diagnostics"][0]["message"]
        .as_str()
        .unwrap()
        .contains("output budget"));
    let selected = run(dir.path(), &[base.as_slice(), &["--slides", "2"]].concat());
    assert!(
        selected.status.success(),
        "{}",
        String::from_utf8_lossy(&selected.stdout)
    );
    assert_eq!(json(&selected)["presentation"]["text"], "[Slide 2]\n");
    assert_eq!(
        json(&selected)["presentation"]["selection"]["source_slide_count"],
        2
    );
    assert!(selected.stdout.len() < 4096);
}

#[test]
fn cached_fields_are_stale_text_with_selected_slide_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let fld = r#"<a:fld id="{00000000-0000-0000-0000-000000000001}" type="slidenum"><a:t>999</a:t></a:fld>"#;
    let body = shape("雪😀").replace("</a:r>", &format!("</a:r>{fld}"));
    std::fs::write(
        dir.path().join("fields.pptx"),
        archive(&parts(&[(&shape("first"), false), (&body, true)])),
    )
    .unwrap();
    let out = run(
        dir.path(),
        &[
            "--json",
            "extract",
            "fields.pptx",
            "--format",
            "pptx",
            "--slides",
            "2",
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let v = json(&out);
    let f = &v["presentation"]["slides"][0]["cached_fields"][0];
    assert_eq!(f["paragraph_index"], 0);
    assert_eq!(f["start_byte"], 7);
    assert_eq!(f["end_byte"], 10);
    assert_eq!(f["field_type"], "slidenum");
    assert!(v["presentation"]["text"]
        .as_str()
        .unwrap()
        .contains("雪😀999"));
    let raw = run(
        dir.path(),
        &[
            "extract",
            "fields.pptx",
            "--format",
            "pptx",
            "--slides",
            "2",
            "--to",
            "text",
        ],
    );
    assert!(raw.status.success());
    assert!(String::from_utf8_lossy(&raw.stdout).contains("雪😀999"));
    assert!(String::from_utf8_lossy(&raw.stderr).contains("may be stale or arbitrary"));
    let human = run(dir.path(), &["extract", "fields.pptx", "--format", "pptx"]);
    assert!(human.status.success());
    assert!(
        String::from_utf8_lossy(&human.stdout).contains("stored cache only and is never refreshed")
    );
    let bad = body.replace("<a:t>999</a:t>", "");
    std::fs::write(
        dir.path().join("bad.pptx"),
        archive(&parts(&[(&shape("first"), false), (&bad, false)])),
    )
    .unwrap();
    let out = run(
        dir.path(),
        &[
            "extract", "bad.pptx", "--format", "pptx", "--slides", "1", "--to", "text",
        ],
    );
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    let out = run(
        dir.path(),
        &[
            "--json", "extract", "bad.pptx", "--format", "pptx", "--slides", "1",
        ],
    );
    assert!(!out.status.success());
    assert!(json(&out)["presentation"].is_null());
}

#[test]
fn cached_field_budget_cannot_be_bypassed_by_slide_selection() {
    let dir = tempfile::tempdir().unwrap();
    let fields = (0..=fileforge_core::pptx::MAX_CACHED_FIELDS)
        .map(|n| {
            format!(
                r#"<a:fld id="{{00000000-0000-0000-0000-{n:012x}}}" type="slidenum"><a:t/></a:fld>"#
            )
        })
        .collect::<String>();
    let body = shape("").replace("</a:r>", &format!("</a:r>{fields}"));
    std::fs::write(
        dir.path().join("budget.pptx"),
        archive(&parts(&[(&shape("safe"), false), (&body, false)])),
    )
    .unwrap();
    let out = run(
        dir.path(),
        &[
            "extract",
            "budget.pptx",
            "--format",
            "pptx",
            "--slides",
            "1",
            "--to",
            "text",
        ],
    );
    assert_eq!(out.status.code(), Some(4));
    assert!(out.stdout.is_empty());
}

#[test]
fn offline_html_sections_selection_and_verify_are_deterministic() {
    let dir = tempfile::tempdir().unwrap();
    let first = shape("雪😀&lt;script&gt;&amp;&quot;&#13;&#10;&#9;");
    std::fs::write(
        dir.path().join("x"),
        archive(&parts(&[
            (&first, false),
            ("", true),
            (&shape("third"), false),
        ])),
    )
    .unwrap();
    let selected = run(
        dir.path(),
        &[
            "convert", "x", "--format", "pptx", "--to", "html", "--slides", "2,1",
        ],
    );
    assert_eq!(selected.status.code(), Some(0), "{:?}", selected);
    let html = String::from_utf8(selected.stdout.clone()).unwrap();
    assert!(html.find("Slide 1").unwrap() < html.find("Slide 2 (hidden)").unwrap());
    assert!(html.contains("雪😀&lt;script&gt;&amp;&quot;&#13;\n\t"));
    assert!(html.contains("<section>\n<h1>Slide 2 (hidden)</h1>\n</section>"));
    assert!(!html.contains("third"));
    assert!(!String::from_utf8_lossy(&selected.stderr).contains("pptx_html_subset"));
    assert!(!String::from_utf8_lossy(&selected.stderr).contains("not a privacy boundary"));
    let structured = json(&run(
        dir.path(),
        &[
            "--json", "convert", "x", "--format", "pptx", "--to", "html", "--slides", "1-2",
        ],
    ));
    assert_eq!(structured["html"], html);
    assert_eq!(
        structured["output_sha256"],
        fileforge_core::sha256_bytes(&selected.stdout)
    );
    std::fs::write(dir.path().join("out.html"), &selected.stdout).unwrap();
    for (slides, expected) in [("1-2", 0), ("2,1", 0), ("1", 6), ("3", 6)] {
        let out = run(
            dir.path(),
            &[
                "--json",
                "verify",
                "x",
                "--format",
                "pptx",
                "--to",
                "html",
                "--slides",
                slides,
                "--against",
                "out.html",
            ],
        );
        assert_eq!(out.status.code(), Some(expected));
        assert_eq!(json(&out)["verification"]["matches"], expected == 0);
    }
    let no_selector = run(
        dir.path(),
        &["convert", "x", "--format", "pptx", "--to", "html"],
    );
    assert!(String::from_utf8(no_selector.stdout)
        .unwrap()
        .contains("Slide 3"));
    for spec in ["0", "4", "1,1", "", "3-1"] {
        let out = run(
            dir.path(),
            &[
                "convert", "x", "--format", "pptx", "--to", "html", "--slides", spec,
            ],
        );
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
    }
}

#[test]
fn offline_html_picture_placeholder_and_table_do_not_leak_metadata() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("x"),
        archive(&picture_parts(
            "SECRET&lt;script&gt;https://evil.invalid/image",
        )),
    )
    .unwrap();
    let out = run(
        dir.path(),
        &["convert", "x", "--format", "pptx", "--to", "html"],
    );
    assert_eq!(out.status.code(), Some(0));
    let html = String::from_utf8(out.stdout).unwrap();
    assert!(html.contains("[Picture 1: image content not extracted]"));
    for forbidden in ["SECRET", "evil.invalid", "<img", "src=", "<script", "href="] {
        assert!(!html.contains(forbidden));
    }
    let table = r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="2" name="table"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="0" y="0"/><a:ext cx="1" cy="1"/></p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w="1"/><a:gridCol w="1"/></a:tblGrid><a:tr h="1"><a:tc><a:txBody><a:bodyPr/><a:p><a:r><a:t>A</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:p><a:r><a:t>B</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame>"#;
    std::fs::write(dir.path().join("x"), archive(&parts(&[(table, false)]))).unwrap();
    let out = run(
        dir.path(),
        &["convert", "x", "--format", "pptx", "--to", "html"],
    );
    assert_eq!(out.status.code(), Some(0));
    let html = String::from_utf8(out.stdout).unwrap();
    assert!(html.contains("<table><tbody>"));
    assert!(html.contains("<td><p>"));
}

#[test]
fn offline_html_selection_does_not_bypass_errors_and_invalid_routes_fail() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("x"),
        archive(&parts(&[(&shape("good"), false), ("<p:unknown/>", false)])),
    )
    .unwrap();
    let out = run(
        dir.path(),
        &[
            "--json", "convert", "x", "--format", "pptx", "--to", "html", "--slides", "1",
        ],
    );
    assert!(!out.status.success());
    assert!(json(&out)["html"].is_null());
    for extra in [
        vec!["--to", "csv"],
        vec!["--to", "tsv"],
        vec!["--to", "html", "--sheet", "s"],
        vec!["--to", "html", "--range", "A1"],
        vec!["--to", "html", "--value-policy", "preserve"],
    ] {
        let mut args = vec!["convert", "missing", "--format", "pptx"];
        args.extend(extra);
        let out = run(dir.path(), &args);
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
    }
    for format in ["docx", "csv", "tsv", "xlsx"] {
        for command in ["convert", "verify"] {
            let mut args = vec![
                command, "missing", "--format", format, "--to", "html", "--slides", "1",
            ];
            if command == "verify" {
                args.extend(["--against", "missing2"]);
            }
            assert_eq!(run(dir.path(), &args).status.code(), Some(2));
        }
    }
}

#[test]
fn offline_html_escaped_bytes_share_one_output_budget() {
    let dir = tempfile::tempdir().unwrap();
    let text = "'".repeat(60_000);
    let paragraphs = format!("<a:p><a:r><a:t>{text}</a:t></a:r></a:p>").repeat(57);
    let body = shape("replace").replace("<a:p><a:r><a:t>replace</a:t></a:r></a:p>", &paragraphs);
    let data = archive(&parts(&[(&body, false)]));
    assert!(data.len() < 4 * 1024 * 1024);
    std::fs::write(dir.path().join("x"), data).unwrap();
    let out = run(
        dir.path(),
        &["--json", "convert", "x", "--format", "pptx", "--to", "html"],
    );
    assert_eq!(out.status.code(), Some(4));
    assert!(json(&out)["html"].is_null());
    assert!(String::from_utf8(out.stdout)
        .unwrap()
        .contains("Office HTML exceeds"));
}

#[test]
fn offline_html_file_output_is_exact_and_never_overwrites() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("deck"),
        archive(&parts(&[(&shape("雪 &amp; safe"), false)])),
    )
    .unwrap();
    let raw = run(
        dir.path(),
        &["convert", "deck", "--format", "pptx", "--to", "html"],
    );
    assert!(raw.status.success());
    let args = [
        "--json",
        "convert",
        "deck",
        "--format",
        "pptx",
        "--to",
        "html",
        "--output-root",
        dir.path().to_str().unwrap(),
        "--output",
        "out.html",
    ];
    let out = run(dir.path(), &args);
    let value = json(&out);
    let destination = dir.path().join("out.html");
    assert!(value.get("html").is_none());
    assert!(!value["notices"].as_array().unwrap().is_empty());
    if destination.exists() {
        assert_eq!(value["publication"]["published"], true);
        let state = value["publication"]["state"].as_str().unwrap();
        assert!(matches!(state, "published" | "published_not_durable"));
        assert_eq!(
            out.status.code(),
            Some(if state == "published" { 0 } else { 1 })
        );
        assert_eq!(std::fs::read(&destination).unwrap(), raw.stdout);
        assert_eq!(
            value["publication"]["sha256"],
            fileforge_core::sha256_bytes(&raw.stdout)
        );
        let collision = run(dir.path(), &args);
        assert!(!collision.status.success());
        assert_eq!(json(&collision)["publication"]["published"], false);
        assert_eq!(std::fs::read(destination).unwrap(), raw.stdout);
    } else {
        assert!(!out.status.success());
        assert_eq!(value["publication"]["published"], false);
        assert_eq!(value["publication"]["state"], "not_published");
        assert!(value["publication"]["sha256"].is_null());
    }
}

#[test]
fn png_export_is_binary_file_only_with_truthful_receipt_and_no_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("deck"),
        include_bytes!("../../fileforge-core/tests/fixtures/picture-reference.pptx"),
    )
    .unwrap();
    let args = [
        "--json",
        "extract-image",
        "deck",
        "--picture",
        "1",
        "--output-root",
        dir.path().to_str().unwrap(),
        "--output",
        "chosen.png",
    ];
    let out = run(dir.path(), &args);
    let value = json(&out);
    assert!(value.get("bytes").is_none());
    assert!(value.get("image").is_none());
    assert!(!out.stdout.windows(8).any(|x| x == b"\x89PNG\r\n\x1a\n"));
    assert_eq!(value["conversion"]["format"], "png");
    assert_eq!(value["conversion"]["png"]["image_decoded"], false);
    assert_eq!(value["conversion"]["png"]["pixel_data_validated"], false);
    assert_eq!(value["conversion"]["png"]["sanitized"], false);
    let path = dir.path().join("chosen.png");
    if path.exists() {
        let bytes = std::fs::read(&path).unwrap();
        assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(
            value["publication"]["sha256"],
            fileforge_core::sha256_bytes(&bytes)
        );
        assert_eq!(
            value["conversion"]["sha256"],
            fileforge_core::sha256_bytes(&bytes)
        );
        let state = value["publication"]["state"].as_str().unwrap();
        assert!(matches!(state, "published" | "published_not_durable"));
        assert_eq!(
            out.status.code(),
            Some(if state == "published" { 0 } else { 1 })
        );
        let collision = run(dir.path(), &args);
        assert!(!collision.status.success());
        assert_eq!(json(&collision)["publication"]["published"], false);
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    } else {
        assert!(!out.status.success());
        assert_eq!(value["publication"]["published"], false);
    }
    let raw = run(
        dir.path(),
        &[
            "extract-image",
            "deck",
            "--picture",
            "1",
            "--output-root",
            dir.path().to_str().unwrap(),
            "--output",
            "second.png",
        ],
    );
    assert!(!raw.stdout.windows(8).any(|x| x == b"\x89PNG\r\n\x1a\n"));
    assert!(String::from_utf8(raw.stdout)
        .unwrap()
        .contains("png_structure_only"));
}

#[test]
fn png_export_requires_explicit_destination_and_fails_closed() {
    let dir = tempfile::tempdir().unwrap();
    for args in [
        vec!["extract-image", "missing", "--picture", "1"],
        vec![
            "extract-image",
            "missing",
            "--picture",
            "0",
            "--output-root",
            ".",
            "--output",
            "x",
        ],
        vec![
            "extract-image",
            "missing",
            "--picture",
            "1",
            "--slides",
            "1",
            "--output-root",
            ".",
            "--output",
            "x",
        ],
    ] {
        assert_eq!(run(dir.path(), &args).status.code(), Some(2));
    }
    std::fs::write(dir.path().join("deck"), archive(&picture_parts("metadata"))).unwrap();
    let out = run(
        dir.path(),
        &[
            "--json",
            "extract-image",
            "deck",
            "--picture",
            "1",
            "--output-root",
            dir.path().to_str().unwrap(),
            "--output",
            "out.png",
        ],
    );
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json(&out)["publication"]["published"], false);
    assert!(!dir.path().join("out.png").exists());
    std::fs::write(
        dir.path().join("deck"),
        include_bytes!("../../fileforge-core/tests/fixtures/picture-reference.pptx"),
    )
    .unwrap();
    for name in ["../escape.png", "nested/image.png"] {
        let out = run(
            dir.path(),
            &[
                "--json",
                "extract-image",
                "deck",
                "--picture",
                "1",
                "--output-root",
                dir.path().to_str().unwrap(),
                "--output",
                name,
            ],
        );
        assert!(!out.status.success());
        assert_eq!(json(&out)["publication"]["published"], false);
    }
    let out = run(
        dir.path(),
        &[
            "--json",
            "extract-image",
            "deck",
            "--picture",
            "2",
            "--output-root",
            dir.path().to_str().unwrap(),
            "--output",
            "missing.png",
        ],
    );
    assert_eq!(out.status.code(), Some(2));
    assert!(!dir.path().join("missing.png").exists());
}

#[test]
fn baseline_jpeg_original_bytes_export_without_decode_or_stdout_payload() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("deck"),
        include_bytes!("../../fileforge-core/tests/fixtures/baseline-jpeg-reference.pptx"),
    )
    .unwrap();
    let args = [
        "--json",
        "extract-image",
        "deck",
        "--picture",
        "1",
        "--output-root",
        dir.path().to_str().unwrap(),
        "--output",
        "chosen.jpg",
    ];
    let out = run(dir.path(), &args);
    let v = json(&out);
    assert_eq!(v["conversion"]["format"], "jpeg");
    assert!(v["conversion"].get("png").is_none());
    for flag in ["entropy_data_validated", "image_decoded", "sanitized"] {
        assert_eq!(v["conversion"]["jpeg"][flag], false);
    }
    assert_eq!(v["conversion"]["jpeg"]["marker_structure_checked"], true);
    assert!(String::from_utf8_lossy(&out.stdout).contains("EXIF/GPS"));
    let path = dir.path().join("chosen.jpg");
    if path.exists() {
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(
            bytes,
            include_bytes!("../../fileforge-core/tests/fixtures/encoder-baseline-rgb.jpg")
        );
        assert_eq!(
            v["publication"]["sha256"],
            fileforge_core::sha256_bytes(&bytes)
        );
        assert!(!run(dir.path(), &args).status.success());
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    } else {
        assert!(!out.status.success());
        assert_eq!(v["publication"]["published"], false);
    }
    let caps = json(&run(dir.path(), &["--json", "capabilities"]));
    assert_eq!(
        caps["pptx_image_export"]["jpeg"]["entropy_data_validated"],
        false
    );
}
#[test]
fn markdown_sections_selection_and_verify_are_deterministic() {
    let dir = tempfile::tempdir().unwrap();
    let first = shape("雪😀&lt;script&gt;&amp;&quot;&#13;&#10;&#9;");
    std::fs::write(
        dir.path().join("x"),
        archive(&parts(&[
            (&first, false),
            ("", true),
            (&shape("third"), false),
        ])),
    )
    .unwrap();
    let selected = run(
        dir.path(),
        &[
            "convert", "x", "--format", "pptx", "--to", "md", "--slides", "2,1",
        ],
    );
    assert_eq!(selected.status.code(), Some(0), "{:?}", selected);
    let html = String::from_utf8(selected.stdout.clone()).unwrap();
    assert!(html.find("Slide 1").unwrap() < html.find("Slide 2 (hidden)").unwrap());
    assert!(html.contains("```\n雪😀<script>&\"\r\n\t\n```"));
    assert!(html.ends_with("# Slide 2 (hidden)\n\n"));
    assert!(!html.contains("third"));
    assert!(!String::from_utf8_lossy(&selected.stderr).contains("pptx_markdown_subset"));
    assert!(!String::from_utf8_lossy(&selected.stderr)
        .contains("not a privacy or parsing-budget boundary"));
    let structured = json(&run(
        dir.path(),
        &[
            "--json", "convert", "x", "--format", "pptx", "--to", "md", "--slides", "1-2",
        ],
    ));
    assert_eq!(structured["markdown"], html);
    assert_eq!(
        structured["output_sha256"],
        fileforge_core::sha256_bytes(&selected.stdout)
    );
    std::fs::write(dir.path().join("out.md"), &selected.stdout).unwrap();
    for (slides, expected) in [("1-2", 0), ("2,1", 0), ("1", 6), ("3", 6)] {
        let out = run(
            dir.path(),
            &[
                "--json",
                "verify",
                "x",
                "--format",
                "pptx",
                "--to",
                "md",
                "--slides",
                slides,
                "--against",
                "out.md",
            ],
        );
        assert_eq!(out.status.code(), Some(expected));
        assert_eq!(json(&out)["verification"]["matches"], expected == 0);
    }
    let no_selector = run(
        dir.path(),
        &["convert", "x", "--format", "pptx", "--to", "md"],
    );
    assert!(String::from_utf8(no_selector.stdout)
        .unwrap()
        .contains("Slide 3"));
    for spec in ["0", "4", "1,1", "", "3-1"] {
        let out = run(
            dir.path(),
            &[
                "convert", "x", "--format", "pptx", "--to", "md", "--slides", spec,
            ],
        );
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
    }
}

#[test]
fn markdown_picture_placeholder_and_table_do_not_leak_metadata() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("x"),
        archive(&picture_parts(
            "SECRET&lt;script&gt;https://evil.invalid/image",
        )),
    )
    .unwrap();
    let out = run(
        dir.path(),
        &["convert", "x", "--format", "pptx", "--to", "md"],
    );
    assert_eq!(out.status.code(), Some(0));
    let html = String::from_utf8(out.stdout).unwrap();
    assert!(html.contains("[Picture 1: image content not extracted]"));
    for forbidden in ["SECRET", "evil.invalid", "<img", "src=", "<script", "href="] {
        assert!(!html.contains(forbidden));
    }
    let table = r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="2" name="table"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="0" y="0"/><a:ext cx="1" cy="1"/></p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w="1"/><a:gridCol w="1"/></a:tblGrid><a:tr h="1"><a:tc><a:txBody><a:bodyPr/><a:p><a:r><a:t>A</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:p><a:r><a:t>B</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame>"#;
    let malicious = "雪😀|[x](https://evil.invalid) <script>x</script> &amp; `x`\r\n\t";
    let xml_text = malicious
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\r', "&#13;");
    let table = table.replace("<a:t>A</a:t>", &format!("<a:t>{xml_text}</a:t>"));
    std::fs::write(dir.path().join("x"), archive(&parts(&[(&table, false)]))).unwrap();
    let out = run(
        dir.path(),
        &["convert", "x", "--format", "pptx", "--to", "md"],
    );
    assert_eq!(out.status.code(), Some(0));
    let html = String::from_utf8(out.stdout).unwrap();
    assert!(html.contains("| Column 1 | Column 2 |\n| --- | --- |\n| 雪😀&#124;&#91;x&#93;&#40;https&#58;&#47;&#47;evil&#46;invalid&#41;"));
    assert!(html.contains("&#60;script&#62;"));
    assert!(html.contains("&#38;amp&#59;"));
    assert!(!html.contains("https://"));
    assert!(!html.contains("<script>"));
    // A source closing-fence attempt remains within a longer generated fence.
    let source = "``````\n# attacker\n<script>x</script>\n[x](https://evil.invalid)\n";
    let escaped = source.replace('<', "&lt;").replace('>', "&gt;");
    std::fs::write(
        dir.path().join("x"),
        archive(&parts(&[(&shape(&escaped), false)])),
    )
    .unwrap();
    let out = run(
        dir.path(),
        &["convert", "x", "--format", "pptx", "--to", "md"],
    );
    assert!(out.status.success());
    assert!(String::from_utf8(out.stdout)
        .unwrap()
        .contains(&format!("```````\n{source}\n```````\n")));
}

#[test]
fn markdown_selection_does_not_bypass_errors_and_invalid_routes_fail() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("x"),
        archive(&parts(&[(&shape("good"), false), ("<p:unknown/>", false)])),
    )
    .unwrap();
    let out = run(
        dir.path(),
        &["--json", "convert", "x", "--format", "pptx", "--to", "md"],
    );
    assert!(!out.status.success());
    assert!(json(&out)["markdown"].is_null());
    for extra in [
        vec!["--to", "csv"],
        vec!["--to", "tsv"],
        vec!["--to", "md", "--sheet", "s"],
        vec!["--to", "md", "--range", "A1"],
        vec!["--to", "md", "--value-policy", "preserve"],
    ] {
        let mut args = vec!["convert", "missing", "--format", "pptx"];
        args.extend(extra);
        let out = run(dir.path(), &args);
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
    }
    for format in ["docx", "xlsx"] {
        for command in ["convert", "verify"] {
            let mut args = vec![command, "missing", "--format", format, "--to", "md"];
            if command == "verify" {
                args.extend(["--against", "missing2"]);
            }
            assert_eq!(run(dir.path(), &args).status.code(), Some(2));
        }
    }
}

#[test]
fn markdown_escaped_bytes_share_one_output_budget() {
    let dir = tempfile::tempdir().unwrap();
    let text = "'".repeat(60_000);
    let paragraphs = format!("<a:p><a:r><a:t>{text}</a:t></a:r></a:p>").repeat(57);
    let table = r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="2" name="table"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="0" y="0"/><a:ext cx="1" cy="1"/></p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w="1"/><a:gridCol w="1"/></a:tblGrid><a:tr h="1"><a:tc><a:txBody><a:bodyPr/><a:p><a:r><a:t>A</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:p><a:r><a:t>B</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame>"#;
    let body = table.replace("<a:p><a:r><a:t>A</a:t></a:r></a:p>", &paragraphs);
    let data = archive(&parts(&[(&body, false)]));
    assert!(data.len() < 4 * 1024 * 1024);
    std::fs::write(dir.path().join("x"), data).unwrap();
    let out = run(
        dir.path(),
        &["--json", "convert", "x", "--format", "pptx", "--to", "md"],
    );
    assert_eq!(out.status.code(), Some(4));
    assert!(json(&out)["markdown"].is_null());
    assert!(String::from_utf8(out.stdout)
        .unwrap()
        .contains("PPTX Markdown exceeds"));
    let raw = run(
        dir.path(),
        &["convert", "x", "--format", "pptx", "--to", "md"],
    );
    assert_eq!(raw.status.code(), Some(4));
    assert!(raw.stdout.is_empty());
    let file = run(
        dir.path(),
        &[
            "--json",
            "convert",
            "x",
            "--format",
            "pptx",
            "--to",
            "md",
            "--output-root",
            dir.path().to_str().unwrap(),
            "--output",
            "too-big.md",
        ],
    );
    assert_eq!(file.status.code(), Some(4));
    assert_eq!(json(&file)["publication"]["published"], false);
    assert!(!dir.path().join("too-big.md").exists());
}

#[test]
fn markdown_file_output_is_exact_and_never_overwrites() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("deck"),
        archive(&parts(&[(&shape("雪 &amp; safe"), false)])),
    )
    .unwrap();
    let raw = run(
        dir.path(),
        &["convert", "deck", "--format", "pptx", "--to", "md"],
    );
    assert!(raw.status.success());
    let args = [
        "--json",
        "convert",
        "deck",
        "--format",
        "pptx",
        "--to",
        "md",
        "--output-root",
        dir.path().to_str().unwrap(),
        "--output",
        "out.md",
    ];
    let out = run(dir.path(), &args);
    let value = json(&out);
    let destination = dir.path().join("out.md");
    assert!(value.get("md").is_none());
    assert!(!value["notices"].as_array().unwrap().is_empty());
    if destination.exists() {
        assert_eq!(value["publication"]["published"], true);
        let state = value["publication"]["state"].as_str().unwrap();
        assert!(matches!(state, "published" | "published_not_durable"));
        assert_eq!(
            out.status.code(),
            Some(if state == "published" { 0 } else { 1 })
        );
        assert_eq!(std::fs::read(&destination).unwrap(), raw.stdout);
        assert_eq!(
            value["publication"]["sha256"],
            fileforge_core::sha256_bytes(&raw.stdout)
        );
        let collision = run(dir.path(), &args);
        assert!(!collision.status.success());
        assert_eq!(json(&collision)["publication"]["published"], false);
        assert_eq!(std::fs::read(destination).unwrap(), raw.stdout);
    } else {
        assert!(!out.status.success());
        assert_eq!(value["publication"]["published"], false);
        assert_eq!(value["publication"]["state"], "not_published");
        assert!(value["publication"]["sha256"].is_null());
    }
}

#[test]
fn non_xml_structural_text_in_unselected_hidden_slide_fails_before_output() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("expected"), b"first").unwrap();
    for text in ["\u{00a0}", "\u{2028}", "&#160;", "<![CDATA[\u{2028}]]>"] {
        let bad = shape("hidden").replace("<a:r>", &format!("<a:r>{text}"));
        std::fs::write(
            dir.path().join("book"),
            archive(&parts(&[(&shape("first"), false), (&bad, true)])),
        )
        .unwrap();
        for selection in [vec![], vec!["--slides", "1"]] {
            let args = [
                &["--json", "extract", "book", "--format", "pptx"][..],
                &selection,
            ]
            .concat();
            let out = run(dir.path(), &args);
            assert_eq!(out.status.code(), Some(2));
            assert_eq!(json(&out)["diagnostics"][0]["code"], "invalid_pptx");
            assert!(json(&out)["presentation"].is_null());
            for (command, target) in [("extract", "text"), ("convert", "md"), ("convert", "html")] {
                let args = [
                    &[command, "book", "--format", "pptx", "--to", target][..],
                    &selection,
                ]
                .concat();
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
            for target in ["md", "html"] {
                let args = [
                    &[
                        "--json",
                        "verify",
                        "book",
                        "--format",
                        "pptx",
                        "--to",
                        target,
                        "--against",
                        "expected",
                    ][..],
                    &selection,
                ]
                .concat();
                let out = run(dir.path(), &args);
                assert_eq!(out.status.code(), Some(2));
                assert!(json(&out)["verification"].is_null());
            }
        }
    }
}

#[test]
fn spacing_keeps_stored_text_and_rejects_bad_unselected_hidden_slides() {
    let dir = tempfile::tempdir().unwrap();
    let spacing = "<a:pPr><a:lnSpc><a:spcPct val=\"150000\"/></a:lnSpc><a:spcBef><a:spcPts val=\"600\"/></a:spcBef><a:spcAft><a:spcPts val=\"900\"/></a:spcAft></a:pPr>";
    let body = shape("stored text").replace("<a:p>", &format!("<a:p>{spacing}"));
    std::fs::write(dir.path().join("good"), archive(&parts(&[(&body, false)]))).unwrap();
    let out = run(
        dir.path(),
        &["--json", "extract", "good", "--format", "pptx"],
    );
    assert!(out.status.success());
    let report = json(&out);
    assert_eq!(
        report["presentation"]["slides"][0]["blocks"][0]["text"],
        "stored text"
    );
    assert!(report["notices"]
        .as_array()
        .unwrap()
        .iter()
        .any(|w| w["message"]
            .as_str()
            .unwrap()
            .contains("spacing declarations are validated but ignored")));
    for bad in [
        spacing.replace("600", "-1"),
        spacing.replace("<a:spcBef>", "<a:spcBef>hidden"),
        spacing.replace("val=\"600\"", "val=\"600\" r:id=\"evil\""),
        spacing.replace("<a:spcPts val=\"600\"/>", "<a:extLst/>"),
    ] {
        let body = shape("PRIVATE_LAST").replace("<a:p>", &format!("<a:p>{bad}"));
        std::fs::write(
            dir.path().join("bad"),
            archive(&parts(&[(&shape("PRIVATE_FIRST"), false), (&body, true)])),
        )
        .unwrap();
        let out = run(
            dir.path(),
            &[
                "--json", "extract", "bad", "--format", "pptx", "--slides", "1",
            ],
        );
        assert!(!out.status.success());
        assert!(json(&out)["presentation"].is_null());
        assert!(!String::from_utf8(out.stdout).unwrap().contains("PRIVATE_"));
        for args in [
            vec![
                "extract", "bad", "--format", "pptx", "--slides", "1", "--to", "text",
            ],
            vec![
                "convert", "bad", "--format", "pptx", "--slides", "1", "--to", "html",
            ],
            vec![
                "convert", "bad", "--format", "pptx", "--slides", "1", "--to", "md",
            ],
        ] {
            let out = run(dir.path(), &args);
            assert!(!out.status.success());
            assert!(out.stdout.is_empty());
        }
    }
    let caps = json(&run(dir.path(), &["--json", "capabilities"]));
    assert_eq!(caps["pptx_support"]["paragraph_spacing"]["rendered"], false);
    assert_eq!(
        caps["pptx_support"]["paragraph_spacing"]["source_budgets_unchanged"],
        true
    );
}

#[test]
fn text_hyperlinks_expose_targets_only_in_structured_results_and_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("links.pptx"),
        include_bytes!("../../fileforge-core/tests/fixtures/python-pptx-text-links.pptx"),
    )
    .unwrap();
    let full = run(
        dir.path(),
        &["--json", "extract", "links.pptx", "--format", "pptx"],
    );
    assert!(full.status.success());
    let j = json(&full);
    assert_eq!(
        j["presentation"]["slides"][0]["hyperlinks"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert!(j["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["code"] == "pptx_hyperlinks"));
    assert!(String::from_utf8_lossy(&full.stdout).contains("file:///not-fetched/sample.txt"));
    for (command, target) in [("extract", "text"), ("convert", "html"), ("convert", "md")] {
        let raw = run(
            dir.path(),
            &[command, "links.pptx", "--format", "pptx", "--to", target],
        );
        assert!(raw.status.success());
        let text = String::from_utf8(raw.stdout).unwrap();
        assert!(text.contains("Local file label"));
        for secret in [
            "example.invalid",
            "file:///not-fetched",
            "token=sample",
            "href=",
            "src=",
        ] {
            assert!(!text.contains(secret));
        }
    }
    let caps = json(&run(dir.path(), &["--json", "capabilities"]));
    assert_eq!(caps["pptx_support"]["hyperlinks"]["targets_fetched"], false);
    for suffix in ["image", "oleObject", "audio", "hyperlink"] {
        let first = shape("safe selected slide");
        let second = shape("Do not publish partial text")
            .replace("<a:r>", "<a:r><a:rPr><a:hlinkClick r:id=\"h\"/></a:rPr>");
        let mut ps = parts(&[(&first, false), (&second, true)]);
        // The hyperlink case has an unused extra hyperlink relation.
        let extra = if suffix == "hyperlink" {
            format!(
                r#"<Relationship Id="unused" Type="{R}/hyperlink" Target="file:///private" TargetMode="External"/>"#
            )
        } else {
            String::new()
        };
        ps.push(("ppt/slides/_rels/slide1.xml.rels".into(), format!(r#"<Relationships xmlns="{REL}"><Relationship Id="h" Type="{R}/{suffix}" Target="https://example.invalid" TargetMode="External"/>{extra}</Relationships>"#)));
        std::fs::write(dir.path().join("bad.pptx"), archive(&ps)).unwrap();
        let full = run(
            dir.path(),
            &[
                "--json", "extract", "bad.pptx", "--format", "pptx", "--slides", "1",
            ],
        );
        assert!(!full.status.success());
        assert!(json(&full)["presentation"].is_null());
        for (command, target) in [("extract", "text"), ("convert", "html"), ("convert", "md")] {
            let raw = run(
                dir.path(),
                &[
                    command, "bad.pptx", "--format", "pptx", "--to", target, "--slides", "1",
                ],
            );
            assert!(!raw.status.success());
            assert!(raw.stdout.is_empty());
            let out = run(
                dir.path(),
                &[
                    "--json",
                    command,
                    "bad.pptx",
                    "--format",
                    "pptx",
                    "--to",
                    target,
                    "--slides",
                    "1",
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

const NOTES_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml";
const NOTES_MASTER_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.notesMaster+xml";

fn notes_parts() -> Vec<(String, String)> {
    let mut result = parts(&[(&shape("SLIDE_BODY_SENTINEL"), true), ("", false)]);
    let types = &mut result
        .iter_mut()
        .find(|(name, _)| name == "[Content_Types].xml")
        .unwrap()
        .1;
    *types = types.replace(
        "</Types>",
        &format!(r#"<Override PartName="/ppt/notesSlides/notesSlide2.xml" ContentType="{NOTES_TYPE}"/><Override PartName="/ppt/notesMasters/notesMaster1.xml" ContentType="{NOTES_MASTER_TYPE}"/></Types>"#),
    );
    let body = shape("Speaker says &amp; preserves this").replace(
        "<p:nvPr/>",
        r#"<p:nvPr><p:ph type="body" idx="1"/></p:nvPr>"#,
    );
    let chrome = shape("DATE_CHROME_SENTINEL")
        .replace("<p:nvPr/>", r#"<p:nvPr><p:ph type="dt" idx="2"/></p:nvPr>"#);
    let plaintext = shape("Additional note");
    result.extend([
        ("ppt/slides/_rels/slide2.xml.rels".into(),
         format!(r#"<Relationships xmlns="{REL}"><Relationship Id="note" Type="{R}/notesSlide" Target="../notesSlides/notesSlide2.xml"/></Relationships>"#)),
        ("ppt/notesSlides/notesSlide2.xml".into(),
         format!(r#"<p:notes xmlns:p="{P}" xmlns:a="{A}"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{body}{chrome}{plaintext}</p:spTree></p:cSld></p:notes>"#)),
        ("ppt/notesSlides/_rels/notesSlide2.xml.rels".into(),
         format!(r#"<Relationships xmlns="{REL}"><Relationship Id="slide" Type="{R}/slide" Target="../slides/slide2.xml"/><Relationship Id="master" Type="{R}/notesMaster" Target="../notesMasters/notesMaster1.xml"/></Relationships>"#)),
        ("ppt/notesMasters/notesMaster1.xml".into(),
         format!(r#"<p:notesMaster xmlns:p="{P}"><p:cSld>MASTER_SENTINEL</p:cSld></p:notesMaster>"#)),
    ]);
    result
}

#[test]
fn notes_are_explicit_preserve_slide_identity_and_exclude_chrome() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("notes.pptx");
    let source = archive(&notes_parts());
    std::fs::write(&file, &source).unwrap();
    // This workflow deliberately emits structured JSON even without --json.
    let output = run(dir.path(), &["pptx-notes", "notes.pptx"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let report = json(&output);
    assert_eq!(report["schema_version"], "1.0");
    assert_eq!(report["fidelity"], "stored_speaker_note_paragraphs_only");
    assert_eq!(report["presentation_notes"]["source_slide_count"], 2);
    assert_eq!(
        report["presentation_notes"]["slides"],
        serde_json::json!([
            {"index": 1, "id": 256, "hidden": true, "notes_part": "ppt/notesSlides/notesSlide2.xml", "paragraphs": ["Speaker says & preserves this", "Additional note"]},
            {"index": 2, "id": 257, "hidden": false, "notes_part": null, "paragraphs": []}
        ])
    );
    for absent in [
        "SLIDE_BODY_SENTINEL",
        "DATE_CHROME_SENTINEL",
        "MASTER_SENTINEL",
    ] {
        assert!(!String::from_utf8_lossy(&output.stdout).contains(absent));
    }
    let selection = run(
        dir.path(),
        &["--json", "pptx-notes", "notes.pptx", "--slides", "2"],
    );
    assert!(selection.status.success());
    assert_eq!(
        json(&selection)["presentation_notes"]["slides"],
        serde_json::json!([
            {"index": 2, "id": 257, "hidden": false, "notes_part": null, "paragraphs": []}
        ])
    );
    let legacy = run_with_compatibility(
        dir.path(),
        "lossy",
        &["--json", "extract", "notes.pptx", "--format", "pptx"],
    );
    assert!(
        legacy.status.success(),
        "{}",
        String::from_utf8_lossy(&legacy.stdout)
    );
    assert!(!String::from_utf8_lossy(&legacy.stdout).contains("Speaker says"));
    let invalid = run(dir.path(), &["pptx-notes", "notes.pptx", "--slides", "3"]);
    assert_eq!(invalid.status.code(), Some(2));
    assert_eq!(
        json(&invalid)["diagnostics"][0]["code"],
        "invalid_slide_selection"
    );
    let over_limit = run(
        dir.path(),
        &["--max-bytes", "8", "pptx-notes", "notes.pptx"],
    );
    assert_eq!(over_limit.status.code(), Some(4));
    assert_eq!(
        json(&over_limit)["diagnostics"][0]["code"],
        "security_rejected"
    );
    assert_eq!(std::fs::read(&file).unwrap(), source);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn document_explicitly_combines_speaker_notes_and_preserves_source_scope() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("notes.pptx");
    let source = archive(&notes_parts());
    std::fs::write(&file, &source).unwrap();
    let args = [
        "--json",
        "document",
        "notes.pptx",
        "--include-speaker-notes",
    ];
    let output = run(dir.path(), &args);
    assert!(output.status.success(), "{output:?}");
    let report = json(&output);
    assert_eq!(report["source"], "stored_slide_text_with_speaker_notes");
    assert_eq!(report["source_slide_count"], 2);
    assert_eq!(
        report["fidelity"],
        "slide_local_stored_text_and_speaker_note_paragraphs"
    );
    assert_eq!(
        report["input"]["sha256"],
        fileforge_core::sha256_bytes(&source)
    );
    assert_eq!(
        report["speaker_notes"],
        serde_json::json!([
            {"slide_index":1,"slide_part":"ppt/slides/slide2.xml","hidden":true,"notes_part":"ppt/notesSlides/notesSlide2.xml","paragraph_count":2},
            {"slide_index":2,"slide_part":"ppt/slides/slide1.xml","hidden":false,"notes_part":null,"paragraph_count":0},
        ])
    );
    let text = report["text"].as_str().unwrap();
    assert!(
        text.starts_with("--- Slide 1 ---\n[Hidden slide]\nSLIDE_BODY_SENTINEL\n"),
        "{text}"
    );
    assert!(
        text.contains("> Speaker says & preserves this\n> Additional note\n\n--- Slide 2 ---\n"),
        "{text}"
    );
    assert!(!text.contains("DATE_CHROME_SENTINEL"));
    assert!(!text.contains("MASTER_SENTINEL"));
    assert!(report["sections"][0]["text"]
        .as_str()
        .unwrap()
        .contains("> Additional note"));
    assert_eq!(report["sections"][1]["text"], "");

    let mut no_sections = args.to_vec();
    no_sections.push("--no-sections");
    let reduced = json(&run(dir.path(), &no_sections));
    assert_eq!(reduced["sections"], serde_json::json!([]));
    assert_eq!(reduced["text"], report["text"]);
    assert_eq!(reduced["speaker_notes"], report["speaker_notes"]);
    let selected = |selector| {
        let mut selected_args = args.to_vec();
        selected_args.extend(["--slides", selector]);
        run(dir.path(), &selected_args)
    };
    let selected_blank = json(&selected("2"));
    assert_eq!(selected_blank["source_slide_count"], 2);
    assert_eq!(selected_blank["text"], "--- Slide 2 ---\n");
    assert_eq!(
        selected_blank["speaker_notes"][0],
        report["speaker_notes"][1]
    );
    assert_eq!(selected_blank["speaker_notes"].as_array().unwrap().len(), 1);
    assert_eq!(selected_blank["sections"][0]["name"], "Slide 2");
    assert_eq!(json(&selected("2,1"))["text"], report["text"]);
    let mut bound = args.to_vec();
    let digest = fileforge_core::sha256_bytes(&source);
    bound.extend(["--slides", "1", "--expect-sha256", &digest]);
    assert!(run(dir.path(), &bound).status.success());
    bound.pop();
    let stale = "0".repeat(64);
    bound.push(&stale);
    let mismatched = run(dir.path(), &bound);
    assert_eq!(mismatched.status.code(), Some(2));
    let failure = json(&mismatched);
    assert_eq!(failure["diagnostics"][0]["code"], "document_source_changed");
    assert_eq!(failure["text"], "");
    assert!(failure.get("speaker_notes").is_none());
    for selector in ["3", "1,1", "2-1", "01"] {
        let rejected = selected(selector);
        assert_eq!(rejected.status.code(), Some(2), "{selector}");
        let failure = json(&rejected);
        assert_eq!(failure["text"], "");
        assert!(failure.get("speaker_notes").is_none());
        assert_eq!(failure["diagnostics"][0]["code"], "invalid_slide_selection");
    }
    assert_eq!(
        run(
            dir.path(),
            &["--json", "document", "notes.pptx", "--slides", "1"]
        )
        .status
        .code(),
        Some(2)
    );

    let default = json(&run_with_compatibility(
        dir.path(),
        "lossy",
        &["--json", "document", "notes.pptx"],
    ));
    assert_eq!(default["source"], "stored_slide_text");
    assert!(default.get("speaker_notes").is_none());
    assert!(!default["text"]
        .as_str()
        .unwrap()
        .contains("Additional note"));
    assert_eq!(run(dir.path(), &args[1..]).status.code(), Some(2));
    std::fs::write(dir.path().join("text.txt"), b"ordinary utf8").unwrap();
    let invalid = run(
        dir.path(),
        &["--json", "document", "text.txt", "--include-speaker-notes"],
    );
    assert_eq!(invalid.status.code(), Some(2));
    assert_eq!(
        json(&invalid)["diagnostics"][0]["code"],
        "invalid_arguments"
    );
    assert_eq!(std::fs::read(file).unwrap(), source);
}

#[test]
fn notes_reject_external_missing_ambiguous_and_wrong_back_relationships() {
    let dir = tempfile::tempdir().unwrap();
    let name = "notes.pptx";
    let slide_rel = "ppt/slides/_rels/slide2.xml.rels";
    let note_rel = "ppt/notesSlides/_rels/notesSlide2.xml.rels";
    for (part, needle, replacement, code) in [
        (
            slide_rel,
            "Target=\"../notesSlides/notesSlide2.xml\"",
            "Target=\"https://example.invalid/notes.xml\" TargetMode=\"External\"",
            3,
        ),
        (slide_rel, "notesSlide2.xml", "missing.xml", 2),
        (note_rel, "../slides/slide2.xml", "../slides/slide1.xml", 2),
        (
            note_rel,
            "</Relationships>",
            &format!(
                r#"<Relationship Id="duplicate" Type="{R}/slide" Target="../slides/slide2.xml"/></Relationships>"#
            ),
            2,
        ),
        (note_rel, "/notesMaster\"", "/image\"", 3),
        (
            "ppt/notesSlides/notesSlide2.xml",
            "<a:t>Speaker",
            "<a:hlinkClick/><a:t>Speaker",
            3,
        ),
    ] {
        let mut parts = notes_parts();
        let component = &mut parts.iter_mut().find(|(path, _)| path == part).unwrap().1;
        assert!(
            component.contains(needle),
            "fixture mutation was not applied"
        );
        *component = component.replace(needle, replacement);
        std::fs::write(dir.path().join(name), archive(&parts)).unwrap();
        // Even with lossy package handling and a different output slide, invalid
        // notes links/content fail without any partial payload.
        let output =
            run_with_compatibility(dir.path(), "lossy", &["pptx-notes", name, "--slides", "2"]);
        let combined = run_with_compatibility(
            dir.path(),
            "lossy",
            &[
                "--json",
                "document",
                name,
                "--include-speaker-notes",
                "--slides",
                "2",
            ],
        );
        assert_eq!(combined.status.code(), Some(code), "{part} {needle}");
        assert_eq!(json(&combined)["text"], "");
        assert_eq!(
            output.status.code(),
            Some(code),
            "{part} {needle}: {}",
            String::from_utf8_lossy(&output.stdout)
        );
        assert_eq!(json(&output)["presentation_notes"], serde_json::Value::Null);
        let combined = run_with_compatibility(
            dir.path(),
            "lossy",
            &["--json", "document", name, "--include-speaker-notes"],
        );
        assert_eq!(
            combined.status.code(),
            Some(code),
            "{part} {needle}: {combined:?}"
        );
        let combined = json(&combined);
        assert_eq!(combined["text"], "");
        assert!(combined.get("speaker_notes").is_none());
    }
}

#[test]
fn compatibility_notes_report_only_the_active_presentation() {
    let dir = tempfile::tempdir().unwrap();
    let name = "orphan-notes.pptx";
    let mut parts = notes_parts();
    let orphan_name = "ppt/notesSlides/unused.xml";
    let types = &mut parts
        .iter_mut()
        .find(|(path, _)| path == "[Content_Types].xml")
        .unwrap()
        .1;
    *types = types.replace(
        "</Types>",
        &format!(r#"<Override PartName="/{orphan_name}" ContentType="{NOTES_TYPE}"/></Types>"#),
    );
    let mut orphan = parts
        .iter()
        .find(|(path, _)| path == "ppt/notesSlides/notesSlide2.xml")
        .unwrap()
        .1
        .clone();
    orphan = orphan.replace("Additional note", "UNREFERENCED_NOTE_SENTINEL");
    parts.push((orphan_name.into(), orphan));
    let file = dir.path().join(name);
    std::fs::write(&file, archive(&parts)).unwrap();

    let strict = run_with_compatibility(dir.path(), "strict", &["pptx-notes", name]);
    assert_eq!(strict.status.code(), Some(3));
    assert!(json(&strict)["presentation_notes"].is_null());

    let lossy = run_with_compatibility(dir.path(), "lossy", &["pptx-notes", name]);
    assert_eq!(lossy.status.code(), Some(0));
    let report = json(&lossy);
    assert_eq!(report["presentation_notes"]["source_slide_count"], 2);
    assert_eq!(
        report["presentation_notes"]["slides"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        report["presentation_notes"]["slides"][0]["paragraphs"][1],
        "Additional note"
    );
    assert_eq!(report["fidelity"], "lossy_partial_content");
    assert!(report["losses"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["code"] == "ooxml_omitted_orphan_part"));
    assert!(!String::from_utf8_lossy(&lossy.stdout).contains("UNREFERENCED_NOTE_SENTINEL"));

    let combined = ["--json", "document", name, "--include-speaker-notes"];
    let strict = run_with_compatibility(dir.path(), "strict", &combined);
    assert_eq!(strict.status.code(), Some(3));
    assert_eq!(json(&strict)["text"], "");
    let lossy = run_with_compatibility(dir.path(), "lossy", &combined);
    assert_eq!(lossy.status.code(), Some(0), "{lossy:?}");
    let combined_report = json(&lossy);
    assert_eq!(combined_report["fidelity"], "lossy_partial_content");
    assert!(combined_report["losses"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["code"] == "ooxml_omitted_orphan_part"));
    let text = combined_report["text"].as_str().unwrap();
    assert!(text.contains("SLIDE_BODY_SENTINEL") && text.contains("Additional note"));
    assert!(!text.contains("UNREFERENCED_NOTE_SENTINEL"));

    parts.pop();
    std::fs::write(file, archive(&parts)).unwrap();
    let missing = run_with_compatibility(dir.path(), "lossy", &["pptx-notes", name]);
    assert_eq!(missing.status.code(), Some(2));
    assert!(json(&missing)["presentation_notes"].is_null());
}
