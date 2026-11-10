//! Explicit-dialect, all-or-error CSV/TSV extraction. UTF-8 by default.
use crate::{Diagnostic, Error, Format, Policy, Report};
use encoding_rs::DecoderResult;
use serde::Serialize;
use std::borrow::Cow;
use std::io::Read;
use std::path::Path;
use std::time::Instant;

pub const MAX_INPUT_BYTES: u64 = 4 * 1024 * 1024;
pub const MAX_DECODED_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_JSON_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_ROWS: usize = 10_000;
pub const MAX_COLUMNS: usize = 256;
pub const MAX_FIELD_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Delimiter {
    Csv,
    Tsv,
}
impl Delimiter {
    pub(crate) fn byte(self) -> u8 {
        self.separator().byte()
    }
    fn separator(self) -> Separator {
        match self {
            Self::Csv => Separator::Comma,
            Self::Tsv => Separator::Tab,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Tsv => "tsv",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Encoding {
    #[default]
    Utf8,
    Utf16Le,
    Utf16Be,
    Gbk,
    Gb18030,
}

impl Encoding {
    pub fn name(self) -> &'static str {
        match self {
            Self::Utf8 => "utf-8",
            Self::Utf16Le => "utf-16le",
            Self::Utf16Be => "utf-16be",
            Self::Gbk => "gbk",
            Self::Gb18030 => "gb18030",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Separator {
    Comma,
    Semicolon,
    Tab,
    Pipe,
}

impl Separator {
    fn byte(self) -> u8 {
        match self {
            Self::Comma => b',',
            Self::Semicolon => b';',
            Self::Tab => b'\t',
            Self::Pipe => b'|',
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ExtractOptions {
    pub encoding: Encoding,
    pub delimiter: Option<Separator>,
}

#[derive(Debug, Serialize)]
pub struct Table {
    pub format: Delimiter,
    pub encoding: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delimiter: Option<Separator>,
    pub row_count: usize,
    pub column_count: usize,
    pub rows: Vec<Vec<String>>,
}
#[derive(Debug, Serialize)]
pub struct ExtractionReport {
    #[serde(flatten)]
    pub report: Report,
    pub table: Option<Table>,
}
fn invalid(message: impl Into<String>) -> Error {
    Error {
        code: "invalid_delimited_text",
        message: message.into(),
        exit_code: 2,
    }
}

fn encoding_error(encoding: Encoding) -> Error {
    let message = if encoding == Encoding::Utf8 {
        "Only valid UTF-8 is supported; no encoding guessing or replacement is performed".into()
    } else {
        format!(
            "Input does not match the declared {} encoding",
            encoding.name()
        )
    };
    Error {
        code: "unsupported_encoding",
        message,
        exit_code: 3,
    }
}

fn decode(bytes: &[u8], encoding: Encoding) -> Result<Cow<'_, str>, Error> {
    let (codec, utf16_bom) = match encoding {
        Encoding::Utf8 => {
            let text = std::str::from_utf8(bytes).map_err(|_| encoding_error(encoding))?;
            return Ok(Cow::Borrowed(text.strip_prefix('\u{feff}').unwrap_or(text)));
        }
        Encoding::Utf16Le => (encoding_rs::UTF_16LE, Some([0xff, 0xfe])),
        Encoding::Utf16Be => (encoding_rs::UTF_16BE, Some([0xfe, 0xff])),
        Encoding::Gbk => (encoding_rs::GBK, None),
        Encoding::Gb18030 => (encoding_rs::GB18030, None),
    };
    let bytes = if let Some(bom) = utf16_bom {
        if bytes.starts_with(&[bom[1], bom[0]]) {
            return Err(encoding_error(encoding));
        }
        bytes.strip_prefix(bom.as_slice()).unwrap_or(bytes)
    } else {
        // A UTF-8 BOM prefix can also begin a valid GBK character sequence.
        bytes
    };
    if encoding == Encoding::Gbk {
        // The library's web-compatible GBK decoder also accepts GB18030's
        // four-byte sequences. A digit after a lead byte starts such a sequence.
        let mut iter = bytes.iter().copied();
        while let Some(byte) = iter.next() {
            if (0x81..=0xfe).contains(&byte)
                && iter.next().is_some_and(|trail| trail.is_ascii_digit())
            {
                return Err(encoding_error(encoding));
            }
        }
    }
    let budget = || Error::security("delimited input exceeds decoded UTF-8 byte budget");
    let mut decoder = codec.new_decoder_without_bom_handling();
    // One Unicode scalar of slack lets the decoder finish at the exact limit.
    let capacity = decoder
        .max_utf8_buffer_length_without_replacement(bytes.len())
        .ok_or_else(budget)?
        .min(MAX_DECODED_BYTES + 4);
    let mut text = String::with_capacity(capacity);
    let (result, _) = decoder.decode_to_string_without_replacement(bytes, &mut text, true);
    match result {
        DecoderResult::InputEmpty if text.len() <= MAX_DECODED_BYTES => Ok(Cow::Owned(text)),
        DecoderResult::InputEmpty | DecoderResult::OutputFull => Err(budget()),
        DecoderResult::Malformed(..) => Err(encoding_error(encoding)),
    }
}
fn push_field(row: &mut Vec<String>, field: &mut Vec<u8>) -> Result<(), Error> {
    if row.len() >= MAX_COLUMNS {
        return Err(Error::security("delimited input exceeds column budget"));
    }
    row.push(String::from_utf8(std::mem::take(field)).map_err(|_| invalid("invalid UTF-8 field"))?);
    Ok(())
}
fn push_row(rows: &mut Vec<Vec<String>>, row: &mut Vec<String>) -> Result<(), Error> {
    if rows.len() >= MAX_ROWS {
        return Err(Error::security("delimited input exceeds row budget"));
    }
    rows.push(std::mem::take(row));
    Ok(())
}
fn parse_with_options(
    bytes: &[u8],
    format: Delimiter,
    options: ExtractOptions,
) -> Result<Table, Error> {
    let text = decode(bytes, options.encoding)?;
    let bytes = text.as_bytes();
    let separator = options.delimiter.unwrap_or(format.separator());
    let delimiter = separator.byte();
    if bytes.contains(&0) {
        return Err(invalid("NUL bytes are not accepted as delimited text"));
    }
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = Vec::new();
    let mut quoted = false;
    let mut closed = false;
    let mut field_started = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if quoted {
            if b == b'"' {
                if bytes.get(i + 1) == Some(&b'"') {
                    field.push(b'"');
                    i += 1;
                } else {
                    quoted = false;
                    closed = true;
                }
            } else {
                field.push(b);
            }
        } else if b == delimiter {
            push_field(&mut row, &mut field)?;
            closed = false;
            field_started = false;
        } else if b == b'\n' || b == b'\r' {
            if b == b'\r' {
                if bytes.get(i + 1) != Some(&b'\n') {
                    return Err(invalid(
                        "Bare CR outside quotes is unsupported; use LF or CRLF",
                    ));
                }
                i += 1;
            }
            push_field(&mut row, &mut field)?;
            push_row(&mut rows, &mut row)?;
            closed = false;
            field_started = false;
        } else if closed {
            return Err(invalid(
                "Only delimiter, record end or EOF may follow a closing quote",
            ));
        } else if b == b'"' {
            if field_started {
                return Err(invalid("Quote inside an unquoted field"));
            }
            quoted = true;
            field_started = true;
        } else {
            field.push(b);
            field_started = true;
        }
        if field.len() > MAX_FIELD_BYTES {
            return Err(Error::security(
                "delimited input exceeds decoded field byte budget",
            ));
        }
        i += 1;
    }
    if quoted {
        return Err(invalid("Unterminated quoted field"));
    }
    if field_started || closed || !row.is_empty() {
        push_field(&mut row, &mut field)?;
        push_row(&mut rows, &mut row)?;
    }
    Ok(Table {
        format,
        encoding: options.encoding.name(),
        delimiter: (options.delimiter.is_some() || options.encoding != Encoding::Utf8)
            .then_some(separator),
        row_count: rows.len(),
        column_count: rows.iter().map(Vec::len).max().unwrap_or(0),
        rows,
    })
}
/// Read from the confined Policy handle. Reject oversized metadata and read at
/// most min(policy budget, hard cap) + 1 bytes to detect growth/overflow at EOF.
/// All cells are strings, including the first row; no schema/header inference.
pub fn extract(policy: &Policy, path: &Path, format: Delimiter) -> ExtractionReport {
    extract_opened(policy, path, format, policy.open(path))
}

/// Read using a caller-selected encoding and optional separator override.
pub fn extract_with_options(
    policy: &Policy,
    path: &Path,
    format: Delimiter,
    options: ExtractOptions,
) -> ExtractionReport {
    extract_opened_with_options(policy, path, format, options, policy.open(path))
}

pub(crate) fn extract_opened(
    policy: &Policy,
    path: &Path,
    format: Delimiter,
    file: Result<std::fs::File, Error>,
) -> ExtractionReport {
    extract_opened_with_options(policy, path, format, ExtractOptions::default(), file)
}

fn extract_opened_with_options(
    policy: &Policy,
    path: &Path,
    format: Delimiter,
    options: ExtractOptions,
    file: Result<std::fs::File, Error>,
) -> ExtractionReport {
    let start = Instant::now();
    let mut report = Report::new(path);
    report.engine = "fileforge-delimited";
    let result = (|| {
        let file = file?;
        let size = file.metadata().map_err(Error::io)?.len();
        report.input.size_bytes = Some(size);
        let limit = policy.max_bytes.min(MAX_INPUT_BYTES);
        if size > limit {
            return Err(Error::security("delimited input exceeds input byte budget"));
        }
        let mut bytes = Vec::new();
        let read = file.take(limit + 1).read_to_end(&mut bytes);
        report.input.bytes_probed = bytes.len();
        read.map_err(Error::io)?;
        if bytes.len() as u64 > limit {
            return Err(Error::security(
                "delimited input exceeds actual read byte budget",
            ));
        }
        let table = parse_with_options(&bytes, format, options)?;
        if options.encoding == Encoding::Utf8 {
            report.input.detected_format = Some(Format::Utf8Text);
            report.input.evidence = Some("explicit_dialect_full_utf8_parse");
        } else {
            report.input.evidence = Some("explicit_dialect_full_declared_encoding_parse");
        }
        Ok(table)
    })();
    let table = match result {
        Ok(table) => Some(table),
        Err(error) => {
            report.status = "failed";
            report.exit_code = error.exit_code;
            report.diagnostics.push(Diagnostic {
                code: error.code.into(),
                message: error.message,
            });
            None
        }
    };
    report.duration_ms = start.elapsed().as_millis();
    ExtractionReport { report, table }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(bytes: &[u8], format: Delimiter) -> Result<Table, Error> {
        parse_with_options(bytes, format, ExtractOptions::default())
    }
    #[test]
    fn quoting_bom_and_unicode() {
        let t = parse(
            "\u{feff}name,note\r\n雪,\"a,\"\"b\"\"\r\nc\"\r\n".as_bytes(),
            Delimiter::Csv,
        )
        .unwrap();
        assert_eq!(
            t.rows,
            vec![vec!["name", "note"], vec!["雪", "a,\"b\"\r\nc"]]
        );
        assert_eq!((t.row_count, t.column_count), (2, 2));
        assert_eq!(
            parse(b"a\tb\n1\t2", Delimiter::Tsv).unwrap().rows[1],
            ["1", "2"]
        );
    }

    #[test]
    fn utf16_honors_endianness_and_the_declared_separator() {
        let input = "\u{feff}name;note\r\n雪;\"a;\"\"b\"\"\r\n😀\"";
        for encoding in [Encoding::Utf16Le, Encoding::Utf16Be] {
            let bytes: Vec<u8> = input
                .encode_utf16()
                .flat_map(|unit| match encoding {
                    Encoding::Utf16Le => unit.to_le_bytes(),
                    _ => unit.to_be_bytes(),
                })
                .collect();
            let table = parse_with_options(
                &bytes,
                Delimiter::Csv,
                ExtractOptions {
                    encoding,
                    delimiter: Some(Separator::Semicolon),
                },
            )
            .unwrap();
            assert_eq!(table.encoding, encoding.name());
            assert_eq!(table.delimiter, Some(Separator::Semicolon));
            assert_eq!(table.rows, [["name", "note"], ["雪", "a;\"b\"\r\n😀"]]);
        }
        assert_eq!(decode(b"A\0,\0B\0", Encoding::Utf16Le).unwrap(), "A,B");
        assert_eq!(
            decode(b"\xfe\xff\xfe\xff\0A", Encoding::Utf16Be).unwrap(),
            "\u{feff}A"
        );
    }

    #[test]
    fn gbk_and_gb18030_keep_legacy_fields_and_four_byte_sequences_distinct() {
        let gbk = parse_with_options(
            b"\xd6\xd0\xce\xc4|\"a|b\"",
            Delimiter::Csv,
            ExtractOptions {
                encoding: Encoding::Gbk,
                delimiter: Some(Separator::Pipe),
            },
        )
        .unwrap();
        assert_eq!(gbk.rows, [["中文", "a|b"]]);
        assert_eq!(gbk.encoding, "gbk");
        assert_eq!(decode(b"\xef\xbb\xbf\xa1", Encoding::Gbk).unwrap(), "锘俊");
        let bytes = b"\x94\x39\xfc\x36\t\xd6\xd0";
        let gb18030 = parse_with_options(
            bytes,
            Delimiter::Tsv,
            ExtractOptions {
                encoding: Encoding::Gb18030,
                delimiter: None,
            },
        )
        .unwrap();
        assert_eq!(gb18030.rows, [["😀", "中"]]);
        assert_eq!(gb18030.delimiter, Some(Separator::Tab));
        assert_eq!(
            decode(bytes, Encoding::Gbk).unwrap_err().code,
            "unsupported_encoding"
        );
    }

    #[test]
    fn separators_can_override_either_default_and_default_json_is_stable() {
        let table = parse(b"a,b", Delimiter::Csv).unwrap();
        assert_eq!(
            serde_json::to_value(table).unwrap(),
            serde_json::json!({
                "format": "csv", "encoding": "utf-8", "row_count": 1,
                "column_count": 2, "rows": [["a", "b"]]
            })
        );
        for (format, separator, bytes) in [
            (Delimiter::Csv, Separator::Tab, b"a\tb"),
            (Delimiter::Tsv, Separator::Comma, b"a,b"),
        ] {
            let table = parse_with_options(
                bytes,
                format,
                ExtractOptions {
                    delimiter: Some(separator),
                    ..ExtractOptions::default()
                },
            )
            .unwrap();
            assert_eq!(table.rows, [["a", "b"]]);
            assert_eq!(table.delimiter, Some(separator));
        }
    }

    #[test]
    fn explicit_decoders_reject_malformed_bytes_and_mismatched_boms() {
        for (encoding, bytes) in [
            (Encoding::Utf16Le, b"A".as_slice()),
            (Encoding::Utf16Le, b"\x00\xd8"),
            (Encoding::Utf16Be, b"\xdc\x00"),
            (Encoding::Utf16Le, b"\xfe\xff\0A"),
            (Encoding::Utf16Be, b"\xff\xfeA\0"),
            (Encoding::Gbk, b"\x81\x22"),
            (Encoding::Gb18030, b"\x94\x39\xfc"),
        ] {
            assert_eq!(
                decode(bytes, encoding).unwrap_err().code,
                "unsupported_encoding"
            );
        }
        let options = ExtractOptions {
            encoding: Encoding::Utf16Le,
            delimiter: None,
        };
        assert_eq!(
            parse_with_options(b"A\0\0\0", Delimiter::Csv, options)
                .unwrap_err()
                .code,
            "invalid_delimited_text"
        );
        assert_eq!(
            parse_with_options(b"\"\0A\0", Delimiter::Csv, options)
                .unwrap_err()
                .code,
            "invalid_delimited_text"
        );
    }

    #[test]
    fn decoded_expansion_budget_has_an_exact_boundary() {
        // Windows GBK's one-byte euro maps to three UTF-8 bytes.
        let mut bytes = vec![0x80; MAX_DECODED_BYTES / 3];
        bytes.extend(std::iter::repeat_n(b'a', MAX_DECODED_BYTES % 3));
        assert!(bytes.len() < MAX_INPUT_BYTES as usize);
        assert_eq!(
            decode(&bytes, Encoding::Gbk).unwrap().len(),
            MAX_DECODED_BYTES
        );
        bytes.push(b'a');
        let error = decode(&bytes, Encoding::Gbk).unwrap_err();
        assert_eq!(error.code, "security_rejected");
        assert!(error.message.contains("decoded UTF-8 byte budget"));
    }
    #[test]
    fn empty_and_trailing_cells() {
        for (input, expected) in [
            ("", vec![]),
            ("\n", vec![vec![""]]),
            ("\"\"", vec![vec![""]]),
            (",", vec![vec!["", ""]]),
            ("a,\n", vec![vec!["a", ""]]),
            ("a\n\n", vec![vec!["a"], vec![""]]),
        ] {
            assert_eq!(
                parse(input.as_bytes(), Delimiter::Csv).unwrap().rows,
                expected
            );
        }
    }
    #[test]
    fn strings_are_not_coerced_or_sanitized() {
        let t = parse(b"=1+1,+cmd,-1,@x,001,  spaced  ,\x1b", Delimiter::Csv).unwrap();
        assert_eq!(
            t.rows[0],
            ["=1+1", "+cmd", "-1", "@x", "001", "  spaced  ", "\u{1b}"]
        );
    }
    #[test]
    fn ragged_rows_are_preserved() {
        let t = parse(b"a,b\nc\nd,e,f", Delimiter::Csv).unwrap();
        assert_eq!(t.rows.iter().map(Vec::len).collect::<Vec<_>>(), [2, 1, 3]);
        assert_eq!(t.column_count, 3);
    }
    #[test]
    fn strict_errors() {
        for input in [b"a\"b".as_slice(), b"\"a", b"\"a\"x", b"a\rb", b"a\0"] {
            assert_eq!(
                parse(input, Delimiter::Csv).unwrap_err().code,
                "invalid_delimited_text"
            );
        }
        assert_eq!(
            parse(b"\xff", Delimiter::Csv).unwrap_err().code,
            "unsupported_encoding"
        );
    }
    #[test]
    fn every_limit_is_inclusive() {
        for (at, over) in [
            ("x".repeat(MAX_FIELD_BYTES), "x".repeat(MAX_FIELD_BYTES + 1)),
            (",".repeat(MAX_COLUMNS - 1), ",".repeat(MAX_COLUMNS)),
            ("\n".repeat(MAX_ROWS), "\n".repeat(MAX_ROWS + 1)),
        ] {
            assert!(parse(at.as_bytes(), Delimiter::Csv).is_ok());
            assert_eq!(
                parse(over.as_bytes(), Delimiter::Csv).unwrap_err().code,
                "security_rejected"
            );
        }
        assert!(parse(
            "雪".repeat(MAX_FIELD_BYTES / 3 + 1).as_bytes(),
            Delimiter::Csv
        )
        .is_err());
    }
    #[cfg(any(unix, windows))]
    #[test]
    fn hard_input_limit_cannot_be_raised_by_policy() {
        let dir = tempfile::tempdir().unwrap();
        let mut bytes = format!("{}\n", "x".repeat(MAX_FIELD_BYTES - 1))
            .repeat(64)
            .into_bytes();
        assert_eq!(bytes.len() as u64, MAX_INPUT_BYTES);
        std::fs::write(dir.path().join("x"), &bytes).unwrap();
        let policy = Policy::new(dir.path(), u64::MAX).unwrap();
        assert!(extract(&policy, Path::new("x"), Delimiter::Csv)
            .table
            .is_some());
        bytes.push(b'x');
        std::fs::write(dir.path().join("x"), bytes).unwrap();
        let report = extract(&policy, Path::new("x"), Delimiter::Csv);
        assert_eq!(report.report.exit_code, 4);
        assert!(report.table.is_none());
        assert_eq!(report.report.input.bytes_probed, 0);
    }
    #[cfg(any(unix, windows))]
    #[test]
    fn policy_and_input_boundaries() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("x"), b"a,b").unwrap();
        let policy = Policy::new(dir.path(), 3).unwrap();
        assert!(extract(&policy, Path::new("x"), Delimiter::Csv)
            .table
            .is_some());
        let policy = Policy::new(dir.path(), 2).unwrap();
        let r = extract(&policy, Path::new("x"), Delimiter::Csv);
        assert!(r.table.is_none());
        assert_eq!(r.report.exit_code, 4);
        assert_eq!(
            extract(&policy, Path::new("../x"), Delimiter::Csv)
                .report
                .exit_code,
            4
        );
    }
}
