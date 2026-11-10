//! Test-only publication assertions. Never treat arbitrary exit 1 as success.
#![allow(dead_code)]
use serde_json::{json, Value};
use std::{path::Path, process::Output};

/// Production publication deliberately rejects symlink parents. macOS's
/// default /var TMPDIR is an alias for /private/var, so fixtures use its
/// physical spelling rather than weakening the output policy.
pub fn tempdir() -> tempfile::TempDir {
    tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap()
}

fn check_receipt(code: Option<i32>, value: &Value, synced: bool) -> Result<(), &'static str> {
    let expected_code = if synced { 0 } else { 1 };
    let state = if synced {
        "published"
    } else {
        "published_not_durable"
    };
    let publication = &value["publication"];
    if code != Some(expected_code)
        || value["exit_code"] != expected_code
        || value["status"] != if synced { "success" } else { "failed" }
        || publication["state"] != state
        || publication["published"] != true
        || publication["file_sync_completed"] != true
        || publication["directory_sync_completed"] != synced
        || publication["overwrite"] != false
        || publication["durability"]
            != if synced {
                "sync_completed_not_a_persistence_guarantee"
            } else {
                "unconfirmed"
            }
    {
        return Err("wrong publication outcome");
    }
    let diagnostics = value["diagnostics"]
        .as_array()
        .ok_or("missing diagnostics")?;
    if (synced && !diagnostics.is_empty())
        || (!synced
            && (diagnostics.len() != 1 || diagnostics[0]["code"] != "output_published_not_durable"))
    {
        return Err("wrong publication diagnostic");
    }
    let destination = publication["requested_destination"]
        .as_str()
        .ok_or("missing destination")?;
    if value["outputs"] != json!([destination]) {
        return Err("wrong output receipt");
    }
    let bytes = std::fs::read(destination).map_err(|_| "published file is missing")?;
    if bytes.is_empty()
        || publication["bytes_published"].as_u64() != Some(bytes.len() as u64)
        || publication["sha256"] != fileforge_core::sha256_bytes(&bytes)
        || value["conversion"]["image"]["output_bytes"].as_u64() != Some(bytes.len() as u64)
        || value["conversion"]["image"]["output_sha256"] != fileforge_core::sha256_bytes(&bytes)
    {
        return Err("published bytes do not match receipt");
    }
    Ok(())
}

pub fn assert_json(output: &Output) {
    let value: Value = serde_json::from_slice(&output.stdout).expect("JSON publication receipt");
    let backend = if cfg!(target_os = "linux") {
        "linux_atomic_no_replace"
    } else if cfg!(target_os = "macos") {
        "macos_apfs_atomic_no_replace"
    } else {
        "windows_ntfs_atomic_no_replace"
    };
    assert_eq!(value["publication"]["backend"], backend);
    assert_eq!(
        check_receipt(output.status.code(), &value, cfg!(target_os = "linux")),
        Ok(()),
        "{output:?}"
    );
}

pub fn assert_human(output: &Output, destination: &Path) {
    let synced = cfg!(target_os = "linux");
    assert_eq!(
        output.status.code(),
        Some(if synced { 0 } else { 1 }),
        "{output:?}"
    );
    let text = std::str::from_utf8(&output.stdout).unwrap();
    let bytes = std::fs::read(destination).expect("published image must exist");
    assert!(!bytes.is_empty());
    let state = if synced {
        "published"
    } else {
        "published_not_durable"
    };
    assert!(
        text.starts_with(&format!(
            "Output: {state}. Bytes published: {}.",
            bytes.len()
        )),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "Output SHA-256: {}",
            fileforge_core::sha256_bytes(&bytes)
        )),
        "{text}"
    );
    assert_eq!(
        text.contains("output_published_not_durable:"),
        !synced,
        "{text}"
    );
    assert!(!text.contains("output_publication_unknown:"));
}

/// Reject both durable and durability-unconfirmed publication in negative cases.
pub fn assert_rejected(output: &Output) {
    assert!(!output.status.success(), "{output:?}");
    if let Ok(value) = serde_json::from_slice::<Value>(&output.stdout) {
        assert_eq!(value["outputs"], json!([]), "{value}");
        if let Some(publication) = value.get("publication") {
            assert_eq!(publication["state"], "not_published");
            assert_eq!(publication["published"], false);
            assert_eq!(publication["bytes_published"], 0);
        }
    } else {
        // Clap may reject before a JSON report; a human publication receipt
        // must explicitly say not_published, never published_not_durable.
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(!text.starts_with("Output: published"), "{text}");
        assert!(!text.starts_with("Output: publication_unknown"), "{text}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receipt_contract_accepts_both_platform_states_but_requires_real_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ordinary.png");
        let bytes = include_bytes!("../fixtures/png/rgba-2x3.png");
        std::fs::write(&path, bytes).unwrap();
        for synced in [true, false] {
            let code = if synced { 0 } else { 1 };
            let value = json!({
                "status": if synced { "success" } else { "failed" }, "exit_code":code,
                "outputs":[path], "diagnostics":if synced {json!([])} else {json!([{"code":"output_published_not_durable"}])},
                "conversion":{"image":{"output_bytes":bytes.len(),"output_sha256":fileforge_core::sha256_bytes(bytes)}},
                "publication":{"state":if synced {"published"} else {"published_not_durable"},"published":true,
                    "file_sync_completed":true,"directory_sync_completed":synced,"overwrite":false,
                    "durability":if synced {"sync_completed_not_a_persistence_guarantee"} else {"unconfirmed"},
                    "requested_destination":path,"bytes_published":bytes.len(),"sha256":fileforge_core::sha256_bytes(bytes)}
            });
            assert_eq!(check_receipt(Some(code), &value, synced), Ok(()));
            assert!(check_receipt(Some(code), &value, !synced).is_err());
            for (field, replacement) in [
                ("state", json!("not_published")),
                ("state", json!("publication_unknown")),
                ("published", json!(false)),
                ("directory_sync_completed", json!(!synced)),
                ("bytes_published", json!(0)),
                ("sha256", json!("incorrect")),
            ] {
                let mut wrong = value.clone();
                wrong["publication"][field] = replacement;
                assert!(
                    check_receipt(Some(code), &wrong, synced).is_err(),
                    "{field}"
                );
            }
            let mut wrong = value.clone();
            wrong["diagnostics"] = json!([{"code":"output_io_error"}]);
            assert!(check_receipt(Some(code), &wrong, synced).is_err());
            std::fs::write(&path, b"different bytes").unwrap();
            assert!(check_receipt(Some(code), &value, synced).is_err());
            std::fs::remove_file(&path).unwrap();
            assert!(check_receipt(Some(code), &value, synced).is_err());
            std::fs::write(&path, bytes).unwrap();
        }
    }
}
