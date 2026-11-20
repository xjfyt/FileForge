use serde_json::Value;
use std::{
    path::Path,
    process::{Command, Output},
};

fn run(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .arg("--root")
        .arg(root)
        .args(args)
        .output()
        .unwrap()
}

fn json(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|err| panic!("{err}: {output:?}"))
}

fn archive(payload: &[u8]) -> Vec<u8> {
    // A fixture with one stored, CRC-checked local entry and central entry.
    let name = b"chat_history.txt";
    let mut crc = !0u32;
    for &byte in payload {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ if crc & 1 == 0 { 0 } else { 0xedb88320 };
        }
    }
    let crc = (!crc).to_le_bytes();
    let size = (payload.len() as u32).to_le_bytes();
    let name_size = (name.len() as u16).to_le_bytes();
    let mut local = [0u8; 30];
    local[..4].copy_from_slice(b"PK\x03\x04");
    local[4] = 20;
    local[14..18].copy_from_slice(&crc);
    local[18..22].copy_from_slice(&size);
    local[22..26].copy_from_slice(&size);
    local[26..28].copy_from_slice(&name_size);
    let mut central = [0u8; 46];
    central[..4].copy_from_slice(b"PK\x01\x02");
    central[4] = 20;
    central[6] = 20;
    central[16..20].copy_from_slice(&crc);
    central[20..24].copy_from_slice(&size);
    central[24..28].copy_from_slice(&size);
    central[28..30].copy_from_slice(&name_size);
    let mut end = [0u8; 22];
    end[..4].copy_from_slice(b"PK\x05\x06");
    end[8] = 1;
    end[10] = 1;
    end[12..16].copy_from_slice(&((central.len() + name.len()) as u32).to_le_bytes());
    end[16..20].copy_from_slice(&((local.len() + name.len() + payload.len()) as u32).to_le_bytes());
    [&local[..], name, payload, &central, name, &end].concat()
}

#[test]
fn discovery_and_explicit_selection_do_not_change_the_generic_document_route() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    let payload = b"Unrecognized preamble\nChat: synthetic\nWriter 2026-11-20 10:34\nSample";
    let bytes = archive(payload);
    std::fs::write(root.join("test.zip"), &bytes).unwrap();
    let discovery = json(&run(&root, &["--json", "capabilities"]));
    assert_eq!(discovery["wechat_export"]["command"], "wechat-export");
    assert_eq!(discovery["wechat_export"]["output"], "json");
    assert!(include_str!("../../../docs/capabilities.md").contains("`wechat-export`"));
    assert!(run(&root, &["wechat-export", "--help"]).status.success());

    let output = run(&root, &["wechat-export", "test.zip"]);
    assert!(output.status.success(), "{output:?}");
    let value = json(&output);
    assert_eq!(value["status"], "success");
    assert_eq!(value["fidelity"], "lossy_partial_content");
    assert_eq!(
        value["losses"][0]["code"],
        "wechat_transcript_unparsed_preamble"
    );
    assert_eq!(
        value["input"]["sha256"],
        fileforge_core::sha256_bytes(&bytes)
    );
    assert_eq!(
        value["wechat_export"]["transcripts"][0]["messages"][0]["text"],
        "Sample"
    );
    let generic = run(&root, &["--json", "document", "test.zip"]);
    assert_eq!(generic.status.code(), Some(3), "{generic:?}");
    assert!(json(&generic).get("wechat_export").is_none());
    assert_eq!(std::fs::read(root.join("test.zip")).unwrap(), bytes);
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
}

#[test]
fn serialized_report_overflow_never_returns_a_transcript_prefix() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    let mut payload = b"Writer 2026-11-20 10:34\n".to_vec();
    // JSON escaping expands each byte sixfold. Raw and decoded input stay in budget.
    payload.resize(3 * 1024 * 1024, 0x01);
    std::fs::write(root.join("test.zip"), archive(&payload)).unwrap();
    let output = run(&root, &["wechat-export", "test.zip"]);
    assert_eq!(output.status.code(), Some(4), "{output:?}");
    assert!(output.stdout.len() < 1024);
    let value = json(&output);
    assert_eq!(value["diagnostics"][0]["code"], "security_rejected");
    assert!(value["diagnostics"][0]["message"]
        .as_str()
        .unwrap()
        .contains("JSON"));
    assert!(value.get("wechat_export").is_none());
}
