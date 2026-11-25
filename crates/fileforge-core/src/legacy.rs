//! Legacy Office (Word/Excel/PowerPoint 97-2003) **stored text** extraction.
//!
//! These formats are OLE2 containers holding binary streams. This module reads
//! only the text-bearing structures:
//! - Word: piece table (`Clx`/`PlcPcd`) -> CP1252 or UTF-16LE runs.
//! - Excel: BIFF8 records -> shared strings and cell values.
//! - PowerPoint: text atoms in the slide containers.
//!
//! Stored text ignores formatting. The opt-in XLS date reader interprets a
//! subset of built-in number formats. Encrypted documents are rejected.
pub mod xls_dates;

use crate::textutil::{cp1252, normalize_lines};
use crate::{cfb::Cfb, Diagnostic, Error, Format, Policy, Report};
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::time::Instant;

pub const MAX_INPUT_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_TEXT_CHARS: usize = 8 * 1024 * 1024;
pub const MAX_JSON_BYTES: usize = 32 * 1024 * 1024;
const MAX_RECORDS: usize = 2_000_000;
const MAX_CELLS: usize = 2_000_000;

fn invalid(message: impl Into<String>) -> Error {
    Error {
        code: "invalid_legacy",
        message: message.into(),
        exit_code: 2,
    }
}
fn unsupported(message: impl Into<String>) -> Error {
    Error {
        code: "unsupported_legacy",
        message: message.into(),
        exit_code: 3,
    }
}
fn encrypted() -> Error {
    Error {
        code: "encrypted_document",
        message: "The document is password-protected or encrypted; FileForge does not decrypt legacy Office files and returned no text."
            .into(),
        exit_code: 3,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Doc,
    Xls,
    Ppt,
}

impl Kind {
    fn format(self) -> Format {
        match self {
            Self::Doc => Format::LegacyWord,
            Self::Xls => Format::LegacySpreadsheet,
            Self::Ppt => Format::LegacyPresentation,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Doc => "doc",
            Self::Xls => "xls",
            Self::Ppt => "ppt",
        }
    }
    fn engine(self) -> &'static str {
        match self {
            Self::Doc => "fileforge-legacy-doc",
            Self::Xls => "fileforge-legacy-xls",
            Self::Ppt => "fileforge-legacy-ppt",
        }
    }
}

pub use crate::stored::{Document, ExtractionReport, Section};

/// Little-endian 16-bit read. Every Word/BIFF/PPT structure is LE, so the
/// name says which end the bytes are read from.
fn le_u16(data: &[u8], at: usize) -> Option<u16> {
    data.get(at..at + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
}
fn le_u32(data: &[u8], at: usize) -> Option<u32> {
    data.get(at..at + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

// ── Word ────────────────────────────────────────────────────────────────────

/// Word stores text as a sequence of character runs described by a piece
/// table. Each run is either single-byte CP1252 or UTF-16LE; the high bit of the
/// stored file offset selects one and doubles the offset for the other.
fn word_text(word: &[u8], table: &[u8]) -> Result<String, Error> {
    if word.len() < 0x200 {
        return Err(invalid("WordDocument stream is shorter than a Word FIB"));
    }
    if le_u16(word, 0) != Some(0xa5ec) {
        return Err(invalid(
            "WordDocument stream does not begin with the Word FIB identifier",
        ));
    }
    let flags = le_u16(word, 0x0a).ok_or_else(|| invalid("Truncated Word FIB"))?;
    if flags & 0x0100 != 0 {
        return Err(encrypted());
    }
    let fc_clx = le_u32(word, 0x01a2).ok_or_else(|| invalid("Truncated Word FIB"))? as usize;
    let lcb_clx = le_u32(word, 0x01a6).ok_or_else(|| invalid("Truncated Word FIB"))? as usize;
    let ccp_text = le_u32(word, 0x004c).ok_or_else(|| invalid("Truncated Word FIB"))? as usize;
    if lcb_clx == 0 {
        // Documents with no piece table still have a flat text range.
        return Err(unsupported(
            "Word document has no piece table (Clx); only Word 97-2003 stored text is supported",
        ));
    }
    let clx = table
        .get(
            fc_clx
                ..fc_clx
                    .checked_add(lcb_clx)
                    .ok_or_else(|| invalid("Clx range overflows"))?,
        )
        .ok_or_else(|| invalid("Word piece table is outside the table stream"))?;

    // Skip any property modifiers (0x01 records) to reach the Pcdt (0x02).
    let mut at = 0usize;
    loop {
        match clx.get(at) {
            Some(0x01) => {
                let cb = le_u16(clx, at + 1).ok_or_else(|| invalid("Truncated Clx Prc"))? as usize;
                at = at
                    .checked_add(3 + cb)
                    .ok_or_else(|| invalid("Clx Prc length overflows"))?;
            }
            Some(0x02) => {
                at += 1;
                break;
            }
            Some(_) => {
                return Err(invalid(
                    "Clx does not start with a property modifier or Pcdt",
                ))
            }
            None => return Err(invalid("Clx is empty")),
        }
    }
    let lcb = le_u32(clx, at).ok_or_else(|| invalid("Truncated Pcdt length"))? as usize;
    at += 4;
    let plc = clx
        .get(
            at..at
                .checked_add(lcb)
                .ok_or_else(|| invalid("Pcdt length overflows"))?,
        )
        .ok_or_else(|| invalid("Pcdt is outside the table stream"))?;
    if plc.len() < 4 || (plc.len() - 4) % 12 != 0 {
        return Err(invalid("Pcdt is not a well-formed PlcPcd"));
    }
    let pieces = (plc.len() - 4) / 12;
    let cps: Vec<u32> = (0..=pieces)
        .map(|i| le_u32(plc, i * 4).unwrap_or(0))
        .collect();
    let pcd_at = (pieces + 1) * 4;

    let mut out = String::new();
    let limit = ccp_text.max(1);
    // Counted incrementally: `out.chars().count()` on every piece would make a
    // heavily formatted document quadratic in its piece count.
    let mut written = 0usize;
    for index in 0..pieces {
        let chars = cps[index + 1].saturating_sub(cps[index]) as usize;
        if chars == 0 {
            continue;
        }
        // Stop once the main document text is complete: the remaining CPs are
        // footnotes, headers and text boxes, which this subset does not return.
        let remaining = limit.saturating_sub(written);
        if remaining == 0 {
            break;
        }
        let chars = chars.min(remaining);
        let pcd = pcd_at + index * 8;
        let fc = le_u32(plc, pcd + 2).ok_or_else(|| invalid("Truncated Pcd"))?;
        let compressed = fc & 0x4000_0000 != 0;
        let mut offset = (fc & 0x3fff_ffff) as usize;
        let before = out.len();
        if compressed {
            offset /= 2;
            let end = offset
                .checked_add(chars)
                .ok_or_else(|| invalid("Piece range overflows"))?;
            let slice = word
                .get(offset..end)
                .ok_or_else(|| invalid("Text piece is outside the WordDocument stream"))?;
            out.extend(slice.iter().map(|b| cp1252(*b)));
        } else {
            let end = offset
                .checked_add(chars * 2)
                .ok_or_else(|| invalid("Piece range overflows"))?;
            let slice = word
                .get(offset..end)
                .ok_or_else(|| invalid("Text piece is outside the WordDocument stream"))?;
            let units: Vec<u16> = slice
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(u16::from_le_bytes)
                .collect();
            out.push_str(&String::from_utf16_lossy(&units));
        }
        // Surrogate pairs collapse two UTF-16 units into one character, so the
        // count comes from the text actually appended.
        written += out[before..].chars().count();
        if written > MAX_TEXT_CHARS {
            return Err(Error {
                code: "security_rejected",
                message: "Extracted legacy text exceeds the character budget".into(),
                exit_code: 4,
            });
        }
    }
    Ok(normalize_word(&out))
}

/// Word control characters: `\r` ends a paragraph, `\x07` ends a cell or row,
/// `\x0b`/`\x0c` are line and page breaks, `\x13-\x15` delimit fields.
fn normalize_word(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\r' | '\u{000b}' | '\u{000c}' => out.push('\n'),
            '\u{0007}' => out.push('\t'),
            '\u{001e}' => out.push('-'),
            '\u{001f}' => {}
            '\u{0013}' | '\u{0014}' | '\u{0015}' => {}
            '\t' => out.push('\t'),
            c if (c as u32) < 0x20 && c != '\n' => {}
            c => out.push(c),
        }
    }
    normalize_lines(&out, true)
}

// ── Excel ───────────────────────────────────────────────────────────────────

fn sheet_name(record: &[u8]) -> String {
    // BIFF8 ShortXLUnicodeString: 1-byte length, 1-byte flags, characters.
    let Some(&len) = record.get(6) else {
        return String::new();
    };
    let Some(&flags) = record.get(7) else {
        return String::new();
    };
    let wide = flags & 0x01 != 0;
    let data = &record[8..];
    let count = len as usize;
    if wide {
        let units: Vec<u16> = data
            .as_chunks::<2>()
            .0
            .iter()
            .take(count)
            .copied()
            .map(u16::from_le_bytes)
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        data.iter().take(count).map(|b| cp1252(*b)).collect()
    }
}

/// Shared string table reader that tolerates `CONTINUE` splits: a split inside
/// character data restarts with a fresh option byte that selects the width of
/// the remaining characters.
struct SstReader<'a> {
    segments: Vec<&'a [u8]>,
    segment: usize,
    offset: usize,
}

impl<'a> SstReader<'a> {
    fn new(segments: Vec<&'a [u8]>) -> Self {
        Self {
            segments,
            segment: 0,
            offset: 0,
        }
    }
    fn byte(&mut self) -> Option<u8> {
        loop {
            let current = self.segments.get(self.segment)?;
            if let Some(value) = current.get(self.offset) {
                self.offset += 1;
                return Some(*value);
            }
            self.segment += 1;
            self.offset = 0;
        }
    }
    /// Advance to the next segment and return its option byte, which selects
    /// the character width for the remainder of the string.
    fn continue_wide(&mut self) -> bool {
        if self.segment + 1 < self.segments.len() {
            self.segment += 1;
            self.offset = 0;
            let option = self.byte().unwrap_or(0);
            option & 0x01 != 0
        } else {
            false
        }
    }
    fn u16(&mut self) -> Option<u16> {
        let low = self.byte()?;
        let high = self.byte()?;
        Some(u16::from_le_bytes([low, high]))
    }
    fn u32(&mut self) -> Option<u32> {
        let a = self.byte()?;
        let b = self.byte()?;
        let c = self.byte()?;
        let d = self.byte()?;
        Some(u32::from_le_bytes([a, b, c, d]))
    }
    fn segment_end(&self) -> bool {
        self.segments
            .get(self.segment)
            .map(|s| self.offset >= s.len())
            .unwrap_or(true)
    }
    fn chars(&mut self, count: usize, mut wide: bool) -> String {
        let mut out = String::new();
        for _ in 0..count {
            if self.segment_end() {
                wide = self.continue_wide();
            }
            if wide {
                let Some(unit) = self.u16() else { break };
                out.push(char::from_u32(u32::from(unit)).unwrap_or('\u{fffd}'));
            } else {
                let Some(byte) = self.byte() else { break };
                out.push(cp1252(byte));
            }
        }
        out
    }
}

fn read_sst(segments: Vec<&[u8]>) -> Result<Vec<String>, Error> {
    let mut reader = SstReader::new(segments);
    let _total = reader
        .u32()
        .ok_or_else(|| invalid("Truncated SST header"))?;
    let unique = reader
        .u32()
        .ok_or_else(|| invalid("Truncated SST header"))?;
    if unique > 5_000_000 {
        return Err(Error {
            code: "security_rejected",
            message: "Shared string count exceeds the budget".into(),
            exit_code: 4,
        });
    }
    let mut strings = Vec::with_capacity(unique.min(65_536) as usize);
    for _ in 0..unique {
        let Some(len) = reader.u16() else { break };
        let Some(flags) = reader.byte() else { break };
        let wide = flags & 0x01 != 0;
        let rich = flags & 0x08 != 0;
        let ext = flags & 0x04 != 0;
        let runs = if rich {
            reader.u16().unwrap_or(0) as usize
        } else {
            0
        };
        let ext_len = if ext {
            reader.u32().unwrap_or(0) as usize
        } else {
            0
        };
        let text = reader.chars(len as usize, wide);
        // Rich-text runs (4 bytes each) and extended data follow the string.
        for _ in 0..runs {
            reader.u16();
            reader.u16();
        }
        for _ in 0..ext_len {
            reader.byte();
        }
        strings.push(text);
        if strings.len() > MAX_CELLS {
            return Err(Error {
                code: "security_rejected",
                message: "Shared string budget exceeded".into(),
                exit_code: 4,
            });
        }
    }
    Ok(strings)
}

type CellAddress = (u32, u16, u32); // sheet, row, column

struct FormulaString<'a> {
    cell: CellAddress,
    segments: Vec<&'a [u8]>,
}

impl FormulaString<'_> {
    fn into_cell(self) -> Result<(u32, u16, u32, String), Error> {
        let malformed = || invalid("Malformed BIFF8 formula string cache");
        let [low, high, flags] = *self.segments[0].first_chunk::<3>().ok_or_else(malformed)?;
        let count = u16::from_le_bytes([low, high]) as usize;
        if count > 32_767 {
            return Err(malformed());
        }
        let mut units = Vec::with_capacity(count);
        for (index, segment) in self.segments.into_iter().enumerate() {
            let (flags, chars) = if index == 0 {
                (flags, &segment[3..])
            } else {
                // CONTINUE records restart the width flag for string data.
                let (&flags, chars) = segment.split_first().ok_or_else(malformed)?;
                (flags, chars)
            };
            let width = if flags & 1 == 0 { 1 } else { 2 };
            if chars.len() % width != 0 || chars.len() / width > count - units.len() {
                return Err(malformed());
            }
            if width == 1 {
                // Compressed BIFF8 Unicode stores just the low byte of each unit.
                units.extend(chars.iter().copied().map(u16::from));
            } else {
                units.extend(
                    chars
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .copied()
                        .map(u16::from_le_bytes),
                );
            }
        }
        if units.len() != count {
            return Err(malformed());
        }
        let (sheet, row, col) = self.cell;
        Ok((sheet, row, col, String::from_utf16_lossy(&units)))
    }
}

fn rk_value(rk: u32) -> f64 {
    let value = if rk & 0x02 != 0 {
        f64::from((rk as i32) >> 2)
    } else {
        f64::from_bits(u64::from(rk & 0xffff_fffc) << 32)
    };
    if rk & 0x01 != 0 {
        value / 100.0
    } else {
        value
    }
}

fn format_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        return format!("{}", value as i64);
    }
    let text = format!("{value}");
    // Only a fractional part may lose trailing zeros: `1e20` prints without a
    // decimal point, and trimming it would turn the value into `1`.
    match text.split_once('.') {
        Some((whole, fraction)) => {
            let fraction = fraction.trim_end_matches('0');
            if fraction.is_empty() {
                whole.to_owned()
            } else {
                format!("{whole}.{fraction}")
            }
        }
        None => text,
    }
}

fn xls_text(workbook: &[u8]) -> Result<Vec<Section>, Error> {
    read_xls(workbook, None)
}

fn read_xls(
    workbook: &[u8],
    mut dates: Option<&mut xls_dates::Collector>,
) -> Result<Vec<Section>, Error> {
    let mut strings: Vec<String> = Vec::new();
    let mut sheet_names: Vec<String> = Vec::new();
    let mut sheet_offsets = HashMap::new();
    let mut sheet_stack = Vec::new();
    let mut cells: Vec<(u32, u16, u32, String)> = Vec::new(); // sheet, row, col, value
    let mut records = 0usize;
    let mut in_workbook_globals = false;
    let mut at = 0usize;
    // SST and its CONTINUE records arrive as a run, so collect them together.
    let mut pending_sst: Option<Vec<&[u8]>> = None;
    let mut pending_formula: Option<CellAddress> = None;
    let mut pending_string: Option<FormulaString<'_>> = None;

    while at + 4 <= workbook.len() {
        records += 1;
        if records > MAX_RECORDS {
            return Err(Error {
                code: "security_rejected",
                message: "BIFF record budget exceeded".into(),
                exit_code: 4,
            });
        }
        let id = u16::from_le_bytes([workbook[at], workbook[at + 1]]);
        let len = u16::from_le_bytes([workbook[at + 2], workbook[at + 3]]) as usize;
        let body_at = at + 4;
        let end = body_at.saturating_add(len);
        if end > workbook.len() {
            return Err(invalid("BIFF record extends past the workbook stream"));
        }
        let body = &workbook[body_at..end];
        if let Some(dates) = dates.as_deref_mut() {
            if records == 1 && (id != 0x0809 || le_u16(body, 2) != Some(5)) {
                return Err(invalid("Expected a BIFF8 workbook globals substream"));
            }
            if sheet_stack.len() == 1 && in_workbook_globals {
                dates.global_record(id, body)?;
            }
            if id == 0x0085 && (!in_workbook_globals || sheet_stack.len() != 1) {
                return Err(invalid("BIFF8 BoundSheet8 is outside the workbook globals"));
            }
            if matches!(id, 0x0203 | 0x027e | 0x00bd | 0x0006)
                && (in_workbook_globals || sheet_stack.last().copied().flatten().is_none())
            {
                at = end;
                continue;
            }
            if !matches!(
                id,
                0x0809 | 0x000a | 0x002f | 0x0085 | 0x0203 | 0x027e | 0x00bd | 0x0006
            ) {
                at = end;
                continue;
            }
        }

        if id == 0x003c {
            // CONTINUE joins the record run it follows.
            if let Some(segments) = pending_sst.as_mut() {
                segments.push(body);
            }
            if let Some(string) = pending_string.as_mut() {
                if body.len() < 2 || string.segments.len() >= 32_768 {
                    return Err(invalid("Malformed BIFF8 formula string continuation"));
                }
                string.segments.push(body);
            }
            pending_formula = None;
            at = end;
            continue;
        }
        if let Some(segments) = pending_sst.take() {
            strings = read_sst(segments)?;
        }
        if let Some(string) = pending_string.take() {
            cells.push(string.into_cell()?);
        }
        if !matches!(id, 0x0207 | 0x0221 | 0x0236 | 0x04bc) {
            // A cache belongs only to the adjacent formula. Array, Table and
            // ShrFmla descriptors may intervene within that formula record run.
            pending_formula = None;
        }

        let current_sheet = sheet_stack.last().copied().flatten().unwrap_or({
            // A workbook without BOUNDSHEET records keeps the legacy Sheet1 fallback.
            if sheet_names.is_empty() {
                0
            } else {
                u32::MAX
            }
        });

        match id {
            0x0809 => {
                // BOF: a new substream. The first is the workbook globals.
                if dates.is_some() && sheet_stack.is_empty() {
                    in_workbook_globals = records == 1;
                }
                if body.len() >= 4 {
                    let vers = u16::from_le_bytes([body[0], body[1]]);
                    if vers != 0x0600 && records == 1 {
                        return Err(unsupported(
                            "Workbook is BIFF5 or earlier; only BIFF8 stored text is supported",
                        ));
                    }
                }
                sheet_stack.push(sheet_offsets.get(&(at as u32)).copied());
            }
            0x000a => {
                sheet_stack.pop();
            }
            0x002f => return Err(encrypted()),
            0x0085 => {
                if body.len() >= 6 {
                    let offset = u32::from_le_bytes([body[0], body[1], body[2], body[3]]);
                    sheet_offsets.insert(offset, sheet_names.len() as u32);
                    sheet_names.push(sheet_name(body));
                }
            }
            0x00fc => pending_sst = Some(vec![body]),
            0x00fd => {
                // LABELSST
                if body.len() >= 10 {
                    let row = u16::from_le_bytes([body[0], body[1]]);
                    let col = u16::from_le_bytes([body[2], body[3]]);
                    let index = u32::from_le_bytes([body[6], body[7], body[8], body[9]]);
                    if let Some(text) = strings.get(index as usize) {
                        cells.push((current_sheet, row, u32::from(col), text.clone()));
                    }
                }
            }
            0x0204 | 0x00d6 => {
                // LABEL (BIFF8) / RSTRING
                if body.len() >= 9 {
                    let row = u16::from_le_bytes([body[0], body[1]]);
                    let col = u16::from_le_bytes([body[2], body[3]]);
                    let len = u16::from_le_bytes([body[6], body[7]]) as usize;
                    let flags = body[8];
                    let data = &body[9..];
                    let text = if flags & 0x01 != 0 {
                        let units: Vec<u16> = data
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .take(len)
                            .copied()
                            .map(u16::from_le_bytes)
                            .collect();
                        String::from_utf16_lossy(&units)
                    } else {
                        data.iter().take(len).map(|b| cp1252(*b)).collect()
                    };
                    cells.push((current_sheet, row, u32::from(col), text));
                }
            }
            0x0203 => {
                if body.len() >= 14 {
                    let row = u16::from_le_bytes([body[0], body[1]]);
                    let col = u16::from_le_bytes([body[2], body[3]]);
                    let value = f64::from_le_bytes([
                        body[6], body[7], body[8], body[9], body[10], body[11], body[12], body[13],
                    ]);
                    let address = (current_sheet, row, u32::from(col));
                    let xf = u16::from_le_bytes([body[4], body[5]]);
                    push_xls_number(&mut cells, dates.as_deref_mut(), address, xf, value, false)?;
                }
            }
            0x027e => {
                if body.len() >= 10 {
                    let row = u16::from_le_bytes([body[0], body[1]]);
                    let col = u16::from_le_bytes([body[2], body[3]]);
                    let rk = u32::from_le_bytes([body[6], body[7], body[8], body[9]]);
                    let address = (current_sheet, row, u32::from(col));
                    let xf = u16::from_le_bytes([body[4], body[5]]);
                    push_xls_number(
                        &mut cells,
                        dates.as_deref_mut(),
                        address,
                        xf,
                        rk_value(rk),
                        false,
                    )?;
                }
            }
            0x00bd => {
                // MULRK: row, first column, then (xf, rk) pairs.
                if body.len() >= 6 {
                    let row = u16::from_le_bytes([body[0], body[1]]);
                    let first_col = u16::from_le_bytes([body[2], body[3]]);
                    let mut offset = 4usize;
                    let mut col = u32::from(first_col);
                    while offset + 6 <= body.len() - 2 {
                        let rk = u32::from_le_bytes([
                            body[offset + 2],
                            body[offset + 3],
                            body[offset + 4],
                            body[offset + 5],
                        ]);
                        let xf = u16::from_le_bytes([body[offset], body[offset + 1]]);
                        push_xls_number(
                            &mut cells,
                            dates.as_deref_mut(),
                            (current_sheet, row, col),
                            xf,
                            rk_value(rk),
                            false,
                        )?;
                        col += 1;
                        offset += 6;
                    }
                }
            }
            0x0207 => {
                if let Some(cell) = pending_formula.take() {
                    pending_string = Some(FormulaString {
                        cell,
                        segments: vec![body],
                    });
                }
            }
            0x0006 => {
                // FORMULA: the cached result is the only value available; the
                // expression itself is never evaluated.
                if body.len() >= 20 {
                    let row = u16::from_le_bytes([body[0], body[1]]);
                    let col = u16::from_le_bytes([body[2], body[3]]);
                    let result = &body[6..14];
                    let text = if result[6] == 0xff && result[7] == 0xff && dates.is_none() {
                        match result[0] {
                            0 => {
                                pending_formula = Some((current_sheet, row, u32::from(col)));
                                None
                            }
                            1 => Some(if result[2] != 0 { "TRUE" } else { "FALSE" }.to_owned()),
                            2 => Some("#ERROR".to_owned()),
                            _ => None,
                        }
                    } else if result[6] != 0xff || result[7] != 0xff {
                        let value = f64::from_le_bytes([
                            result[0], result[1], result[2], result[3], result[4], result[5],
                            result[6], result[7],
                        ]);
                        let xf = u16::from_le_bytes([body[4], body[5]]);
                        push_xls_number(
                            &mut cells,
                            dates.as_deref_mut(),
                            (current_sheet, row, u32::from(col)),
                            xf,
                            value,
                            true,
                        )?;
                        None
                    } else {
                        None
                    };
                    if let Some(text) = text {
                        cells.push((current_sheet, row, u32::from(col), text));
                    }
                }
            }
            0x00ff => {}
            _ => {}
        }
        at = end;
    }
    if let Some(string) = pending_string {
        cells.push(string.into_cell()?);
    }
    if sheet_names.is_empty() {
        sheet_names.push("Sheet1".into());
    }
    if let Some(dates) = dates {
        if records == 0 || !sheet_stack.is_empty() || at != workbook.len() {
            return Err(invalid("Incomplete BIFF8 workbook substream"));
        }
        dates.sheet_names = sheet_names;
        return Ok(Vec::new());
    }

    let mut sections = Vec::with_capacity(sheet_names.len());
    for (index, name) in sheet_names.iter().enumerate() {
        let mut rows: Vec<(u16, u32, &str)> = cells
            .iter()
            .filter(|(sheet, _, _, _)| *sheet == index as u32)
            .map(|(_, row, col, value)| (*row, *col, value.as_str()))
            .collect();
        rows.sort_by_key(|(row, col, _)| (*row, *col));
        let mut text = String::new();
        let mut current_row: Option<u16> = None;
        let mut line = String::new();
        for (row, _col, value) in rows {
            if current_row != Some(row) {
                if !line.is_empty() {
                    text.push_str(&line);
                    text.push('\n');
                    line.clear();
                }
                current_row = Some(row);
            }
            if !line.is_empty() {
                line.push('\t');
            }
            line.push_str(value);
        }
        if !line.is_empty() {
            text.push_str(&line);
            text.push('\n');
        }
        sections.push(Section {
            name: name.clone(),
            text,
        });
    }
    Ok(sections)
}

fn push_xls_number(
    cells: &mut Vec<(u32, u16, u32, String)>,
    dates: Option<&mut xls_dates::Collector>,
    (sheet, row, column): CellAddress,
    xf: u16,
    value: f64,
    formula_cache: bool,
) -> Result<(), Error> {
    if let Some(dates) = dates {
        dates.number((sheet, row, column), xf, value, formula_cache)?;
    } else {
        cells.push((sheet, row, column, format_number(value)));
    }
    Ok(())
}

// ── PowerPoint ──────────────────────────────────────────────────────────────

const RT_SLIDE: u16 = 1006;
const RT_TEXT_HEADER: u16 = 3999;
const RT_TEXT_CHARS: u16 = 4000;
const RT_TEXT_BYTES: u16 = 4008;

struct PptText {
    /// Finished slide bodies, in presentation order.
    slides: Vec<String>,
    /// Text of the slide currently being walked, or `None` outside a slide.
    current: Option<String>,
}

fn walk_records(
    data: &[u8],
    from: usize,
    to: usize,
    out: &mut PptText,
    depth: usize,
    budget: &mut usize,
) -> Result<(), Error> {
    if depth > 32 {
        return Err(invalid("PowerPoint record nesting is too deep"));
    }
    let mut at = from;
    let mut previous_type = 0u16;
    while at + 8 <= to {
        *budget = budget.saturating_sub(1);
        if *budget == 0 {
            return Err(Error {
                code: "security_rejected",
                message: "PowerPoint record budget exceeded".into(),
                exit_code: 4,
            });
        }
        let version_instance = u16::from_le_bytes([data[at], data[at + 1]]);
        let rec_type = u16::from_le_bytes([data[at + 2], data[at + 3]]);
        let rec_len =
            u32::from_le_bytes([data[at + 4], data[at + 5], data[at + 6], data[at + 7]]) as usize;
        let body = at + 8;
        if body > to {
            break;
        }
        // Producers sometimes leave a stale length on the last record of a
        // container. Clamp to the container instead of failing the deck; the
        // record scan still ends at a known boundary.
        let end = body.saturating_add(rec_len).min(to);
        // recVer 0xF is the only reliable container marker; several record
        // types appear both as containers and as leaf atoms.
        let is_container = version_instance & 0x000f == 0x000f;
        match rec_type {
            // Only the slide containers hold the text that belongs to a page.
            // Masters (`1016`), notes (`1008`) and the outline lists (`4080`)
            // repeat or restate that text, so they are skipped: a master is
            // emitted before the first slide and would otherwise be credited to
            // page one.
            RT_SLIDE if is_container => {
                let mut slide = PptText {
                    slides: Vec::new(),
                    current: Some(String::new()),
                };
                walk_records(data, body, end, &mut slide, depth + 1, budget)?;
                out.slides.push(slide.current.unwrap_or_default());
            }
            // A text atom is always preceded by its TextHeaderAtom; requiring
            // that pair keeps binary payloads from being read as characters.
            RT_TEXT_CHARS if previous_type == RT_TEXT_HEADER => {
                if let Some(current) = out.current.as_mut() {
                    let units: Vec<u16> = data[body..end]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .copied()
                        .map(u16::from_le_bytes)
                        .collect();
                    current.push_str(&String::from_utf16_lossy(&units));
                    current.push('\n');
                }
            }
            RT_TEXT_BYTES if previous_type == RT_TEXT_HEADER => {
                if let Some(current) = out.current.as_mut() {
                    current.extend(data[body..end].iter().map(|b| cp1252(*b)));
                    current.push('\n');
                }
            }
            _ if is_container => {
                walk_records(data, body, end, out, depth + 1, budget)?;
            }
            _ => {}
        }
        previous_type = rec_type;
        at = end;
    }
    Ok(())
}

fn ppt_sections(stream: &[u8]) -> Result<Vec<Section>, Error> {
    // The document container header is the first record; walk from offset 0.
    let mut state = PptText {
        slides: Vec::new(),
        current: None,
    };
    let mut budget = MAX_RECORDS;
    walk_records(stream, 0, stream.len(), &mut state, 0, &mut budget)?;
    let mut sections = Vec::with_capacity(state.slides.len());
    for (index, text) in state.slides.into_iter().enumerate() {
        sections.push(Section {
            name: format!("Slide {}", index + 1),
            // Slide text uses `\r` for a paragraph break and `\v` for a soft
            // line break; both are line structure rather than characters.
            text: normalize_lines(&text.replace(['\r', '\u{0b}'], "\n"), true),
        });
    }
    // Blank pages are real (picture-only slides), so the emptiness check looks
    // at the whole deck rather than at individual pages.
    if sections.iter().all(|section| section.text.is_empty()) {
        return Err(unsupported(
            "PowerPoint stream contains no slide text; the deck may be picture-only",
        ));
    }
    Ok(sections)
}

// ── Entry point ─────────────────────────────────────────────────────────────

fn parse(kind: Kind, cfb: &Cfb) -> Result<Document, Error> {
    match kind {
        Kind::Doc => {
            let word = cfb
                .stream("WordDocument")
                .ok_or_else(|| invalid("CFB file has no WordDocument stream"))?;
            let word = cfb.stream_bytes(word)?;
            // `fWhichTblStm` selects 1Table or 0Table.
            let which = le_u16(&word, 0x0a)
                .map(|f| f & 0x0200 != 0)
                .unwrap_or(false);
            let table_name = if which { "1Table" } else { "0Table" };
            let table = cfb
                .stream(table_name)
                .or_else(|| cfb.stream("0Table"))
                .or_else(|| cfb.stream("1Table"))
                .ok_or_else(|| invalid("CFB file has no Word table stream"))?;
            let table = cfb.stream_bytes(table)?;
            let text = word_text(&word, &table)?;
            if text.trim().is_empty() {
                return Err(unsupported(
                    "Word document contains no stored body text (pictures or objects only)",
                ));
            }
            Ok(Document {
                format: kind.name(),
                text: text.clone(),
                // Word is one continuous text flow; a single section keeps the
                // section list non-empty for consumers that index into it.
                sections: vec![Section {
                    name: "Body".into(),
                    text,
                }],
            })
        }
        Kind::Xls => {
            let stream = cfb
                .stream("Workbook")
                .or_else(|| cfb.stream("Book"))
                .ok_or_else(|| invalid("CFB file has no Workbook stream"))?;
            let bytes = cfb.stream_bytes(stream)?;
            let sections = xls_text(&bytes)?;
            let text = sections
                .iter()
                .map(|section| format!("## {}\n{}", section.name, section.text))
                .collect::<Vec<_>>()
                .join("\n");
            Ok(Document {
                format: kind.name(),
                text,
                sections,
            })
        }
        Kind::Ppt => {
            let stream = cfb
                .stream("PowerPoint Document")
                .ok_or_else(|| invalid("CFB file has no PowerPoint Document stream"))?;
            let bytes = cfb.stream_bytes(stream)?;
            let sections = ppt_sections(&bytes)?;
            let text = sections
                .iter()
                .map(|section| format!("--- {} ---\n{}", section.name, section.text))
                .collect::<Vec<_>>()
                .join("\n\n");
            Ok(Document {
                format: kind.name(),
                text,
                sections,
            })
        }
    }
}

fn fail(report: &mut Report, error: Error) {
    report.status = "failed";
    report.exit_code = error.exit_code;
    report.diagnostics.push(Diagnostic {
        code: error.code.into(),
        message: error.message,
    });
}

pub fn extract(policy: &Policy, path: &Path, kind: Kind) -> ExtractionReport {
    extract_opened(policy, path, policy.open(path), Some(kind))
}

/// Read an OLE2 file without being told which family it is.
///
/// The compound file directory is the only authority: an extension can be
/// renamed, but a `WordDocument` stream can only come from Word.
pub fn extract_auto(policy: &Policy, path: &Path) -> ExtractionReport {
    extract_opened(policy, path, policy.open(path), None)
}

/// Which family a compound file belongs to, decided by its top-level streams.
pub fn kind_of(cfb: &Cfb) -> Option<Kind> {
    if cfb.stream("WordDocument").is_some() {
        Some(Kind::Doc)
    } else if cfb.stream("Workbook").is_some() || cfb.stream("Book").is_some() {
        Some(Kind::Xls)
    } else if cfb.stream("PowerPoint Document").is_some() {
        Some(Kind::Ppt)
    } else {
        None
    }
}

pub(crate) fn extract_opened(
    policy: &Policy,
    path: &Path,
    file: Result<File, Error>,
    requested: Option<Kind>,
) -> ExtractionReport {
    let start = Instant::now();
    let mut report = Report::new(path);
    report.engine = requested
        .map(Kind::engine)
        .unwrap_or("fileforge-legacy-ole2");
    report.fidelity = "stored_text_only_no_layout";
    let result = (|| {
        let file = file?;
        let size = file.metadata().map_err(Error::io)?.len();
        report.input.size_bytes = Some(size);
        let limit = policy.max_bytes.min(MAX_INPUT_BYTES);
        if size > limit {
            return Err(Error {
                code: "security_rejected",
                message: "Legacy Office input exceeds the byte budget".into(),
                exit_code: 4,
            });
        }
        let mut bytes = Vec::new();
        let read = file.take(limit + 1).read_to_end(&mut bytes);
        report.input.bytes_probed = bytes.len();
        read.map_err(Error::io)?;
        if bytes.len() as u64 > limit {
            return Err(Error {
                code: "security_rejected",
                message: "Legacy Office input exceeds the actual read byte budget".into(),
                exit_code: 4,
            });
        }
        let cfb = Cfb::open(bytes)?;
        let kind = match requested {
            Some(kind) => kind,
            None => kind_of(&cfb).ok_or_else(|| {
                unsupported(
                    "OLE2 compound file holds no Word, Excel or PowerPoint document streams",
                )
            })?,
        };
        report.engine = kind.engine();
        report.input.detected_format = Some(kind.format());
        report.input.evidence = Some("bounded_ole2_stream_parse");
        parse(kind, &cfb)
    })();
    match result {
        Ok(document) => {
            report.status = "success";
            report.exit_code = 0;
            report.duration_ms = start.elapsed().as_millis();
            ExtractionReport {
                report,
                document: Some(document),
            }
        }
        Err(error) => {
            fail(&mut report, error);
            report.duration_ms = start.elapsed().as_millis();
            ExtractionReport {
                report,
                document: None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn biff_record(out: &mut Vec<u8>, id: u16, body: &[u8]) {
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&(body.len() as u16).to_le_bytes());
        out.extend_from_slice(body);
    }

    fn biff_string_formula(out: &mut Vec<u8>) {
        let mut formula = [0; 22];
        formula[12..14].fill(0xff);
        biff_record(out, 0x0006, &formula);
    }

    #[test]
    fn xls_formula_strings_follow_their_worksheet_offsets() {
        let bof = &[0, 6, 16, 0];
        let mut workbook = Vec::new();
        biff_record(&mut workbook, 0x0809, &[0, 6, 5, 0]);
        biff_record(&mut workbook, 0x0085, b"\0\0\0\0\0\0\x03\0One");
        biff_record(&mut workbook, 0x0085, b"\0\0\0\0\0\0\x03\0Two");
        biff_record(&mut workbook, 0x000a, &[]);
        let first_offset = workbook.len() as u32;
        workbook[12..16].copy_from_slice(&first_offset.to_le_bytes());
        biff_record(&mut workbook, 0x0809, bof);
        biff_string_formula(&mut workbook);
        biff_record(&mut workbook, 0x04bc, &[]); // Shared formula descriptor.
        biff_record(&mut workbook, 0x0207, &[5, 0, 0, b'A']);
        let mut wide = vec![1];
        wide.extend(utf16("中😀"));
        biff_record(&mut workbook, 0x003c, &wide);
        biff_record(&mut workbook, 0x003c, &[0, b'B']);
        biff_record(&mut workbook, 0x000a, &[]);
        let second_offset = workbook.len() as u32;
        workbook[27..31].copy_from_slice(&second_offset.to_le_bytes());
        biff_record(&mut workbook, 0x0809, bof);
        biff_string_formula(&mut workbook);
        biff_record(&mut workbook, 0x0207, b"\x06\0\0second");
        biff_record(&mut workbook, 0x000a, &[]);

        let sections = xls_text(&workbook).unwrap();
        assert_eq!(sections[0].name, "One");
        assert_eq!(sections[0].text, "A中😀B\n");
        assert_eq!(sections[1].name, "Two");
        assert_eq!(sections[1].text, "second\n");
    }

    #[test]
    fn xls_formula_cache_is_rejected_when_truncated_and_ignored_when_unrelated() {
        let mut workbook = Vec::new();
        biff_string_formula(&mut workbook);
        biff_record(&mut workbook, 0x000a, &[]);
        biff_record(&mut workbook, 0x0207, b"\x02\0\0x");
        assert_eq!(xls_text(&workbook).unwrap()[0].text, "");

        biff_string_formula(&mut workbook);
        biff_record(&mut workbook, 0x0207, b"\x02\0\0x");
        assert_eq!(xls_text(&workbook).unwrap_err().code, "invalid_legacy");
    }

    #[test]
    fn rk_values_decode_both_encodings() {
        // Integer 42 shifted left by two, with the integer flag set.
        assert_eq!(rk_value((42 << 2) | 0x02), 42.0);
        // The same integer divided by 100.
        assert_eq!(rk_value((4230 << 2) | 0x03), 42.3);
        // A truncated IEEE double: 1.0 has 0x3FF0_0000 in its high word.
        assert_eq!(rk_value(0x3ff0_0000), 1.0);
    }

    #[test]
    fn word_control_characters_become_text_structure() {
        assert_eq!(normalize_word("a\rb\u{7}c\u{c}d"), "a\nb\tc\nd");
        assert_eq!(
            normalize_word("a\u{13}field\u{14}value\u{15}"),
            "afieldvalue"
        );
    }

    #[test]
    fn numbers_are_formatted_without_trailing_zeros() {
        assert_eq!(format_number(3.0), "3");
        assert_eq!(format_number(3.5), "3.5");
        assert_eq!(format_number(-0.0), "0");
        assert_eq!(format_number(0.25), "0.25");
    }

    #[test]
    fn large_numbers_keep_their_digits() {
        // These print without a decimal point, so trimming zeros would turn
        // 1e20 into "1" and 1e15 into "1".
        assert_eq!(format_number(1e15), "1000000000000000");
        assert_eq!(format_number(1e20), "100000000000000000000");
        assert_eq!(format_number(1234567890123456.0), "1234567890123456");
    }

    #[test]
    fn encrypted_word_is_rejected() {
        let mut word = vec![0u8; 0x200];
        word[0..2].copy_from_slice(&0xa5ecu16.to_le_bytes());
        word[0x0a..0x0c].copy_from_slice(&0x0100u16.to_le_bytes());
        let error = word_text(&word, &[]).unwrap_err();
        assert_eq!(error.code, "encrypted_document");
    }

    const RT_MAIN_MASTER: u16 = 1016;

    fn record(version: u16, kind: u16, body: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + body.len());
        out.extend_from_slice(&version.to_le_bytes());
        out.extend_from_slice(&kind.to_le_bytes());
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(body);
        out
    }

    fn utf16(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn ppt_text_atoms_are_collected_per_slide() {
        let mut atom = Vec::new();
        atom.extend(record(0, RT_TEXT_HEADER, &0u32.to_le_bytes()));
        atom.extend(record(0, RT_TEXT_CHARS, &utf16("hello")));
        let slide = record(0x000f, RT_SLIDE, &atom);

        let sections = ppt_sections(&slide).unwrap();
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].text, "hello");
    }

    #[test]
    fn ppt_master_text_is_not_credited_to_the_first_slide() {
        // Masters precede the slide containers and restate placeholder text, so
        // only text inside a slide may reach the output.
        let mut master_body = Vec::new();
        master_body.extend(record(0, RT_TEXT_HEADER, &8u32.to_le_bytes()));
        master_body.extend(record(0, RT_TEXT_CHARS, &utf16("Master")));

        let mut slide_body = Vec::new();
        slide_body.extend(record(0, RT_TEXT_HEADER, &1u32.to_le_bytes()));
        slide_body.extend(record(0, RT_TEXT_CHARS, &utf16("Body")));

        let mut stream = record(0x000f, RT_MAIN_MASTER, &master_body);
        stream.extend(record(0x000f, RT_SLIDE, &slide_body));

        let sections = ppt_sections(&stream).unwrap();
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].text, "Body");
    }

    #[test]
    fn ppt_text_bytes_atoms_use_cp1252() {
        let mut atom = Vec::new();
        atom.extend(record(0, RT_TEXT_HEADER, &0u32.to_le_bytes()));
        atom.extend(record(0, RT_TEXT_BYTES, b"caf\xe9"));
        let slide = record(0x000f, RT_SLIDE, &atom);

        let sections = ppt_sections(&slide).unwrap();
        assert_eq!(sections[0].text, "café");
    }

    #[test]
    fn missing_text_atoms_are_unsupported_not_empty() {
        let error = ppt_sections(&[]).unwrap_err();
        assert_eq!(error.code, "unsupported_legacy");
    }
}
