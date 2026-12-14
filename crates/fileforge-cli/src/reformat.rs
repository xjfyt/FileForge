//! Editable-format conversions through FileForge or an explicitly selected local tool.
#[cfg(feature = "html-word-native")]
mod html_word;
mod native_document;

use clap::{Args, ValueEnum};
use fileforge_core::{
    detect, pdf_text, plain_text, sha256_bytes, standard_office_package, Error, Format, Policy,
};
use serde_json::{json, Value};
use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const MAX_INPUT_BYTES: u64 = 64 * 1024 * 1024;
const MAX_OUTPUT_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Backend {
    Libreoffice,
    Pandoc,
    Onlyoffice,
    WordcraftNative,
    HtmlNative,
    Native,
}

impl Backend {
    fn name(self) -> &'static str {
        match self {
            Self::Libreoffice => "libreoffice",
            Self::Pandoc => "pandoc",
            Self::Onlyoffice => "onlyoffice",
            Self::WordcraftNative => "wordcraft-native",
            Self::HtmlNative => "html-native",
            Self::Native => "native",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Source {
    Doc,
    Rtf,
    Xls,
    Ppt,
    Docx,
    Md,
    Txt,
    Html,
    Pdf,
}

impl Source {
    fn extension(self) -> &'static str {
        match self {
            Self::Doc => "doc",
            Self::Rtf => "rtf",
            Self::Xls => "xls",
            Self::Ppt => "ppt",
            Self::Docx => "docx",
            Self::Md => "md",
            Self::Txt => "txt",
            Self::Html => "html",
            Self::Pdf => "pdf",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Target {
    Doc,
    Docx,
    Xlsx,
    Pptx,
    Md,
    Txt,
    Html,
    Json,
}

impl Target {
    fn extension(self) -> &'static str {
        match self {
            Self::Doc => "doc",
            Self::Docx => "docx",
            Self::Xlsx => "xlsx",
            Self::Pptx => "pptx",
            Self::Md => "md",
            Self::Txt => "txt",
            Self::Html => "html",
            Self::Json => "json",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Profile {
    Fileforge,
    MiworkPandoc,
}

impl Profile {
    fn name(self) -> &'static str {
        match self {
            Self::Fileforge => "fileforge",
            Self::MiworkPandoc => "miwork-pandoc",
        }
    }
}

#[derive(Args)]
pub(super) struct ReformatArgs {
    input: PathBuf,
    /// Choose a converter. Defaults to FileForge's built-in converter.
    #[arg(long, value_enum, default_value = "native")]
    backend: Backend,
    /// Absolute path to pandoc, soffice (soffice.com on Windows), or the optional Linux x2t.
    #[arg(long, required_if_eq_any = [("backend", "pandoc"), ("backend", "libreoffice"), ("backend", "onlyoffice")])]
    engine_exe: Option<PathBuf>,
    /// Explicit source format.
    #[arg(long, value_enum)]
    from: Source,
    /// Explicit target format.
    #[arg(long, value_enum)]
    to: Target,
    /// Select built-in conversion semantics. Defaults to standalone HTML and literal TXT.
    #[arg(long, value_enum)]
    profile: Option<Profile>,
    /// Existing operator-controlled parent directory for the new job directory.
    #[arg(long)]
    output_dir: PathBuf,
    /// Require this SHA-256 for the staged source before conversion.
    #[arg(long)]
    expect_sha256: Option<String>,
    /// Acknowledge that the local engine is not isolated from your OS permissions.
    #[arg(long)]
    trusted_input: bool,
    /// Deadline in seconds. A synchronous native stage can only check it on return.
    #[arg(long, default_value_t = 120, value_parser = clap::value_parser!(u64).range(1..=600))]
    timeout_secs: u64,
}

enum Conversion {
    X2t,
    Wordcraft,
    Html,
    NativeDocument,
    Libreoffice {
        input_filter: &'static str,
        output_filter: &'static str,
    },
    Pandoc {
        input_format: &'static str,
        output_format: &'static str,
    },
}

fn conversion(backend: Backend, from: Source, to: Target) -> Option<Conversion> {
    use Backend::{HtmlNative, Libreoffice, Native, Onlyoffice, Pandoc, WordcraftNative};
    let (input_filter, output_filter) = match (backend, from, to) {
        (Onlyoffice, Source::Doc, Target::Docx)
        | (Onlyoffice, Source::Xls, Target::Xlsx)
        | (Onlyoffice, Source::Ppt, Target::Pptx) => return Some(Conversion::X2t),
        (WordcraftNative, Source::Doc, Target::Docx)
        | (WordcraftNative, Source::Docx, Target::Doc | Target::Html) => {
            return Some(Conversion::Wordcraft)
        }
        (HtmlNative, Source::Html, Target::Docx | Target::Doc) => return Some(Conversion::Html),
        (Native, Source::Md, Target::Docx | Target::Html | Target::Json)
        | (Native, Source::Txt, Target::Docx | Target::Html)
        | (Native, Source::Docx | Source::Html | Source::Rtf, Target::Md | Target::Txt)
        | (Native, Source::Docx | Source::Rtf, Target::Html)
        | (Native, Source::Html | Source::Rtf | Source::Pdf, Target::Docx) => {
            return Some(Conversion::NativeDocument)
        }
        (Libreoffice, Source::Doc, Target::Docx) => ("MS Word 97", "docx:Office Open XML Text"),
        (Libreoffice, Source::Rtf, Target::Docx) => {
            ("Rich Text Format", "docx:Office Open XML Text")
        }
        (Libreoffice, Source::Xls, Target::Xlsx) => ("MS Excel 97", "xlsx:Calc Office Open XML"),
        (Libreoffice, Source::Ppt, Target::Pptx) => {
            ("MS PowerPoint 97", "pptx:Impress MS PowerPoint 2007 XML")
        }
        (Pandoc, Source::Md | Source::Txt | Source::Pdf, Target::Docx) => {
            ("markdown-raw_html-raw_tex", "docx")
        }
        (Pandoc, Source::Md | Source::Txt, Target::Html) => ("markdown-raw_html-raw_tex", "html5"),
        (Pandoc, Source::Html, Target::Docx) => ("html", "docx"),
        (Pandoc, Source::Docx, Target::Md) => ("docx", "markdown-raw_html-raw_tex"),
        (Pandoc, Source::Html, Target::Md) => ("html", "markdown-raw_html-raw_tex"),
        (Pandoc, Source::Docx, Target::Txt) => ("docx", "plain"),
        (Pandoc, Source::Html, Target::Txt) => ("html", "plain"),
        (Pandoc, Source::Docx, Target::Html) => ("docx", "html5"),
        _ => return None,
    };
    Some(match backend {
        Libreoffice => Conversion::Libreoffice {
            input_filter,
            output_filter,
        },
        Pandoc => Conversion::Pandoc {
            input_format: input_filter,
            output_format: output_filter,
        },
        Onlyoffice | WordcraftNative | HtmlNative | Native => {
            unreachable!("Handled without a filter above")
        }
    })
}

pub(super) fn capabilities() -> Value {
    let mut routes = Vec::new();
    let mut optional_routes = Vec::new();
    for &backend in Backend::value_variants() {
        for &from in Source::value_variants() {
            for &to in Target::value_variants() {
                if let Some(conversion) = conversion(backend, from, to) {
                    if matches!(
                        conversion,
                        Conversion::X2t
                            | Conversion::Wordcraft
                            | Conversion::Html
                            | Conversion::NativeDocument
                    ) {
                        optional_routes.push(json!({
                            "backend": backend.name(),
                            "from": from.extension(),
                            "to": to.extension(),
                            "available": match conversion {
                                Conversion::X2t => cfg!(target_os = "linux"),
                                Conversion::Wordcraft => cfg!(feature = "word-render-native"),
                                Conversion::Html => cfg!(feature = "html-word-native"),
                                Conversion::NativeDocument => cfg!(any(unix, windows)),
                                _ => unreachable!(),
                            },
                            "external_processes": matches!(conversion, Conversion::X2t),
                            "required_flag": (!matches!(conversion, Conversion::NativeDocument)).then_some("--trusted-input")
                        }));
                        continue;
                    }
                    routes.push(json!({
                        "backend": backend.name(),
                        "from": from.extension(),
                        "to": to.extension(),
                        "stored_text_only": matches!(from, Source::Pdf | Source::Txt)
                    }));
                }
            }
        }
    }
    json!({
        "available": cfg!(any(unix, windows)),
        "command": "reformat",
        "routes": routes,
        "optional_routes": optional_routes,
        "expected_source_sha256_flag": "--expect-sha256",
        "required_flag": "--trusted-input",
        "external_processes": true,
        "process_lifetime": super::render::process_lifetime(),
        "sandboxed": false,
        "pandoc_reader_writer_sandbox": true,
        "default_backend": "native",
        "native_document": {
            "available": cfg!(any(unix, windows)),
            "profiles": ["fileforge", "miwork-pandoc"],
            "default_profile": "fileforge",
            "pandoc_api_version": [1, 23, 1, 2],
            "resource_access": "policy_confined_source_directory",
            "network": false,
            "external_processes": false
        },
        "automatic_fallback": false,
        "mcp_available": false,
        "max_input_bytes": MAX_INPUT_BYTES,
        "max_output_bytes": MAX_OUTPUT_BYTES
    })
}

fn failure(code: &'static str, message: impl Into<String>, exit_code: u8) -> Error {
    Error {
        code,
        message: message.into(),
        exit_code,
    }
}

fn io_error(error: io::Error) -> Error {
    failure("reformat_io_error", error.to_string(), 1)
}

fn invalid(message: impl Into<String>) -> Error {
    failure("invalid_arguments", message, 2)
}

fn valid_text(bytes: &[u8]) -> Option<&str> {
    if bytes.contains(&0) {
        return None;
    }
    std::str::from_utf8(bytes).ok()
}

fn validate_input(bytes: &[u8], format: Source) -> Result<(), Error> {
    let detected = detect(bytes);
    let matches = match format {
        Source::Doc | Source::Xls | Source::Ppt if detected == Format::Ole2 => {
            super::render::legacy_format(bytes.to_vec())? == Some(format.extension())
        }
        Source::Docx if detected == Format::Zip => standard_office_package(bytes)? == Some("docx"),
        Source::Rtf => detected == Format::Rtf,
        Source::Md | Source::Txt | Source::Html => valid_text(bytes).is_some(),
        Source::Pdf => detected == Format::Pdf,
        _ => false,
    };
    if !matches {
        return Err(failure(
            "reformat_input_mismatch",
            format!("Input does not match --from {}", format.extension()),
            3,
        ));
    }
    Ok(())
}

fn validate_output(bytes: &[u8], format: Target, html_fragment: bool) -> Result<(), Error> {
    let matches = match format {
        Target::Doc => {
            detect(bytes) == Format::Ole2
                && super::render::legacy_format(bytes.to_vec())? == Some("doc")
        }
        Target::Docx | Target::Xlsx | Target::Pptx => {
            detect(bytes) == Format::Zip
                && standard_office_package(bytes)? == Some(format.extension())
        }
        Target::Md | Target::Txt => valid_text(bytes).is_some(),
        Target::Html => valid_text(bytes)
            .is_some_and(|text| html_fragment || text.trim_start().starts_with("<!DOCTYPE html>")),
        Target::Json => valid_pandoc_json(bytes),
    };
    if !matches {
        return Err(failure(
            "invalid_reformat_artifact",
            format!(
                "Converter did not produce an admitted {} file",
                format.extension()
            ),
            2,
        ));
    }
    Ok(())
}

fn valid_pandoc_json(bytes: &[u8]) -> bool {
    // The writer emits this envelope itself. Use a shallow parse so legitimate
    // document nesting is governed by the conversion limit, rather than JSON recursion.
    #[derive(serde::Deserialize)]
    struct Envelope<'a> {
        #[serde(rename = "pandoc-api-version")]
        version: [u8; 4],
        #[serde(borrow)]
        meta: &'a serde_json::value::RawValue,
        #[serde(borrow)]
        blocks: &'a serde_json::value::RawValue,
    }

    serde_json::from_slice::<Envelope<'_>>(bytes).is_ok_and(|value| {
        value.version == [1, 23, 1, 2]
            && value.meta.get().starts_with('{')
            && value.blocks.get().starts_with('[')
    })
}

fn pdf_as_literal_markdown(scratch: &Path) -> Result<(String, u32), Error> {
    let policy = Policy::new(scratch, MAX_INPUT_BYTES)?;
    let pdf = pdf_text::extract(&policy, Path::new("input.pdf"));
    let document = pdf.document.ok_or_else(|| {
        let message = pdf.report.diagnostics.first().map_or_else(
            || "Could not extract the PDF text layer".into(),
            |diagnostic| format!("{}: {}", diagnostic.code, diagnostic.message),
        );
        failure("pdf_text_extraction_failed", message, pdf.report.exit_code)
    })?;
    if !document.pages_needing_ocr.is_empty() {
        return Err(failure(
            "pdf_text_reformat_requires_ocr",
            format!(
                "No complete text layer; PDF pages requiring OCR: {:?}",
                document.pages_needing_ocr
            ),
            3,
        ));
    }
    if document.undecodable_codes != 0 {
        return Err(failure(
            "pdf_text_reformat_undecodable_codes",
            "PDF text contains character codes the extractor could not decode",
            3,
        ));
    }
    let text = plain_text::literal_markdown(&document.text).map_err(|error| {
        failure(
            "pdf_text_bridge_failed",
            format!("{}: {}", error.code, error.message),
            error.exit_code,
        )
    })?;
    Ok((text, document.page_count))
}

fn stage_pdf_as_markdown(scratch: &Path) -> Result<(PathBuf, u32), Error> {
    let (markdown, page_count) = pdf_as_literal_markdown(scratch)?;
    let path = scratch.join("source.md");
    fs::write(&path, markdown).map_err(io_error)?;
    Ok((path, page_count))
}

fn stage_literal_markdown(scratch: &Path, text: &str) -> Result<PathBuf, Error> {
    let fenced_body = plain_text::literal_markdown(text)?;
    let path = scratch.join("source.md");
    fs::write(&path, fenced_body).map_err(io_error)?;
    Ok(path)
}

fn configure(
    command: &mut Command,
    conversion: Conversion,
    input: &Path,
    artifact: &Path,
    scratch: &Path,
) -> Result<(), Error> {
    match conversion {
        Conversion::X2t => {
            command.arg(input).arg(artifact);
        }
        Conversion::Wordcraft | Conversion::Html | Conversion::NativeDocument => {
            unreachable!("Native export is not a subprocess")
        }
        Conversion::Libreoffice {
            input_filter,
            output_filter,
        } => {
            super::render::setup_libreoffice(command, scratch, false)?;
            command
                .arg(format!("--infilter={input_filter}"))
                .args(["--convert-to", output_filter, "--outdir"])
                .arg(scratch)
                .arg(input);
        }
        Conversion::Pandoc {
            input_format,
            output_format,
        } => {
            let data_dir = scratch.join("pandoc-data");
            fs::create_dir(&data_dir).map_err(io_error)?;
            command
                .args(["--sandbox", "--from", input_format, "--to", output_format])
                .arg("--data-dir")
                .arg(data_dir);
            if output_format == "html5" {
                command.arg("--standalone");
            } else if output_format == "plain" {
                command.arg("--wrap=none");
            }
            command.arg("--output").arg(artifact).arg(input);
        }
    }
    Ok(())
}

pub(super) fn execute(args: ReformatArgs, policy: &Policy, max_bytes: u64) -> Result<Value, Error> {
    use super::render::{artifact_file, executable, publish, read_bounded, run_process};
    if let Some(expected) = args.expect_sha256.as_deref() {
        fileforge_core::validate_expected_sha256(expected)?;
    }
    let native_document = args.backend == Backend::Native;
    if !args.trusted_input && !native_document {
        return Err(invalid(
            "reformat requires --trusted-input; converters run with your OS permissions",
        ));
    }
    let route = conversion(args.backend, args.from, args.to).ok_or_else(|| {
        failure(
            "unsupported_reformat_route",
            format!(
                "{} does not support {} to {}",
                args.backend.name(),
                args.from.extension(),
                args.to.extension()
            ),
            3,
        )
    })?;
    if args.profile.is_some() && !native_document {
        return Err(invalid(
            "--profile is only available for FileForge's built-in document conversion",
        ));
    }
    let profile = args.profile.unwrap_or(Profile::Fileforge);
    if matches!(route, Conversion::X2t) && !cfg!(target_os = "linux") {
        return Err(failure(
            "reformat_backend_unavailable",
            "The optional ONLYOFFICE x2t backend supports Linux",
            3,
        ));
    }
    let native = matches!(
        route,
        Conversion::Wordcraft | Conversion::Html | Conversion::NativeDocument
    );
    if matches!(route, Conversion::Wordcraft) && !cfg!(feature = "word-render-native") {
        return Err(failure(
            "reformat_backend_unavailable",
            "WordCraft requires a word-render-native build",
            3,
        ));
    }
    if matches!(route, Conversion::Html) && !cfg!(feature = "html-word-native") {
        return Err(failure(
            "reformat_backend_unavailable",
            "Native HTML requires a html-word-native build",
            3,
        ));
    }
    let program = match (native, args.engine_exe.as_deref()) {
        (true, None) => None,
        (true, Some(_)) if native_document => {
            return Err(invalid(
                "FileForge's built-in document conversion does not take --engine-exe",
            ))
        }
        (true, Some(_)) => {
            return Err(invalid("Native Word conversion does not take --engine-exe"))
        }
        (false, Some(path)) => Some(executable(path, "--engine-exe")?),
        (false, None) => return Err(invalid("External conversion requires --engine-exe")),
    };
    let root = std::path::absolute(&args.output_dir).map_err(io_error)?;
    if !root.is_dir() || root.to_str().is_none() || args.input.to_str().is_none() {
        return Err(invalid(
            "input must be valid Unicode and --output-dir must be an existing Unicode directory",
        ));
    }

    let started = Instant::now();
    let deadline = started + Duration::from_secs(args.timeout_secs);
    #[cfg(feature = "html-word-native")]
    let max_bytes = if matches!(route, Conversion::Html) {
        max_bytes.min(html_word::INPUT_LIMIT as u64)
    } else {
        max_bytes
    };
    let bytes = read_bounded(policy.open(&args.input)?, max_bytes.min(MAX_INPUT_BYTES))?;
    let input_sha256 = sha256_bytes(&bytes);
    if let Some(expected) = args.expect_sha256.as_deref() {
        fileforge_core::check_expected_sha256(expected, &input_sha256)?;
    }
    validate_input(&bytes, args.from)?;
    let mut warnings = Vec::new();
    let mut native_report = None;
    let (bytes, pdf_page_count) = if let Some(program) = program {
        let scratch = tempfile::Builder::new()
            .prefix("fileforge-reformat-work-")
            .tempdir_in(std::path::absolute(std::env::temp_dir()).map_err(io_error)?)
            .map_err(io_error)?;
        let input = scratch
            .path()
            .join("input")
            .with_extension(args.from.extension());
        let artifact = input.with_extension(args.to.extension());
        let (engine_input, page_count) = if args.from == Source::Txt {
            let text = valid_text(&bytes).expect("source text already validated");
            (stage_literal_markdown(scratch.path(), text)?, None)
        } else {
            fs::write(&input, bytes).map_err(io_error)?;
            if args.from == Source::Pdf {
                let (bridge, count) = stage_pdf_as_markdown(scratch.path())?;
                (bridge, Some(count))
            } else {
                (input, None)
            }
        };
        let mut command = Command::new(&program);
        if matches!(route, Conversion::X2t) {
            command
                .env_clear()
                .env("HOME", scratch.path())
                .env("TMPDIR", scratch.path())
                .env(
                    "LD_LIBRARY_PATH",
                    program.parent().expect("validated absolute executable"),
                );
        }
        configure(
            &mut command,
            route,
            &engine_input,
            &artifact,
            scratch.path(),
        )?;
        run_process(
            command,
            args.backend.name(),
            scratch.path(),
            deadline,
            Stdio::null(),
        )?;
        (
            read_bounded(artifact_file(&artifact)?, MAX_OUTPUT_BYTES)?,
            page_count,
        )
    } else if native_document {
        let mut count = None;
        let bridge;
        let source_bytes = if args.from == Source::Pdf {
            let scratch = tempfile::Builder::new()
                .prefix("fileforge-reformat-work-")
                .tempdir()
                .map_err(io_error)?;
            fs::write(scratch.path().join("input.pdf"), bytes).map_err(io_error)?;
            let (markdown, page_count) = pdf_as_literal_markdown(scratch.path())?;
            count = Some(page_count);
            bridge = markdown;
            bridge.as_bytes()
        } else {
            &bytes
        };
        let result = native_document::convert(policy, &args, source_bytes, profile, deadline)?;
        warnings = result.warnings;
        native_report = Some((
            result.losses,
            result.diagnostics,
            result.resource_reads,
            result.missing_resources,
            result.stored_rtf_text_only,
        ));
        (result.bytes, count)
    } else {
        #[cfg(any(feature = "word-render-native", feature = "html-word-native"))]
        {
            check_native_deadline(deadline)?;
            let result = match route {
                #[cfg(feature = "word-render-native")]
                Conversion::Wordcraft => super::render::native_office::word_export(
                    &bytes,
                    args.from.extension(),
                    args.to.extension(),
                )
                .map_err(|err| failure("native_word_conversion_failed", err.to_string(), 3))?,
                #[cfg(feature = "html-word-native")]
                Conversion::Html => {
                    let docx = html_word::editable_docx(
                        valid_text(&bytes).expect("source text already validated"),
                    )
                    .map_err(|message| failure("native_html_conversion_failed", message, 3))?;
                    check_native_deadline(deadline)?;
                    if args.to == Target::Doc {
                        binary_word(&docx).map_err(|err| {
                            failure("native_word_conversion_failed", err.to_string(), 3)
                        })?
                    } else {
                        docx
                    }
                }
                _ => unreachable!("disabled native backend accepted above"),
            };
            check_native_deadline(deadline)?;
            if result.len() as u64 > MAX_OUTPUT_BYTES {
                return Err(failure(
                    "reformat_output_limit",
                    "Word output exceeds the artifact byte limit",
                    2,
                ));
            }
            (result, None)
        }
        #[cfg(not(any(feature = "word-render-native", feature = "html-word-native")))]
        unreachable!("disabled native backend accepted above")
    };
    validate_output(
        &bytes,
        args.to,
        native_document && profile == Profile::MiworkPandoc,
    )?;

    let output = tempfile::Builder::new()
        .prefix("fileforge-reformat-")
        .tempdir_in(root)
        .map_err(io_error)?;
    let file = publish(
        output.path(),
        &format!("document.{}", args.to.extension()),
        &bytes,
        None,
        None,
    )?;
    let mut notices = vec![
        json!({"code": "reformat_fidelity_unverified", "message": "Format was checked. Content, appearance, formulas and embedded resources depend on the converter and are not compared with the source."}),
    ];
    if native {
        notices.push(json!({"code": "native_reformat_deadline", "message": "Native conversion checks the deadline before and after each synchronous stage."}));
    } else {
        notices.push(json!({"code": "reformat_trusted_input", "message": "The external converter runs without FileForge filesystem or network isolation."}));
    }
    if native && !native_document && args.to == Target::Html {
        warnings.push(json!({
            "code": "wordcraft_html_untrusted",
            "message": "Generated HTML may contain links and other source-derived content. Treat it as untrusted when displaying it."
        }));
    }
    if native_document && args.to == Target::Html {
        warnings.push(json!({
            "code": "reformat_native_html_untrusted",
            "message": "Generated HTML may retain links and source-derived markup. Treat it as untrusted when displaying it."
        }));
    }
    if args.backend == Backend::Pandoc {
        warnings.push(json!({
            "code": "pandoc_resources_not_staged",
            "message": "Only the source file is staged. Resources may be omitted or left as links; the output is not sanitized for rendering."
        }));
    }
    if pdf_page_count.is_some() {
        warnings.push(json!({
            "code": "pdf_text_only",
            "message": "Only the PDF text layer is carried into the DOCX. Reading order is approximate. Layout, tables, graphics and page boundaries are not reconstructed."
        }));
    }
    let mut report = json!({
        "schema_version": fileforge_core::SCHEMA_VERSION,
        "job_id": fileforge_core::new_job_id(),
        "status": "success",
        "engine": args.backend.name(),
        "input": {"path": args.input, "format": args.from.extension(), "sha256": input_sha256},
        "output_format": args.to.extension(),
        "output_dir": output.path(),
        "outputs": [file],
        "pdf_page_count": pdf_page_count,
        "fidelity": if pdf_page_count.is_some() {
            "stored_pdf_text_only_no_layout"
        } else {
            "backend_reformatted_unverified_against_source"
        },
        "notices": notices,
        "warnings": warnings,
        "diagnostics": [],
        "duration_ms": started.elapsed().as_millis(),
        "exit_code": 0
    });
    if let Some((losses, diagnostics, resource_reads, missing_resources, stored_rtf_text_only)) =
        native_report
    {
        report["profile"] = json!(profile.name());
        report["losses"] = json!(losses);
        report["diagnostics"] = json!(diagnostics);
        report["resource_reads"] = json!(resource_reads);
        report["missing_resources"] = json!(missing_resources);
        if stored_rtf_text_only {
            report["fidelity"] = json!("stored_rtf_text_only_no_layout");
        }
    }
    let pending = output.path().join(".manifest.pending");
    let mut manifest = File::create_new(&pending).map_err(io_error)?;
    serde_json::to_writer_pretty(&mut manifest, &report)
        .map_err(io::Error::other)
        .map_err(io_error)?;
    manifest.write_all(b"\n").map_err(io_error)?;
    drop(manifest);
    fs::rename(&pending, output.path().join("manifest.json")).map_err(io_error)?;
    let _ = output.keep();
    Ok(report)
}

struct NativeOutput {
    bytes: Vec<u8>,
    warnings: Vec<Value>,
    losses: Vec<Value>,
    diagnostics: Vec<Value>,
    resource_reads: Vec<String>,
    missing_resources: Vec<String>,
    stored_rtf_text_only: bool,
}

#[cfg(any(feature = "word-render-native", feature = "html-word-native"))]
fn check_native_deadline(deadline: Instant) -> Result<(), Error> {
    if Instant::now() >= deadline {
        return Err(failure("reformat_timeout", "Reformat deadline exceeded", 1));
    }
    Ok(())
}

#[cfg(any(feature = "word-render-native", feature = "html-word-native"))]
pub(super) fn binary_word(docx: &[u8]) -> io::Result<Vec<u8>> {
    let document = craft_docx::read(docx).map_err(io::Error::other)?;
    craft_doc_binary::write(&document).map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    fn pdf_fixture(second_page: &str) -> String {
        let first_page =
            r"BT /F1 12 Tf 20 40 Td (# literal ```` [link]\(https://example.invalid\)) Tj ET";
        let stream = |content: &str| {
            format!(
                "<< /Length {} >>\nstream\n{content}\nendstream",
                content.len()
            )
        };
        let page = |content| {
            format!(
                "<< /Type /Page /Parent 2 0 R /Contents {content} 0 R /Resources << /Font << /F1 7 0 R >> >> >>"
            )
        };
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".into(),
            "<< /Type /Pages /Count 2 /Kids [3 0 R 4 0 R] >>".into(),
            page(5),
            page(6),
            stream(first_page),
            stream(second_page),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
                .into(),
        ];
        let mut pdf = String::from("%PDF-1.7\n");
        let mut offsets = Vec::new();
        for (index, object) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            writeln!(pdf, "{} 0 obj\n{object}\nendobj", index + 1).unwrap();
        }
        let startxref = pdf.len();
        pdf.push_str("xref\n0 8\n0000000000 65535 f \n");
        for offset in offsets {
            writeln!(pdf, "{offset:010} 00000 n ").unwrap();
        }
        write!(
            pdf,
            "trailer\n<< /Size 8 /Root 1 0 R >>\nstartxref\n{startxref}\n%%EOF\n"
        )
        .unwrap();
        pdf
    }

    #[test]
    fn pdf_bridge_fences_text_and_rejects_a_mixed_document() {
        let scratch = tempfile::tempdir().unwrap();
        let source = scratch.path().join("input.pdf");
        fs::write(
            &source,
            pdf_fixture("BT /F1 12 Tf 20 40 Td (Second page) Tj ET"),
        )
        .unwrap();
        let (markdown, pages) = stage_pdf_as_markdown(scratch.path()).unwrap();
        let text = fs::read_to_string(&markdown).unwrap();
        assert_eq!(pages, 2);
        assert!(
            text.starts_with("`````\n# literal ```` [link](https://example.invalid)"),
            "{text:?}"
        );
        assert!(text.contains("\n\nSecond page\n`````"));
        fs::remove_file(&markdown).unwrap();

        fs::write(&source, pdf_fixture("q Q")).unwrap();
        let error = stage_pdf_as_markdown(scratch.path()).unwrap_err();
        assert_eq!(error.code, "pdf_text_reformat_requires_ocr");
        assert!(!markdown.exists());
    }
}
