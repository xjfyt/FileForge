//! Planning only. No production or trusted-environment execution escape hatch.
use std::{
    ffi::OsString,
    fs,
    path::{Component, Path, PathBuf},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    Pdf,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Semantics {
    StaticExport,
}
#[derive(Debug)]
pub struct RenderJob {
    pub input: PathBuf,
    pub output: Output,
    pub semantics: Semantics,
}
#[derive(Debug)]
pub struct LibreOfficeConfig {
    pub executable: PathBuf,
    /// Operator-supplied provenance only; never treated as a verified version.
    pub declared_build: String,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    InvalidPath,
    WrongType,
    AlreadyExists,
    InvalidBuild,
    UnsupportedPlatform,
    Io,
    SandboxUnavailable,
}
/// A snapshot of metadata and arguments, NOT an execution authorization.
#[derive(Debug)]
pub struct ValidatedPlan {
    program: PathBuf,
    args: Vec<OsString>,
    cwd: PathBuf,
    expected_output: PathBuf,
}
impl ValidatedPlan {
    pub fn program(&self) -> &Path {
        &self.program
    }
    pub fn args(&self) -> &[OsString] {
        &self.args
    }
    pub fn cwd(&self) -> &Path {
        &self.cwd
    }
    pub fn expected_output(&self) -> &Path {
        &self.expected_output
    }
}

fn check_path(path: &Path, directory: bool) -> Result<(), Error> {
    if !path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err(Error::InvalidPath);
    }
    let mut prefix = PathBuf::new();
    for component in path.components() {
        prefix.push(component);
        let meta = fs::symlink_metadata(&prefix).map_err(|_| Error::Io)?;
        if meta.file_type().is_symlink() {
            return Err(Error::InvalidPath);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return Err(Error::InvalidPath);
            }
        }
        if prefix != path && !meta.is_dir() {
            return Err(Error::WrongType);
        }
    }
    let meta = fs::symlink_metadata(path).map_err(|_| Error::Io)?;
    if (directory && !meta.is_dir()) || (!directory && !meta.is_file()) {
        return Err(Error::WrongType);
    }
    Ok(())
}

// Deliberately Unix-only until native Windows URI/drive/UNC handling is tested.
fn profile_uri(path: &Path) -> Result<String, Error> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let mut uri = String::from("file://");
        for b in path.as_os_str().as_bytes() {
            if b.is_ascii_alphanumeric() || b"/-._~".contains(b) {
                uri.push(*b as char);
            } else {
                uri.push_str(&format!("%{b:02X}"));
            }
        }
        Ok(uri)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Err(Error::UnsupportedPlatform)
    }
}

/// Checks metadata only: never opens document contents, copies, creates, or runs.
/// `workdir` must already exist; input has the fixed staged name `input.pptx`.
/// Absent profile/out directories are reserved names, not created by this function.
/// This snapshot does not prevent TOCTOU, hardlinks, mount aliases or same-UID races.
pub fn build_plan(
    config: &LibreOfficeConfig,
    job: &RenderJob,
    workdir: &Path,
) -> Result<ValidatedPlan, Error> {
    if config.declared_build.trim().is_empty()
        || config.declared_build.len() > 128
        || config.declared_build.chars().any(char::is_control)
    {
        return Err(Error::InvalidBuild);
    }
    check_path(&config.executable, false)?;
    check_path(workdir, true)?;
    check_path(&job.input, false)?;
    if job.input != workdir.join("input.pptx") {
        return Err(Error::InvalidPath);
    }
    for name in ["profile", "out"] {
        match fs::symlink_metadata(workdir.join(name)) {
            Ok(_) => return Err(Error::AlreadyExists),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(_) => return Err(Error::Io),
        }
    }
    let out = workdir.join("out");
    let args = vec![
        format!(
            "-env:UserInstallation={}",
            profile_uri(&workdir.join("profile"))?
        )
        .into(),
        "--headless".into(),
        "--nologo".into(),
        "--nodefault".into(),
        "--norestore".into(),
        "--infilter=Impress MS PowerPoint 2007 XML".into(),
        "--convert-to".into(),
        "pdf:impress_pdf_Export".into(),
        "--outdir".into(),
        out.clone().into_os_string(),
        job.input.clone().into_os_string(),
    ];
    Ok(ValidatedPlan {
        program: config.executable.clone(),
        args,
        cwd: workdir.to_owned(),
        expected_output: out.join("input.pdf"),
    })
}

/// Always fails before any spawn or filesystem operation. No isolation provider exists.
pub fn execute_strict(_plan: &ValidatedPlan) -> Result<(), Error> {
    Err(Error::SandboxUnavailable)
}

/// Platform-independent admission budgets and lifecycle transitions.
pub mod lifecycle;
