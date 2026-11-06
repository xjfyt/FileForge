//! Processing-only JPEG envelope. Office image extraction retains its older validator.
//! This walks all scans, tables and metadata before decoding. It is not an entropy validator.
use crate::Error;
use std::ops::Range;
pub const MAX_SIDE: u32 = 4096;
pub const MAX_PIXELS: u64 = 12 * 1024 * 1024;
pub const MAX_SCANS: usize = 16;
pub const MAX_COEFFICIENT_BYTES: u64 = 80 * 1024 * 1024;
pub const MAX_SCAN_WORK: u64 = 192 * 1024 * 1024;
pub const MAX_ESTIMATED_WORKING_BYTES: u64 = 224 * 1024 * 1024;
pub struct Evidence {
    pub width: u32,
    pub height: u32,
    pub progressive: bool,
    pub scans: usize,
    pub coefficient_bytes: u64,
    pub scan_work: u64,
    pub estimated_working_bytes: u64,
    pub segments: Vec<(u8, Range<usize>)>,
}
fn invalid() -> Error {
    Error {
        code: "invalid_jpeg_structure",
        message: "Invalid JPEG processing frame, table or scan sequence".into(),
        exit_code: 2,
    }
}
fn unsupported() -> Error {
    Error {code:"unsupported_jpeg_processing",message:"JPEG processing supports only 8-bit baseline single-scan or bounded progressive grayscale/YCbCr, without restarts or extended coding".into(),exit_code:3}
}
fn budget() -> Error {
    Error::security("JPEG processing dimension, coefficient, scan-work or estimated working-set budget exceeded")
}
// Numeric-only accounting helpers. Checked operations keep budget failures
// recoverable even if these helpers are reused outside today's dimension envelope.
fn next_scan_count(current: usize) -> Result<usize, Error> {
    current
        .checked_add(1)
        .filter(|n| *n <= MAX_SCANS)
        .ok_or_else(budget)
}
fn component_blocks(mx: u64, my: u64, horizontal: u64, vertical: u64) -> Result<u64, Error> {
    mx.checked_mul(my)
        .and_then(|n| n.checked_mul(horizontal))
        .and_then(|n| n.checked_mul(vertical))
        .ok_or_else(budget)
}
fn add_coefficient_bytes(current: u64, blocks: u64) -> Result<u64, Error> {
    blocks
        .checked_mul(64)
        .and_then(|n| n.checked_mul(2))
        .and_then(|n| current.checked_add(n))
        .filter(|n| *n <= MAX_COEFFICIENT_BYTES)
        .ok_or_else(budget)
}
fn add_scan_work(current: u64, blocks: u64, spectral_coefficients: u64) -> Result<u64, Error> {
    blocks
        .checked_mul(spectral_coefficients)
        .and_then(|n| current.checked_add(n))
        .filter(|n| *n <= MAX_SCAN_WORK)
        .ok_or_else(budget)
}
fn working_bytes(width: u64, height: u64, coefficient_bytes: u64) -> Result<u64, Error> {
    width
        .checked_mul(height)
        .and_then(|n| n.checked_mul(9))
        .and_then(|n| n.checked_add(coefficient_bytes))
        .and_then(|n| n.checked_add(24 * 1024 * 1024))
        .filter(|n| *n <= MAX_ESTIMATED_WORKING_BYTES)
        .ok_or_else(budget)
}
pub fn dimensions(w: u32, h: u32) -> Result<(), Error> {
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || u64::from(w) * u64::from(h) > MAX_PIXELS
    {
        return Err(budget());
    }
    Ok(())
}
fn word(b: &[u8]) -> Result<u16, Error> {
    Ok(u16::from_be_bytes(b.try_into().map_err(|_| invalid())?))
}
fn quant(data: &[u8], tables: &mut [bool; 4]) -> Result<(), Error> {
    if data.is_empty() {
        return Err(invalid());
    }
    let mut p = 0;
    let mut seen = [false; 4];
    while p < data.len() {
        let tag = data[p];
        p += 1;
        let id = usize::from(tag & 15);
        if tag >> 4 != 0 || id > 3 {
            return Err(unsupported());
        }
        if seen[id] {
            return Err(invalid());
        }
        seen[id] = true;
        let values = data.get(p..p + 64).ok_or_else(invalid)?;
        if values.contains(&0) {
            return Err(invalid());
        }
        p += 64;
        tables[id] = true;
    }
    Ok(())
}
fn huffman(data: &[u8], tables: &mut [[bool; 2]; 2]) -> Result<(), Error> {
    if data.is_empty() {
        return Err(invalid());
    }
    let mut p = 0;
    let mut seen = [[false; 2]; 2];
    while p < data.len() {
        let tag = data[p];
        p += 1;
        let class = usize::from(tag >> 4);
        let id = usize::from(tag & 15);
        if class > 1 || id > 1 {
            return Err(unsupported());
        }
        if seen[class][id] {
            return Err(invalid());
        }
        seen[class][id] = true;
        let counts = data.get(p..p + 16).ok_or_else(invalid)?;
        p += 16;
        let mut room = 1i32;
        let mut n = 0usize;
        for c in counts {
            room = room * 2 - i32::from(*c);
            if room <= 0 {
                return Err(invalid());
            }
            n += usize::from(*c);
        }
        if n == 0 || n > 256 {
            return Err(invalid());
        }
        let values = data.get(p..p + n).ok_or_else(invalid)?;
        p += n;
        let mut symbols = [false; 256];
        for v in values {
            if symbols[usize::from(*v)] || (class == 0 && *v > 11) || (class == 1 && v & 15 > 10) {
                return Err(invalid());
            }
            symbols[usize::from(*v)] = true;
        }
        tables[class][id] = true;
    }
    Ok(())
}
struct Component {
    id: u8,
    quant: usize,
    blocks: u64,
    bits: [Option<u8>; 64],
}
pub fn check(bytes: &[u8]) -> Result<Evidence, Error> {
    if bytes.len() > 8 * 1024 * 1024 {
        return Err(budget());
    }
    if !bytes.starts_with(&[255, 216]) {
        return Err(invalid());
    }
    let (mut p, mut markers, mut metadata) = (2usize, 1usize, 0usize);
    let mut result = Evidence {
        width: 0,
        height: 0,
        progressive: false,
        scans: 0,
        coefficient_bytes: 0,
        scan_work: 0,
        estimated_working_bytes: 0,
        segments: Vec::new(),
    };
    let mut frame = false;
    let mut components: Vec<Component> = Vec::new();
    let mut qt = [false; 4];
    let mut ht = [[false; 2]; 2];
    while p < bytes.len() {
        if bytes[p] != 255 {
            return Err(invalid());
        }
        while bytes.get(p) == Some(&255) {
            p += 1;
        }
        let marker = *bytes.get(p).ok_or_else(invalid)?;
        p += 1;
        markers += 1;
        if markers > crate::jpeg_structure::MAX_MARKERS {
            return Err(budget());
        }
        if marker == 0xd9 {
            if p != bytes.len()
                || result.scans == 0
                || components
                    .iter()
                    .any(|c| c.bits.iter().any(Option::is_none))
            {
                return Err(invalid());
            }
            if !result.progressive {
                crate::jpeg_structure::check(bytes)?;
            }
            return Ok(result);
        }
        if !matches!(
            marker,
            0xc0 | 0xc2 | 0xc4 | 0xdb | 0xda | 0xe0..=0xef | 0xfe
        ) {
            return Err(unsupported());
        }
        let len = usize::from(word(bytes.get(p..p + 2).ok_or_else(invalid)?)?);
        if len < 2 {
            return Err(invalid());
        }
        let end = p.checked_add(len).ok_or_else(invalid)?;
        let range = p + 2..end;
        let data = bytes.get(range.clone()).ok_or_else(invalid)?;
        p = end;
        result.segments.push((marker, range));
        match marker {
            0xe0..=0xef | 0xfe => {
                metadata += data.len();
                if metadata > crate::jpeg_structure::MAX_METADATA_BYTES {
                    return Err(budget());
                }
            }
            0xdb => {
                if result.scans > 0 {
                    return Err(unsupported());
                }
                quant(data, &mut qt)?;
            }
            0xc4 => huffman(data, &mut ht)?,
            0xc0 | 0xc2 => {
                if frame || data.len() < 6 {
                    return Err(invalid());
                }
                frame = true;
                result.progressive = marker == 0xc2;
                if data[0] != 8 {
                    return Err(unsupported());
                }
                result.height = u32::from(word(&data[1..3])?);
                result.width = u32::from(word(&data[3..5])?);
                dimensions(result.width, result.height)?;
                let count = usize::from(data[5]);
                if ![1, 3].contains(&count) {
                    return Err(unsupported());
                }
                if data.len() != 6 + count * 3 {
                    return Err(invalid());
                }
                let first = data[7];
                let (hmax, vmax) = (u64::from(first >> 4), u64::from(first & 15));
                if ![0x11, 0x21, 0x22].contains(&first) || (count == 1 && first != 0x11) {
                    return Err(unsupported());
                }
                let mx = u64::from(result.width).div_ceil(hmax * 8);
                let my = u64::from(result.height).div_ceil(vmax * 8);
                for (i, c) in data[6..].as_chunks::<3>().0.iter().enumerate() {
                    if components.iter().any(|a| a.id == c[0]) || c[2] > 3 {
                        return Err(invalid());
                    }
                    if i > 0 && c[1] != 0x11 {
                        return Err(unsupported());
                    }
                    let blocks =
                        component_blocks(mx, my, u64::from(c[1] >> 4), u64::from(c[1] & 15))?;
                    components.push(Component {
                        id: c[0],
                        quant: usize::from(c[2]),
                        blocks,
                        bits: [None; 64],
                    });
                    result.coefficient_bytes =
                        add_coefficient_bytes(result.coefficient_bytes, blocks)?;
                }
                // Conservative explicit accounting envelope: three simultaneous RGB buffers,
                // all padded i16 DCT coefficients (even baseline), and 24 MiB I/O/scratch.
                // This is admission accounting, not an allocator or OS process-memory limit.
                result.estimated_working_bytes = working_bytes(
                    u64::from(result.width),
                    u64::from(result.height),
                    result.coefficient_bytes,
                )?;
            }
            0xda => {
                if !frame || data.is_empty() {
                    return Err(invalid());
                }
                let n = usize::from(data[0]);
                if n == 0 || n > components.len() || data.len() != 1 + n * 2 + 3 {
                    return Err(invalid());
                }
                result.scans = next_scan_count(result.scans)?;
                let ss = data[1 + n * 2];
                let se = data[2 + n * 2];
                let ah = data[3 + n * 2] >> 4;
                let al = data[3 + n * 2] & 15;
                if result.progressive {
                    if ss > se
                        || se > 63
                        || ah > 13
                        || al > 13
                        || (ss == 0 && se != 0)
                        || (ss > 0 && n != 1)
                        || (ah != 0 && ah != al + 1)
                    {
                        return Err(invalid());
                    }
                } else if result.scans != 1
                    || n != components.len()
                    || (ss, se, ah, al) != (0, 63, 0, 0)
                {
                    return Err(unsupported());
                }
                // The resource model follows zune's interleaved-first coefficient allocation.
                // Restrict initial progressive DC to every frame component (normal libjpeg layout).
                if result.progressive
                    && result.scans == 1
                    && (ss != 0 || ah != 0 || n != components.len())
                {
                    return Err(unsupported());
                }
                let mut used = Vec::new();
                for pair in data[1..1 + n * 2].as_chunks::<2>().0 {
                    let comp = components
                        .iter_mut()
                        .find(|c| c.id == pair[0])
                        .ok_or_else(invalid)?;
                    if used.contains(&pair[0]) || !qt[comp.quant] {
                        return Err(invalid());
                    }
                    used.push(pair[0]);
                    let (dc, ac) = (usize::from(pair[1] >> 4), usize::from(pair[1] & 15));
                    if dc > 1 || ac > 1 {
                        return Err(unsupported());
                    }
                    if (!result.progressive && (!ht[0][dc] || !ht[1][ac]))
                        || (result.progressive
                            && ((ss == 0 && ah == 0 && !ht[0][dc]) || (ss > 0 && !ht[1][ac])))
                    {
                        return Err(invalid());
                    }
                    if result.progressive && ((ss == 0 && ac != 0) || (ss > 0 && dc != 0)) {
                        return Err(unsupported());
                    }
                    for bit in &mut comp.bits[usize::from(ss)..=usize::from(se)] {
                        if (ah == 0 && bit.is_some()) || (ah != 0 && *bit != Some(ah)) {
                            return Err(invalid());
                        }
                        *bit = Some(al);
                    }
                    result.scan_work =
                        add_scan_work(result.scan_work, comp.blocks, u64::from(se - ss + 1))?;
                }
                let start = p;
                loop {
                    let b = *bytes.get(p).ok_or_else(invalid)?;
                    if b != 255 {
                        p += 1;
                        continue;
                    }
                    if bytes.get(p + 1) == Some(&0) {
                        p += 2;
                        continue;
                    }
                    if p == start {
                        return Err(invalid());
                    }
                    // Preserve the next complete marker for the outer loop, including fills.
                    break;
                }
            }
            _ => unreachable!(),
        }
    }
    Err(invalid())
}

#[cfg(test)]
mod budget_tests {
    use super::*;
    fn rejected<T>(result: Result<T, Error>) {
        let error = result
            .err()
            .expect("budget calculation must reject this number");
        assert_eq!(error.code, "security_rejected");
        assert_eq!(error.exit_code, 4);
    }
    #[test]
    fn scan_count_exact_limit_next_and_overflow() {
        assert_eq!(next_scan_count(0).unwrap(), 1);
        assert_eq!(next_scan_count(MAX_SCANS - 1).unwrap(), MAX_SCANS);
        rejected(next_scan_count(MAX_SCANS));
        rejected(next_scan_count(usize::MAX));
    }
    #[test]
    fn component_geometry_checked_multiplication() {
        assert_eq!(component_blocks(252, 189, 2, 2).unwrap(), 190_512);
        assert_eq!(component_blocks(u64::MAX, 1, 1, 1).unwrap(), u64::MAX);
        // All intermediate multiplication positions are checked; no image bytes.
        rejected(component_blocks(u64::MAX, 2, 1, 1));
        rejected(component_blocks(u64::MAX, 1, 2, 1));
        rejected(component_blocks(u64::MAX, 1, 1, 2));
    }
    #[test]
    fn coefficient_bytes_exact_limit_next_and_overflow() {
        assert_eq!(add_coefficient_bytes(128, 2).unwrap(), 384);
        assert_eq!(
            add_coefficient_bytes(0, MAX_COEFFICIENT_BYTES / 128).unwrap(),
            MAX_COEFFICIENT_BYTES
        );
        assert_eq!(
            add_coefficient_bytes(MAX_COEFFICIENT_BYTES - 128, 1).unwrap(),
            MAX_COEFFICIENT_BYTES
        );
        rejected(add_coefficient_bytes(MAX_COEFFICIENT_BYTES - 127, 1)); // one byte over
        rejected(add_coefficient_bytes(0, MAX_COEFFICIENT_BYTES / 128 + 1));
        rejected(add_coefficient_bytes(0, u64::MAX)); // blocks * 64
        rejected(add_coefficient_bytes(0, u64::MAX / 64)); // then * 2
        rejected(add_coefficient_bytes(u64::MAX, 1)); // accumulation
    }
    #[test]
    fn scan_work_exact_limit_next_and_overflow() {
        assert_eq!(add_scan_work(128, 8, 64).unwrap(), 640);
        assert_eq!(
            add_scan_work(0, MAX_SCAN_WORK / 64, 64).unwrap(),
            MAX_SCAN_WORK
        );
        assert_eq!(
            add_scan_work(MAX_SCAN_WORK - 64, 1, 64).unwrap(),
            MAX_SCAN_WORK
        );
        rejected(add_scan_work(MAX_SCAN_WORK - 63, 1, 64)); // one visit over
        rejected(add_scan_work(0, u64::MAX, 64));
        rejected(add_scan_work(u64::MAX, 1, 1));
    }
    #[test]
    fn working_set_exact_limit_next_and_overflow() {
        assert_eq!(working_bytes(4032, 3024, 73_156_608).unwrap(), 208_057_344);
        // Test this independent arithmetic envelope, not image admission. The
        // dimension and coefficient limits are separately enforced by the caller.
        let coefficient = 56 * 1024 * 1024;
        assert_eq!(
            working_bytes(4096, 4096, coefficient).unwrap(),
            MAX_ESTIMATED_WORKING_BYTES
        );
        rejected(working_bytes(4096, 4096, coefficient + 1));
        rejected(working_bytes(u64::MAX, 2, 0)); // width * height
        rejected(working_bytes(u64::MAX / 2, 1, 0)); // pixels * 9
        rejected(working_bytes(1, 1, u64::MAX)); // coefficient addition
        rejected(working_bytes(0, 1, u64::MAX)); // scratch addition
    }
}
