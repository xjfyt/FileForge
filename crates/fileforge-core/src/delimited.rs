//! Explicit-dialect, all-or-error UTF-8 CSV/TSV extraction. No output files.
use crate::{Diagnostic, Error, Format, Policy, Report};
use serde::Serialize;
use std::io::Read;
use std::path::Path;
use std::time::Instant;

pub const MAX_INPUT_BYTES: u64 = 4 * 1024 * 1024;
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
        match self {
            Self::Csv => b',',
            Self::Tsv => b'\t',
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Tsv => "tsv",
        }
    }
}
#[derive(Debug, Serialize)]
pub struct Table {
    pub format: Delimiter,
    pub encoding: &'static str,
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
fn parse(bytes: &[u8], format: Delimiter) -> Result<Table, Error> {
    let text = std::str::from_utf8(bytes).map_err(|_| Error {
        code: "unsupported_encoding",
        message: "Only valid UTF-8 is supported; no encoding guessing or replacement is performed"
            .into(),
        exit_code: 3,
    })?;
    let bytes = text.strip_prefix('\u{feff}').unwrap_or(text).as_bytes();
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
        } else if b == format.byte() {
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
        encoding: "utf-8",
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

pub(crate) fn extract_opened(
    policy: &Policy,
    path: &Path,
    format: Delimiter,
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
        let table = parse(&bytes, format)?;
        report.input.detected_format = Some(Format::Utf8Text);
        report.input.evidence = Some("explicit_dialect_full_utf8_parse");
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
