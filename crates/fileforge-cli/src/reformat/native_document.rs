//! Bounded document conversion inside the FileForge worker.

use super::{
    failure, NativeOutput, Profile, ReformatArgs, Source, Target, MAX_INPUT_BYTES, MAX_OUTPUT_BYTES,
};
use fileforge_core::{plain_text, Error, Policy};
use serde_json::json;
use std::{
    borrow::Cow,
    collections::{BTreeSet, HashSet},
    fs::File,
    io::{self, Read},
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicU8, Ordering},
        Arc, Mutex,
    },
    time::Instant,
};
use weavon::{
    pipeline::{convert_bytes, PipelineOptions},
    CompatMode, Context, Host, HtmlMathMethod, Limits, LogMessage, PathKind, Text, Verbosity,
    WrapOption,
};

const MAX_RESOURCE_BYTES: usize = 16 * 1024 * 1024;
const MAX_TOTAL_RESOURCE_BYTES: usize = 64 * 1024 * 1024;
const MAX_RESOURCE_PATHS: usize = 128;
const MAX_RESOURCE_PATH_BYTES: usize = 4096;
const MAX_MESSAGES: usize = 64;

#[repr(u8)]
#[derive(Clone, Copy)]
enum ResourceFailure {
    Limit = 1,
    Denied = 2,
}

struct ResourceHost {
    policy: Policy,
    directory: PathBuf,
    files_requested: HashSet<PathBuf>,
    remaining_bytes: usize,
    terminal: Arc<AtomicU8>,
    audit: Arc<Mutex<ResourceAudit>>,
    deadline: Instant,
}

#[derive(Default)]
struct ResourceAudit {
    read: BTreeSet<String>,
    missing: BTreeSet<String>,
}

impl ResourceHost {
    fn fail(&self, cause: ResourceFailure, kind: io::ErrorKind) -> io::Error {
        self.terminal.fetch_max(cause as u8, Ordering::Relaxed);
        kind.into()
    }

    fn open_resource(&mut self, path: &str) -> io::Result<(File, String)> {
        if Instant::now() >= self.deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        // Document URLs use '/' on every platform. Decode before checking the
        // components so that encoded path separators receive the same policy.
        let decoded = percent_encoding::percent_decode_str(path)
            .decode_utf8()
            .map_err(|_| self.fail(ResourceFailure::Denied, io::ErrorKind::PermissionDenied))?;
        let decoded = decoded.replace('\\', "/");
        if decoded.len() > MAX_RESOURCE_PATH_BYTES {
            return Err(self.fail(ResourceFailure::Limit, io::ErrorKind::FileTooLarge));
        }
        let relative = Path::new(&decoded);
        if decoded.is_empty()
            || decoded.contains([':', '\0'])
            || !relative
                .components()
                .any(|part| matches!(part, Component::Normal(_)))
            || relative
                .components()
                .any(|part| !matches!(part, Component::Normal(_) | Component::CurDir))
        {
            return Err(self.fail(ResourceFailure::Denied, io::ErrorKind::PermissionDenied));
        }
        let file_path = self.directory.join(relative);
        if !self.files_requested.contains(&file_path) {
            if self.files_requested.len() >= MAX_RESOURCE_PATHS {
                return Err(self.fail(ResourceFailure::Limit, io::ErrorKind::FileTooLarge));
            }
            self.files_requested.insert(file_path.clone());
        }
        let admitted = relative
            .components()
            .filter_map(|part| match part {
                Component::Normal(name) => name.to_str(),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("/");
        match self.policy.open_optional(&file_path) {
            Ok(Some(file)) => Ok((file, admitted)),
            Ok(None) => {
                self.audit
                    .lock()
                    .map_err(|_| io::Error::other("Cannot record missing resource"))?
                    .missing
                    .insert(admitted);
                Err(io::ErrorKind::NotFound.into())
            }
            Err(error) if error.code == "security_rejected" => {
                Err(self.fail(ResourceFailure::Denied, io::ErrorKind::PermissionDenied))
            }
            Err(_) => Err(io::Error::other("Document resource could not be opened")),
        }
    }
}

impl Host for ResourceHost {
    fn is_sandboxed(&self) -> bool {
        true
    }

    fn path_kind(&mut self, path: &str, _follow_links: bool) -> io::Result<PathKind> {
        match self.open_resource(path) {
            Ok(_) => Ok(PathKind::File),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(PathKind::Missing),
            Err(error) => Err(error),
        }
    }

    fn file_exists(&mut self, path: &str) -> bool {
        self.open_resource(path).is_ok()
    }

    fn read_file(&mut self, path: &str) -> io::Result<Vec<u8>> {
        self.read_file_limited(path, MAX_RESOURCE_BYTES)
    }

    fn read_file_limited(&mut self, path: &str, max_bytes: usize) -> io::Result<Vec<u8>> {
        let (file, admitted) = self.open_resource(path)?;
        let limit = max_bytes.min(MAX_RESOURCE_BYTES).min(self.remaining_bytes);
        let mut body = Vec::new();
        if file.metadata()?.len() <= limit as u64 {
            file.take(limit as u64 + 1).read_to_end(&mut body)?;
            if body.len() <= limit {
                self.remaining_bytes -= body.len();
                let mut audit = self
                    .audit
                    .lock()
                    .map_err(|_| io::Error::other("Cannot record resource read"))?;
                audit.missing.remove(&admitted);
                audit.read.insert(admitted);
                return Ok(body);
            }
        }
        Err(self.fail(ResourceFailure::Limit, io::ErrorKind::FileTooLarge))
    }

    fn fetch_url(
        &mut self,
        _url: &str,
        _headers: &[(Text, Text)],
    ) -> weavon::Result<(Vec<u8>, Option<Text>)> {
        let error = self.fail(ResourceFailure::Denied, io::ErrorKind::PermissionDenied);
        Err(weavon::Error::Io(error.to_string().into()))
    }
}

fn normalized_text(bytes: &[u8]) -> Result<Cow<'_, str>, Error> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => Cow::Borrowed(text),
        Err(_) => {
            return Err(failure(
                "reformat_input_mismatch",
                "Expected UTF-8 input",
                3,
            ))
        }
    };
    if text.contains('\r') {
        Ok(Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n")))
    } else {
        Ok(text)
    }
}

fn engine_error(error: weavon::Error) -> Error {
    match error {
        weavon::Error::Timeout => failure("reformat_timeout", "Reformat deadline exceeded", 1),
        _ => failure(
            "reformat_native_conversion_failed",
            error.to_string().chars().take(1024).collect::<String>(),
            3,
        ),
    }
}

pub(super) fn convert(
    policy: &Policy,
    args: &ReformatArgs,
    input: &[u8],
    profile: Profile,
    deadline: Instant,
) -> Result<NativeOutput, Error> {
    let compatible = profile == Profile::MiworkPandoc;
    let original_source = input;
    let binary = args.from == Source::Docx;
    let literal = args.from == Source::Txt && !compatible;
    let markdown = if compatible {
        "markdown"
    } else {
        "markdown-raw_html-raw_tex"
    };
    let from = match args.from {
        Source::Md | Source::Txt => markdown,
        Source::Pdf => "markdown-raw_html-raw_tex",
        other => other.extension(),
    };
    let to = match args.to {
        Target::Md => markdown,
        Target::Txt if compatible => "markdown",
        Target::Txt => "plain",
        Target::Html => "html5",
        other => other.extension(),
    };
    let normalized;
    let fenced;
    let input = if binary {
        input
    } else {
        normalized = if args.from == Source::Rtf {
            // The RTF lexer consumes one character per original byte in \bin payloads.
            Cow::Owned(input.iter().copied().map(char::from).collect())
        } else {
            normalized_text(input)?
        };
        if literal {
            fenced = plain_text::literal_markdown(&normalized)?;
            fenced.as_bytes()
        } else {
            normalized.as_bytes()
        }
    };

    let terminal = Arc::new(AtomicU8::new(0));
    let audit = Arc::new(Mutex::new(ResourceAudit::default()));
    let host = ResourceHost {
        policy: policy.clone(),
        directory: args
            .input
            .parent()
            .unwrap_or_else(|| Path::new(""))
            .to_path_buf(),
        files_requested: HashSet::new(),
        remaining_bytes: MAX_TOTAL_RESOURCE_BYTES,
        terminal: Arc::clone(&terminal),
        audit: Arc::clone(&audit),
        deadline,
    };
    let mut context = Context::new(Box::new(host));
    context.set_deadline(Some(deadline));
    context.set_show_messages(false);
    context.limits = Limits {
        max_resource_size: MAX_RESOURCE_BYTES as u64,
        max_embedded_size: MAX_TOTAL_RESOURCE_BYTES as u64,
        max_input_size: MAX_INPUT_BYTES,
        max_output_size: MAX_OUTPUT_BYTES,
        ..Limits::restricted()
    };
    let mut options = PipelineOptions::new(CompatMode::Pandoc3_14, to);
    options.from = Some(from.into());
    if args.to == Target::Html {
        if compatible {
            // The managed Pandoc 3.10 worker uses plain HTML for math by default.
            options.writer_options.html_math_method = HtmlMathMethod::PlainMath;
        } else {
            options.writer_options.template =
                weavon::compile_default_template("html5", 32).map_err(engine_error)?;
        }
    }
    if to == "plain" {
        options.writer_options.wrap_text = WrapOption::WrapNone;
    }
    let result = convert_bytes(input, Some("source"), &options, &mut context);
    let terminal = terminal.load(Ordering::Relaxed);
    if terminal == ResourceFailure::Denied as u8 {
        return Err(failure("reformat_native_resource_denied", "The converter requested a resource outside the admitted document directory or network policy", 4));
    }
    if terminal == ResourceFailure::Limit as u8 {
        return Err(failure(
            "reformat_native_resource_limit",
            "Document resources exceeded the file count or byte budget",
            4,
        ));
    }
    context.check_deadline().map_err(engine_error)?;
    let result = result.map_err(engine_error)?;
    weavon::ast::drop_deep(result.document);
    let checked_rtf = args.from == Source::Rtf
        && context
            .log()
            .iter()
            .any(|log| matches!(log, LogMessage::UnsupportedCodePage(_)));
    let stored_rtf = if checked_rtf {
        let body = fileforge_core::rtf::decode_stored_text(original_source)?;
        body.used_non_ascii_code_page_bytes.then_some(body.text)
    } else {
        None
    };
    let stored_rtf_text_only = stored_rtf.is_some();
    let mut bytes = if let Some(text) = stored_rtf {
        if to == "plain" {
            text.into_bytes()
        } else {
            let literal = plain_text::literal_markdown(&text)?;
            options.from = Some("markdown-raw_html-raw_tex".into());
            let stored = convert_bytes(literal.as_bytes(), Some("source"), &options, &mut context)
                .map_err(engine_error)?;
            weavon::ast::drop_deep(stored.document);
            stored.output.into_bytes()
        }
    } else {
        result.output.into_bytes()
    };
    context.check_deadline().map_err(engine_error)?;
    if args.to != Target::Docx && !bytes.is_empty() && !bytes.ends_with(b"\n") {
        bytes.push(b'\n');
    }
    if bytes.len() as u64 > MAX_OUTPUT_BYTES {
        return Err(failure(
            "reformat_output_limit",
            "Converted document exceeds output budget",
            2,
        ));
    }
    let audit = audit.lock().map_err(|_| {
        failure(
            "reformat_native_conversion_failed",
            "Cannot report local resource access",
            3,
        )
    })?;
    let mut output = NativeOutput {
        bytes,
        warnings: Vec::new(),
        losses: Vec::new(),
        diagnostics: Vec::new(),
        resource_reads: audit.read.iter().cloned().collect(),
        missing_resources: audit.missing.difference(&audit.read).cloned().collect(),
        stored_rtf_text_only,
    };
    if stored_rtf_text_only {
        let loss = json!({"code": "reformat_native_rtf_stored_text_only", "message": "The source code page was decoded by FileForge's RTF text reader. Only stored body text was carried over; formatting and non-body content were not reproduced."});
        output.warnings.push(loss.clone());
        output.losses.push(loss);
    }
    if args.from == Source::Docx {
        match fileforge_core::docx::has_vml_textbox_order_risk(original_source) {
            Ok(true) => {
                let loss = json!({"code": "reformat_native_vml_textbox_reading_order", "message": "A DOCX paragraph contains a legacy VML text box before ordinary text. The native reader may place the box text after the anchor text, unlike Pandoc 3.10."});
                output.warnings.push(loss.clone());
                output.losses.push(loss);
            }
            Ok(false) => {}
            Err(_) => output.warnings.push(json!({"code": "reformat_native_docx_reading_order_unchecked", "message": "FileForge could not complete the bounded DOCX text box reading-order check."})),
        }
        context.check_deadline().map_err(engine_error)?;
    }
    for log in context
        .log()
        .iter()
        .filter_map(conversion_message)
        .take(MAX_MESSAGES)
    {
        let (code, is_loss, message) = log;
        if checked_rtf && code == "reformat_native_rtf_code_page_degraded" {
            continue;
        }
        let payload = json!({"code": code, "message": message});
        if is_loss {
            output.losses.push(payload.clone());
        }
        output.warnings.push(payload);
    }
    output.diagnostics.extend(context.diagnostics().iter().take(MAX_MESSAGES).map(|item| json!({
        "code": item.code, "severity": item.severity.as_str(), "message": item.message.chars().take(512).collect::<String>()
    })));
    Ok(output)
}

fn conversion_message(log: &LogMessage) -> Option<(&'static str, bool, String)> {
    let (code, is_loss) = match log {
        LogMessage::CouldNotFetchResource(..) | LogMessage::CouldNotConvertImage(..) => {
            ("reformat_native_resource_unavailable", true)
        }
        LogMessage::CouldNotConvertTexMath(..) => ("reformat_native_math_degraded", true),
        LogMessage::MissingCharacter(..) => ("reformat_native_glyph_missing", true),
        LogMessage::UnsupportedCodePage(..) => ("reformat_native_rtf_code_page_degraded", true),
        LogMessage::SkippedContent(..)
        | LogMessage::IgnoredElement(..)
        | LogMessage::InlineNotRendered(..)
        | LogMessage::BlockNotRendered(..) => ("reformat_native_content_skipped", true),
        _ if log.level() == Verbosity::Warning => ("reformat_native_warning", false),
        _ => return None,
    };
    Some((code, is_loss, log.text().chars().take(512).collect()))
}
