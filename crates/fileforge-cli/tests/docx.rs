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
fn fixture(body: &str) -> Vec<u8> {
    archive(&[
        ("[Content_Types].xml".into(), r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#.into()),
        ("_rels/.rels".into(), r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="doc" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.into()),
        ("word/document.xml".into(), format!(r#"<w:document xmlns:w="{W}"><w:body>{body}</w:body></w:document>"#)),
    ])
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
    assert!(report["warnings"]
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
        "<w:p><w:pPr><w:numPr/></w:pPr><w:r><w:t>list</w:t></w:r></w:p>",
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
