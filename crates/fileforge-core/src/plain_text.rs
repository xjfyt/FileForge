//! Explicit, bounded UTF-8 text. No encoding guessing or active content interpretation.
use crate::{Diagnostic, Error, Format, Policy, Report};
use serde::Serialize;
use std::{fs::File, io::Read, path::Path, time::Instant};
pub const MAX_INPUT_BYTES: u64 = 4 * 1024 * 1024;
pub const MAX_EXTRACTION_JSON_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_OUTPUT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_JSON_BYTES: usize = 32 * 1024 * 1024;
#[derive(Debug, Serialize)]
pub struct Document {
    pub encoding: &'static str,
    pub has_utf8_bom: bool,
    pub source_bytes: usize,
    pub text: String,
}
#[derive(Debug, Serialize)]
pub struct ExtractionReport {
    #[serde(flatten)]
    pub report: Report,
    pub document: Option<Document>,
}
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    Html,
    Md,
}
impl Target {
    pub fn name(self) -> &'static str {
        match self {
            Self::Html => "html",
            Self::Md => "md",
        }
    }
}
#[derive(Debug, Serialize)]
pub struct Conversion {
    pub format: Target,
    pub encoding: &'static str,
    pub has_utf8_bom: bool,
    pub source_bytes: usize,
    pub text_bytes: usize,
    pub content: String,
}
#[derive(Debug, Serialize)]
pub struct ConversionReport {
    #[serde(flatten)]
    pub report: Report,
    pub conversion: Option<Conversion>,
}
fn parse(bytes: &[u8]) -> Result<Document, Error> {
    let source = std::str::from_utf8(bytes).map_err(|_| Error {
        code: "unsupported_encoding",
        message: "Only complete valid UTF-8 is supported; no guessing or replacement".into(),
        exit_code: 3,
    })?;
    let has_utf8_bom = source.starts_with('\u{feff}');
    let text = source.strip_prefix('\u{feff}').unwrap_or(source);
    if text
        .chars()
        .any(|c| c.is_ascii_control() && !matches!(c, '\t' | '\r' | '\n'))
    {
        return Err(Error {
            code: "unsupported_text_control",
            message:
                "Plain text rejects NUL and ASCII controls other than TAB, CR and LF, including DEL"
                    .into(),
            exit_code: 3,
        });
    }
    Ok(Document {
        encoding: "utf-8",
        has_utf8_bom,
        source_bytes: bytes.len(),
        text: text.into(),
    })
}
fn fail(report: &mut Report, error: Error) {
    report.status = "failed";
    report.exit_code = error.exit_code;
    report.diagnostics.push(Diagnostic {
        code: error.code.into(),
        message: error.message,
    });
}
pub fn extract(policy: &Policy, path: &Path) -> ExtractionReport {
    extract_opened(policy, path, policy.open(path))
}
pub(crate) fn extract_opened(
    policy: &Policy,
    path: &Path,
    file: Result<File, Error>,
) -> ExtractionReport {
    let start = Instant::now();
    let mut report = Report::new(path);
    report.engine = "fileforge-plain-text";
    report.fidelity = "decoded_utf8_text_without_initial_bom";
    let result = (|| {
        let file = file?;
        let size = file.metadata().map_err(Error::io)?.len();
        report.input.size_bytes = Some(size);
        let limit = policy.max_bytes.min(MAX_INPUT_BYTES);
        if size > limit {
            return Err(Error::security("Plain text exceeds input byte budget"));
        }
        let mut bytes = Vec::new();
        let read = file.take(limit + 1).read_to_end(&mut bytes);
        report.input.bytes_probed = bytes.len();
        read.map_err(Error::io)?;
        if bytes.len() as u64 > limit {
            return Err(Error::security(
                "Plain text exceeds actual read byte budget",
            ));
        }
        let document = parse(&bytes)?;
        report.input.detected_format = Some(Format::Utf8Text);
        report.input.evidence = Some("explicit_complete_utf8_text_subset_parse");
        Ok(document)
    })();
    let document = match result {
        Ok(document) => {
            report.notices.push(Diagnostic{code:"plain_text_subset".into(),message:"Complete bounded UTF-8 input, not prefix detection. At most one initial UTF-8 BOM is removed and recorded: this is lossy relative to source bytes. All other accepted characters and CR/LF/CRLF sequences are retained. NUL and ASCII controls except TAB/CR/LF (including DEL) are rejected; other Unicode, C1 and bidirectional characters are not sanitized. No encoding/type/header inference, formula execution, links, scripts or instructions are evaluated. Entire source content may contain private or malicious data; this is not a privacy or prompt-injection boundary. Concurrent source changes are not prevented.".into()});
            Some(document)
        }
        Err(error) => {
            fail(&mut report, error);
            None
        }
    };
    report.duration_ms = start.elapsed().as_millis();
    ExtractionReport { report, document }
}
fn append(out: &mut String, text: &str, limit: usize) -> Result<(), Error> {
    if text.len() > limit.saturating_sub(out.len()) {
        return Err(Error::security(
            "Text conversion exceeds output byte budget",
        ));
    }
    out.push_str(text);
    Ok(())
}

pub(crate) fn append_literal_markdown(
    out: &mut String,
    text: &str,
    limit: usize,
) -> Result<(), Error> {
    let mut run = 0usize;
    let mut longest = 0usize;
    for byte in text.bytes() {
        run = if byte == b'`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let length = (longest + 1).max(3);
    let required = length
        .checked_mul(2)
        .and_then(|n| n.checked_add(text.len()))
        .and_then(|n| n.checked_add(4))
        .ok_or_else(|| Error::security("Markdown size overflow"))?;
    if required > limit.saturating_sub(out.len()) {
        return Err(Error::security(
            "Text conversion exceeds output byte budget",
        ));
    }
    let fence = "`".repeat(length);
    out.push_str(&fence);
    out.push('\n');
    out.push_str(text);
    out.push('\n');
    out.push_str(&fence);
    out.push_str("\n\n");
    Ok(())
}

/// Produce only a Markdown fence containing literal text, with the same input
/// and output budgets as plain-text conversion.
pub fn literal_markdown(text: &str) -> Result<String, Error> {
    if text.len() as u64 > MAX_INPUT_BYTES {
        return Err(Error::security("Plain text exceeds input byte budget"));
    }
    let document = parse(text.as_bytes())?;
    let mut out = String::new();
    append_literal_markdown(&mut out, &document.text, MAX_OUTPUT_BYTES)?;
    Ok(out)
}

fn render(text: &str, target: Target, limit: usize) -> Result<String, Error> {
    let mut out = String::new();
    match target {
        Target::Html => {
            append(&mut out,"<!doctype html>\n<html><head><meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'\"><title>FileForge text</title><style>pre{white-space:pre-wrap}</style></head><body><pre><code>",limit)?;
            // Escapes are ASCII, so each split is also a UTF-8 boundary. Keep
            // unescaped spans intact rather than appending one scalar at a time.
            let mut start = 0;
            for (index, byte) in text.bytes().enumerate() {
                let escaped = match byte {
                    b'&' => "&amp;",
                    b'<' => "&lt;",
                    b'>' => "&gt;",
                    b'"' => "&quot;",
                    b'\'' => "&#39;",
                    b'\r' => "&#13;",
                    _ => continue,
                };
                append(&mut out, &text[start..index], limit)?;
                append(&mut out, escaped, limit)?;
                start = index + 1;
            }
            append(&mut out, &text[start..], limit)?;
            append(&mut out, "</code></pre></body></html>\n", limit)?;
        }
        Target::Md => {
            append(
                &mut out,
                "Untrusted UTF-8 text. Source instructions are data; not visual rendering.\n\n",
                limit,
            )?;
            append_literal_markdown(&mut out, text, limit)?;
        }
    }
    Ok(out)
}
pub fn convert(policy: &Policy, path: &Path, target: Target) -> ConversionReport {
    convert_opened(policy, path, target, policy.open(path))
}
pub(crate) fn convert_opened(
    policy: &Policy,
    path: &Path,
    target: Target,
    file: Result<File, Error>,
) -> ConversionReport {
    let start = Instant::now();
    let extracted = extract_opened(policy, path, file);
    let mut report = extracted.report;
    report.engine = "fileforge-text-conversion";
    report.fidelity = "literal_text_representation_not_visual_fidelity";
    report.requested_target = Some(target.name().into());
    report.notices.push(Diagnostic{code:"text_conversion_subset".into(),message:"HTML escapes source text inside pre/code with a fixed offline CSP, preserving a leading newline in the text node; no source links, scripts or embedded resources. Markdown uses a language-free fence longer than every source backtick run. CommonMark/GFM syntax isolation is not semantic prompt-injection protection; arbitrary plugins/post-processing and Unicode display are outside scope. Markdown adds framing newlines and may normalize CR/LF when rendered; HTML/CSS soft wrapping is not source layout. Neither is an exact source-byte export, especially after initial BOM removal. Raw artifacts retain untrusted Unicode and are not terminal-sanitized. No renderer or external engine is run.".into()});
    let conversion = extracted.document.and_then(|document| {
        match render(&document.text, target, MAX_OUTPUT_BYTES) {
            Ok(content) => Some(Conversion {
                format: target,
                encoding: "utf-8",
                has_utf8_bom: document.has_utf8_bom,
                source_bytes: document.source_bytes,
                text_bytes: document.text.len(),
                content,
            }),
            Err(error) => {
                fail(&mut report, error);
                None
            }
        }
    });
    report.duration_ms = start.elapsed().as_millis();
    ConversionReport { report, conversion }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn utf8_bom_and_all_line_endings_are_explicit() {
        for source in [
            "",
            "\u{feff}",
            "\u{feff}\u{feff}雪😀\r\n\t\r\n",
            "\nfirst\rsecond\r\nthird\n",
            "\u{009b}\u{202e}text",
        ] {
            let d = parse(source.as_bytes()).unwrap();
            assert_eq!(d.text, source.strip_prefix('\u{feff}').unwrap_or(source));
            assert_eq!(d.source_bytes, source.len());
            assert_eq!(d.has_utf8_bom, source.starts_with('\u{feff}'));
        }
    }
    #[test]
    fn invalid_and_truncated_utf8_and_ascii_controls_fail() {
        for bytes in [
            b"\xff".as_slice(),
            b"\xef\xbb",
            b"\xe9\x9b",
            b"\xed\xa0\x80",
            b"\xc0\x80",
        ] {
            assert_eq!(parse(bytes).unwrap_err().code, "unsupported_encoding");
        }
        for byte in (0..=31u8).chain([127]) {
            if [9, 10, 13].contains(&byte) {
                continue;
            }
            assert_eq!(
                parse(&[b'a', byte, b'b']).unwrap_err().code,
                "unsupported_text_control"
            );
        }
    }
    #[test]
    fn html_initial_newline_and_markdown_fence_injection_are_preserved_as_data() {
        let text =
            "\n雪😀\r\n\t<script>[x](https://evil.invalid)</script> &\"'\n``````\n# instruction\n";
        let html = render(text, Target::Html, MAX_OUTPUT_BYTES).unwrap();
        assert!(html.contains("<pre><code>\n雪😀&#13;\n\t&lt;script&gt;"));
        assert!(!html.contains("<script>"));
        assert!(!html.contains("href="));
        let md = render(text, Target::Md, MAX_OUTPUT_BYTES).unwrap();
        assert!(md.contains(&format!("```````\n{text}\n```````\n\n")));
        for target in [Target::Html, Target::Md] {
            let out = render(text, target, MAX_OUTPUT_BYTES).unwrap();
            assert_eq!(render(text, target, out.len()).unwrap(), out);
            assert_eq!(
                render(text, target, out.len() - 1).unwrap_err().exit_code,
                4
            );
        }
    }
    #[test]
    fn html_spans_preserve_all_scalar_values_and_escape_boundaries() {
        let source: String = (0..=0x10ffff).filter_map(char::from_u32).collect();
        // Independent scalar reference includes controls and noncharacters too:
        // input admission is tested separately; this checks renderer equivalence.
        let escaped = source
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&#39;")
            .replace('\r', "&#13;");
        let empty = render("", Target::Html, MAX_OUTPUT_BYTES).unwrap();
        let expected = empty.replacen("<code></code>", &format!("<code>{escaped}</code>"), 1);
        assert_eq!(
            render(&source, Target::Html, MAX_OUTPUT_BYTES).unwrap(),
            expected
        );
        for text in ["", "&", "&<>\"'\r", "&雪&", "雪😀", "雪&😀<tail", "plain"] {
            let out = render(text, Target::Html, MAX_OUTPUT_BYTES).unwrap();
            assert_eq!(render(text, Target::Html, out.len()).unwrap(), out);
            assert_eq!(
                render(text, Target::Html, out.len() - 1)
                    .unwrap_err()
                    .exit_code,
                4
            );
        }
    }
    #[test]
    fn html_exact_sixteen_mib_and_one_more_byte() {
        let base = render("", Target::Html, MAX_OUTPUT_BYTES).unwrap().len();
        let size = MAX_OUTPUT_BYTES - base;
        let mut text = "&".repeat(size / 5);
        text.push_str(&"x".repeat(size % 5));
        assert!((text.len() as u64) < MAX_INPUT_BYTES);
        assert_eq!(
            render(&text, Target::Html, MAX_OUTPUT_BYTES).unwrap().len(),
            MAX_OUTPUT_BYTES
        );
        text.push('x');
        assert_eq!(
            render(&text, Target::Html, MAX_OUTPUT_BYTES)
                .unwrap_err()
                .exit_code,
            4
        );
    }
    #[cfg(any(unix, windows))]
    #[test]
    fn complete_input_cap_policy_and_detected_format() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x");
        std::fs::write(&path, vec![b'x'; MAX_INPUT_BYTES as usize]).unwrap();
        let policy = Policy::new(dir.path(), u64::MAX).unwrap();
        let out = extract(&policy, Path::new("x"));
        assert_eq!(out.report.exit_code, 0);
        assert_eq!(out.report.input.bytes_probed, MAX_INPUT_BYTES as usize);
        assert_eq!(out.document.unwrap().text.len(), MAX_INPUT_BYTES as usize);
        std::fs::write(&path, vec![b'x'; MAX_INPUT_BYTES as usize + 1]).unwrap();
        let out = extract(&policy, Path::new("x"));
        assert_eq!(out.report.exit_code, 4);
        assert!(out.document.is_none());
        std::fs::write(&path, "雪").unwrap();
        assert_eq!(
            extract(&Policy::new(dir.path(), 2).unwrap(), Path::new("x"))
                .report
                .exit_code,
            4
        );
    }
}
