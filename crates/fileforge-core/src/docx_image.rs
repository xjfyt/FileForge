//! Explicit DOCX body-inline image export, never arbitrary ZIP access or rendering.
use crate::ooxml_compat::OmissionLog;
use crate::{docx, embedded_image, jpeg_structure, xlsx, Diagnostic, Error, Policy, Report};
use serde::Serialize;
use std::{io::Read, path::Path, time::Instant};
#[derive(Serialize)]
pub struct Reference {
    pub picture_index: usize,
    pub paragraph_index: usize,
    pub start_byte: usize,
    pub end_byte: usize,
}
#[derive(Serialize)]
pub struct Metadata {
    pub format: &'static str,
    pub picture_index: usize,
    pub source_part: String,
    pub references: Vec<Reference>,
    pub bytes: usize,
    pub sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub png: Option<embedded_image::PngEvidence>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jpeg: Option<jpeg_structure::JpegEvidence>,
}
pub struct Extraction {
    pub report: Report,
    pub metadata: Option<Metadata>,
    pub bytes: Option<Vec<u8>>,
}
fn invalid() -> Error {
    Error {
        code: "invalid_picture_selection",
        message: "Picture index is outside the admitted DOCX body-inline picture subset".into(),
        exit_code: 2,
    }
}
pub fn extract(policy: &Policy, path: &Path, picture_index: usize) -> Extraction {
    let start = Instant::now();
    let mut report = Report::new(path);
    report.engine = "fileforge-docx-image-export";
    report.fidelity = "original_embedded_bytes_structure_only";
    let mut options = policy.ooxml_options();
    options.preserve_names = &["drawing"];
    let mut log = OmissionLog::default();
    let result = (|| {
        if picture_index == 0 {
            return Err(invalid());
        }
        let file = policy.open(path)?;
        let size = file.metadata().map_err(Error::io)?.len();
        report.input.size_bytes = Some(size);
        let limit = options.max_input_bytes;
        if size > limit {
            return Err(Error::security("DOCX image export source budget exceeded"));
        }
        let mut input = Vec::new();
        file.take(limit + 1)
            .read_to_end(&mut input)
            .map_err(Error::io)?;
        report.input.bytes_probed = input.len();
        if input.len() as u64 > limit {
            return Err(Error::security("DOCX image export source budget exceeded"));
        }
        let mut parts =
            xlsx::decode_parts_with_options(&input, &options, &mut log).map_err(docx::mapped)?;
        let document = docx::parse_parts_mode_with_options(
            &parts,
            false,
            true,
            None,
            false,
            options.compatibility,
            &mut log,
        )?;
        let pictures = document.pictures.as_ref().ok_or_else(invalid)?;
        let selected = pictures
            .iter()
            .find(|p| p.index == picture_index)
            .ok_or_else(invalid)?;
        let bytes = parts.remove(&selected.part).ok_or_else(invalid)?;
        let (format, png, jpeg) = match selected.declared_content_type.as_str() {
            "image/png" => ("png", Some(embedded_image::check_png(&bytes)?), None),
            "image/jpeg" => ("jpeg", None, Some(jpeg_structure::check(&bytes)?)),
            _ => return Err(invalid()),
        };
        let references = pictures
            .iter()
            .filter(|p| p.part == selected.part)
            .map(|p| Reference {
                picture_index: p.index,
                paragraph_index: p.paragraph_index,
                start_byte: p.start_byte,
                end_byte: p.end_byte,
            })
            .collect();
        let metadata = Metadata {
            format,
            picture_index,
            source_part: selected.part.clone(),
            references,
            bytes: bytes.len(),
            sha256: crate::sha256_bytes(&bytes),
            png,
            jpeg,
        };
        Ok((metadata, bytes))
    })();
    report.warnings.push(Diagnostic{code:"docx_image_structure_only".into(),message:"Original complete embedded image bytes are exported without applying DOCX size, crop, rotation, masking, occlusion, visibility or effects; pixels invisible in the document may be exposed. Only the documented PNG or baseline JPEG structural subset is checked, not full image validity. Pixel/IDAT/entropy data is not decoded or validated; malformed data can pass and downstream decoding remains risky. No sanitization, preview, OCR, rendering or external access. Original metadata may contain private text, EXIF/GPS, device data, comments and embedded thumbnails; no offsets/URLs/profiles/orientation are interpreted. Entire DOCX body-inline admission and source-wide budgets precede selection; other image payloads are not validated.".into()});
    let (metadata, bytes) = match result {
        Ok((m, b)) => {
            xlsx::apply_compatibility_losses(&mut report, log, options.compatibility);
            report.input.detected_format = Some(crate::Format::OoxmlWord);
            report.input.evidence = Some("bounded_transitional_docx_subset_parse");
            (Some(m), Some(b))
        }
        Err(e) => {
            report.losses.extend(log.into_diagnostics());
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
    Extraction {
        report,
        metadata,
        bytes,
    }
}
