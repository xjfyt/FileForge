//! Optional in-process PDF renderer. It consumes the same bytes it hashes.
use super::{
    bad_artifact, error, io_error, keep_manifest, limit, native_pdf_deadline_notice, output_root,
    publish, read_bounded, selected_pages, RenderArgs, Rendered, Target, DEFAULT_JPEG_QUALITY,
    DEFAULT_OUTPUT_BYTES, DEFAULT_PDF_TIMEOUT_SECS, DEFAULT_SIDE, DEFAULT_TOTAL_PIXELS,
    MAX_INPUT_BYTES, MAX_SOURCE_PDF_PAGES, NATIVE_CACHE_PAGES,
};
use fileforge_core::{check_expected_sha256, sha256_bytes, Error, Policy};
use hayro::{
    hayro_interpret::InterpreterSettings,
    hayro_syntax::{object::dict::keys::USER_UNIT, Pdf},
    vello_cpu::{color::palette::css::WHITE, peniko::ImageAlphaType, Pixels, Pixmap},
    PixmapSettings, RenderCache, RenderSettings,
};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use std::{path::Path, sync::Arc};

pub(super) fn check_deadline(deadline: Instant) -> Result<(), Error> {
    if Instant::now() >= deadline {
        return Err(error(
            "render_timeout",
            "Native PDF render budget expired",
            1,
        ));
    }
    Ok(())
}

fn encode_page(pixmap: Pixmap, target: Target, quality: u8) -> Result<Vec<u8>, Error> {
    if target == Target::Png {
        return pixmap
            .into_png()
            .map_err(|_| bad_artifact("Native PDF raster could not be encoded as PNG"));
    }
    let (width, height) = (u32::from(pixmap.width()), u32::from(pixmap.height()));
    // Use the same straight-alpha RGB values as the PNG encoder.
    let rgb = match pixmap.try_take_rgb8(ImageAlphaType::Alpha) {
        Pixels::Rgb8(rgb) => rgb,
        Pixels::Rgba8(rgba) => rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|pixel| [pixel[0], pixel[1], pixel[2]])
            .collect(),
    };
    let mut jpg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, quality)
        .encode(&rgb, width, height, image::ExtendedColorType::Rgb8)
        .map_err(|_| bad_artifact("Native PDF raster could not be encoded as JPEG"))?;
    Ok(jpg)
}

pub(super) fn execute(args: RenderArgs, policy: &Policy, max_bytes: u64) -> Result<Value, Error> {
    let root = output_root(&args)?;
    let started = Instant::now();
    let timeout_secs = args.timeout_secs.unwrap_or(DEFAULT_PDF_TIMEOUT_SECS);
    let deadline = started + Duration::from_secs(timeout_secs);
    let bytes = read_bounded(policy.open(&args.input)?, max_bytes.min(MAX_INPUT_BYTES))?;
    let input_sha256 = sha256_bytes(&bytes);
    if let Some(expected) = args.expect_sha256.as_deref() {
        check_expected_sha256(expected, &input_sha256)?;
    }
    if !bytes.starts_with(b"%PDF-") {
        return Err(error("unsupported_pdf_input", "Expected a PDF input", 3));
    }
    let size_bytes = bytes.len();
    let output = tempfile::Builder::new()
        .prefix("fileforge-render-")
        .tempdir_in(root)
        .map_err(io_error)?;
    let Rendered {
        count,
        pages,
        artifacts,
        total_pixels,
        total_output_bytes,
    } = render_pdf(bytes, &args, output.path(), deadline, None)?;
    let max_side = args.limits.max_side.unwrap_or(DEFAULT_SIDE);
    let quality = args.limits.jpeg_quality.unwrap_or(DEFAULT_JPEG_QUALITY);
    let max_pixels = args.limits.max_total_pixels.unwrap_or(DEFAULT_TOTAL_PIXELS);
    let max_bytes = args.limits.max_output_bytes.unwrap_or(DEFAULT_OUTPUT_BYTES);
    let suffix = args.to.extension();
    let mut report = json!({
        "schema_version": fileforge_core::SCHEMA_VERSION,
        "job_id": fileforge_core::new_job_id(),
        "status": "success",
        "engine": "hayro",
        "rasterizer": "hayro",
        "wordcraft_strict": null,
        "input": {"path": args.input, "format": "pdf", "sha256": input_sha256, "size_bytes": size_bytes},
        "xlsx_print_selection": null,
        "output_format": suffix,
        "output_controls": {
            "max_side": max_side,
            "jpeg_quality": (args.to == Target::Jpg).then_some(quality),
            "max_total_pixels": max_pixels,
            "max_output_bytes": max_bytes,
            "total_pixels": total_pixels,
            "total_output_bytes": total_output_bytes
        },
        "output_dir": output.path(),
        "page_count": count,
        "page_numbering": "one_based_exported_pdf",
        "timeout_secs": timeout_secs,
        "outputs": artifacts,
        "fidelity": "backend_rendered_unverified_against_source",
        "notices": [
            {"code": "render_fidelity_unverified", "message": "Layout and fonts depend on the native PDF backend. Page numbers refer to the original PDF."},
            native_pdf_deadline_notice()
        ],
        "warnings": [],
        "pages_selected": pages,
        "diagnostics": [],
        "duration_ms": started.elapsed().as_millis(),
        "exit_code": 0
    });
    if args.pdf_box_units {
        report["pdf_box_units"] = json!(true);
    }
    if let Some(limit) = args.max_source_pages {
        report["max_source_pages"] = json!(limit);
    }
    keep_manifest(output, &report)?;
    Ok(report)
}

pub(super) struct PageSelection {
    pub count: u32,
    pub pages: Vec<u32>,
}

pub(super) fn render_pdf(
    bytes: Vec<u8>,
    args: &RenderArgs,
    output: &Path,
    deadline: Instant,
    selection: Option<PageSelection>,
) -> Result<Rendered, Error> {
    check_deadline(deadline)?;
    let snapshot = Arc::new(bytes);
    let pdf = Pdf::new(snapshot.clone()).map_err(|_| {
        error(
            "native_pdf_parse_failed",
            "Hayro could not parse the PDF",
            2,
        )
    })?;
    check_deadline(deadline)?;
    let count = pdf.pages().len();
    if count == 0 {
        return Err(error("native_pdf_parse_failed", "PDF has no pages", 2));
    }
    if count > args.max_source_pages.unwrap_or(MAX_SOURCE_PDF_PAGES) as usize {
        return Err(limit("Source PDF exceeds its page count budget"));
    }
    let count = count as u32;
    if args.to == Target::Pdf {
        drop(pdf);
        let bytes = snapshot.as_slice();
        let cap = args.limits.max_output_bytes.unwrap_or(DEFAULT_OUTPUT_BYTES);
        if bytes.len() as u64 > cap {
            return Err(limit("PDF exceeds the output byte budget"));
        }
        return Ok(Rendered {
            count,
            pages: selected_pages(None, count)?,
            artifacts: vec![publish(output, "document.pdf", bytes, None, None)?],
            total_pixels: 0,
            total_output_bytes: bytes.len() as u64,
        });
    }
    let (count, pages, compact) = if let Some(selection) = selection {
        if selection.pages.len() != count as usize {
            return Err(bad_artifact(
                "DeckCraft PDF page count differs from the selection",
            ));
        }
        (selection.count, selection.pages, true)
    } else {
        (count, selected_pages(args.pages.as_deref(), count)?, false)
    };
    let max_side = args.limits.max_side.unwrap_or(DEFAULT_SIDE);
    let quality = args.limits.jpeg_quality.unwrap_or(DEFAULT_JPEG_QUALITY);
    let max_pixels = args.limits.max_total_pixels.unwrap_or(DEFAULT_TOTAL_PIXELS);
    let max_bytes = args.limits.max_output_bytes.unwrap_or(DEFAULT_OUTPUT_BYTES);
    let suffix = args.to.extension();
    let mut artifacts = Vec::with_capacity(pages.len());
    let mut budgeted_pixels = 0;
    let mut total_pixels = 0;
    let mut total_output_bytes = 0;
    let mut cache = RenderCache::new();
    for (index, &page) in pages.iter().enumerate() {
        check_deadline(deadline)?;
        // Adjacent renders often use the same fonts and glyph outlines. Reset
        // periodically so unique resources do not accumulate across a job.
        if index != 0 && index.is_multiple_of(NATIVE_CACHE_PAGES) {
            cache = RenderCache::new();
        }
        let source_page = &pdf.pages()[if compact { index } else { (page - 1) as usize }];
        let (width, height) = source_page.render_dimensions();
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return Err(bad_artifact("PDF page dimensions are invalid"));
        }
        // Hayro 0.8 reports page-box coordinates in unscaled user units.
        let scale = if args.pdf_box_units {
            // OCR coordinates refer to this box, including the f32 rounding
            // used for the conservative pixel budget and the actual raster.
            (max_side as f32 / width.max(height)).min(2.0)
        } else {
            let user_unit = source_page.raw().get::<f32>(USER_UNIT).unwrap_or(1.0);
            if !user_unit.is_finite() || user_unit <= 0.0 {
                return Err(bad_artifact("PDF page UserUnit is invalid"));
            }
            (f64::from(max_side) / f64::from(width.max(height))).min(2.0 * f64::from(user_unit))
                as f32
        };
        if !scale.is_finite() {
            return Err(bad_artifact("PDF page scale is invalid"));
        }
        let (width, height) = (width * scale, height * scale);
        if width < 1.0 || height < 1.0 {
            return Err(bad_artifact(
                "Scaled PDF page dimensions are below one pixel",
            ));
        }
        // Budget using the same conservative ceiling as the MiWork renderer.
        // Hayro floors the positive dimensions when allocating the pixmap.
        budgeted_pixels += width.ceil() as u64 * height.ceil() as u64;
        if budgeted_pixels > max_pixels {
            return Err(limit("Page images exceed their cumulative pixel budget"));
        }
        let pixmap = hayro::render(
            source_page,
            &cache,
            &InterpreterSettings::default(),
            &RenderSettings::default(),
            &PixmapSettings {
                x_scale: scale,
                y_scale: scale,
                bg_color: WHITE,
            },
        );
        check_deadline(deadline)?;
        let dimensions = (u32::from(pixmap.width()), u32::from(pixmap.height()));
        let encoded = encode_page(pixmap, args.to, quality)?;
        check_deadline(deadline)?;
        total_output_bytes += encoded.len() as u64;
        if total_output_bytes > max_bytes {
            return Err(limit("Page images exceed their cumulative byte budget"));
        }
        total_pixels += u64::from(dimensions.0) * u64::from(dimensions.1);
        artifacts.push(publish(
            output,
            &format!("page-{page:04}.{suffix}"),
            &encoded,
            Some(page),
            Some(dimensions),
        )?);
    }
    check_deadline(deadline)?;
    Ok(Rendered {
        count,
        pages,
        artifacts,
        total_pixels,
        total_output_bytes,
    })
}
