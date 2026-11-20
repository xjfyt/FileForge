//! Bounded baseline/progressive JPEG with EXIF orientation and explicit privacy stripping.
//! RGB matrix/TRC ICC is converted to sRGB; unsupported color paths are rejected.
#[path = "jpeg_color.rs"]
mod color;
use crate::{image_processing as png, Error, Policy};
#[path = "jpeg_progressive.rs"]
mod structure;
use image::{codecs::png::PngEncoder, ColorType, ImageEncoder};
use serde::Serialize;
use std::path::Path;
pub use structure::{
    MAX_COEFFICIENT_BYTES, MAX_ESTIMATED_WORKING_BYTES, MAX_PIXELS, MAX_SCANS, MAX_SCAN_WORK,
    MAX_SIDE,
};
use zune_core::{colorspace::ColorSpace, options::DecoderOptions};

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Png,
    Jpeg,
    Webp,
}
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Sampling {
    S444,
    S420,
}
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Options {
    pub webp: Option<crate::webp_processing::EncodeOptions>,
    pub source: Format,
    pub target: Format,
    /// JPEG-only, 1..=100. Quality 100 is still lossy.
    pub quality: Option<u8>,
    pub sampling: Option<Sampling>,
    /// Required for RGBA -> JPEG, including fully opaque RGBA input.
    /// Integer compositing in stored sample space, not linear-light blending.
    pub background: Option<[u8; 3]>,
}
/// Optional transcode fit. Never enlarges; output capped at the PNG transform
/// budget (4,194,304 pixels, 4096 per side), independent of source admission.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct ResizeOptions {
    pub max_width: u32,
    pub max_height: u32,
    pub algorithm: png::ResizeAlgorithm,
}
/// Geometry uses EXIF-oriented visual coordinates. Crop, then clockwise rotation,
/// then flip, then optional resize. Each geometric output obeys PNG's 4MP budget.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct GeometryOptions {
    pub crop: Option<[u32; 4]>,
    pub rotate: Option<u16>,
    pub flip: Option<Flip>,
}
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Flip {
    Horizontal,
    Vertical,
}
#[derive(Debug, Serialize)]
pub struct GeometryMetadata {
    pub options: GeometryOptions,
    pub oriented_input_width: u32,
    pub oriented_input_height: u32,
    pub output_width: u32,
    pub output_height: u32,
    pub discarded_pixels: u64,
    pub policy: &'static str,
}
#[derive(Debug, Serialize)]
pub struct ResizeMetadata {
    pub options: ResizeOptions,
    pub oriented_input_width: u32,
    pub oriented_input_height: u32,
    pub applied: bool,
    pub policy: &'static str,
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
    pub exif_orientation_value: u8,
    pub coding: &'static str,
    pub scans: usize,
    pub coefficient_storage_bytes: u64,
    pub scan_coefficient_work: u64,
    pub estimated_working_bytes: u64,
    pub metadata_policy: &'static str,
    pub icc_profile: &'static str,
    pub sanitized: bool,
}
/// Actual admitted JPEG metadata discarded by a successful transcode.
/// Presence/counts only: never retain original EXIF or comment payloads.
#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct JpegMetadataRemoved {
    pub exif_removed: bool,
    pub comment_segments_removed: usize,
}
#[derive(Debug, Serialize)]
pub struct Metadata {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jpeg_metadata_removed: Option<JpegMetadataRemoved>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub png_common: Option<png::TranscodePngMetadata>,
    pub options: Options,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resize: Option<ResizeMetadata>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub geometry: Option<GeometryMetadata>,
    pub width: u32,
    pub height: u32,
    pub input_bytes: usize,
    pub output_bytes: usize,
    pub bytes_saved: i64,
    pub output_sha256: String,
    pub lossy: bool,
    pub source_lossy: bool,
    pub encoding_backend: &'static str,
    pub output_encoding: &'static str,
    pub alpha_composited: bool,
    pub icc_converted_to_srgb: bool,
    pub output_color_space: &'static str,
    pub output_decoded: bool,
    pub sanitized: bool,
    pub warning: &'static str,
}
pub struct Processed {
    pub metadata: Metadata,
    pub bytes: Vec<u8>,
}
// Swap vertical row pairs once, retaining alpha/hidden RGB without an image
// allocation. The odd center row remains untouched.
fn flip_vertical_in_place(pixels: &mut png::Pixels) {
    let height = pixels.height as usize;
    let stride = pixels.width as usize * pixels.channels;
    for y in 0..height / 2 {
        let a = y * stride;
        let b = (height - 1 - y) * stride;
        let (before, after) = pixels.bytes.split_at_mut(b);
        before[a..a + stride].swap_with_slice(&mut after[..stride]);
    }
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
// Inspect only IFD0 and its EXIF sub-IFD. GPS, thumbnail and private fields are
// never interpreted or copied. Bounds and duplicate semantic tags are checked.
fn exif_semantics(data: &[u8]) -> Result<(u8, Option<bool>), Error> {
    let fail = || unsupported("Unsupported EXIF layout, orientation or color space");
    let t = data.strip_prefix(b"Exif\0\0").ok_or_else(fail)?;
    let le = match t.get(..2) {
        Some(b"II") => true,
        Some(b"MM") => false,
        _ => return Err(fail()),
    };
    let u16at = |p: usize| -> Result<u16, Error> {
        let a: [u8; 2] = t
            .get(p..p.checked_add(2).ok_or_else(fail)?)
            .ok_or_else(fail)?
            .try_into()
            .map_err(|_| fail())?;
        Ok(if le {
            u16::from_le_bytes(a)
        } else {
            u16::from_be_bytes(a)
        })
    };
    let u32at = |p: usize| -> Result<u32, Error> {
        let a: [u8; 4] = t
            .get(p..p.checked_add(4).ok_or_else(fail)?)
            .ok_or_else(fail)?
            .try_into()
            .map_err(|_| fail())?;
        Ok(if le {
            u32::from_le_bytes(a)
        } else {
            u32::from_be_bytes(a)
        })
    };
    if u16at(2)? != 42 {
        return Err(fail());
    }
    let mut orientation = None;
    let mut srgb = None;
    let mut offset = u32at(4)? as usize;
    for directory in 0..2 {
        if offset < 8 {
            return Err(fail());
        }
        let count = u16at(offset)? as usize;
        let end = offset.checked_add(2 + count * 12).ok_or_else(fail)?;
        t.get(offset..end.checked_add(4).ok_or_else(fail)?)
            .ok_or_else(fail)?;
        let mut sub = None;
        for n in 0..count {
            let p = offset + 2 + n * 12;
            match u16at(p)? {
                0x0112 if directory == 0 => {
                    if orientation.is_some() || u16at(p + 2)? != 3 || u32at(p + 4)? != 1 {
                        return Err(fail());
                    }
                    let v = u16at(p + 8)?;
                    if !(1..=8).contains(&v) {
                        return Err(fail());
                    }
                    orientation = Some(v as u8);
                }
                0x8769 if directory == 0 => {
                    if sub.is_some() || u16at(p + 2)? != 4 || u32at(p + 4)? != 1 {
                        return Err(fail());
                    }
                    sub = Some(u32at(p + 8)? as usize);
                }
                // TIFF/EXIF color calibration is not implemented. Never strip
                // these declarations and pretend the samples retained their meaning.
                0x012d | 0x013e | 0x013f | 0x0211 | 0x0214 | 0xa500 => return Err(fail()),
                0xa001 => {
                    if srgb.is_some()
                        || u16at(p + 2)? != 3
                        || u32at(p + 4)? != 1
                        || !matches!(u16at(p + 8)?, 1 | 65535)
                    {
                        return Err(fail());
                    }
                    srgb = Some(u16at(p + 8)? == 1);
                }
                _ => {}
            }
        }
        match sub {
            Some(next) if next != offset => offset = next,
            Some(_) => return Err(fail()),
            None => break,
        }
    }
    Ok((orientation.unwrap_or(1), srgb))
}
fn orient(p: png::Pixels, orientation: u8) -> Result<png::Pixels, Error> {
    let rgb = image::RgbImage::from_raw(p.width, p.height, p.bytes).ok_or_else(codec)?;
    let mut img = image::DynamicImage::ImageRgb8(rgb);
    img.apply_orientation(image::metadata::Orientation::from_exif(orientation).ok_or_else(codec)?);
    let rgb = img.into_rgb8();
    Ok(png::Pixels {
        width: rgb.width(),
        height: rgb.height(),
        channels: 3,
        color: ColorType::Rgb8,
        bytes: rgb.into_raw(),
    })
}
// Processing-specific all-scan envelope; baseline also retains the original validator.
fn admit(input: &[u8]) -> Result<(u32, u32, [u8; 14], u8), Error> {
    let (w, h, j, o, _, _) = admit_color(input)?;
    Ok((w, h, j, o))
}
type ColorAdmission = (
    u32,
    u32,
    [u8; 14],
    u8,
    Option<moxcms::ColorProfile>,
    JpegMetadataRemoved,
);
fn admit_color(input: &[u8]) -> Result<ColorAdmission, Error> {
    let evidence = structure::check(input)?;
    let (w, h) = (evidence.width, evidence.height);
    let mut jfif = None;
    let mut exif = None;
    let mut comment_segments = 0;
    let mut icc = color::Chunks::new();
    let mut source_components = None;
    for (marker, range) in evidence.segments {
        let data = &input[range];
        match marker {
            0xe0 if jfif.is_none() && data.len() == 14 && &data[..5] == b"JFIF\0"
                && data[5] == 1 && data[6] <= 2 && data[7] <= 2
                && data[8..10] != [0,0] && data[10..12] != [0,0]
                && data[12..14] == [0,0] => {
                    jfif = Some(data.try_into().map_err(|_| codec())?);
                }
            0xe1 if exif.is_none() && data.starts_with(b"Exif\0\0") => exif = Some(exif_semantics(data)?),
            0xe2 if data.starts_with(b"ICC_PROFILE\0") => icc.push(data)?,
            0xfe => { comment_segments += 1; }, // Count admitted segments only; payloads are never copied.
            0xe0..=0xef => return Err(unsupported("Unsupported ICC envelope, Adobe, duplicate EXIF, thumbnails or unknown APP metadata; color profiles are never silently discarded")),
            0xc0 | 0xc2 => {
                source_components = Some(data[5]);
                let ids: Vec<_> = data[6..].as_chunks::<3>().0.iter().map(|c|c[0]).collect();
                if ids != [0] && ids != [1] && ids != [0,1,2] && ids != [1,2,3] {
                    return Err(unsupported("Only JFIF grayscale or YCbCr component identifiers are supported"));
                }
            }

            _ => {}
        }
    }
    let profile = icc.finish()?;
    // RGB ICC describes three-channel source color, not replicated grayscale.
    // Check encoded components before decoder RGB expansion hides the distinction.
    if profile.is_some() && source_components != Some(3) {
        return Err(unsupported("RGB ICC requires a three-component YCbCr JPEG source; grayscale ICC conversion is unsupported"));
    }
    if profile.is_none() && exif.is_some_and(|e| e.1 == Some(false)) {
        return Err(unsupported(
            "Uncalibrated EXIF requires a supported ICC profile",
        ));
    }
    if jfif.is_none() && exif.is_none_or(|e| e.1 != Some(true)) && profile.is_none() {
        return Err(unsupported(
            "Non-JFIF JPEG requires explicit EXIF sRGB color space",
        ));
    }
    let j = jfif.unwrap_or(*b"JFIF\0\x01\x02\x00\x00\x01\x00\x01\x00\x00");
    let orientation = exif.map_or(1, |e| e.0);
    Ok((
        w,
        h,
        j,
        orientation,
        profile,
        JpegMetadataRemoved {
            exif_removed: exif.is_some(),
            comment_segments_removed: comment_segments,
        },
    ))
}
fn decode(input: &[u8], w: u32, h: u32) -> Result<png::Pixels, Error> {
    let options = DecoderOptions::default()
        .set_strict_mode(true)
        .set_max_width(MAX_SIDE as usize)
        .set_max_height(MAX_SIDE as usize)
        .jpeg_set_max_scans(MAX_SCANS)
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
fn decode_srgb(
    input: &[u8],
    width: u32,
    height: u32,
    orientation: u8,
    profile: Option<&moxcms::ColorProfile>,
) -> Result<png::Pixels, Error> {
    let mut pixels = decode(input, width, height)?;
    if let Some(profile) = profile {
        color::convert(&mut pixels, profile)?;
    }
    orient(pixels, orientation)
}

pub(crate) fn decode_for_measurement(input: &[u8]) -> Result<png::Pixels, Error> {
    let (width, height, _, orientation, profile, _) = admit_color(input)?;
    png::dimensions(width, height)?;
    decode_srgb(input, width, height, orientation, profile.as_ref())
}

pub fn info_jpeg(policy: &Policy, path: &Path) -> Result<Info, Error> {
    let input = png::read_png(policy, path)?;
    let (w, h, jfif, orientation, profile, _) = admit_color(&input)?;
    decode(&input, w, h)?;
    let evidence = structure::check(&input)?;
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
        exif_orientation: if orientation == 1 {
            "identity or absent; applied on transcode"
        } else {
            "tagged; applied on transcode"
        },
        exif_orientation_value: orientation,
        coding: if evidence.progressive {
            "progressive_huffman"
        } else {
            "baseline_huffman_single_scan"
        },
        scans: evidence.scans,
        coefficient_storage_bytes: evidence.coefficient_bytes,
        scan_coefficient_work: evidence.scan_work,
        estimated_working_bytes: evidence.estimated_working_bytes,
        metadata_policy: "apply orientation; remove EXIF and comments on transcode",
        icc_profile: if profile.is_some() {
            "RGB matrix/TRC; converted to sRGB on transcode"
        } else {
            "absent; assumed sRGB"
        },
        sanitized: false,
    })
}
pub fn transcode(policy: &Policy, path: &Path, options: Options) -> Result<Processed, Error> {
    process_bytes(&png::read_png(policy, path)?, options)
}
/// Resize after color conversion/orientation and before compositing/encoding.
/// Existing source admission, metadata refusals and output limits still apply.
pub fn transcode_resized(
    policy: &Policy,
    path: &Path,
    options: Options,
    resize: ResizeOptions,
) -> Result<Processed, Error> {
    process_bytes_resized(&png::read_png(policy, path)?, options, Some(resize))
}
pub(crate) fn process_bytes(input: &[u8], options: Options) -> Result<Processed, Error> {
    process_bytes_resized(input, options, None)
}
/// Opt-in common PNG input: expand samples and remove text/density metadata.
/// Only explicit sRGB or untagged color is accepted; ICC and gamma-only are rejected.
/// Untagged samples assume sRGB. WebP is untagged; JPEG embeds canonical ICC for tagged input.
pub fn transcode_png_common(
    policy: &Policy,
    path: &Path,
    options: Options,
    resize: Option<ResizeOptions>,
) -> Result<Processed, Error> {
    if options.source != Format::Png || options.target == Format::Png {
        return Err(invalid(
            "Common PNG policy requires PNG input and JPEG or WebP output",
        ));
    }
    process_bytes_with_png_policy(&png::read_png(policy, path)?, options, resize, true)
}
fn process_bytes_resized(
    input: &[u8],
    options: Options,
    resize: Option<ResizeOptions>,
) -> Result<Processed, Error> {
    process_bytes_with_png_policy(input, options, resize, false)
}
fn process_bytes_with_png_policy(
    input: &[u8],
    options: Options,
    resize: Option<ResizeOptions>,
    common_png: bool,
) -> Result<Processed, Error> {
    process_bytes_geometry(input, options, resize, common_png, None)
}
/// Explicit geometry entry point; existing transcode and target-size paths remain unchanged.
pub fn transcode_geometry(
    policy: &Policy,
    path: &Path,
    options: Options,
    resize: Option<ResizeOptions>,
    common_png: bool,
    geometry: GeometryOptions,
) -> Result<Processed, Error> {
    process_bytes_geometry(
        &png::read_png(policy, path)?,
        options,
        resize,
        common_png,
        Some(geometry),
    )
}
fn process_bytes_geometry(
    input: &[u8],
    options: Options,
    resize: Option<ResizeOptions>,
    common_png: bool,
    geometry: Option<GeometryOptions>,
) -> Result<Processed, Error> {
    if common_png && (options.source != Format::Png || options.target == Format::Png) {
        return Err(invalid(
            "Common PNG policy requires PNG input and JPEG or WebP output",
        ));
    }
    if geometry.is_some_and(|g| g.rotate.is_some_and(|r| !matches!(r, 90 | 180 | 270))) {
        return Err(invalid("Rotation must be 90, 180 or 270 degrees clockwise"));
    }
    if resize.is_some_and(|r| r.max_width == 0 || r.max_height == 0) {
        return Err(invalid("Resize bounds must both be positive"));
    }
    if let Some(w) = options.webp {
        crate::webp_processing::validate_options(w)?;
        if options.target != Format::Webp {
            return Err(invalid("WebP options require WebP output"));
        }
    }
    match options.target {
        Format::Jpeg
            if options.quality.is_none_or(|q| q == 0 || q > 100) || options.sampling.is_none() =>
        {
            return Err(invalid(
                "JPEG requires quality 1..100 and explicit chroma sampling",
            ))
        }
        Format::Png | Format::Webp
            if options.quality.is_some()
                || options.sampling.is_some()
                || options.background.is_some() =>
        {
            return Err(invalid(
                "JPEG quality, sampling and background options cannot be used for PNG or WebP output",
            ))
        }
        _ => {}
    }
    let mut icc_converted_to_srgb = false;
    let mut png_common = None;
    let mut jpeg_metadata_removed = None;
    let (mut pixels, mut jfif) = match options.source {
        Format::Png => {
            let d = if common_png {
                let (d, metadata) = png::admit_transcode_common(input)?;
                png_common = Some(metadata);
                d
            } else {
                png::admit(input)?
            };
            (png::decode(input, d)?, None)
        }
        Format::Webp => {
            let (w, h) = crate::webp_processing::source_dimensions(input)?;
            if resize.is_none() && geometry.is_none() && options.target == Format::Webp {
                crate::webp_budget::encoding(w, h, options.webp)?;
            }
            if resize.is_none() && geometry.is_none() && options.target == Format::Png {
                png::dimensions(w, h)?;
            }
            (crate::webp_processing::decode(input)?, None)
        }
        Format::Jpeg => {
            let (w, h, mut j, orientation, profile, removed) = admit_color(input)?;
            if removed.exif_removed || removed.comment_segments_removed > 0 {
                jpeg_metadata_removed = Some(removed);
            }
            if resize.is_none() && geometry.is_none() && options.target == Format::Webp {
                crate::webp_budget::encoding(w, h, options.webp)?;
            }
            // Reject unrepresentable density before allocating decoded pixels.
            if options.target != Format::Jpeg && (j[7] != 0 || j[8..10] != j[10..12]) {
                return Err(unsupported("JPEG physical density or non-square pixel aspect cannot be retained by the PNG/WebP subset"));
            }
            // Admission and info stay in encoded-source coordinates. Only the
            // oriented output changes its X/Y physical-density axes.
            if orientation >= 5 {
                let x = [j[8], j[9]];
                j[8] = j[10];
                j[9] = j[11];
                j[10..12].copy_from_slice(&x);
            }
            icc_converted_to_srgb = profile.is_some();
            (
                decode_srgb(input, w, h, orientation, profile.as_ref())?,
                Some(j),
            )
        }
    };
    // PNG subset cannot represent physical density/aspect metadata. Do not silently discard it.
    if options.target != Format::Jpeg && jfif.is_some_and(|j| j[7] != 0 || j[8..10] != j[10..12]) {
        return Err(unsupported(
            "JPEG physical density or non-square pixel aspect cannot be retained by the PNG/WebP subset",
        ));
    }
    let geometry_metadata = if let Some(g) = geometry {
        let (w, h) = (pixels.width, pixels.height);
        if let Some([x, y, width, height]) = g.crop {
            // Reuse checked bounds and output allocation. Full-frame no-op avoids allocation.
            if [x, y, width, height] != [0, 0, w, h] {
                pixels = png::transform(
                    pixels,
                    png::Operation::Crop {
                        x,
                        y,
                        width,
                        height,
                    },
                )
                .map_err(|mut error| {
                    if error.code == "invalid_image_crop" {
                        error.message = format!(
                            "Crop must be a nonempty rectangle inside the {w}x{h} visual pixels after applying any EXIF orientation, before explicit rotation, flip or resize; use these visual dimensions instead of assuming the original stored dimensions"
                        );
                    }
                    error
                })?;
            }
        }
        png::dimensions(pixels.width, pixels.height)?;
        let discarded_pixels =
            u64::from(w) * u64::from(h) - u64::from(pixels.width) * u64::from(pixels.height);
        if let Some(degrees) = g.rotate {
            pixels = png::transform(
                pixels,
                match degrees {
                    90 => png::Operation::Rotate90,
                    180 => png::Operation::Rotate180,
                    _ => png::Operation::Rotate270,
                },
            )?;
            if degrees != 180 {
                if let Some(j) = &mut jfif {
                    let x = [j[8], j[9]];
                    j[8] = j[10];
                    j[9] = j[11];
                    j[10..12].copy_from_slice(&x);
                }
            }
        }
        if let Some(flip) = g.flip {
            if matches!(flip, Flip::Vertical) {
                flip_vertical_in_place(&mut pixels);
            } else {
                let width = pixels.width as usize;
                let height = pixels.height as usize;
                let c = pixels.channels;
                // In-place permutation retains alpha and hidden RGB without another image buffer.
                for y in 0..height {
                    for x in 0..width {
                        let a = y * width + x;
                        let b = match flip {
                            Flip::Horizontal => y * width + width - 1 - x,
                            Flip::Vertical => (height - 1 - y) * width + x,
                        };
                        if a < b {
                            for channel in 0..c {
                                pixels.bytes.swap(a * c + channel, b * c + channel);
                            }
                        }
                    }
                }
            }
        }
        Some(GeometryMetadata { options:g, oriented_input_width:w, oriented_input_height:h,
            output_width:pixels.width, output_height:pixels.height, discarded_pixels,
            policy:"ICC conversion and EXIF orientation, then visual-coordinate crop, clockwise rotation, flip, resize, alpha compositing and encoding. Geometry preserves retained samples including hidden RGB. Each geometry output <=4,194,304 pixels and 4096 per side; source budgets unchanged. JPEG density axes swap on quarter turns. No hard memory/time bound." })
    } else {
        None
    };
    let resize_metadata = if let Some(r) = resize {
        let (w, h) = (pixels.width, pixels.height);
        pixels = png::transform(
            pixels,
            png::Operation::Resize {
                algorithm: r.algorithm,
                max_width: r.max_width,
                max_height: r.max_height,
                allow_upscale: false,
            },
        )?;
        Some(ResizeMetadata {
            options: r, oriented_input_width: w, oriented_input_height: h,
            applied: (w, h) != (pixels.width, pixels.height),
            policy: "Fit inside box with integer floor/minimum one pixel; never upscale; output <=4,194,304 pixels and 4096 per side. ICC conversion and EXIF orientation precede resizing. Lanczos3 uses linear-light premultiplied assumed-sRGB alpha and clears hidden RGB when resulting alpha rounds to zero; nearest selects pixel centers. Resampling is not lossless; output encoding labels describe only the encoder. JPEG alpha compositing follows resizing in stored sample space. No hard memory/time bound.",
        })
    } else {
        None
    };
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
            if icc_converted_to_srgb || png_common.as_ref().is_some_and(|m| m.explicit_srgb) {
                // Canonical lcms/Pillow-generated sRGB, no source metadata.
                encoder
                    .add_icc_profile(include_bytes!("srgb.icc"))
                    .map_err(|_| codec())?;
            }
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
            let (w, h, _, _) = admit(&out.bytes)?;
            if (w, h) != (pixels.width, pixels.height) {
                return Err(codec());
            }
            // Encoding is finished. Release the source RGB before decoding the output;
            // retaining it here needlessly doubles 12MP verification storage.
            pixels.bytes = Vec::new();
            decode(&out.bytes, w, h)?; // decodability, NOT pixel equality or perceptual quality
        }
        Format::Webp => {
            out.bytes = crate::webp_processing::encode(&pixels, options.webp)?;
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
            // This is our freshly encoded RGB output, not broadened PNG input admission.
            // Keep PNG commands at 4MP while independently validating this JPEG route.
            let e = crate::embedded_image::check_png(&out.bytes)?;
            structure::dimensions(e.width, e.height)?;
            if e.width != pixels.width
                || e.height != pixels.height
                || e.bit_depth != 8
                || e.color_type != if pixels.channels == 3 { 2 } else { 6 }
            {
                return Err(codec());
            }
            if png::decode(&out.bytes, (e.width, e.height))?.bytes != pixels.bytes {
                return Err(codec());
            }
        }
    }
    let explicit_png_srgb = png_common.as_ref().is_some_and(|m| m.explicit_srgb);
    Ok(Processed {metadata:Metadata {jpeg_metadata_removed,png_common,options,geometry:geometry_metadata,resize:resize_metadata,width:pixels.width,height:pixels.height,input_bytes:input.len(),output_bytes:out.bytes.len(),bytes_saved:input.len() as i64-out.bytes.len() as i64,output_sha256:crate::sha256_bytes(&out.bytes),lossy:options.target==Format::Jpeg || options.webp.is_some_and(|w| w.lossy),source_lossy:match options.source {Format::Jpeg=>true, Format::Png=>false, Format::Webp=>crate::webp_processing::source_is_lossy(input)?},encoding_backend:match options.target { Format::Webp if options.webp.is_some() => "webp-0.3.1/libwebp-sys-0.9.6", Format::Webp => "image-webp-0.2.4", Format::Png => "image-png", Format::Jpeg => "jpeg-encoder" },output_encoding:match options.target {Format::Jpeg => "lossy_jpeg", Format::Png => "lossless_png", Format::Webp if options.webp.is_some_and(|w| w.lossy) => "lossy_webp", Format::Webp => "lossless_webp"},alpha_composited,icc_converted_to_srgb,output_color_space:if (icc_converted_to_srgb || explicit_png_srgb) && options.target == Format::Jpeg { "sRGB samples; canonical sRGB ICC embedded" } else if icc_converted_to_srgb || explicit_png_srgb { "sRGB samples; untagged output, consumers must assume sRGB" } else { "untagged source samples; sRGB assumed, not colorimetrically verified" },output_decoded:true,sanitized:false,
        warning:"Static metadata-free WebP (animation/ICC/EXIF/XMP rejected) or bounded baseline/progressive JPEG input (baseline JPEG output). JPEG EXIF orientation applied; EXIF/private metadata and comments removed by default. RGB matrix/TRC ICC converted to sRGB (relative colorimetric, gamut clipping, no black-point compensation); original profile replaced with canonical sRGB ICC for JPEG; PNG/WebP untagged, consumers must assume sRGB. Complex ICC/Adobe/unknown APP metadata rejected. WebP lossless preserves decoded samples including hidden RGB; lossy changes colors including hidden RGB while preserving alpha. Native encoder may remove a redundant opaque alpha channel. Quality 100 is still lossy in lossy mode; no recovery of an already lossy source; may increase size. JPEG encoding and RGB/YCbCr conversion are lossy at every quality, may increase size; no perceptual quality guarantee. Alpha compositing uses stored sample space. Native WebP output limit is checked after native allocation. No sanitization, hard memory bound or timeout."},bytes:out.bytes})
}
pub fn processing_report(path: &Path, result: &Result<Processed, Error>) -> crate::Report {
    let mut r = crate::Report::new(path);
    r.engine = "fileforge-image-transcode";
    r.fidelity = "srgb_samples_with_bounded_icc_conversion";
    match result {
        Ok(p) => {
            r.input.detected_format = Some(match p.metadata.options.source {
                Format::Png => crate::Format::Png,
                Format::Jpeg => crate::Format::Jpeg,
                Format::Webp => crate::Format::Webp,
            });
            r.input.size_bytes = Some(p.metadata.input_bytes as u64);
            r.input.bytes_probed = p.metadata.input_bytes;
            r.requested_target = Some(
                match p.metadata.options.target {
                    Format::Png => "png",
                    Format::Jpeg => "jpeg",
                    Format::Webp => "webp",
                }
                .into(),
            );
            r.warnings.push(crate::Diagnostic {
                code: "image_transcode_limits".into(),
                message: p.metadata.warning.into(),
            });
            let encoding_loss = match (p.metadata.options.target, p.metadata.lossy) {
                (Format::Jpeg, true) => Some(("lossy_jpeg_encoding", "JPEG quantization and color conversion change samples even at quality 100")),
                (Format::Webp, true) => Some(("lossy_webp_encoding", "Lossy WebP encoding can change RGB samples, including hidden RGB, even at quality 100; alpha is preserved")),
                _ => None,
            };
            if let Some((code, message)) = encoding_loss {
                r.losses.push(crate::Diagnostic {
                    code: code.into(),
                    message: message.into(),
                });
            }
            if let Some(removed) = &p.metadata.jpeg_metadata_removed {
                if removed.exif_removed {
                    r.losses.push(crate::Diagnostic {
                        code: "jpeg_exif_removed".into(),
                        message: "Removed the admitted JPEG EXIF container after applying its supported orientation; original EXIF fields are not retained or copied into reports. This does not claim that private fields were present or that the output is sanitized.".into(),
                    });
                }
                if removed.comment_segments_removed > 0 {
                    r.losses.push(crate::Diagnostic {
                        code: "jpeg_comments_removed".into(),
                        message: format!("Removed {} admitted JPEG comment segments; original comment text is not copied into reports", removed.comment_segments_removed),
                    });
                }
            }
            if let Some(g) = &p.metadata.geometry {
                r.warnings.push(crate::Diagnostic {
                    code: "image_geometry_order".into(),
                    message: g.policy.into(),
                });
                if g.discarded_pixels > 0 {
                    r.losses.push(crate::Diagnostic {
                        code: "crop_discarded_pixels".into(),
                        message: format!("Crop discarded {} oriented pixels", g.discarded_pixels),
                    });
                }
            }
            if p.metadata.resize.as_ref().is_some_and(|r| r.applied) {
                r.losses.push(crate::Diagnostic {
                    code: "resize_resampled_pixels".into(),
                    message: "Aspect-preserving resize changes dimensions and samples; lossless target encoding does not make resizing lossless".into(),
                });
            }
            if let Some(resize) = &p.metadata.resize {
                r.warnings.push(crate::Diagnostic {
                    code: "image_resize_limits".into(),
                    message: resize.policy.into(),
                });
            }
            if let Some(m) = &p.metadata.png_common {
                r.warnings.push(crate::Diagnostic { code: "png_common_policy".into(), message: "Explicit PNG policy: untagged samples assume sRGB; tagged sRGB JPEG embeds canonical ICC, WebP remains untagged and requires sRGB interpretation. No privacy-sanitization guarantee.".into() });
                if m.explicit_srgb {
                    r.losses.push(crate::Diagnostic { code: "png_color_declaration_replaced".into(), message: "PNG sRGB and companion declarations removed without changing decoded samples; original rendering-intent hint not retained. JPEG embeds canonical sRGB ICC; WebP is untagged.".into() });
                }
                if m.text_chunks_removed > 0 {
                    r.losses.push(crate::Diagnostic { code: "png_text_removed".into(), message: format!("Removed {} PNG text chunks; original private text is not copied into reports", m.text_chunks_removed) });
                }
                if m.density_removed {
                    r.losses.push(crate::Diagnostic { code: "png_density_removed".into(), message: "Removed PNG physical density/pixel-aspect declaration; print size and non-square display aspect are not retained".into() });
                }
                if m.source_color_type != 2 && m.source_color_type != 6 || m.source_bit_depth != 8 {
                    r.losses.push(crate::Diagnostic { code: "png_sample_representation_expanded".into(), message: "Expanded grayscale/indexed samples to RGB/RGBA8; original indices, palette ordering, unused entries and packed representation are not retained".into() });
                }
            }
            if p.metadata.icc_converted_to_srgb {
                r.losses.push(crate::Diagnostic { code: "icc_converted_to_srgb".into(), message: "ICC RGB matrix/TRC transformed to 8-bit sRGB using relative colorimetric intent; out-of-gamut colors clipped, rounding may change samples, no black-point compensation. Original profile removed; JPEG embeds canonical sRGB ICC, PNG/WebP remain untagged and must be interpreted as sRGB.".into() });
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
    fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut chunk = (data.len() as u32).to_be_bytes().to_vec();
        chunk.extend_from_slice(kind);
        chunk.extend_from_slice(data);
        chunk.extend_from_slice(&crc32fast::hash(&chunk[4..]).to_be_bytes());
        chunk
    }
    #[test]
    fn common_png_is_explicit_and_reports_metadata_loss() {
        let mut input = sample_png();
        let mut chunks = png_chunk(b"sRGB", &[0]);
        chunks.extend(png_chunk(b"tEXt", b"Author\0PRIVATE EXAMPLE"));
        chunks.extend(png_chunk(b"pHYs", &[0, 0, 11, 19, 0, 0, 5, 137, 1]));
        input.splice(33..33, chunks);
        let opts = options(Format::Png, Format::Webp, 90);
        assert!(process_bytes(&input, opts).is_err());
        let output = process_bytes_with_png_policy(&input, opts, None, true).unwrap();
        let m = output.metadata.png_common.as_ref().unwrap();
        assert!(m.explicit_srgb && m.density_removed);
        assert_eq!(m.text_chunks_removed, 1);
        assert!(!output.metadata.icc_converted_to_srgb);
        let decoded = crate::webp_processing::decode(&output.bytes).unwrap();
        assert_eq!(decoded.bytes, png::decode(&input, (96, 64)).unwrap().bytes);
        let report = processing_report(Path::new("source.png"), &Ok(output));
        assert!(report
            .losses
            .iter()
            .any(|d| d.code == "png_density_removed"));
        assert!(report.losses.iter().any(|d| d.code == "png_text_removed"));
        assert!(!serde_json::to_string(&report)
            .unwrap()
            .contains("PRIVATE EXAMPLE"));
    }
    #[cfg(feature = "native-webp")]
    #[test]
    fn common_png_native_preserves_alpha_and_reports_quality() {
        let mut input =
            include_bytes!("../../fileforge-cli/tests/fixtures/png/rgba-2x3.png").to_vec();
        input.splice(33..33, png_chunk(b"tEXt", b"Author\0PRIVATE EXAMPLE"));
        let expected = png::decode(&input, (2, 3)).unwrap();
        for lossy in [false, true] {
            let mut opts = options(Format::Png, Format::Webp, 90);
            opts.webp = Some(crate::webp_processing::EncodeOptions {
                lossy,
                quality: 83,
                effort: 2,
            });
            let output = process_bytes_with_png_policy(&input, opts, None, true).unwrap();
            let decoded = crate::webp_processing::decode(&output.bytes).unwrap();
            assert_eq!(decoded.channels, 4);
            for (a, b) in decoded
                .bytes
                .as_chunks::<4>()
                .0
                .iter()
                .zip(expected.bytes.as_chunks::<4>().0.iter())
            {
                assert_eq!(a[3], b[3]);
            }
            if !lossy {
                assert_eq!(decoded.bytes, expected.bytes);
            }
            assert_eq!(output.metadata.lossy, lossy);
            assert_eq!(output.metadata.options.webp.unwrap().quality, 83);
            assert_eq!(
                output
                    .metadata
                    .png_common
                    .as_ref()
                    .unwrap()
                    .text_chunks_removed,
                1
            );
            assert!(!output.bytes.windows(15).any(|w| w == b"PRIVATE EXAMPLE"));
            assert!(!serde_json::to_string(&output.metadata)
                .unwrap()
                .contains("PRIVATE EXAMPLE"));
        }
    }
    #[test]
    fn common_png_does_not_reinterpret_gamma_as_srgb() {
        let mut input = sample_png();
        input.splice(33..33, png_chunk(b"gAMA", &45455u32.to_be_bytes()));
        assert!(process_bytes_with_png_policy(
            &input,
            options(Format::Png, Format::Webp, 90),
            None,
            true
        )
        .is_err());
    }

    #[test]
    fn ordinary_cross_format_resize_pipeline() {
        let source = process_bytes(&sample_png(), options(Format::Png, Format::Jpeg, 90))
            .unwrap()
            .bytes;
        let mut profile = b"ICC_PROFILE\0\x01\x01".to_vec();
        profile.extend_from_slice(include_bytes!("srgb.icc"));
        let source = app_segment(
            &app_segment(&source, 0xe2, &profile),
            0xe1,
            &camera_exif(6, true),
        );
        for target in [Format::Png, Format::Jpeg, Format::Webp] {
            for algorithm in [
                png::ResizeAlgorithm::Nearest,
                png::ResizeAlgorithm::Lanczos3,
            ] {
                let result = process_bytes_resized(
                    &source,
                    options(Format::Jpeg, target, 90),
                    Some(ResizeOptions {
                        max_width: 20,
                        max_height: 20,
                        algorithm,
                    }),
                );
                let report = processing_report(Path::new("photo.jpg"), &result);
                let result = result.unwrap();
                assert_eq!((result.metadata.width, result.metadata.height), (13, 20));
                let resize = result.metadata.resize.unwrap();
                assert_eq!(
                    (resize.oriented_input_width, resize.oriented_input_height),
                    (64, 96)
                );
                assert!(resize.applied);
                assert!(result.metadata.icc_converted_to_srgb);
                assert!(report
                    .losses
                    .iter()
                    .any(|l| l.code == "resize_resampled_pixels"));
                assert_eq!(result.metadata.lossy, target == Format::Jpeg);
            }
        }
    }
    #[test]
    fn ordinary_webp_resize_alpha_and_no_upscale() {
        let source = include_bytes!("../../fileforge-cli/tests/fixtures/png/rgba-2x3.png");
        let webp = process_bytes(source, options(Format::Png, Format::Webp, 90)).unwrap();
        let decoded = crate::webp_processing::decode(&webp.bytes).unwrap();
        for algorithm in [
            png::ResizeAlgorithm::Nearest,
            png::ResizeAlgorithm::Lanczos3,
        ] {
            let no_op = process_bytes_resized(
                &webp.bytes,
                options(Format::Webp, Format::Webp, 90),
                Some(ResizeOptions {
                    max_width: 200,
                    max_height: 300,
                    algorithm,
                }),
            )
            .unwrap();
            assert!(!no_op.metadata.resize.unwrap().applied);
            assert_eq!(
                crate::webp_processing::decode(&no_op.bytes).unwrap().bytes,
                decoded.bytes
            );
            let small = Some(ResizeOptions {
                max_width: 1,
                max_height: 2,
                algorithm,
            });
            let result =
                process_bytes_resized(&webp.bytes, options(Format::Webp, Format::Png, 90), small)
                    .unwrap();
            assert_eq!((result.metadata.width, result.metadata.height), (1, 1));
            assert!(!result.metadata.alpha_composited);
            assert!(process_bytes_resized(
                &webp.bytes,
                options(Format::Webp, Format::Jpeg, 90),
                small
            )
            .is_err());
            let mut opts = options(Format::Webp, Format::Jpeg, 90);
            opts.background = Some([255, 255, 255]);
            assert!(
                process_bytes_resized(&webp.bytes, opts, small)
                    .unwrap()
                    .metadata
                    .alpha_composited
            );
        }
    }
    #[test]
    fn ordinary_large_source_resizes_before_target_budget() {
        let mut source = Vec::new();
        jpeg_encoder::Encoder::new(&mut source, 75)
            .encode(
                &vec![128; 4096 * 3072 * 3],
                4096,
                3072,
                jpeg_encoder::ColorType::Rgb,
            )
            .unwrap();
        let resize = Some(ResizeOptions {
            max_width: 512,
            max_height: 512,
            algorithm: png::ResizeAlgorithm::Nearest,
        });
        let webp = process_bytes_resized(&source, options(Format::Jpeg, Format::Webp, 90), resize)
            .unwrap();
        assert_eq!((webp.metadata.width, webp.metadata.height), (512, 384));
        let refusal = Some(ResizeOptions {
            max_width: 4096,
            max_height: 4096,
            algorithm: png::ResizeAlgorithm::Nearest,
        });
        assert!(
            process_bytes_resized(&source, options(Format::Jpeg, Format::Png, 90), refusal)
                .is_err()
        );
    }
    fn options(source: Format, target: Format, q: u8) -> Options {
        Options {
            webp: None,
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
        let (w, h, _, _) = admit(&high.bytes).unwrap();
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
    // Valid small EXIF TIFF with IFD0 Orientation and an EXIF ColorSpace sub-IFD.
    fn camera_exif(orientation: u16, little: bool) -> Vec<u8> {
        let mut t = if little {
            b"II".to_vec()
        } else {
            b"MM".to_vec()
        };
        let word = |v: u16| {
            if little {
                v.to_le_bytes()
            } else {
                v.to_be_bytes()
            }
        };
        let long = |v: u32| {
            if little {
                v.to_le_bytes()
            } else {
                v.to_be_bytes()
            }
        };
        t.extend(word(42));
        t.extend(long(8));
        t.extend(word(2));
        t.extend(word(0x0112));
        t.extend(word(3));
        t.extend(long(1));
        t.extend(word(orientation));
        t.extend(word(0));
        t.extend(word(0x8769));
        t.extend(word(4));
        t.extend(long(1));
        t.extend(long(38));
        t.extend(long(0));
        t.extend(word(1));
        t.extend(word(0xa001));
        t.extend(word(3));
        t.extend(long(1));
        t.extend(word(1));
        t.extend(word(0));
        t.extend(long(0));
        let mut exif = b"Exif\0\0".to_vec();
        exif.extend(t);
        exif
    }
    fn app_segment(bytes: &[u8], marker: u8, data: &[u8]) -> Vec<u8> {
        let mut out = bytes[..2].to_vec();
        out.extend([0xff, marker]);
        out.extend(((data.len() + 2) as u16).to_be_bytes());
        out.extend(data);
        out.extend(&bytes[2..]);
        out
    }
    #[test]
    fn all_exif_orientations_apply_once_with_both_byte_orders() {
        let source = process_bytes(&sample_png(), options(Format::Png, Format::Jpeg, 95))
            .unwrap()
            .bytes;
        let base = decode(&source, 96, 64).unwrap();
        for little in [false, true] {
            for o in 1..=8 {
                let tagged = app_segment(&source, 0xe1, &camera_exif(o, little));
                let result = process_bytes(&tagged, options(Format::Jpeg, Format::Png, 0)).unwrap();
                let (w, h) = if o >= 5 { (64, 96) } else { (96, 64) };
                let out = png::decode(&result.bytes, (w, h)).unwrap();
                let webp = process_bytes(&tagged, options(Format::Jpeg, Format::Webp, 0)).unwrap();
                let webp_pixels = crate::webp_processing::decode(&webp.bytes).unwrap();
                assert_eq!((webp_pixels.width, webp_pixels.height), (w, h));
                assert_eq!(webp_pixels.bytes, out.bytes);
                for y in 0..64 {
                    for x in 0..96 {
                        let (dx, dy) = match o {
                            1 => (x, y),
                            2 => (95 - x, y),
                            3 => (95 - x, 63 - y),
                            4 => (x, 63 - y),
                            5 => (y, x),
                            6 => (63 - y, x),
                            7 => (63 - y, 95 - x),
                            8 => (y, 95 - x),
                            _ => unreachable!(),
                        };
                        assert_eq!(
                            &out.bytes
                                [((dy * w + dx) * 3) as usize..((dy * w + dx) * 3 + 3) as usize],
                            &base.bytes
                                [((y * 96 + x) * 3) as usize..((y * 96 + x) * 3 + 3) as usize]
                        );
                    }
                }
                let jpeg = process_bytes(&tagged, options(Format::Jpeg, Format::Jpeg, 90)).unwrap();
                assert!(!jpeg.bytes.windows(6).any(|s| s == b"Exif\0\0"));
                assert_eq!(admit(&jpeg.bytes).unwrap().3, 1);
            }
        }
    }
    #[test]
    fn info_keeps_source_axes_and_orientation_field_type() {
        let mut source = process_bytes(&sample_png(), options(Format::Png, Format::Jpeg, 90))
            .unwrap()
            .bytes;
        source[13] = 1;
        source[14..16].copy_from_slice(&300u16.to_be_bytes());
        source[16..18].copy_from_slice(&150u16.to_be_bytes());
        let root = tempfile::tempdir().unwrap();
        let policy = Policy::new(root.path(), 8 * 1024 * 1024).unwrap();
        for orientation in 1..=8 {
            let tagged = app_segment(&source, 0xe1, &camera_exif(orientation, true));
            std::fs::write(root.path().join("camera.jpg"), &tagged).unwrap();
            let info = info_jpeg(&policy, Path::new("camera.jpg")).unwrap();
            assert_eq!((info.width, info.height), (96, 64));
            assert_eq!(info.jfif_density, [1, 300, 150]);
            assert_eq!(info.exif_orientation_value, orientation as u8);
            let json = serde_json::to_value(info).unwrap();
            assert!(json["exif_orientation"].is_string());
            assert_eq!(json["exif_orientation_value"], orientation);
            let out = process_bytes(&tagged, options(Format::Jpeg, Format::Jpeg, 90)).unwrap();
            let (w, h, j, _) = admit(&out.bytes).unwrap();
            if orientation >= 5 {
                assert_eq!((w, h), (64, 96));
                assert_eq!(&j[8..12], &[0, 150, 1, 44]);
            } else {
                assert_eq!((w, h), (96, 64));
                assert_eq!(&j[8..12], &[1, 44, 0, 150]);
            }
            assert_eq!(
                std::fs::read(root.path().join("camera.jpg")).unwrap(),
                tagged
            );
        }
    }
    fn assert_geometry_flip_odd_even_rgb_rgba_exact_and_involutive() {
        for channels in [3, 4] {
            for width in 1..=9 {
                for height in 1..=9 {
                    let bytes: Vec<u8> = (0..width * height * channels)
                        .map(|i| ((i * 13) % 251) as u8)
                        .collect();
                    for flip in [Flip::Horizontal, Flip::Vertical] {
                        let mut pixels = png::Pixels {
                            width: width as u32,
                            height: height as u32,
                            channels,
                            color: if channels == 3 {
                                ColorType::Rgb8
                            } else {
                                ColorType::Rgba8
                            },
                            bytes: bytes.clone(),
                        };
                        let mut input = Vec::new();
                        PngEncoder::new(&mut input)
                            .write_image(
                                &pixels.bytes,
                                pixels.width,
                                pixels.height,
                                pixels.color.into(),
                            )
                            .unwrap();
                        let result = process_bytes_geometry(
                            &input,
                            options(Format::Png, Format::Png, 0),
                            None,
                            false,
                            Some(GeometryOptions {
                                flip: Some(flip),
                                ..Default::default()
                            }),
                        )
                        .unwrap();
                        pixels = png::decode(&result.bytes, (width as u32, height as u32)).unwrap();
                        for y in 0..height {
                            for x in 0..width {
                                let (sx, sy) = match flip {
                                    Flip::Horizontal => (width - 1 - x, y),
                                    Flip::Vertical => (x, height - 1 - y),
                                };
                                let from = (sy * width + sx) * channels;
                                let to = (y * width + x) * channels;
                                assert_eq!(
                                    &pixels.bytes[to..to + channels],
                                    &bytes[from..from + channels]
                                );
                            }
                        }
                        let mut input = Vec::new();
                        PngEncoder::new(&mut input)
                            .write_image(
                                &pixels.bytes,
                                pixels.width,
                                pixels.height,
                                pixels.color.into(),
                            )
                            .unwrap();
                        let result = process_bytes_geometry(
                            &input,
                            options(Format::Png, Format::Png, 0),
                            None,
                            false,
                            Some(GeometryOptions {
                                flip: Some(flip),
                                ..Default::default()
                            }),
                        )
                        .unwrap();
                        pixels = png::decode(&result.bytes, (width as u32, height as u32)).unwrap();
                        assert_eq!(pixels.bytes, bytes);
                    }
                }
            }
        }
    }
    #[test]
    fn geometry_density_and_checked_visual_crop() {
        assert_geometry_flip_odd_even_rgb_rgba_exact_and_involutive();
        let mut source = process_bytes(&sample_png(), options(Format::Png, Format::Jpeg, 90))
            .unwrap()
            .bytes;
        source[13] = 1;
        source[14..16].copy_from_slice(&300u16.to_be_bytes());
        source[16..18].copy_from_slice(&150u16.to_be_bytes());
        let tagged = app_segment(&source, 0xe1, &camera_exif(6, true));
        let g = GeometryOptions {
            crop: Some([0, 0, 32, 48]),
            rotate: Some(90),
            flip: Some(Flip::Vertical),
        };
        let result = process_bytes_geometry(
            &tagged,
            options(Format::Jpeg, Format::Jpeg, 90),
            None,
            false,
            Some(g),
        )
        .unwrap();
        assert_eq!((result.metadata.width, result.metadata.height), (48, 32));
        assert_eq!(&result.bytes[14..16], &300u16.to_be_bytes());
        assert_eq!(&result.bytes[16..18], &150u16.to_be_bytes());
        let meta = result.metadata.geometry.unwrap();
        assert_eq!(
            (meta.oriented_input_width, meta.oriented_input_height),
            (64, 96)
        );
        assert_eq!(meta.discarded_pixels, 64 * 96 - 32 * 48);
        for crop in [[u32::MAX, 0, 2, 2], [0, 0, 0, 2], [0, 0, 65, 96]] {
            assert!(process_bytes_geometry(
                &tagged,
                options(Format::Jpeg, Format::Jpeg, 90),
                None,
                false,
                Some(GeometryOptions {
                    crop: Some(crop),
                    ..Default::default()
                })
            )
            .is_err());
        }
        assert!(process_bytes_geometry(
            &sample_png(),
            options(Format::Png, Format::Png, 0),
            None,
            false,
            Some(GeometryOptions {
                rotate: Some(0),
                ..Default::default()
            })
        )
        .is_err());
    }
    #[test]
    fn exif6_crop_error_names_visual_bounds_without_changing_error_contract() {
        let source = process_bytes(&sample_png(), options(Format::Png, Format::Jpeg, 90))
            .unwrap()
            .bytes;
        let tagged = app_segment(&source, 0xe1, &camera_exif(6, true));
        let root = tempfile::tempdir().unwrap();
        let path = Path::new("ordinary-exif6.jpg");
        std::fs::write(root.path().join(path), &tagged).unwrap();
        let policy = Policy::new(root.path(), 8 * 1024 * 1024).unwrap();
        let run = |crop| {
            transcode_geometry(
                &policy,
                path,
                options(Format::Jpeg, Format::Png, 0),
                None,
                false,
                GeometryOptions {
                    crop: Some(crop),
                    ..Default::default()
                },
            )
        };
        // Stored 96x64 becomes visual 64x96. This bottom visual strip lies
        // outside the original stored height, but is a valid visual crop.
        let cropped = run([0, 64, 64, 32]).unwrap();
        assert_eq!((cropped.metadata.width, cropped.metadata.height), (64, 32));
        for crop in [
            [0, 0, 96, 64], // Full stored frame does not fit visual width.
            [64, 0, 1, 1],  // Visual right edge.
            [0, 96, 1, 1],  // Visual bottom edge.
            [0, 0, 0, 1],
            [u32::MAX, 0, 2, 1],
        ] {
            let error = run(crop).err().expect("invalid visual crop must fail");
            assert_eq!(error.code, "invalid_image_crop");
            assert_eq!(error.exit_code, 2);
            assert!(error
                .message
                .contains("64x96 visual pixels after applying any EXIF orientation"));
            assert!(error
                .message
                .contains("before explicit rotation, flip or resize"));
            assert!(error.message.contains(
                "use these visual dimensions instead of assuming the original stored dimensions"
            ));
            assert!(!error.message.contains("inside stored pixels"));
        }
        // Without EXIF, visual and stored dimensions coincide; the message
        // names the actual bounds without claiming that axes always swap.
        let untagged_error = process_bytes_geometry(
            &source,
            options(Format::Jpeg, Format::Png, 0),
            None,
            false,
            Some(GeometryOptions {
                crop: Some([0, 0, 97, 64]),
                ..Default::default()
            }),
        )
        .err()
        .expect("untagged out-of-bounds crop must fail");
        assert_eq!(untagged_error.code, "invalid_image_crop");
        assert_eq!(untagged_error.exit_code, 2);
        assert!(untagged_error
            .message
            .contains("96x64 visual pixels after applying any EXIF orientation"));
        let limited = Policy::new(root.path(), 1).unwrap();
        let budget_error = transcode_geometry(
            &limited,
            path,
            options(Format::Jpeg, Format::Png, 0),
            None,
            false,
            GeometryOptions {
                crop: Some([0, 0, 1, 1]),
                ..Default::default()
            },
        )
        .err()
        .expect("input budget must still reject");
        assert_eq!(budget_error.exit_code, 4);
        assert_ne!(budget_error.code, "invalid_image_crop");
        assert!(!budget_error.message.contains("visual pixels"));
        // The legacy PNG API still operates on stored pixels, with its original
        // diagnostic and error code. No shared transform policy changed.
        let legacy = png::transform(
            png::decode(&sample_png(), (96, 64)).unwrap(),
            png::Operation::Crop {
                x: 0,
                y: 0,
                width: 0,
                height: 1,
            },
        )
        .err()
        .expect("empty legacy crop must fail");
        assert_eq!(legacy.code, "invalid_image_crop");
        assert_eq!(legacy.exit_code, 2);
        assert_eq!(
            legacy.message,
            "Crop must be a nonempty rectangle inside stored pixels"
        );
        assert_eq!(std::fs::read(root.path().join(path)).unwrap(), tagged);
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
    }

    #[test]
    fn orientation_swaps_density_and_uncalibrated_color_is_refused() {
        let mut source = process_bytes(&sample_png(), options(Format::Png, Format::Jpeg, 90))
            .unwrap()
            .bytes;
        source[13] = 1;
        source[14..16].copy_from_slice(&300u16.to_be_bytes());
        source[16..18].copy_from_slice(&150u16.to_be_bytes());
        let tagged = app_segment(&source, 0xe1, &camera_exif(6, true));
        let out = process_bytes(&tagged, options(Format::Jpeg, Format::Jpeg, 90)).unwrap();
        assert_eq!(&out.bytes[14..16], &150u16.to_be_bytes());
        assert_eq!(&out.bytes[16..18], &300u16.to_be_bytes());
        let mut exif = camera_exif(1, true);
        // Standard EXIF uncalibrated ColorSpace, a valid unsupported declaration.
        exif[54..56].copy_from_slice(&65535u16.to_le_bytes());
        assert_eq!(
            admit(&app_segment(&source, 0xe1, &exif)).unwrap_err().code,
            "unsupported_jpeg_processing"
        );
    }
    #[test]
    fn explicit_srgb_non_jfif_and_comment_privacy() {
        let source = process_bytes(&sample_png(), options(Format::Png, Format::Jpeg, 90))
            .unwrap()
            .bytes;
        let mut no_jfif = source[..2].to_vec();
        no_jfif.extend(&source[20..]);
        let tagged = app_segment(&no_jfif, 0xe1, &camera_exif(6, true));
        let tagged = app_segment(&tagged, 0xfe, b"Private ordinary camera comment");
        let out = process_bytes(&tagged, options(Format::Jpeg, Format::Jpeg, 90)).unwrap();
        assert_eq!((out.metadata.width, out.metadata.height), (64, 96));
        assert!(!out.bytes.windows(7).any(|s| s == b"Private"));
    }
    #[test]
    fn ordinary_progressive_matches_baseline_samples() {
        for (progressive, baseline) in [
            (
                include_bytes!("../tests/fixtures/pillow-progressive-s0.jpg").as_slice(),
                include_bytes!("../tests/fixtures/pillow-baseline-s0.jpg").as_slice(),
            ),
            (
                include_bytes!("../tests/fixtures/pillow-progressive-s1.jpg").as_slice(),
                include_bytes!("../tests/fixtures/pillow-baseline-s1.jpg").as_slice(),
            ),
            (
                include_bytes!("../tests/fixtures/pillow-progressive-s2.jpg").as_slice(),
                include_bytes!("../tests/fixtures/pillow-baseline-s2.jpg").as_slice(),
            ),
        ] {
            let e = structure::check(progressive).unwrap();
            assert!(e.progressive);
            assert_eq!(e.scans, 10);
            assert!(crate::jpeg_structure::check(progressive).is_err()); // Office export unchanged.
            let actual = process_bytes(progressive, options(Format::Jpeg, Format::Png, 0)).unwrap();
            let expected = process_bytes(baseline, options(Format::Jpeg, Format::Png, 0)).unwrap();
            assert_eq!(actual.bytes, expected.bytes);
            let webp = process_bytes(progressive, options(Format::Jpeg, Format::Webp, 0)).unwrap();
            assert_eq!(
                crate::webp_processing::decode(&webp.bytes).unwrap().bytes,
                png::decode(&actual.bytes, (96, 64)).unwrap().bytes
            );
            #[cfg(feature = "native-webp")]
            for lossy in [false, true] {
                let mut opts = options(Format::Jpeg, Format::Webp, 0);
                opts.webp = Some(crate::webp_processing::EncodeOptions {
                    lossy,
                    quality: 80,
                    effort: 4,
                });
                let native = process_bytes(progressive, opts).unwrap();
                let decoded = crate::webp_processing::decode(&native.bytes).unwrap();
                assert_eq!((decoded.width, decoded.height), (96, 64));
                assert_eq!(native.metadata.lossy, lossy);
                assert!(native.metadata.source_lossy);
                if !lossy {
                    assert_eq!(
                        decoded.bytes,
                        png::decode(&actual.bytes, (96, 64)).unwrap().bytes
                    );
                }
            }
            let tagged = app_segment(progressive, 0xe1, &camera_exif(6, true));
            let rotated = process_bytes(&tagged, options(Format::Jpeg, Format::Jpeg, 85)).unwrap();
            assert_eq!((rotated.metadata.width, rotated.metadata.height), (64, 96));
            let out = structure::check(&rotated.bytes).unwrap();
            assert!(!out.progressive);
            assert_eq!(out.scans, 1);
        }
        let gray = include_bytes!("../tests/fixtures/pillow-progressive-gray.jpg");
        let out = process_bytes(gray, options(Format::Jpeg, Format::Png, 0)).unwrap();
        assert_eq!((out.metadata.width, out.metadata.height), (96, 64));
    }
    #[test]
    fn progressive_metadata_after_scans_is_still_checked() {
        let input = include_bytes!("../tests/fixtures/pillow-progressive-s2.jpg");
        // A legitimate ICC APP2 placed after the scan payload must not escape
        // the metadata policy just because it occurs after the first SOS.
        let profile = include_bytes!("../tests/fixtures/pillow-srgb.icc");
        let mut segment = b"ICC_PROFILE\0\x01\x01".to_vec();
        segment.extend_from_slice(profile);
        let temporary = app_segment(&[255, 216, 255, 217], 0xe2, &segment);
        let mut tagged = input[..input.len() - 2].to_vec();
        tagged.extend_from_slice(&temporary[2..temporary.len() - 2]);
        tagged.extend_from_slice(&[255, 217]);
        let result = process_bytes(&tagged, options(Format::Jpeg, Format::Jpeg, 85)).unwrap();
        assert!(result.metadata.icc_converted_to_srgb);
    }
    #[test]
    fn icc_split_chunks_orientation_and_privacy() {
        let source = process_bytes(&sample_png(), options(Format::Png, Format::Jpeg, 90))
            .unwrap()
            .bytes;
        let profile = include_bytes!("../tests/fixtures/pillow-srgb.icc");
        let mid = profile.len() / 2;
        let mut one = b"ICC_PROFILE\0\x01\x02".to_vec();
        one.extend_from_slice(&profile[..mid]);
        let mut two = b"ICC_PROFILE\0\x02\x02".to_vec();
        two.extend_from_slice(&profile[mid..]);
        let mut exif = camera_exif(6, true);
        exif[54..56].copy_from_slice(&65535u16.to_le_bytes());
        let source = app_segment(
            &app_segment(&app_segment(&source, 0xe2, &one), 0xe2, &two),
            0xe1,
            &exif,
        );
        let result = process_bytes(&source, options(Format::Jpeg, Format::Png, 90));
        let report = processing_report(Path::new("photo.jpg"), &result);
        assert!(report
            .losses
            .iter()
            .any(|l| l.code == "icc_converted_to_srgb"));
        let result = result.unwrap();
        assert!(result.metadata.icc_converted_to_srgb);
        assert_eq!((result.metadata.width, result.metadata.height), (64, 96));
        assert!(!result.bytes.windows(12).any(|w| w == b"ICC_PROFILE\0"));
    }
    #[test]
    fn jpeg_processing_budget_is_independent_of_png_commands() {
        assert!(structure::dimensions(4032, 3024).is_ok());
        assert!(png::dimensions(4032, 3024).is_err());
        assert!(structure::dimensions(4096, 4096).is_err());
        assert!(structure::dimensions(8192, 1024).is_err());
    }
    #[test]
    fn grayscale_source_cannot_use_rgb_icc_after_expansion() {
        let mut source = Vec::new();
        jpeg_encoder::Encoder::new(&mut source, 90)
            .encode(&[128; 16 * 16], 16, 16, jpeg_encoder::ColorType::Luma)
            .unwrap();
        assert!(admit(&source).is_ok());
        let mut segment = b"ICC_PROFILE\0\x01\x01".to_vec();
        segment.extend_from_slice(include_bytes!("srgb.icc"));
        let tagged = app_segment(&source, 0xe2, &segment);
        let error = admit(&tagged).unwrap_err();
        assert_eq!(error.code, "unsupported_jpeg_processing");
        assert!(error.message.contains("three-component"));
        for target in [Format::Jpeg, Format::Png, Format::Webp] {
            assert_eq!(
                process_bytes(&tagged, options(Format::Jpeg, target, 90))
                    .err()
                    .unwrap()
                    .code,
                "unsupported_jpeg_processing"
            );
        }
    }
    #[test]
    fn grayscale_jfif_is_decoded_to_rgb() {
        let mut bytes = Vec::new();
        jpeg_encoder::Encoder::new(&mut bytes, 90)
            .encode(&[128; 16 * 16], 16, 16, jpeg_encoder::ColorType::Luma)
            .unwrap();
        let (w, h, _, _) = admit(&bytes).unwrap();
        let p = decode(&bytes, w, h).unwrap();
        assert_eq!(p.bytes.len(), 16 * 16 * 3);
        assert!(p
            .bytes
            .as_chunks::<3>()
            .0
            .iter()
            .all(|p| p[0] == p[1] && p[1] == p[2]));
    }
    #[test]
    fn jpeg_metadata_losses_require_actual_admitted_segments_and_preserve_bytes() {
        let source = process_bytes(&sample_png(), options(Format::Png, Format::Jpeg, 90))
            .unwrap()
            .bytes;
        let exif = app_segment(&source, 0xe1, &camera_exif(1, true));
        let comments = app_segment(
            &app_segment(&source, 0xfe, b"private-comment-marker"),
            0xfe,
            b"",
        );
        let both = app_segment(&comments, 0xe1, &camera_exif(1, false));
        for target in [Format::Png, Format::Jpeg, Format::Webp] {
            let baseline = process_bytes(&source, options(Format::Jpeg, target, 90)).unwrap();
            for (input, exif_removed, count) in [
                (&source, false, 0),
                (&exif, true, 0),
                (&comments, false, 2),
                (&both, true, 2),
            ] {
                let result = process_bytes(input, options(Format::Jpeg, target, 90));
                let report = processing_report(Path::new("source.jpg"), &result);
                let processed = result.unwrap();
                assert_eq!(
                    processed.bytes, baseline.bytes,
                    "identity EXIF/comments must not change conversion bytes"
                );
                assert_eq!(processed.metadata.warning, baseline.metadata.warning);
                assert!(!processed.metadata.sanitized);
                assert_eq!(
                    report
                        .losses
                        .iter()
                        .filter(|l| l.code == "jpeg_exif_removed")
                        .count(),
                    usize::from(exif_removed)
                );
                assert_eq!(
                    report
                        .losses
                        .iter()
                        .filter(|l| l.code == "jpeg_comments_removed")
                        .count(),
                    usize::from(count > 0)
                );
                let metadata = serde_json::to_value(&processed.metadata).unwrap();
                if exif_removed || count > 0 {
                    assert_eq!(
                        metadata["jpeg_metadata_removed"]["exif_removed"],
                        exif_removed
                    );
                    assert_eq!(
                        metadata["jpeg_metadata_removed"]["comment_segments_removed"],
                        count
                    );
                } else {
                    assert!(metadata.get("jpeg_metadata_removed").is_none());
                    if target != Format::Jpeg {
                        assert!(report.losses.is_empty());
                    }
                }
                let serialized = serde_json::to_string(&report).unwrap() + &metadata.to_string();
                assert!(!serialized.contains("private-comment-marker"));
                assert!(!processed
                    .bytes
                    .windows(22)
                    .any(|w| w == b"private-comment-marker"));
                if target == Format::Jpeg {
                    let evidence = structure::check(&processed.bytes).unwrap();
                    assert!(!evidence
                        .segments
                        .iter()
                        .any(|(marker, _)| matches!(marker, 0xe1 | 0xfe)));
                }
            }
        }
        // PNG input must not acquire a JPEG-source metadata claim.
        let result = process_bytes(&sample_png(), options(Format::Png, Format::Jpeg, 90));
        assert!(result
            .as_ref()
            .unwrap()
            .metadata
            .jpeg_metadata_removed
            .is_none());
        assert!(!processing_report(Path::new("source.png"), &result)
            .losses
            .iter()
            .any(|l| l.code == "jpeg_exif_removed" || l.code == "jpeg_comments_removed"));
    }

    #[test]
    fn jpeg_metadata_losses_include_identity_exif_and_do_not_claim_failed_conversion() {
        let source = process_bytes(&sample_png(), options(Format::Png, Format::Jpeg, 90))
            .unwrap()
            .bytes;
        for orientation in [1, 6] {
            let input = app_segment(&source, 0xe1, &camera_exif(orientation, true));
            let result = process_bytes(&input, options(Format::Jpeg, Format::Png, 90));
            let report = processing_report(Path::new("source.jpg"), &result);
            assert_eq!(
                report
                    .losses
                    .iter()
                    .filter(|l| l.code == "jpeg_exif_removed")
                    .count(),
                1
            );
            let output = result.unwrap();
            assert_eq!(
                (output.metadata.width, output.metadata.height),
                if orientation == 6 { (64, 96) } else { (96, 64) }
            );
            // An invalid requested operation never successfully removes metadata.
            let failed = process_bytes(
                &input,
                Options {
                    quality: None,
                    ..options(Format::Jpeg, Format::Jpeg, 90)
                },
            );
            assert!(failed.is_err());
            let report = processing_report(Path::new("source.jpg"), &failed);
            assert!(report.losses.is_empty());
        }
    }
}
