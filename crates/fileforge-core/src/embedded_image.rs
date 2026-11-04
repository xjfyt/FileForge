//! Shared bounded image structure evidence; never pixel decoding or sanitization.
use crate::Error;
use serde::Serialize;
use std::collections::BTreeSet;
pub const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_METADATA_BYTES: usize = 1024 * 1024;
pub const MAX_CHUNKS: usize = 4096;
pub const MAX_DIMENSION: u32 = 16384;
pub const MAX_PIXELS: u64 = 16 * 1024 * 1024;
pub const MAX_REPORT_BYTES: usize = 1024 * 1024;
#[derive(Debug, Serialize)]
pub struct PngEvidence {
    pub width: u32,
    pub height: u32,
    pub bit_depth: u8,
    pub color_type: u8,
    pub chunks: usize,
    pub structure_checked: bool,
    pub pixel_data_validated: bool,
    pub image_decoded: bool,
    pub sanitized: bool,
}
fn invalid() -> Error {
    Error {
        code: "invalid_png_structure",
        message: "Malformed PNG structure, order, CRC or unsupported values; no image exported"
            .into(),
        exit_code: 2,
    }
}
fn unsupported() -> Error {
    Error { code: "unsupported_png_subset", message: "Only bounded non-interlaced PNG with IHDR/PLTE/IDAT/IEND, tRNS, gAMA, cHRM, sRGB, pHYs and tEXt chunks is supported; no image exported".into(), exit_code: 3 }
}
fn budget() -> Error {
    Error::security("PNG export budget exceeded; no image exported")
}
fn u32be(bytes: &[u8]) -> Result<u32, Error> {
    Ok(u32::from_be_bytes(bytes.try_into().map_err(|_| invalid())?))
}
/// Checks only a documented structural subset. IDAT bytes are deliberately not inflated.
pub(crate) fn check_png(bytes: &[u8]) -> Result<PngEvidence, Error> {
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(budget());
    }
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(invalid());
    }
    let mut pos = 8usize;
    let mut count = 0;
    let mut metadata = 0usize;
    let mut seen = BTreeSet::new();
    let mut width = 0;
    let mut height = 0;
    let mut depth = 0;
    let mut color = 0;
    let mut palette = 0usize;
    let mut idat = false;
    let mut idat_ended = false;
    let mut idat_bytes = 0usize;
    while pos < bytes.len() {
        count += 1;
        if count > MAX_CHUNKS {
            return Err(budget());
        }
        let header = bytes
            .get(pos..pos.checked_add(8).ok_or_else(invalid)?)
            .ok_or_else(invalid)?;
        let length = usize::try_from(u32be(&header[..4])?).map_err(|_| invalid())?;
        let kind: [u8; 4] = header[4..8].try_into().map_err(|_| invalid())?;
        let end = pos
            .checked_add(12)
            .and_then(|n| n.checked_add(length))
            .ok_or_else(invalid)?;
        let chunk = bytes.get(pos..end).ok_or_else(invalid)?;
        let data = &chunk[8..8 + length];
        if crc32fast::hash(&chunk[4..8 + length]) != u32be(&chunk[8 + length..])? {
            return Err(invalid());
        }
        if count == 1 && kind != *b"IHDR" {
            return Err(invalid());
        }
        if kind != *b"IDAT" {
            metadata = metadata.checked_add(length).ok_or_else(budget)?;
            if metadata > MAX_METADATA_BYTES {
                return Err(budget());
            }
            if idat {
                idat_ended = true;
            }
        }
        if !matches!(&kind, b"IDAT" | b"tEXt") && !seen.insert(kind) {
            return Err(invalid());
        }
        match &kind {
            b"IHDR" => {
                if count != 1 || data.len() != 13 {
                    return Err(invalid());
                }
                width = u32be(&data[..4])?;
                height = u32be(&data[4..8])?;
                depth = data[8];
                color = data[9];
                if width == 0 || height == 0 {
                    return Err(invalid());
                }
                if width > MAX_DIMENSION
                    || height > MAX_DIMENSION
                    || u64::from(width) * u64::from(height) > MAX_PIXELS
                {
                    return Err(budget());
                }
                let valid = match color {
                    0 => [1, 2, 4, 8, 16].contains(&depth),
                    2 | 4 | 6 => [8, 16].contains(&depth),
                    3 => [1, 2, 4, 8].contains(&depth),
                    _ => false,
                };
                if !valid || data[10] != 0 || data[11] != 0 {
                    return Err(invalid());
                }
                if data[12] != 0 {
                    return Err(unsupported());
                }
            }
            b"PLTE" => {
                if idat
                    || seen.contains(b"tRNS")
                    || [0, 4].contains(&color)
                    || data.is_empty()
                    || data.len() % 3 != 0
                    || data.len() > 768
                {
                    return Err(invalid());
                }
                palette = data.len() / 3;
                if color == 3 && palette > (1usize << depth) {
                    return Err(invalid());
                }
            }
            b"tRNS" => {
                if idat {
                    return Err(invalid());
                }
                let valid = match color {
                    0 => {
                        data.len() == 2
                            && u32::from(u16::from_be_bytes(data[..2].try_into().unwrap()))
                                < (1u32 << depth)
                    }
                    2 => {
                        data.len() == 6
                            && data.as_chunks::<2>().0.iter().all(|x| {
                                u32::from(u16::from_be_bytes([x[0], x[1]])) < (1u32 << depth)
                            })
                    }
                    3 => palette > 0 && !data.is_empty() && data.len() <= palette,
                    _ => false,
                };
                if !valid {
                    return Err(invalid());
                }
            }
            b"IDAT" => {
                if idat_ended || (color == 3 && palette == 0) {
                    return Err(invalid());
                }
                idat = true;
                idat_bytes = idat_bytes.checked_add(length).ok_or_else(budget)?;
            }
            b"IEND" => {
                if !data.is_empty() || !idat || idat_bytes == 0 || end != bytes.len() {
                    return Err(invalid());
                }
                return Ok(PngEvidence {
                    width,
                    height,
                    bit_depth: depth,
                    color_type: color,
                    chunks: count,
                    structure_checked: true,
                    pixel_data_validated: false,
                    image_decoded: false,
                    sanitized: false,
                });
            }
            b"gAMA" | b"cHRM" | b"sRGB" => {
                if idat || palette > 0 {
                    return Err(invalid());
                }
                let valid = match &kind {
                    b"gAMA" => data.len() == 4 && u32be(data)? != 0,
                    b"cHRM" => data.len() == 32,
                    b"sRGB" => data.len() == 1 && data[0] <= 3,
                    _ => false,
                };
                if !valid {
                    return Err(invalid());
                }
            }
            b"pHYs" => {
                if idat || data.len() != 9 || data[8] > 1 {
                    return Err(invalid());
                }
            }
            b"tEXt" => {
                let split = data.iter().position(|&b| b == 0).ok_or_else(invalid)?;
                let key = &data[..split];
                if !(1..=79).contains(&split)
                    || key.first() == Some(&b' ')
                    || key.last() == Some(&b' ')
                    || key.windows(2).any(|x| x == b"  ")
                    || key
                        .iter()
                        .any(|b| !((32..=126).contains(b) || (161..=255).contains(b)))
                    || data[split + 1..].contains(&0)
                {
                    return Err(invalid());
                }
            }
            _ => return Err(unsupported()),
        }
        pos = end;
    }
    Err(invalid())
}
