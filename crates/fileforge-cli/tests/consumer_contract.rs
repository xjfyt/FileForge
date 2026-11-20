#![cfg(any(target_os = "linux", target_os = "macos", windows))]

use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Deserialize)]
struct Vectors {
    vectors_version: String,
    report_schema_version: String,
    fixtures: BTreeMap<String, String>,
    cases: Vec<CliCase>,
    publication: Publication,
}

#[derive(Deserialize)]
struct CliCase {
    args: Vec<String>,
    #[serde(flatten)]
    expected: Expected,
}

#[derive(Deserialize)]
struct Expected {
    id: String,
    exit: i32,
    expect: BTreeMap<String, Value>,
    #[serde(default)]
    absent: Vec<String>,
    #[serde(default)]
    stdout_excludes: Vec<String>,
}

#[derive(Deserialize)]
struct Publication {
    args: Vec<String>,
    destination: String,
    synced: Expected,
    unconfirmed: Expected,
    collision: Expected,
}

fn contract_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts/cli-consumer-v1")
}

fn fixture_root(path: &Path) -> PathBuf {
    // macOS aliases /var and /tmp to /private paths. Windows rejects verbatim paths.
    if cfg!(target_os = "macos") {
        fs::canonicalize(path).unwrap()
    } else {
        path.to_path_buf()
    }
}

fn load_vectors(input_root: &Path) -> Vectors {
    let contract = contract_root();
    let vectors: Vectors =
        serde_json::from_slice(&fs::read(contract.join("vectors.json")).unwrap()).unwrap();
    assert_eq!(vectors.vectors_version, "1.0");
    assert_eq!(
        vectors.report_schema_version,
        fileforge_core::SCHEMA_VERSION
    );
    for (name, sha) in &vectors.fixtures {
        let bytes = fs::read(contract.join("fixtures").join(name)).unwrap();
        assert_eq!(&fileforge_core::sha256_bytes(&bytes), sha, "{name}");
        fs::write(input_root.join(name), bytes).unwrap();
    }
    vectors
}

fn cli(input_root: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_fileforge"));
    command
        .current_dir(input_root)
        .arg("--root")
        .arg(input_root)
        .arg("--json");
    command
}

fn assert_report(command: &mut Command, expected: &Expected, report_version: &str) -> Value {
    let output = command.output().expect("launch FileForge CLI");
    let stdout = std::str::from_utf8(&output.stdout).expect("stdout is UTF-8");
    assert_eq!(
        output.status.code(),
        Some(expected.exit),
        "{}: {stdout}",
        expected.id
    );
    assert!(
        output.stderr.is_empty(),
        "{}: unexpected stderr: {}",
        expected.id,
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_str(stdout).expect("stdout is one complete JSON value");
    assert_eq!(report["schema_version"], report_version, "{}", expected.id);
    // Capability discovery has a schema version but no process exit field.
    if report.get("status").is_some() {
        assert_eq!(report["exit_code"], expected.exit, "{}", expected.id);
    }
    for (pointer, value) in &expected.expect {
        assert_eq!(
            report.pointer(pointer),
            Some(value),
            "{}: {pointer}",
            expected.id
        );
    }
    for pointer in &expected.absent {
        assert!(
            report.pointer(pointer).is_none(),
            "{}: unexpected {pointer}",
            expected.id
        );
    }
    for marker in &expected.stdout_excludes {
        assert!(
            !stdout.contains(marker),
            "{}: unexpectedly returned {marker}",
            expected.id
        );
    }
    report
}

#[test]
fn shared_read_vectors_match_cli_without_publishing_files() {
    let input = tempfile::tempdir().unwrap();
    let input_root = fixture_root(input.path());
    let vectors = load_vectors(&input_root);
    for case in &vectors.cases {
        assert_report(
            cli(&input_root).args(&case.args),
            &case.expected,
            &vectors.report_schema_version,
        );
        assert_eq!(
            fs::read_dir(&input_root).unwrap().count(),
            vectors.fixtures.len(),
            "{}",
            case.expected.id
        );
        for (name, sha) in &vectors.fixtures {
            let bytes = fs::read(input_root.join(name)).unwrap();
            assert_eq!(
                &fileforge_core::sha256_bytes(&bytes),
                sha,
                "{}: {name}",
                case.expected.id
            );
        }
    }
}

#[test]
fn shared_publication_vectors_match_native_receipt_and_no_overwrite() {
    let input = tempfile::tempdir().unwrap();
    let output = tempfile::tempdir().unwrap();
    let input_root = fixture_root(input.path());
    let output_root = fixture_root(output.path());
    let vectors = load_vectors(&input_root);
    let publication = vectors.publication;
    let run = || {
        let mut command = cli(&input_root);
        command
            .args(&publication.args)
            .arg("--output-root")
            .arg(&output_root)
            .arg("--output")
            .arg(&publication.destination);
        command
    };
    #[cfg(target_os = "linux")]
    if !linux_publication_available(&output_root) {
        return;
    }
    let expected = if cfg!(target_os = "linux") {
        &publication.synced
    } else {
        &publication.unconfirmed
    };
    let report = assert_report(&mut run(), expected, &vectors.report_schema_version);
    let path = output_root.join(&publication.destination);
    let bytes = fs::read(&path).unwrap();
    assert_eq!(
        report["publication"]["sha256"],
        fileforge_core::sha256_bytes(&bytes)
    );
    assert_eq!(report["publication"]["bytes_published"], bytes.len());
    assert_eq!(report["outputs"], serde_json::json!([path]));
    assert!(report.pointer("/conversion/content").is_none());
    assert!(std::str::from_utf8(&bytes)
        .unwrap()
        .contains("Synthetic FileForge fixture."));

    assert_report(
        &mut run(),
        &publication.collision,
        &vectors.report_schema_version,
    );
    assert_eq!(fs::read(path).unwrap(), bytes);
    assert_eq!(fs::read_dir(&output_root).unwrap().count(), 1);
}

#[cfg(target_os = "linux")]
fn linux_publication_available(root: &Path) -> bool {
    use fileforge_core::output::{OutputRoot, PublishError};
    use std::io::ErrorKind;

    let probe = Path::new("publication-probe");
    let result = OutputRoot::open(root)
        .map_err(PublishError::NotPublished)
        .and_then(|output| output.publish(probe, |_| Ok(())));
    match result {
        Ok(()) => {
            fs::remove_file(root.join(probe)).unwrap();
            true
        }
        Err(PublishError::NotPublished(error))
            if matches!(
                error.kind(),
                ErrorKind::Unsupported | ErrorKind::PermissionDenied | ErrorKind::NotFound
            ) =>
        {
            assert_ne!(
                std::env::var("FILEFORGE_REQUIRE_ATOMIC_OUTPUT").as_deref(),
                Ok("1"),
                "publication required on this Linux test filesystem: {error}"
            );
            eprintln!("SKIP shared publication vectors on this Linux test filesystem: {error}");
            false
        }
        Err(error) => panic!("unexpected publication probe failure: {error}"),
    }
}
