//! Bounded streaming literal UTF-8 search. No regex, whole-file buffer or snapshot.
use crate::{Diagnostic, Error, Policy, Report};
use serde::Serialize;
use std::{
    fs::Metadata,
    io::{Read, Seek, SeekFrom},
    path::Path,
    time::Instant,
};
pub const DEFAULT_SCAN_BYTES: u64 = 4 * 1024 * 1024;
pub const MAX_SCAN_BYTES: u64 = 16 * 1024 * 1024;
pub const MAX_LITERAL_BYTES: usize = 4096;
pub const DEFAULT_RESULTS: usize = 100;
pub const MAX_RESULTS: usize = 1000;
pub const CHUNK_BYTES: usize = 64 * 1024;
pub const MAX_JSON_BYTES: usize = 1024 * 1024;
#[derive(Debug, Serialize, PartialEq)]
pub struct Match {
    pub start_byte: u64,
    pub end_byte: u64,
}
#[derive(Debug, Serialize)]
pub struct Search {
    pub literal_utf8_bytes: usize,
    pub matching: &'static str,
    pub entire_source_validated: bool,
    pub source_size_bytes: u64,
    pub start_byte: u64,
    pub end_byte: u64,
    pub requested_scan_bytes: u64,
    pub scanned_source_bytes: u64,
    pub utf8_boundary_trimmed_bytes: usize,
    pub bytes_read_including_lookahead: usize,
    pub end_of_file: bool,
    pub next_offset: Option<u64>,
    pub result_limit: usize,
    pub total_matches_in_scan: u64,
    pub results_truncated: bool,
    pub first_omitted_match_start: Option<u64>,
    pub matches: Vec<Match>,
}
#[derive(Debug, Serialize)]
pub struct SearchReport {
    #[serde(flatten)]
    pub report: Report,
    pub search: Option<Search>,
}
fn invalid(message: &str) -> Error {
    Error {
        code: "invalid_text_search",
        message: message.into(),
        exit_code: 2,
    }
}
fn encoding() -> Error {
    Error {
        code: "unsupported_encoding",
        message:
            "Search start/range or required trailing-scalar context is not complete valid UTF-8"
                .into(),
        exit_code: 3,
    }
}
fn changed() -> Error {
    Error {code:"source_changed",message:"Source size or modification time changed during search, or expected bytes disappeared; no results emitted. Stable metadata is not a snapshot guarantee".into(),exit_code:1}
}
fn controls(text: &str) -> Result<(), Error> {
    if text
        .chars()
        .any(|c| c.is_ascii_control() && !matches!(c, '\t' | '\r' | '\n'))
    {
        return Err(Error {code:"unsupported_text_control",message:"Literal search rejects NUL and ASCII controls except TAB/CR/LF, including DEL; other Unicode is not sanitized".into(),exit_code:3});
    }
    Ok(())
}
fn unchanged(a: &Metadata, b: &Metadata) -> Result<(), Error> {
    if a.len() != b.len() || a.modified().map_err(Error::io)? != b.modified().map_err(Error::io)? {
        Err(changed())
    } else {
        Ok(())
    }
}
fn read_exact_count(file: &mut impl Read, buf: &mut [u8], count: &mut usize) -> Result<(), Error> {
    let mut used = 0;
    while used < buf.len() {
        match file.read(&mut buf[used..]) {
            Ok(0) => return Err(changed()),
            Ok(n) => {
                used += n;
                *count += n;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(Error::io(e)),
        }
    }
    Ok(())
}
struct Matcher<'a> {
    #[cfg(test)]
    steps: usize,
    needle: &'a [u8],
    prefix: Vec<usize>,
    state: usize,
    processed: u64,
    start: u64,
    result_limit: usize,
    total: u64,
    first_omitted: Option<u64>,
    matches: Vec<Match>,
}
impl<'a> Matcher<'a> {
    fn new(needle: &'a [u8], start: u64, result_limit: usize) -> Self {
        let mut prefix = vec![0; needle.len()];
        let mut k = 0;
        for i in 1..needle.len() {
            while k > 0 && needle[i] != needle[k] {
                k = prefix[k - 1];
            }
            if needle[i] == needle[k] {
                k += 1;
            }
            prefix[i] = k;
        }
        Self {
            #[cfg(test)]
            steps: 0,
            needle,
            prefix,
            state: 0,
            processed: 0,
            start,
            result_limit,
            total: 0,
            first_omitted: None,
            matches: Vec::new(),
        }
    }
    fn feed(&mut self, bytes: &[u8]) {
        for &b in bytes {
            #[cfg(test)]
            {
                self.steps += 1;
            }
            while self.state > 0 && b != self.needle[self.state] {
                self.state = self.prefix[self.state - 1];
                #[cfg(test)]
                {
                    self.steps += 1;
                }
            }
            if b == self.needle[self.state] {
                self.state += 1;
            }
            self.processed += 1;
            if self.state == self.needle.len() {
                let end = self.start + self.processed;
                let start = end - self.needle.len() as u64;
                self.total += 1;
                if self.matches.len() < self.result_limit {
                    self.matches.push(Match {
                        start_byte: start,
                        end_byte: end,
                    });
                } else if self.first_omitted.is_none() {
                    self.first_omitted = Some(start);
                }
                self.state = self.prefix[self.state - 1];
            }
        }
    }
    fn continuation(&self) -> u64 {
        // Any future match crossing this validated end must start in a suffix
        // equal to a literal prefix. KMP state is the longest such proper prefix;
        // every shorter candidate is inside it. A valid UTF-8 literal cannot
        // start on a continuation byte, and feed ends at a scalar boundary.
        // This cursor may advance farther than the former fixed m-1 suffix.
        self.start + self.processed - self.state as u64
    }
}
fn scan(
    file: &mut impl Read,
    offset: u64,
    size: u64,
    scan_bytes: u64,
    literal: &str,
    result_limit: usize,
    read_count: &mut usize,
) -> Result<Search, Error> {
    let nominal = (size - offset).min(scan_bytes);
    let mut remaining = nominal;
    let mut matcher = Matcher::new(literal.as_bytes(), offset, result_limit);
    let mut buffer = vec![0; CHUNK_BYTES + 3];
    let mut carry = 0;
    while remaining > 0 {
        let take = remaining.min(CHUNK_BYTES as u64) as usize;
        read_exact_count(file, &mut buffer[carry..carry + take], read_count)?;
        remaining -= take as u64;
        let len = carry + take;
        let valid = match std::str::from_utf8(&buffer[..len]) {
            Ok(_) => len,
            Err(e) if e.error_len().is_none() => e.valid_up_to(),
            Err(_) => return Err(encoding()),
        };
        let text = std::str::from_utf8(&buffer[..valid]).map_err(|_| encoding())?;
        controls(text)?;
        matcher.feed(text.as_bytes());
        carry = len - valid;
        buffer.copy_within(valid..len, 0);
    }
    if carry > 0 {
        let width = match buffer[0] {
            0xc2..=0xdf => 2,
            0xe0..=0xef => 3,
            0xf0..=0xf4 => 4,
            _ => return Err(encoding()),
        };
        let needed = width - carry;
        if size - offset - nominal < needed as u64 {
            return Err(encoding());
        }
        read_exact_count(file, &mut buffer[carry..width], read_count)?;
        std::str::from_utf8(&buffer[..width]).map_err(|_| encoding())?;
        // Entire trailing scalar is deferred, not fed to the matcher.
    }
    let end = offset + matcher.processed;
    let eof = end == size;
    let next = (!eof).then(|| matcher.continuation());
    if next.is_some_and(|n| n <= offset) {
        return Err(invalid("Scan window cannot advance; increase scan-bytes"));
    }
    Ok(Search {
        literal_utf8_bytes: literal.len(),
        matching: "case_sensitive_exact_utf8_bytes_overlapping_no_normalization",
        entire_source_validated: false,
        source_size_bytes: size,
        start_byte: offset,
        end_byte: end,
        requested_scan_bytes: scan_bytes,
        scanned_source_bytes: matcher.processed,
        utf8_boundary_trimmed_bytes: carry,
        bytes_read_including_lookahead: *read_count,
        end_of_file: eof,
        next_offset: next,
        result_limit,
        total_matches_in_scan: matcher.total,
        results_truncated: matcher.first_omitted.is_some(),
        first_omitted_match_start: matcher.first_omitted,
        matches: matcher.matches,
    })
}
pub fn search(
    policy: &Policy,
    path: &Path,
    literal: &str,
    offset: u64,
    scan_bytes: u64,
    result_limit: usize,
) -> SearchReport {
    let start = Instant::now();
    let mut report = Report::new(path);
    report.engine = "fileforge-text-search";
    report.fidelity = "local_utf8_literal_search_not_whole_file_validation";
    let result = (|| {
        if literal.is_empty() || literal.len() > MAX_LITERAL_BYTES {
            return Err(invalid("Literal must contain 1..4096 UTF-8 bytes"));
        }
        controls(literal)?;
        if scan_bytes < literal.len() as u64 + 3 || scan_bytes > MAX_SCAN_BYTES {
            return Err(invalid(
                "Scan bytes must be at least literal UTF-8 bytes+3 and at most 16777216",
            ));
        }
        if !(1..=MAX_RESULTS).contains(&result_limit) {
            return Err(invalid("Result limit must be 1..1000"));
        }
        let mut file = policy.open(path)?;
        let before = file.metadata().map_err(Error::io)?;
        let size = before.len();
        report.input.size_bytes = Some(size);
        if size > policy.max_bytes {
            return Err(Error::security(
                "Entire source size exceeds max_bytes, even for a bounded search",
            ));
        }
        if offset > size {
            return Err(invalid("Search offset exceeds source size"));
        }
        file.seek(SeekFrom::Start(offset)).map_err(Error::io)?;
        let found = scan(
            &mut file,
            offset,
            size,
            scan_bytes,
            literal,
            result_limit,
            &mut report.input.bytes_probed,
        )?;
        unchanged(&before, &file.metadata().map_err(Error::io)?)?;
        report.input.evidence = Some("explicit_bounded_literal_utf8_search_only");
        Ok(found)
    })();
    let found = match result {
        Ok(found) => {
            report.warnings.push(Diagnostic {code:"text_search_scope".into(),message:"Only the reported scan range and necessary trailing UTF-8 context are validated; unread source is unvalidated. Exact case-sensitive overlapping literal matches, no regex/normalization, and BOM bytes are retained. Offsets count physical bytes. Result truncation does not stop validation: use first_omitted_match_start to retrieve omitted hits before advancing via next_offset, which overlaps a UTF-8-aligned suffix to retain cross-range matches. No source snippets are emitted, but offsets/counts may disclose private content. Size/mtime checks detect some changes, not snapshots or consistency across requests; path replacements and same-size edits can be missed. No content trust, privacy or prompt-injection guarantee.".into()});
            Some(found)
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
    SearchReport {
        report,
        search: found,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    fn run(bytes: &[u8], needle: &str, limit: u64, max: usize) -> Result<Search, Error> {
        scan(
            &mut Cursor::new(bytes),
            0,
            bytes.len() as u64,
            limit,
            needle,
            max,
            &mut 0,
        )
    }
    #[test]
    fn overlaps_chunk_boundaries_and_result_truncation() {
        let found = run(b"aaaaa", "aaa", 8, 1).unwrap();
        assert_eq!(found.total_matches_in_scan, 3);
        assert_eq!(found.first_omitted_match_start, Some(1));
        assert_eq!(
            found.matches,
            vec![Match {
                start_byte: 0,
                end_byte: 3
            }]
        );
        let mut bytes = vec![b'x'; CHUNK_BYTES - 2];
        bytes.extend_from_slice("雪😀tail".as_bytes());
        let found = run(&bytes, "雪😀", bytes.len() as u64, 10).unwrap();
        assert_eq!(found.matches[0].start_byte, (CHUNK_BYTES - 2) as u64);
        assert!(found.end_of_file);
    }
    #[test]
    fn continuation_covers_cross_range_matches_without_duplicates() {
        let source = "\u{feff}雪雪abc雪😀abcabc雪";
        let needle = "abc雪";
        let mut offset = 0;
        let mut hits = Vec::new();
        loop {
            let mut cursor = Cursor::new(source.as_bytes());
            cursor.set_position(offset);
            let found = scan(
                &mut cursor,
                offset,
                source.len() as u64,
                needle.len() as u64 + 3,
                needle,
                100,
                &mut 0,
            )
            .unwrap();
            hits.extend(found.matches.iter().map(|m| m.start_byte));
            if let Some(next) = found.next_offset {
                assert!(next > offset);
                offset = next;
            } else {
                break;
            }
        }
        let expected: Vec<_> = source
            .match_indices(needle)
            .map(|(i, _)| i as u64)
            .collect();
        assert_eq!(hits, expected);
        assert_eq!(
            run(source.as_bytes(), "\u{feff}", source.len() as u64, 100)
                .unwrap()
                .matches[0]
                .start_byte,
            0
        );
    }
    #[test]
    fn invalid_late_bytes_and_trailing_scalar_are_fail_closed() {
        for bytes in [
            b"aaaaa\xff".as_slice(),
            b"aaaaa\0",
            b"aaaaa\x7f",
            b"aaa\xe9",
            b"aaa\xe9xx",
        ] {
            assert!(run(bytes, "a", 16, 1).is_err());
        }
        let result = run(b"aaaa\xff", "a", 4, 1).unwrap();
        assert_eq!(result.total_matches_in_scan, 4);
        assert!(!result.end_of_file);
        let result = run("abc雪tail".as_bytes(), "a", 4, 1).unwrap();
        assert_eq!(result.end_byte, 3);
        assert_eq!(result.utf8_boundary_trimmed_bytes, 1);
        assert_eq!(result.bytes_read_including_lookahead, 6);
    }
    #[test]
    fn public_limits_and_linear_adversarial_input() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("s"), b"aaaaa").unwrap();
        let policy = Policy::new(dir.path(), 5).unwrap();
        for (needle, scan, max) in [
            ("", 4, 1),
            ("abcd", 6, 1),
            ("a", MAX_SCAN_BYTES + 1, 1),
            ("a", 4, 0),
            ("a", 4, MAX_RESULTS + 1),
        ] {
            assert!(search(&policy, Path::new("s"), needle, 0, scan, max)
                .search
                .is_none());
        }
        assert_eq!(
            search(&policy, Path::new("s"), "a", u64::MAX, 4, 1)
                .report
                .exit_code,
            2
        );
        let bytes = vec![b'a'; MAX_SCAN_BYTES as usize];
        let needle = "a".repeat(MAX_LITERAL_BYTES - 1) + "b";
        let found = run(&bytes, &needle, MAX_SCAN_BYTES, MAX_RESULTS).unwrap();
        assert_eq!(found.total_matches_in_scan, 0);
        assert_eq!(
            found.bytes_read_including_lookahead,
            MAX_SCAN_BYTES as usize
        );
        let mut matcher = Matcher::new(needle.as_bytes(), 0, 1);
        matcher.feed(&bytes[..2 * CHUNK_BYTES]);
        assert!(matcher.steps <= 4 * CHUNK_BYTES); // <=2 transitions per source byte amortized.
    }
    #[test]
    fn metadata_changes_literal_limit_and_empty_eof() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s");
        let literal = "a".repeat(MAX_LITERAL_BYTES);
        std::fs::write(&path, &literal).unwrap();
        let policy = Policy::new(dir.path(), MAX_LITERAL_BYTES as u64).unwrap();
        assert_eq!(
            search(&policy, Path::new("s"), &literal, 0, 4099, 1)
                .search
                .unwrap()
                .total_matches_in_scan,
            1
        );
        assert_eq!(
            search(&policy, Path::new("s"), &(literal + "a"), 0, 4100, 1)
                .report
                .exit_code,
            2
        );
        let eof = search(&policy, Path::new("s"), "a", MAX_LITERAL_BYTES as u64, 4, 1)
            .search
            .unwrap();
        assert!(eof.end_of_file);
        assert!(eof.matches.is_empty());
        assert_eq!(eof.bytes_read_including_lookahead, 0);
        let file = std::fs::File::options()
            .read(true)
            .write(true)
            .open(path)
            .unwrap();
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
        file.set_len(1).unwrap();
        assert!(unchanged(&before, &file.metadata().unwrap()).is_err());
    }
}

#[cfg(test)]
mod continuation_audit_tests {
    use super::*;
    use std::io::Cursor;

    fn positions(bytes: &[u8], needle: &[u8], start: usize, end: usize) -> Vec<u64> {
        bytes[start..end]
            .windows(needle.len())
            .enumerate()
            .filter_map(|(i, window)| (window == needle).then_some((start + i) as u64))
            .collect()
    }

    // Independent reproduction of the previous UTF-8-aligned m-1 cursor.
    fn former_cursor(bytes: &[u8], found: &Search) -> Option<u64> {
        if found.end_of_file {
            return None;
        }
        let end = found.end_byte as usize;
        let keep = (found.literal_utf8_bytes - 1).min(end - found.start_byte as usize);
        let begin = end - keep;
        let lead = bytes[begin..end]
            .iter()
            .position(|b| b & 0xc0 != 0x80)
            .unwrap_or(keep);
        Some((begin + lead) as u64)
    }

    fn walk(
        bytes: &[u8],
        literal: &str,
        initial: usize,
        window: u64,
        cap: usize,
        former: bool,
    ) -> (Vec<u64>, usize, usize) {
        let mut offset = initial as u64;
        let mut hits = Vec::new();
        let mut calls = 0;
        let mut read_bytes = 0;
        loop {
            let mut input = Cursor::new(bytes);
            input.set_position(offset);
            let mut read = 0;
            let found = scan(
                &mut input,
                offset,
                bytes.len() as u64,
                window,
                literal,
                cap,
                &mut read,
            )
            .unwrap();
            calls += 1;
            read_bytes += read;
            assert!(read as u64 <= window + 3);
            let expected = positions(
                bytes,
                literal.as_bytes(),
                offset as usize,
                found.end_byte as usize,
            );
            assert_eq!(found.total_matches_in_scan, expected.len() as u64);
            let listed: Vec<_> = found.matches.iter().map(|m| m.start_byte).collect();
            assert_eq!(
                listed,
                expected.iter().take(cap).copied().collect::<Vec<_>>()
            );
            assert_eq!(found.first_omitted_match_start, expected.get(cap).copied());
            assert_eq!(found.results_truncated, expected.len() > cap);
            for hit in &found.matches {
                assert_eq!(hit.end_byte - hit.start_byte, literal.len() as u64);
            }
            let old_next = former_cursor(bytes, &found);
            if let Some(next) = found.next_offset {
                let end = found.end_byte as usize;
                let longest = (0..literal.len().min(end - offset as usize + 1))
                    .rev()
                    .find(|&n| bytes[end - n..end] == literal.as_bytes()[..n])
                    .unwrap();
                assert_eq!(next, (end - longest) as u64);
                assert!(next >= old_next.unwrap() && next <= found.end_byte);
                assert!(std::str::from_utf8(bytes)
                    .unwrap()
                    .is_char_boundary(next as usize));
            }
            hits.extend(listed);
            let next = found.first_omitted_match_start.or(if former {
                old_next
            } else {
                found.next_offset
            });
            if let Some(next) = next {
                assert!(next > offset);
                offset = next;
            } else {
                break;
            }
            assert!(calls <= bytes.len() + 1);
        }
        assert_eq!(
            hits,
            positions(bytes, literal.as_bytes(), initial, bytes.len())
        );
        (hits, calls, read_bytes)
    }

    fn words(alphabet: &[&str], max_length: usize) -> Vec<String> {
        let mut result = vec![String::new()];
        let mut level = vec![String::new()];
        for _ in 0..max_length {
            let mut next = Vec::new();
            for word in &level {
                for symbol in alphabet {
                    next.push(format!("{word}{symbol}"));
                }
            }
            result.extend(next.iter().cloned());
            level = next;
        }
        result
    }

    #[test]
    fn exhaustive_ascii_and_unicode_cursors_match_former_and_independent_search() {
        let mut combinations = 0;
        for (alphabet, source_length, literal_length) in
            [(vec!["a", "b"], 6, 4), (vec!["a", "雪", "😀"], 4, 3)]
        {
            for source in words(&alphabet, source_length) {
                for literal in words(&alphabet, literal_length)
                    .into_iter()
                    .filter(|s| !s.is_empty())
                {
                    for initial in (0..=source.len()).filter(|&n| source.is_char_boundary(n)) {
                        for extra in [3, 4, 9] {
                            for cap in [1, 2, 8] {
                                let window = (literal.len() + extra) as u64;
                                let old =
                                    walk(source.as_bytes(), &literal, initial, window, cap, true);
                                let new =
                                    walk(source.as_bytes(), &literal, initial, window, cap, false);
                                assert_eq!(old.0, new.0);
                                combinations += 1;
                            }
                        }
                    }
                }
            }
        }
        eprintln!("Exhaustive cursor combinations checked: {combinations}");
    }

    #[test]
    fn impossible_suffix_advances_but_possible_prefix_is_preserved() {
        let bytes = vec![b'a'; 8192];
        for literal in ["Z".repeat(4096), "a".repeat(4095) + "b"] {
            let old = walk(&bytes, &literal, 0, 4099, 1000, true);
            let new = walk(&bytes, &literal, 0, 4099, 1000, false);
            assert_eq!(old.1, 1025);
            if literal.starts_with('Z') {
                assert_eq!(new.1, 2);
                assert_eq!(new.2, bytes.len());
            } else {
                assert_eq!((old.1, old.2), (new.1, new.2));
            }
        }
    }

    #[test]
    fn continuation_byte_initial_offsets_still_fail_closed() {
        let source = "a雪😀aba雪";
        for initial in (0..source.len()).filter(|&n| !source.is_char_boundary(n)) {
            let mut input = Cursor::new(source.as_bytes());
            input.set_position(initial as u64);
            let error = scan(
                &mut input,
                initial as u64,
                source.len() as u64,
                16,
                "a",
                1,
                &mut 0,
            )
            .unwrap_err();
            assert_eq!(error.code, "unsupported_encoding");
        }
    }
}
