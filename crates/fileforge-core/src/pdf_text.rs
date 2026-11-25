//! Bounded PDF **text layer** extraction.
//!
//! This is not a renderer, a validator, or a layout engine. It reads the
//! stored object graph, decodes content streams, and maps shown string codes to
//! Unicode through the document's own `ToUnicode` CMaps (or the built-in
//! WinAnsi table for simple fonts). No fonts are loaded, no glyphs are drawn,
//! no JavaScript, forms, annotations or attachments are executed or followed,
//! and no external process is started.
//!
//! Deliberate boundaries:
//! - Encrypted documents are rejected, not brute-forced.
//! - Pages whose content streams show no text are reported as `needs_ocr`
//!   instead of returning an empty success (a scanned page must not pass as an
//!   extracted document).
//! - Codes that cannot be mapped are emitted as U+FFFD and counted; they never
//!   silently become plausible text.
//! - Every read is bounded and every budget failure is a hard error.
#[path = "pdf_tables.rs"]
mod pdf_tables;
pub use pdf_tables::{Cell as TableCell, Table};

use crate::{Diagnostic, Error, Format, Policy, Report};
use serde::Serialize;
use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;
use std::time::Instant;

/// Source-file ceiling for a text-layer pass. Larger than the OOXML strict
/// subset because PDF page content is usually compressed and object graphs are
/// spread across the whole file.
pub const MAX_INPUT_BYTES: u64 = 64 * 1024 * 1024;
/// Independent structural inspection ceiling, including explicit samples.
pub const MAX_INFO_INPUT_BYTES: u64 = 128 * 1024 * 1024;
pub const MAX_INFO_SAMPLE_PAGES: usize = 8;
pub const MAX_INFO_SAMPLE_SELECTION_BYTES: usize = MAX_INFO_SAMPLE_PAGES * 10;
/// Decoded bytes for one stream (content, CMap, object stream, xref stream).
pub const MAX_STREAM_BYTES: usize = 32 * 1024 * 1024;
/// Decoded bytes across the whole document.
pub const MAX_TOTAL_DECODED: usize = 128 * 1024 * 1024;
pub const MAX_PAGES: usize = 5000;
pub const MAX_PAGE_SELECTION_BYTES: usize = MAX_PAGES * 10;
pub const MAX_OBJECTS: usize = 200_000;
pub const MAX_DEPTH: usize = 32;
pub const MAX_CONTENT_OPS: usize = 5_000_000;
pub const MAX_OUTPUT_CHARS: usize = 8 * 1024 * 1024;
/// Serialized report ceiling (extracted text plus page records).
pub const MAX_JSON_BYTES: usize = 32 * 1024 * 1024;
/// Nested indirect-reference resolution depth.
const MAX_REF_DEPTH: usize = 8;
/// Cross-reference sections followed through `/Prev` before giving up.
const MAX_XREF_SECTIONS: usize = 64;
const MAX_STREAM_FILTERS: usize = 16;

fn invalid(message: impl Into<String>) -> Error {
    Error {
        code: "invalid_pdf",
        message: message.into(),
        exit_code: 2,
    }
}
fn unsupported(message: impl Into<String>) -> Error {
    Error {
        code: "unsupported_pdf",
        message: message.into(),
        exit_code: 3,
    }
}
fn budget(message: impl Into<String>) -> Error {
    Error {
        code: "security_rejected",
        message: message.into(),
        exit_code: 4,
    }
}

fn is_local_decode_error(error: &Error) -> bool {
    matches!(error.code, "invalid_pdf" | "unsupported_pdf")
}

fn optional_object<T>(
    strict_structure: bool,
    result: Result<T, Error>,
) -> Result<Option<T>, Error> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if !strict_structure && is_local_decode_error(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

// ── Object model ────────────────────────────────────────────────────────────

#[derive(Clone, Debug)]
enum Obj {
    Null,
    Bool,
    Int(i64),
    Real(f64),
    Str(Vec<u8>),
    Name(String),
    Array(Vec<Obj>),
    Dict(BTreeMap<String, Obj>),
    Stream(Rc<StreamObj>),
    Ref(u32),
}

#[derive(Clone, Debug)]
struct StreamObj {
    dict: BTreeMap<String, Obj>,
    raw: Range<usize>,
}

impl Obj {
    fn as_int(&self) -> Option<i64> {
        match self {
            Self::Int(v) => Some(*v),
            Self::Real(v) => Some(*v as i64),
            _ => None,
        }
    }
    fn as_real(&self) -> Option<f64> {
        match self {
            Self::Int(v) => Some(*v as f64),
            Self::Real(v) => Some(*v),
            _ => None,
        }
    }
    fn as_name(&self) -> Option<&str> {
        match self {
            Self::Name(v) => Some(v.as_str()),
            _ => None,
        }
    }
    fn as_array(&self) -> Option<&[Obj]> {
        match self {
            Self::Array(v) => Some(v.as_slice()),
            _ => None,
        }
    }
    fn as_dict(&self) -> Option<&BTreeMap<String, Obj>> {
        match self {
            Self::Dict(v) => Some(v),
            Self::Stream(v) => Some(&v.dict),
            _ => None,
        }
    }
}

// ── Lexer ───────────────────────────────────────────────────────────────────

fn is_ws(b: u8) -> bool {
    matches!(b, 0x00 | 0x09 | 0x0a | 0x0c | 0x0d | 0x20)
}
fn is_delim(b: u8) -> bool {
    matches!(
        b,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

struct Lexer<'a> {
    b: &'a [u8],
    i: usize,
    nodes: usize,
}

impl<'a> Lexer<'a> {
    fn new(b: &'a [u8]) -> Self {
        Self { b, i: 0, nodes: 0 }
    }
    fn skip_ws(&mut self) {
        loop {
            while self.i < self.b.len() && is_ws(self.b[self.i]) {
                self.i += 1;
            }
            if self.i < self.b.len() && self.b[self.i] == b'%' {
                while self.i < self.b.len() && !matches!(self.b[self.i], b'\r' | b'\n') {
                    self.i += 1;
                }
                continue;
            }
            break;
        }
    }
    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }
    fn starts_with(&self, s: &[u8]) -> bool {
        self.b[self.i..].starts_with(s)
    }
    fn count(&mut self) -> Result<(), Error> {
        self.nodes += 1;
        if self.nodes > MAX_OBJECTS * 16 {
            return Err(budget("PDF object token budget exceeded"));
        }
        Ok(())
    }

    fn object(&mut self, depth: usize) -> Result<Obj, Error> {
        if depth > MAX_DEPTH {
            return Err(budget("PDF object nesting depth exceeded"));
        }
        self.count()?;
        self.skip_ws();
        let Some(c) = self.peek() else {
            return Err(invalid("Unexpected end of PDF object data"));
        };
        match c {
            b'/' => self.name(),
            b'(' => self.literal_string(),
            b'<' => {
                if self.starts_with(b"<<") {
                    self.dict(depth)
                } else {
                    self.hex_string()
                }
            }
            b'[' => {
                self.i += 1;
                let mut items = Vec::new();
                loop {
                    self.skip_ws();
                    match self.peek() {
                        None => return Err(invalid("Unterminated PDF array")),
                        Some(b']') => {
                            self.i += 1;
                            return Ok(Obj::Array(items));
                        }
                        Some(_) => items.push(self.object(depth + 1)?),
                    }
                }
            }
            b't' => {
                if self.starts_with(b"true") {
                    self.i += 4;
                    Ok(Obj::Bool)
                } else {
                    Err(invalid("Unexpected PDF keyword"))
                }
            }
            b'f' => {
                if self.starts_with(b"false") {
                    self.i += 5;
                    Ok(Obj::Bool)
                } else {
                    Err(invalid("Unexpected PDF keyword"))
                }
            }
            b'n' => {
                if self.starts_with(b"null") {
                    self.i += 4;
                    Ok(Obj::Null)
                } else {
                    Err(invalid("Unexpected PDF keyword"))
                }
            }
            b'+' | b'-' | b'.' | b'0'..=b'9' => self.number_or_ref(),
            _ => Err(invalid("Unexpected byte where a PDF object was expected")),
        }
    }

    fn name(&mut self) -> Result<Obj, Error> {
        self.i += 1; // '/'
        let mut out = Vec::new();
        while let Some(c) = self.peek() {
            if is_ws(c) || is_delim(c) {
                break;
            }
            if c == b'#' {
                let hex = self
                    .b
                    .get(self.i + 1..self.i + 3)
                    .ok_or_else(|| invalid("Truncated PDF name escape"))?;
                let text =
                    std::str::from_utf8(hex).map_err(|_| invalid("Invalid PDF name escape"))?;
                let value =
                    u8::from_str_radix(text, 16).map_err(|_| invalid("Invalid PDF name escape"))?;
                out.push(value);
                self.i += 3;
                continue;
            }
            out.push(c);
            self.i += 1;
            if out.len() > 512 {
                return Err(invalid("PDF name too long"));
            }
        }
        Ok(Obj::Name(String::from_utf8_lossy(&out).into_owned()))
    }

    fn literal_string(&mut self) -> Result<Obj, Error> {
        self.i += 1; // '('
        let mut out = Vec::new();
        let mut nest = 1usize;
        while let Some(c) = self.peek() {
            self.i += 1;
            match c {
                b'\\' => {
                    let Some(e) = self.peek() else {
                        break;
                    };
                    self.i += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(0x08),
                        b'f' => out.push(0x0c),
                        b'(' => out.push(b'('),
                        b')' => out.push(b')'),
                        b'\\' => out.push(b'\\'),
                        b'\r' => {
                            if self.peek() == Some(b'\n') {
                                self.i += 1;
                            }
                        }
                        b'\n' => {}
                        b'0'..=b'7' => {
                            let mut value = u16::from(e - b'0');
                            for _ in 0..2 {
                                match self.peek() {
                                    Some(d @ b'0'..=b'7') => {
                                        value = value * 8 + u16::from(d - b'0');
                                        self.i += 1;
                                    }
                                    _ => break,
                                }
                            }
                            out.push((value & 0xff) as u8);
                        }
                        other => out.push(other),
                    }
                }
                b'(' => {
                    nest += 1;
                    out.push(c);
                }
                b')' => {
                    nest -= 1;
                    if nest == 0 {
                        return Ok(Obj::Str(out));
                    }
                    out.push(c);
                }
                other => out.push(other),
            }
            if out.len() > MAX_STREAM_BYTES {
                return Err(budget("PDF string literal exceeds budget"));
            }
        }
        Err(invalid("Unterminated PDF string literal"))
    }

    fn hex_string(&mut self) -> Result<Obj, Error> {
        self.i += 1; // '<'
        let mut nibbles = Vec::new();
        while let Some(c) = self.peek() {
            if c == b'>' {
                self.i += 1;
                if nibbles.len() % 2 == 1 {
                    nibbles.push(0);
                }
                let mut out = Vec::with_capacity(nibbles.len() / 2);
                for pair in nibbles.chunks(2) {
                    out.push((pair[0] << 4) | pair[1]);
                }
                return Ok(Obj::Str(out));
            }
            self.i += 1;
            let value = match c {
                b'0'..=b'9' => c - b'0',
                b'a'..=b'f' => c - b'a' + 10,
                b'A'..=b'F' => c - b'A' + 10,
                b if is_ws(b) => continue,
                _ => return Err(invalid("Invalid hexadecimal digit in PDF string")),
            };
            nibbles.push(value);
            if nibbles.len() > MAX_STREAM_BYTES * 2 {
                return Err(budget("PDF hex string exceeds budget"));
            }
        }
        Err(invalid("Unterminated PDF hex string"))
    }

    fn number_or_ref(&mut self) -> Result<Obj, Error> {
        self.skip_ws();
        let start = self.i;
        if matches!(self.peek(), Some(b'+') | Some(b'-')) {
            self.i += 1;
        }
        let mut digits = 0usize;
        let mut dot = false;
        while let Some(c) = self.peek() {
            match c {
                b'0'..=b'9' => {
                    digits += 1;
                    self.i += 1;
                }
                b'.' if !dot => {
                    dot = true;
                    self.i += 1;
                }
                _ => break,
            }
        }
        if digits == 0 {
            return Err(invalid("Malformed number in PDF object"));
        }
        let text = std::str::from_utf8(&self.b[start..self.i]).unwrap_or("0");
        if dot {
            let value: f64 = text.parse().map_err(|_| invalid("Malformed PDF real"))?;
            if !value.is_finite() {
                return Err(invalid("Non-finite PDF real"));
            }
            return Ok(Obj::Real(value));
        }
        let value: i64 = text.parse().map_err(|_| invalid("Malformed PDF integer"))?;
        // `num gen R` is an indirect reference; only integers can start one.
        let save = self.i;
        self.skip_ws();
        let gen_start = self.i;
        let mut gen_digits = 0usize;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            gen_digits += 1;
            self.i += 1;
        }
        if gen_digits > 0 {
            let gen_text = std::str::from_utf8(&self.b[gen_start..self.i]).unwrap_or("");
            self.skip_ws();
            if self.peek() == Some(b'R') {
                self.i += 1;
                let gen: u16 = gen_text.parse().unwrap_or(0);
                if value < 0 || value > i64::from(u32::MAX) {
                    return Err(invalid("PDF object number out of range"));
                }
                let _ = gen;
                return Ok(Obj::Ref(value as u32));
            }
        }
        self.i = save;
        Ok(Obj::Int(value))
    }

    fn dict(&mut self, depth: usize) -> Result<Obj, Error> {
        self.i += 2; // '<<'
        let mut map = BTreeMap::new();
        loop {
            self.skip_ws();
            match self.peek() {
                None => return Err(invalid("Unterminated PDF dictionary")),
                Some(b'>') => {
                    if self.starts_with(b">>") {
                        self.i += 2;
                        return Ok(Obj::Dict(map));
                    }
                    return Err(invalid("Malformed PDF dictionary terminator"));
                }
                Some(b'/') => {
                    let key = match self.name()? {
                        Obj::Name(name) => name,
                        _ => unreachable!(),
                    };
                    self.skip_ws();
                    if self.peek() == Some(b'>') && self.starts_with(b">>") {
                        map.insert(key, Obj::Null);
                        continue;
                    }
                    let value = self.object(depth + 1)?;
                    map.insert(key, value);
                    if map.len() > 4096 {
                        return Err(budget("PDF dictionary entry budget exceeded"));
                    }
                }
                Some(_) => {
                    // Tolerate stray entries from producers that emit junk.
                    let _ = self.object(depth + 1)?;
                }
            }
        }
    }
}

// ── Filters ─────────────────────────────────────────────────────────────────

fn png_unpredict(data: &[u8], columns: usize, colors: usize, bpc: usize) -> Result<Vec<u8>, Error> {
    if columns == 0 || colors == 0 || !matches!(bpc, 1 | 2 | 4 | 8 | 16) {
        return Err(unsupported("Unsupported PDF predictor parameters"));
    }
    let bpp = (colors * bpc).div_ceil(8);
    let row_len = (columns * colors * bpc).div_ceil(8);
    let stride = row_len + 1;
    if stride == 0 {
        return Err(invalid("Invalid PDF predictor row length"));
    }
    let rows = data.len() / stride;
    let mut out = Vec::with_capacity(rows * row_len);
    let mut prev = vec![0u8; row_len];
    for row in 0..rows {
        let base = row * stride;
        let ft = data[base];
        let src = &data[base + 1..base + stride];
        let mut cur = vec![0u8; row_len];
        for i in 0..row_len {
            let raw = src.get(i).copied().unwrap_or(0);
            let left = if i >= bpp { cur[i - bpp] } else { 0 };
            let up = prev[i];
            let up_left = if i >= bpp { prev[i - bpp] } else { 0 };
            cur[i] = match ft {
                0 => raw,
                1 => raw.wrapping_add(left),
                2 => raw.wrapping_add(up),
                3 => raw.wrapping_add(((u16::from(left) + u16::from(up)) / 2) as u8),
                4 => {
                    let p = i32::from(left) + i32::from(up) - i32::from(up_left);
                    let pa = (p - i32::from(left)).abs();
                    let pb = (p - i32::from(up)).abs();
                    let pc = (p - i32::from(up_left)).abs();
                    let pred = if pa <= pb && pa <= pc {
                        left
                    } else if pb <= pc {
                        up
                    } else {
                        up_left
                    };
                    raw.wrapping_add(pred)
                }
                _ => return Err(unsupported("Unsupported PNG predictor filter type in PDF")),
            };
        }
        out.extend_from_slice(&cur);
        prev = cur;
    }
    Ok(out)
}

fn flate_decode(data: &[u8], limit: usize, out: &mut Vec<u8>) -> Result<(), Error> {
    use std::io::Read as _;
    let mut decoder = flate2::read::ZlibDecoder::new(data);
    let mut buf = [0u8; 16 * 1024];
    loop {
        let read = decoder
            .read(&mut buf)
            .map_err(|_| invalid("Corrupt Flate stream in PDF"))?;
        if read == 0 {
            break;
        }
        if out.len() + read > limit {
            return Err(budget("Decoded PDF stream exceeds byte budget"));
        }
        out.extend_from_slice(&buf[..read]);
    }
    Ok(())
}

fn ascii_hex_decode(data: &[u8], limit: usize, out: &mut Vec<u8>) -> Result<(), Error> {
    let mut pending = None;
    for &c in data {
        if c == b'>' {
            break;
        }
        let v = match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            b'A'..=b'F' => c - b'A' + 10,
            b if is_ws(b) => continue,
            _ => return Err(invalid("Invalid ASCIIHex PDF stream")),
        };
        if let Some(high) = pending.take() {
            out.push(high | v);
        } else {
            if out.len() == limit {
                return Err(budget("ASCIIHex PDF stream exceeds byte budget"));
            }
            pending = Some(v << 4);
        }
    }
    if let Some(high) = pending {
        out.push(high);
    }
    Ok(())
}

fn ascii85_decode(data: &[u8], limit: usize, out: &mut Vec<u8>) -> Result<(), Error> {
    let mut group = [0u8; 5];
    let mut n = 0usize;
    let mut iter = data.iter().copied().peekable();
    if iter.peek() == Some(&b'<') {
        // Optional `<~` prefix.
        let mut clone = iter.clone();
        clone.next();
        if clone.peek() == Some(&b'~') {
            iter.next();
            iter.next();
        }
    }
    for c in iter {
        if c == b'~' {
            break;
        }
        if is_ws(c) {
            continue;
        }
        if c == b'z' && n == 0 {
            out.extend_from_slice(&[0, 0, 0, 0]);
            if out.len() > limit {
                return Err(budget("ASCII85 PDF stream exceeds byte budget"));
            }
            continue;
        }
        if !(b'!'..=b'u').contains(&c) {
            return Err(invalid("Invalid ASCII85 PDF stream"));
        }
        group[n] = c - b'!';
        n += 1;
        if n == 5 {
            let mut value = 0u32;
            for digit in group {
                value = value
                    .checked_mul(85)
                    .and_then(|v| v.checked_add(u32::from(digit)))
                    .ok_or_else(|| invalid("ASCII85 group overflow"))?;
            }
            out.extend_from_slice(&value.to_be_bytes());
            n = 0;
            if out.len() > limit {
                return Err(budget("ASCII85 PDF stream exceeds byte budget"));
            }
        }
    }
    if n > 1 {
        for slot in group.iter_mut().skip(n) {
            *slot = 84;
        }
        let mut value = 0u32;
        for digit in group {
            value = value
                .checked_mul(85)
                .and_then(|v| v.checked_add(u32::from(digit)))
                .ok_or_else(|| invalid("ASCII85 group overflow"))?;
        }
        let bytes = value.to_be_bytes();
        out.extend_from_slice(&bytes[..n - 1]);
    }
    if out.len() > limit {
        return Err(budget("ASCII85 PDF stream exceeds byte budget"));
    }
    Ok(())
}

/// `RunLengthDecode` (PDF 1.0 era): a control byte selects a literal run or a
/// repeated byte run, and 128 ends the stream.
fn run_length_decode(data: &[u8], limit: usize, out: &mut Vec<u8>) -> Result<(), Error> {
    let mut i = 0usize;
    while i < data.len() {
        let control = data[i];
        i += 1;
        match control {
            128 => break,
            0..=127 => {
                let count = usize::from(control) + 1;
                let end = i.saturating_add(count).min(data.len());
                out.extend_from_slice(&data[i..end]);
                i = end;
            }
            _ => {
                let Some(&byte) = data.get(i) else {
                    return Err(invalid("Truncated RunLengthDecode run"));
                };
                i += 1;
                let count = 257 - usize::from(control);
                out.extend(std::iter::repeat_n(byte, count));
            }
        }
        if out.len() > limit {
            return Err(budget("RunLength PDF stream exceeds byte budget"));
        }
    }
    Ok(())
}

/// PDF `LZWDecode`: 9- to 12-bit MSB-first codes, 256 clears the table and 257
/// ends the data. PDF makes the code width grow one code early
/// (`/EarlyChange 1`, the default), which is the opposite of TIFF.
fn lzw_decode(
    data: &[u8],
    limit: usize,
    early_change: bool,
    out: &mut Vec<u8>,
) -> Result<(), Error> {
    const CLEAR: u16 = 256;
    const EOD: u16 = 257;
    const MAX_CODES: usize = 4096;

    let mut table: Vec<Vec<u8>> = Vec::with_capacity(MAX_CODES);
    let reset = |table: &mut Vec<Vec<u8>>| {
        table.clear();
        table.extend((0u16..256).map(|b| vec![b as u8]));
        table.push(Vec::new()); // 256: clear
        table.push(Vec::new()); // 257: end of data
    };
    reset(&mut table);
    let mut width = 9usize;
    let mut previous: Option<Vec<u8>> = None;
    let total_bits = data.len() * 8;
    let mut bit = 0usize;

    while bit + width <= total_bits {
        let byte = bit / 8;
        let shift = bit % 8;
        // Read three bytes so a 12-bit code can straddle a byte boundary.
        let mut window = 0u32;
        for offset in 0..3 {
            window = (window << 8) | u32::from(data.get(byte + offset).copied().unwrap_or(0));
        }
        let code = ((window >> (24 - shift - width)) as u16) & ((1u16 << width) - 1);
        bit += width;

        match code {
            CLEAR => {
                reset(&mut table);
                width = 9;
                previous = None;
                continue;
            }
            EOD => break,
            _ => {}
        }
        let entry = match table.get(code as usize) {
            Some(entry) if !entry.is_empty() => entry.clone(),
            _ if code as usize == table.len() => {
                // The KwKwK case: the code names the entry being built, so it
                // is the previous entry plus its own first byte.
                let Some(previous) = previous.clone() else {
                    return Err(invalid("LZW stream starts with an undefined code"));
                };
                let mut entry = previous;
                let first = entry.first().copied().unwrap_or(0);
                entry.push(first);
                entry
            }
            // A code beyond the table means the stream is corrupt.
            _ => return Err(invalid("LZW code is out of range in PDF stream")),
        };
        if out.len().saturating_add(entry.len()) > limit {
            return Err(budget("LZW PDF stream exceeds byte budget"));
        }
        out.extend_from_slice(&entry);
        if let Some(previous) = previous {
            if table.len() < MAX_CODES {
                let mut added = previous;
                added.push(entry[0]);
                table.push(added);
            }
        }
        previous = Some(entry);
        let early = usize::from(early_change);
        if width < 12 && table.len() + early >= (1usize << width) && table.len() < MAX_CODES {
            width += 1;
        }
    }
    Ok(())
}

// ── Document ────────────────────────────────────────────────────────────────
#[derive(Clone, Copy)]
enum XrefEntry {
    Offset(usize),
    Compressed(u32, u32),
    Free,
}

struct Pdf {
    bytes: Vec<u8>,
    xref: BTreeMap<u32, XrefEntry>,
    trailer: BTreeMap<String, Obj>,
    cache: HashMap<u32, Obj>,
    fonts: HashMap<u32, Rc<FontDecoder>>,
    cached_font_entries: usize,
    decoded_total: usize,
    filter_input_total: usize,
    page_tree_nodes: usize,
    content_ops: usize,
    cmap_budget: CmapBudget,
    reconstructed: bool,
    strict_structure: bool,
    /// Lazily built `number -> offset` map from a whole-file scan. Built at most
    /// once; a per-object rescan would be quadratic on a damaged file.
    scanned: Option<BTreeMap<u32, usize>>,
}

impl Pdf {
    fn load(bytes: Vec<u8>, strict_structure: bool) -> Result<Self, Error> {
        if !bytes.starts_with(b"%PDF-") {
            return Err(Error {
                code: "ooxml_container_mismatch",
                message:
                    "Input does not begin with a PDF header; a filename extension does not determine the container. No page was decoded."
                        .into(),
                exit_code: 3,
            });
        }
        let mut pdf = Self {
            bytes,
            xref: BTreeMap::new(),
            trailer: BTreeMap::new(),
            cache: HashMap::new(),
            fonts: HashMap::new(),
            cached_font_entries: 0,
            decoded_total: 0,
            filter_input_total: 0,
            page_tree_nodes: 0,
            content_ops: 0,
            cmap_budget: CmapBudget::default(),
            reconstructed: false,
            strict_structure,
            scanned: None,
        };
        match pdf.read_xref_chain() {
            Ok(()) if !pdf.xref.is_empty() => {}
            Ok(()) if strict_structure => {
                return Err(invalid("PDF cross-reference table is empty"))
            }
            Err(error) if strict_structure || !is_local_decode_error(&error) => return Err(error),
            _ => pdf.reconstruct()?,
        }
        if pdf.trailer.contains_key("Encrypt") {
            return Err(Error {
                code: "encrypted_pdf",
                message: "PDF is encrypted (trailer /Encrypt). FileForge does not decrypt or brute-force passwords; no text layer was read."
                    .into(),
                exit_code: 3,
            });
        }
        if !strict_structure && !pdf.trailer.contains_key("Root") {
            pdf.find_catalog()?;
        }
        Ok(pdf)
    }

    fn read_xref_chain(&mut self) -> Result<(), Error> {
        let tail_start = self.bytes.len().saturating_sub(4096);
        let tail = &self.bytes[tail_start..];
        let Some(pos) = find_last(tail, b"startxref") else {
            return Err(invalid("PDF has no startxref"));
        };
        let mut lx = Lexer::new(tail);
        lx.i = pos + b"startxref".len();
        lx.skip_ws();
        let Obj::Int(mut offset) = lx.number_or_ref()? else {
            return Err(invalid("PDF startxref is not an integer"));
        };
        let mut seen = Vec::new();
        for _ in 0..MAX_XREF_SECTIONS {
            if offset < 0 || offset as usize >= self.bytes.len() {
                return Err(invalid("PDF xref offset is outside the file"));
            }
            let at = offset as usize;
            if seen.contains(&at) {
                return Err(invalid("PDF xref chain contains a cycle"));
            }
            seen.push(at);
            let next = if self.bytes[at..].starts_with(b"xref") {
                self.read_classic_xref(at)?
            } else {
                self.read_xref_stream(at)?
            };
            match next {
                Some(prev) if prev >= 0 => offset = prev,
                _ => return Ok(()),
            }
        }
        Err(budget("PDF cross-reference section budget exceeded"))
    }

    fn read_classic_xref(&mut self, at: usize) -> Result<Option<i64>, Error> {
        let mut lx = Lexer::new(&self.bytes);
        lx.i = at + 4; // "xref"
        loop {
            lx.skip_ws();
            if lx.starts_with(b"trailer") {
                lx.i += 7;
                lx.skip_ws();
                let Obj::Dict(dict) = lx.object(0)? else {
                    return Err(invalid("PDF trailer is not a dictionary"));
                };
                if self.strict_structure && dict.contains_key("XRefStm") {
                    return Err(unsupported(
                        "PDF page selection and recovery do not support hybrid cross-reference tables",
                    ));
                }
                // `/Prev` is read from *this* trailer. The merged map below only
                // keeps the newest Root/Encrypt/Size/Info, so a previous-section
                // offset read back from it would always be absent and the chain
                // would stop after the first section of an incremental update.
                let previous = dict.get("Prev").and_then(Obj::as_int).filter(|v| *v > 0);
                for (k, v) in dict {
                    if k == "Root" || k == "Encrypt" || k == "Size" || k == "Info" {
                        self.trailer.entry(k).or_insert(v);
                    }
                }
                return Ok(previous);
            }
            let start = lx.number_or_ref()?.as_int().unwrap_or(-1);
            let count = lx.number_or_ref()?.as_int().unwrap_or(-1);
            if start < 0
                || !(0..=100_000).contains(&count)
                || start > i64::from(u32::MAX) + 1 - count
            {
                return Err(invalid("Malformed PDF xref subsection header"));
            }
            for index in 0..count {
                lx.skip_ws();
                let off = lx.number_or_ref()?.as_int().unwrap_or(-1);
                let _gen = lx.number_or_ref()?.as_int().unwrap_or(0);
                lx.skip_ws();
                let kind = lx
                    .peek()
                    .ok_or_else(|| invalid("Truncated PDF xref entry"))?;
                lx.i += 1;
                let number = (start + index) as u32;
                match kind {
                    b'n' if off > 0
                        && (!self.strict_structure || (off as u64) < self.bytes.len() as u64) =>
                    {
                        self.xref
                            .entry(number)
                            .or_insert(XrefEntry::Offset(off as usize));
                    }
                    b'f' if self.strict_structure => {
                        self.xref.entry(number).or_insert(XrefEntry::Free);
                    }
                    _ if self.strict_structure => {
                        return Err(invalid("PDF xref entry has an invalid kind or offset"))
                    }
                    _ => {}
                }
            }
            if self.xref.len() > MAX_OBJECTS {
                return Err(budget("PDF cross-reference table exceeds budget"));
            }
        }
    }

    fn read_xref_stream(&mut self, at: usize) -> Result<Option<i64>, Error> {
        let (_, obj) = self.parse_indirect_at(at)?;
        let Obj::Stream(stream) = obj else {
            return Err(invalid("PDF xref offset does not point at an xref stream"));
        };
        if stream.dict.get("Type").and_then(Obj::as_name) != Some("XRef") {
            return Err(invalid(
                "PDF xref offset does not point at an xref table or stream",
            ));
        }
        let widths: Vec<usize> = stream
            .dict
            .get("W")
            .and_then(Obj::as_array)
            .ok_or_else(|| invalid("PDF xref stream has no /W array"))?
            .iter()
            .map(|v| v.as_int().unwrap_or(0).clamp(0, 8) as usize)
            .collect();
        if widths.len() != 3 {
            return Err(invalid("PDF xref stream /W must have three entries"));
        }
        let size = stream
            .dict
            .get("Size")
            .and_then(Obj::as_int)
            .ok_or_else(|| invalid("PDF xref stream has no /Size"))?;
        let index: Vec<i64> = match stream.dict.get("Index").and_then(Obj::as_array) {
            Some(items) => items.iter().map(|v| v.as_int().unwrap_or(0)).collect(),
            None => vec![0, size],
        };
        if self.strict_structure && !index.len().is_multiple_of(2) {
            return Err(invalid("PDF xref stream /Index has an incomplete range"));
        }
        let data = self.decode_stream(&stream)?;
        let row = widths.iter().sum::<usize>();
        if row == 0 {
            return Err(invalid("PDF xref stream row width is zero"));
        }
        let mut pos = 0usize;
        for pair in index.chunks(2) {
            let (Some(start), Some(count)) = (pair.first(), pair.get(1)) else {
                break;
            };
            if *start < 0
                || *count < 0
                || *count > 1_000_000
                || *start > i64::from(u32::MAX) + 1 - *count
            {
                return Err(invalid("PDF xref stream /Index count is invalid"));
            }
            for i in 0..*count {
                if pos + row > data.len() {
                    if self.strict_structure {
                        return Err(invalid("Truncated PDF xref stream"));
                    }
                    break;
                }
                let mut fields = [0u64; 3];
                for (f, w) in fields.iter_mut().zip(widths.iter().copied()) {
                    for _ in 0..w {
                        *f = (*f << 8) | u64::from(data[pos]);
                        pos += 1;
                    }
                }
                let kind = if widths[0] == 0 { 1 } else { fields[0] };
                let number = (*start + i) as u32;
                match kind {
                    0 if self.strict_structure => {
                        self.xref.entry(number).or_insert(XrefEntry::Free);
                    }
                    1 => {
                        if self.strict_structure
                            && (fields[1] == 0 || fields[1] >= self.bytes.len() as u64)
                        {
                            return Err(invalid(
                                "PDF xref stream object offset is outside the file",
                            ));
                        }
                        if fields[1] > 0 {
                            self.xref
                                .entry(number)
                                .or_insert(XrefEntry::Offset(fields[1] as usize));
                        }
                    }
                    2 => {
                        if self.strict_structure
                            && (fields[1] > u64::from(u32::MAX) || fields[2] > u64::from(u32::MAX))
                        {
                            return Err(invalid(
                                "PDF xref stream object index is outside the supported range",
                            ));
                        }
                        self.xref
                            .entry(number)
                            .or_insert(XrefEntry::Compressed(fields[1] as u32, fields[2] as u32));
                    }
                    _ => {}
                }
                if self.xref.len() > MAX_OBJECTS {
                    return Err(budget("PDF cross-reference table exceeds budget"));
                }
            }
        }
        for (k, v) in &stream.dict {
            if k == "Root" || k == "Encrypt" || k == "Size" || k == "Info" {
                self.trailer.entry(k.clone()).or_insert(v.clone());
            }
        }
        Ok(stream.dict.get("Prev").and_then(Obj::as_int))
    }

    fn parse_indirect_at(&mut self, at: usize) -> Result<(u32, Obj), Error> {
        let mut lx = Lexer::new(&self.bytes);
        lx.i = at;
        lx.skip_ws();
        let number = (|| {
            let number = lx
                .number_or_ref()?
                .as_int()
                .filter(|v| *v >= 0 && *v <= i64::from(u32::MAX))
                .ok_or_else(|| invalid("Malformed PDF indirect object number"))?
                as u32;
            let _gen = lx.number_or_ref()?.as_int().unwrap_or(0);
            lx.skip_ws();
            if !lx.starts_with(b"obj") {
                return Err(invalid(
                    "PDF cross-reference entry does not point at an object",
                ));
            }
            Ok(number)
        })()
        .map_err(|error| self.xref_error(error))?;
        lx.i += 3;
        lx.skip_ws();
        let obj = lx.object(0)?;
        // A stream is a dictionary followed by the `stream` keyword.
        if let Obj::Dict(dict) = obj {
            lx.skip_ws();
            if lx.starts_with(b"stream") {
                let mut start = lx.i + 6;
                if self.bytes.get(start) == Some(&b'\r') {
                    start += 1;
                }
                if self.bytes.get(start) == Some(&b'\n') {
                    start += 1;
                }
                let end = match self.stream_end(start, &dict) {
                    Some(end) => end,
                    None if self.strict_structure => {
                        return Err(invalid("PDF stream has no endstream marker"))
                    }
                    None => self.bytes.len(),
                };
                if self.bytes.get(start..end).is_none() {
                    return Err(invalid("PDF stream extends past the file"));
                }
                return Ok((
                    number,
                    Obj::Stream(Rc::new(StreamObj {
                        dict,
                        raw: start..end,
                    })),
                ));
            }
            return Ok((number, Obj::Dict(dict)));
        }
        Ok((number, obj))
    }

    fn stream_end(&self, start: usize, dict: &BTreeMap<String, Obj>) -> Option<usize> {
        if let Some(len) = dict.get("Length").and_then(Obj::as_int) {
            if len >= 0 {
                let end = start.saturating_add(len as usize);
                if end <= self.bytes.len() {
                    let mut probe = end;
                    while probe < self.bytes.len() && is_ws(self.bytes[probe]) {
                        probe += 1;
                    }
                    if self.bytes[probe..].starts_with(b"endstream") {
                        return Some(end);
                    }
                }
            }
            if self.strict_structure {
                return None;
            }
        }
        find_from(&self.bytes, start, b"endstream").map(|pos| {
            let mut end = pos;
            if end > start && self.bytes[end - 1] == b'\n' {
                end -= 1;
            }
            if end > start && self.bytes[end - 1] == b'\r' {
                end -= 1;
            }
            end
        })
    }

    fn decode_stream(&mut self, stream: &StreamObj) -> Result<Vec<u8>, Error> {
        let filters: Vec<&str> = match stream.dict.get("Filter") {
            None | Some(Obj::Null) => Vec::new(),
            Some(Obj::Name(name)) => vec![name],
            Some(Obj::Array(items)) => {
                if items.len() > MAX_STREAM_FILTERS {
                    return Err(budget("PDF stream filter count exceeds budget"));
                }
                let filters: Vec<_> = items.iter().filter_map(Obj::as_name).collect();
                if self.strict_structure
                    && filters.len() != items.len()
                    && !filters.contains(&"Crypt")
                {
                    return Err(invalid("PDF /Filter array contains a non-name entry"));
                }
                filters
            }
            Some(_) => return Err(invalid("PDF /Filter is neither a name nor an array")),
        };
        if filters.contains(&"Crypt") {
            return Err(Error {
                code: "encrypted_pdf",
                message: "PDF stream is encrypted (/Crypt filter); no text layer was read.".into(),
                exit_code: 3,
            });
        }
        let raw = self
            .bytes
            .get(stream.raw.clone())
            .ok_or_else(|| invalid("PDF stream extends past the file"))?;
        if raw.len() > MAX_STREAM_BYTES {
            return Err(budget("Raw PDF stream exceeds byte budget"));
        }
        if filters.is_empty() {
            Self::charge_decoded(&mut self.decoded_total, raw.len())?;
            return Ok(raw.to_vec());
        }
        let parms: Vec<Option<&BTreeMap<String, Obj>>> = match stream.dict.get("DecodeParms") {
            None | Some(Obj::Null) => Vec::new(),
            Some(Obj::Dict(d)) => vec![Some(d)],
            Some(Obj::Array(items)) => items.iter().take(filters.len()).map(Obj::as_dict).collect(),
            Some(_) => Vec::new(),
        };
        let mut data = Cow::Borrowed(raw);
        for (index, filter) in filters.into_iter().enumerate() {
            self.filter_input_total += data.len();
            if self.filter_input_total > MAX_TOTAL_DECODED {
                return Err(budget("Total PDF filter input bytes exceed budget"));
            }
            let limit = MAX_STREAM_BYTES.min(MAX_TOTAL_DECODED - self.decoded_total);
            let mut out = Vec::new();
            let decoded = match filter {
                "FlateDecode" | "Fl" => flate_decode(&data, limit, &mut out),
                "ASCIIHexDecode" | "AHx" => ascii_hex_decode(&data, limit, &mut out),
                "ASCII85Decode" | "A85" => ascii85_decode(&data, limit, &mut out),
                "RunLengthDecode" | "RL" => run_length_decode(&data, limit, &mut out),
                "LZWDecode" | "LZW" => {
                    let early = parms.get(index).and_then(|parm| *parm)
                        .and_then(|parm| parm.get("EarlyChange"))
                        .and_then(Obj::as_int) != Some(0);
                    lzw_decode(&data, limit, early, &mut out)
                }
                other => return Err(unsupported(format!(
                    "PDF stream filter /{other:.64} is not supported; image and font codecs are never decoded for text extraction"
                ))),
            };
            // A failed filter can already have produced a large prefix. Its
            // work still consumes the document budget before a page is skipped.
            Self::charge_decoded(&mut self.decoded_total, out.len())?;
            decoded?;
            if matches!(filter, "FlateDecode" | "Fl") {
                if let Some(parm) = parms.get(index).and_then(|p| *p) {
                    if let Some(predictor) = parm.get("Predictor").and_then(Obj::as_int) {
                        if predictor >= 10 {
                            let columns =
                                parm.get("Columns")
                                    .and_then(Obj::as_int)
                                    .unwrap_or(1)
                                    .clamp(1, 1 << 20) as usize;
                            let colors = parm
                                .get("Colors")
                                .and_then(Obj::as_int)
                                .unwrap_or(1)
                                .clamp(1, 32) as usize;
                            let bpc = parm
                                .get("BitsPerComponent")
                                .and_then(Obj::as_int)
                                .unwrap_or(8)
                                .clamp(1, 16) as usize;
                            out = png_unpredict(&out, columns, colors, bpc)?;
                        }
                    }
                }
            }
            data = Cow::Owned(out);
        }
        Ok(data.into_owned())
    }

    fn charge_decoded(total: &mut usize, bytes: usize) -> Result<(), Error> {
        *total += bytes;
        if *total > MAX_TOTAL_DECODED {
            return Err(budget("Total decoded PDF bytes exceed budget"));
        }
        Ok(())
    }

    fn reconstruct(&mut self) -> Result<(), Error> {
        self.reconstructed = true;
        self.xref.clear();
        let map = scan_object_offsets(&self.bytes);
        if map.is_empty() {
            return Err(invalid("PDF contains no recoverable indirect objects"));
        }
        for (number, offset) in &map {
            self.xref.insert(*number, XrefEntry::Offset(*offset));
        }
        self.scanned = Some(map);
        // Prefer a real trailer dictionary; otherwise locate the catalog.
        if let Some(pos) = find_last(&self.bytes, b"trailer") {
            let mut lx = Lexer::new(&self.bytes);
            lx.i = pos + 7;
            lx.skip_ws();
            if let Ok(Obj::Dict(dict)) = lx.object(0) {
                for (k, v) in dict {
                    if k == "Root" || k == "Encrypt" || k == "Size" || k == "Info" {
                        self.trailer.entry(k).or_insert(v);
                    }
                }
            }
        }
        Ok(())
    }

    /// Offsets recovered by a whole-file scan, built at most once.
    fn scanned(&mut self) -> &BTreeMap<u32, usize> {
        if self.scanned.is_none() {
            self.scanned = Some(scan_object_offsets(&self.bytes));
        }
        self.scanned.as_ref().expect("just populated")
    }

    fn find_catalog(&mut self) -> Result<(), Error> {
        let numbers: Vec<u32> = self.xref.keys().copied().collect();
        for number in numbers {
            if let Ok(obj) = self.get(number) {
                let Some(dict) = obj.as_dict() else {
                    continue;
                };
                if dict.get("Type").and_then(Obj::as_name) == Some("Catalog") {
                    self.trailer.insert("Root".into(), Obj::Ref(number));
                    return Ok(());
                }
                if let Obj::Stream(stream) = &obj {
                    if let Some(inner) = stream.dict.get("Root") {
                        self.trailer.insert("Root".into(), inner.clone());
                        return Ok(());
                    }
                }
            }
        }
        Err(invalid("PDF has no document catalog (/Root)"))
    }

    fn get(&mut self, number: u32) -> Result<Obj, Error> {
        if let Some(hit) = self.cache.get(&number) {
            return Ok(hit.clone());
        }
        let entry = self.xref.get(&number).copied();
        let obj = match entry {
            Some(XrefEntry::Offset(offset)) => {
                if offset >= self.bytes.len() {
                    return Err(self.xref_error(invalid("PDF object offset is outside the file")));
                }
                let (parsed, obj) = self.parse_indirect_at(offset)?;
                if parsed != number {
                    if self.strict_structure {
                        return Err(self.xref_error(invalid(
                            "PDF cross-reference entry points at a different object",
                        )));
                    }
                    // Stale offsets are common after a producer edit. The repair
                    // offset comes from one whole-file scan, never from a rescan
                    // per object.
                    match self.repaired_offset(number) {
                        Some(offset) => self.parse_indirect_at(offset).map(|(_, obj)| obj)?,
                        None => obj,
                    }
                } else {
                    obj
                }
            }
            Some(XrefEntry::Compressed(stream_number, index)) => self
                .object_from_stream(stream_number, index, number)
                .map_err(|error| self.xref_error(error))?,
            Some(XrefEntry::Free) => {
                return Err(self.xref_error(invalid(format!("PDF object {number} has been freed"))))
            }
            None if self.strict_structure => {
                return Err(self.xref_error(invalid(format!(
                    "PDF object {number} is missing from the cross-reference table"
                ))))
            }
            None => match self.repaired_offset(number) {
                Some(offset) => self.parse_indirect_at(offset).map(|(_, obj)| obj)?,
                None => {
                    return Err(invalid(format!(
                        "PDF object {number} is missing from the cross-reference table"
                    )))
                }
            },
        };
        if self.cache.len() > MAX_OBJECTS {
            self.cache.clear();
        }
        self.cache.insert(number, obj.clone());
        Ok(obj)
    }

    fn xref_error(&self, mut error: Error) -> Error {
        if self.strict_structure && is_local_decode_error(&error) {
            error.code = "invalid_pdf_xref";
        }
        error
    }

    fn repaired_offset(&mut self, number: u32) -> Option<usize> {
        let offset = self.scanned().get(&number).copied()?;
        (offset < self.bytes.len()).then_some(offset)
    }

    fn object_from_stream(
        &mut self,
        stream_number: u32,
        index: u32,
        number: u32,
    ) -> Result<Obj, Error> {
        if matches!(
            self.xref.get(&stream_number),
            Some(XrefEntry::Compressed(..))
        ) {
            return Err(invalid("PDF object streams cannot be nested"));
        }
        let stream_obj = self.get(stream_number)?;
        let Obj::Stream(stream) = stream_obj else {
            return Err(invalid(
                "PDF object stream reference does not point at a stream",
            ));
        };
        let count = stream
            .dict
            .get("N")
            .and_then(Obj::as_int)
            .ok_or_else(|| invalid("PDF object stream has no /N"))?;
        let first = stream
            .dict
            .get("First")
            .and_then(Obj::as_int)
            .ok_or_else(|| invalid("PDF object stream has no /First"))?;
        if count < 0 || first < 0 {
            return Err(invalid("PDF object stream header is invalid"));
        }
        let data = self.decode_stream(&stream)?;
        if first as usize > data.len() {
            return Err(invalid("PDF object stream /First is past the stream end"));
        }
        let mut header = Lexer::new(&data[..first as usize]);
        let mut offsets = Vec::new();
        for _ in 0..count {
            header.skip_ws();
            let Some(obj_number) = header.number_or_ref()?.as_int() else {
                break;
            };
            header.skip_ws();
            let Some(offset) = header.number_or_ref()?.as_int() else {
                break;
            };
            offsets.push((obj_number, offset));
        }
        let Some((object_number, offset)) = offsets.get(index as usize) else {
            return Err(invalid("PDF object stream index is out of range"));
        };
        if self.strict_structure && *object_number != i64::from(number) {
            return Err(invalid(
                "PDF xref stream index points at a different object",
            ));
        }
        let start = first
            .checked_add(*offset)
            .filter(|v| *v >= 0 && (*v as usize) < data.len())
            .ok_or_else(|| invalid("PDF object stream member offset is invalid"))?;
        let mut lx = Lexer::new(&data);
        lx.i = start as usize;
        lx.skip_ws();
        lx.object(0)
    }

    fn resolve(&mut self, obj: &Obj) -> Result<Obj, Error> {
        let mut current = obj.clone();
        for _ in 0..MAX_REF_DEPTH {
            match current {
                Obj::Ref(number) => current = self.get(number)?,
                other => return Ok(other),
            }
        }
        Err(budget("PDF indirect reference chain is too deep"))
    }

    fn resolve_dict(
        &mut self,
        dict: &BTreeMap<String, Obj>,
        key: &str,
    ) -> Result<Option<BTreeMap<String, Obj>>, Error> {
        let Some(value) = dict.get(key) else {
            return Ok(None);
        };
        self.resolve_dictionary(value, key)
    }

    fn resolve_dictionary(
        &mut self,
        value: &Obj,
        key: &str,
    ) -> Result<Option<BTreeMap<String, Obj>>, Error> {
        let resolved = optional_object(self.strict_structure, self.resolve(value))?;
        match resolved {
            None | Some(Obj::Null) => Ok(None),
            Some(Obj::Dict(dict)) => Ok(Some(dict)),
            Some(_) if self.strict_structure => {
                Err(invalid(format!("PDF /{key} is not a dictionary")))
            }
            Some(other) => Ok(other.as_dict().cloned()),
        }
    }
}

fn find_from(haystack: &[u8], start: usize, needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || start >= haystack.len() {
        return None;
    }
    haystack[start..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + start)
}

/// Object offsets recovered by scanning for `num gen obj` headers.
///
/// An incremental update appends a newer copy of an object instead of
/// rewriting it in place, so the *last* header for a number is the definition
/// that is still current. Matches must be delimited on both sides: `112 0 obj`
/// contains the bytes `12 0 obj`, and reading object 12 from there would parse
/// object 112's body as if it were object 12.
fn scan_object_offsets(bytes: &[u8]) -> BTreeMap<u32, usize> {
    let mut offsets = BTreeMap::new();
    let mut search = 0usize;
    while offsets.len() < MAX_OBJECTS {
        let Some(pos) = find_from(bytes, search, b"obj") else {
            break;
        };
        search = pos + 3;
        if pos == 0 || !is_ws(bytes[pos - 1]) {
            continue;
        }
        if bytes.get(pos + 3).is_some_and(u8::is_ascii_alphanumeric) {
            continue;
        }
        // Walk backwards over `num gen `.
        let mut i = pos - 1;
        while i > 0 && is_ws(bytes[i]) {
            i -= 1;
        }
        let gen_end = i + 1;
        let gen_start = {
            let mut start = i + 1;
            while start > 0 && bytes[start - 1].is_ascii_digit() {
                start -= 1;
            }
            start
        };
        if gen_start == gen_end {
            continue;
        }
        let mut start = gen_start;
        while start > 0 && is_ws(bytes[start - 1]) {
            start -= 1;
        }
        let number_end = start;
        let number_start = {
            let mut first = start;
            while first > 0 && bytes[first - 1].is_ascii_digit() {
                first -= 1;
            }
            first
        };
        if number_start == number_end {
            continue;
        }
        // Both walks always consume the maximal digit run, so a preceding digit
        // can never be split off: `912 0 obj` yields 912, never 12.
        let Ok(text) = std::str::from_utf8(&bytes[number_start..number_end]) else {
            continue;
        };
        let Ok(number) = text.parse::<u64>() else {
            continue;
        };
        if number > u64::from(u32::MAX) {
            continue;
        }
        offsets.insert(number as u32, number_start);
    }
    offsets
}

fn find_last(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).rposition(|w| w == needle)
}

// ── Fonts ───────────────────────────────────────────────────────────────────

/// WinAnsiEncoding, the only single-byte encoding a PDF simple font may assume
/// without declaring one. The five undefined code points become U+FFFD rather
/// than C1 controls, which would leak into the output as invisible bytes.
fn win_ansi(b: u8) -> char {
    if matches!(b, 0x81 | 0x8d | 0x8f | 0x90 | 0x9d) {
        return '\u{fffd}';
    }
    crate::textutil::cp1252(b)
}

fn utf16be_to_string(bytes: &[u8]) -> Result<String, Error> {
    if bytes.len() > 4096 {
        return Err(budget("PDF CMap destination exceeds byte budget"));
    }
    let units = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(u16::from_be_bytes);
    Ok(char::decode_utf16(units)
        .map(|c| c.unwrap_or('\u{fffd}'))
        .collect())
}

#[derive(Default)]
struct FontDecoder {
    map: HashMap<u32, String>,
    /// Per-code advance in 1/1000 text-space units.
    widths: HashMap<u32, f64>,
    default_width: f64,
    code_bytes: usize,
}

impl FontDecoder {
    /// Advance for a shown string in 1/1000 text-space units.
    fn advance(&self, bytes: &[u8]) -> f64 {
        if self.code_bytes <= 1 {
            return bytes
                .iter()
                .map(|b| {
                    self.widths
                        .get(&u32::from(*b))
                        .copied()
                        .unwrap_or(self.default_width)
                })
                .sum();
        }
        bytes
            .chunks(2)
            .map(|pair| {
                if pair.len() < 2 {
                    return self.default_width;
                }
                let code = u32::from(u16::from_be_bytes([pair[0], pair[1]]));
                self.widths
                    .get(&code)
                    .copied()
                    .unwrap_or(self.default_width)
            })
            .sum()
    }
}

#[derive(Default)]
struct CmapBudget {
    entries: usize,
    bytes: usize,
}

impl CmapBudget {
    fn charge(&mut self, bytes: usize, entry_limit: usize, byte_limit: usize) -> Result<(), Error> {
        self.entries += 1;
        self.bytes += bytes;
        if self.entries > entry_limit || self.bytes > byte_limit {
            return Err(budget("PDF CMap expansion exceeds budget"));
        }
        Ok(())
    }
}

fn parse_cmap(
    data: &[u8],
    decoder: &mut FontDecoder,
    total: &mut CmapBudget,
    strict_structure: bool,
) -> Result<(), Error> {
    // CMaps are PostScript, so the section markers are bare keywords rather
    // than PDF names. Locate them by byte search and parse only the operands.
    let mut code_bytes = 0usize;
    let mut cursor = 0usize;
    let mut font_budget = CmapBudget::default();
    let mut charge = |bytes| {
        font_budget.charge(bytes, 65_536, MAX_STREAM_BYTES)?;
        total.charge(bytes, MAX_CONTENT_OPS, MAX_TOTAL_DECODED)
    };
    while cursor < data.len() {
        let Some(pos) = find_from(data, cursor, b"begin") else {
            break;
        };
        let marker = &data[pos + 5..];
        let (section, terminator): (&[u8], &[u8]) = if marker.starts_with(b"codespacerange") {
            (b"codespacerange", b"endcodespacerange")
        } else if marker.starts_with(b"bfchar") {
            (b"bfchar", b"endbfchar")
        } else if marker.starts_with(b"bfrange") {
            (b"bfrange", b"endbfrange")
        } else {
            cursor = pos + 5;
            continue;
        };
        let mut lx = Lexer::new(data);
        lx.i = pos + 5 + section.len();
        loop {
            lx.skip_ws();
            if lx.i >= data.len() || lx.starts_with(terminator) {
                cursor = lx.i + terminator.len();
                break;
            }
            match terminator {
                b"endcodespacerange" => {
                    let Some(Obj::Str(low)) = optional_object(strict_structure, lx.object(0))?
                    else {
                        cursor = lx.i;
                        break;
                    };
                    lx.skip_ws();
                    let Some(Obj::Str(_high)) = optional_object(strict_structure, lx.object(0))?
                    else {
                        cursor = lx.i;
                        break;
                    };
                    code_bytes = code_bytes.max(low.len());
                }
                b"endbfchar" => {
                    let Some(Obj::Str(src)) = optional_object(strict_structure, lx.object(0))?
                    else {
                        cursor = lx.i;
                        break;
                    };
                    lx.skip_ws();
                    let Some(Obj::Str(dst)) = optional_object(strict_structure, lx.object(0))?
                    else {
                        cursor = lx.i;
                        break;
                    };
                    code_bytes = code_bytes.max(src.len());
                    let text = utf16be_to_string(&dst)?;
                    charge(text.len())?;
                    decoder.map.insert(big_endian_code(&src), text);
                }
                _ => {
                    let Some(Obj::Str(low)) = optional_object(strict_structure, lx.object(0))?
                    else {
                        cursor = lx.i;
                        break;
                    };
                    lx.skip_ws();
                    let Some(Obj::Str(high)) = optional_object(strict_structure, lx.object(0))?
                    else {
                        cursor = lx.i;
                        break;
                    };
                    lx.skip_ws();
                    let Some(target) = optional_object(strict_structure, lx.object(0))? else {
                        cursor = lx.i;
                        break;
                    };
                    code_bytes = code_bytes.max(low.len()).max(high.len());
                    let lo = big_endian_code(&low);
                    let hi = big_endian_code(&high);
                    if hi < lo || hi - lo > 65_535 {
                        continue;
                    }
                    match target {
                        Obj::Str(dst) => {
                            // A range destination is a prefix whose final
                            // character increments; earlier characters are a
                            // shared prefix and must not be repeated.
                            let base = utf16be_to_string(&dst)?;
                            let (at, last) =
                                base.char_indices().next_back().unwrap_or((0, '\u{fffd}'));
                            let prefix = &base[..at];
                            for offset in 0..=(hi - lo) {
                                let bumped =
                                    char::from_u32(last as u32 + offset).unwrap_or('\u{fffd}');
                                charge(prefix.len() + bumped.len_utf8())?;
                                let mut text = prefix.to_owned();
                                text.push(bumped);
                                decoder.map.insert(lo + offset, text);
                            }
                        }
                        Obj::Array(items) => {
                            for (offset, item) in
                                items.iter().take((hi - lo + 1) as usize).enumerate()
                            {
                                if let Obj::Str(dst) = item {
                                    let text = utf16be_to_string(dst)?;
                                    charge(text.len())?;
                                    decoder.map.insert(lo + offset as u32, text);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    decoder.code_bytes = code_bytes.clamp(1, 2);
    Ok(())
}

fn big_endian_code(bytes: &[u8]) -> u32 {
    let mut code = 0u32;
    for &b in bytes.iter().take(4) {
        code = (code << 8) | u32::from(b);
    }
    code
}

fn is_cjk_face(name: &str) -> bool {
    const HINTS: &[&str] = &[
        "simsun",
        "simhei",
        "simkai",
        "simfang",
        "song",
        "hei",
        "ming",
        "kai",
        "fang",
        "yahei",
        "stsong",
        "sthei",
        "stkaiti",
        "msung",
        "mono cjk",
        "source han",
        "noto sans cjk",
        "noto serif cjk",
        "dengxian",
        "fangsong",
        "nsimsun",
        "cns11643",
        "identity",
    ];
    let lower = name.to_ascii_lowercase();
    HINTS.iter().any(|hint| lower.contains(hint))
}

/// `/W` is either `[c [w1 w2 ...]]` or `[c_first c_last w]`.
fn parse_cid_widths(entries: &[Obj], decoder: &mut FontDecoder) {
    let mut index = 0usize;
    while index < entries.len() {
        let Some(start) = entries[index].as_int() else {
            index += 1;
            continue;
        };
        if start < 0 || start > u32::MAX as i64 {
            index += 1;
            continue;
        }
        match entries.get(index + 1) {
            Some(Obj::Array(list)) => {
                for (offset, width) in list.iter().enumerate() {
                    if let Some(value) = width.as_real() {
                        decoder.widths.insert(start as u32 + offset as u32, value);
                    }
                }
                index += 2;
            }
            Some(end) => {
                let Some(end) = end.as_int() else {
                    index += 1;
                    continue;
                };
                let Some(width) = entries.get(index + 2).and_then(Obj::as_real) else {
                    index += 1;
                    continue;
                };
                if end >= start && end - start <= 65_535 {
                    for code in start..=end {
                        decoder.widths.insert(code as u32, width);
                    }
                }
                index += 3;
            }
            None => break,
        }
    }
}

fn load_font(pdf: &mut Pdf, font: &BTreeMap<String, Obj>) -> Result<FontDecoder, Error> {
    let subtype = font.get("Subtype").and_then(Obj::as_name).unwrap_or("");
    let base_font = font.get("BaseFont").and_then(Obj::as_name).unwrap_or("");
    // Simple fonts frequently ship without `/Widths`. A CJK face then needs a
    // full-width default, otherwise every glyph looks half as wide as it is
    // and the gap heuristic invents a space between adjacent characters.
    let cjk_face = is_cjk_face(base_font);
    let mut decoder = FontDecoder {
        map: HashMap::new(),
        widths: HashMap::new(),
        default_width: if subtype == "Type0" || cjk_face {
            1000.0
        } else {
            500.0
        },
        code_bytes: 1,
    };
    if let Some(descriptor) = font.get("FontDescriptor").cloned() {
        if let Some(Obj::Dict(fields)) =
            optional_object(pdf.strict_structure, pdf.resolve(&descriptor))?
        {
            if let Some(missing) = fields
                .get("MissingWidth")
                .and_then(Obj::as_real)
                .filter(|v| *v > 0.0)
            {
                decoder.default_width = missing;
            }
        }
    }
    if subtype == "Type0" {
        decoder.code_bytes = 2;
    }
    if let Some(encoding) = font.get("Encoding") {
        let resolved = pdf.resolve(encoding)?;
        if let Some(name) = resolved.as_name() {
            if name == "Identity-H" || name == "Identity-V" {
                decoder.code_bytes = 2;
            }
        }
    }
    if let Some(widths) = font.get("Widths").and_then(Obj::as_array) {
        let first = font
            .get("FirstChar")
            .and_then(Obj::as_int)
            .unwrap_or(0)
            .clamp(0, 255) as u32;
        for (index, width) in widths.iter().enumerate() {
            if let Some(value) = width.as_real() {
                decoder.widths.insert(first + index as u32, value);
            }
        }
    }
    if let Some(descendants) = font.get("DescendantFonts").and_then(Obj::as_array) {
        if let Some(first) = descendants.first().cloned() {
            if let Some(descendant) = optional_object(pdf.strict_structure, pdf.resolve(&first))? {
                if let Some(dict) = descendant.as_dict() {
                    if let Some(w) = dict.get("W").and_then(Obj::as_array) {
                        parse_cid_widths(w, &mut decoder);
                    }
                    if let Some(default) =
                        dict.get("DW").and_then(Obj::as_real).filter(|v| *v > 0.0)
                    {
                        decoder.default_width = default;
                    }
                }
            }
        }
    }
    if let Some(to_unicode) = font.get("ToUnicode").cloned() {
        let resolved = pdf.resolve(&to_unicode)?;
        if let Obj::Stream(stream) = resolved {
            let data = pdf.decode_stream(&stream)?;
            parse_cmap(
                &data,
                &mut decoder,
                &mut pdf.cmap_budget,
                pdf.strict_structure,
            )?;
        } else if pdf.strict_structure && !matches!(resolved, Obj::Null) {
            return Err(invalid("PDF font /ToUnicode is not a stream"));
        }
    }
    if decoder.map.is_empty() && subtype == "Type0" {
        // Composite fonts without a CMap cannot be mapped to Unicode. The
        // caller reports the resulting U+FFFD count as an explicit loss.
        decoder.code_bytes = 2;
    }
    Ok(decoder)
}

// ── Content streams ─────────────────────────────────────────────────────────

enum Item<'a> {
    Obj(Obj),
    Op(&'a str),
}

struct Content<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Content<'a> {
    fn new(b: &'a [u8]) -> Self {
        Self { b, i: 0 }
    }
    fn next_item(&mut self) -> Option<Result<Item<'a>, Error>> {
        loop {
            while self.i < self.b.len() && is_ws(self.b[self.i]) {
                self.i += 1;
            }
            if self.i >= self.b.len() {
                return None;
            }
            if self.b[self.i] == b'%' {
                while self.i < self.b.len() && !matches!(self.b[self.i], b'\r' | b'\n') {
                    self.i += 1;
                }
                continue;
            }
            break;
        }
        let c = self.b[self.i];
        if c.is_ascii_alphabetic() || matches!(c, b'\'' | b'"' | b'*') {
            let start = self.i;
            while self.i < self.b.len() {
                let c = self.b[self.i];
                if c.is_ascii_alphanumeric() || matches!(c, b'*' | b'\'' | b'"') {
                    self.i += 1;
                } else {
                    break;
                }
            }
            let text = std::str::from_utf8(&self.b[start..self.i]).unwrap_or("");
            return Some(Ok(Item::Op(text)));
        }
        let mut lx = Lexer {
            b: self.b,
            i: self.i,
            nodes: 0,
        };
        let obj = match lx.object(0) {
            Ok(obj) => obj,
            Err(e) => return Some(Err(e)),
        };
        self.i = lx.i;
        Some(Ok(Item::Obj(obj)))
    }
}

#[derive(Default)]
struct PageText {
    text: String,
    undecodable: usize,
    /// A geometric gap was seen, but whether it is a word space depends on the
    /// characters on both sides, which is only known once the next run shows.
    pending_space: bool,
}

/// Characters that never have a word space inserted between them in CJK
/// typesetting, including full-width punctuation.
fn is_cjk_ish(c: char) -> bool {
    let code = c as u32;
    (0x2e80..=0x9fff).contains(&code)
        || (0x3000..=0x303f).contains(&code)
        || (0xff00..=0xffef).contains(&code)
        || (0x2018..=0x201f).contains(&code)
        || (0xfe30..=0xfe4f).contains(&code)
}

fn push_space(page: &mut PageText) {
    if !page.text.is_empty() && !page.text.ends_with(' ') && !page.text.ends_with('\n') {
        page.pending_space = true;
    }
}
fn push_newline(page: &mut PageText) {
    page.pending_space = false;
    while page.text.ends_with(' ') {
        page.text.pop();
    }
    if !page.text.is_empty() && !page.text.ends_with('\n') {
        page.text.push('\n');
    }
}

/// Materialise a pending geometric gap as a word space unless both sides are
/// CJK, where such a gap is letter tracking rather than a word boundary.
fn flush_space(page: &mut PageText, next: &str) {
    if !page.pending_space {
        return;
    }
    // An empty run shows no characters, so the gap it followed is still
    // unresolved: keep it pending instead of silently dropping the space.
    if next.is_empty() {
        return;
    }
    page.pending_space = false;
    let previous = page.text.chars().last();
    let following = next.chars().next();
    match (previous, following) {
        (Some(a), Some(b)) if is_cjk_ish(a) && is_cjk_ish(b) => {}
        (Some(_), Some(_)) => page.text.push(' '),
        _ => {}
    }
}

fn interpret_content(
    data: &[u8],
    fonts: &BTreeMap<String, Rc<FontDecoder>>,
    page: &mut PageText,
    ops: &mut usize,
    mut geometry: Option<&mut pdf_tables::Geometry>,
) -> Result<(), Error> {
    let mut c = Content::new(data);
    let mut operands: Vec<Obj> = Vec::new();
    let mut current_font: Option<String> = None;
    let mut font_size = 0.0f64;
    let mut leading = 0.0f64;
    // Line matrix origin and the pen position after the last shown run, both
    // in unscaled text space. Gaps are measured against the pen, not against
    // the previous operator: producers that place each glyph with its own Td
    // must not gain a space per glyph.
    let mut line_x = 0.0f64;
    let mut line_y = 0.0f64;
    let mut pen_x = 0.0f64;
    // Baseline of the run that produced the current page text. Blocks and
    // runs share a baseline when only the font or span changes, so a new BT at
    // the same y must not start a new line.
    let mut cursor_y = f64::NAN;

    while let Some(item) = c.next_item() {
        *ops += 1;
        if *ops > MAX_CONTENT_OPS {
            return Err(budget("PDF content stream operator budget exceeded"));
        }
        if page.text.len() > MAX_OUTPUT_CHARS {
            return Err(budget("Extracted PDF text exceeds character budget"));
        }
        match item? {
            Item::Obj(obj) => {
                if operands.len() >= 64 {
                    operands.remove(0);
                }
                operands.push(obj);
            }
            Item::Op(op) => {
                if let Some(geometry) = geometry.as_deref_mut() {
                    geometry.op(op, &operands);
                }
                match op {
                    "BT" => {
                        line_x = 0.0;
                        line_y = 0.0;
                        pen_x = 0.0;
                    }
                    // ET only closes the block: whether a new line starts is
                    // decided by the next run's baseline, not by the operator.
                    "ET" => {}
                    "Tf" => {
                        if let Some(Obj::Name(name)) = operands.iter().rev().nth(1) {
                            current_font = Some(name.clone());
                        }
                        font_size = operands
                            .iter()
                            .next_back()
                            .and_then(Obj::as_real)
                            .unwrap_or(font_size);
                    }
                    "TL" => {
                        leading = operands
                            .iter()
                            .next_back()
                            .and_then(Obj::as_real)
                            .unwrap_or(leading);
                    }
                    "Td" | "TD" => {
                        let ty = operands
                            .iter()
                            .next_back()
                            .and_then(Obj::as_real)
                            .unwrap_or(0.0);
                        let tx = operands
                            .iter()
                            .rev()
                            .nth(1)
                            .and_then(Obj::as_real)
                            .unwrap_or(0.0);
                        if op == "TD" {
                            leading = -ty;
                        }
                        let scale = font_size.abs().max(1.0);
                        let previous_pen = pen_x;
                        line_x += tx;
                        line_y += ty;
                        if page.text.is_empty() {
                            // First run: nothing to separate yet.
                        } else if cursor_y.is_nan() || (line_y - cursor_y).abs() > scale * 0.5 {
                            push_newline(page);
                        } else if line_x - previous_pen > scale * 0.2 {
                            push_space(page);
                        }
                        pen_x = line_x;
                        cursor_y = line_y;
                    }
                    "T*" => {
                        line_y -= leading;
                        push_newline(page);
                        pen_x = line_x;
                        cursor_y = line_y;
                    }
                    "Tm" => {
                        let a = operands
                            .iter()
                            .rev()
                            .nth(4)
                            .and_then(Obj::as_real)
                            .unwrap_or(1.0);
                        let x = operands
                            .iter()
                            .rev()
                            .nth(2)
                            .and_then(Obj::as_real)
                            .unwrap_or(0.0);
                        let y = operands
                            .iter()
                            .next_back()
                            .and_then(Obj::as_real)
                            .unwrap_or(0.0);
                        let scale = font_size.abs().max(1.0) * a.abs().max(0.01);
                        let previous_pen = pen_x;
                        if page.text.is_empty() {
                        } else if cursor_y.is_nan() || (y - cursor_y).abs() > scale * 0.5 {
                            push_newline(page);
                        } else if x - previous_pen > scale * 0.2 {
                            push_space(page);
                        }
                        line_x = x;
                        line_y = y;
                        pen_x = x;
                        cursor_y = y;
                    }
                    "Tj" | "'" | "\"" => {
                        if op != "Tj" {
                            line_y -= leading;
                            push_newline(page);
                            pen_x = line_x;
                        }
                        if let Some(Obj::Str(bytes)) = operands.last() {
                            let decoder = current_font
                                .as_ref()
                                .and_then(|f| fonts.get(f))
                                .map(Rc::as_ref);
                            pen_x +=
                                show_run(decoder, page, bytes, font_size, geometry.as_deref_mut())?;
                        }
                    }
                    "TJ" => {
                        if let Some(Obj::Array(items)) = operands.last() {
                            for item in items {
                                match item {
                                    Obj::Str(bytes) => {
                                        let decoder = current_font
                                            .as_ref()
                                            .and_then(|f| fonts.get(f))
                                            .map(Rc::as_ref);
                                        pen_x += show_run(
                                            decoder,
                                            page,
                                            bytes,
                                            font_size,
                                            geometry.as_deref_mut(),
                                        )?;
                                    }
                                    Obj::Int(v) => {
                                        if *v < -200 {
                                            push_space(page);
                                        }
                                        let adjustment = -(*v as f64) / 1000.0 * font_size;
                                        pen_x += adjustment;
                                        if let Some(geometry) = geometry.as_deref_mut() {
                                            geometry.adjust(adjustment);
                                        }
                                    }
                                    Obj::Real(v) => {
                                        if *v < -200.0 {
                                            push_space(page);
                                        }
                                        let adjustment = -(*v) / 1000.0 * font_size;
                                        pen_x += adjustment;
                                        if let Some(geometry) = geometry.as_deref_mut() {
                                            geometry.adjust(adjustment);
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                    "BI" => skip_inline_image(&mut c),
                    _ => {}
                }
                operands.clear();
            }
        }
    }
    if page.text.len() > MAX_OUTPUT_CHARS {
        return Err(budget("Extracted PDF text exceeds page byte budget"));
    }
    Ok(())
}

/// Advance of a shown run. Fonts that declare `/Widths` (or CID `/W`) are
/// measured from those tables; fonts that declare none fall back to a per
/// character-class estimate so that full-width CJK glyphs are not mistaken for
/// half-width Latin ones (which would inject a space at every CJK boundary).
fn run_advance(decoder: Option<&FontDecoder>, bytes: &[u8], font_size: f64, shown: &str) -> f64 {
    let per_mille = match decoder {
        Some(font) if !font.widths.is_empty() => font.advance(bytes),
        _ => shown
            .chars()
            .map(|c| {
                let code = c as u32;
                if code >= 0x2e80 {
                    1000.0
                } else if c == ' ' {
                    278.0
                } else {
                    500.0
                }
            })
            .sum(),
    };
    per_mille / 1000.0 * font_size
}

fn show_run(
    decoder: Option<&FontDecoder>,
    page: &mut PageText,
    bytes: &[u8],
    font_size: f64,
    geometry: Option<&mut pdf_tables::Geometry>,
) -> Result<f64, Error> {
    let shown = show_decoded(decoder, page, bytes)?;
    let advance = run_advance(decoder, bytes, font_size, &shown);
    if let Some(geometry) = geometry {
        let width = decoder.map_or(1, |font| font.code_bytes.max(1));
        let codes = bytes.len().div_ceil(width);
        let spaces = if width == 1 {
            bytes.iter().filter(|&&b| b == b' ').count()
        } else {
            0
        };
        geometry.text(&shown, advance, font_size, codes, spaces);
    }
    Ok(advance)
}

fn show_decoded(
    decoder: Option<&FontDecoder>,
    page: &mut PageText,
    bytes: &[u8],
) -> Result<String, Error> {
    let remaining = MAX_OUTPUT_CHARS.saturating_sub(page.text.len());
    let (text, undecodable) = decode_with(decoder, bytes, remaining)?;
    flush_space(page, &text);
    if page.text.len() + text.len() > MAX_OUTPUT_CHARS {
        return Err(budget("Extracted PDF text exceeds page byte budget"));
    }
    page.text.push_str(&text);
    page.undecodable += undecodable;
    Ok(text)
}

fn decode_with(
    decoder: Option<&FontDecoder>,
    bytes: &[u8],
    limit: usize,
) -> Result<(String, usize), Error> {
    let mut out = String::new();
    let mut undecodable = 0usize;
    let width = if decoder.is_some_and(|d| d.code_bytes > 1) {
        2
    } else {
        1
    };
    for encoded in bytes.chunks(width) {
        let mut fallback = [0u8; 4];
        let text = match decoder
            .filter(|_| encoded.len() == width)
            .and_then(|d| d.map.get(&big_endian_code(encoded)))
        {
            Some(text) => text.as_str(),
            None if width == 1 => {
                undecodable += usize::from(decoder.is_none());
                win_ansi(encoded[0]).encode_utf8(&mut fallback)
            }
            None => {
                undecodable += 1;
                '\u{fffd}'.encode_utf8(&mut fallback)
            }
        };
        if out.len() + text.len() > limit {
            return Err(budget("Extracted PDF text exceeds page byte budget"));
        }
        out.push_str(text);
    }
    Ok((out, undecodable))
}

fn skip_inline_image(c: &mut Content) {
    while c.i < c.b.len() {
        if c.b[c.i] == b'I' && c.b.get(c.i + 1) == Some(&b'D') {
            c.i += 2;
            break;
        }
        c.i += 1;
    }
    while c.i + 1 < c.b.len() {
        if c.b[c.i] == b'E'
            && c.b[c.i + 1] == b'I'
            && (c.i == 0 || is_ws(c.b[c.i - 1]))
            && (c.i + 2 >= c.b.len() || is_ws(c.b[c.i + 2]))
        {
            c.i += 2;
            return;
        }
        c.i += 1;
    }
    c.i = c.b.len();
}

// ── Page walk ───────────────────────────────────────────────────────────────

type Resources = Rc<BTreeMap<String, Obj>>;

struct InheritedResources {
    declaration: Obj,
    parent: Option<Rc<InheritedResources>>,
    resolved: OnceCell<Option<Resources>>,
}

fn resolve_inherited_resources(
    pdf: &mut Pdf,
    resources: Option<&InheritedResources>,
) -> Result<Option<Resources>, Error> {
    let Some(resources) = resources else {
        return Ok(None);
    };
    if let Some(resolved) = resources.resolved.get() {
        return Ok(resolved.clone());
    }
    let inherited = resolve_inherited_resources(pdf, resources.parent.as_deref())?;
    let resolved = pdf
        .resolve_dictionary(&resources.declaration, "Resources")?
        .map(Rc::new)
        .or(inherited);
    let _ = resources.resolved.set(resolved.clone());
    Ok(resolved)
}

struct PageRef {
    contents: Option<Obj>,
    resources: Option<Obj>,
    inherited: Option<Rc<InheritedResources>>,
}

#[derive(Default)]
struct PageWalk<'a> {
    selection: Option<&'a [u32]>,
    page_count: u32,
    pages: Vec<(u32, PageRef)>,
    seen: HashSet<u32>,
}

fn collect_pages(
    pdf: &mut Pdf,
    node: Obj,
    inherited: Option<Rc<InheritedResources>>,
    walk: &mut PageWalk<'_>,
    depth: usize,
) -> Result<(), Error> {
    if depth > MAX_DEPTH {
        return Err(budget("PDF page tree depth exceeded"));
    }
    pdf.page_tree_nodes += 1;
    if pdf.page_tree_nodes > MAX_OBJECTS {
        return Err(budget("PDF page tree node budget exceeded"));
    }
    if pdf.strict_structure {
        let Obj::Ref(number) = &node else {
            return Err(invalid("PDF page tree entry is not an indirect reference"));
        };
        if !walk.seen.insert(*number) {
            return Err(invalid("PDF page tree contains a cycle or duplicate entry"));
        }
    }
    let resolved = pdf.resolve(&node)?;
    let mut dict = match resolved {
        Obj::Dict(dict) => dict,
        Obj::Stream(stream) if !pdf.strict_structure => stream.dict.clone(),
        _ if pdf.strict_structure => {
            return Err(invalid("PDF page tree entry is not a dictionary"))
        }
        _ => return Ok(()),
    };
    let resources = dict.remove("Resources");
    let kind = dict.get("Type").and_then(Obj::as_name).unwrap_or("");
    if pdf.strict_structure && depth == 0 && kind != "Pages" {
        return Err(invalid("PDF catalog /Pages does not point at a page tree"));
    }
    match kind {
        "Page" => {
            if walk.page_count as usize == MAX_PAGES {
                return Err(budget("PDF page count exceeds budget"));
            }
            walk.page_count += 1;
            if walk
                .selection
                .is_none_or(|pages| pages.binary_search(&walk.page_count).is_ok())
            {
                walk.pages.push((
                    walk.page_count,
                    PageRef {
                        contents: dict.remove("Contents"),
                        resources,
                        inherited,
                    },
                ));
            }
        }
        "Pages" => {
            let resources = if let Some(declaration) = resources {
                Some(Rc::new(InheritedResources {
                    declaration,
                    parent: inherited,
                    resolved: OnceCell::new(),
                }))
            } else {
                inherited
            };
            if walk.selection.is_none() {
                resolve_inherited_resources(pdf, resources.as_deref())?;
            }
            let children = dict.remove("Kids");
            let children = if pdf.strict_structure {
                let kids = children.ok_or_else(|| invalid("PDF page tree has no /Kids array"))?;
                Some(pdf.resolve(&kids)?)
            } else {
                children
            };
            let kids = match children {
                Some(Obj::Array(kids)) => kids,
                _ if pdf.strict_structure => {
                    return Err(invalid("PDF page tree /Kids is not an array"))
                }
                _ => Vec::new(),
            };
            let start = walk.page_count;
            for kid in kids {
                collect_pages(pdf, kid, resources.clone(), walk, depth + 1)?;
            }
            if pdf.strict_structure
                && !matches!(dict.get("Count"), Some(Obj::Int(n)) if *n == i64::from(walk.page_count - start))
            {
                return Err(invalid("PDF page tree /Count does not match its pages"));
            }
        }
        _ if pdf.strict_structure => {
            return Err(invalid("PDF page tree entry has an invalid /Type"))
        }
        _ => {}
    }
    Ok(())
}

fn page_text(
    pdf: &mut Pdf,
    page: PageRef,
    inherited: Option<Resources>,
    geometry: Option<&mut pdf_tables::Geometry>,
) -> Result<PageText, Error> {
    let mut fonts: BTreeMap<String, Rc<FontDecoder>> = BTreeMap::new();
    let resources = match page.resources {
        Some(declaration) => pdf
            .resolve_dictionary(&declaration, "Resources")?
            .map(Rc::new)
            .or(inherited),
        None => inherited,
    };
    if let Some(resources) = resources {
        if let Some(font_dict) = pdf.resolve_dict(&resources, "Font")? {
            for (name, value) in font_dict {
                let reference = if let Obj::Ref(number) = &value {
                    Some(*number)
                } else {
                    None
                };
                if let Some(decoder) = reference.and_then(|number| pdf.fonts.get(&number)) {
                    fonts.insert(name, Rc::clone(decoder));
                    continue;
                }
                let Some(resolved) = optional_object(pdf.strict_structure, pdf.resolve(&value))?
                else {
                    continue;
                };
                if let Some(dict) = resolved.as_dict() {
                    if let Some(decoder) =
                        optional_object(pdf.strict_structure, load_font(pdf, dict))?
                    {
                        let decoder = Rc::new(decoder);
                        // Retain only a bounded number of entries from successfully
                        // resolved indirect fonts; inline fonts remain page-local.
                        let entries = decoder.map.len() + decoder.widths.len();
                        if let Some(number) = reference {
                            if pdf.fonts.len() < 64 && entries <= 65_536 - pdf.cached_font_entries {
                                pdf.cached_font_entries += entries;
                                pdf.fonts.insert(number, Rc::clone(&decoder));
                            }
                        }
                        fonts.insert(name, decoder);
                    }
                } else if pdf.strict_structure && !matches!(resolved, Obj::Null) {
                    return Err(invalid("PDF font resource is not a dictionary"));
                }
            }
        }
    }
    let Some(contents) = page.contents else {
        return Ok(PageText::default());
    };
    let resolved = pdf.resolve(&contents)?;
    let mut data = Vec::new();
    match resolved {
        Obj::Stream(stream) => data = pdf.decode_stream(&stream)?,
        Obj::Array(items) => {
            for item in items {
                let resolved = pdf.resolve(&item)?;
                match resolved {
                    Obj::Stream(stream) => {
                        let part = pdf.decode_stream(&stream)?;
                        if data.len() + part.len() + 1 > MAX_STREAM_BYTES {
                            return Err(budget("Concatenated PDF content streams exceed budget"));
                        }
                        data.extend_from_slice(&part);
                        data.push(b'\n');
                    }
                    _ if pdf.strict_structure => {
                        return Err(invalid("PDF /Contents array entry is not a stream"))
                    }
                    _ => {}
                }
            }
        }
        Obj::Null => {}
        _ if pdf.strict_structure => {
            return Err(invalid("PDF /Contents is neither a stream nor an array"))
        }
        _ => {}
    }
    let mut page = PageText::default();
    interpret_content(&data, &fonts, &mut page, &mut pdf.content_ops, geometry)?;
    Ok(page)
}

fn normalize(text: &str) -> String {
    let mut out = String::new();
    let mut blank = false;
    for line in text.lines() {
        let trimmed = line.trim_end();
        if trimmed.is_empty() {
            blank = true;
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
            if blank {
                out.push('\n');
            }
        }
        blank = false;
        let mut space = false;
        for ch in trimmed.chars() {
            if ch != ' ' || !space {
                out.push(ch);
            }
            space = ch == ' ';
        }
    }
    out
}

// ── Public report types ─────────────────────────────────────────────────────

#[derive(Debug, Serialize)]
pub struct Page {
    pub page: u32,
    pub text: String,
}

#[derive(Debug, Serialize)]
pub struct PageDiagnostic {
    pub page: u32,
    pub code: &'static str,
    pub message: String,
}

#[derive(Debug, Serialize)]
pub struct Document {
    pub page_count: u32,
    pub pages_with_text: u32,
    /// `text_based` | `scanned` | `mixed` | `undetermined` for incomplete coverage.
    pub pdf_type: &'static str,
    pub needs_ocr: bool,
    pub pages_needing_ocr: Vec<u32>,
    /// One-based pages requested by an explicit selector, in document order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pages_selected: Vec<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pages_undecodable: Vec<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub page_diagnostics: Vec<PageDiagnostic>,
    pub undecodable_codes: usize,
    pub reconstructed_xref: bool,
    /// Pages joined by a blank line. Stored order, not reading order.
    pub text: String,
    pub pages: Vec<Page>,
    /// Present only when ruled grid extraction was requested.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tables: Option<Vec<Table>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub table_pages_limited: Vec<u32>,
}

fn markdown_control(ch: char) -> bool {
    ch.is_control() && !matches!(ch, '\n' | '\t')
}

impl Document {
    /// A generated page heading followed by literal stored text. Use the
    /// structured report to distinguish blank, OCR-needed and failed pages.
    pub fn markdown(&self) -> Result<String, Error> {
        use std::fmt::Write;
        let mut out = String::new();
        for page in &self.pages {
            writeln!(out, "## Page {}\n", page.page).expect("writing to a String");
            if page.text.is_empty() {
                out.push_str("<!-- No stored text; OCR may be needed. -->\n\n");
            } else {
                let literal = if page.text.chars().any(markdown_control) {
                    let mut escaped = String::new();
                    for ch in page.text.chars() {
                        if markdown_control(ch) {
                            write!(escaped, "\\u{{{:04X}}}", ch as u32)
                                .expect("writing to a String");
                        } else {
                            escaped.push(ch);
                        }
                        if escaped.len() > MAX_OUTPUT_CHARS {
                            return Err(budget("PDF Markdown exceeds the output byte budget"));
                        }
                    }
                    Cow::Owned(escaped)
                } else {
                    Cow::Borrowed(page.text.as_str())
                };
                crate::plain_text::append_literal_markdown(&mut out, &literal, MAX_OUTPUT_CHARS)?;
            }
            if out.len() > MAX_OUTPUT_CHARS {
                return Err(budget("PDF Markdown exceeds the output byte budget"));
            }
        }
        Ok(out)
    }
}

#[derive(Debug, Serialize)]
pub struct ExtractionReport {
    #[serde(flatten)]
    pub report: Report,
    pub document: Option<Document>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ExtractOptions<'a> {
    /// Allow page-local parse failures to leave a clearly marked partial result.
    pub allow_partial_pages: bool,
    /// An explicit one-based selection, such as `1,3-5`.
    pub pages: Option<&'a str>,
}

fn invalid_selection() -> Error {
    Error {
        code: "invalid_pdf_page_selection",
        message:
            "Use distinct one-based PDF page numbers or ranges within the document, such as 1,3-5"
                .into(),
        exit_code: 2,
    }
}

fn page_selection(spec: &str) -> Result<Vec<u32>, Error> {
    if spec.len() > MAX_PAGE_SELECTION_BYTES {
        return Err(budget("PDF page selection exceeds byte budget"));
    }
    let parse = |s: &str| {
        s.parse::<u32>()
            .ok()
            .filter(|&page| page > 0 && page <= MAX_PAGES as u32 && s == page.to_string())
            .ok_or_else(invalid_selection)
    };
    let mut pages = BTreeSet::new();
    for range in spec.split(',') {
        let (first, last) = match range.split_once('-') {
            Some((first, last)) => (parse(first)?, parse(last)?),
            None => {
                let page = parse(range)?;
                (page, page)
            }
        };
        if first > last || (first..=last).any(|page| !pages.insert(page)) {
            return Err(invalid_selection());
        }
    }
    Ok(pages.into_iter().collect())
}

fn fail(report: &mut Report, error: Error) {
    report.status = "failed";
    report.exit_code = error.exit_code;
    report.diagnostics.push(Diagnostic {
        code: error.code.into(),
        message: error.message,
    });
}

#[derive(Debug, Serialize)]
pub struct PageCount {
    pub count: u32,
    pub basis: &'static str,
}

#[derive(Debug, Serialize)]
pub struct PageSample {
    pub page: u32,
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<Diagnostic>,
}

#[derive(Debug, Serialize)]
pub struct DocumentInfo {
    pub format: &'static str,
    pub unit_kind: &'static str,
    pub pagination: PageCount,
    pub coverage: &'static str,
    pub sampled_pages: Vec<PageSample>,
    /// Sampled pages with no readable stored text. This is an OCR candidate signal.
    pub pages_needing_ocr: Vec<u32>,
}

#[derive(Debug, Serialize)]
pub struct InfoReport {
    #[serde(flatten)]
    pub report: Report,
    pub document_info: Option<DocumentInfo>,
}

fn info_selection(spec: Option<&str>) -> Result<Vec<u32>, Error> {
    let Some(spec) = spec else {
        return Ok(Vec::new());
    };
    if spec.len() > MAX_INFO_SAMPLE_SELECTION_BYTES {
        return Err(budget("PDF sample page selector exceeds the byte budget"));
    }
    let pages = page_selection(spec)?;
    if pages.len() > MAX_INFO_SAMPLE_PAGES {
        return Err(budget(format!(
            "PDF document info supports at most {MAX_INFO_SAMPLE_PAGES} sampled pages"
        )));
    }
    Ok(pages)
}

/// Inspect a PDF beneath the policy root without decoding any page content by default.
pub fn document_info(policy: &Policy, path: &Path, sample_pages: Option<&str>) -> InfoReport {
    document_info_with_hash(policy, path, sample_pages, false)
}

/// Include the digest of the exact in-memory bytes used for PDF inspection.
pub fn document_info_with_hash(
    policy: &Policy,
    path: &Path,
    sample_pages: Option<&str>,
    sha256: bool,
) -> InfoReport {
    info_report(path, |report| {
        let selection = info_selection(sample_pages)?;
        let file = policy.open(path)?;
        let size = file.metadata().map_err(Error::io)?.len();
        report.input.size_bytes = Some(size);
        let limit = policy.max_bytes.min(MAX_INFO_INPUT_BYTES);
        if size > limit {
            return Err(budget("PDF exceeds the document-info input byte budget"));
        }
        let mut bytes = Vec::new();
        let read = file.take(limit + 1).read_to_end(&mut bytes);
        report.input.bytes_probed = bytes.len();
        read.map_err(Error::io)?;
        if bytes.len() as u64 > limit {
            return Err(budget("PDF exceeds the actual read byte budget"));
        }
        if sha256 {
            report.input.sha256 = Some(crate::sha256_bytes(&bytes));
            report.input.bytes_hashed = Some(bytes.len() as u64);
        }
        info_inner(report, bytes, &selection)
    })
}

/// Inspect already admitted bytes supplied by a host. `source` is a report label only.
pub fn document_info_bytes(
    source: &Path,
    bytes: Vec<u8>,
    max_bytes: u64,
    sample_pages: Option<&str>,
) -> InfoReport {
    info_report(source, |report| {
        let selection = info_selection(sample_pages)?;
        let size = bytes.len() as u64;
        report.input.size_bytes = Some(size);
        if size > max_bytes.min(MAX_INFO_INPUT_BYTES) {
            return Err(budget("PDF exceeds the document-info input byte budget"));
        }
        report.input.bytes_probed = bytes.len();
        info_inner(report, bytes, &selection)
    })
}

fn info_report(
    source: &Path,
    inspect: impl FnOnce(&mut Report) -> Result<DocumentInfo, Error>,
) -> InfoReport {
    let start = Instant::now();
    let mut report = Report::new(source);
    report.engine = "fileforge-pdf-info";
    report.fidelity = "pdf_structure_and_optional_text_signals";
    let document_info = match inspect(&mut report) {
        Ok(info) => Some(info),
        Err(error) => {
            fail(&mut report, error);
            None
        }
    };
    report.duration_ms = start.elapsed().as_millis();
    InfoReport {
        report,
        document_info,
    }
}

fn info_inner(
    report: &mut Report,
    bytes: Vec<u8>,
    selection: &[u32],
) -> Result<DocumentInfo, Error> {
    if !bytes.starts_with(b"%PDF-") {
        return Err(Error {
            code: "unsupported_document_info_format",
            message: "Document info currently supports PDF inputs identified by their bytes".into(),
            exit_code: 3,
        });
    }
    report.input.detected_format = Some(Format::Pdf);
    report.input.pdf_header = pdf_header(&bytes);
    report.input.evidence = Some("bounded_pdf_page_tree_parse");
    let mut pdf = Pdf::load(bytes, true)?;
    let (page_count, pages) = load_page_tree(&mut pdf, Some(selection))?;
    let mut sampled_pages = Vec::with_capacity(pages.len());
    let mut pages_needing_ocr = Vec::new();
    for (number, page) in pages {
        let result = resolve_inherited_resources(&mut pdf, page.inherited.as_deref())
            .and_then(|resources| page_text(&mut pdf, page, resources, None));
        let (status, diagnostic) = match result {
            Ok(text) if text.undecodable > 0 => (
                "partial_stored_text",
                Some(Diagnostic {
                    code: "pdf_text_undecodable".into(),
                    message: format!("{} glyph code(s) had no Unicode mapping", text.undecodable),
                }),
            ),
            Ok(text) if text.text.trim().is_empty() => {
                pages_needing_ocr.push(number);
                ("no_readable_stored_text", None)
            }
            Ok(_) => ("has_stored_text", None),
            Err(error) if is_local_decode_error(&error) => {
                report.status = "partial";
                report.exit_code = 5;
                (
                    "decode_failed",
                    Some(Diagnostic {
                        code: error.code.into(),
                        message: error.message,
                    }),
                )
            }
            Err(error) => return Err(error),
        };
        sampled_pages.push(PageSample {
            page: number,
            status,
            diagnostic,
        });
    }
    Ok(DocumentInfo {
        format: "pdf",
        unit_kind: "page",
        pagination: PageCount {
            count: page_count,
            basis: "verified_page_tree",
        },
        coverage: if selection.is_empty() {
            "metadata_only"
        } else {
            "sample_only"
        },
        sampled_pages,
        pages_needing_ocr,
    })
}

fn load_page_tree(
    pdf: &mut Pdf,
    selection: Option<&[u32]>,
) -> Result<(u32, Vec<(u32, PageRef)>), Error> {
    let root = pdf
        .trailer
        .get("Root")
        .cloned()
        .ok_or_else(|| invalid("PDF has no catalog reference"))?;
    let catalog = pdf.resolve(&root)?;
    if pdf.strict_structure
        && !matches!(&catalog, Obj::Dict(dict) if dict.get("Type").and_then(Obj::as_name) == Some("Catalog"))
    {
        return Err(invalid("PDF trailer /Root is not a catalog dictionary"));
    }
    let catalog = catalog
        .as_dict()
        .ok_or_else(|| invalid("PDF catalog is not a dictionary"))?;
    let pages_ref = catalog
        .get("Pages")
        .cloned()
        .ok_or_else(|| invalid("PDF catalog has no /Pages tree"))?;
    let mut walk = PageWalk {
        selection,
        ..PageWalk::default()
    };
    collect_pages(pdf, pages_ref, None, &mut walk, 0)?;
    if walk.page_count == 0 {
        return Err(invalid("PDF page tree contains no pages"));
    }
    if let Some(selection) = selection {
        if selection.last().is_some_and(|&last| last > walk.page_count) {
            return Err(invalid_selection());
        }
        // Only selected page declarations need to survive structural validation.
        for number in walk.seen {
            pdf.cache.remove(&number);
        }
    }
    Ok((walk.page_count, walk.pages))
}

pub fn extract(policy: &Policy, path: &Path) -> ExtractionReport {
    extract_opened(policy, path, policy.open(path))
}

pub fn extract_with_options(
    policy: &Policy,
    path: &Path,
    options: ExtractOptions<'_>,
) -> ExtractionReport {
    extract_opened_with_options(policy, path, options, policy.open(path), Retain::default())
}

/// Extract stored text and a bounded subset of tables outlined by page rules.
pub fn extract_with_tables(
    policy: &Policy,
    path: &Path,
    options: ExtractOptions<'_>,
) -> ExtractionReport {
    extract_opened_with_options(
        policy,
        path,
        options,
        policy.open(path),
        Retain {
            tables: true,
            ..Retain::default()
        },
    )
}

/// The document text envelope can omit sections before page strings are retained.
pub(crate) fn extract_for_document(
    policy: &Policy,
    path: &Path,
    options: ExtractOptions<'_>,
    retain_page_records: bool,
    retain_joined_text: bool,
    expect_sha256: Option<&str>,
) -> ExtractionReport {
    extract_opened_with_options(
        policy,
        path,
        options,
        policy.open(path),
        Retain {
            pages: retain_page_records,
            joined_text: retain_joined_text,
            tables: false,
            expect_sha256,
        },
    )
}

pub(crate) fn extract_opened(
    policy: &Policy,
    path: &Path,
    file: Result<File, Error>,
) -> ExtractionReport {
    extract_opened_with_options(
        policy,
        path,
        ExtractOptions::default(),
        file,
        Retain::default(),
    )
}

struct Retain<'a> {
    pages: bool,
    joined_text: bool,
    tables: bool,
    expect_sha256: Option<&'a str>,
}

impl Default for Retain<'_> {
    fn default() -> Self {
        Self {
            pages: true,
            joined_text: true,
            tables: false,
            expect_sha256: None,
        }
    }
}

fn extract_opened_with_options(
    policy: &Policy,
    path: &Path,
    options: ExtractOptions<'_>,
    file: Result<File, Error>,
    Retain {
        pages: retain_page_records,
        joined_text: retain_joined_text,
        tables: include_tables,
        expect_sha256,
    }: Retain<'_>,
) -> ExtractionReport {
    let start = Instant::now();
    let mut report = Report::new(path);
    report.engine = "fileforge-pdf-text";
    report.fidelity = "stored_text_layer_approximate_reading_order";
    let result = (|| {
        let selection = options.pages.map(page_selection).transpose()?;
        let file = file?;
        let size = file.metadata().map_err(Error::io)?.len();
        report.input.size_bytes = Some(size);
        let limit = policy.max_bytes.min(MAX_INPUT_BYTES);
        if size > limit {
            return Err(budget("PDF exceeds the text-extraction input byte budget"));
        }
        let mut bytes = Vec::new();
        let read = file.take(limit + 1).read_to_end(&mut bytes);
        report.input.bytes_probed = bytes.len();
        read.map_err(Error::io)?;
        if bytes.len() as u64 > limit {
            return Err(budget("PDF exceeds the actual read byte budget"));
        }
        if let Some(expected) = expect_sha256 {
            let actual = crate::sha256_bytes(&bytes);
            crate::check_expected_sha256(expected, &actual)?;
            report.input.sha256 = Some(actual);
            report.input.bytes_hashed = Some(bytes.len() as u64);
        }
        report.input.detected_format = Some(Format::Pdf);
        report.input.pdf_header = pdf_header(&bytes);
        report.input.evidence = Some("bounded_pdf_text_layer_parse");

        let strict_structure = options.allow_partial_pages || selection.is_some();
        let mut pdf = Pdf::load(bytes, strict_structure)?;
        let (page_count, refs) = load_page_tree(&mut pdf, selection.as_deref())?;

        let selected_count = refs.len() as u32;
        let full_selection = selected_count == page_count;
        let mut pages = if retain_page_records {
            Vec::with_capacity(refs.len())
        } else {
            Vec::new()
        };
        let mut needing_ocr = Vec::new();
        let mut page_diagnostics = Vec::new();
        let mut undecodable = 0usize;
        let mut with_text = 0u32;
        let mut joined = String::new();
        let mut joined_bytes = 0;
        let mut tables = include_tables.then(Vec::new);
        let mut table_pages_limited = Vec::new();
        let mut table_cells = 0usize;
        let mut table_bytes = 0usize;
        let mut geometry_work = pdf_tables::MAX_DOCUMENT_GEOMETRY_WORK;
        for (number, page) in refs {
            let inherited = resolve_inherited_resources(&mut pdf, page.inherited.as_deref())?;
            let mut geometry = include_tables.then(pdf_tables::Geometry::default);
            let extracted = match page_text(&mut pdf, page, inherited, geometry.as_mut()) {
                Ok(extracted) => extracted,
                Err(error) if options.allow_partial_pages && is_local_decode_error(&error) => {
                    page_diagnostics.push(PageDiagnostic {
                        page: number,
                        code: error.code,
                        message: error.message,
                    });
                    continue;
                }
                Err(error) => return Err(error),
            };
            if let (Some(geometry), Some(tables)) = (geometry, tables.as_mut()) {
                let (found, limited) = geometry.finish(number, &mut geometry_work);
                if limited {
                    table_pages_limited.push(number);
                }
                for table in &found {
                    table_cells += table.cells.len();
                    table_bytes += table
                        .cells
                        .iter()
                        .map(|cell| cell.text.len())
                        .sum::<usize>();
                }
                if table_cells > 65_536 || table_bytes > MAX_OUTPUT_CHARS {
                    return Err(budget("PDF table output exceeds the document budget"));
                }
                tables.extend(found);
            }
            let text = normalize(&extracted.text);
            undecodable += extracted.undecodable;
            if text.is_empty() {
                needing_ocr.push(number);
            } else {
                let separator = if with_text == 0 { 0 } else { 2 };
                with_text += 1;
                joined_bytes += separator + text.len();
                if joined_bytes > MAX_OUTPUT_CHARS {
                    return Err(budget("Joined PDF text exceeds the document byte budget"));
                }
                if retain_joined_text {
                    if !retain_page_records && joined.is_empty() {
                        joined = text;
                        continue;
                    }
                    if !joined.is_empty() {
                        joined.push_str("\n\n");
                    }
                    joined.push_str(&text);
                }
            }
            if retain_page_records {
                pages.push(Page { page: number, text });
            }
        }
        if with_text == 0 && needing_ocr.is_empty() {
            let first = page_diagnostics
                .first()
                .ok_or_else(|| invalid("PDF page selection yielded no pages"))?;
            return Err(Error {
                code: first.code,
                message: format!(
                    "No PDF pages were decoded. Page {}: {}",
                    first.page, first.message
                ),
                exit_code: if first.code == "unsupported_pdf" {
                    3
                } else {
                    2
                },
            });
        }
        let partial = !page_diagnostics.is_empty();
        let pdf_type = if partial || !full_selection {
            "undetermined"
        } else if needing_ocr.is_empty() {
            "text_based"
        } else if with_text == 0 {
            "scanned"
        } else {
            "mixed"
        };
        if partial || undecodable > 0 {
            report.fidelity = "lossy_partial_content";
        }
        if undecodable > 0 {
            report.warnings.push(Diagnostic {
                code: "pdf_text_undecodable".into(),
                message: format!(
                    "{undecodable} glyph code(s) had no Unicode mapping (identity CID fonts without /ToUnicode) and were emitted as U+FFFD. Text is partial, not a faithful transcription."
                ),
            });
        }
        if pdf.reconstructed {
            report.warnings.push(Diagnostic {
                code: "pdf_xref_reconstructed".into(),
                message: "The cross-reference table was unusable and object offsets were recovered by scanning; page order follows recovered objects.".into(),
            });
        }
        if !needing_ocr.is_empty() {
            let message = if full_selection {
                format!("{} of {page_count} page(s) contain no text-showing operators; those pages need OCR and are reported in pages_needing_ocr rather than returned as empty text.", needing_ocr.len())
            } else {
                format!("{} of {selected_count} selected PDF page(s) yielded no stored text; see pages_needing_ocr for their original page numbers.", needing_ocr.len())
            };
            report.warnings.push(Diagnostic {
                code: "pdf_pages_need_ocr".into(),
                message,
            });
        }
        if !table_pages_limited.is_empty() {
            report.warnings.push(Diagnostic {
                code: "pdf_table_pages_limited".into(),
                message: "Table geometry exceeded page or document work limits; see table_pages_limited. Stored text is unaffected.".into(),
            });
        }
        Ok(Document {
            page_count,
            pages_with_text: with_text,
            pdf_type,
            needs_ocr: full_selection && !partial && with_text == 0,
            pages_needing_ocr: needing_ocr,
            pages_selected: selection.unwrap_or_default(),
            pages_undecodable: page_diagnostics.iter().map(|item| item.page).collect(),
            page_diagnostics,
            undecodable_codes: undecodable,
            reconstructed_xref: pdf.reconstructed,
            text: joined,
            pages,
            tables,
            table_pages_limited,
        })
    })();
    match result {
        Ok(document) => {
            if !document.pages_undecodable.is_empty() {
                report.status = "partial";
                report.exit_code = 5;
            }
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

fn pdf_header(bytes: &[u8]) -> Option<crate::pdf::HeaderEvidence> {
    crate::pdf::header_evidence(&bytes[..bytes.len().min(16)])
}

// ── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a minimal but structurally valid PDF with a classic xref table.
    fn synth(objects: &[&str], root: u32) -> Vec<u8> {
        let mut out = String::from("%PDF-1.7\n");
        let mut offsets = Vec::new();
        for (index, body) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.push_str(&format!("{} 0 obj\n{body}\nendobj\n", index + 1));
        }
        let xref = out.len();
        out.push_str(&format!("xref\n0 {}\n", objects.len() + 1));
        out.push_str("0000000000 65535 f \n");
        for offset in &offsets {
            out.push_str(&format!("{offset:010} 00000 n \n"));
        }
        out.push_str(&format!(
            "trailer\n<< /Size {} /Root {root} 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        ));
        out.into_bytes()
    }

    fn simple_pdf(show: &str) -> Vec<u8> {
        let content = format!("BT /F1 12 Tf 72 720 Td ({show}) Tj ET");
        let objects = ["<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>"
                .to_string(),
            format!(
                "<< /Length {} >>\nstream\n{}\nendstream",
                content.len(),
                content
            ),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
                .to_string()];
        let refs: Vec<&str> = objects.iter().map(String::as_str).collect();
        synth(&refs, 1)
    }

    fn extract_bytes(bytes: Vec<u8>) -> ExtractionReport {
        extract_bytes_with_options(bytes, ExtractOptions::default())
    }

    fn extract_bytes_with_options(bytes: Vec<u8>, options: ExtractOptions<'_>) -> ExtractionReport {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.pdf"), &bytes).unwrap();
        let policy = Policy::new(dir.path(), 64 * 1024 * 1024).unwrap();
        extract_with_options(&policy, Path::new("a.pdf"), options)
    }

    const PARTIAL: ExtractOptions<'static> = ExtractOptions {
        allow_partial_pages: true,
        pages: None,
    };

    fn selection_pdf() -> Vec<u8> {
        let text = "BT /F1 12 Tf (First) Tj ET";
        let stream = format!("<< /Length {} >>\nstream\n{text}\nendstream", text.len());
        synth(&[
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R 6 0 R] /Count 4 /Resources << /Font << /F1 9 0 R >> >> >>",
            "<< /Type /Page /Contents 7 0 R >>",
            "<< /Type /Pages /Kids [8 0 R] /Count 1 /Resources 99 0 R >>",
            "<< /Type /Page >>",
            "<< /Type /Page /Contents 10 0 R >>",
            &stream,
            "<< /Type /Page /Contents 98 0 R >>",
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
            "<< /Length 1 /Filter /DCTDecode >>\nstream\nx\nendstream",
        ], 1)
    }

    #[test]
    fn document_info_counts_without_accessing_broken_page_contents_or_resources() {
        let info = |sample| {
            document_info_bytes(
                Path::new("admitted.pdf"),
                selection_pdf(),
                MAX_INFO_INPUT_BYTES,
                sample,
            )
        };
        let metadata = info(None);
        assert_eq!(metadata.report.exit_code, 0);
        let metadata = metadata.document_info.unwrap();
        assert_eq!(metadata.pagination.count, 4);
        assert_eq!(metadata.coverage, "metadata_only");
        assert!(metadata.sampled_pages.is_empty());

        let sampled = info(Some("3,1,4"));
        assert_eq!(sampled.report.exit_code, 5);
        let sampled = sampled.document_info.unwrap();
        assert_eq!(sampled.coverage, "sample_only");
        assert_eq!(sampled.pagination.count, 4);
        assert_eq!(sampled.pages_needing_ocr, [3]);
        assert_eq!(
            sampled
                .sampled_pages
                .iter()
                .map(|sample| (sample.page, sample.status))
                .collect::<Vec<_>>(),
            [
                (1, "has_stored_text"),
                (3, "no_readable_stored_text"),
                (4, "decode_failed")
            ]
        );
        for (pages, code) in [
            ("5", "invalid_pdf_page_selection"),
            ("1-9", "security_rejected"),
        ] {
            let failure = info(Some(pages));
            assert!(failure.document_info.is_none());
            assert_eq!(failure.report.diagnostics[0].code, code);
        }
    }

    #[test]
    fn document_info_rejects_an_inconsistent_page_tree_count() {
        let bytes = synth(
            &[
                "<< /Type /Catalog /Pages 2 0 R >>",
                "<< /Type /Pages /Kids [3 0 R] /Count 2 >>",
                "<< /Type /Page /Parent 2 0 R >>",
            ],
            1,
        );
        let result = document_info_bytes(Path::new("wrong-count.pdf"), bytes, 4096, None);
        assert_eq!(result.report.exit_code, 2);
        assert!(result.document_info.is_none());
    }

    #[test]
    fn page_selection_validates_ranges_and_preserves_document_order() {
        assert_eq!(page_selection("5,1-3").unwrap(), [1, 2, 3, 5]);
        assert_eq!(page_selection("1-5000").unwrap().len(), MAX_PAGES);
        for invalid in [
            "", "0", "01", "+1", " 1", "1,", "4-2", "1,1", "1-3,2", "1-2-3", "5001",
        ] {
            assert_eq!(
                page_selection(invalid).unwrap_err().code,
                "invalid_pdf_page_selection"
            );
        }
        assert_eq!(
            page_selection(&"1".repeat(MAX_PAGE_SELECTION_BYTES + 1))
                .unwrap_err()
                .code,
            "security_rejected"
        );
    }

    #[test]
    fn selected_pages_skip_unrequested_contents_and_resource_branches() {
        let bytes = selection_pdf();
        assert!(extract_bytes(bytes.clone()).document.is_none());
        let report = extract_bytes_with_options(
            bytes.clone(),
            ExtractOptions {
                pages: Some("3,1"),
                ..Default::default()
            },
        );
        assert_eq!(
            (report.report.status, report.report.exit_code),
            ("success", 0)
        );
        let doc = report.document.unwrap();
        assert_eq!(doc.page_count, 4);
        assert_eq!(doc.pages_selected, [1, 3]);
        assert_eq!(
            doc.pages.iter().map(|page| page.page).collect::<Vec<_>>(),
            [1, 3]
        );
        assert_eq!(doc.pages_with_text, 1);
        assert_eq!(doc.text, "First");
        assert!(doc.pages_undecodable.is_empty());
        assert_eq!(doc.pages_needing_ocr, [3]);
        assert_eq!(doc.pdf_type, "undetermined");
        assert!(!doc.needs_ocr);

        let report = extract_bytes_with_options(
            bytes.clone(),
            ExtractOptions {
                pages: Some("4,1"),
                ..PARTIAL
            },
        );
        assert_eq!(
            (report.report.status, report.report.exit_code),
            ("partial", 5)
        );
        let doc = report.document.unwrap();
        assert_eq!(doc.pages_selected, [1, 4]);
        assert_eq!(doc.pages_undecodable, [4]);
        assert!(doc.pages_needing_ocr.is_empty());
        assert_eq!(doc.pages[0].page, 1);

        let bad_ref = extract_bytes_with_options(
            bytes.clone(),
            ExtractOptions {
                pages: Some("1-2"),
                ..PARTIAL
            },
        );
        assert!(bad_ref.document.is_none());
        assert_eq!(bad_ref.report.diagnostics[0].code, "invalid_pdf_xref");

        let bounds = extract_bytes_with_options(
            bytes.clone(),
            ExtractOptions {
                pages: Some("5"),
                ..Default::default()
            },
        );
        assert!(bounds.document.is_none());
        assert_eq!(
            bounds.report.diagnostics[0].code,
            "invalid_pdf_page_selection"
        );

        let dir = tempfile::tempdir().unwrap();
        let path = Path::new("selected.pdf");
        std::fs::write(dir.path().join(path), bytes).unwrap();
        let policy = Policy::new(dir.path(), MAX_INPUT_BYTES).unwrap();
        let result = crate::document::extract_with_options(
            &policy,
            path,
            crate::document::DocumentOptions {
                pages: Some("1,3"),
                omit_sections: true,
                ..Default::default()
            },
        );
        assert_eq!(result.exit_code, 0);
        assert_eq!(result.text, "First");
        assert_eq!(result.pages, Some(4));
        assert_eq!(result.pages_selected, [1, 3]);
        assert!(result.sections.is_empty());
    }

    #[test]
    fn sections_only_keeps_surviving_and_empty_pages_without_aggregate() {
        let dir = tempfile::tempdir().unwrap();
        let path = Path::new("selected.pdf");
        std::fs::write(dir.path().join(path), selection_pdf()).unwrap();
        let policy = Policy::new(dir.path(), MAX_INPUT_BYTES).unwrap();
        let result = crate::document::extract_pdf_sections(
            &policy,
            path,
            crate::document::DocumentOptions {
                pages: Some("1,3,4"),
                allow_partial_pdf_pages: true,
                omit_sections: false,
            },
        );
        assert_eq!(result.status, "partial");
        assert_eq!(result.exit_code, 5);
        assert_eq!(result.text_representation, Some("sections_only"));
        assert_eq!(result.text, "");
        assert_eq!(result.text_chars, 5);
        assert_eq!(result.pages, Some(4));
        assert_eq!(result.pages_selected, [1, 3, 4]);
        assert_eq!(result.pages_needing_ocr, [3]);
        assert_eq!(result.pages_undecodable, [4]);
        assert_eq!(result.sections[0].text, "First");
        assert_eq!(result.sections[1].name, "Page 3");
        assert!(result.sections[1].text.is_empty());
    }

    #[test]
    fn page_selection_requires_full_tree_and_input_admission() {
        let bytes = selection_pdf();
        let options = ExtractOptions {
            pages: Some("1"),
            ..PARTIAL
        };
        for (bad, code) in [
            (
                String::from_utf8(bytes.clone())
                    .unwrap()
                    .replace("/Count 1", "/Count 2"),
                "invalid_pdf",
            ),
            (
                String::from_utf8(bytes.clone())
                    .unwrap()
                    .replace("/Root 1 0 R", "/Root 1 0 R /Encrypt << >>"),
                "encrypted_pdf",
            ),
        ] {
            let result = extract_bytes_with_options(bad.into_bytes(), options);
            assert!(result.document.is_none());
            assert_eq!(result.report.diagnostics[0].code, code);
        }
        let dir = tempfile::tempdir().unwrap();
        let path = Path::new("large.pdf");
        std::fs::write(dir.path().join(path), &bytes).unwrap();
        let policy = Policy::new(dir.path(), bytes.len() as u64 - 1).unwrap();
        let result = extract_with_options(&policy, path, options);
        assert!(result.document.is_none());
        assert_eq!(result.report.diagnostics[0].code, "security_rejected");
    }

    #[test]
    fn optional_partial_results_keep_original_page_numbers_and_separate_blanks() {
        let bytes = synth(
            &[
                "<< /Type /Catalog /Pages 2 0 R >>",
                "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R 6 0 R 7 0 R] /Count 5 >>",
                "<< /Type /Page /Contents 8 0 R >>",
                "<< /Type /Page /Contents 9 0 R >>",
                "<< /Type /Page >>",
                "<< /Type /Page /Contents [10 0 R 11 0 R] >>",
                "<< /Type /Page /Contents 12 0 R >>",
                "<< /Length 16 >>\nstream\nBT (First) Tj ET\nendstream",
                "<< /Length 1 /Filter /DCTDecode >>\nstream\nx\nendstream",
                "<< /Length 20 >>\nstream\nBT (Discarded) Tj ET\nendstream",
                "<< >>",
                "<< /Length 15 >>\nstream\nBT (Last) Tj ET\nendstream",
            ],
            1,
        );
        let strict = extract_bytes(bytes.clone());
        assert_eq!(strict.report.status, "failed");
        assert!(strict.document.is_none());

        let report = extract_bytes_with_options(bytes.clone(), PARTIAL);
        assert_eq!(
            (report.report.status, report.report.exit_code),
            ("partial", 5)
        );
        let document = report.document.unwrap();
        assert_eq!(document.page_count, 5);
        assert_eq!(document.pages_with_text, 2);
        assert_eq!(document.text, "First\n\nLast");
        assert_eq!(document.pdf_type, "undetermined");
        assert!(!document.needs_ocr);
        assert_eq!(document.pages_needing_ocr, [3]);
        assert_eq!(document.pages_undecodable, [2, 4]);
        assert_eq!(
            document.pages.iter().map(|p| p.page).collect::<Vec<_>>(),
            [1, 3, 5]
        );
        assert_eq!(document.page_diagnostics[0].code, "unsupported_pdf");
        assert_eq!(document.page_diagnostics[1].code, "invalid_pdf");
        assert_eq!(document.page_diagnostics[1].page, 4);

        let dir = tempfile::tempdir().unwrap();
        let path = Path::new("mixed.pdf");
        std::fs::write(dir.path().join(path), bytes).unwrap();
        let policy = Policy::new(dir.path(), MAX_INPUT_BYTES).unwrap();
        let result = crate::document::extract_with_options(
            &policy,
            path,
            crate::document::DocumentOptions {
                allow_partial_pdf_pages: true,
                ..Default::default()
            },
        );
        assert_eq!((result.status, result.exit_code), ("partial", 5));
        assert_eq!(
            result
                .sections
                .iter()
                .map(|section| section.name.as_str())
                .collect::<Vec<_>>(),
            ["Page 1", "Page 3", "Page 5"]
        );
        assert_eq!(result.pages, Some(5));
        assert_eq!(result.pages_undecodable, [2, 4]);
        assert_eq!(result.pages_needing_ocr, [3]);
    }

    #[test]
    fn partial_mode_rejects_xref_tree_encryption_and_all_failed_pages() {
        let catalog = "<< /Type /Catalog /Pages 2 0 R >>";
        let tree = "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>";
        let blank = "<< /Type /Page >>";
        let content = "<< /Type /Page /Contents 5 0 R >>";
        let encrypted = "<< /Length 1 /Filter [/DCTDecode /Crypt] >>\nstream\nx\nendstream";
        let broken = "<< /Length 1 /Filter /FlateDecode >>\nstream\n!\nendstream";
        for (objects, code) in [
            (
                vec![catalog, tree, blank, content, encrypted],
                "encrypted_pdf",
            ),
            (vec![catalog, tree, blank, content], "invalid_pdf_xref"),
            (
                vec![
                    catalog,
                    "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 3 >>",
                    blank,
                    content,
                    broken,
                ],
                "invalid_pdf",
            ),
            (vec![catalog, tree, content, content, broken], "invalid_pdf"),
        ] {
            let report = extract_bytes_with_options(synth(&objects, 1), PARTIAL);
            assert!(report.document.is_none());
            assert_eq!(report.report.status, "failed");
            assert_eq!(report.report.diagnostics[0].code, code);
        }

        let mut bad_xref = simple_pdf("Recovered by the default reader");
        let start = find_last(&bad_xref, b"startxref\n").unwrap() + b"startxref\n".len();
        let end = bad_xref[start..].iter().position(|&b| b == b'\n').unwrap() + start;
        bad_xref[start..end].fill(b'0');
        assert!(
            extract_bytes(bad_xref.clone())
                .document
                .unwrap()
                .reconstructed_xref
        );
        assert!(extract_bytes_with_options(bad_xref, PARTIAL)
            .document
            .is_none());
    }

    #[test]
    fn failed_filter_prefix_and_unfiltered_data_consume_the_document_budget() {
        let mut pdf = Pdf::load(simple_pdf("hello"), true).unwrap();
        let raw_at = pdf.bytes.len();
        pdf.bytes.extend_from_slice(b"4142?ab");
        let bad = StreamObj {
            dict: BTreeMap::from([("Filter".into(), Obj::Name("AHx".into()))]),
            raw: raw_at..raw_at + 5,
        };
        assert_eq!(pdf.decode_stream(&bad).unwrap_err().code, "invalid_pdf");
        assert_eq!(pdf.decoded_total, 2);
        assert_eq!(pdf.filter_input_total, 5);
        let plain = StreamObj {
            dict: BTreeMap::new(),
            raw: raw_at + 5..raw_at + 7,
        };
        pdf.decoded_total = MAX_TOTAL_DECODED - 2;
        assert_eq!(pdf.decode_stream(&plain).unwrap(), b"ab");
        assert_eq!(
            pdf.decode_stream(&plain).unwrap_err().code,
            "security_rejected"
        );
    }

    #[test]
    fn cmap_and_glyph_expansions_are_bounded_before_appending() {
        let mut font = FontDecoder::default();
        let mut total = CmapBudget {
            entries: 0,
            bytes: MAX_TOTAL_DECODED - 3,
        };
        assert_eq!(
            parse_cmap(
                b"1 beginbfrange <0001> <0003> <4E00> endbfrange",
                &mut font,
                &mut total,
                true
            )
            .unwrap_err()
            .code,
            "security_rejected"
        );
        assert_eq!(font.map.len(), 1);

        let mut font = FontDecoder {
            code_bytes: 1,
            ..FontDecoder::default()
        };
        font.map.insert(u32::from(b'A'), "中文".into());
        assert_eq!(decode_with(Some(&font), b"A", 6).unwrap().0, "中文");
        assert_eq!(
            decode_with(Some(&font), b"AA", 6).unwrap_err().code,
            "security_rejected"
        );
    }

    #[test]
    fn extracts_simple_win_ansi_text() {
        let report = extract_bytes(simple_pdf("Hello Forge"));
        assert_eq!(
            report.report.exit_code, 0,
            "{:?}",
            report.report.diagnostics
        );
        let document = report.document.unwrap();
        assert_eq!(document.page_count, 1);
        assert_eq!(document.text, "Hello Forge");
        assert_eq!(document.pdf_type, "text_based");
        assert!(!document.needs_ocr);
    }

    #[test]
    fn page_without_text_is_flagged_for_ocr() {
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>".to_string(),
            "<< /Length 4 >>\nstream\nq Q\nendstream".to_string(),
        ];
        let refs: Vec<&str> = objects.iter().map(String::as_str).collect();
        let report = extract_bytes(synth(&refs, 1));
        assert_eq!(report.report.exit_code, 0);
        let document = report.document.unwrap();
        assert!(document.needs_ocr);
        assert_eq!(document.pdf_type, "scanned");
        assert_eq!(document.pages_needing_ocr, vec![1]);
    }

    #[test]
    fn encrypted_documents_are_rejected_not_decrypted() {
        let mut bytes = simple_pdf("secret");
        let text = String::from_utf8_lossy(&bytes).replace(
            "/Root 1 0 R",
            "/Root 1 0 R /Encrypt << /Filter /Standard /V 2 >>",
        );
        bytes = text.into_bytes();
        // startxref offsets shift; reconstruction must still find the trailer.
        let report = extract_bytes(bytes);
        assert_eq!(report.report.exit_code, 3);
        assert_eq!(report.report.diagnostics[0].code, "encrypted_pdf");
    }

    #[test]
    fn non_pdf_container_is_not_guessed() {
        let report = extract_bytes(b"PK\x03\x04 not a pdf".to_vec());
        assert_eq!(report.report.exit_code, 3);
        assert_eq!(
            report.report.diagnostics[0].code,
            "ooxml_container_mismatch"
        );
    }

    #[test]
    fn to_unicode_cmap_maps_two_byte_codes() {
        let cmap = "/CIDInit /ProcSet findresource begin\nbegincmap\n\
                    1 begincodespacerange <0000> <FFFF> endcodespacerange\n\
                    2 beginbfchar <0001> <4E2D> <0002> <6587> endbfchar\n\
                    endcmap\nend\n";
        let content = "BT /F1 12 Tf 72 720 Td <00010002> Tj ET";
        let objects = ["<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>"
                .to_string(),
            format!(
                "<< /Length {} >>\nstream\n{}\nendstream",
                content.len(),
                content
            ),
            "<< /Type /Font /Subtype /Type0 /BaseFont /SimSun /Encoding /Identity-H /ToUnicode 6 0 R >>"
                .to_string(),
            format!("<< /Length {} >>\nstream\n{}\nendstream", cmap.len(), cmap)];
        let refs: Vec<&str> = objects.iter().map(String::as_str).collect();
        let report = extract_bytes(synth(&refs, 1));
        assert_eq!(
            report.report.exit_code, 0,
            "{:?}",
            report.report.diagnostics
        );
        assert_eq!(report.document.unwrap().text, "中文");
    }

    #[test]
    fn tj_array_gaps_become_spaces() {
        let content = "BT /F1 12 Tf 72 720 Td [(Hello) -400 (World)] TJ ET";
        let objects = ["<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>"
                .to_string(),
            format!(
                "<< /Length {} >>\nstream\n{}\nendstream",
                content.len(),
                content
            ),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string()];
        let refs: Vec<&str> = objects.iter().map(String::as_str).collect();
        let report = extract_bytes(synth(&refs, 1));
        assert_eq!(report.document.unwrap().text, "Hello World");
    }

    #[test]
    fn object_stream_and_xref_stream_are_read() {
        // Object 1 (catalog) and 2 (pages) live inside object stream 4.
        let object_one = "<< /Type /Catalog /Pages 2 0 R >>";
        let object_two = "<< /Type /Pages /Kids [3 0 R] /Count 1 >>";
        let members = format!("{object_one} {object_two}");
        let first = format!("1 0 2 {} ", object_one.len() + 1);
        let objstm_data = format!("{first}{members}");
        let content = "BT /F1 9 Tf 10 10 Td (Compressed) Tj ET";
        let mut out = String::from("%PDF-1.7\n");
        let obj3 = out.len();
        out.push_str("3 0 obj\n<< /Type /Page /Parent 2 0 R /Contents 5 0 R >>\nendobj\n");
        let obj4 = out.len();
        out.push_str(&format!(
            "4 0 obj\n<< /Type /ObjStm /N 2 /First {} /Length {} >>\nstream\n{}\nendstream\nendobj\n",
            first.len(),
            objstm_data.len(),
            objstm_data
        ));
        let obj5 = out.len();
        out.push_str(&format!(
            "5 0 obj\n<< /Length {} >>\nstream\n{}\nendstream\nendobj\n",
            content.len(),
            content
        ));
        let xref_at = out.len();
        // xref stream: W [1 4 2]; entries 0..5.
        let mut rows: Vec<u8> = Vec::new();
        let mut row = |kind: u8, field2: u32, field3: u16| {
            rows.push(kind);
            rows.extend_from_slice(&field2.to_be_bytes());
            rows.extend_from_slice(&field3.to_be_bytes());
        };
        row(0, 0, 0xffff);
        row(2, 4, 0);
        row(2, 4, 1);
        row(1, obj3 as u32, 0);
        row(1, obj4 as u32, 0);
        row(1, obj5 as u32, 0);
        out.push_str(&format!(
            "6 0 obj\n<< /Type /XRef /Size 7 /W [1 4 2] /Root 1 0 R /Length {} >>\nstream\n",
            rows.len()
        ));
        let mut bytes = out.into_bytes();
        bytes.extend_from_slice(&rows);
        bytes.extend_from_slice(
            format!("\nendstream\nendobj\nstartxref\n{xref_at}\n%%EOF\n").as_bytes(),
        );
        let report = extract_bytes(bytes);
        assert_eq!(
            report.report.exit_code, 0,
            "{:?}",
            report.report.diagnostics
        );
        assert_eq!(report.document.unwrap().text, "Compressed");
    }

    #[test]
    fn predictor_rows_are_reconstructed() {
        // Filter type 2 (Up) with a single column of one byte.
        let data = [2u8, 5, 2, 3];
        let out = png_unpredict(&data, 1, 1, 8).unwrap();
        assert_eq!(out, vec![5, 8]);
    }

    #[test]
    fn normalization_collapses_runs_and_trailing_blank_lines() {
        assert_eq!(normalize("a   b\n\n\nc\n"), "a b\n\nc");
    }

    /// LZW encoder used only to exercise the decoder. Written to the classic
    /// rule (grow the code width one code before the table fills, the way PDF
    /// asks for through `/EarlyChange 1`), so a mismatch means the decoder is
    /// wrong, not that the fixture is convenient.
    fn lzw_encode(data: &[u8]) -> Vec<u8> {
        fn append(bits: &mut Vec<bool>, code: u16, width: usize) {
            for shift in (0..width).rev() {
                bits.push((code >> shift) & 1 == 1);
            }
        }
        fn fresh() -> std::collections::HashMap<Vec<u8>, u16> {
            (0u16..256).map(|b| (vec![b as u8], b)).collect()
        }
        let mut table = fresh();
        let mut next: u16 = 258;
        let mut width = 9usize;
        let mut bits: Vec<bool> = Vec::new();
        let mut current: Vec<u8> = Vec::new();
        for &byte in data {
            let mut candidate = current.clone();
            candidate.push(byte);
            if table.contains_key(&candidate) {
                current = candidate;
                continue;
            }
            append(&mut bits, table[&current], width);
            // A compliant stream clears the table before it fills; without this
            // the two sides would start numbering new codes differently.
            if next >= 4090 {
                append(&mut bits, 256, width);
                table = fresh();
                next = 258;
                width = 9;
            } else {
                table.insert(candidate, next);
                next += 1;
                // The decoder lags one entry behind the encoder, so the encoder
                // switches width one code later than the decoder's `- 1` rule;
                // both then change width on the same code.
                if width < 12 && usize::from(next) >= (1usize << width) {
                    width += 1;
                }
            }
            current = vec![byte];
        }
        if !current.is_empty() {
            append(&mut bits, table[&current], width);
        }
        append(&mut bits, 257, width);
        bits.chunks(8)
            .map(|chunk| {
                let mut byte = 0u8;
                for (index, bit) in chunk.iter().enumerate() {
                    if *bit {
                        byte |= 1 << (7 - index);
                    }
                }
                byte
            })
            .collect()
    }

    #[test]
    fn lzw_decodes_hand_assembled_codes() {
        // 9-bit codes 65 ('A'), 66 ('B'), 257 (end), MSB first.
        let mut out = Vec::new();
        lzw_decode(&[0x20, 0x90, 0xa0, 0x20], 1024, true, &mut out).unwrap();
        assert_eq!(out, b"AB");
        // A code that names the entry being built repeats the previous run:
        // 65 ('A') then 258, which the table is about to define as "AA".
        let mut packed = Vec::new();
        let mut byte = 0u8;
        let mut count = 0;
        for symbol in "001000001100000010".chars() {
            byte = (byte << 1) | u8::from(symbol == '1');
            count += 1;
            if count == 8 {
                packed.push(byte);
                byte = 0;
                count = 0;
            }
        }
        if count > 0 {
            packed.push(byte << (8 - count));
        }
        out.clear();
        lzw_decode(&packed, 1024, true, &mut out).unwrap();
        assert_eq!(out, b"AAA");
    }

    #[test]
    fn lzw_round_trips_across_code_width_growth() {
        // Long enough to grow the code width more than once.
        let source: Vec<u8> = b"the quick brown fox jumps over a lazy dog. "
            .iter()
            .cycle()
            .take(4000)
            .copied()
            .collect();
        let mut out = Vec::new();
        lzw_decode(&lzw_encode(&source), 1 << 20, true, &mut out).unwrap();
        assert_eq!(out, source);
    }

    #[test]
    fn run_length_decodes_literal_and_repeat_runs() {
        // 2 literal bytes ("ab"), then 4 copies of 'c', then end of data.
        let data = [0x01, b'a', b'b', 0xfd, b'c', 0x80];
        let mut out = Vec::new();
        run_length_decode(&data, 1024, &mut out).unwrap();
        assert_eq!(out, b"abcccc");
        // A repeat run that ends before its byte is a truncated stream.
        assert_eq!(
            run_length_decode(&[0xfe], 1024, &mut Vec::new())
                .unwrap_err()
                .code,
            "invalid_pdf"
        );
    }

    #[test]
    fn a_stale_offset_is_repaired_from_the_scanned_definition() {
        // Object 3's xref entry is repointed at object 4, so parsing yields the
        // wrong number and the repair path has to find the real definition.
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>".to_string(),
            "<< /Length 4 >>\nstream\nq Q\nendstream".to_string(),
        ];
        let refs: Vec<&str> = objects.iter().map(String::as_str).collect();
        let mut pdf = Pdf::load(synth(&refs, 1), false).unwrap();
        let wrong = match pdf.xref.get(&4) {
            Some(XrefEntry::Offset(offset)) => *offset,
            _ => panic!("expected an offset entry for object 4"),
        };
        pdf.xref.insert(3, XrefEntry::Offset(wrong));
        let repaired = pdf.get(3).unwrap();
        assert_eq!(
            repaired
                .as_dict()
                .and_then(|dict| dict.get("Type"))
                .and_then(Obj::as_name),
            Some("Page")
        );
    }

    #[test]
    fn object_scan_keeps_numbers_that_sit_next_to_each_other_apart() {
        // `112 0 obj` contains the bytes `12 0 obj`, and a later definition of
        // the same number is the one that is current after an update.
        let bytes = b"12 0 obj\n<< >>\nendobj\n112 0 obj\n<< >>\nendobj\n12 0 obj\n<< >>\nendobj\n";
        let offsets = scan_object_offsets(bytes);
        assert_eq!(offsets.len(), 2, "{offsets:?}");
        assert_eq!(offsets.get(&112), Some(&22), "{offsets:?}");
        // The last definition of object 12 wins.
        assert_eq!(offsets.get(&12), Some(&45), "{offsets:?}");
    }

    #[test]
    fn incremental_update_sections_are_all_followed() {
        // Base document, then an appended update that only redefines object 4
        // and points back at the first section through /Prev.
        let base = simple_pdf("First");
        let first_xref = find_last(&base, b"startxref").unwrap() + 10;
        let first_offset: usize = String::from_utf8_lossy(&base[first_xref..])
            .lines()
            .next()
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let mut bytes = base.clone();
        let updated = "BT /F1 12 Tf 72 720 Td (Second) Tj ET";
        let object_at = bytes.len();
        bytes.extend_from_slice(
            format!(
                "4 0 obj\n<< /Length {} >>\nstream\n{}\nendstream\nendobj\n",
                updated.len(),
                updated
            )
            .as_bytes(),
        );
        let xref_at = bytes.len();
        bytes.extend_from_slice(
            format!(
                "xref\n0 1\n0000000000 65535 f \n4 1\n{object_at:010} 00000 n \n\
                 trailer\n<< /Size 6 /Root 1 0 R /Prev {first_offset} >>\nstartxref\n{xref_at}\n%%EOF\n"
            )
            .as_bytes(),
        );
        let mut pdf = Pdf::load(bytes, false).unwrap();
        // Without following /Prev only the one updated entry is known.
        assert_eq!(pdf.xref.len(), 5, "{:?}", pdf.xref.keys());
        let pages = pdf.get(2).unwrap();
        assert_eq!(
            pages
                .as_dict()
                .and_then(|dict| dict.get("Type"))
                .and_then(Obj::as_name),
            Some("Pages")
        );
    }

    #[test]
    fn a_gap_before_an_empty_run_is_not_lost() {
        // The middle string shows nothing, so the gap on each side must still
        // resolve to a single space rather than disappear.
        let content = "BT /F1 12 Tf 72 720 Td [(Hello) -400 () -400 (World)] TJ ET";
        let objects = ["<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>"
                .to_string(),
            format!(
                "<< /Length {} >>\nstream\n{}\nendstream",
                content.len(),
                content
            ),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string()];
        let refs: Vec<&str> = objects.iter().map(String::as_str).collect();
        let report = extract_bytes(synth(&refs, 1));
        assert_eq!(report.document.unwrap().text, "Hello World");
    }
}
