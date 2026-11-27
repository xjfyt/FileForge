//! Discover the external engines that the CLI can use, without opening input files.
use clap::Args;
use fileforge_core::{Error, SCHEMA_VERSION};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    env,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

const MAX_VERSION_BYTES: u64 = 8192;
const MAX_PATH_ENTRIES: usize = 256;
const DEFAULT_TIMEOUT: u64 = 10;
const MAX_TIMEOUT: u64 = 60;

#[derive(Args)]
pub(super) struct PreflightArgs {
    /// Filter routes by a source format identifier, such as pptx.
    #[arg(long, value_parser = format_identifier)]
    from: Option<String>,
    /// Filter routes by a target format identifier, such as pdf.
    #[arg(long, value_parser = format_identifier)]
    to: Option<String>,
    /// Run discovered executables for version information. Use only with trusted paths and PATH.
    #[arg(long)]
    probe_versions: bool,
    /// Shared deadline for the opt-in version subprocesses.
    #[arg(long, default_value_t = DEFAULT_TIMEOUT, value_parser = clap::value_parser!(u64).range(1..=MAX_TIMEOUT))]
    timeout_secs: u64,
    /// Absolute path to wordcraft-cli.
    #[arg(long)]
    wordcraft_exe: Option<PathBuf>,
    /// Absolute path to deckcraft-cli.
    #[arg(long)]
    deckcraft_exe: Option<PathBuf>,
    /// Absolute path to soffice (soffice.com on Windows).
    #[arg(long)]
    soffice_exe: Option<PathBuf>,
    /// Absolute path to pandoc.
    #[arg(long)]
    pandoc_exe: Option<PathBuf>,
    /// Absolute path to an independently installed Linux x2t executable.
    #[arg(long)]
    x2t_exe: Option<PathBuf>,
    /// Absolute directory containing pdfinfo and, for page images, pdftoppm.
    #[arg(long)]
    poppler_bin: Option<PathBuf>,
    /// Absolute path to qpdf for the PDF page subset route.
    #[arg(long)]
    qpdf_exe: Option<PathBuf>,
}

fn format_identifier(value: &str) -> Result<String, String> {
    if value.is_empty() || value.len() > 16 || !value.bytes().all(|c| c.is_ascii_alphanumeric()) {
        return Err("expected a format identifier such as pptx or pdf".into());
    }
    Ok(value.to_ascii_lowercase())
}

#[derive(Clone, Copy)]
struct Tool {
    name: &'static str,
    executable: &'static str,
    version_prefix: &'static str,
    version_flag: &'static str,
}

const WORDCRAFT: Tool = Tool {
    name: "wordcraft",
    executable: "wordcraft-cli",
    version_prefix: "wordcraft-cli",
    version_flag: "--version",
};
const DECKCRAFT: Tool = Tool {
    name: "deckcraft",
    executable: "deckcraft-cli",
    version_prefix: "deckcraft-cli",
    version_flag: "--version",
};
const LIBREOFFICE: Tool = Tool {
    name: "libreoffice",
    executable: "soffice",
    version_prefix: "libreoffice",
    version_flag: "--version",
};
const PANDOC: Tool = Tool {
    name: "pandoc",
    executable: "pandoc",
    version_prefix: "pandoc",
    version_flag: "--version",
};
const X2T: Tool = Tool {
    name: "onlyoffice",
    executable: "x2t",
    version_prefix: "",
    version_flag: "",
};
const PDFINFO: Tool = Tool {
    name: "pdfinfo",
    executable: "pdfinfo",
    version_prefix: "pdfinfo version",
    version_flag: "-v",
};
const PDFTOPPM: Tool = Tool {
    name: "pdftoppm",
    executable: "pdftoppm",
    version_prefix: "pdftoppm version",
    version_flag: "-v",
};
const QPDF: Tool = Tool {
    name: "qpdf",
    executable: "qpdf",
    version_prefix: "qpdf version",
    version_flag: "--version",
};

impl Tool {
    fn filename(self) -> String {
        let suffix = if cfg!(windows) && self.name == LIBREOFFICE.name {
            ".com"
        } else {
            env::consts::EXE_SUFFIX
        };
        format!("{}{suffix}", self.executable)
    }
}

struct Candidate {
    path: PathBuf,
    source: &'static str,
}

fn configured(path: Option<&Path>, variable: &str) -> Option<Candidate> {
    if let Some(path) = path {
        Some(Candidate {
            path: path.to_path_buf(),
            source: "explicit",
        })
    } else {
        env::var_os(variable).map(|path| Candidate {
            path: path.into(),
            source: "environment",
        })
    }
}

fn eligible(path: &Path) -> Result<(), &'static str> {
    if !path.is_absolute() || path.to_str().is_none() {
        return Err("invalid_path");
    }
    match super::render::executable(path, "engine") {
        Err(error) if error.exit_code == 3 => return Err("missing"),
        Err(_) => return Err("invalid_path"),
        Ok(_) => {}
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if std::fs::metadata(path)
            .map_err(|_| "missing")?
            .permissions()
            .mode()
            & 0o111
            == 0
        {
            return Err("not_executable");
        }
    }
    Ok(())
}

fn search_path(directories: &[PathBuf], tool: Tool) -> Option<Candidate> {
    let filename = tool.filename();
    directories
        .iter()
        .map(|dir| dir.join(&filename))
        .find(|path| eligible(path).is_ok())
        .map(|path| Candidate {
            path,
            source: "path",
        })
}

fn soffice_location() -> Option<Candidate> {
    let paths = if cfg!(windows) {
        ["ProgramFiles", "ProgramFiles(x86)"]
            .into_iter()
            .filter_map(env::var_os)
            .map(PathBuf::from)
            .map(|dir| dir.join("LibreOffice/program/soffice.com"))
            .collect()
    } else if cfg!(target_os = "macos") {
        vec![PathBuf::from(
            "/Applications/LibreOffice.app/Contents/MacOS/soffice",
        )]
    } else {
        Vec::new()
    };
    paths
        .into_iter()
        .find(|path| eligible(path).is_ok())
        .map(|path| Candidate {
            path,
            source: "platform_location",
        })
}

#[derive(Serialize)]
struct Engine {
    name: &'static str,
    path: Option<PathBuf>,
    source: Option<&'static str>,
    path_status: &'static str,
    version_status: &'static str,
    detected_version: Option<String>,
    package_version: Option<&'static str>,
    ready: bool,
}

fn version_from_output(tool: Tool, bytes: &[u8]) -> Option<String> {
    let output = std::str::from_utf8(bytes).ok()?;
    for line in output.lines().map(str::trim) {
        // Pandoc's Windows launcher may print pandoc.exe as its program name.
        let Some(prefix) = line.get(..tool.version_prefix.len()) else {
            continue;
        };
        if !prefix.eq_ignore_ascii_case(tool.version_prefix) {
            continue;
        }
        let tail = &line[prefix.len()..];
        let tail = if tool.name == PANDOC.name {
            tail.strip_prefix(".exe").unwrap_or(tail)
        } else {
            tail
        };
        if !tail.starts_with(' ') {
            continue;
        }
        let version = tail.split_ascii_whitespace().next()?;
        if version.len() <= 64
            && version.starts_with(|c: char| c.is_ascii_digit())
            && version.contains('.')
            && version
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-+_".contains(&c))
        {
            return Some(version.to_owned());
        }
    }
    None
}

fn probe_version(
    tool: Tool,
    path: &Path,
    scratch: &Path,
    deadline: Instant,
) -> Result<String, &'static str> {
    if Instant::now() >= deadline {
        return Err("deadline_exhausted");
    }
    let (reader, writer) = io::pipe().map_err(|_| "capture_failed")?;
    let stderr = writer.try_clone().map_err(|_| "capture_failed")?;
    let mut command = Command::new(path);
    if tool.name == LIBREOFFICE.name {
        super::render::setup_libreoffice(&mut command, scratch, false)
            .map_err(|_| "setup_failed")?;
    }
    command.arg(tool.version_flag);
    let (sender, receiver) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .spawn(move || {
            let mut bytes = Vec::new();
            let result = reader
                .take(MAX_VERSION_BYTES + 1)
                .read_to_end(&mut bytes)
                .map(|_| bytes);
            let _ = sender.send(result);
        })
        .map_err(|_| "capture_failed")?;
    let process = super::render::run_process_with_stdio(
        command,
        tool.name,
        scratch,
        deadline,
        Stdio::from(writer),
        Stdio::from(stderr),
    );
    let output = receiver.recv_timeout(deadline.saturating_duration_since(Instant::now()));
    if output.as_ref().is_ok_and(|result| {
        result
            .as_ref()
            .is_ok_and(|bytes| bytes.len() as u64 > MAX_VERSION_BYTES)
    }) {
        return Err("output_limit");
    }
    if let Err(error) = process {
        return Err(match error.code {
            "render_timeout" => "timed_out",
            "render_process_start_failed" => "start_failed",
            "render_process_cleanup_failed" => "cleanup_failed",
            _ => "process_failed",
        });
    }
    let bytes = output
        .map_err(|_| "capture_timed_out")?
        .map_err(|_| "capture_failed")?;
    version_from_output(tool, &bytes).ok_or("unrecognized_output")
}

fn check(
    tool: Tool,
    candidate: Option<Candidate>,
    scratch: Option<&Path>,
    deadline: Instant,
) -> Engine {
    let path_status = match candidate.as_ref() {
        Some(candidate) => eligible(&candidate.path).err().unwrap_or("found"),
        None => "missing",
    };
    let (version_status, detected_version) = match (scratch, candidate.as_ref()) {
        (None, _) => ("not_requested", None),
        (Some(_), Some(_)) if path_status == "found" && tool.name == X2T.name => {
            ("not_supported", None)
        }
        (Some(scratch), Some(candidate)) if path_status == "found" => {
            match probe_version(tool, &candidate.path, scratch, deadline) {
                Ok(version) => ("verified", Some(version)),
                Err(reason) => (reason, None),
            }
        }
        _ => ("not_run", None),
    };
    Engine {
        name: tool.name,
        source: candidate.as_ref().map(|entry| entry.source),
        // Invalid/non-Unicode paths cannot be passed back as command arguments.
        path: candidate
            .filter(|entry| entry.path.to_str().is_some())
            .map(|entry| entry.path),
        path_status,
        version_status,
        detected_version,
        package_version: None,
        ready: path_status == "found"
            && (scratch.is_none()
                || version_status == "verified"
                || version_status == "not_supported"),
    }
}

fn route_catalog(engines: &[Engine], from: Option<&str>, to: Option<&str>) -> Vec<Value> {
    let mut routes = Vec::new();
    let mut add = |command: &str,
                   backend: &str,
                   source: &str,
                   target: &str,
                   supported: bool,
                   page_selection: bool,
                   required: &[&str]| {
        if from.is_some_and(|format| format != source) || to.is_some_and(|format| format != target)
        {
            return;
        }
        let unready: Vec<_> = required
            .iter()
            .filter(|name| {
                !engines
                    .iter()
                    .any(|engine| engine.name == **name && engine.ready)
            })
            .collect();
        routes.push(json!({
            "command": command, "backend": backend, "from": source, "to": target,
            "supported": supported, "dependencies_ready": supported && unready.is_empty(),
            "required_engines": required, "unready_engines": unready, "page_selection": page_selection
        }));
    };
    let render = super::render::capabilities();
    let render_supported = render["available"].as_bool().unwrap_or(false);
    for backend in ["backends", "native_office"]
        .into_iter()
        .flat_map(|key| render[key].as_array().into_iter().flatten())
    {
        let name = backend["name"].as_str().unwrap_or_default();
        let native = backend["external_processes"] == false;
        let supported = if native {
            backend["available"] == true
        } else {
            render_supported
        };
        for source in backend["from"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            for target in backend["to"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                let mut required = Vec::new();
                if !native {
                    if name != "poppler" {
                        required.push(name);
                    }
                    required.push(PDFINFO.name);
                    if target != "pdf" {
                        required.push(PDFTOPPM.name);
                    }
                }
                add(
                    "render",
                    name,
                    source,
                    target,
                    supported,
                    target != "pdf",
                    &required,
                );
            }
        }
    }
    let reformat = super::reformat::capabilities();
    let reformat_supported = reformat["available"].as_bool().unwrap_or(false);
    for route in ["routes", "optional_routes"]
        .into_iter()
        .flat_map(|key| reformat[key].as_array().into_iter().flatten())
    {
        if let (Some(backend), Some(source), Some(target)) = (
            route["backend"].as_str(),
            route["from"].as_str(),
            route["to"].as_str(),
        ) {
            let required = [backend];
            add(
                "reformat",
                backend,
                source,
                target,
                route["available"].as_bool().unwrap_or(reformat_supported),
                false,
                if route["external_processes"] == false {
                    &[]
                } else {
                    &required
                },
            );
        }
    }
    let slice = super::pdf_slice::capabilities();
    if let (Some(backend), Some(source), Some(target), Some(validator)) = (
        slice["backend"].as_str(),
        slice["from"].as_str(),
        slice["to"].as_str(),
        slice["validator"].as_str(),
    ) {
        add(
            "pdf-slice",
            backend,
            source,
            target,
            slice["available"].as_bool().unwrap_or(false),
            true,
            &[backend, validator],
        );
    }
    routes
}

pub(super) fn capabilities() -> Value {
    json!({
        "available": cfg!(any(unix, windows)),
        "command": "engine-preflight",
        "probes_installed_dependencies_on_request": true,
        "probe_versions_flag": "--probe-versions",
        "opens_input": false,
        "installs_engines": false,
        "selects_backend": false,
        "max_path_entries": MAX_PATH_ENTRIES,
        "max_version_output_bytes_per_engine": MAX_VERSION_BYTES,
        "version_probe_uses_external_processes": true,
        "process_lifetime": super::render::process_lifetime(),
        "default_timeout_seconds": DEFAULT_TIMEOUT,
        "max_timeout_seconds": MAX_TIMEOUT
    })
}

pub(super) fn execute(args: &PreflightArgs) -> Result<Value, Error> {
    let started = Instant::now();
    let deadline = started + Duration::from_secs(args.timeout_secs);
    let path = env::var_os("PATH").unwrap_or_default();
    let directories: Vec<_> = env::split_paths(&path)
        .take(MAX_PATH_ENTRIES)
        .filter(|dir| dir.is_absolute())
        .collect();
    let poppler = configured(args.poppler_bin.as_deref(), "FILEFORGE_POPPLER_BIN").or_else(|| {
        search_path(&directories, PDFINFO).and_then(|entry| {
            Some(Candidate {
                path: entry.path.parent()?.to_path_buf(),
                source: entry.source,
            })
        })
    });
    let poppler_tool = |tool: Tool| {
        poppler.as_ref().map(|entry| Candidate {
            path: entry.path.join(tool.filename()),
            source: entry.source,
        })
    };
    let scratch = args
        .probe_versions
        .then(|| {
            tempfile::Builder::new()
                .prefix("fileforge-engine-preflight-")
                .tempdir()
        })
        .transpose()
        .map_err(|error| Error {
            code: "engine_probe_setup_failed",
            message: error.to_string(),
            exit_code: 1,
        })?;
    let scratch_path = scratch.as_ref().map(tempfile::TempDir::path);
    let choose = |tool, explicit, variable| {
        configured(explicit, variable).or_else(|| search_path(&directories, tool))
    };
    let candidates = [
        (
            WORDCRAFT,
            choose(
                WORDCRAFT,
                args.wordcraft_exe.as_deref(),
                "FILEFORGE_WORDCRAFT",
            ),
        ),
        (
            DECKCRAFT,
            choose(
                DECKCRAFT,
                args.deckcraft_exe.as_deref(),
                "FILEFORGE_DECKCRAFT",
            ),
        ),
        (
            LIBREOFFICE,
            choose(
                LIBREOFFICE,
                args.soffice_exe.as_deref(),
                "FILEFORGE_SOFFICE",
            )
            .or_else(soffice_location),
        ),
        (
            PANDOC,
            choose(PANDOC, args.pandoc_exe.as_deref(), "FILEFORGE_PANDOC"),
        ),
        (
            X2T,
            if cfg!(target_os = "linux") {
                configured(args.x2t_exe.as_deref(), "FILEFORGE_X2T")
            } else {
                None
            },
        ),
        (PDFINFO, poppler_tool(PDFINFO)),
        (PDFTOPPM, poppler_tool(PDFTOPPM)),
        (
            QPDF,
            choose(QPDF, args.qpdf_exe.as_deref(), "FILEFORGE_QPDF"),
        ),
    ];
    let engines: Vec<_> = candidates
        .into_iter()
        .map(|(tool, candidate)| check(tool, candidate, scratch_path, deadline))
        .collect();
    let routes = route_catalog(&engines, args.from.as_deref(), args.to.as_deref());
    Ok(json!({
        "schema_version": SCHEMA_VERSION,
        "job_id": fileforge_core::new_job_id(),
        "status": "ok",
        "input": null,
        "outputs": [],
        "engine": "fileforge",
        "fidelity": "not_applicable",
        "warnings": [],
        "losses": [],
        "diagnostics": [],
        "duration_ms": started.elapsed().as_millis(),
        "exit_code": 0,
        "version_probes_requested": args.probe_versions,
        "dependency_evidence": if args.probe_versions { "path_and_version_probe" } else { "filesystem_only" },
        "input_admission": "not_checked",
        "execution": "not_attempted",
        "poppler_bin": poppler.as_ref().and_then(|entry| entry.path.to_str()),
        "engines": engines,
        "routes": routes
    }))
}

pub(super) fn summary(report: &Value) -> String {
    let mut lines = Vec::new();
    for engine in report["engines"].as_array().into_iter().flatten() {
        let name = engine["name"].as_str().unwrap_or_default();
        let state = engine["path_status"].as_str().unwrap_or_default();
        let version = engine["detected_version"]
            .as_str()
            .or_else(|| engine["version_status"].as_str())
            .unwrap_or_default();
        // Keep terminal output independent of control characters in executable paths.
        lines.push(format!("{name}: {state}, version {version}"));
    }
    let route_count = report["routes"].as_array().map_or(0, Vec::len);
    lines.push(format!(
        "{route_count} matching routes; use --json for paths and dependencies."
    ));
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_identity_and_token_are_bounded() {
        assert_eq!(
            version_from_output(PDFINFO, b"pdfinfo version 26.07.0\nCopyright\n").as_deref(),
            Some("26.07.0")
        );
        assert_eq!(
            version_from_output(PANDOC, b"pandoc.exe 3.2\r\n").as_deref(),
            Some("3.2")
        );
        assert_eq!(version_from_output(PANDOC, b"qpdf version 12.4.1\n"), None);
        assert_eq!(version_from_output(PANDOC, b"pandoc 1.2\x1b[31m\n"), None);
    }

    #[cfg(unix)]
    #[test]
    fn version_probe_captures_stderr_and_limits_output() {
        use std::os::unix::fs::PermissionsExt;
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().join("探测 器");
        let prepare = |body| {
            std::fs::write(&path, body).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        };
        prepare("#!/bin/sh\nprintf 'pdfinfo version 1.2.3\\n' >&2\n");
        let deadline = Instant::now() + Duration::from_secs(5);
        assert_eq!(
            probe_version(PDFINFO, &path, scratch.path(), deadline).as_deref(),
            Ok("1.2.3")
        );
        let oversized = "#!/bin/sh\nprintf '%8193s' X\n";
        prepare(oversized);
        let deadline = Instant::now() + Duration::from_secs(5);
        assert_eq!(
            probe_version(PDFINFO, &path, scratch.path(), deadline),
            Err("output_limit")
        );
        prepare("#!/bin/sh\nsleep 60\n");
        let deadline = Instant::now() + Duration::from_millis(200);
        assert_eq!(
            probe_version(PDFINFO, &path, scratch.path(), deadline),
            Err("timed_out")
        );
    }
}
