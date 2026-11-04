#![cfg(any(unix, windows))]
use serde_json::Value;
use std::path::Path;
use std::process::{Command, Output};
fn run(input_root: &Path, output_root: &Path, name: &std::ffi::OsStr, extra: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .arg("--root")
        .arg(input_root)
        .args([
            "--json", "convert", "input", "--format", "csv", "--to", "html",
        ])
        .arg("--output-root")
        .arg(output_root)
        .arg("--output")
        .arg(name)
        .args(extra)
        .output()
        .unwrap()
}
fn value(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap()
}
#[cfg(target_os = "linux")]
fn supported(dir: &Path) -> bool {
    match fileforge_core::output::OutputRoot::open(dir).and_then(|root| {
        root.publish(Path::new("probe"), |_| Ok(()))
            .map_err(|e| match e {
                fileforge_core::output::PublishError::NotPublished(e) => e,
                other => panic!("unexpected probe publication: {other}"),
            })
    }) {
        Ok(()) => {
            std::fs::remove_file(dir.join("probe")).unwrap();
            true
        }
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::Unsupported
                    | std::io::ErrorKind::PermissionDenied
                    | std::io::ErrorKind::NotFound
            ) =>
        {
            assert_ne!(
                std::env::var("FILEFORGE_REQUIRE_ATOMIC_OUTPUT").as_deref(),
                Ok("1"),
                "native CLI publication required: {e}"
            );
            eprintln!("SKIP native CLI publication assertions: {e}");
            false
        }
        Err(e) => panic!("unexpected output probe error: {e}"),
    }
}
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
#[test]
fn output_file_contains_artifact_and_report_contains_only_metadata() {
    let input = tempfile::tempdir().unwrap();
    let output = tempfile::tempdir().unwrap();
    // Resolve trusted fixture aliases such as macOS /var -> /private/var.
    // Do not turn Windows fixture roots into unsupported verbatim paths.
    #[cfg(target_os = "macos")]
    let (input_root, output_root) = (
        std::fs::canonicalize(input.path()).unwrap(),
        std::fs::canonicalize(output.path()).unwrap(),
    );
    #[cfg(not(target_os = "macos"))]
    let (input_root, output_root) = (input.path().to_path_buf(), output.path().to_path_buf());
    #[cfg(target_os = "linux")]
    if !supported(&output_root) {
        return;
    }
    std::fs::write(input_root.join("input"), "PRIVATE_CELL,<script>\n001,雪").unwrap();
    let result = run(&input_root, &output_root, "table.html".as_ref(), &[]);
    assert_eq!(
        result.status.code(),
        Some(if cfg!(any(windows, target_os = "macos")) {
            1
        } else {
            0
        }),
        "{}",
        String::from_utf8_lossy(&result.stdout)
    );
    assert!(result.stderr.is_empty());
    let report = value(&result);
    assert_eq!(
        report["publication"]["state"],
        if cfg!(any(windows, target_os = "macos")) {
            "published_not_durable"
        } else {
            "published"
        }
    );
    assert_eq!(
        report["publication"]["backend"],
        if cfg!(windows) {
            "windows_ntfs_atomic_no_replace"
        } else if cfg!(target_os = "macos") {
            "macos_apfs_atomic_no_replace"
        } else {
            "linux_atomic_no_replace"
        }
    );
    assert_eq!(report["publication"]["file_sync_completed"], true);
    if cfg!(any(windows, target_os = "macos")) {
        assert_eq!(report["publication"]["durability"], "unconfirmed");
        assert!(report["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == "output_published_not_durable"));
    }
    assert_eq!(report["publication"]["published"], true);
    assert_eq!(
        report["publication"]["directory_sync_completed"],
        !cfg!(any(windows, target_os = "macos"))
    );
    assert_eq!(
        report["outputs"][0],
        output_root.join("table.html").to_str().unwrap()
    );
    assert!(report.get("html").is_none());
    assert!(report["conversion"].get("content").is_none());
    assert!(!String::from_utf8_lossy(&result.stdout).contains("PRIVATE_CELL"));
    let bytes = std::fs::read(output_root.join("table.html")).unwrap();
    assert_eq!(report["publication"]["bytes_published"], bytes.len());
    assert_eq!(
        report["publication"]["sha256"],
        fileforge_core::sha256_bytes(&bytes)
    );
    assert!(String::from_utf8(bytes)
        .unwrap()
        .contains("PRIVATE_CELL</td><td>&lt;script&gt;"));
    assert_eq!(std::fs::read_dir(&output_root).unwrap().count(), 1);
    let result = Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .arg("--root")
        .arg(&input_root)
        .args(["convert", "input", "--format", "csv", "--to", "html"])
        .arg("--output-root")
        .arg(&output_root)
        .args(["--output", "text.html"])
        .output()
        .unwrap();
    assert_eq!(
        result.status.code(),
        Some(if cfg!(any(windows, target_os = "macos")) {
            1
        } else {
            0
        })
    );
    assert!(String::from_utf8_lossy(&result.stdout).contains("published"));
    let text_artifact = std::fs::read(output_root.join("text.html")).unwrap();
    assert_eq!(
        std::fs::read(output_root.join("table.html")).unwrap(),
        text_artifact
    );
    assert!(String::from_utf8_lossy(&result.stdout)
        .contains(&fileforge_core::sha256_bytes(&text_artifact)));
    assert_eq!(std::fs::read_dir(&output_root).unwrap().count(), 2);
    assert!(!String::from_utf8_lossy(&result.stdout).contains("PRIVATE_CELL"));
}
#[cfg(target_os = "linux")]
#[test]
fn collisions_including_input_and_symlinks_never_replace_anything() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    if !supported(dir.path()) {
        return;
    }
    std::fs::write(dir.path().join("input"), "a,b").unwrap();
    std::fs::write(dir.path().join("existing"), "old").unwrap();
    std::fs::hard_link(dir.path().join("input"), dir.path().join("hardlink")).unwrap();
    symlink("absent", dir.path().join("link")).unwrap();
    std::fs::create_dir(dir.path().join("directory")).unwrap();
    for name in ["input", "existing", "hardlink", "link", "directory"] {
        let result = run(dir.path(), dir.path(), name.as_ref(), &[]);
        assert_eq!(result.status.code(), Some(1));
        let report = value(&result);
        assert_eq!(report["publication"]["state"], "not_published");
        assert!(report["publication"].get("sha256").is_none());
        assert_eq!(report["outputs"], serde_json::json!([]));
        assert_eq!(
            report["diagnostics"].as_array().unwrap().last().unwrap()["code"],
            "output_exists"
        );
    }
    assert_eq!(std::fs::read(dir.path().join("input")).unwrap(), b"a,b");
    assert_eq!(std::fs::read(dir.path().join("existing")).unwrap(), b"old");
    assert!(!dir.path().join("absent").exists());
    symlink(dir.path(), dir.path().join("root_link")).unwrap();
    let result = run(
        dir.path(),
        &dir.path().join("root_link"),
        "new".as_ref(),
        &[],
    );
    assert!(!result.status.success());
    assert_eq!(value(&result)["publication"]["published"], false);
    assert!(!dir.path().join("new").exists());
}
#[test]
fn malformed_conversion_has_no_output_on_any_platform() {
    let input = tempfile::tempdir().unwrap();
    let output = tempfile::tempdir().unwrap();
    std::fs::write(input.path().join("input"), "ok\n\"unfinished").unwrap();
    let result = run(input.path(), output.path(), "bad.html".as_ref(), &[]);
    assert_eq!(result.status.code(), Some(2));
    assert_eq!(value(&result)["publication"]["published"], false);
    assert_eq!(std::fs::read_dir(output.path()).unwrap().count(), 0);
}
#[cfg(target_os = "linux")]
#[test]
fn invalid_leaves_fail_and_native_non_unicode_leaf_is_lossless() {
    use std::os::unix::ffi::OsStrExt;
    let dir = tempfile::tempdir().unwrap();
    if !supported(dir.path()) {
        return;
    }
    std::fs::write(dir.path().join("input"), "a").unwrap();
    for name in ["../escape", "sub/out", "/absolute", ".", "..", "a\\b"] {
        let result = run(dir.path(), dir.path(), name.as_ref(), &[]);
        assert_eq!(result.status.code(), Some(2));
        assert_eq!(value(&result)["publication"]["published"], false);
    }
    let name = std::ffi::OsStr::from_bytes(b"output-\xff.html");
    let result = run(dir.path(), dir.path(), name, &[]);
    assert!(result.status.success());
    assert_eq!(value(&result)["outputs"][0]["encoding"], "unix_bytes_hex");
    assert!(dir.path().join(name).is_file());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
}
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
#[test]
fn unsupported_platform_never_creates_output() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("input"), "a,b").unwrap();
    let result = run(dir.path(), dir.path(), "out.html".as_ref(), &[]);
    assert_eq!(result.status.code(), Some(3));
    assert_eq!(value(&result)["publication"]["published"], false);
    assert_eq!(value(&result)["outputs"], serde_json::json!([]));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}
#[test]
fn output_options_are_paired_and_not_available_for_extract() {
    let dir = tempfile::tempdir().unwrap();
    for options in [vec!["--output", "out"], vec!["--output-root", "."]] {
        let result = Command::new(env!("CARGO_BIN_EXE_fileforge"))
            .arg("--root")
            .arg(dir.path())
            .args([
                "--json", "convert", "missing", "--format", "csv", "--to", "html",
            ])
            .args(options)
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(2));
    }
    let invalid_route = Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .arg("--root")
        .arg(dir.path())
        .args([
            "--json", "convert", "missing", "--format", "csv", "--to", "csv",
        ])
        .args(["--sheet", "not-an-xlsx-source"])
        .arg("--output-root")
        .arg(dir.path())
        .args(["--output", "out"])
        .output()
        .unwrap();
    assert_eq!(invalid_route.status.code(), Some(2));
    assert_eq!(
        value(&invalid_route)["diagnostics"][0]["message"],
        "--sheet, --sheet-index and --range require --format xlsx"
    );
    let result = Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .args([
            "--json",
            "extract",
            "missing",
            "--format",
            "csv",
            "--output-root",
            ".",
            "--output",
            "out",
        ])
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(2));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[cfg(target_os = "linux")]
#[test]
fn report_delivery_failure_does_not_hide_successful_publication() {
    use std::process::Stdio;
    let dir = tempfile::tempdir().unwrap();
    if !supported(dir.path()) {
        return;
    }
    std::fs::write(dir.path().join("input"), "PRIVATE_CELL").unwrap();
    let full = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .arg("--root")
        .arg(dir.path())
        .args([
            "--json", "convert", "input", "--format", "csv", "--to", "html",
        ])
        .arg("--output-root")
        .arg(dir.path())
        .args(["--output", "out.html"])
        .stdout(Stdio::from(full))
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1));
    let error = String::from_utf8(result.stderr).unwrap();
    assert!(error.contains("Output was published"));
    assert!(error.contains("Do not blindly retry"));
    assert!(!error.contains("PRIVATE_CELL"));
    let artifact = std::fs::read_to_string(dir.path().join("out.html")).unwrap();
    assert!(artifact.contains("PRIVATE_CELL"));
    assert!(artifact.ends_with("</html>\n"));
}

#[test]
fn expanded_content_budget_prevents_file_publication() {
    let input = tempfile::tempdir().unwrap();
    let output = tempfile::tempdir().unwrap();
    std::fs::write(
        input.path().join("input"),
        format!("{}\n", "&".repeat(60_000)).repeat(60),
    )
    .unwrap();
    let result = run(input.path(), output.path(), "out.html".as_ref(), &[]);
    assert_eq!(result.status.code(), Some(4));
    assert_eq!(value(&result)["publication"]["published"], false);
    assert_eq!(std::fs::read_dir(output.path()).unwrap().count(), 0);
}
#[test]
fn capabilities_distinguish_implementation_from_runtime_support() {
    let result = Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .args(["--json", "capabilities"])
        .output()
        .unwrap();
    assert!(result.status.success());
    let report = value(&result);
    assert_eq!(report["file_publication"]["experimental"], true);
    assert_eq!(
        report["file_publication"]["current_platform_implemented"],
        cfg!(any(target_os = "linux", target_os = "macos", windows))
    );
    assert_eq!(
        report["file_publication"]["implemented_platforms"],
        serde_json::json!(["linux", "windows", "macos"])
    );
    assert_eq!(
        report["file_publication"]["filesystem_allowlist"]["windows"],
        serde_json::json!(["local_ntfs"])
    );
    assert_eq!(
        report["file_publication"]["durability"]["windows"],
        "file_sync_then_published_not_durable_directory_sync_unconfirmed"
    );
    assert_eq!(
        report["file_publication"]["windows_successful_publication_exit_code"],
        1
    );
    assert_eq!(
        report["file_publication"]["network_filesystems"],
        "rejected"
    );
    assert_eq!(report["file_publication"]["persistence_guaranteed"], false);
    for conversion in report["conversions"].as_array().unwrap() {
        assert_eq!(
            conversion[if conversion["destination"] == "file_only" {
                "required_file_destination"
            } else {
                "optional_file_destination"
            }],
            "experimental_linux_windows_ntfs_or_macos_apfs_atomic_no_replace"
        );
    }
    assert_eq!(report["file_publication"]["overwrite"], false);
    assert_eq!(
        report["file_publication"]["runtime_support"],
        "not_probed_requires_supported_kernel_filesystem_and_permissions"
    );
}

#[cfg(windows)]
#[test]
fn windows_cli_collisions_and_invalid_names_preserve_destinations() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("input"), "a,b").unwrap();
    std::fs::write(dir.path().join("existing"), "old").unwrap();
    std::fs::hard_link(dir.path().join("input"), dir.path().join("hardlink")).unwrap();
    std::fs::create_dir(dir.path().join("directory")).unwrap();
    for name in ["input", "existing", "hardlink", "directory"] {
        let result = run(dir.path(), dir.path(), name.as_ref(), &[]);
        assert_eq!(
            result.status.code(),
            Some(1),
            "{}",
            String::from_utf8_lossy(&result.stdout)
        );
        let report = value(&result);
        assert_eq!(report["publication"]["state"], "not_published");
        assert!(report["publication"].get("sha256").is_none());
        // NTFS can report access denied for a directory collision rather than
        // name collision. Both must remain definite non-publication failures.
        let code = report["diagnostics"].as_array().unwrap().last().unwrap()["code"]
            .as_str()
            .unwrap();
        if name == "directory" {
            assert!(["output_exists", "output_io_error"].contains(&code));
        } else {
            assert_eq!(code, "output_exists");
        }
        assert_eq!(report["outputs"], serde_json::json!([]));
    }
    for name in [
        "../escape",
        "sub/out",
        "sub\\out",
        "out:stream",
        "CON",
        "trailing.",
        "trailing ",
    ] {
        let result = run(dir.path(), dir.path(), name.as_ref(), &[]);
        assert_eq!(
            result.status.code(),
            Some(2),
            "{name}: {}",
            String::from_utf8_lossy(&result.stdout)
        );
        assert_eq!(value(&result)["publication"]["published"], false);
        assert!(value(&result)["publication"].get("sha256").is_none());
    }
    assert_eq!(std::fs::read(dir.path().join("input")).unwrap(), b"a,b");
    assert_eq!(std::fs::read(dir.path().join("existing")).unwrap(), b"old");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 4);
}

#[test]
fn publication_help_discloses_experimental_windows_scope() {
    let capabilities = Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .arg("capabilities")
        .output()
        .unwrap();
    assert!(capabilities.status.success());
    let text = String::from_utf8(capabilities.stdout).unwrap();
    assert!(text.contains("Windows local NTFS"));
    assert!(text.contains("published_not_durable and exit 1"));
    assert!(text.contains("directory durability is unconfirmed"));
    assert!(text.contains("Network filesystems and other platforms fail closed"));
    assert!(!text.contains("Linux-only"));
    let help = Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .args(["convert", "--help"])
        .output()
        .unwrap();
    assert!(help.status.success());
    assert!(String::from_utf8(help.stdout)
        .unwrap()
        .contains("Windows local NTFS"));
}

#[cfg(target_os = "macos")]
#[test]
fn macos_cli_rejects_untrusted_roots_and_collisions_without_publication() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let temp = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(temp.path()).unwrap();
    std::fs::write(root.join("input"), "a,b").unwrap();
    std::fs::write(root.join("existing"), "old").unwrap();
    std::fs::create_dir(root.join("directory")).unwrap();
    symlink("missing", root.join("link")).unwrap();
    for name in ["input", "existing", "directory", "link"] {
        let out = run(&root, &root, name.as_ref(), &[]);
        assert_eq!(
            out.status.code(),
            Some(1),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
        let report = value(&out);
        assert_eq!(report["publication"]["published"], false);
        assert_eq!(report["publication"]["state"], "not_published");
        assert!(report["publication"].get("sha256").is_none());
        assert_eq!(report["outputs"], serde_json::json!([]));
    }
    symlink(&root, root.join("root-link")).unwrap();
    let out = run(&root, &root.join("root-link"), "new".as_ref(), &[]);
    assert!(!out.status.success());
    assert_eq!(value(&out)["publication"]["published"], false);
    assert!(!root.join("new").exists());
    // Granting group write makes the named-staging trust precondition fail.
    // This is a fixture-only permission change, not a product workaround.
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o770)).unwrap();
    let out = run(&root, &root, "new".as_ref(), &[]);
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(!out.status.success());
    assert_eq!(value(&out)["publication"]["published"], false);
    assert!(!root.join("new").exists());
    assert_eq!(std::fs::read(root.join("input")).unwrap(), b"a,b");
    assert_eq!(std::fs::read(root.join("existing")).unwrap(), b"old");
    assert!(!root.join("missing").exists());
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 5);
}

#[test]
fn macos_publication_capability_discloses_root_and_durability_limits() {
    let out = Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .args(["--json", "capabilities"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let report = value(&out);
    let publication = &report["file_publication"];
    assert_eq!(
        publication["filesystem_allowlist"]["macos"],
        serde_json::json!(["local_apfs_ownership_enforced"])
    );
    assert_eq!(publication["macos_successful_publication_exit_code"], 1);
    assert_eq!(
        publication["durability"]["macos"],
        "file_sync_then_published_not_durable_directory_crash_durability_unconfirmed"
    );
    let requirements = &publication["macos_root_requirements"];
    assert_eq!(requirements["effective_user_owned"], true);
    for field in [
        "group_other_writable",
        "extended_acl_entries",
        "symlink_components",
        "mount_ignores_ownership",
    ] {
        assert_eq!(requirements[field], false);
    }
    assert_eq!(
        requirements["same_uid_privileged_actors_and_permission_changes"],
        "outside_threat_model"
    );
    let out = Command::new(env!("CARGO_BIN_EXE_fileforge"))
        .arg("capabilities")
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    for phrase in [
        "macOS local APFS",
        "effective-user-owned root",
        "no group/other write permission",
        "no extended ACL entries",
        "mount that enforces ownership",
        "outside its threat model",
        "cleanup is best effort with no crash janitor",
    ] {
        assert!(text.contains(phrase), "{phrase}");
    }
}
