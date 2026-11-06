//! Static metadata-free WebP decoding, pure Rust lossless and optional native output.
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
    if input.len() > crate::webp_budget::MAX_BYTES {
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
                crate::webp_budget::dimensions(d.0, d.1)?;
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
    crate::webp_budget::dimensions(d.0, d.1)?;
    if canvas.is_some_and(|c| c != d) {
        return Err(unsupported());
    }
    Ok((d, lossy))
}
pub(crate) fn source_dimensions(input: &[u8]) -> Result<(u32, u32), Error> {
    Ok(admit(input)?.0)
}
pub(crate) fn source_is_lossy(input: &[u8]) -> Result<bool, Error> {
    Ok(admit(input)?.1)
}
pub(crate) fn decode(input: &[u8]) -> Result<png::Pixels, Error> {
    let (d, _) = admit(input)?;
    let mut decoder = image_webp::WebPDecoder::new(Cursor::new(input)).map_err(decode_error)?;
    // Upstream notes some allocations ignore this limit; not a process-memory ceiling.
    decoder.set_memory_limit(crate::webp_budget::DECODER_MEMORY_HINT);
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
    Ok(Info {format:"webp",width:p.width,height:p.height,channels:p.channels,input_bytes:input.len(),source_lossy,image_decoded:true,sanitized:false,warning:"Static metadata-free WebP only. Animation/ICC/EXIF/XMP rejected. No color management, hard memory bound or timeout. WebP defaults to lossless; optional native modes require explicit selection. Output may increase size."})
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

/// Explicit opt-in to native libwebp. Never inferred from JPEG quality.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct EncodeOptions {
    pub lossy: bool,
    /// 0..100. In lossless mode this controls compression search, not fidelity.
    pub quality: u8,
    /// libwebp method 0..6. Higher effort can cost substantially more time/memory.
    pub effort: u8,
}
pub(crate) fn validate_options(o: EncodeOptions) -> Result<(), Error> {
    if o.quality > 100 || o.effort > 6 {
        return Err(Error {
            code: "invalid_image_options",
            message: "WebP quality must be 0..100 and effort 0..6".into(),
            exit_code: 2,
        });
    }
    if !cfg!(feature = "native-webp") {
        return Err(Error {
            code: "native_webp_unavailable",
            message: "Explicit native WebP encoding requires the native-webp build feature".into(),
            exit_code: 3,
        });
    }
    Ok(())
}
pub(crate) fn encode(p: &png::Pixels, options: Option<EncodeOptions>) -> Result<Vec<u8>, Error> {
    crate::webp_budget::encoding(p.width, p.height, options)?;
    let bytes = if let Some(o) = options {
        validate_options(o)?;
        #[cfg(feature = "native-webp")]
        {
            let encoder = if p.channels == 4 {
                webp::Encoder::from_rgba(&p.bytes, p.width, p.height)
            } else {
                webp::Encoder::from_rgb(&p.bytes, p.width, p.height)
            };
            let mut config = webp::WebPConfig::new().map_err(|_| codec())?;
            config.lossless = i32::from(!o.lossy);
            config.quality = f32::from(o.quality);
            config.method = i32::from(o.effort);
            config.exact = 1; // Preserve hidden RGB for lossless. Lossy cannot promise this.
            config.alpha_quality = 100;
            config.near_lossless = 100;
            let encoded = encoder.encode_advanced(&config).map_err(|_| codec())?;
            // Native encoder allocations are NOT bounded by BoundedWriter.
            if encoded.len() > crate::webp_budget::MAX_BYTES {
                return Err(Error::security("Image output budget exceeded"));
            }
            encoded.to_vec()
        }
        #[cfg(not(feature = "native-webp"))]
        {
            unreachable!("validate_options rejects unavailable native backend")
        }
    } else {
        let mut out = png::BoundedWriter {
            bytes: Vec::new(),
            limit: crate::webp_budget::MAX_BYTES,
            exceeded: false,
        };
        let result = image_webp::WebPEncoder::new(&mut out).encode(
            &p.bytes,
            p.width,
            p.height,
            if p.channels == 4 {
                image_webp::ColorType::Rgba8
            } else {
                image_webp::ColorType::Rgb8
            },
        );
        if out.exceeded {
            return Err(Error::security("Image output budget exceeded"));
        }
        result.map_err(|_| codec())?;
        out.bytes
    };
    let decoded = decode(&bytes)?;
    if (decoded.width, decoded.height) != (p.width, p.height) {
        return Err(codec());
    }
    // Compare semantic RGBA, allowing a native encoder to omit all-opaque alpha.
    for (src, dst) in p
        .bytes
        .chunks_exact(p.channels)
        .zip(decoded.bytes.chunks_exact(decoded.channels))
    {
        if src.get(3).copied().unwrap_or(255) != dst.get(3).copied().unwrap_or(255)
            || (!options.is_some_and(|o| o.lossy) && src[..3] != dst[..3])
        {
            return Err(codec());
        }
    }
    Ok(bytes)
}
