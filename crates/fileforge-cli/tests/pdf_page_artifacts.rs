#![cfg(any(unix, windows))]

use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output};

fn fixture(count: usize) -> Vec<u8> {
    fixture_with_page_entries(count, "")
}

fn fixture_with_page_entries(count: usize, page_entries: &str) -> Vec<u8> {
    fixture_pages(&vec![("100 100", page_entries); count])
}

fn fixture_pages(specs: &[(&str, &str)]) -> Vec<u8> {
    let count = specs.len();
    let kids = (0..count)
        .map(|index| format!("{} 0 R", index * 2 + 4))
        .collect::<Vec<_>>()
        .join(" ");
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        format!("<< /Type /Pages /Count {count} /Kids [{kids}] >>"),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
    ];
    for (index, (size, page_entries)) in specs.iter().enumerate() {
        let stream = index * 2 + 5;
        objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {size}] /Resources << /Font << /F1 3 0 R >> >> /Contents {stream} 0 R {page_entries}>>"));
        let content = format!(
            "BT /F1 12 Tf 2 25 Td (SOURCE-PAGE-{:03}) Tj ET\n",
            index + 1
        );
        objects.push(format!(
            "<< /Length {} >>\nstream\n{content}endstream",
            content.len()
        ));
    }
    let mut pdf = if specs.iter().all(|(_, entries)| entries.is_empty()) {
        b"%PDF-1.4\n".to_vec()
    } else {
        b"%PDF-1.7\n".to_vec()
    };
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        write!(pdf, "{} 0 obj\n{object}\nendobj\n", index + 1).unwrap();
    }
    let xref = pdf.len();
    write!(pdf, "xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).unwrap();
    for offset in offsets {
        writeln!(pdf, "{offset:010} 00000 n ").unwrap();
    }
    write!(
        pdf,
        "trailer\n<< /Root 1 0 R /Size {} >>\nstartxref\n{xref}\n%%EOF\n",
        objects.len() + 1
    )
    .unwrap();
    pdf
}

fn cli(root: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_fileforge"));
    command.arg("--root").arg(root).arg("--json");
    command
}

fn report(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|err| {
        panic!(
            "invalid JSON: {err}; stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

#[test]
fn page_artifact_limits_and_slice_are_discoverable() {
    let root = tempfile::tempdir().unwrap();
    let output = cli(root.path()).arg("capabilities").output().unwrap();
    assert!(output.status.success());
    let value = report(&output);
    assert_eq!(value["rendering"]["max_selected_pages"], 256);
    assert_eq!(value["rendering"]["max_source_pdf_pages"], 5000);
    assert_eq!(value["rendering"]["timeout_secs_defaults"]["poppler"], 90);
    assert_eq!(value["rendering"]["timeout_secs_defaults"]["office"], 120);
    assert_eq!(value["rendering"]["timeout_secs_defaults"]["hayro"], 90);
    assert_eq!(
        value["rendering"]["poppler_max_png_workers_per_document"],
        if cfg!(target_os = "macos") { 2 } else { 1 }
    );
    assert_eq!(
        value["rendering"]["libreoffice_macos_yahei_fallbacks"],
        if cfg!(target_os = "macos") {
            serde_json::json!({
                "from": ["ppt", "pptx", "odp"],
                "families": ["Hiragino Sans GB", "PingFang SC"]
            })
        } else {
            Value::Null
        }
    );
    let native = &value["rendering"]["native_pdf"];
    assert_eq!(native["available"], cfg!(feature = "pdf-render-native"));
    assert_eq!(
        native["max_pages_per_render_cache"],
        serde_json::json!(cfg!(feature = "pdf-render-native").then_some(8))
    );
    assert_eq!(native["backend_version"], "0.8.0");
    assert_eq!(native["external_processes"], false);
    assert_eq!(native["pdf_box_units_flag"], "--pdf-box-units");
    assert_eq!(native["max_source_pages_flag"], "--max-source-pages");
    let office = &native["office_exports"];
    assert_eq!(office["available"], cfg!(feature = "pdf-render-native"));
    assert_eq!(office["rasterizer_flag"], "--rasterizer");
    assert_eq!(office["backend"], "libreoffice");
    assert_eq!(office["rasterizer"], "hayro");
    assert_eq!(office["requires_poppler"], false);
    let controls = &value["rendering"]["output_controls"];
    assert_eq!(controls["max_side"]["default"], 1600);
    assert_eq!(controls["jpeg_quality"]["default"], 90);
    assert_eq!(controls["max_total_pixels"]["default"], 256_000_000);
    assert_eq!(controls["max_output_bytes"]["default"], 128 * 1024 * 1024);
    assert_eq!(value["pdf_slice"]["backend"], "qpdf");
    assert_eq!(value["pdf_slice"]["automatic_fallback"], false);
    assert_eq!(value["batch_render"]["backend"], "poppler");
    assert_eq!(
        value["batch_render"]["native_pdf"]["available"],
        cfg!(feature = "pdf-render-native")
    );
    assert_eq!(value["batch_render"]["native_pdf"]["backend"], "hayro");
    assert_eq!(
        value["batch_render"]["native_pdf"]["external_processes"],
        false
    );
    assert_eq!(value["batch_render"]["max_jobs"], 2);
    assert_eq!(value["batch_render"]["timeout_secs_default"], 90);
    assert_eq!(
        value["batch_render"]["output_controls_per_input"],
        *controls
    );
}

#[test]
fn native_render_requires_no_external_tools_and_checks_route_options() {
    let root = tempfile::tempdir().unwrap();
    let output_dir = root.path().join("output");
    fs::create_dir(&output_dir).unwrap();
    fs::write(root.path().join("input.pdf"), fixture(1)).unwrap();
    let render = |options: &[&str]| {
        cli(root.path())
            .args(["render", "input.pdf", "--backend", "hayro", "--output-dir"])
            .arg(&output_dir)
            .args(options)
            .output()
            .unwrap()
    };
    for options in [
        ["--to", "pdf"],
        ["--poppler-bin", "ignored"],
        ["--office-exe", "ignored"],
    ] {
        let output = render(&options);
        assert_eq!(output.status.code(), Some(2));
        assert_eq!(
            report(&output)["diagnostics"][0]["code"],
            "invalid_arguments"
        );
    }
    let output = render(&[]);
    if cfg!(feature = "pdf-render-native") {
        assert!(output.status.success(), "{}", report(&output));
    } else {
        assert_eq!(output.status.code(), Some(3));
        assert_eq!(
            report(&output)["diagnostics"][0]["code"],
            "render_backend_unavailable"
        );
        assert_eq!(fs::read_dir(&output_dir).unwrap().count(), 0);
    }
}

#[test]
fn office_hayro_requires_an_image_target_and_no_poppler() {
    let root = tempfile::tempdir().unwrap();
    let render = |options: &[&str]| {
        cli(root.path())
            .args([
                "render",
                "input.rtf",
                "--backend",
                "libreoffice",
                "--rasterizer",
                "hayro",
                "--trusted-input",
                "--output-dir",
            ])
            .arg(root.path())
            .args(options)
            .output()
            .unwrap()
    };
    for options in [["--to", "pdf"], ["--poppler-bin", "ignored"]] {
        let output = render(&options);
        assert_eq!(output.status.code(), Some(2));
        assert_eq!(
            report(&output)["diagnostics"][0]["code"],
            "invalid_arguments"
        );
    }
    if !cfg!(feature = "pdf-render-native") {
        let output = render(&[]);
        assert_eq!(output.status.code(), Some(3));
        assert_eq!(
            report(&output)["diagnostics"][0]["code"],
            "render_backend_unavailable"
        );
    }
}

#[test]
#[cfg(all(unix, feature = "pdf-render-native"))]
fn libreoffice_pdf_uses_hayro_and_keeps_the_original_input_receipt() {
    use fileforge_core::sha256_bytes;
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().unwrap();
    let out = root.path().join("out");
    fs::create_dir(&out).unwrap();
    let document = br"{\rtf1\ansi FileForge layout}";
    fs::write(root.path().join("input.rtf"), document).unwrap();
    let pdf = fixture(2);
    fs::write(root.path().join("pdf"), &pdf).unwrap();
    fs::write(root.path().join("input.pdf"), &pdf).unwrap();

    let engine = root.path().join("office");
    fs::write(
        &engine,
        r#"#!/bin/sh
set -eu
case " $* " in
  *" --infilter=Rich Text Format --convert-to pdf:writer_pdf_Export --outdir "*) ;;
  *) exit 2 ;;
esac
for source do :; done
cp "${0%/*}/pdf" "${source%.rtf}.pdf"
"#,
    )
    .unwrap();
    fs::set_permissions(&engine, fs::Permissions::from_mode(0o700)).unwrap();

    let digest = sha256_bytes(document);
    let output = cli(root.path())
        .args([
            "render",
            "input.rtf",
            "--backend",
            "libreoffice",
            "--rasterizer",
            "hayro",
            "--office-exe",
        ])
        .arg(&engine)
        .args([
            "--trusted-input",
            "--pages",
            "2",
            "--expect-sha256",
            &digest,
            "--output-dir",
        ])
        .arg(&out)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", report(&output));
    let office = report(&output);
    assert_eq!(office["engine"], "libreoffice");
    assert_eq!(office["rasterizer"], "hayro");
    assert_eq!(office["input"]["format"], "rtf");
    assert_eq!(office["input"]["sha256"], digest);
    assert_eq!(office["page_count"], 2);
    assert_eq!(office["pages_selected"], serde_json::json!([2]));
    assert_eq!(office["outputs"][0]["source_page"], 2);

    let output = cli(root.path())
        .args([
            "render",
            "input.pdf",
            "--backend",
            "hayro",
            "--pages",
            "2",
            "--output-dir",
        ])
        .arg(&out)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", report(&output));
    assert_eq!(
        office["outputs"][0]["sha256"],
        report(&output)["outputs"][0]["sha256"]
    );
    let manifest = Path::new(office["output_dir"].as_str().unwrap()).join("manifest.json");
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(manifest).unwrap()).unwrap(),
        office
    );
}

#[test]
#[cfg(feature = "pdf-render-native")]
fn native_render_accounts_for_physical_user_units_inside_bounds() {
    let root = tempfile::tempdir().unwrap();
    let output_dir = root.path().join("out");
    fs::create_dir(&output_dir).unwrap();
    fs::write(
        root.path().join("input.pdf"),
        fixture_with_page_entries(1, "/UserUnit 2 "),
    )
    .unwrap();
    let render = |options: &[&str]| {
        cli(root.path())
            .args(["render", "input.pdf", "--backend", "hayro", "--output-dir"])
            .arg(&output_dir)
            .args(options)
            .output()
            .unwrap()
    };
    for (options, size) in [(&[][..], 400), (&["--max-side", "350"][..], 350)] {
        let output = render(options);
        assert!(output.status.success(), "{}", report(&output));
        let value = report(&output);
        assert_eq!(value["outputs"][0]["width"], size);
        assert_eq!(value["outputs"][0]["height"], size);
        assert!(value.get("pdf_box_units").is_none());
        assert!(value.get("max_source_pages").is_none());
    }
    let output = render(&["--max-total-pixels", "159999"]);
    assert_eq!(output.status.code(), Some(4));
    assert_eq!(
        report(&output)["diagnostics"][0]["code"],
        "security_rejected"
    );
    assert_eq!(fs::read_dir(output_dir).unwrap().count(), 2);
}

#[test]
fn pdf_box_and_source_limits_are_exclusive_to_direct_hayro() {
    let root = tempfile::tempdir().unwrap();
    for flags in [&["--pdf-box-units"][..], &["--max-source-pages", "16"]] {
        let output = cli(root.path())
            .args([
                "render",
                "input.docx",
                "--backend",
                "libreoffice",
                "--trusted-input",
                "--output-dir",
            ])
            .arg(root.path())
            .args(flags)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert_eq!(
            report(&output)["diagnostics"][0]["code"],
            "invalid_arguments"
        );
    }
}

#[test]
#[cfg(feature = "pdf-render-native")]
fn box_units_keep_ocr_rasters_and_enforce_whole_document_limits() {
    use hayro::{
        hayro_interpret::InterpreterSettings, hayro_syntax::Pdf,
        vello_cpu::color::palette::css::WHITE, PixmapSettings, RenderCache, RenderSettings,
    };
    let root = tempfile::tempdir().unwrap();
    let out = root.path().join("out");
    fs::create_dir(&out).unwrap();
    let bytes = fixture_pages(&[
        ("200 300", "/UserUnit 2 "),
        ("183.25 313.875", "/UserUnit 3 /Rotate 90 "),
        ("1120.25 598.875", "/Rotate 270 "),
    ]);
    fs::write(root.path().join("input.pdf"), &bytes).unwrap();
    let pdf = Pdf::new(std::sync::Arc::new(bytes)).unwrap();
    let cache = RenderCache::new();
    let mut budget = 0;
    let mut expected = Vec::new();
    for page in pdf.pages().iter() {
        let (w, h) = page.render_dimensions();
        let scale = (1600.0 / w.max(h)).min(2.0);
        budget += (w * scale).ceil() as u64 * (h * scale).ceil() as u64;
        expected.push(
            hayro::render(
                page,
                &cache,
                &InterpreterSettings::default(),
                &RenderSettings::default(),
                &PixmapSettings {
                    x_scale: scale,
                    y_scale: scale,
                    bg_color: WHITE,
                },
            )
            .into_png()
            .unwrap(),
        );
    }
    let render = |limit: &str, pixels: u64, selection: &str| {
        cli(root.path())
            .args(["render", "input.pdf", "--backend", "hayro", "--output-dir"])
            .arg(&out)
            .args([
                "--pdf-box-units",
                "--max-source-pages",
                limit,
                "--pages",
                selection,
                "--max-total-pixels",
                &pixels.to_string(),
            ])
            .output()
            .unwrap()
    };
    let success = render("16", budget, "all");
    assert!(success.status.success(), "{}", report(&success));
    let receipt = report(&success);
    assert_eq!(receipt["pdf_box_units"], true);
    assert_eq!(receipt["max_source_pages"], 16);
    assert_eq!(receipt["page_count"], 3);
    assert_eq!(receipt["outputs"][0]["width"], 400);
    assert_eq!(receipt["outputs"][0]["height"], 600);
    let manifest = Path::new(receipt["output_dir"].as_str().unwrap()).join("manifest.json");
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(manifest).unwrap()).unwrap(),
        receipt
    );
    for (index, png) in expected.iter().enumerate() {
        let artifact = &receipt["outputs"][index];
        assert_eq!(artifact["source_page"], index + 1);
        assert_eq!(&fs::read(artifact["path"].as_str().unwrap()).unwrap(), png);
    }
    for failed in [render("2", budget, "1"), render("16", budget - 1, "all")] {
        assert_eq!(failed.status.code(), Some(4));
        assert_eq!(
            report(&failed)["diagnostics"][0]["code"],
            "security_rejected"
        );
    }
    assert_eq!(fs::read_dir(out).unwrap().count(), 1);
}

#[test]
#[cfg(feature = "pdf-render-native")]
fn native_render_matches_hayro_pixels_and_publishes_source_bound_receipts() {
    use fileforge_core::sha256_bytes;
    use hayro::{
        hayro_interpret::InterpreterSettings, hayro_syntax::Pdf,
        vello_cpu::color::palette::css::WHITE, PixmapSettings, RenderCache, RenderSettings,
    };
    let root = tempfile::tempdir().unwrap();
    let output_dir = root.path().join("output");
    fs::create_dir(&output_dir).unwrap();
    let source = root.path().join("input.pdf");
    let bytes = fixture(3);
    let digest = sha256_bytes(&bytes);
    fs::write(&source, &bytes).unwrap();
    let render = |options: &[&str]| {
        cli(root.path())
            .args(["render", "input.pdf", "--backend", "hayro", "--output-dir"])
            .arg(&output_dir)
            .args(options)
            .output()
            .unwrap()
    };
    let png = render(&["--pages", "3,1", "--expect-sha256", &digest]);
    assert!(png.status.success(), "{}", report(&png));
    let value = report(&png);
    assert_eq!(value["engine"], "hayro");
    assert_eq!(value["rasterizer"], "hayro");
    assert_eq!(value["input"]["sha256"], digest);
    assert_eq!(value["input"]["size_bytes"], bytes.len());
    assert_eq!(value["page_count"], 3);
    assert_eq!(value["pages_selected"], serde_json::json!([1, 3]));
    assert_eq!(value["output_controls"]["total_pixels"], 80_000);
    let job = Path::new(value["output_dir"].as_str().unwrap());
    let manifest: Value =
        serde_json::from_slice(&fs::read(job.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest, value);
    assert_eq!(fs::read_dir(job).unwrap().count(), 3);
    let pdf = Pdf::new(std::sync::Arc::new(bytes.clone())).unwrap();
    for (index, page) in [1, 3].into_iter().enumerate() {
        let artifact = &value["outputs"][index];
        let path = job.join(format!("page-{page:04}.png"));
        assert_eq!(artifact["source_page"], page);
        assert_eq!(Path::new(artifact["path"].as_str().unwrap()), path);
        assert_eq!(artifact["width"], 200);
        assert_eq!(artifact["height"], 200);
        let published = fs::read(path).unwrap();
        assert_eq!(artifact["size_bytes"], published.len());
        assert_eq!(artifact["sha256"], sha256_bytes(&published));
        let expected = hayro::render(
            &pdf.pages()[page - 1],
            &RenderCache::new(),
            &InterpreterSettings::default(),
            &RenderSettings::default(),
            &PixmapSettings {
                x_scale: 2.0,
                y_scale: 2.0,
                bg_color: WHITE,
            },
        )
        .into_png()
        .unwrap();
        assert_eq!(published, expected);
        let decoded = image::load_from_memory(&published).unwrap().to_rgb8();
        assert_eq!(decoded.get_pixel(0, 0).0, [255; 3]);
        assert!(decoded.pixels().any(|pixel| pixel.0 != [255; 3]));
    }
    let jpeg = render(&["--pages", "2", "--max-side", "64", "--to", "jpg"]);
    assert!(jpeg.status.success(), "{}", report(&jpeg));
    let jpeg = report(&jpeg);
    assert_eq!(jpeg["output_controls"]["jpeg_quality"], 90);
    let artifact = &jpeg["outputs"][0];
    let published = fs::read(artifact["path"].as_str().unwrap()).unwrap();
    let reference_png = render(&["--pages", "2", "--max-side", "64", "--to", "png"]);
    assert!(reference_png.status.success());
    let reference = report(&reference_png);
    let rgb = image::open(reference["outputs"][0]["path"].as_str().unwrap())
        .unwrap()
        .to_rgb8();
    let mut reencoded = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut reencoded, 90)
        .encode_image(&rgb)
        .unwrap();
    assert_eq!(published, reencoded);
    assert_eq!(artifact["sha256"], sha256_bytes(&published));
    assert_eq!(artifact["source_page"], 2);
    let decoded = image::load_from_memory_with_format(&published, image::ImageFormat::Jpeg)
        .unwrap()
        .to_rgb8();
    assert_eq!(decoded.dimensions(), (64, 64));
    assert!(decoded.pixels().any(|pixel| pixel.0[0] < 128));

    for (options, exit_code, code) in [
        (
            ["--expect-sha256", &"0".repeat(64)],
            2,
            "document_source_changed",
        ),
        (["--pages", "4"], 2, "invalid_arguments"),
        (["--max-total-pixels", "40000"], 4, "security_rejected"),
        (["--max-output-bytes", "1"], 4, "security_rejected"),
    ] {
        let rejected = render(&options);
        assert_eq!(rejected.status.code(), Some(exit_code));
        assert_eq!(report(&rejected)["diagnostics"][0]["code"], code);
        assert_eq!(fs::read_dir(&output_dir).unwrap().count(), 3);
    }
    assert_eq!(fs::read(&source).unwrap(), bytes);
    fs::write(&source, b"not a PDF").unwrap();
    let stale = render(&["--expect-sha256", &digest]);
    assert_eq!(stale.status.code(), Some(2));
    assert_eq!(
        report(&stale)["diagnostics"][0]["code"],
        "document_source_changed"
    );
    let wrong_format = render(&[]);
    assert_eq!(wrong_format.status.code(), Some(3));
    assert_eq!(
        report(&wrong_format)["diagnostics"][0]["code"],
        "unsupported_pdf_input"
    );
    assert_eq!(fs::read_dir(&output_dir).unwrap().count(), 3);
}

#[test]
#[ignore = "set FILEFORGE_TEST_POPPLER_BIN to a directory containing pdfinfo and pdftoppm"]
fn render_quality_and_cumulative_budgets_are_enforced() {
    let root = tempfile::tempdir().unwrap();
    let output_dir = root.path().join("output");
    fs::create_dir(&output_dir).unwrap();
    fs::write(root.path().join("input.pdf"), fixture(4)).unwrap();
    let poppler = std::env::var_os("FILEFORGE_TEST_POPPLER_BIN").expect("Poppler path");
    let render = |output_options: &[&str]| {
        cli(root.path())
            .args([
                "render",
                "input.pdf",
                "--backend",
                "poppler",
                "--trusted-input",
            ])
            .arg("--output-dir")
            .arg(&output_dir)
            .arg("--poppler-bin")
            .arg(&poppler)
            .args(["--max-side", "64"])
            .args(output_options)
            .output()
            .unwrap()
    };
    let png = render(&[]);
    assert!(png.status.success(), "{}", report(&png));
    let png = report(&png);
    assert_eq!(png["timeout_secs"], 90);
    let controls = &png["output_controls"];
    let pages = png["outputs"].as_array().unwrap();
    let first_size = pages[0]["size_bytes"].as_u64().unwrap();
    assert_eq!(png["pages_selected"], serde_json::json!([1, 2, 3, 4]));
    assert_eq!(controls["total_pixels"], 4 * 64 * 64);
    assert_eq!(
        controls["total_output_bytes"],
        pages
            .iter()
            .map(|page| page["size_bytes"].as_u64().unwrap())
            .sum::<u64>()
    );
    assert!(controls["jpeg_quality"].is_null());

    for options in [
        ["--max-total-pixels", "4096"],
        ["--max-output-bytes", &first_size.to_string()],
    ] {
        let rejected = render(&options);
        assert_eq!(rejected.status.code(), Some(4));
        assert_eq!(
            report(&rejected)["diagnostics"][0]["code"],
            "security_rejected"
        );
        assert_eq!(fs::read_dir(&output_dir).unwrap().count(), 1);
    }
    assert_eq!(render(&["--jpeg-quality", "80"]).status.code(), Some(2));

    let single_png = render(&["--pages", "4"]);
    assert!(single_png.status.success(), "{}", report(&single_png));
    let single_png = report(&single_png);
    assert_eq!(single_png["outputs"][0]["source_page"], 4);
    assert_eq!(single_png["outputs"][0]["sha256"], pages[3]["sha256"]);

    let jpeg_default = render(&["--to", "jpg"]);
    let jpeg_low = render(&["--to", "jpg", "--jpeg-quality", "30"]);
    assert!(jpeg_default.status.success(), "{}", report(&jpeg_default));
    assert!(jpeg_low.status.success(), "{}", report(&jpeg_low));
    let (jpeg_default, jpeg_low) = (report(&jpeg_default), report(&jpeg_low));
    assert_eq!(jpeg_default["output_controls"]["jpeg_quality"], 90);
    assert_eq!(jpeg_low["output_controls"]["jpeg_quality"], 30);
    assert_ne!(
        jpeg_default["outputs"][0]["sha256"],
        jpeg_low["outputs"][0]["sha256"]
    );
}

#[test]
#[ignore = "set FILEFORGE_TEST_POPPLER_BIN to a directory containing pdfinfo and pdftoppm"]
fn batch_render_reports_mixed_results_and_only_publishes_selected_pages() {
    let poppler = std::env::var_os("FILEFORGE_TEST_POPPLER_BIN").expect("Poppler path");
    assert_batch_render_reports_mixed_results(Some(&poppler));
}

#[test]
fn native_batch_render_obeys_feature_gate() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("first.pdf"), fixture(1)).unwrap();
    let output = cli(root.path())
        .args([
            "batch-render",
            "first.pdf",
            "--backend",
            "hayro",
            "--pages",
            "1",
            "--output-dir",
        ])
        .arg(root.path())
        .output()
        .unwrap();
    if cfg!(feature = "pdf-render-native") {
        assert!(output.status.success(), "{}", report(&output));
        assert_eq!(report(&output)["reports"][0]["report"]["engine"], "hayro");
    } else {
        assert_eq!(output.status.code(), Some(3));
        assert_eq!(
            report(&output)["diagnostics"][0]["code"],
            "render_backend_unavailable"
        );
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    }
}

#[test]
#[cfg(feature = "pdf-render-native")]
fn native_batch_render_keeps_order_and_isolates_each_pdf() {
    assert_batch_render_reports_mixed_results(None);
}

fn assert_batch_render_reports_mixed_results(poppler: Option<&std::ffi::OsStr>) {
    let root = tempfile::tempdir().unwrap();
    let output_dir = root.path().join("output");
    fs::create_dir(&output_dir).unwrap();
    let input = fixture(3);
    fs::write(root.path().join("first.pdf"), &input).unwrap();
    fs::write(root.path().join("too-short.pdf"), fixture(1)).unwrap();
    fs::write(root.path().join("second.pdf"), &input).unwrap();
    let render = |pages: &str| {
        let mut command = cli(root.path());
        command
            .args(["batch-render", "first.pdf", "too-short.pdf", "second.pdf"])
            .arg("--output-dir")
            .arg(&output_dir)
            .args(["--pages", pages, "--max-side", "64", "--jobs", "2"]);
        if let Some(poppler) = poppler {
            command
                .args(["--trusted-input", "--poppler-bin"])
                .arg(poppler);
        } else {
            command.args(["--backend", "hayro"]);
        }
        command.output().unwrap()
    };
    assert_eq!(render("all").status.code(), Some(2));
    assert_eq!(render("2,2").status.code(), Some(2));
    assert_eq!(fs::read_dir(&output_dir).unwrap().count(), 0);
    let output = render("2");
    assert_eq!(output.status.code(), Some(5));
    let value = report(&output);
    assert_eq!(value["status"], "partial");
    assert_eq!(value["jobs"], 2);
    let reports = value["reports"].as_array().unwrap();
    assert_eq!(reports.len(), 3);
    for (index, item) in reports.iter().enumerate() {
        assert_eq!(item["index"], index);
    }
    assert_eq!(reports[0]["report"]["input"]["path"], "first.pdf");
    assert_eq!(reports[1]["report"]["exit_code"], 2);
    assert_eq!(reports[1]["report"]["outputs"], serde_json::json!([]));
    assert_eq!(reports[2]["report"]["input"]["path"], "second.pdf");
    for index in [0, 2] {
        assert_eq!(
            reports[index]["report"]["engine"],
            if poppler.is_some() {
                "poppler"
            } else {
                "hayro"
            }
        );
        assert_eq!(
            reports[index]["report"]["pages_selected"],
            serde_json::json!([2])
        );
        assert_eq!(reports[index]["report"]["outputs"][0]["source_page"], 2);
    }
    assert_ne!(
        reports[0]["report"]["output_dir"],
        reports[2]["report"]["output_dir"]
    );
    assert_eq!(fs::read_dir(&output_dir).unwrap().count(), 2);
}

#[test]
#[ignore = "set FILEFORGE_TEST_POPPLER_BIN to a directory containing pdfinfo and pdftoppm"]
fn render_one_late_page_preserves_source_number_and_rejects_invalid_ranges() {
    let root = tempfile::tempdir().unwrap();
    let output_dir = root.path().join("output");
    fs::create_dir(&output_dir).unwrap();
    let input = fixture(257);
    fs::write(root.path().join("input.pdf"), &input).unwrap();
    let poppler = std::env::var_os("FILEFORGE_TEST_POPPLER_BIN").expect("Poppler path");
    let digest = fileforge_core::sha256_bytes(&input);
    let render = |pages: &str, expected: &str| {
        cli(root.path())
            .args([
                "render",
                "input.pdf",
                "--backend",
                "poppler",
                "--trusted-input",
            ])
            .arg("--output-dir")
            .arg(&output_dir)
            .arg("--poppler-bin")
            .arg(&poppler)
            .args(["--expect-sha256", expected])
            .args(["--pages", pages, "--max-side", "64"])
            .output()
            .unwrap()
    };
    let output = render("257", &digest);
    assert!(output.status.success(), "{}", report(&output));
    let json = report(&output);
    assert_eq!(json["page_count"], 257);
    assert_eq!(json["pages_selected"], serde_json::json!([257]));
    assert_eq!(json["outputs"][0]["source_page"], 257);
    assert_eq!(json["outputs"].as_array().unwrap().len(), 1);
    assert_eq!(render("all", &digest).status.code(), Some(4));
    assert_eq!(render("258", &digest).status.code(), Some(2));
    let stale = render("257", &"0".repeat(64));
    assert_eq!(stale.status.code(), Some(2));
    assert_eq!(
        report(&stale)["diagnostics"][0]["code"],
        "document_source_changed"
    );
    assert_eq!(fs::read_dir(&output_dir).unwrap().count(), 1);
    assert_eq!(fs::read(root.path().join("input.pdf")).unwrap(), input);
}

#[test]
#[ignore = "set FILEFORGE_TEST_POPPLER_BIN and FILEFORGE_TEST_QPDF_EXE to local tools"]
fn slice_copies_only_selected_pages_in_source_order() {
    let root = tempfile::tempdir().unwrap();
    let output_dir = root.path().join("output");
    fs::create_dir(&output_dir).unwrap();
    let input = fixture(3);
    fs::write(root.path().join("input.pdf"), &input).unwrap();
    let poppler = std::env::var_os("FILEFORGE_TEST_POPPLER_BIN").expect("Poppler path");
    let qpdf = std::env::var_os("FILEFORGE_TEST_QPDF_EXE").expect("qpdf path");
    let digest = fileforge_core::sha256_bytes(&input);
    let slice = |pages: &str, expected: &str| {
        cli(root.path())
            .args(["pdf-slice", "input.pdf", "--trusted-input"])
            .arg("--output-dir")
            .arg(&output_dir)
            .arg("--poppler-bin")
            .arg(&poppler)
            .arg("--qpdf-exe")
            .arg(&qpdf)
            .args(["--expect-sha256", expected])
            .args(["--pages", pages])
            .output()
            .unwrap()
    };
    let output = slice("3,1", &digest);
    assert!(output.status.success(), "{}", report(&output));
    let json = report(&output);
    assert_eq!(json["page_count"], 3);
    assert_eq!(json["output_page_count"], 2);
    assert_eq!(
        json["page_map"],
        serde_json::json!([
            {"source_page": 1, "output_page": 1},
            {"source_page": 3, "output_page": 2}
        ])
    );
    let job = Path::new(json["output_dir"].as_str().unwrap());
    let manifest: Value =
        serde_json::from_slice(&fs::read(job.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest, json);
    let output = cli(job)
        .args(["document", "selected.pdf"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", report(&output));
    let json = report(&output);
    let text = json["text"].as_str().unwrap();
    assert!(text.find("SOURCE-PAGE-001").unwrap() < text.find("SOURCE-PAGE-003").unwrap());
    assert!(!text.contains("SOURCE-PAGE-002"));
    for invalid in ["4", "1,1", "all"] {
        assert_eq!(slice(invalid, &digest).status.code(), Some(2));
    }
    let stale = slice("3", &"0".repeat(64));
    assert_eq!(stale.status.code(), Some(2));
    assert_eq!(
        report(&stale)["diagnostics"][0]["code"],
        "document_source_changed"
    );
    assert_eq!(fs::read_dir(&output_dir).unwrap().count(), 1);
    assert_eq!(fs::read(root.path().join("input.pdf")).unwrap(), input);
}
