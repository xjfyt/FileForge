//! Single original PNG or baseline JPEG part export. Structure evidence, never pixel decoding or sanitization.
use crate::{pptx, xlsx, Diagnostic, Error, Policy, Report};
use serde::Serialize;
use std::{collections::BTreeSet, io::Read, path::Path, time::Instant};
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
#[derive(Debug, Serialize)]
pub struct Reference {
    pub picture_index: usize,
    pub slide_index: usize,
}
#[derive(Debug, Serialize)]
pub struct ImageMetadata {
    pub format: &'static str,
    pub picture_index: usize,
    pub source_part: String,
    pub references: Vec<Reference>,
    pub bytes: usize,
    pub sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub png: Option<PngEvidence>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jpeg: Option<crate::jpeg_structure::JpegEvidence>,
}
pub struct ImageExtraction {
    pub report: Report,
    pub metadata: Option<ImageMetadata>,
    pub bytes: Option<Vec<u8>>,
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
fn check_png(bytes: &[u8]) -> Result<PngEvidence, Error> {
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
pub fn extract(policy: &Policy, path: &Path, picture_index: usize) -> ImageExtraction {
    let start = Instant::now();
    let mut report = Report::new(path);
    report.engine = "fileforge-pptx-png-export";
    report.fidelity = "original_embedded_bytes_structure_only";
    let mut jpeg_selected = false;
    let result = (|| {
        if picture_index == 0 {
            return Err(invalid());
        }
        let file = policy.open(path)?;
        let size = file.metadata().map_err(Error::io)?.len();
        report.input.size_bytes = Some(size);
        let limit = policy.max_bytes.min(pptx::MAX_INPUT_BYTES);
        if size > limit {
            return Err(budget());
        }
        let mut input = Vec::new();
        file.take(limit + 1)
            .read_to_end(&mut input)
            .map_err(Error::io)?;
        report.input.bytes_probed = input.len();
        if input.len() as u64 > limit {
            return Err(budget());
        }
        let mut parts = xlsx::decode_parts(&input).map_err(pptx::mapped)?;
        let presentation = pptx::parse_parts(&parts)?;
        let mut chosen = None;
        for slide in &presentation.slides {
            for block in &slide.blocks {
                if let pptx::Block::Picture { reference } = block {
                    if reference.index == picture_index {
                        chosen = Some(reference);
                    }
                }
            }
        }
        let chosen = chosen.ok_or_else(|| Error {
            code: "invalid_picture_selection",
            message: "Picture index is outside the admitted presentation".into(),
            exit_code: 2,
        })?;
        let part = chosen.part.clone();
        let bytes = parts.remove(&part).ok_or_else(invalid)?;
        let (format, png, jpeg) = match chosen.declared_content_type.as_str() {
            "image/png" => ("png", Some(check_png(&bytes)?), None),
            "image/jpeg" => {
                jpeg_selected = true;
                report.engine = "fileforge-pptx-jpeg-export";
                ("jpeg", None, Some(crate::jpeg_structure::check(&bytes)?))
            }
            _ => return Err(unsupported()),
        };
        let mut references = Vec::new();
        for slide in &presentation.slides {
            for block in &slide.blocks {
                if let pptx::Block::Picture { reference } = block {
                    if reference.part == part {
                        references.push(Reference {
                            picture_index: reference.index,
                            slide_index: slide.index,
                        });
                    }
                }
            }
        }
        let metadata = ImageMetadata {
            format,
            picture_index,
            source_part: part,
            references,
            bytes: bytes.len(),
            sha256: crate::sha256_bytes(&bytes),
            png,
            jpeg,
        };
        Ok((metadata, bytes))
    })();
    if jpeg_selected {
        report.warnings.push(Diagnostic {code:"jpeg_marker_structure_only".into(),message:"Original complete JPEG bytes are preserved, including opaque APP/COM metadata that may contain EXIF/GPS/device information, comments or embedded thumbnails. No EXIF offsets, URLs, profiles or orientation are interpreted. PPTX cropping, masking, occlusion, hidden-slide visibility and effects are not applied; otherwise invisible pixels may be exposed. Only a bounded baseline marker/table subset is checked, not full JPEG validity. Entropy/Huffman data, MCU counts, coefficients and padding bits are not decoded or validated; malformed entropy can pass. No image decoding, sanitization, preview, rendering, OCR or external access occurs; downstream decoding remains risky. Entire PPTX admission and ZIP budgets precede selection; other image payloads are not validated.".into()});
    } else {
        report.warnings.push(Diagnostic {code:"png_structure_only".into(),message:"Original complete embedded PNG bytes, including admitted metadata, are preserved and may contain private information. Cropping, masking, hidden-slide visibility, occlusion and effects are not applied; pixels not visible on the slide may be exposed. Only the documented structural subset and CRCs were checked. Pixel/IDAT compressed data was not decoded or validated; this is not a safety scan or sanitization, and downstream decoders may reject or be exposed to malicious data. No image rendering, preview, OCR or external access was performed. The entire PPTX was parsed and budgeted before selection; other image payloads were not structurally checked.".into()});
    }
    let (metadata, bytes) = match result {
        Ok((m, b)) => {
            report.input.detected_format = Some(crate::Format::OoxmlPresentation);
            report.input.evidence = Some("bounded_transitional_pptx_subset_parse");
            (Some(m), Some(b))
        }
        Err(e) => {
            report.status = "failed";
            report.exit_code = e.exit_code;
            report.diagnostics.push(Diagnostic {
                code: e.code.into(),
                message: e.message,
            });
            (None, None)
        }
    };
    report.duration_ms = start.elapsed().as_millis();
    ImageExtraction {
        report,
        metadata,
        bytes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = (data.len() as u32).to_be_bytes().to_vec();
        out.extend(kind);
        out.extend(data);
        out.extend(crc32fast::hash(&out[4..]).to_be_bytes());
        out
    }
    fn png(width: u32, height: u32, extras: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut hdr = width.to_be_bytes().to_vec();
        hdr.extend(height.to_be_bytes());
        hdr.extend([8, 6, 0, 0, 0]);
        out.extend(chunk(b"IHDR", &hdr));
        for (k, d) in extras {
            out.extend(chunk(k, d));
        }
        // Deliberately not a zlib stream: the contract must never imply decoded validity.
        out.extend(chunk(b"IDAT", b"not decoded"));
        out.extend(chunk(b"IEND", b""));
        out
    }
    #[test]
    fn structure_evidence_never_claims_pixel_validity_and_preserves_metadata() {
        let bytes = png(2, 1, &[(b"tEXt", b"Author\0private person")]);
        let e = check_png(&bytes).unwrap();
        assert_eq!((e.width, e.height), (2, 1));
        assert!(e.structure_checked);
        assert!(!e.pixel_data_validated);
        assert!(!e.image_decoded);
        assert!(!e.sanitized);
        assert!(check_png(&png(4096, 4096, &[])).is_ok());
        assert_eq!(check_png(&png(4097, 4096, &[])).unwrap_err().exit_code, 4);
        assert!(check_png(&png(u32::MAX, u32::MAX, &[])).is_err());
        assert!(check_png(&png(0, 1, &[])).is_err());
    }
    #[test]
    fn corruption_order_tail_animation_and_unknown_chunks_fail() {
        let original = png(1, 1, &[]);
        for n in 0..original.len() {
            assert!(check_png(&original[..n]).is_err(), "truncation {n}");
        }
        let mut corrupt = original.clone();
        corrupt[29] ^= 1;
        assert!(check_png(&corrupt).is_err());
        let mut tail = original.clone();
        tail.push(0);
        assert!(check_png(&tail).is_err());
        for kind in [b"acTL", b"fcTL", b"fdAT", b"iCCP", b"ABCD"] {
            assert!(check_png(&png(1, 1, &[(kind, b"x")])).is_err());
        }
        for extra in [
            chunk(b"IHDR", &[0; 13]),
            chunk(b"IEND", b""),
            chunk(b"IDAT", b"x")
                .into_iter()
                .chain(chunk(b"tEXt", b"K\0x"))
                .collect(),
        ] {
            let mut bytes = original[..33].to_vec();
            bytes.extend(extra);
            bytes.extend_from_slice(&original[33..]);
            assert!(check_png(&bytes).is_err());
        }
        let mut huge = original.clone();
        huge[33..37].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(check_png(&huge).is_err());
    }
    #[test]
    fn palettes_transparency_methods_and_chunk_budgets_are_strict() {
        let mut bytes = png(1, 1, &[]);
        let mut header = bytes[16..29].to_vec();
        header[9] = 3;
        header[8] = 1;
        bytes.splice(8..33, chunk(b"IHDR", &header));
        assert!(check_png(&bytes).is_err());
        bytes.splice(33..33, chunk(b"PLTE", &[0, 0, 0, 255, 255, 255]));
        assert!(check_png(&bytes).is_ok());
        bytes.splice(51..51, chunk(b"tRNS", &[0, 255]));
        assert!(check_png(&bytes).is_ok());
        let mut interlace = png(1, 1, &[]);
        header = interlace[16..29].to_vec();
        header[12] = 1;
        interlace.splice(8..33, chunk(b"IHDR", &header));
        assert!(check_png(&interlace).is_err());
        assert!(check_png(&png(1, 1, &[(b"tRNS", &[0, 0])])).is_err());
        let mut many = png(1, 1, &[]);
        let extra = chunk(b"tEXt", b"K\0").repeat(MAX_CHUNKS);
        many.splice(33..33, extra);
        assert_eq!(check_png(&many).unwrap_err().exit_code, 4);
        let mut text = vec![b'x'; MAX_METADATA_BYTES];
        text[0] = b'K';
        text[1] = 0;
        assert_eq!(
            check_png(&png(1, 1, &[(b"tEXt", &text)]))
                .unwrap_err()
                .exit_code,
            4
        );
    }
    fn archive(parts: &std::collections::BTreeMap<String, Vec<u8>>, compressed: bool) -> Vec<u8> {
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in parts {
            z.start_file(
                name,
                zip::write::SimpleFileOptions::default().compression_method(if compressed {
                    zip::CompressionMethod::Deflated
                } else {
                    zip::CompressionMethod::Stored
                }),
            )
            .unwrap();
            z.write_all(bytes).unwrap();
        }
        z.finish().unwrap().into_inner()
    }
    #[test]
    fn same_part_references_export_once_and_whole_package_is_admitted() {
        let dir = tempfile::tempdir().unwrap();
        let policy = Policy::new(dir.path(), 64 * 1024 * 1024).unwrap();
        let path = Path::new("deck");
        let mut parts =
            xlsx::decode_parts(include_bytes!("../tests/fixtures/picture-reference.pptx")).unwrap();
        let slide = String::from_utf8(parts["ppt/slides/slide1.xml"].clone()).unwrap();
        let start = slide.find("<p:pic>").unwrap();
        let end = slide.find("</p:pic>").unwrap() + 8;
        let duplicate = slide[start..end].replace("id=\"4\"", "id=\"5\"");
        parts.insert(
            "ppt/slides/slide1.xml".into(),
            slide
                .replace("</p:spTree>", &format!("{duplicate}</p:spTree>"))
                .into_bytes(),
        );
        std::fs::write(dir.path().join(path), archive(&parts, false)).unwrap();
        let a = extract(&policy, path, 1);
        let b = extract(&policy, path, 2);
        assert_eq!(a.report.exit_code, 0, "{:?}", a.report.diagnostics);
        assert_eq!(b.report.exit_code, 0);
        assert_eq!(a.bytes, b.bytes);
        assert_eq!(a.metadata.unwrap().references.len(), 2);
        assert_eq!(extract(&policy, path, 3).report.exit_code, 2);
        let baseline = parts.clone();
        parts.insert("ppt/unused.bin".into(), vec![0; MAX_IMAGE_BYTES + 1]);
        std::fs::write(dir.path().join(path), archive(&parts, true)).unwrap();
        let failed = extract(&policy, path, 1);
        assert_eq!(failed.report.exit_code, 4);
        assert!(failed.bytes.is_none());
        parts = baseline.clone();
        parts.insert("../escape".into(), vec![0]);
        std::fs::write(dir.path().join(path), archive(&parts, false)).unwrap();
        assert!(extract(&policy, path, 1).bytes.is_none());
        parts = baseline;
        let slide = String::from_utf8(parts["ppt/slides/slide1.xml"].clone()).unwrap();
        parts.insert(
            "ppt/slides/slide1.xml".into(),
            slide
                .replace("</p:spTree>", "<p:unknown/></p:spTree>")
                .into_bytes(),
        );
        std::fs::write(dir.path().join(path), archive(&parts, false)).unwrap();
        assert!(extract(&policy, path, 1).bytes.is_none());
    }
}
