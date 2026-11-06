//! Static metadata-free WebP decoding and lossless output via image-webp.
//! Reject animation and metadata rather than silently discard their semantics.
use crate::{image_processing as png, Error, Policy};
use image::ColorType;
use serde::Serialize;
use std::{io::Cursor, path::Path};

pub(crate) fn codec() -> Error {
    Error {
        code: "webp_codec_failed",
        message: "WebP codec failed; no result produced".into(),
        exit_code: 2,
    }
}
fn decode_error(e: image_webp::DecodingError) -> Error {
    if matches!(
        e,
        image_webp::DecodingError::MemoryLimitExceeded | image_webp::DecodingError::ImageTooLarge
    ) {
        Error::security("WebP decoder resource budget exceeded")
    } else {
        codec()
    }
}
fn unsupported() -> Error {
    Error { code: "unsupported_webp_processing", message: "Only static metadata-free WebP is supported; animation, ICC, EXIF, XMP, unknown chunks or unsupported container semantics are rejected, not stripped".into(), exit_code: 3 }
}
fn u24(b: &[u8]) -> u32 {
    u32::from(b[0]) | u32::from(b[1]) << 8 | u32::from(b[2]) << 16
}
// Walk the complete container before handing data to a decoder. No metadata allocation.
fn admit(input: &[u8]) -> Result<((u32, u32), bool), Error> {
    if input.len() > png::MAX_OUTPUT_BYTES {
        return Err(Error::security("WebP input budget exceeded"));
    }
    if input.len() < 20 || &input[..4] != b"RIFF" || &input[8..12] != b"WEBP" {
        return Err(unsupported());
    }
    let size = u32::from_le_bytes(input[4..8].try_into().map_err(|_| unsupported())?) as u64;
    if size + 8 != input.len() as u64 {
        return Err(unsupported());
    }
    let mut pos = 12usize;
    let mut kinds = Vec::new();
    let mut canvas = None;
    let mut dimensions = None;
    let mut lossy = false;
    let mut alpha = false;
    while pos < input.len() {
        let header = input.get(pos..pos + 8).ok_or_else(unsupported)?;
        let n = u32::from_le_bytes(header[4..8].try_into().map_err(|_| unsupported())?) as usize;
        let end = pos
            .checked_add(8)
            .and_then(|v| v.checked_add(n))
            .ok_or_else(unsupported)?;
        let data = input.get(pos + 8..end).ok_or_else(unsupported)?;
        let kind = &header[..4];
        // At most VP8X, ALPH, VP8; fail early for unknown chunks and duplicates.
        if kinds.len() >= 3 || kinds.contains(&kind) {
            return Err(unsupported());
        }
        match kind {
            b"VP8X" if kinds.is_empty() && n == 10 => {
                if data[0] & !0x10 != 0 || data[1..4] != [0; 3] {
                    return Err(unsupported());
                }
                alpha = data[0] & 0x10 != 0;
                let d = (u24(&data[4..7]) + 1, u24(&data[7..10]) + 1);
                png::dimensions(d.0, d.1)?;
                canvas = Some(d);
            }
            b"ALPH" if canvas.is_some() && alpha && kinds.len() == 1 && n > 1 => {}
            b"VP8 " if n >= 10 => {
                if data[0] & 1 != 0 || data[3..6] != [0x9d, 0x01, 0x2a] {
                    return Err(unsupported());
                }
                let w = u16::from_le_bytes([data[6], data[7]]);
                let h = u16::from_le_bytes([data[8], data[9]]);
                if w & 0xc000 != 0 || h & 0xc000 != 0 {
                    return Err(unsupported());
                }
                dimensions = Some((u32::from(w), u32::from(h)));
                lossy = true;
            }
            b"VP8L" if n >= 5 && data[0] == 0x2f => {
                let bits = u32::from_le_bytes(data[1..5].try_into().map_err(|_| unsupported())?);
                if bits >> 29 != 0 {
                    return Err(unsupported());
                }
                dimensions = Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1));
            }
            _ => return Err(unsupported()),
        }
        kinds.push(kind);
        if n & 1 == 1 && input.get(end) != Some(&0) {
            return Err(unsupported());
        }
        pos = end.checked_add(n & 1).ok_or_else(unsupported)?;
    }
    let valid = matches!(
        kinds.as_slice(),
        [b"VP8 "]
            | [b"VP8L"]
            | [b"VP8X", b"VP8 "]
            | [b"VP8X", b"VP8L"]
            | [b"VP8X", b"ALPH", b"VP8 "]
    );
    if !valid || (lossy && canvas.is_some() && alpha != kinds.contains(&b"ALPH".as_slice())) {
        return Err(unsupported());
    }
    let d = dimensions.ok_or_else(unsupported)?;
    png::dimensions(d.0, d.1)?;
    if canvas.is_some_and(|c| c != d) {
        return Err(unsupported());
    }
    Ok((d, lossy))
}
pub(crate) fn source_is_lossy(input: &[u8]) -> Result<bool, Error> {
    Ok(admit(input)?.1)
}
pub(crate) fn decode(input: &[u8]) -> Result<png::Pixels, Error> {
    let (d, _) = admit(input)?;
    let mut decoder = image_webp::WebPDecoder::new(Cursor::new(input)).map_err(decode_error)?;
    // Upstream notes some allocations ignore this limit; not a process-memory ceiling.
    decoder.set_memory_limit(64 * 1024 * 1024);
    if decoder.is_animated() || decoder.dimensions() != d {
        return Err(unsupported());
    }
    let channels = if decoder.has_alpha() { 4 } else { 3 };
    let len = d.0 as usize * d.1 as usize * channels;
    if decoder.output_buffer_size() != Some(len) {
        return Err(codec());
    }
    let mut bytes = png::allocate(len)?;
    decoder.read_image(&mut bytes).map_err(decode_error)?;
    Ok(png::Pixels {
        width: d.0,
        height: d.1,
        channels,
        color: if channels == 4 {
            ColorType::Rgba8
        } else {
            ColorType::Rgb8
        },
        bytes,
    })
}
#[derive(Debug, Serialize)]
pub struct Info {
    pub format: &'static str,
    pub width: u32,
    pub height: u32,
    pub channels: usize,
    pub input_bytes: usize,
    pub source_lossy: bool,
    pub image_decoded: bool,
    pub sanitized: bool,
    pub warning: &'static str,
}
pub fn info_webp(policy: &Policy, path: &Path) -> Result<Info, Error> {
    let input = png::read_png(policy, path)?;
    let (_, source_lossy) = admit(&input)?;
    let p = decode(&input)?;
    Ok(Info {format:"webp",width:p.width,height:p.height,channels:p.channels,input_bytes:input.len(),source_lossy,image_decoded:true,sanitized:false,warning:"Static metadata-free WebP only. Animation/ICC/EXIF/XMP rejected. No color management, hard memory bound or timeout. WebP output encoding is lossless only and may increase size."})
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_alpha_and_hidden_rgb_roundtrip() {
        let pixels = [255, 1, 2, 0, 3, 4, 5, 127, 6, 7, 8, 255];
        let mut bytes = Vec::new();
        image_webp::WebPEncoder::new(&mut bytes)
            .encode(&pixels, 3, 1, image_webp::ColorType::Rgba8)
            .unwrap();
        let decoded = decode(&bytes).unwrap();
        assert_eq!(decoded.bytes, pixels);
        assert_eq!(decoded.channels, 4);
        assert!(!admit(&bytes).unwrap().1);
    }
    #[test]
    fn tagged_inputs_not_silently_stripped() {
        let mut bytes = Vec::new();
        let mut enc = image_webp::WebPEncoder::new(&mut bytes);
        enc.set_exif_metadata(b"ordinary metadata".to_vec());
        enc.encode(&[1, 2, 3], 1, 1, image_webp::ColorType::Rgb8)
            .unwrap();
        assert_eq!(
            decode(&bytes).err().unwrap().code,
            "unsupported_webp_processing"
        );
    }
}
