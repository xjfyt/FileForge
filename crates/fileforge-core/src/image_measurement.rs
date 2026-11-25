//! Bounded pixel measurements over admitted still images and first GIF frames.
use crate::{image_processing as png, jpeg_processing as jpeg, webp_processing as webp};
use crate::{sha256_bytes, Diagnostic, Error, Format, Policy, Report};
use image::{
    codecs::{bmp::BmpDecoder, gif::GifDecoder, png::PngEncoder},
    imageops, ColorType, ImageDecoder, ImageEncoder, ImageError, Limits, RgbImage,
};
use serde::Serialize;
use std::{cmp::Reverse, io::Cursor, path::Path};

pub const MAX_GRID: u32 = 32;
pub const MAX_RESULTS: u32 = MAX_GRID * MAX_GRID;
pub const MAX_CROP_SCALE: u32 = 8;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceFormat {
    Png,
    Jpeg,
    Webp,
    Bmp,
    Gif,
}

#[derive(Clone, Copy)]
pub struct Source<'a> {
    pub path: &'a Path,
    pub format: SourceFormat,
}

#[derive(Serialize)]
pub struct ImageFacts {
    pub format: SourceFormat,
    pub width: u32,
    pub height: u32,
    pub input_bytes: usize,
    pub sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame_selection: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frames_decoded: Option<u32>,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Region {
    pub x1: u32,
    pub y1: u32,
    pub x2: u32,
    pub y2: u32,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct CropRegion {
    pub x1: i64,
    pub y1: i64,
    pub x2: i64,
    pub y2: i64,
}

#[derive(Serialize)]
pub struct MeasuredCrop {
    pub image: ImageFacts,
    pub requested_region: CropRegion,
    pub applied_region: Region,
    pub clamped: bool,
    pub scale: u32,
    pub width: u32,
    pub height: u32,
    #[serde(skip)]
    pub png: Vec<u8>,
}

#[derive(Serialize)]
pub struct DifferenceRegion {
    pub region: Region,
    pub difference_pct: f64,
}

pub struct DiffOptions {
    pub grid: u32,
    pub top: u32,
    pub resize_rebuilt: bool,
    pub include_heatmap: bool,
}

#[derive(Serialize)]
pub struct Difference {
    pub original: ImageFacts,
    pub rebuilt: ImageFacts,
    pub overall_difference_pct: f64,
    pub scaled: bool,
    pub grid_columns: u32,
    pub grid_rows: u32,
    pub worst_regions: Vec<DifferenceRegion>,
    #[serde(skip)]
    pub heatmap: Option<Vec<u8>>,
}

#[derive(Serialize)]
pub struct DominantColor {
    pub hex: String,
    pub pixels: u32,
    pub percentage: f64,
}

#[derive(Serialize)]
pub struct DominantColors {
    pub image: ImageFacts,
    pub region: Region,
    pub sampled_pixels: u32,
    pub colors: Vec<DominantColor>,
}

fn invalid(code: &'static str, message: &str) -> Error {
    Error {
        code,
        message: message.into(),
        exit_code: 2,
    }
}

fn decoder_error(code: &'static str, error: ImageError) -> Error {
    if matches!(error, ImageError::Limits(_)) {
        Error::security("Image decoder exceeded its measurement limits")
    } else {
        invalid(
            code,
            "Unable to decode the requested measurement image format",
        )
    }
}

fn decode_bounded(
    mut decoder: impl ImageDecoder,
    code: &'static str,
) -> Result<png::Pixels, Error> {
    let (width, height) = decoder.dimensions();
    png::dimensions(width, height)?;
    let color = decoder.color_type();
    let channels = match color {
        ColorType::Rgb8 => 3,
        ColorType::Rgba8 => 4,
        _ => {
            return Err(invalid(
                code,
                "Unsupported measurement image sample representation",
            ))
        }
    };
    let mut limits = Limits::default();
    limits.max_image_width = Some(png::MAX_SIDE);
    limits.max_image_height = Some(png::MAX_SIDE);
    limits.max_alloc = Some(8 * png::MAX_PIXELS);
    decoder
        .set_limits(limits)
        .map_err(|error| decoder_error(code, error))?;
    let mut bytes = png::allocate(width as usize * height as usize * channels)?;
    decoder
        .read_image(&mut bytes)
        .map_err(|error| decoder_error(code, error))?;
    Ok(png::Pixels {
        width,
        height,
        channels,
        color,
        bytes,
    })
}

fn admit_gif_first_frame(bytes: &[u8]) -> Result<(), Error> {
    let malformed = || {
        invalid(
            "invalid_gif",
            "Invalid GIF canvas or first image descriptor",
        )
    };
    if !bytes.starts_with(b"GIF87a") && !bytes.starts_with(b"GIF89a") {
        return Err(malformed());
    }
    let header = bytes.get(..13).ok_or_else(malformed)?;
    let u16le = |bytes: &[u8]| u32::from(u16::from_le_bytes([bytes[0], bytes[1]]));
    let (width, height) = (u16le(&header[6..8]), u16le(&header[8..10]));
    png::dimensions(width, height)?;
    let palette = if header[10] & 0x80 == 0 {
        0
    } else {
        3 << ((header[10] & 7) + 1)
    };
    let mut rest = bytes.get(13 + palette..).ok_or_else(malformed)?;
    loop {
        match rest.first() {
            Some(0x2c) => {
                let descriptor = rest.get(..10).ok_or_else(malformed)?;
                let left = u16le(&descriptor[1..3]);
                let top = u16le(&descriptor[3..5]);
                let frame_width = u16le(&descriptor[5..7]);
                let frame_height = u16le(&descriptor[7..9]);
                png::dimensions(frame_width, frame_height)?;
                if left + frame_width > width || top + frame_height > height {
                    return Err(malformed());
                }
                return Ok(());
            }
            Some(0x21) => {
                rest = rest.get(2..).ok_or_else(malformed)?;
                loop {
                    let length = usize::from(*rest.first().ok_or_else(malformed)?);
                    rest = rest.get(length + 1..).ok_or_else(malformed)?;
                    if length == 0 {
                        break;
                    }
                }
            }
            Some(0) => rest = &rest[1..],
            _ => return Err(malformed()),
        }
    }
}

fn load(policy: &Policy, source: Source<'_>) -> Result<(RgbImage, ImageFacts), Error> {
    let bytes = png::read_png(policy, source.path)?;
    let pixels = match source.format {
        SourceFormat::Png => {
            let (size, _) = png::admit_transcode_common(&bytes)?;
            png::decode(&bytes, size)?
        }
        SourceFormat::Jpeg => jpeg::decode_for_measurement(&bytes)?,
        SourceFormat::Webp => {
            let (width, height) = webp::source_dimensions(&bytes)?;
            png::dimensions(width, height)?;
            webp::decode(&bytes)?
        }
        SourceFormat::Bmp => {
            let decoder = BmpDecoder::new(Cursor::new(&bytes))
                .map_err(|error| decoder_error("invalid_bmp", error))?;
            decode_bounded(decoder, "invalid_bmp")?
        }
        SourceFormat::Gif => {
            admit_gif_first_frame(&bytes)?;
            let decoder = GifDecoder::new(Cursor::new(&bytes))
                .map_err(|error| decoder_error("invalid_gif", error))?;
            decode_bounded(decoder, "invalid_gif")?
        }
    };
    let facts = ImageFacts {
        format: source.format,
        width: pixels.width,
        height: pixels.height,
        input_bytes: bytes.len(),
        sha256: sha256_bytes(&bytes),
        frame_selection: (source.format == SourceFormat::Gif).then_some("first_frame_only"),
        frames_decoded: (source.format == SourceFormat::Gif).then_some(1),
    };
    let rgb = if pixels.channels == 3 {
        pixels.bytes
    } else {
        let mut rgb = png::allocate(pixels.width as usize * pixels.height as usize * 3)?;
        for (source, target) in pixels
            .bytes
            .as_chunks::<4>()
            .0
            .iter()
            .zip(rgb.as_chunks_mut::<3>().0)
        {
            let alpha = u32::from(source[3]);
            for (dst, &sample) in target.iter_mut().zip(source) {
                *dst = ((u32::from(sample) * alpha + 255 * (255 - alpha) + 127) / 255) as u8;
            }
        }
        rgb
    };
    let image = RgbImage::from_raw(pixels.width, pixels.height, rgb).ok_or_else(|| {
        Error::security("Decoded image sample count does not match its dimensions")
    })?;
    Ok((image, facts))
}

fn pct(numerator: u64, denominator: u64) -> f64 {
    let hundredths = (numerator * 10_000 + denominator / 2) / denominator;
    hundredths as f64 / 100.0
}

fn encode_png(samples: &[u8], width: u32, height: u32, artifact: &str) -> Result<Vec<u8>, Error> {
    let mut writer = png::BoundedWriter {
        bytes: Vec::new(),
        limit: png::MAX_OUTPUT_BYTES,
        exceeded: false,
    };
    PngEncoder::new(&mut writer)
        .write_image(samples, width, height, ColorType::Rgb8.into())
        .map_err(|error| {
            if writer.exceeded {
                Error::security(format!("{artifact} exceeds the PNG output byte budget"))
            } else {
                Error::io(std::io::Error::other(error))
            }
        })?;
    Ok(writer.bytes)
}

/// Crop normalized RGB samples, clipping a partly out-of-bounds rectangle.
pub fn measure_crop(
    policy: &Policy,
    source: Source<'_>,
    requested_region: CropRegion,
    scale: u32,
) -> Result<MeasuredCrop, Error> {
    if !(1..=MAX_CROP_SCALE).contains(&scale) {
        return Err(invalid("invalid_arguments", "Scale must be from 1 to 8"));
    }
    let CropRegion { x1, y1, x2, y2 } = requested_region;
    if x1 >= x2 || y1 >= y2 {
        return Err(invalid(
            "invalid_arguments",
            "The crop region must be non-empty",
        ));
    }
    let (image, facts) = load(policy, source)?;
    let clamp = |value: i64, edge: u32| value.clamp(0, i64::from(edge)) as u32;
    let applied_region = Region {
        x1: clamp(x1, facts.width),
        y1: clamp(y1, facts.height),
        x2: clamp(x2, facts.width),
        y2: clamp(y2, facts.height),
    };
    let Region {
        x1: left,
        y1: top,
        x2: right,
        y2: bottom,
    } = applied_region;
    if left == right || top == bottom {
        return Err(invalid(
            "image_region_out_of_bounds",
            "The crop region does not intersect the oriented image",
        ));
    }
    let crop_width = right - left;
    let crop_height = bottom - top;
    let width = crop_width * scale;
    let height = crop_height * scale;
    png::dimensions(width, height)?;
    let cropped = imageops::crop_imm(&image, left, top, crop_width, crop_height).to_image();
    let cropped = if scale == 1 {
        cropped
    } else {
        imageops::resize(&cropped, width, height, imageops::FilterType::Triangle)
    };
    let png = encode_png(cropped.as_raw(), width, height, "Crop")?;
    Ok(MeasuredCrop {
        image: facts,
        requested_region,
        applied_region,
        clamped: (x1, y1, x2, y2)
            != (
                i64::from(left),
                i64::from(top),
                i64::from(right),
                i64::from(bottom),
            ),
        scale,
        width,
        height,
        png,
    })
}

/// Compare normalized RGB samples. Mismatched dimensions require explicit resizing.
pub fn pixel_diff(
    policy: &Policy,
    original: Source<'_>,
    rebuilt: Source<'_>,
    options: DiffOptions,
) -> Result<Difference, Error> {
    if !(1..=MAX_GRID).contains(&options.grid) {
        return Err(invalid("invalid_arguments", "Grid must be from 1 to 32"));
    }
    check_top(options.top)?;
    let (original_image, original) = load(policy, original)?;
    let (rebuilt_image, rebuilt) = load(policy, rebuilt)?;
    let (width, height) = original_image.dimensions();
    let scaled = original_image.dimensions() != rebuilt_image.dimensions();
    if scaled && !options.resize_rebuilt {
        return Err(invalid(
            "image_dimension_mismatch",
            "Oriented image dimensions differ; request explicit resampling to continue",
        ));
    }
    let rebuilt_image = if scaled {
        // The triangle filter allocates a float image for its vertical pass.
        // Independent axis limits alone leave pathological aspect ratios expensive.
        if u64::from(rebuilt_image.width()) * u64::from(height) > png::MAX_PIXELS {
            return Err(Error::security(
                "Resampling intermediate exceeds the pixel budget; crop or resize the sources first",
            ));
        }
        imageops::resize(
            &rebuilt_image,
            width,
            height,
            imageops::FilterType::Triangle,
        )
    } else {
        rebuilt_image
    };
    let mut heatmap = options
        .include_heatmap
        .then(|| png::allocate(width as usize * height as usize * 3))
        .transpose()?;
    let grid_columns = options.grid.min(width);
    let grid_rows = options.grid.min(height);
    let mut regions = Vec::with_capacity((grid_columns * grid_rows) as usize);
    let mut total = 0;
    for row in 0..grid_rows {
        for column in 0..grid_columns {
            let region = Region {
                x1: column * width / grid_columns,
                x2: (column + 1) * width / grid_columns,
                y1: row * height / grid_rows,
                y2: (row + 1) * height / grid_rows,
            };
            let mut sum = 0u64;
            for y in region.y1..region.y2 {
                for x in region.x1..region.x2 {
                    let [r, g, b] = original_image.get_pixel(x, y).0;
                    let [rr, rg, rb] = rebuilt_image.get_pixel(x, y).0;
                    let difference = (u32::from(r.abs_diff(rr))
                        + u32::from(g.abs_diff(rg))
                        + u32::from(b.abs_diff(rb)))
                        / 3;
                    sum += u64::from(difference);
                    if let Some(samples) = &mut heatmap {
                        samples[(y as usize * width as usize + x as usize) * 3] = difference as u8;
                    }
                }
            }
            total += sum;
            let pixels = u64::from(region.x2 - region.x1) * u64::from(region.y2 - region.y1);
            regions.push((sum, pixels, region));
        }
    }
    // Compare the exact intensity ratios before rounding displayed percentages.
    regions.sort_by(|(a, an, _), (b, bn, _)| (b * an).cmp(&(a * bn)));
    let worst_regions = regions
        .into_iter()
        .take(options.top as usize)
        .map(|(sum, pixels, region)| DifferenceRegion {
            region,
            difference_pct: pct(sum, pixels * 255),
        })
        .collect();
    let heatmap = heatmap
        .as_deref()
        .map(|samples| encode_png(samples, width, height, "Heatmap"))
        .transpose()?;
    Ok(Difference {
        original,
        rebuilt,
        overall_difference_pct: pct(total, u64::from(width) * u64::from(height) * 255),
        scaled,
        grid_columns,
        grid_rows,
        worst_regions,
        heatmap,
    })
}

fn check_top(top: u32) -> Result<(), Error> {
    if (1..=MAX_RESULTS).contains(&top) {
        Ok(())
    } else {
        Err(invalid("invalid_arguments", "Top must be from 1 to 1024"))
    }
}

fn quantized_rgb(index: usize) -> [usize; 3] {
    [index >> 8, (index >> 4) & 15, index & 15]
}

/// Measure an explicit half-open rectangle. Out-of-image coordinates are rejected.
pub fn dominant_colors(
    policy: &Policy,
    source: Source<'_>,
    region: Option<Region>,
    top: u32,
) -> Result<DominantColors, Error> {
    check_top(top)?;
    let (image, facts) = load(policy, source)?;
    let region = region.unwrap_or(Region {
        x1: 0,
        y1: 0,
        x2: facts.width,
        y2: facts.height,
    });
    if region.x1 >= region.x2
        || region.y1 >= region.y2
        || region.x2 > facts.width
        || region.y2 > facts.height
    {
        return Err(invalid(
            "image_region_out_of_bounds",
            "The measurement region must be non-empty and inside the oriented image",
        ));
    }
    let sampled_pixels = (region.x2 - region.x1) * (region.y2 - region.y1);
    let mut histogram = [0u32; 4096];
    for y in region.y1..region.y2 {
        for x in region.x1..region.x2 {
            let [r, g, b] = image.get_pixel(x, y).0.map(usize::from);
            histogram[(r >> 4) << 8 | (g >> 4) << 4 | (b >> 4)] += 1;
        }
    }
    let mut bins: Vec<_> = histogram
        .into_iter()
        .enumerate()
        .filter(|(_, count)| *count > 0)
        .collect();
    bins.sort_by_key(|&(_, count)| Reverse(count));
    let mut merged: Vec<(usize, u32)> = Vec::new();
    for (index, count) in bins {
        let color = quantized_rgb(index);
        if let Some((_, pixels)) = merged.iter_mut().find(|(existing, _)| {
            quantized_rgb(*existing)
                .into_iter()
                .zip(color)
                .all(|(a, b)| a.abs_diff(b) <= 1)
        }) {
            *pixels += count;
        } else {
            merged.push((index, count));
        }
    }
    merged.sort_by_key(|&(_, count)| Reverse(count));
    let colors = merged
        .into_iter()
        .take(top as usize)
        .map(|(index, count)| {
            let [r, g, b] = quantized_rgb(index).map(|component| component * 16 + 8);
            DominantColor {
                hex: format!("#{r:02X}{g:02X}{b:02X}"),
                pixels: count,
                percentage: pct(u64::from(count), u64::from(sampled_pixels)),
            }
        })
        .collect();
    Ok(DominantColors {
        image: facts,
        region,
        sampled_pixels,
        colors,
    })
}

pub fn report(path: &Path, facts: &ImageFacts, duration_ms: u128) -> Report {
    let mut report = Report::new(path);
    report.engine = "fileforge-image-measurement";
    report.fidelity = "normalized_pixel_samples";
    report.duration_ms = duration_ms;
    report.input.size_bytes = Some(facts.input_bytes as u64);
    report.input.sha256 = Some(facts.sha256.clone());
    report.input.bytes_hashed = Some(facts.input_bytes as u64);
    report.input.detected_format = Some(match facts.format {
        SourceFormat::Png => Format::Png,
        SourceFormat::Jpeg => Format::Jpeg,
        SourceFormat::Webp => Format::Webp,
        SourceFormat::Bmp => Format::Bmp,
        SourceFormat::Gif => Format::Gif,
    });
    if facts.format == SourceFormat::Gif {
        report.notices.push(Diagnostic {
            code: "gif_first_frame_only".into(),
            message: "Only the first GIF image frame on its logical canvas was decoded for measurement. Animation timing, disposal and later frame payloads were not used.".into(),
        });
    }
    report
}
