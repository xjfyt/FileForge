//! Static RGB/RGBA, grayscale and indexed PNG processing with bounded, preserved metadata.
//! Core processing never publishes files; optional CLI uses the no-replace publisher. Not a sandbox,
//! privacy scrubber, color-management implementation, or hard memory/time limit.
use crate::{embedded_image, Error, Policy};
use image::codecs::png::{CompressionType, FilterType, PngDecoder, PngEncoder};
use image::{ColorType, ImageDecoder, ImageEncoder, Limits};
use serde::Serialize;
use std::io::{self, Cursor, Read, Write};
use std::path::Path;

/// Cooperative optimization deadline, not a hard wall-clock bound.
pub const OPTIMIZE_SOFT_TIMEOUT_SECONDS: u64 = 5;
pub const MAX_OPTIMIZE_EFFORT: u8 = 6;
pub const OPTIMIZER_VERSION: &str = "10.2.1";

pub const MAX_SIDE: u32 = 4096;
pub const MAX_PIXELS: u64 = 4 * 1024 * 1024;
// Keep encoded output within the same byte ceiling as admitted PNG input.
pub const MAX_OUTPUT_BYTES: usize = embedded_image::MAX_IMAGE_BYTES;

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResizeAlgorithm {
    Nearest,
    Lanczos3,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Operation {
    Reencode,
    Optimize {
        effort: u8,
    },
    Resize {
        algorithm: ResizeAlgorithm,
        max_width: u32,
        max_height: u32,
        allow_upscale: bool,
    },
    Rotate90,
    Rotate180,
    Rotate270,
    Crop {
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    },
}
#[derive(Debug, Serialize)]
pub struct Metadata {
    pub format: &'static str,
    pub input_width: u32,
    pub input_height: u32,
    pub output_width: u32,
    pub output_height: u32,
    pub input_bytes: usize,
    pub output_bytes: usize,
    pub bytes_saved: i64,
    pub output_sha256: String,
    pub image_decoded: bool,
    pub alpha_preserved: bool,
    pub sanitized: bool,
    /// Output decoding equals the pixels identified by expected_pixels_source.
    /// Rotation/crop compare with transformed pixels, not the original image.
    pub output_matches_expected_pixels: bool,
    pub expected_pixels_source: &'static str,
    pub color_type_preserved: bool,
    pub input_color_type: u8,
    pub output_color_type: u8,
    pub input_bit_depth: u8,
    pub output_bit_depth: u8,
    pub sample_representation_policy: &'static str,
    pub changed: bool,
    pub color_policy: &'static str,
    pub privacy_policy: &'static str,
    pub density_policy: &'static str,
    pub metadata_policy: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub optimization: Option<OptimizationMetadata>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resize: Option<ResizeMetadata>,
    pub warning: &'static str,
}
#[derive(Debug, Serialize)]
pub struct ResizeMetadata {
    pub algorithm: &'static str,
    pub coordinate_mapping: &'static str,
    pub max_width: u32,
    pub max_height: u32,
    pub allow_upscale: bool,
    pub applied: bool,
    pub aspect_ratio_policy: &'static str,
    pub alpha_policy: &'static str,
}
#[derive(Debug, Serialize)]
pub struct OptimizationMetadata {
    pub backend: &'static str,
    pub backend_version: &'static str,
    pub effort: u8,
    pub no_larger_than_input: bool,
    pub soft_timeout_seconds: u64,
    pub hard_memory_or_time_bound: bool,
}
pub struct Processed {
    pub metadata: Metadata,
    pub bytes: Vec<u8>,
}
fn failure(code: &'static str, message: &str, exit_code: u8) -> Error {
    Error {
        code,
        message: message.into(),
        exit_code,
    }
}
fn unsupported() -> Error {
    failure(
        "unsupported_png_processing",
        "Unsupported PNG processing subset: PNG-only supports bounded static non-interlaced grayscale/indexed/RGB/RGBA up to 8 bits with selected metadata; cross-format requires metadata-free RGB/RGBA8",
        3,
    )
}
fn budget() -> Error {
    Error::security("Image processing dimension, input, allocation or output budget exceeded")
}
fn codec(error: image::ImageError) -> Error {
    // Preserve resource-limit classification without exposing opaque messages.
    match error {
        image::ImageError::Limits(_) => budget(),
        image::ImageError::IoError(ref e) if e.kind() == io::ErrorKind::OutOfMemory => budget(),
        image::ImageError::Unsupported(_) => unsupported(),
        _ => failure(
            "png_codec_failed",
            "PNG codec failed; no result produced",
            2,
        ),
    }
}
pub(crate) fn allocate(size: usize) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(size).map_err(|_| budget())?;
    bytes.resize(size, 0);
    Ok(bytes)
}
pub(crate) fn dimensions(width: u32, height: u32) -> Result<(), Error> {
    if width == 0
        || height == 0
        || width > MAX_SIDE
        || height > MAX_SIDE
        || u64::from(width) * u64::from(height) > MAX_PIXELS
    {
        return Err(budget());
    }
    Ok(())
}
pub(crate) fn admit(bytes: &[u8]) -> Result<(u32, u32), Error> {
    // Full existing structural/CRC pass precedes the narrower chunk walk.
    let e = embedded_image::check_png(bytes)?;
    dimensions(e.width, e.height)?;
    if e.bit_depth != 8 || !matches!(e.color_type, 2 | 6) {
        return Err(unsupported());
    }
    let mut pos = 8;
    while pos < bytes.len() {
        let header = bytes.get(pos..pos + 8).ok_or_else(unsupported)?;
        if !matches!(&header[4..8], b"IHDR" | b"IDAT" | b"IEND") {
            // Includes text, EXIF/ICC, sRGB/gamma, transparency and animation.
            // Reject rather than silently stripping interpretation or metadata.
            return Err(unsupported());
        }
        let n = u32::from_be_bytes(header[..4].try_into().map_err(|_| unsupported())?) as usize;
        pos = pos
            .checked_add(n)
            .and_then(|v| v.checked_add(12))
            .ok_or_else(budget)?;
    }
    Ok((e.width, e.height))
}
// Kept separate from `admit`: cross-format converters cannot silently drop tags.
fn admit_compatible(bytes: &[u8]) -> Result<(u32, u32), Error> {
    let e = embedded_image::check_png(bytes)?;
    dimensions(e.width, e.height)?;
    if !((e.bit_depth == 8 && matches!(e.color_type, 0 | 2 | 4 | 6))
        || (matches!(e.color_type, 0 | 3) && matches!(e.bit_depth, 1 | 2 | 4 | 8)))
    {
        return Err(unsupported());
    }
    if e.color_type != 3 && chunks(bytes).any(|c| &c[4..8] == b"PLTE") {
        return Err(unsupported());
    }
    for chunk in chunks(bytes) {
        if !matches!(
            &chunk[4..8],
            b"IHDR"
                | b"IDAT"
                | b"IEND"
                | b"PLTE"
                | b"tRNS"
                | b"sRGB"
                | b"gAMA"
                | b"cHRM"
                | b"pHYs"
                | b"tEXt"
        ) {
            return Err(unsupported());
        }
    }
    if chunks(bytes).any(|c| &c[4..8] == b"sRGB") {
        // PNG sRGB compatibility values for readers that use gAMA/cHRM.
        // Reject conflicting declarations rather than depending on viewer priority.
        for c in chunks(bytes) {
            let conflict = match &c[4..8] {
                b"gAMA" => c[8..12] != 45455u32.to_be_bytes(),
                b"cHRM" => {
                    c[8..40]
                        != [31270u32, 32900, 64000, 33000, 30000, 60000, 15000, 6000]
                            .iter()
                            .flat_map(|v| v.to_be_bytes())
                            .collect::<Vec<_>>()
                }
                _ => false,
            };
            if conflict {
                return Err(failure(
                    "conflicting_png_color_tags",
                    "sRGB requires canonical gAMA/cHRM companion values; conflicting color declarations are not accepted",
                    3,
                ));
            }
        }
    }
    Ok((e.width, e.height))
}
/// Explicit common-PNG transcode policy. Metadata is not silently discarded.
#[derive(Debug, serde::Serialize)]
pub struct TranscodePngMetadata {
    pub source_color_type: u8,
    pub source_bit_depth: u8,
    pub explicit_srgb: bool,
    pub source_srgb_intent: Option<u8>,
    pub text_chunks_removed: usize,
    pub density_removed: bool,
}
pub(crate) fn admit_transcode_common(
    bytes: &[u8],
) -> Result<((u32, u32), TranscodePngMetadata), Error> {
    let dimensions = admit_compatible(bytes)?;
    if !srgb_filter_compatible(bytes) {
        return Err(failure("unsupported_png_color", "Common PNG transcode requires explicit sRGB or no color declarations; gAMA/cHRM alone are not equivalent to sRGB", 3));
    }
    let metadata = TranscodePngMetadata {
        source_color_type: bytes[25],
        source_bit_depth: bytes[24],
        explicit_srgb: chunks(bytes).any(|c| &c[4..8] == b"sRGB"),
        source_srgb_intent: chunks(bytes).find(|c| &c[4..8] == b"sRGB").map(|c| c[8]),
        text_chunks_removed: chunks(bytes).filter(|c| &c[4..8] == b"tEXt").count(),
        density_removed: chunks(bytes).any(|c| &c[4..8] == b"pHYs"),
    };
    Ok((dimensions, metadata))
}
// Only call after structural validation. Preserve metadata bytes, including CRC.
fn chunks(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = &bytes[8..];
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let len = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize + 12;
        let (chunk, tail) = rest.split_at(len);
        rest = tail;
        Some(chunk)
    })
}
fn retained_metadata(bytes: &[u8], operation: Operation) -> Vec<u8> {
    let mut result = Vec::new();
    for c in chunks(bytes) {
        if matches!(&c[4..8], b"IHDR" | b"IDAT" | b"IEND" | b"PLTE" | b"tRNS") {
            continue;
        }
        let start = result.len();
        result.extend_from_slice(c);
        if &c[4..8] == b"pHYs" && matches!(operation, Operation::Rotate90 | Operation::Rotate270) {
            result[start + 8..start + 12].copy_from_slice(&c[12..16]);
            result[start + 12..start + 16].copy_from_slice(&c[8..12]);
            let crc = crc32fast::hash(&result[start + 4..start + 17]);
            result[start + 17..start + 21].copy_from_slice(&crc.to_be_bytes());
        }
    }
    result
}
fn srgb_filter_compatible(bytes: &[u8]) -> bool {
    // Admission already checked canonical sRGB companion tags. Without
    // sRGB, only untagged input qualifies under our documented assumption.
    let mut gamma = None;
    let mut chroma = None;
    for c in chunks(bytes) {
        match &c[4..8] {
            b"sRGB" => return true,
            b"gAMA" => gamma = Some(&c[8..12]),
            b"cHRM" => chroma = Some(&c[8..40]),
            _ => {}
        }
    }
    if gamma.is_none() && chroma.is_none() {
        return true;
    }
    // A gAMA power law is not the piecewise sRGB transfer curve, even at 45455.
    false
}

pub(crate) struct Pixels {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) channels: usize,
    pub(crate) color: ColorType,
    pub(crate) bytes: Vec<u8>,
}
pub(crate) fn decode(bytes: &[u8], expected: (u32, u32)) -> Result<Pixels, Error> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    // Decoder's allocation limit is BEST EFFORT, not total process memory.
    limits.max_alloc = Some(64 * 1024 * 1024);
    let decoder = PngDecoder::with_limits(Cursor::new(bytes), limits).map_err(codec)?;
    if decoder.dimensions() != expected || decoder.is_apng().map_err(codec)? {
        return Err(unsupported());
    }
    let color = decoder.color_type();
    let channels = match color {
        ColorType::L8 => 1,
        ColorType::La8 => 2,
        ColorType::Rgb8 => 3,
        ColorType::Rgba8 => 4,
        _ => return Err(unsupported()),
    };
    let len = usize::try_from(u64::from(expected.0) * u64::from(expected.1) * channels as u64)
        .map_err(|_| budget())?;
    if decoder.total_bytes() != len as u64 {
        return Err(unsupported());
    }
    let mut pixels = allocate(len)?;
    decoder.read_image(&mut pixels).map_err(codec)?;
    let (pixels, channels, color) = if channels <= 2 {
        let out_channels = if channels == 2 { 4 } else { 3 };
        let mut expanded = allocate(expected.0 as usize * expected.1 as usize * out_channels)?;
        for (src, dst) in pixels
            .chunks_exact(channels)
            .zip(expanded.chunks_exact_mut(out_channels))
        {
            dst[..3].fill(src[0]);
            if channels == 2 {
                dst[3] = src[1];
            }
        }
        (
            expanded,
            out_channels,
            if channels == 2 {
                ColorType::Rgba8
            } else {
                ColorType::Rgb8
            },
        )
    } else {
        (pixels, channels, color)
    };
    Ok(Pixels {
        width: expected.0,
        height: expected.1,
        channels,
        color,
        bytes: pixels,
    })
}
/// Fit inside the requested box. Integer floor, minimum one pixel, no crop or padding.
/// Cross-products use u64 even for public API arguments at u32::MAX.
fn resize_dimensions(w: u32, h: u32, mw: u32, mh: u32, upscale: bool) -> Result<(u32, u32), Error> {
    if mw == 0 || mh == 0 {
        return Err(failure(
            "invalid_image_resize",
            "Resize bounds must both be positive",
            2,
        ));
    }
    if !upscale && w <= mw && h <= mh {
        return Ok((w, h));
    }
    let (ow, oh) = if u64::from(mw) * u64::from(h) <= u64::from(mh) * u64::from(w) {
        (
            mw,
            (u64::from(h) * u64::from(mw) / u64::from(w)).max(1) as u32,
        )
    } else {
        (
            (u64::from(w) * u64::from(mh) / u64::from(h)).max(1) as u32,
            mh,
        )
    };
    dimensions(ow, oh)?;
    Ok((ow, oh))
}

// Untagged samples are explicitly interpreted as sRGB for this filter only.
// Filter linear-light premultiplied RGBA, then unpremultiply and encode sRGB.
fn linear(v: u8) -> f32 {
    let v = f32::from(v) / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}
fn srgb(v: f32) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let v = if v <= 0.0031308 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (v * 255.0).round() as u8
}
// Values use the same f32 conversion as the materialized reference. The LUT
// is exact over the entire u8 input domain; it is not a transfer approximation.
struct LinearView<'a> {
    src: &'a Pixels,
    lut: [f32; 256],
}

impl image::GenericImageView for LinearView<'_> {
    type Pixel = image::Rgba<f32>;

    fn dimensions(&self) -> (u32, u32) {
        (self.src.width, self.src.height)
    }

    fn get_pixel(&self, x: u32, y: u32) -> Self::Pixel {
        assert!(x < self.src.width && y < self.src.height);
        let offset = (y as usize * self.src.width as usize + x as usize) * self.src.channels;
        let px = &self.src.bytes[offset..offset + self.src.channels];
        let a = if self.src.channels == 4 {
            f32::from(px[3]) / 255.0
        } else {
            1.0
        };
        image::Rgba([
            self.lut[px[0] as usize] * a,
            self.lut[px[1] as usize] * a,
            self.lut[px[2] as usize] * a,
            a,
        ])
    }
}

fn lanczos(mut src: Pixels, width: u32, height: u32) -> Result<Pixels, Error> {
    if (width, height) == (src.width, src.height) {
        return Ok(src);
    }
    // Keep 8-bit source samples and materialize linear premultiplied pixels
    // only when the existing image filter requests them. This removes the
    // full source-sized RGBA32F allocation without changing filter arithmetic.
    let lut = std::array::from_fn(|i| linear(i as u8));
    let view = LinearView { src: &src, lut };
    let resized =
        image::imageops::resize(&view, width, height, image::imageops::FilterType::Lanczos3);
    src.bytes = Vec::new();
    let mut bytes = allocate(width as usize * height as usize * src.channels)?;
    for (dst, px) in bytes.chunks_exact_mut(src.channels).zip(resized.pixels()) {
        let a = px[3].clamp(0.0, 1.0);
        let alpha = (a * 255.0).round() as u8;
        for c in 0..3 {
            dst[c] = if alpha == 0 { 0 } else { srgb(px[c] / a) };
        }
        if src.channels == 4 {
            dst[3] = alpha;
        }
    }
    Ok(Pixels {
        width,
        height,
        channels: src.channels,
        color: src.color,
        bytes,
    })
}

#[cfg(test)]
fn lanczos_materialized_reference(
    mut src: Pixels,
    width: u32,
    height: u32,
) -> Result<Pixels, Error> {
    if (width, height) == (src.width, src.height) {
        return Ok(src);
    }
    let len = src.width as usize * src.height as usize * 4;
    let mut values = Vec::new();
    values.try_reserve_exact(len).map_err(|_| budget())?;
    for px in src.bytes.chunks_exact(src.channels) {
        let a = if src.channels == 4 {
            f32::from(px[3]) / 255.0
        } else {
            1.0
        };
        values.extend_from_slice(&[linear(px[0]) * a, linear(px[1]) * a, linear(px[2]) * a, a]);
    }
    let image = image::ImageBuffer::<image::Rgba<f32>, _>::from_raw(src.width, src.height, values)
        .ok_or_else(budget)?;
    // The linear premultiplied buffer now owns all required sample values.
    // Release the original byte buffer before filter scratch allocations.
    src.bytes = Vec::new();
    // image's internal filter allocations are not a hard process-memory bound.
    let resized =
        image::imageops::resize(&image, width, height, image::imageops::FilterType::Lanczos3);
    // The filtered output no longer depends on the full-size float source.
    drop(image);
    let mut bytes = allocate(width as usize * height as usize * src.channels)?;
    for (dst, px) in bytes.chunks_exact_mut(src.channels).zip(resized.pixels()) {
        let a = px[3].clamp(0.0, 1.0);
        let alpha = (a * 255.0).round() as u8;
        for c in 0..3 {
            dst[c] = if alpha == 0 { 0 } else { srgb(px[c] / a) };
        }
        if src.channels == 4 {
            dst[3] = alpha;
        }
    }
    Ok(Pixels {
        width,
        height,
        channels: src.channels,
        color: src.color,
        bytes,
    })
}

pub(crate) fn transform(src: Pixels, operation: Operation) -> Result<Pixels, Error> {
    if matches!(operation, Operation::Reencode | Operation::Optimize { .. }) {
        return Ok(src);
    }
    let (width, height) = match operation {
        Operation::Resize {
            max_width,
            max_height,
            allow_upscale,
            ..
        } => resize_dimensions(src.width, src.height, max_width, max_height, allow_upscale)?,
        Operation::Rotate90 | Operation::Rotate270 => (src.height, src.width),
        Operation::Crop {
            x,
            y,
            width,
            height,
        } => {
            if width == 0
                || height == 0
                || x.checked_add(width).is_none_or(|v| v > src.width)
                || y.checked_add(height).is_none_or(|v| v > src.height)
            {
                return Err(failure(
                    "invalid_image_crop",
                    "Crop must be a nonempty rectangle inside stored pixels",
                    2,
                ));
            }
            (width, height)
        }
        _ => (src.width, src.height),
    };
    dimensions(width, height)?;
    if matches!(
        operation,
        Operation::Resize {
            algorithm: ResizeAlgorithm::Lanczos3,
            ..
        }
    ) {
        return lanczos(src, width, height);
    }
    let mut bytes = allocate(width as usize * height as usize * src.channels)?;
    for y in 0..height {
        for x in 0..width {
            let (sx, sy) = match operation {
                Operation::Resize { .. } => (
                    (((2 * u64::from(x) + 1) * u64::from(src.width)) / (2 * u64::from(width)))
                        as u32,
                    (((2 * u64::from(y) + 1) * u64::from(src.height)) / (2 * u64::from(height)))
                        as u32,
                ),
                Operation::Rotate90 => (y, src.height - 1 - x),
                Operation::Rotate180 => (src.width - 1 - x, src.height - 1 - y),
                Operation::Rotate270 => (src.width - 1 - y, x),
                Operation::Crop {
                    x: left, y: top, ..
                } => (left + x, top + y),
                Operation::Reencode | Operation::Optimize { .. } => (x, y),
            };
            let from = (sy as usize * src.width as usize + sx as usize) * src.channels;
            let to = (y as usize * width as usize + x as usize) * src.channels;
            bytes[to..to + src.channels].copy_from_slice(&src.bytes[from..from + src.channels]);
        }
    }
    Ok(Pixels {
        width,
        height,
        channels: src.channels,
        color: src.color,
        bytes,
    })
}
pub(crate) struct BoundedWriter {
    pub(crate) bytes: Vec<u8>,
    pub(crate) limit: usize,
    pub(crate) exceeded: bool,
}
impl Write for BoundedWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.len() > self.limit.saturating_sub(self.bytes.len()) {
            self.exceeded = true;
            return Err(io::Error::other("PNG output budget exceeded"));
        }
        if self.bytes.try_reserve_exact(data.len()).is_err() {
            self.exceeded = true;
            return Err(io::Error::new(
                io::ErrorKind::OutOfMemory,
                "PNG allocation budget exhausted",
            ));
        }
        self.bytes.extend_from_slice(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
// Identity decoding checks original packed samples, not merely rendered colors.
// This additionally catches changes among duplicate palette entries.
fn native_samples(input: &[u8]) -> Result<Vec<u8>, Error> {
    let decoder = png::Decoder::new_with_limits(
        Cursor::new(input),
        png::Limits {
            bytes: 64 * 1024 * 1024,
        },
    );
    let mut reader = decoder
        .read_info()
        .map_err(|_| failure("png_codec_failed", "PNG native sample decoding failed", 2))?;
    let len = reader.output_buffer_size().ok_or_else(budget)?;
    if len > MAX_PIXELS as usize * 4 {
        return Err(budget());
    }
    let mut bytes = allocate(len)?;
    let info = reader
        .next_frame(&mut bytes)
        .map_err(|_| failure("png_codec_failed", "PNG native sample decoding failed", 2))?;
    bytes.truncate(info.buffer_size());
    Ok(bytes)
}
fn optimize(input: &[u8], pixels: &Pixels, effort: u8) -> Result<Vec<u8>, Error> {
    let mut options = oxipng::Options::from_preset(effort);
    // Keep the admitted input sample representation and all stored samples,
    // including RGB under zero alpha. No quantization or metadata stripping.
    options.fix_errors = false;
    options.force = false;
    options.interlace = Some(false);
    options.optimize_alpha = false;
    options.scale_16 = false;
    options.bit_depth_reduction = false;
    options.color_type_reduction = false;
    options.palette_reduction = false;
    options.grayscale_reduction = false;
    options.strip = oxipng::StripChunks::None;
    options.max_decompressed_size = Some(
        (pixels.width as usize)
            .checked_mul(pixels.channels)
            .and_then(|n| n.checked_add(1))
            .and_then(|n| n.checked_mul(pixels.height as usize))
            .ok_or_else(budget)?,
    );
    options.timeout = Some(std::time::Duration::from_secs(
        OPTIMIZE_SOFT_TIMEOUT_SECONDS,
    ));
    // This API allocates internal buffers and a complete output Vec. The size
    // check below is NOT an allocator/process-memory cap. Its timeout only skips
    // further optimization work, and cannot interrupt a running codec call.
    let candidate = oxipng::optimize_from_memory(input, &options).map_err(|_| {
        failure(
            "png_optimization_failed",
            "PNG optimizer failed; no result produced",
            2,
        )
    })?;
    if candidate.len() > MAX_OUTPUT_BYTES {
        return Err(budget());
    }
    // Validate even candidates that will be discarded by the no-growth rule.
    let expected = (pixels.width, pixels.height);
    if admit_compatible(&candidate)? != expected {
        return Err(failure(
            "png_roundtrip_failed",
            "Optimized dimensions changed",
            1,
        ));
    }
    if retained_metadata(&candidate, Operation::Reencode)
        != retained_metadata(input, Operation::Reencode)
    {
        return Err(failure(
            "png_roundtrip_failed",
            "Optimizer changed retained metadata",
            1,
        ));
    }
    if candidate[24..26] != input[24..26]
        || chunks(&candidate)
            .filter(|c| matches!(&c[4..8], b"PLTE" | b"tRNS"))
            .collect::<Vec<_>>()
            != chunks(input)
                .filter(|c| matches!(&c[4..8], b"PLTE" | b"tRNS"))
                .collect::<Vec<_>>()
    {
        // oxipng can trim trailing opaque tRNS entries even with reductions
        // disabled. Reject that candidate, not the valid input: preserve all
        // original representation bytes using the same no-growth fallback.
        let mut original = allocate(input.len())?;
        original.copy_from_slice(input);
        return Ok(original);
    }
    let check = decode(&candidate, expected)?;
    if check.color != pixels.color || check.bytes != pixels.bytes {
        return Err(failure(
            "png_roundtrip_failed",
            "Optimized stored samples changed",
            1,
        ));
    }
    if native_samples(&candidate)? != native_samples(input)? {
        return Err(failure(
            "png_roundtrip_failed",
            "Optimizer changed native samples",
            1,
        ));
    }
    if candidate.len() < input.len() {
        Ok(candidate)
    } else {
        let mut original = allocate(input.len())?;
        original.copy_from_slice(input);
        Ok(original)
    }
}

fn process_bytes(input: &[u8], operation: Operation) -> Result<Processed, Error> {
    if matches!(operation, Operation::Optimize { effort } if effort > MAX_OPTIMIZE_EFFORT) {
        return Err(failure(
            "invalid_image_effort",
            "PNG optimization effort must be 0 through 6",
            2,
        ));
    }
    let original = admit_compatible(input)?;
    if let Operation::Resize {
        algorithm: ResizeAlgorithm::Lanczos3,
        max_width,
        max_height,
        allow_upscale,
    } = operation
    {
        if resize_dimensions(original.0, original.1, max_width, max_height, allow_upscale)?
            != original
            && !srgb_filter_compatible(input)
        {
            return Err(failure(
                "unsupported_png_color_resize",
                "Lanczos3 requires explicit sRGB or untagged assumed-sRGB input; gamma/chromaticities-only PNG can use nearest or non-resampling operations",
                3,
            ));
        }
    }
    let retained = retained_metadata(input, operation);
    let pixels = transform(decode(input, original)?, operation)?;
    let output = if let Operation::Optimize { effort } = operation {
        optimize(input, &pixels, effort)?
    } else {
        let mut output = BoundedWriter {
            bytes: Vec::new(),
            limit: MAX_OUTPUT_BYTES,
            exceeded: false,
        };
        let encoded =
            PngEncoder::new_with_quality(&mut output, CompressionType::Best, FilterType::Adaptive)
                .write_image(
                    &pixels.bytes,
                    pixels.width,
                    pixels.height,
                    pixels.color.into(),
                );
        if output.exceeded {
            return Err(budget());
        }
        encoded.map_err(codec)?;
        if output
            .bytes
            .len()
            .checked_add(retained.len())
            .ok_or_else(budget)?
            > MAX_OUTPUT_BYTES
        {
            return Err(budget());
        }
        output.bytes.splice(33..33, retained.iter().copied());
        output.bytes
    };
    if admit_compatible(&output)? != (pixels.width, pixels.height)
        || retained_metadata(&output, Operation::Reencode) != retained
    {
        return Err(failure(
            "png_roundtrip_failed",
            "Output structure or metadata changed",
            1,
        ));
    }
    // Re-decode produced bytes and compare every retained channel, including alpha
    // and RGB underneath alpha=0. This is not privacy scrubbing or a security scan.
    let check = decode(&output, (pixels.width, pixels.height))?;
    if check.color != pixels.color || check.bytes != pixels.bytes {
        return Err(failure(
            "png_roundtrip_failed",
            "Output pixels did not match transformed pixels",
            1,
        ));
    }
    let expanded_input = !matches!(input[25], 2 | 6) || chunks(input).any(|c| &c[4..8] == b"tRNS");
    let metadata = Metadata {
        format: "png",
        input_width: original.0,
        input_height: original.1,
        output_width: pixels.width,
        output_height: pixels.height,
        input_bytes: input.len(),
        output_bytes: output.len(),
        bytes_saved: input.len() as i64 - output.len() as i64,
        output_sha256: crate::sha256_bytes(&output),
        image_decoded: true,
        alpha_preserved: true,
        sanitized: false,
        output_matches_expected_pixels: true,
        expected_pixels_source: match operation {
            Operation::Reencode | Operation::Optimize { .. } if expanded_input => {
                "input_expanded_rgb_rgba_samples"
            }
            Operation::Resize { .. }
                if expanded_input && original == (pixels.width, pixels.height) =>
            {
                "input_expanded_rgb_rgba_samples"
            }
            Operation::Reencode | Operation::Optimize { .. } => "input_stored_samples",
            Operation::Resize { .. } if original == (pixels.width, pixels.height) => {
                "input_stored_samples"
            }
            Operation::Resize { .. } => "resampled_stored_samples",
            _ => "transformed_stored_samples",
        },
        color_type_preserved: input[25] == output[25],
        input_color_type: input[25],
        output_color_type: output[25],
        input_bit_depth: input[24],
        output_bit_depth: output[24],
        sample_representation_policy: if (input[24..26] == output[24..26]
            && !chunks(input).any(|c| &c[4..8] == b"tRNS"))
            || matches!(operation, Operation::Optimize { .. })
        {
            "preserve_sample_representation"
        } else {
            "expand_grayscale_palette_and_transparency_to_rgb_rgba8_no_quantization_palette_table_not_retained"
        },
        changed: output != input,
        color_policy:
            "retain_srgb_gamma_chromaticities_no_profile_conversion_untagged_lanczos_assumes_srgb",
        privacy_policy:
            "retain_text_and_hidden_rgb_not_sanitized_reject_exif_icc_and_unknown_chunks",
        density_policy:
            "retain_pixels_per_unit_swap_axes_on_quarter_turn_resize_changes_physical_extent",
        metadata_policy:
            "preserve_color_text_and_density_swap_density_axes_on_quarter_turn_no_privacy_cleanup",
        optimization: if let Operation::Optimize { effort } = operation {
            Some(OptimizationMetadata {
                backend: "oxipng",
                backend_version: OPTIMIZER_VERSION,
                effort,
                no_larger_than_input: true,
                soft_timeout_seconds: OPTIMIZE_SOFT_TIMEOUT_SECONDS,
                hard_memory_or_time_bound: false,
            })
        } else {
            None
        },
        resize: if let Operation::Resize {
            max_width,
            max_height,
            allow_upscale,
            algorithm,
        } = operation
        {
            Some(ResizeMetadata {
                algorithm: match algorithm {
                    ResizeAlgorithm::Nearest => "nearest",
                    ResizeAlgorithm::Lanczos3 => "lanczos3",
                },
                coordinate_mapping: if original == (pixels.width, pixels.height) {
                    "identity"
                } else {
                    "pixel_centers"
                },
                max_width,
                max_height,
                allow_upscale,
                applied: original != (pixels.width, pixels.height),
                aspect_ratio_policy: "fit_floor_minimum_one_pixel",
                alpha_policy: if original == (pixels.width, pixels.height) {
                    "preserve_all_input_stored_samples_including_hidden_rgb"
                } else {
                    match algorithm {
                        ResizeAlgorithm::Nearest => "copy_selected_stored_samples_without_blending",
                        ResizeAlgorithm::Lanczos3 => {
                            "assume_srgb_linear_light_premultiplied_alpha_clamp_round_zero_hidden_rgb"
                        }
                    }
                },
            })
        } else {
            None
        },
        warning: if expanded_input && !matches!(operation, Operation::Optimize { .. }) {
            "PNG grayscale/palette/transparency is expanded to RGB/RGBA8 without quantization, including hidden colors at zero alpha. Original sample type, indices, palette ordering and unused palette entries are not preserved. Color, text and density metadata are retained. Geometry/filter operations compare against transformed/resampled expanded pixels; actual resize changes samples and can discard detail. Lanczos assumes sRGB and zeros hidden RGB at zero output alpha. Output may be larger. Not file-byte preservation, privacy scrubbing, color management or a hard resource bound."
        } else if matches!(operation, Operation::Resize { .. })
            && original == (pixels.width, pixels.height)
        {
            "PNG tEXt metadata is retained and may contain private information. Resize was not applied because output dimensions equal input dimensions. All input stored samples, including alpha and hidden RGB, are preserved without filtering or color-space conversion. PNG is reencoded and output may be larger. Not privacy scrubbing or a hard process-memory/time bound."
        } else if matches!(operation, Operation::Resize { .. }) {
            "PNG tEXt metadata is retained and may contain private information. Resizing changes samples and may discard details; integer rounding approximates aspect ratio. Lanczos3 assumes sRGB, filters linear-light premultiplied alpha, clamps ringing and zeros RGB at zero output alpha; nearest copies selected samples and can alias. No ICC color management. Pixel verification compares to resampled pixels, not the input. Output may be larger. Not privacy scrubbing or a hard process-memory/time bound."
        } else if matches!(operation, Operation::Optimize { .. }) {
            "PNG tEXt metadata is retained and may contain private information. PNG optimization preserves all stored samples and color type; output is never larger, but savings are not guaranteed. Color, density and text metadata are retained; ICC/EXIF and other unsupported chunks are rejected. Soft optimization timeout only; no hard process-memory or time bound. Not privacy scrubbing or color management; hidden RGB may contain private information."
        } else {
            "PNG tEXt metadata is retained and may contain private information. Candidate PNG-only processing; output may be larger. Stored pixel samples are preserved except discarded crop pixels. No color management, privacy scrubbing, time limit or hard process-memory bound. Pixel content and RGB under transparent alpha may contain private information."
        },
    };
    Ok(Processed {
        metadata,
        bytes: output,
    })
}
/// Explicit PNG-only route. Opens once under Policy and never publishes files.
/// The optional CLI publishes separately through the existing no-replace publisher.
pub(crate) fn read_png(policy: &Policy, path: &Path) -> Result<Vec<u8>, Error> {
    let file = policy.open(path)?;
    let limit = policy.max_bytes.min(embedded_image::MAX_IMAGE_BYTES as u64);
    if file.metadata().map_err(Error::io)?.len() > limit {
        return Err(budget());
    }
    let mut input = Vec::new();
    file.take(limit + 1).read_to_end(&mut input).map_err(|e| {
        if e.kind() == io::ErrorKind::OutOfMemory {
            budget()
        } else {
            Error::io(e)
        }
    })?;
    if input.len() as u64 > limit {
        return Err(budget());
    }
    Ok(input)
}
/// Explicit PNG-only processing; reads under Policy, does not publish.
pub fn process_png(policy: &Policy, path: &Path, operation: Operation) -> Result<Processed, Error> {
    process_bytes(&read_png(policy, path)?, operation)
}
#[derive(Debug, Serialize)]
pub struct Info {
    pub format: &'static str,
    pub width: u32,
    pub height: u32,
    pub channels: usize,
    pub bit_depth: u8,
    pub input_color_type: u8,
    pub decoded_channels: usize,
    pub input_bytes: usize,
    pub image_decoded: bool,
    pub sanitized: bool,
}
/// Reads and decodes the same narrow subset; no output encoding or publication.
pub fn info_png(policy: &Policy, path: &Path) -> Result<Info, Error> {
    let input = read_png(policy, path)?;
    let dimensions = admit_compatible(&input)?;
    let pixels = decode(&input, dimensions)?;
    Ok(Info {
        format: "png",
        width: pixels.width,
        height: pixels.height,
        channels: match input[25] {
            0 | 3 => 1,
            2 => 3,
            4 => 2,
            6 => 4,
            _ => unreachable!(),
        },
        bit_depth: input[24],
        input_color_type: input[25],
        decoded_channels: pixels.channels,
        input_bytes: input.len(),
        image_decoded: true,
        sanitized: false,
    })
}
/// Report shared with the existing CLI publication protocol.
pub fn processing_report(path: &Path, result: &Result<Processed, Error>) -> crate::Report {
    let mut report = crate::Report::new(path);
    report.engine = "fileforge-png-processing";
    report.fidelity = "stored_pixel_samples";
    report.requested_target = Some("png".into());
    match result {
        Ok(processed) => {
            report.input.detected_format = Some(crate::Format::Png);
            report.input.size_bytes = Some(processed.metadata.input_bytes as u64);
            report.input.bytes_probed = processed.metadata.input_bytes;
            let retained = u64::from(processed.metadata.output_width)
                * u64::from(processed.metadata.output_height);
            let original = u64::from(processed.metadata.input_width)
                * u64::from(processed.metadata.input_height);
            if processed
                .metadata
                .resize
                .as_ref()
                .is_some_and(|r| r.applied)
            {
                report.fidelity = "resampled_stored_pixels";
                report.losses.push(crate::Diagnostic {
                    code: "resize_resampled_pixels".into(),
                    message: "Resize changes the pixel grid and may discard details; no visual equivalence guarantee".into(),
                });
            } else if processed.metadata.resize.is_none() && retained < original {
                report.losses.push(crate::Diagnostic {
                    code: "crop_discarded_pixels".into(),
                    message: format!(
                        "Crop discarded {} stored pixels outside the selected rectangle",
                        original - retained
                    ),
                });
            }
            if processed.metadata.sample_representation_policy != "preserve_sample_representation" {
                if report.fidelity == "stored_pixel_samples" {
                    report.fidelity = "expanded_pixel_samples";
                }
                report.warnings.push(crate::Diagnostic {
                    code: "png_sample_representation_expanded".into(),
                    message: "Grayscale, palette indices and/or transparency keys expanded to RGB/RGBA8 without quantization. Palette entries are represented by pixel colors; unused palette entries and palette ordering are not retained. Color/text/density tags remain preserved. Not original sample-type or file-byte preservation.".into(),
                });
            }
            report.warnings.push(crate::Diagnostic {
                code: "png_processing_limits".into(),
                message: processed.metadata.warning.into(),
            });
        }
        Err(error) => {
            report.status = "failed";
            report.exit_code = error.exit_code;
            report.diagnostics.push(crate::Diagnostic {
                code: error.code.into(),
                message: error.message.clone(),
            });
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Vec<u8> {
        // Trusted ordinary 2x3 RGBA pixels, including partial and zero alpha.
        let pixels = [
            1, 2, 3, 0, 4, 5, 6, 128, 7, 8, 9, 255, 10, 11, 12, 255, 13, 14, 15, 255, 16, 17, 18,
            255,
        ];
        let mut png = Vec::new();
        PngEncoder::new(&mut png)
            .write_image(&pixels, 2, 3, ColorType::Rgba8.into())
            .unwrap();
        png
    }
    fn with_chunk(input: &[u8], kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut chunk = (data.len() as u32).to_be_bytes().to_vec();
        chunk.extend_from_slice(kind);
        chunk.extend_from_slice(data);
        chunk.extend_from_slice(&crc32fast::hash(&chunk[4..]).to_be_bytes());
        let mut out = input.to_vec();
        out.splice(33..33, chunk);
        out
    }
    fn model_sample(
        color: png::ColorType,
        depth: png::BitDepth,
        raw: &[u8],
        transparency: Option<Vec<u8>>,
    ) -> Vec<u8> {
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, 2, 1);
            encoder.set_color(color);
            encoder.set_depth(depth);
            if color == png::ColorType::Indexed {
                encoder.set_palette(vec![7, 19, 211, 91, 28, 5]);
            }
            if let Some(t) = transparency {
                encoder.set_trns(t);
            }
            encoder
                .write_header()
                .unwrap()
                .write_image_data(raw)
                .unwrap();
        }
        bytes
    }
    #[test]
    fn grayscale_palette_and_transparency_expand_without_losing_hidden_samples() {
        use png::{BitDepth::*, ColorType::*};
        for (color, depth, raw, trns, expected) in [
            (
                Grayscale,
                Eight,
                vec![7, 99],
                None,
                vec![7, 7, 7, 99, 99, 99],
            ),
            (
                GrayscaleAlpha,
                Eight,
                vec![7, 0, 99, 123],
                None,
                vec![7, 7, 7, 0, 99, 99, 99, 123],
            ),
            (
                Grayscale,
                Eight,
                vec![7, 99],
                Some(vec![0, 7]),
                vec![7, 7, 7, 0, 99, 99, 99, 255],
            ),
            (
                Grayscale,
                One,
                vec![0b01000000],
                None,
                vec![0, 0, 0, 255, 255, 255],
            ),
            (
                Grayscale,
                Two,
                vec![0b01100000],
                None,
                vec![85, 85, 85, 170, 170, 170],
            ),
            (
                Grayscale,
                Four,
                vec![0x19],
                Some(vec![0, 1]),
                vec![17, 17, 17, 0, 153, 153, 153, 255],
            ),
            (
                Indexed,
                One,
                vec![0b01000000],
                Some(vec![0, 123]),
                vec![7, 19, 211, 0, 91, 28, 5, 123],
            ),
            (
                Indexed,
                Two,
                vec![0b00010000],
                Some(vec![0]),
                vec![7, 19, 211, 0, 91, 28, 5, 255],
            ),
            (Indexed, Four, vec![0x01], None, vec![7, 19, 211, 91, 28, 5]),
            (
                Indexed,
                Eight,
                vec![0, 1],
                Some(vec![0, 123]),
                vec![7, 19, 211, 0, 91, 28, 5, 123],
            ),
        ] {
            let input = model_sample(color, depth, &raw, trns);
            assert!(admit(&input).is_err(), "cross-format stays strict");
            assert_eq!(decode(&input, (2, 1)).unwrap().bytes, expected);
            for operation in [
                Operation::Reencode,
                Operation::Rotate180,
                Operation::Optimize { effort: 0 },
            ] {
                let output = process_bytes(&input, operation).unwrap();
                let actual = decode(&output.bytes, (2, 1)).unwrap();
                let mut wanted = expected.clone();
                if matches!(operation, Operation::Rotate180) {
                    let n = wanted.len() / 2;
                    wanted.rotate_left(n);
                }
                assert_eq!(actual.bytes, wanted);
                if matches!(operation, Operation::Optimize { .. }) {
                    assert_eq!(
                        native_samples(&output.bytes).unwrap(),
                        native_samples(&input).unwrap()
                    );
                    assert_eq!(output.bytes[24..26], input[24..26]);
                    assert!(output.bytes.len() <= input.len());
                } else {
                    assert!(!output.metadata.color_type_preserved);
                    assert_eq!(output.metadata.output_bit_depth, 8);
                    assert!(processing_report(Path::new("input.png"), &Ok(output))
                        .warnings
                        .iter()
                        .any(|d| d.code == "png_sample_representation_expanded"));
                }
            }
        }
    }
    #[test]
    fn optimizer_preserves_trailing_opaque_transparency_and_duplicate_indices() {
        let input = model_sample(
            png::ColorType::Indexed,
            png::BitDepth::Eight,
            &[0, 1],
            Some(vec![0, 255]),
        );
        let output = process_bytes(&input, Operation::Optimize { effort: 0 }).unwrap();
        assert_eq!(
            chunks(&input)
                .filter(|c| &c[4..8] == b"tRNS")
                .collect::<Vec<_>>(),
            chunks(&output.bytes)
                .filter(|c| &c[4..8] == b"tRNS")
                .collect::<Vec<_>>()
        );
        let mut duplicate =
            model_sample(png::ColorType::Indexed, png::BitDepth::Eight, &[1, 0], None);
        let pos = 33;
        duplicate[pos + 11..pos + 14].copy_from_slice(&[7, 19, 211]);
        let crc = crc32fast::hash(&duplicate[pos + 4..pos + 14]);
        duplicate[pos + 14..pos + 18].copy_from_slice(&crc.to_be_bytes());
        let output = process_bytes(&duplicate, Operation::Optimize { effort: 0 }).unwrap();
        assert_eq!(native_samples(&output.bytes).unwrap(), vec![1, 0]);
    }
    #[test]
    fn expanded_models_retain_tags_and_use_existing_resize_policy() {
        let input = with_chunk(
            &with_chunk(
                &model_sample(
                    png::ColorType::GrayscaleAlpha,
                    png::BitDepth::Eight,
                    &[7, 0, 99, 128],
                    None,
                ),
                b"tEXt",
                b"Author\0Ordinary fixture",
            ),
            b"gAMA",
            &50000u32.to_be_bytes(),
        );
        let reencoded = process_bytes(&input, Operation::Reencode).unwrap();
        assert_eq!(
            retained_metadata(&input, Operation::Reencode),
            retained_metadata(&reencoded.bytes, Operation::Reencode)
        );
        let op = Operation::Resize {
            algorithm: ResizeAlgorithm::Lanczos3,
            max_width: 1,
            max_height: 1,
            allow_upscale: false,
        };
        assert_eq!(
            process_bytes(&input, op).err().unwrap().code,
            "unsupported_png_color_resize"
        );
        let input = model_sample(
            png::ColorType::GrayscaleAlpha,
            png::BitDepth::Eight,
            &[7, 0, 99, 128],
            None,
        );
        let rgb = process_bytes(&input, Operation::Reencode).unwrap();
        assert_eq!(
            process_bytes(&input, op).unwrap().bytes,
            process_bytes(&rgb.bytes, op).unwrap().bytes
        );
    }
    #[test]
    fn ordinary_metadata_is_retained_with_reentry_and_density_rotation() {
        let input = with_chunk(
            &with_chunk(
                &with_chunk(&sample(), b"tEXt", b"Author\0Private Person"),
                b"pHYs",
                &[0, 0, 11, 19, 0, 0, 22, 38, 1],
            ),
            b"sRGB",
            &[0],
        );
        assert!(
            admit(&input).is_err(),
            "cross-format admission stays strict"
        );
        for op in [
            Operation::Reencode,
            Operation::Optimize { effort: 0 },
            Operation::Rotate90,
            Operation::Rotate270,
            Operation::Rotate180,
            Operation::Crop {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            },
            resize_op(ResizeAlgorithm::Lanczos3, 1, 1, false),
            resize_op(ResizeAlgorithm::Nearest, 1, 1, false),
        ] {
            let output = process_bytes(&input, op).unwrap();
            assert_eq!(
                retained_metadata(&output.bytes, Operation::Reencode),
                retained_metadata(&input, op)
            );
            assert!(!output.metadata.sanitized);
            process_bytes(&output.bytes, Operation::Reencode).unwrap();
        }
    }
    #[test]
    fn gamma_only_refuses_actual_lanczos_but_not_noop_or_nearest() {
        let input = with_chunk(&sample(), b"gAMA", &45455u32.to_be_bytes());
        assert_eq!(
            process_bytes(&input, resize_op(ResizeAlgorithm::Lanczos3, 1, 1, false))
                .err()
                .unwrap()
                .code,
            "unsupported_png_color_resize"
        );
        process_bytes(&input, resize_op(ResizeAlgorithm::Lanczos3, 20, 20, false)).unwrap();
        process_bytes(&input, resize_op(ResizeAlgorithm::Nearest, 1, 1, false)).unwrap();
        process_bytes(&input, Operation::Reencode).unwrap();
    }
    #[test]
    fn srgb_companion_tags_are_canonical_and_warnings_disclose_retained_text() {
        let chroma: Vec<u8> = [31270u32, 32900, 64000, 33000, 30000, 60000, 15000, 6000]
            .iter()
            .flat_map(|v| v.to_be_bytes())
            .collect();
        let input = with_chunk(
            &with_chunk(
                &with_chunk(
                    &with_chunk(&sample(), b"tEXt", b"Author\0Example"),
                    b"cHRM",
                    &chroma,
                ),
                b"gAMA",
                &45455u32.to_be_bytes(),
            ),
            b"sRGB",
            &[0],
        );
        for op in [
            Operation::Reencode,
            Operation::Rotate90,
            Operation::Crop {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            },
            resize_op(ResizeAlgorithm::Lanczos3, 1, 1, false),
            resize_op(ResizeAlgorithm::Lanczos3, 20, 20, false),
        ] {
            let out = process_bytes(&input, op).unwrap();
            assert!(out
                .metadata
                .warning
                .contains("tEXt metadata is retained and may contain private information"));
            assert_eq!(
                retained_metadata(&out.bytes, Operation::Reencode),
                retained_metadata(&input, op)
            );
        }
        for bad in [
            with_chunk(
                &with_chunk(&sample(), b"gAMA", &100000u32.to_be_bytes()),
                b"sRGB",
                &[0],
            ),
            with_chunk(&with_chunk(&sample(), b"cHRM", &[0; 32]), b"sRGB", &[0]),
        ] {
            assert_eq!(
                admit_compatible(&bad).unwrap_err().code,
                "conflicting_png_color_tags"
            );
        }
    }
    fn labels(p: &Processed) -> Vec<u8> {
        let d = decode(
            &p.bytes,
            (p.metadata.output_width, p.metadata.output_height),
        )
        .unwrap();
        d.bytes.iter().step_by(4).copied().collect()
    }
    fn resize_op(algorithm: ResizeAlgorithm, w: u32, h: u32, upscale: bool) -> Operation {
        Operation::Resize {
            algorithm,
            max_width: w,
            max_height: h,
            allow_upscale: upscale,
        }
    }
    #[test]
    fn ordinary_resize_fit_rounding_and_budgets() {
        assert_eq!(resize_dimensions(100, 50, 30, 30, false).unwrap(), (30, 15));
        assert_eq!(resize_dimensions(7, 3, 4, 4, false).unwrap(), (4, 1));
        assert_eq!(resize_dimensions(1, 4096, 1, 1, false).unwrap(), (1, 1));
        assert_eq!(resize_dimensions(2, 3, 20, 20, false).unwrap(), (2, 3));
        assert_eq!(resize_dimensions(2, 3, 20, 20, true).unwrap(), (13, 20));
        assert!(resize_dimensions(2, 3, 0, 1, false).is_err());
        assert!(resize_dimensions(2, 3, u32::MAX, u32::MAX, true).is_err());
        assert_eq!(
            resize_dimensions(2, 3, u32::MAX, u32::MAX, false).unwrap(),
            (2, 3)
        );
        assert!(resize_dimensions(2, 2, 4096, 4096, true).is_err());
    }
    #[test]
    fn ordinary_resize_nearest_and_noop_preserve_selected_rgba() {
        let input = sample();
        let out = process_bytes(&input, resize_op(ResizeAlgorithm::Nearest, 1, 2, false)).unwrap();
        assert_eq!(
            (out.metadata.output_width, out.metadata.output_height),
            (1, 1)
        );
        assert_eq!(decode(&out.bytes, (1, 1)).unwrap().bytes, [10, 11, 12, 255]);
        for algorithm in [ResizeAlgorithm::Nearest, ResizeAlgorithm::Lanczos3] {
            let out = process_bytes(&input, resize_op(algorithm, 20, 20, false)).unwrap();
            assert_eq!(
                decode(&out.bytes, (2, 3)).unwrap().bytes,
                decode(&input, (2, 3)).unwrap().bytes
            );
            let resize = out.metadata.resize.as_ref().unwrap();
            assert!(!resize.applied);
            assert_eq!(
                resize.alpha_policy,
                "preserve_all_input_stored_samples_including_hidden_rgb"
            );
            assert_eq!(resize.coordinate_mapping, "identity");
            assert_eq!(out.metadata.expected_pixels_source, "input_stored_samples");
            assert!(out.metadata.warning.contains("PNG tEXt metadata is retained and may contain private information. Resize was not applied"));
            assert!(!out.metadata.warning.contains("zeros RGB"));
            assert!(processing_report(Path::new("sample.png"), &Ok(out))
                .losses
                .is_empty());
        }
    }
    #[test]
    fn ordinary_resize_lanczos_linear_light_and_premultiplied_alpha() {
        for (data, expected) in [
            (
                vec![0, 0, 0, 255, 255, 255, 255, 255],
                vec![188, 188, 188, 255],
            ),
            (vec![255, 0, 0, 0, 0, 0, 255, 255], vec![0, 0, 255, 128]),
            (vec![255, 0, 0, 0, 0, 255, 0, 0], vec![0, 0, 0, 0]),
        ] {
            let mut input = Vec::new();
            PngEncoder::new(&mut input)
                .write_image(&data, 2, 1, ColorType::Rgba8.into())
                .unwrap();
            let out =
                process_bytes(&input, resize_op(ResizeAlgorithm::Lanczos3, 1, 1, false)).unwrap();
            assert_eq!(decode(&out.bytes, (1, 1)).unwrap().bytes, expected);
            assert!(out.metadata.resize.as_ref().unwrap().applied);
            assert!(out
                .metadata
                .resize
                .as_ref()
                .unwrap()
                .alpha_policy
                .ends_with("zero_hidden_rgb"));
            assert!(out.metadata.warning.contains("zeros RGB"));
            assert_eq!(
                out.metadata.expected_pixels_source,
                "resampled_stored_samples"
            );
            let report = processing_report(Path::new("ordinary.png"), &Ok(out));
            assert_eq!(report.fidelity, "resampled_stored_pixels");
            assert_eq!(report.losses[0].code, "resize_resampled_pixels");
        }
        let mut input = Vec::new();
        PngEncoder::new(&mut input)
            .write_image(&[40, 80, 120, 40, 80, 120], 2, 1, ColorType::Rgb8.into())
            .unwrap();
        let out = process_bytes(&input, resize_op(ResizeAlgorithm::Lanczos3, 1, 1, false)).unwrap();
        assert_eq!(decode(&out.bytes, (1, 1)).unwrap().bytes, [40, 80, 120]);
        let optimized = process_bytes(&out.bytes, Operation::Optimize { effort: 0 }).unwrap();
        assert!(optimized.bytes.len() <= out.bytes.len());
    }
    #[test]
    fn ordinary_optimization_preserves_rgb_rgba_and_hidden_samples() {
        for color in [ColorType::Rgb8, ColorType::Rgba8] {
            let mut pixels = Vec::new();
            for y in 0..32u8 {
                for x in 0..64u8 {
                    pixels.extend_from_slice(&[x, y, x.wrapping_mul(y)]);
                    if color == ColorType::Rgba8 {
                        pixels.push(if x < 32 { 0 } else { 128 });
                    }
                }
            }
            let mut input = Vec::new();
            PngEncoder::new_with_quality(&mut input, CompressionType::Fast, FilterType::Adaptive)
                .write_image(&pixels, 64, 32, color.into())
                .unwrap();
            for effort in [0, 2, 6] {
                let out = process_bytes(&input, Operation::Optimize { effort }).unwrap();
                assert!(out.bytes.len() <= input.len());
                assert!(out.metadata.bytes_saved >= 0);
                assert_eq!(out.metadata.changed, out.bytes != input);
                assert_eq!(admit(&out.bytes).unwrap(), (64, 32));
                let decoded = decode(&out.bytes, (64, 32)).unwrap();
                assert_eq!(decoded.bytes, pixels);
                assert_eq!(decoded.color, color);
                assert!(out.metadata.output_matches_expected_pixels);
                assert_eq!(out.metadata.expected_pixels_source, "input_stored_samples");
                assert!(out.metadata.color_type_preserved);
                assert!(!out.metadata.sanitized);
                let optimization = out.metadata.optimization.as_ref().unwrap();
                assert_eq!(optimization.effort, effort);
                assert!(optimization.no_larger_than_input);
                assert!(!optimization.hard_memory_or_time_bound);
                assert_eq!(out.metadata.output_sha256, crate::sha256_bytes(&out.bytes));
                let again = process_bytes(&out.bytes, Operation::Optimize { effort }).unwrap();
                assert!(again.bytes.len() <= out.bytes.len());
                assert_eq!(decode(&again.bytes, (64, 32)).unwrap().bytes, pixels);
                if again.bytes.len() == out.bytes.len() {
                    assert_eq!(again.bytes, out.bytes);
                    assert!(!again.metadata.changed);
                }
            }
        }
    }
    #[test]
    fn ordinary_pixel_verification_reports_the_actual_comparison_reference() {
        let input = sample();
        let original = decode(&input, (2, 3)).unwrap();
        for operation in [
            Operation::Reencode,
            Operation::Optimize { effort: 2 },
            Operation::Rotate90,
            Operation::Rotate180,
            Operation::Rotate270,
            Operation::Crop {
                x: 0,
                y: 0,
                width: 1,
                height: 2,
            },
        ] {
            let out = process_bytes(&input, operation).unwrap();
            assert!(out.metadata.output_matches_expected_pixels);
            let expected = transform(decode(&input, (2, 3)).unwrap(), operation).unwrap();
            let actual = decode(&out.bytes, (expected.width, expected.height)).unwrap();
            assert_eq!(actual.bytes, expected.bytes);
            let identity = matches!(operation, Operation::Reencode | Operation::Optimize { .. });
            assert_eq!(
                out.metadata.expected_pixels_source,
                if identity {
                    "input_stored_samples"
                } else {
                    "transformed_stored_samples"
                }
            );
            if identity {
                assert_eq!(actual.bytes, original.bytes);
            } else {
                // This ordinary asymmetric fixture proves a successful pixel
                // verification does not assert equality with the input image.
                assert_ne!(actual.bytes, original.bytes);
            }
        }
    }
    #[test]
    fn ordinary_tiny_optimization_never_grows_and_validates_effort() {
        let input = sample();
        let first = process_bytes(&input, Operation::Optimize { effort: 2 }).unwrap();
        let second = process_bytes(&first.bytes, Operation::Optimize { effort: 2 }).unwrap();
        assert!(first.bytes.len() <= input.len());
        assert_eq!(first.bytes, second.bytes);
        assert!(!second.metadata.changed);
        assert_eq!(second.metadata.bytes_saved, 0);
        assert_eq!(
            process_bytes(&input, Operation::Optimize { effort: 7 })
                .err()
                .unwrap()
                .code,
            "invalid_image_effort"
        );
        let reencoded = process_bytes(&input, Operation::Reencode).unwrap();
        assert!(reencoded.metadata.optimization.is_none());
    }
    #[test]
    fn ordinary_reencode_preserves_all_channels() {
        let input = sample();
        let result = process_bytes(&input, Operation::Reencode).unwrap();
        assert_eq!(
            decode(&input, (2, 3)).unwrap().bytes,
            decode(&result.bytes, (2, 3)).unwrap().bytes
        );
        assert!(result.metadata.image_decoded);
        assert!(!result.metadata.sanitized);
        assert_eq!(
            result.metadata.output_sha256,
            crate::sha256_bytes(&result.bytes)
        );
        assert_eq!(
            result.metadata.bytes_saved,
            input.len() as i64 - result.bytes.len() as i64
        );
    }
    #[test]
    fn ordinary_clockwise_rotations_and_crop() {
        let input = sample();
        assert_eq!(
            labels(&process_bytes(&input, Operation::Rotate90).unwrap()),
            [13, 7, 1, 16, 10, 4]
        );
        assert_eq!(
            labels(&process_bytes(&input, Operation::Rotate180).unwrap()),
            [16, 13, 10, 7, 4, 1]
        );
        assert_eq!(
            labels(&process_bytes(&input, Operation::Rotate270).unwrap()),
            [4, 10, 16, 1, 7, 13]
        );
        assert_eq!(
            labels(
                &process_bytes(
                    &input,
                    Operation::Crop {
                        x: 1,
                        y: 1,
                        width: 1,
                        height: 2
                    }
                )
                .unwrap()
            ),
            [10, 16]
        );
    }
    #[test]
    fn crop_bounds_and_output_writer_are_checked() {
        for op in [
            Operation::Crop {
                x: 0,
                y: 0,
                width: 0,
                height: 1,
            },
            Operation::Crop {
                x: u32::MAX,
                y: 0,
                width: 2,
                height: 1,
            },
        ] {
            assert!(process_bytes(&sample(), op).is_err());
        }
        let mut w = BoundedWriter {
            bytes: Vec::new(),
            limit: 2,
            exceeded: false,
        };
        w.write_all(&[1, 2]).unwrap();
        assert!(w.write_all(&[3]).is_err());
        assert_eq!(w.bytes, [1, 2]);
    }
    #[test]
    fn codec_resource_errors_keep_security_classification() {
        use image::error::{LimitError, LimitErrorKind};
        let e =
            image::ImageError::Limits(LimitError::from_kind(LimitErrorKind::InsufficientMemory));
        assert_eq!(codec(e).exit_code, 4);
        let e = image::ImageError::IoError(io::Error::new(io::ErrorKind::OutOfMemory, "test"));
        assert_eq!(codec(e).exit_code, 4);
    }
    #[test]
    fn ordinary_rgb_is_supported() {
        let mut input = Vec::new();
        PngEncoder::new(&mut input)
            .write_image(&[10, 20, 30], 1, 1, ColorType::Rgb8.into())
            .unwrap();
        let out = process_bytes(&input, Operation::Rotate90).unwrap();
        assert_eq!(decode(&out.bytes, (1, 1)).unwrap().bytes, [10, 20, 30]);
    }
    #[test]
    fn ordinary_outputs_can_be_processed_again() {
        let input = sample();
        for operation in [
            Operation::Reencode,
            Operation::Rotate90,
            Operation::Rotate180,
            Operation::Rotate270,
            Operation::Crop {
                x: 0,
                y: 0,
                width: 1,
                height: 2,
            },
        ] {
            let first = process_bytes(&input, operation).unwrap();
            let dimensions = (first.metadata.output_width, first.metadata.output_height);
            assert_eq!(admit(&first.bytes).unwrap(), dimensions);
            let second = process_bytes(&first.bytes, Operation::Reencode).unwrap();
            assert_eq!(
                decode(&first.bytes, dimensions).unwrap().bytes,
                decode(&second.bytes, dimensions).unwrap().bytes
            );
        }
        let rotated = process_bytes(&input, Operation::Rotate90).unwrap();
        let restored = process_bytes(&rotated.bytes, Operation::Rotate270).unwrap();
        assert_eq!(
            decode(&input, (2, 3)).unwrap().bytes,
            decode(&restored.bytes, (2, 3)).unwrap().bytes
        );
    }
    #[test]
    fn policy_limit_and_no_publication() {
        let root = tempfile::tempdir().unwrap();
        let input = sample();
        std::fs::write(root.path().join("sample.png"), &input).unwrap();
        let p = Policy::new(root.path(), input.len() as u64).unwrap();
        assert!(process_png(&p, Path::new("sample.png"), Operation::Reencode).is_ok());
        assert_eq!(
            std::fs::read(root.path().join("sample.png")).unwrap(),
            input
        );
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
        let p = Policy::new(root.path(), 1).unwrap();
        assert!(process_png(&p, Path::new("sample.png"), Operation::Reencode).is_err());
        assert!(process_png(&p, Path::new("../sample.png"), Operation::Reencode).is_err());
    }
}

#[cfg(test)]
mod lazy_lanczos_tests {
    use super::*;

    #[test]
    fn lazy_matches_materialized_exactly() {
        for channels in [3, 4] {
            // Include identity, narrow images, severe reduction, upsampling,
            // odd dimensions and sizes crossing common vector lane widths.
            for (w, h, ow, oh) in [
                (1, 1, 1, 1),
                (1, 257, 1, 7),
                (257, 1, 7, 1),
                (31, 19, 13, 7),
                (63, 65, 1, 1),
                (5, 7, 41, 29),
                (256, 256, 127, 127),
                (1024, 768, 320, 240),
            ] {
                for pattern in 0..3 {
                    let mut seed = 0x12345678u32;
                    let bytes: Vec<u8> = (0..w * h * channels)
                        .map(|i| {
                            seed ^= seed << 13;
                            seed ^= seed >> 17;
                            seed ^= seed << 5;
                            match pattern {
                                0 => seed as u8,
                                1 if channels == 4 && i % 4 == 3 => {
                                    [0, 1, 127, 254, 255][(i / 4) % 5]
                                }
                                1 => (i % 256) as u8,
                                _ => {
                                    if (i / channels) % 2 == 0 {
                                        0
                                    } else {
                                        255
                                    }
                                }
                            }
                        })
                        .collect();
                    let source = || Pixels {
                        width: w as u32,
                        height: h as u32,
                        channels,
                        color: if channels == 4 {
                            ColorType::Rgba8
                        } else {
                            ColorType::Rgb8
                        },
                        bytes: bytes.clone(),
                    };
                    let actual = lanczos(source(), ow, oh).unwrap();
                    let expected = lanczos_materialized_reference(source(), ow, oh).unwrap();
                    assert_eq!(
                        actual.bytes, expected.bytes,
                        "channels={channels}, {w}x{h}->{ow}x{oh}, pattern={pattern}"
                    );
                }
            }
        }
    }

    #[test]
    fn lookup_matches_transfer_for_all_samples_and_alpha() {
        use image::GenericImageView;
        let src = Pixels {
            width: 256,
            height: 256,
            channels: 4,
            color: ColorType::Rgba8,
            bytes: (0..256)
                .flat_map(|a| (0..256).flat_map(move |v| [v as u8, v as u8, v as u8, a as u8]))
                .collect(),
        };
        let view = LinearView {
            src: &src,
            lut: std::array::from_fn(|i| linear(i as u8)),
        };
        for a in 0..256 {
            for v in 0..256 {
                let px = view.get_pixel(v, a);
                let alpha = a as f32 / 255.0;
                assert_eq!(
                    px.0,
                    [
                        linear(v as u8) * alpha,
                        linear(v as u8) * alpha,
                        linear(v as u8) * alpha,
                        alpha
                    ]
                );
            }
        }
    }
}
