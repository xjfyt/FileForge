//! Bounded random-access UTF-8 windows, not whole-file validation or snapshots.
use crate::{Diagnostic, Error, Policy, Report};
use serde::Serialize;
use std::{
    fs::{File, Metadata},
    io::{Read, Seek, SeekFrom},
    path::Path,
    time::Instant,
};
pub const DEFAULT_LENGTH: usize = 64 * 1024;
pub const MAX_LENGTH: usize = 1024 * 1024;
pub const MAX_JSON_BYTES: usize = 8 * 1024 * 1024;
#[derive(Debug, Serialize)]
pub struct Page {
    pub encoding: &'static str,
    pub validation_scope: &'static str,
    pub entire_source_validated: bool,
    pub source_size_bytes: u64,
    pub start_byte: u64,
    pub end_byte: u64,
    pub requested_length: usize,
    pub returned_source_bytes: usize,
    pub utf8_boundary_trimmed_bytes: usize,
    pub returned_text_bytes: usize,
    pub bytes_read_including_lookahead: usize,
    pub initial_bom_removed: bool,
    pub end_of_file: bool,
    pub next_offset: Option<u64>,
    pub source_window_sha256: String,
    pub text: String,
}
#[derive(Debug, Serialize)]
pub struct WindowReport {
    #[serde(flatten)]
    pub report: Report,
    pub page: Option<Page>,
}
fn invalid(message: &str) -> Error {
    Error {
        code: "invalid_text_window",
        message: message.into(),
        exit_code: 2,
    }
}
fn encoding() -> Error {
    Error { code: "unsupported_encoding", message: "Window start/content or required end-boundary context is not complete valid UTF-8; use the returned next_offset, not an arbitrary continuation-byte offset".into(), exit_code: 3 }
}
fn changed() -> Error {
    Error { code: "source_changed", message: "Source size or modification time changed during window read; no page emitted. Stable metadata is not proof of a snapshot".into(), exit_code: 1 }
}
fn unchanged(before: &Metadata, after: &Metadata) -> Result<(), Error> {
    if before.len() != after.len()
        || before.modified().map_err(Error::io)? != after.modified().map_err(Error::io)?
    {
        return Err(changed());
    }
    Ok(())
}
fn decode_window(
    raw: &[u8],
    requested: usize,
    offset: u64,
) -> Result<(String, usize, bool), Error> {
    let nominal = requested.min(raw.len());
    let end = match std::str::from_utf8(&raw[..nominal]) {
        Ok(_) => nominal,
        Err(e) if e.error_len().is_none() => {
            let start = e.valid_up_to();
            let width = match raw[start] {
                0xc2..=0xdf => 2,
                0xe0..=0xef => 3,
                0xf0..=0xf4 => 4,
                _ => return Err(encoding()),
            };
            // Validate the excluded trailing scalar with <=3 lookahead bytes;
            // a truncated EOF scalar must not masquerade as a successful page.
            let scalar = raw.get(start..start + width).ok_or_else(encoding)?;
            std::str::from_utf8(scalar).map_err(|_| encoding())?;
            start
        }
        Err(_) => return Err(encoding()),
    };
    let source = std::str::from_utf8(&raw[..end]).map_err(|_| encoding())?;
    let bom = offset == 0 && source.starts_with('\u{feff}');
    let text = if bom { &source[3..] } else { source };
    if text
        .chars()
        .any(|c| c.is_ascii_control() && !matches!(c, '\t' | '\n' | '\r'))
    {
        return Err(Error { code: "unsupported_text_control", message: "Text window rejects NUL and ASCII controls except TAB/CR/LF, including DEL; other Unicode is not sanitized".into(), exit_code: 3 });
    }
    Ok((text.into(), end, bom))
}
pub fn read(policy: &Policy, path: &Path, offset: u64, length: usize) -> WindowReport {
    read_opened(policy, path, offset, length, policy.open(path))
}
fn read_opened(
    policy: &Policy,
    path: &Path,
    offset: u64,
    length: usize,
    file: Result<File, Error>,
) -> WindowReport {
    let start = Instant::now();
    let mut report = Report::new(path);
    report.engine = "fileforge-text-window";
    report.fidelity = "local_utf8_window_not_whole_file_validation";
    let result = (|| {
        if !(4..=MAX_LENGTH).contains(&length) {
            return Err(invalid("Window length must be 4..1048576 bytes"));
        }
        let mut file = file?;
        let before = file.metadata().map_err(Error::io)?;
        let size = before.len();
        report.input.size_bytes = Some(size);
        if size > policy.max_bytes {
            return Err(Error::security(
                "Entire source size exceeds max_bytes, even for a small window",
            ));
        }
        if offset > size {
            return Err(invalid("Window offset exceeds observed source size"));
        }
        // Check before allocating and seeking. Never scan the skipped prefix.
        let count = (size - offset).min((length + 3) as u64) as usize;
        file.seek(SeekFrom::Start(offset)).map_err(Error::io)?;
        let mut raw = vec![0; count];
        while report.input.bytes_probed < count {
            match file.read(&mut raw[report.input.bytes_probed..]) {
                Ok(0) => return Err(changed()),
                Ok(n) => report.input.bytes_probed += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(Error::io(e)),
            }
        }
        unchanged(&before, &file.metadata().map_err(Error::io)?)?;
        let (text, consumed, bom) = decode_window(&raw, length, offset)?;
        let end = offset
            .checked_add(consumed as u64)
            .ok_or_else(|| invalid("Window end overflows byte offset"))?;
        let eof = end == size;
        // Deliberately do not set detected_format: a local window cannot classify
        // or validate the entire source file, even when its bytes look like UTF-8.
        report.input.evidence = Some("explicit_local_utf8_window_only");
        Ok(Page {
            encoding: "utf-8",
            validation_scope: "returned_window_and_required_trailing_scalar_context_only",
            entire_source_validated: false,
            source_size_bytes: size,
            start_byte: offset,
            end_byte: end,
            requested_length: length,
            returned_source_bytes: consumed,
            utf8_boundary_trimmed_bytes: length.min(raw.len()) - consumed,
            returned_text_bytes: text.len(),
            bytes_read_including_lookahead: raw.len(),
            initial_bom_removed: bom,
            end_of_file: eof,
            next_offset: (!eof).then_some(end),
            source_window_sha256: crate::sha256_bytes(&raw[..consumed]),
            text,
        })
    })();
    let page = match result {
        Ok(page) => {
            report.warnings.push(Diagnostic { code:"text_window_scope".into(), message:"Only this byte window and necessary UTF-8 end context are validated; unread bytes may be invalid, binary, private or malicious. Offsets count original physical bytes including BOM. Only offset zero removes one initial BOM. CR/LF/TAB remain unchanged; windows can split lines and CRLF. Boundary trimming may return fewer bytes. Use next_offset for continuation. Whole-file size still must satisfy max_bytes. Same-handle size/mtime checks detect some changes, not snapshots or consistency between requests; paths may be replaced and same-size edits can be missed. Window SHA-256 covers consumed source bytes including removed BOM, not file identity/authenticity. Not a privacy, prompt-injection or Unicode-sanitization boundary.".into() });
            Some(page)
        }
        Err(e) => {
            report.status = "failed";
            report.exit_code = e.exit_code;
            report.diagnostics.push(Diagnostic {
                code: e.code.into(),
                message: e.message,
            });
            None
        }
    };
    report.duration_ms = start.elapsed().as_millis();
    WindowReport { report, page }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn utf8_trimming_bom_and_invalid_boundaries() {
        for source in [
            "abc雪next",
            "ab😀next",
            "abcd雪",
            "\u{feff}雪x",
            "\u{feff}\u{feff}x",
        ] {
            let (text, n, bom) = decode_window(source.as_bytes(), 4, 0).unwrap();
            assert!(n <= 4 && n > 0);
            assert_eq!(text, if bom { &source[3..n] } else { &source[..n] });
            assert!(source.is_char_boundary(n));
        }
        assert_eq!(
            decode_window("\u{feff}".as_bytes(), 4, 3).unwrap().0,
            "\u{feff}"
        );
        for b in [
            b"abc\xe9".as_slice(),
            b"abc\xe9\x80",
            b"abc\xe9xx",
            b"\x80abc",
            b"\xc0\x80ab",
            b"\xed\xa0\x80a",
            b"a\0bc",
            b"a\x7fbc",
        ] {
            assert!(decode_window(b, 4, 0).is_err());
        }
        // Invalid bytes beyond the requested window are not validated or emitted.
        assert_eq!(decode_window(b"okay\xff", 4, 0).unwrap().0, "okay");
    }
    #[test]
    fn large_source_local_read_and_full_size_budget() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("source");
        let mut source = vec![b'x'; 5 * 1024 * 1024];
        source[..4].copy_from_slice(b"\xff\0\0\0");
        std::fs::write(&path, &source).unwrap();
        let policy = Policy::new(dir.path(), source.len() as u64).unwrap();
        let result = read(&policy, Path::new("source"), source.len() as u64 - 4, 4);
        assert_eq!(result.report.exit_code, 0);
        let page = result.page.unwrap();
        assert_eq!(page.text, "xxxx");
        assert!(page.end_of_file);
        assert_eq!(page.bytes_read_including_lookahead, 4);
        assert!(result.report.input.detected_format.is_none());
        let small = Policy::new(dir.path(), source.len() as u64 - 1).unwrap();
        assert_eq!(
            read(&small, Path::new("source"), source.len() as u64 - 4, 4)
                .report
                .exit_code,
            4
        );
        assert_eq!(
            read(&policy, Path::new("source"), u64::MAX, 4)
                .report
                .exit_code,
            2
        );
    }
    #[test]
    fn pagination_reconstructs_accepted_content_without_gaps() {
        let dir = tempfile::tempdir().unwrap();
        let source = "\u{feff}\u{feff}abc雪😀\r\n\tline\r尾";
        std::fs::write(dir.path().join("source"), source).unwrap();
        let policy = Policy::new(dir.path(), 1024).unwrap();
        let mut offset = 0;
        let mut actual = String::new();
        loop {
            let page = read(&policy, Path::new("source"), offset, 4).page.unwrap();
            actual.push_str(&page.text);
            assert!(page.bytes_read_including_lookahead <= 7);
            if let Some(next) = page.next_offset {
                assert!(next > offset);
                offset = next;
            } else {
                break;
            }
        }
        assert_eq!(actual, source.strip_prefix('\u{feff}').unwrap());
        let eof = read(&policy, Path::new("source"), source.len() as u64, 4)
            .page
            .unwrap();
        assert_eq!(eof.text, "");
        assert!(eof.end_of_file);
    }
    #[test]
    fn changed_metadata_is_rejected_and_length_bounds_hold() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s");
        std::fs::write(&path, "abcd").unwrap();
        let file = File::options().read(true).write(true).open(path).unwrap();
        let before = file.metadata().unwrap();
        unchanged(&before, &before).unwrap();
        file.set_modified(before.modified().unwrap() + std::time::Duration::from_secs(60))
            .unwrap();
        assert_eq!(
            unchanged(&before, &file.metadata().unwrap())
                .unwrap_err()
                .code,
            "source_changed"
        );
        file.set_len(5).unwrap();
        assert_eq!(
            unchanged(&before, &file.metadata().unwrap())
                .unwrap_err()
                .code,
            "source_changed"
        );
        let policy = Policy::new(dir.path(), 1024).unwrap();
        for length in [0, 3, MAX_LENGTH + 1, usize::MAX] {
            assert_eq!(read(&policy, Path::new("s"), 0, length).report.exit_code, 2);
        }
    }
}
