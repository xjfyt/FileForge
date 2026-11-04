//! Bounded baseline single-scan JPEG marker/table evidence, not entropy decoding.
use crate::{embedded_image, Error};
use serde::Serialize;
pub const MAX_MARKERS: usize = 4096;
pub const MAX_METADATA_BYTES: usize = 1024 * 1024;
#[derive(Debug, Serialize)]
pub struct JpegEvidence {
    pub width: u16,
    pub height: u16,
    pub components: u8,
    pub coding: &'static str,
    pub markers: usize,
    pub metadata_bytes: usize,
    pub marker_structure_checked: bool,
    pub entropy_data_validated: bool,
    pub image_decoded: bool,
    pub sanitized: bool,
}
struct Frame {
    width: u16,
    height: u16,
    components: Vec<(u8, u8)>,
}
fn invalid() -> Error {
    Error {
        code: "invalid_jpeg_structure",
        message:
            "Malformed JPEG marker, segment, frame, scan or table declaration; no image exported"
                .into(),
        exit_code: 2,
    }
}
fn unsupported() -> Error {
    Error {code:"unsupported_jpeg_subset",message:"Only 8-bit baseline single-frame/single-scan JPEG with one or three components, limited sampling, no restart markers and no unknown extensions is supported".into(),exit_code:3}
}
fn budget() -> Error {
    Error::security("JPEG export budget exceeded; no image exported")
}
fn word(bytes: &[u8]) -> Result<u16, Error> {
    Ok(u16::from_be_bytes(bytes.try_into().map_err(|_| invalid())?))
}
fn quant(data: &[u8], tables: &mut [bool; 4]) -> Result<(), Error> {
    if data.is_empty() {
        return Err(invalid());
    }
    let mut pos = 0;
    while pos < data.len() {
        let spec = data[pos];
        pos += 1;
        let id = usize::from(spec & 15);
        if spec >> 4 != 0 || id > 3 {
            return Err(unsupported());
        }
        if tables[id] {
            return Err(invalid());
        }
        let values = data.get(pos..pos + 64).ok_or_else(invalid)?;
        if values.contains(&0) {
            return Err(invalid());
        }
        tables[id] = true;
        pos += 64;
    }
    Ok(())
}
fn huffman(data: &[u8], tables: &mut [[bool; 2]; 2]) -> Result<(), Error> {
    if data.is_empty() {
        return Err(invalid());
    }
    let mut pos = 0;
    while pos < data.len() {
        let spec = data[pos];
        pos += 1;
        let class = usize::from(spec >> 4);
        let id = usize::from(spec & 15);
        if class > 1 || id > 1 {
            return Err(unsupported());
        }
        if tables[class][id] {
            return Err(invalid());
        }
        let counts = data.get(pos..pos + 16).ok_or_else(invalid)?;
        pos += 16;
        let mut room = 1i32;
        let mut count = 0usize;
        for n in counts {
            room = room * 2 - i32::from(*n);
            if room <= 0 {
                return Err(invalid());
            }
            count += usize::from(*n);
        }
        if count == 0 || count > 256 {
            return Err(invalid());
        }
        let values = data.get(pos..pos + count).ok_or_else(invalid)?;
        pos += count;
        let mut used = [false; 256];
        for value in values {
            if used[usize::from(*value)] {
                return Err(invalid());
            }
            used[usize::from(*value)] = true;
            let valid = if class == 0 {
                *value <= 11
            } else {
                let size = value & 15;
                size <= 10 && (size != 0 || [0, 0xf0].contains(value))
            };
            if !valid {
                return Err(invalid());
            }
        }
        tables[class][id] = true;
    }
    Ok(())
}
/// Does not consume Huffman bits or count MCUs. Arbitrary entropy data can pass.
pub(crate) fn check(bytes: &[u8]) -> Result<JpegEvidence, Error> {
    if bytes.len() > embedded_image::MAX_IMAGE_BYTES {
        return Err(budget());
    }
    if !bytes.starts_with(&[0xff, 0xd8]) {
        return Err(invalid());
    }
    let mut pos = 2usize;
    let mut markers = 1usize;
    let mut metadata = 0usize;
    let mut quant_tables = [false; 4];
    let mut huffman_tables = [[false; 2]; 2];
    let mut frame: Option<Frame> = None;
    while pos < bytes.len() {
        if bytes[pos] != 0xff {
            return Err(invalid());
        }
        while bytes.get(pos) == Some(&0xff) {
            pos += 1;
        }
        let code = *bytes.get(pos).ok_or_else(invalid)?;
        pos += 1;
        markers += 1;
        if markers > MAX_MARKERS {
            return Err(budget());
        }
        if !matches!(code, 0xc0 | 0xc4 | 0xdb | 0xda | 0xe0..=0xef | 0xfe) {
            return Err(if matches!(code, 0 | 0xd8 | 0xd9) {
                invalid()
            } else {
                unsupported()
            });
        }
        let length = usize::from(word(bytes.get(pos..pos + 2).ok_or_else(invalid)?)?);
        if length < 2 {
            return Err(invalid());
        }
        let end = pos.checked_add(length).ok_or_else(invalid)?;
        let data = bytes.get(pos + 2..end).ok_or_else(invalid)?;
        pos = end;
        match code {
            0xe0..=0xef | 0xfe => {
                metadata = metadata.checked_add(data.len()).ok_or_else(budget)?;
                if metadata > MAX_METADATA_BYTES {
                    return Err(budget());
                }
            }
            0xdb => quant(data, &mut quant_tables)?,
            0xc4 => huffman(data, &mut huffman_tables)?,
            0xc0 => {
                if frame.is_some() || data.len() < 6 {
                    return Err(invalid());
                }
                if data[0] != 8 {
                    return Err(unsupported());
                }
                let height = word(&data[1..3])?;
                let width = word(&data[3..5])?;
                let count = usize::from(data[5]);
                if ![1, 3].contains(&count) {
                    return Err(unsupported());
                }
                if data.len() != 6 + 3 * count || width == 0 || height == 0 {
                    return Err(invalid());
                }
                if u32::from(width) > embedded_image::MAX_DIMENSION
                    || u32::from(height) > embedded_image::MAX_DIMENSION
                    || u64::from(width) * u64::from(height) > embedded_image::MAX_PIXELS
                {
                    return Err(budget());
                }
                let mut components = Vec::new();
                for (i, c) in data[6..].as_chunks::<3>().0.iter().enumerate() {
                    if components.iter().any(|(id, _)| *id == c[0]) || c[2] > 3 {
                        return Err(invalid());
                    }
                    let allowed = if count == 1 || i > 0 {
                        c[1] == 0x11
                    } else {
                        [0x11, 0x21, 0x22].contains(&c[1])
                    };
                    if !allowed {
                        return Err(unsupported());
                    }
                    components.push((c[0], c[2]));
                }
                frame = Some(Frame {
                    width,
                    height,
                    components,
                });
            }
            0xda => {
                let Frame {
                    width,
                    height,
                    components,
                } = frame.as_ref().ok_or_else(invalid)?;
                if data.is_empty() {
                    return Err(invalid());
                }
                let count = usize::from(data[0]);
                if count != components.len()
                    || data.len() != 1 + 2 * count + 3
                    || data[1 + 2 * count..] != [0, 63, 0]
                {
                    return Err(invalid());
                }
                let mut used = Vec::new();
                for c in data[1..1 + 2 * count].as_chunks::<2>().0 {
                    let component = components
                        .iter()
                        .find(|(id, _)| *id == c[0])
                        .ok_or_else(invalid)?;
                    if used.contains(&c[0]) || !quant_tables[usize::from(component.1)] {
                        return Err(invalid());
                    }
                    used.push(c[0]);
                    let dc = usize::from(c[1] >> 4);
                    let ac = usize::from(c[1] & 15);
                    if dc > 1 || ac > 1 {
                        return Err(unsupported());
                    }
                    if !huffman_tables[0][dc] || !huffman_tables[1][ac] {
                        return Err(invalid());
                    }
                }
                let mut entropy_bytes = 0usize;
                while pos < bytes.len() {
                    if bytes[pos] != 0xff {
                        entropy_bytes += 1;
                        pos += 1;
                        continue;
                    }
                    pos += 1;
                    let mut fills = 0;
                    while bytes.get(pos) == Some(&0xff) {
                        fills += 1;
                        pos += 1;
                    }
                    let next = *bytes.get(pos).ok_or_else(invalid)?;
                    pos += 1;
                    match next {
                        0 if fills == 0 => entropy_bytes += 1,
                        0 => return Err(invalid()),
                        0xd9 => {
                            markers += 1;
                            if markers > MAX_MARKERS {
                                return Err(budget());
                            }
                            if pos != bytes.len() || entropy_bytes == 0 {
                                return Err(invalid());
                            }
                            return Ok(JpegEvidence {
                                width: *width,
                                height: *height,
                                components: count as u8,
                                coding: "baseline_huffman_single_scan",
                                markers,
                                metadata_bytes: metadata,
                                marker_structure_checked: true,
                                entropy_data_validated: false,
                                image_decoded: false,
                                sanitized: false,
                            });
                        }
                        _ => return Err(unsupported()),
                    }
                }
                return Err(invalid());
            }
            _ => unreachable!(),
        }
    }
    Err(invalid())
}

#[cfg(test)]
mod tests {
    use super::*;
    const GRAY: &[u8] = include_bytes!("../tests/fixtures/encoder-baseline-gray.jpg");
    const RGB: &[u8] = include_bytes!("../tests/fixtures/encoder-baseline-rgb.jpg");
    fn segment(code: u8, data: &[u8]) -> Vec<u8> {
        let mut v = vec![255, code];
        v.extend(((data.len() + 2) as u16).to_be_bytes());
        v.extend(data);
        v
    }
    fn offset(bytes: &[u8], marker: u8) -> usize {
        bytes.windows(2).position(|w| w == [255, marker]).unwrap()
    }
    fn scan_start(bytes: &[u8]) -> usize {
        let i = offset(bytes, 0xda);
        i + 2 + usize::from(u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]))
    }
    #[test]
    fn encoder_examples_and_opaque_metadata_preserve_undecoded_contract() {
        for (bytes, w, h, n) in [(GRAY, 8, 8, 1), (RGB, 16, 8, 3)] {
            let e = check(bytes).unwrap();
            assert_eq!((e.width, e.height, e.components), (w, h, n));
            assert!(!e.entropy_data_validated);
            assert!(!e.image_decoded);
            assert!(!e.sanitized);
        }
        let mut bytes = GRAY.to_vec();
        bytes.splice(
            2..2,
            segment(0xe1, b"Exif\0\0opaque GPS and thumbnail https://invalid/"),
        );
        assert!(check(&bytes).is_ok());
        let start = scan_start(GRAY);
        let mut junk = GRAY[..start].to_vec();
        junk.extend([0, 1, 2, 3, 255, 0, 4, 255, 255, 0xd9]);
        assert!(!check(&junk).unwrap().entropy_data_validated);
    }
    #[test]
    fn truncation_lengths_tables_frames_and_entropy_boundaries_fail() {
        for i in 0..GRAY.len() {
            assert!(check(&GRAY[..i]).is_err(), "{i}");
        }
        let mut tail = GRAY.to_vec();
        tail.push(0);
        assert!(check(&tail).is_err());
        for marker in [0xc2, 0xc1, 0xc3, 0xc9] {
            let mut b = GRAY.to_vec();
            let i = offset(&b, 0xc0);
            b[i + 1] = marker;
            assert!(check(&b).is_err());
        }
        let start = scan_start(GRAY);
        for entropy in [
            vec![255],
            vec![255, 0xd0, 255, 0xd9],
            vec![255, 0xda, 0, 2, 255, 0xd9],
            vec![255, 255, 0, 255, 0xd9],
            vec![255, 0xd9],
        ] {
            let mut b = GRAY[..start].to_vec();
            b.extend(entropy);
            assert!(check(&b).is_err());
        }
        for length in [0u16, 1, u16::MAX] {
            let mut b = GRAY.to_vec();
            let i = offset(&b, 0xdb);
            b[i + 2..i + 4].copy_from_slice(&length.to_be_bytes());
            assert!(check(&b).is_err());
        }
        for (marker, field, value) in [
            (0xdb, 4, 0x10),
            (0xdb, 5, 0),
            (0xc4, 4, 0x02),
            (0xc4, 5, 3),
            (0xc0, 4, 12),
            (0xc0, 9, 4),
            (0xc0, 11, 0),
            (0xda, 5, 99),
            (0xda, 6, 0x11),
        ] {
            let mut b = GRAY.to_vec();
            let i = offset(&b, marker);
            b[i + field] = value;
            assert!(check(&b).is_err(), "{marker:x}/{field}");
        }
        let mut b = GRAY.to_vec();
        b.splice(2..2, segment(0xdd, &[0, 0]));
        assert!(check(&b).is_err());
    }
    #[test]
    fn dimensions_metadata_and_marker_limits_are_global() {
        for (width, height, ok) in [
            (4096u16, 4096u16, true),
            (4097, 4096, false),
            (u16::MAX, u16::MAX, false),
            (0, 1, false),
        ] {
            let mut b = GRAY.to_vec();
            let i = offset(&b, 0xc0);
            b[i + 5..i + 7].copy_from_slice(&height.to_be_bytes());
            b[i + 7..i + 9].copy_from_slice(&width.to_be_bytes());
            assert_eq!(check(&b).is_ok(), ok);
        }
        let base = check(GRAY).unwrap();
        let remaining = MAX_METADATA_BYTES - base.metadata_bytes;
        let mut extra = Vec::new();
        let mut left = remaining;
        while left > 0 {
            let n = left.min(60_000);
            extra.extend(segment(0xfe, &vec![0; n]));
            left -= n;
        }
        let mut b = GRAY.to_vec();
        b.splice(2..2, extra);
        assert_eq!(check(&b).unwrap().metadata_bytes, MAX_METADATA_BYTES);
        b.splice(2..2, segment(0xfe, &[0]));
        assert_eq!(check(&b).unwrap_err().exit_code, 4);
        let mut b = GRAY.to_vec();
        b.splice(2..2, segment(0xfe, &[]).repeat(MAX_MARKERS - base.markers));
        assert_eq!(check(&b).unwrap().markers, MAX_MARKERS);
        b.splice(2..2, segment(0xfe, &[]));
        assert_eq!(check(&b).unwrap_err().exit_code, 4);
    }
    #[test]
    fn huffman_declarations_reject_oversubscription_reserved_codes_and_bad_symbols() {
        let mut valid = vec![0, 1];
        valid.extend([0; 15]);
        valid.push(0);
        assert!(huffman(&valid, &mut [[false; 2]; 2]).is_ok());
        let mut full = valid.clone();
        full[1] = 2;
        full.push(1);
        assert!(huffman(&full, &mut [[false; 2]; 2]).is_err());
        let mut invalid_dc = valid.clone();
        *invalid_dc.last_mut().unwrap() = 12;
        assert!(huffman(&invalid_dc, &mut [[false; 2]; 2]).is_err());
        for symbol in [0x10, 0x1b, 0xff] {
            let mut ac = valid.clone();
            ac[0] = 0x10;
            *ac.last_mut().unwrap() = symbol;
            assert!(huffman(&ac, &mut [[false; 2]; 2]).is_err());
        }
        let mut repeated = valid.clone();
        repeated.extend(&valid);
        assert!(huffman(&repeated, &mut [[false; 2]; 2]).is_err());
    }
}
