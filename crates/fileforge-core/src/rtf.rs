//! Bounded RTF stored-text extraction.
//!
//! This reads the text a producer stored in a Rich Text Format stream: control
//! words decide structure, destinations that never carry body text are skipped,
//! and everything else accumulates as characters. It is not a layout engine, so
//! fonts, colours, tables, fields and embedded objects are reported as omitted
//! rather than reproduced.
use crate::textutil::{cp1252, decode_escaped_bytes, normalize_lines};
use crate::{Diagnostic, Error, Format, Policy, Report};
use encoding_rs::Encoding;
use std::borrow::Cow;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::time::Instant;

pub const MAX_INPUT_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_TEXT_CHARS: usize = 8 * 1024 * 1024;
pub const MAX_JSON_BYTES: usize = 32 * 1024 * 1024;
/// RTF nesting is shallow in practice; the limit stops brace bombs.
const MAX_GROUP_DEPTH: usize = 128;

fn invalid(message: impl Into<String>) -> Error {
    Error {
        code: "invalid_rtf",
        message: message.into(),
        exit_code: 2,
    }
}
fn unsupported(message: impl Into<String>) -> Error {
    Error {
        code: "unsupported_rtf",
        message: message.into(),
        exit_code: 3,
    }
}
fn budget() -> Error {
    Error {
        code: "security_rejected",
        message: "RTF extraction budget exceeded".into(),
        exit_code: 4,
    }
}

/// Groups introduced by these control words never contribute body text.
///
/// `\field` is deliberately absent: the field *result* group carries the text a
/// reader sees, and only the `{\*\fldinst ...}` instruction group is skipped.
const SKIP_DESTINATIONS: &[&str] = &[
    "fonttbl",
    "colortbl",
    "stylesheet",
    "info",
    "pict",
    "object",
    "objdata",
    "objclass",
    "objname",
    "header",
    "headerl",
    "headerr",
    "headerf",
    "footer",
    "footerl",
    "footerr",
    "footerf",
    "footnote",
    "annotation",
    "atnid",
    "atnauthor",
    "atnref",
    "listtable",
    "listoverridetable",
    "listpicture",
    "listtext",
    "rsidtbl",
    "generator",
    "themedata",
    "colorschememapping",
    "datastore",
    "latentstyles",
    "xmlnstbl",
    "mmathPr",
    "filetbl",
    "revtbl",
    "pn",
    "pntext",
    "fldinst",
    "bkmkstart",
    "bkmkend",
    "xe",
    "tc",
    "shpinst",
    "shprslt",
    "nonshppict",
    "blipuid",
    "sp",
    "sn",
    "sv",
];

/// Control words that stand for a single character instead of a run of text.
fn symbol_word(word: &[u8]) -> Option<char> {
    Some(match word {
        b"emdash" => '—',
        b"endash" => '–',
        b"bullet" => '•',
        b"lquote" => '‘',
        b"rquote" => '’',
        b"ldblquote" => '“',
        b"rdblquote" => '”',
        b"emspace" | b"enspace" | b"qmspace" => ' ',
        _ => return None,
    })
}

/// Control words that end the current line, cell or page.
fn break_word(word: &[u8]) -> Option<char> {
    Some(match word {
        b"par" | b"line" | b"sect" | b"page" | b"row" => '\n',
        b"tab" | b"cell" => '\t',
        _ => return None,
    })
}

fn ansi_encoding(code_page: i64) -> Option<&'static Encoding> {
    Some(match code_page {
        932 => encoding_rs::SHIFT_JIS,
        936 => encoding_rs::GBK,
        949 => encoding_rs::EUC_KR,
        950 => encoding_rs::BIG5,
        1250 => encoding_rs::WINDOWS_1250,
        1251 => encoding_rs::WINDOWS_1251,
        1252 => encoding_rs::WINDOWS_1252,
        1253 => encoding_rs::WINDOWS_1253,
        1254 => encoding_rs::WINDOWS_1254,
        1255 => encoding_rs::WINDOWS_1255,
        1256 => encoding_rs::WINDOWS_1256,
        1257 => encoding_rs::WINDOWS_1257,
        1258 => encoding_rs::WINDOWS_1258,
        54936 => encoding_rs::GB18030,
        65001 => encoding_rs::UTF_8,
        _ => return None,
    })
}

#[derive(Clone, Copy)]
struct TextSettings {
    encoding: Option<&'static Encoding>,
    /// Bytes to drop after a `\uN` escape, per `\ucN`.
    uc: usize,
}

struct Parser {
    scopes: Vec<TextSettings>,
    /// Group depth at which a skipped destination started.
    skip_at: Option<usize>,
    settings: TextSettings,
    pending_skip: usize,
    /// High half of a surrogate pair split across two `\uN` escapes.
    pending_high: Option<u16>,
    /// Escaped bytes and, with a declared encoding, adjacent literal bytes.
    bytes: Vec<u8>,
    out: String,
    /// Characters already emitted, so the text budget is checked in O(1).
    chars: usize,
    text_incomplete: bool,
    used_non_ascii_code_page_bytes: bool,
}

impl Parser {
    fn new() -> Self {
        Self {
            scopes: Vec::new(),
            skip_at: None,
            settings: TextSettings {
                encoding: None,
                uc: 1,
            },
            pending_skip: 0,
            pending_high: None,
            bytes: Vec::new(),
            out: String::new(),
            chars: 0,
            text_incomplete: false,
            used_non_ascii_code_page_bytes: false,
        }
    }

    fn skipping(&self) -> bool {
        self.skip_at.is_some()
    }

    fn flush(&mut self) {
        if self.bytes.is_empty() {
            return;
        }
        let decoded = match self.settings.encoding {
            Some(encoding) => {
                let (decoded, malformed) = encoding.decode_without_bom_handling(&self.bytes);
                self.text_incomplete |= malformed;
                self.used_non_ascii_code_page_bytes |=
                    !std::ptr::eq(encoding, encoding_rs::WINDOWS_1252) && !self.bytes.is_ascii();
                decoded
            }
            None => Cow::Owned(decode_escaped_bytes(&self.bytes)),
        };
        let available = MAX_TEXT_CHARS - self.chars;
        let mut chars = decoded.chars();
        for c in chars.by_ref().take(available) {
            self.out.push(c);
            self.chars += 1;
        }
        self.text_incomplete |= chars.next().is_some();
        self.bytes.clear();
    }

    fn emit(&mut self, c: char) {
        if self.chars >= MAX_TEXT_CHARS {
            self.text_incomplete = true;
            return;
        }
        self.chars += 1;
        self.out.push(c);
    }

    fn push_char(&mut self, c: char) {
        if self.pending_skip > 0 {
            self.pending_skip -= 1;
            return;
        }
        self.flush();
        self.emit(c);
    }

    fn push_byte(&mut self, byte: u8) -> Result<(), Error> {
        if self.pending_skip > 0 {
            self.pending_skip -= 1;
            return Ok(());
        }
        if self.bytes.len() == MAX_TEXT_CHARS {
            return Err(budget());
        }
        self.bytes.push(byte);
        Ok(())
    }

    fn push_literal_byte(&mut self, byte: u8) -> Result<(), Error> {
        if self.settings.encoding.is_some() {
            self.push_byte(byte)
        } else {
            self.push_char(cp1252(byte));
            Ok(())
        }
    }

    fn open(&mut self) -> Result<(), Error> {
        if self.scopes.len() == MAX_GROUP_DEPTH {
            return Err(budget());
        }
        self.flush();
        self.pending_skip = 0;
        self.scopes.push(self.settings);
        Ok(())
    }

    fn close(&mut self) {
        self.flush();
        self.pending_skip = 0;
        if self.skip_at == Some(self.scopes.len()) {
            self.skip_at = None;
        }
        if let Some(previous) = self.scopes.pop() {
            self.settings = previous;
        }
    }

    fn word(&mut self, word: &[u8], parameter: Option<i64>) {
        if self.skipping() {
            return;
        }
        if SKIP_DESTINATIONS.iter().any(|name| name.as_bytes() == word) {
            self.skip_at = Some(self.scopes.len());
            return;
        }
        if let Some(c) = break_word(word) {
            self.push_char(c);
            return;
        }
        if let Some(c) = symbol_word(word) {
            self.push_char(c);
            return;
        }
        match word {
            b"ansicpg" => {
                self.flush();
                self.settings.encoding = parameter.and_then(ansi_encoding);
                self.text_incomplete |= self.settings.encoding.is_none();
            }
            b"uc" => self.settings.uc = parameter.unwrap_or(1).clamp(0, 32) as usize,
            b"u" => {
                // Negative values wrap into the UTF-16 range.
                let raw = parameter.unwrap_or(0).clamp(-32768, 65535);
                let unit = if raw < 0 {
                    (raw + 65536) as u16
                } else {
                    raw as u16
                };
                self.flush();
                // A character outside the BMP is written as two escapes, one
                // per UTF-16 surrogate; carrying the high half over is the only
                // way to reproduce it.
                if let Some(high) = self.pending_high.take() {
                    if (0xdc00..=0xdfff).contains(&u32::from(unit)) {
                        let combined = 0x1_0000
                            + ((u32::from(high) - 0xd800) << 10)
                            + (u32::from(unit) - 0xdc00);
                        if let Some(character) = char::from_u32(combined) {
                            self.emit(character);
                            self.pending_skip = self.settings.uc;
                            return;
                        }
                    }
                    // A high half with no valid pair is a loss, not a character.
                    self.emit('\u{fffd}');
                }
                if (0xd800..=0xdbff).contains(&u32::from(unit)) {
                    self.pending_high = Some(unit);
                    self.pending_skip = self.settings.uc;
                    return;
                }
                match char::from_u32(u32::from(unit)) {
                    Some(character) => self.emit(character),
                    // A lone low surrogate cannot be represented as text.
                    None => self.emit('\u{fffd}'),
                }
                // The escape is followed by `uc` substitute characters that
                // approximate the code point for readers without Unicode.
                self.pending_skip = self.settings.uc;
            }
            _ => {}
        }
    }
}

/// Extract the text of `data`, which must start with an `{\rtf` group header.
fn rtf_text(data: &[u8]) -> Result<String, Error> {
    read_text(data, false).map(|body| body.text)
}

pub struct StoredText {
    pub text: String,
    /// Whether a declared non-default encoding interpreted non-ASCII body bytes.
    pub used_non_ascii_code_page_bytes: bool,
}

/// Decode the complete stored body from previously admitted RTF bytes.
/// Refuses unknown code pages, malformed characters and truncated text.
/// Formatting and non-body destinations are outside this representation.
pub fn decode_stored_text(data: &[u8]) -> Result<StoredText, Error> {
    if data.len() as u64 > MAX_INPUT_BYTES {
        return Err(budget());
    }
    read_text(data, true)
}

fn read_text(data: &[u8], complete: bool) -> Result<StoredText, Error> {
    if !data.starts_with(b"{\\rtf") {
        return Err(invalid(
            "Input does not begin with an RTF group header; a filename extension does not determine the format",
        ));
    }
    let mut parser = Parser::new();
    let mut i = 0usize;
    while i < data.len() {
        match data[i] {
            b'{' => {
                parser.open()?;
                i += 1;
            }
            b'}' => {
                parser.close();
                i += 1;
            }
            b'\\' => {
                i = control(data, i, &mut parser)?;
            }
            b'\r' | b'\n' => i += 1,
            byte => {
                if !parser.skipping() {
                    parser.push_literal_byte(byte)?;
                }
                i += 1;
            }
        }
    }
    // A high surrogate whose partner never arrived is a loss, and silently
    // dropping it would make the text look complete.
    if parser.pending_high.take().is_some() {
        parser.emit('\u{fffd}');
    }
    parser.flush();
    if !parser.scopes.is_empty() {
        return Err(invalid(
            "RTF group is not closed; the stream ends inside a brace",
        ));
    }
    if !complete && parser.out.trim().is_empty() {
        return Err(unsupported(
            "RTF stream contains no stored body text (drawing or object only)",
        ));
    }
    if complete && (parser.text_incomplete || parser.out.contains('\u{fffd}')) {
        return Err(unsupported("Cannot completely decode the RTF body text"));
    }
    Ok(StoredText {
        text: normalize_lines(&parser.out, false),
        used_non_ascii_code_page_bytes: parser.used_non_ascii_code_page_bytes,
    })
}

/// Consume one `\`-introduced token starting at `at`, returning the next index.
fn control(data: &[u8], at: usize, parser: &mut Parser) -> Result<usize, Error> {
    let mut i = at + 1;
    let Some(&first) = data.get(i) else {
        return Ok(i);
    };
    if first.is_ascii_alphabetic() {
        let start = i;
        while data.get(i).is_some_and(u8::is_ascii_alphabetic) {
            i += 1;
        }
        let word = &data[start..i];
        let mut parameter = None;
        let negative = data.get(i) == Some(&b'-');
        let mut digits = if negative { i + 1 } else { i };
        let digits_start = digits;
        while data.get(digits).is_some_and(u8::is_ascii_digit) {
            digits += 1;
        }
        if digits > digits_start {
            let mut value: i64 = 0;
            for byte in &data[digits_start..digits] {
                value = value
                    .saturating_mul(10)
                    .saturating_add(i64::from(byte - b'0'));
            }
            parameter = Some(if negative { -value } else { value });
            i = digits;
        } else if negative {
            // A lone `-` is not a parameter; leave it for the next token.
            i = digits_start - 1;
        }
        // A single trailing space is part of the control word syntax.
        if data.get(i) == Some(&b' ') {
            i += 1;
        }
        if word == b"bin" {
            // `\binN` is followed by N raw bytes that are never text.
            let count = parameter.unwrap_or(0).clamp(0, data.len() as i64) as usize;
            return Ok((i + count).min(data.len()));
        }
        parser.word(word, parameter);
        return Ok(i);
    }
    if first == b'\'' {
        let high = data.get(i + 1).and_then(|b| (*b as char).to_digit(16));
        let low = data.get(i + 2).and_then(|b| (*b as char).to_digit(16));
        if let (Some(high), Some(low)) = (high, low) {
            if !parser.skipping() {
                parser.push_byte((high as u8) << 4 | low as u8)?;
            }
            return Ok(i + 3);
        }
        return Err(invalid("RTF hexadecimal escape is truncated"));
    }
    i += 1;
    if parser.skipping() {
        return Ok(i);
    }
    match first {
        b'\\' | b'{' | b'}' => parser.push_literal_byte(first)?,
        b'~' => parser.push_char(' '),
        b'_' => parser.push_char('-'),
        b'-' => {}
        b'*' => parser.skip_at = Some(parser.scopes.len()),
        b'\n' | b'\r' => parser.push_char('\n'),
        _ => {}
    }
    Ok(i)
}

pub use crate::stored::{Document, ExtractionReport, Section};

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
    report.engine = "fileforge-rtf";
    report.fidelity = "stored_text_only_no_layout";
    let result = (|| {
        let file = file?;
        let size = file.metadata().map_err(Error::io)?.len();
        report.input.size_bytes = Some(size);
        let limit = policy.max_bytes.min(MAX_INPUT_BYTES);
        if size > limit {
            return Err(budget());
        }
        let mut bytes = Vec::new();
        let read = file.take(limit + 1).read_to_end(&mut bytes);
        report.input.bytes_probed = bytes.len();
        read.map_err(Error::io)?;
        if bytes.len() as u64 > limit {
            return Err(budget());
        }
        report.input.detected_format = Some(Format::Rtf);
        report.input.evidence = Some("rtf_control_word_stream");
        let text = rtf_text(&bytes)?;
        Ok(Document {
            format: "rtf",
            text: text.clone(),
            sections: vec![Section {
                name: "Body".into(),
                text,
            }],
        })
    })();
    let mut document = None;
    match result {
        Ok(parsed) => {
            report.status = "success";
            document = Some(parsed);
        }
        Err(error) => {
            report.status = "failed";
            report.exit_code = error.exit_code;
            report.diagnostics.push(Diagnostic {
                code: error.code.into(),
                message: error.message,
            });
        }
    }
    report.duration_ms = start.elapsed().as_millis();
    ExtractionReport { report, document }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str = "{\\rtf1\\ansi\\deff0 ";

    fn text(body: &str) -> String {
        let mut source = String::from(HEADER);
        source.push_str(body);
        source.push('}');
        rtf_text(source.as_bytes()).unwrap()
    }

    #[test]
    fn plain_text_and_paragraphs_are_read() {
        assert_eq!(text("hello\\par world"), "hello\nworld");
    }

    #[test]
    fn destinations_without_body_text_are_skipped() {
        let source = "{\\fonttbl{\\f0 Arial;}}{\\*\\generator Microsoft Word;}\\f0 Body";
        assert_eq!(text(source), "Body");
    }

    #[test]
    fn unicode_escapes_drop_their_substitute() {
        // \u20320 with the default \uc1 skips one following character.
        assert_eq!(text("\\u20320?\\u22909?"), "你好");
    }

    #[test]
    fn unicode_escape_skip_count_is_configurable() {
        assert_eq!(text("\\uc2\\u20320!!x"), "你x");
    }

    #[test]
    fn surrogate_pairs_across_two_escapes_become_one_character() {
        // U+1F600 is written by Word as D83D DE00, one escape per half.
        assert_eq!(text("\\u-10179?\\u-8704?"), "😀");
        // A half without its partner is a loss, never silently dropped text.
        assert_eq!(text("\\u-10179?"), "\u{fffd}");
        assert_eq!(text("\\u-8704?"), "\u{fffd}");
    }

    #[test]
    fn hexadecimal_escapes_decode_as_a_run() {
        assert_eq!(text("caf\\'e9"), "café");
        assert_eq!(text("\\'e4\\'b8\\'ad"), "中");
    }

    #[test]
    fn declared_chinese_code_pages_decode_raw_and_escaped_bytes() {
        assert_eq!(text(r"\ansicpg936 \'d6\'d0\'ce\'c4"), "中文");
        assert_eq!(text(r"\ansicpg950 \'a4\'a4\'a4\'e5"), "中文");
        assert_eq!(
            rtf_text(b"{\\rtf1\\ansi\\ansicpg936 \\'d6\xd0\xce\\'c4}").unwrap(),
            "中文"
        );
    }

    #[test]
    fn groups_restore_encoding_and_unicode_fallback_count() {
        assert_eq!(
            text(r"\ansicpg936 \'d6\'d0{\ansicpg950\uc2 \'a4\'e5\u22909\'a6\'6e}\u20320?\'ce\'c4"),
            "中文好你文"
        );
        assert_eq!(text(r"\ansicpg936 \'d6"), "\u{fffd}");
    }

    #[test]
    fn field_result_is_kept_and_instruction_dropped() {
        let source = "{\\field{\\*\\fldinst HYPERLINK \"http://x\"}{\\fldrslt Link}}";
        assert_eq!(text(source), "Link");
    }

    #[test]
    fn binary_payload_is_not_read_as_text() {
        assert_eq!(text("A\\bin3 xyzB"), "AB");
    }

    #[test]
    fn unterminated_brace_is_rejected() {
        let error = rtf_text(b"{\\rtf1\\ansi\\u12").unwrap_err();
        assert_eq!(error.code, "invalid_rtf");
    }

    #[test]
    fn non_rtf_input_is_not_guessed() {
        assert_eq!(rtf_text(b"hello").unwrap_err().code, "invalid_rtf");
    }
}
