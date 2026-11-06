//! Optional bounded JPEG candidate, not general camera JPEG support.
//! Metadata/colour semantics that cannot be retained are rejected, never stripped.
use crate::{image_processing as png, Error, Policy};
use image::{codecs::png::PngEncoder, ColorType, ImageEncoder};
use serde::Serialize;
use std::path::Path;
use zune_core::{colorspace::ColorSpace, options::DecoderOptions};

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Png,
    Jpeg,
}
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Sampling {
    S444,
    S420,
}
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Options {
    pub source: Format,
    pub target: Format,
    /// JPEG-only, 1..=100. Quality 100 is still lossy.
    pub quality: Option<u8>,
    pub sampling: Option<Sampling>,
    /// Required for RGBA -> JPEG, including fully opaque RGBA input.
    /// Integer compositing in stored sample space, not linear-light blending.
    pub background: Option<[u8; 3]>,
}
#[derive(Debug, Serialize)]
pub struct Info {
    pub format: &'static str,
    pub width: u32,
    pub height: u32,
    pub channels: usize,
    pub bit_depth: u8,
    pub input_bytes: usize,
    pub image_decoded: bool,
    pub jfif_density: [u16; 3],
    pub exif_orientation: &'static str,
    pub icc_profile: &'static str,
    pub sanitized: bool,
}
#[derive(Debug, Serialize)]
pub struct Metadata {
    pub options: Options,
    pub width: u32,
    pub height: u32,
    pub input_bytes: usize,
    pub output_bytes: usize,
    pub bytes_saved: i64,
    pub output_sha256: String,
    pub lossy: bool,
    pub alpha_composited: bool,
    pub output_decoded: bool,
    pub sanitized: bool,
    pub warning: &'static str,
}
pub struct Processed {
    pub metadata: Metadata,
    pub bytes: Vec<u8>,
}
fn unsupported(message: &str) -> Error {
    Error {
        code: "unsupported_jpeg_processing",
        message: message.into(),
        exit_code: 3,
    }
}
fn invalid(message: &str) -> Error {
    Error {
        code: "invalid_image_options",
        message: message.into(),
        exit_code: 2,
    }
}
fn codec() -> Error {
    Error {
        code: "jpeg_codec_failed",
        message: "JPEG codec failed; no result produced".into(),
        exit_code: 2,
    }
}
// The existing structural validator fully walks segments and the single entropy scan.
// This second walk admits exactly one plain JFIF APP0 and known component identifiers.
fn admit(input: &[u8]) -> Result<(u32, u32, [u8; 14]), Error> {
    let evidence = crate::jpeg_structure::check(input)?;
    let (w, h) = (u32::from(evidence.width), u32::from(evidence.height));
    png::dimensions(w, h)?;
    let mut jfif = None;
    let mut pos = 2;
    loop {
        while input[pos] == 0xff {
            pos += 1;
        }
        let marker = input[pos];
        pos += 1;
        let len = u16::from_be_bytes([input[pos], input[pos + 1]]) as usize;
        let data = &input[pos + 2..pos + len];
        pos += len;
        match marker {
            0xe0 if jfif.is_none() && data.len() == 14 && &data[..5] == b"JFIF\0"
                && data[5] == 1 && data[6] <= 2 && data[7] <= 2
                && data[8..10] != [0,0] && data[10..12] != [0,0]
                && data[12..14] == [0,0] => {
                    jfif = Some(data.try_into().map_err(|_| codec())?);
                }
            0xe0..=0xef | 0xfe => return Err(unsupported("EXIF (including orientation), ICC, Adobe, comments, thumbnails, duplicate or unknown metadata are not supported; nothing was stripped")),
            0xc0 => {
                let ids: Vec<_> = data[6..].as_chunks::<3>().0.iter().map(|c|c[0]).collect();
                if ids != [0] && ids != [1] && ids != [0,1,2] && ids != [1,2,3] {
                    return Err(unsupported("Only JFIF grayscale or YCbCr component identifiers are supported"));
                }
            }
            0xda => break,
            _ => {}
        }
    }
    Ok((w,h,jfif.ok_or_else(||unsupported("JPEG requires explicit JFIF color interpretation; untagged or other color spaces are unsupported"))?))
}
fn decode(input: &[u8], w: u32, h: u32) -> Result<png::Pixels, Error> {
    let options = DecoderOptions::default()
        .set_strict_mode(true)
        .set_max_width(png::MAX_SIDE as usize)
        .set_max_height(png::MAX_SIDE as usize)
        .jpeg_set_max_scans(1)
        .jpeg_set_out_colorspace(ColorSpace::RGB);
    let mut decoder =
        zune_jpeg::JpegDecoder::new_with_options(std::io::Cursor::new(input), options);
    decoder.decode_headers().map_err(|_| codec())?;
    let info = decoder.info().ok_or_else(codec)?;
    if (u32::from(info.width), u32::from(info.height)) != (w, h) {
        return Err(codec());
    }
    if !matches!(
        decoder.input_colorspace(),
        Some(ColorSpace::YCbCr | ColorSpace::Luma)
    ) {
        return Err(unsupported(
            "Only JFIF grayscale/YCbCr decoding is supported",
        ));
    }
    let size = w as usize * h as usize * 3;
    if decoder.output_buffer_size() != Some(size) {
        return Err(codec());
    }
    let mut bytes = png::allocate(size)?;
    decoder.decode_into(&mut bytes).map_err(|_| codec())?;
    Ok(png::Pixels {
        width: w,
        height: h,
        channels: 3,
        color: ColorType::Rgb8,
        bytes,
    })
}
pub fn info_jpeg(policy: &Policy, path: &Path) -> Result<Info, Error> {
    let input = png::read_png(policy, path)?;
    let (w, h, jfif) = admit(&input)?;
    decode(&input, w, h)?;
    Ok(Info {
        format: "jpeg",
        width: w,
        height: h,
        channels: 3,
        bit_depth: 8,
        input_bytes: input.len(),
        image_decoded: true,
        jfif_density: [
            u16::from(jfif[7]),
            u16::from_be_bytes([jfif[8], jfif[9]]),
            u16::from_be_bytes([jfif[10], jfif[11]]),
        ],
        exif_orientation: "absent; tagged inputs rejected",
        icc_profile: "absent; tagged inputs rejected",
        sanitized: false,
    })
}
pub fn transcode(policy: &Policy, path: &Path, options: Options) -> Result<Processed, Error> {
    process_bytes(&png::read_png(policy, path)?, options)
}
fn process_bytes(input: &[u8], options: Options) -> Result<Processed, Error> {
    match options.target {
        Format::Jpeg
            if options.quality.is_none_or(|q| q == 0 || q > 100) || options.sampling.is_none() =>
        {
            return Err(invalid(
                "JPEG requires quality 1..100 and explicit chroma sampling",
            ))
        }
        Format::Png
            if options.quality.is_some()
                || options.sampling.is_some()
                || options.background.is_some() =>
        {
            return Err(invalid(
                "JPEG quality, sampling and background options cannot be used for PNG output",
            ))
        }
        _ => {}
    }
    let (mut pixels, jfif) = match options.source {
        Format::Png => {
            let d = png::admit(input)?;
            (png::decode(input, d)?, None)
        }
        Format::Jpeg => {
            let (w, h, j) = admit(input)?;
            (decode(input, w, h)?, Some(j))
        }
    };
    // PNG subset cannot represent physical density/aspect metadata. Do not silently discard it.
    if options.target == Format::Png && jfif.is_some_and(|j| j[7] != 0 || j[8..10] != j[10..12]) {
        return Err(unsupported(
            "JPEG physical density or non-square pixel aspect cannot be retained by the PNG subset",
        ));
    }
    let alpha_composited = pixels.channels == 4 && options.target == Format::Jpeg;
    if alpha_composited {
        let bg = options.background.ok_or_else(|| {
            invalid("RGBA to JPEG requires an explicit RGB background, even for opaque alpha")
        })?;
        let mut rgb = png::allocate(pixels.width as usize * pixels.height as usize * 3)?;
        for (src, dst) in pixels
            .bytes
            .as_chunks::<4>()
            .0
            .iter()
            .zip(rgb.as_chunks_mut::<3>().0.iter_mut())
        {
            let a = u32::from(src[3]);
            for c in 0..3 {
                dst[c] = ((u32::from(src[c]) * a + u32::from(bg[c]) * (255 - a) + 127) / 255) as u8;
            }
        }
        pixels.bytes = rgb;
        pixels.channels = 3;
        pixels.color = ColorType::Rgb8;
    } else if options.background.is_some() {
        return Err(invalid("Background is only accepted for RGBA to JPEG"));
    }
    let mut out = png::BoundedWriter {
        bytes: Vec::new(),
        limit: png::MAX_OUTPUT_BYTES,
        exceeded: false,
    };
    match options.target {
        Format::Jpeg => {
            let mut encoder = jpeg_encoder::Encoder::new(&mut out, options.quality.unwrap());
            // Optimized tables in this backend imply multi-scan output, outside this subset.
            encoder.set_optimized_huffman_tables(false);
            encoder.set_sampling_factor(match options.sampling.unwrap() {
                Sampling::S444 => jpeg_encoder::SamplingFactor::R_4_4_4,
                Sampling::S420 => jpeg_encoder::SamplingFactor::R_4_2_0,
            });
            let encoded = encoder.encode(
                &pixels.bytes,
                pixels.width as u16,
                pixels.height as u16,
                jpeg_encoder::ColorType::Rgb,
            );
            if out.exceeded {
                return Err(Error::security("Image output budget exceeded"));
            }
            encoded.map_err(|_| codec())?;
            if let Some(j) = jfif {
                // Encoder emits fixed APP0 immediately after SOI. Verify before copying density/version.
                if out.bytes.get(2..6) != Some(&[0xff, 0xe0, 0, 16]) {
                    return Err(codec());
                }
                out.bytes[6..20].copy_from_slice(&j);
            }
            let (w, h, _) = admit(&out.bytes)?;
            if (w, h) != (pixels.width, pixels.height) {
                return Err(codec());
            }
            decode(&out.bytes, w, h)?; // decodability, NOT pixel equality or perceptual quality
        }
        Format::Png => {
            let encoded = PngEncoder::new(&mut out).write_image(
                &pixels.bytes,
                pixels.width,
                pixels.height,
                pixels.color.into(),
            );
            if out.exceeded {
                return Err(Error::security("Image output budget exceeded"));
            }
            encoded.map_err(|_| codec())?;
            let d = png::admit(&out.bytes)?;
            if png::decode(&out.bytes, d)?.bytes != pixels.bytes {
                return Err(codec());
            }
        }
    }
    Ok(Processed {metadata:Metadata {options,width:pixels.width,height:pixels.height,input_bytes:input.len(),output_bytes:out.bytes.len(),bytes_saved:input.len() as i64-out.bytes.len() as i64,output_sha256:crate::sha256_bytes(&out.bytes),lossy:options.target==Format::Jpeg,alpha_composited,output_decoded:true,sanitized:false,
        warning:"Baseline JFIF subset only. EXIF/ICC/unknown metadata rejected, no color management. JPEG encoding and RGB/YCbCr conversion are lossy at every quality, may increase size; no perceptual quality guarantee. Alpha compositing uses stored sample space. No sanitization, hard memory bound or timeout."},bytes:out.bytes})
}
pub fn processing_report(path: &Path, result: &Result<Processed, Error>) -> crate::Report {
    let mut r = crate::Report::new(path);
    r.engine = "fileforge-image-transcode";
    r.fidelity = "decoded_samples_not_color_managed";
    match result {
        Ok(p) => {
            r.input.detected_format = Some(match p.metadata.options.source {
                Format::Png => crate::Format::Png,
                Format::Jpeg => crate::Format::Jpeg,
            });
            r.input.size_bytes = Some(p.metadata.input_bytes as u64);
            r.input.bytes_probed = p.metadata.input_bytes;
            r.requested_target = Some(
                match p.metadata.options.target {
                    Format::Png => "png",
                    Format::Jpeg => "jpeg",
                }
                .into(),
            );
            r.warnings.push(crate::Diagnostic {
                code: "image_transcode_limits".into(),
                message: p.metadata.warning.into(),
            });
            if p.metadata.lossy {
                r.losses.push(crate::Diagnostic {
                    code: "lossy_jpeg_encoding".into(),
                    message:
                        "JPEG quantization and color conversion change samples even at quality 100"
                            .into(),
                });
            }
            if p.metadata.alpha_composited {
                r.losses.push(crate::Diagnostic {
                    code: "alpha_composited".into(),
                    message: "Alpha and hidden RGB replaced using the explicit background".into(),
                });
            }
        }
        Err(e) => {
            r.status = "failed";
            r.exit_code = e.exit_code;
            r.diagnostics.push(crate::Diagnostic {
                code: e.code.into(),
                message: e.message.clone(),
            });
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    fn options(source: Format, target: Format, q: u8) -> Options {
        Options {
            source,
            target,
            quality: (target == Format::Jpeg).then_some(q),
            sampling: (target == Format::Jpeg).then_some(Sampling::S444),
            background: None,
        }
    }
    fn sample_png() -> Vec<u8> {
        let mut pixels = Vec::new();
        for y in 0..64u8 {
            for x in 0..96u8 {
                pixels.extend_from_slice(&[x * 2, y * 3, x ^ y]);
            }
        }
        let mut bytes = Vec::new();
        PngEncoder::new(&mut bytes)
            .write_image(&pixels, 96, 64, ColorType::Rgb8.into())
            .unwrap();
        bytes
    }
    #[test]
    fn ordinary_quality_sampling_and_png_roundtrip() {
        let png = sample_png();
        let low = process_bytes(&png, options(Format::Png, Format::Jpeg, 35)).unwrap();
        let high = process_bytes(&png, options(Format::Png, Format::Jpeg, 95)).unwrap();
        assert!(low.bytes.len() < high.bytes.len());
        assert!(high.metadata.lossy);
        let (w, h, _) = admit(&high.bytes).unwrap();
        assert_eq!((w, h), (96, 64));
        let decoded = decode(&high.bytes, w, h).unwrap();
        let restored = process_bytes(&high.bytes, options(Format::Jpeg, Format::Png, 0)).unwrap();
        assert_eq!(
            png::decode(&restored.bytes, (w, h)).unwrap().bytes,
            decoded.bytes
        );
        assert!(!restored.metadata.lossy);
        let mut opts = options(Format::Jpeg, Format::Jpeg, 75);
        opts.sampling = Some(Sampling::S420);
        let recompressed = process_bytes(&high.bytes, opts).unwrap();
        assert!(recompressed.metadata.output_decoded);
        assert_eq!(
            recompressed.metadata.output_sha256,
            crate::sha256_bytes(&recompressed.bytes)
        );
    }
    #[test]
    fn explicit_alpha_background() {
        let mut bytes = Vec::new();
        PngEncoder::new(&mut bytes)
            .write_image(&[255, 0, 0, 0, 0, 0, 255, 0], 2, 1, ColorType::Rgba8.into())
            .unwrap();
        let mut opts = options(Format::Png, Format::Jpeg, 100);
        assert!(process_bytes(&bytes, opts).is_err());
        opts.background = Some([255, 255, 255]);
        let p = process_bytes(&bytes, opts).unwrap();
        assert!(p.metadata.alpha_composited);
        assert!(decode(&p.bytes, 2, 1)
            .unwrap()
            .bytes
            .iter()
            .all(|v| *v >= 254));
        assert!(process_bytes(&sample_png(), opts).is_err());
    }
    #[test]
    fn metadata_is_not_silently_lost_and_density_is_preserved() {
        let mut bytes = process_bytes(&sample_png(), options(Format::Png, Format::Jpeg, 85))
            .unwrap()
            .bytes;
        // Ordinary JFIF 300dpi; retain exact version and density on JPEG output.
        bytes[13] = 1;
        bytes[14..16].copy_from_slice(&300u16.to_be_bytes());
        bytes[16..18].copy_from_slice(&300u16.to_be_bytes());
        let p = process_bytes(&bytes, options(Format::Jpeg, Format::Jpeg, 80)).unwrap();
        assert_eq!(&p.bytes[6..20], &bytes[6..20]);
        assert!(process_bytes(&bytes, options(Format::Jpeg, Format::Png, 0)).is_err());
        // Benign metadata segments, not malformed corpus or exploit fixtures.
        for (marker, data) in [
            (0xe1, b"Exif\0\0ordinary metadata".as_slice()),
            (0xe2, b"ICC_PROFILE\0ordinary profile"),
            (0xfe, b"ordinary comment"),
        ] {
            let mut tagged = bytes[..2].to_vec();
            tagged.extend_from_slice(&[0xff, marker]);
            tagged.extend_from_slice(&((data.len() + 2) as u16).to_be_bytes());
            tagged.extend_from_slice(data);
            tagged.extend_from_slice(&bytes[2..]);
            assert_eq!(
                process_bytes(&tagged, options(Format::Jpeg, Format::Jpeg, 80))
                    .err()
                    .unwrap()
                    .code,
                "unsupported_jpeg_processing"
            );
        }
    }
    #[test]
    fn options_policy_and_no_publication() {
        let source = sample_png();
        for q in [0, 101, 255] {
            assert!(process_bytes(&source, options(Format::Png, Format::Jpeg, q)).is_err());
        }
        let mut opts = options(Format::Png, Format::Png, 0);
        opts.quality = Some(80);
        assert!(process_bytes(&source, opts).is_err());
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("sample.png");
        std::fs::write(&path, &source).unwrap();
        let p = Policy::new(root.path(), 1).unwrap();
        assert!(transcode(
            &p,
            Path::new("sample.png"),
            options(Format::Png, Format::Jpeg, 80)
        )
        .is_err());
        let p = Policy::new(root.path(), source.len() as u64).unwrap();
        assert!(transcode(
            &p,
            Path::new("sample.png"),
            options(Format::Png, Format::Jpeg, 80)
        )
        .is_ok());
        assert_eq!(std::fs::read(path).unwrap(), source);
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
    }
    #[test]
    fn grayscale_jfif_is_decoded_to_rgb() {
        let mut bytes = Vec::new();
        jpeg_encoder::Encoder::new(&mut bytes, 90)
            .encode(&[128; 16 * 16], 16, 16, jpeg_encoder::ColorType::Luma)
            .unwrap();
        let (w, h, _) = admit(&bytes).unwrap();
        let p = decode(&bytes, w, h).unwrap();
        assert_eq!(p.bytes.len(), 16 * 16 * 3);
        assert!(p
            .bytes
            .as_chunks::<3>()
            .0
            .iter()
            .all(|p| p[0] == p[1] && p[1] == p[2]));
    }
}
