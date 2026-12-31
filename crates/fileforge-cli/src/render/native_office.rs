#[cfg(feature = "word-render-native")]
use std::io;

#[cfg(feature = "word-render-native")]
pub(crate) fn word_export(
    source: &[u8],
    source_format: &str,
    target_format: &str,
) -> io::Result<Vec<u8>> {
    if target_format == "doc" {
        return super::super::reformat::binary_word(source);
    }
    // WordCraft opens the snapshot by bytes, without a filesystem base for links.
    let document = wordcraft_engine::io::open_bytes(&format!("input.{source_format}"), source)
        .map_err(io::Error::other)?;
    wordcraft_engine::io::save_bytes(&format!("document.{target_format}"), &document)
        .map_err(io::Error::other)
}

#[cfg(feature = "pptx-render-native")]
pub(super) struct PresentationRender {
    pub pdf: Vec<u8>,
    pub mapping: Option<super::native_pdf::PageSelection>,
    pub font_check: super::font_check::FontCheck,
}

#[cfg(feature = "pptx-render-native")]
pub(super) fn presentation_pdf(
    source: &[u8],
    args: &super::RenderArgs,
    warnings: &mut Vec<serde_json::Value>,
) -> Result<PresentationRender, super::Error> {
    let load_error = |message| super::error("native_office_render_failed", message, 3);
    let (mut deck, lost_slides, import_warnings) =
        deckcraft_pptx::import_report(source).map_err(|err| load_error(err.to_string()))?;
    if !lost_slides.is_empty()
        || !(1..=super::MAX_SOURCE_PDF_PAGES as usize).contains(&deck.slides.len())
    {
        return Err(load_error(
            "DeckCraft could not import all slides within the source page budget".into(),
        ));
    }
    if !import_warnings.is_empty() {
        warnings.push(serde_json::json!({
            "code": "deckcraft_import_warnings",
            "message": "DeckCraft reported recoverable presentation import issues.",
            "count": import_warnings.len(),
            "sample": import_warnings.iter().take(8).map(|message| message.chars().take(300).collect::<String>()).collect::<Vec<_>>()
        }));
    }
    deckcraft_format::repair(&mut deck);
    let hidden_count = deck.slides.iter().filter(|slide| slide.hidden).count();
    if args.original_slides {
        for slide in &mut deck.slides {
            std::sync::Arc::make_mut(slide).hidden = false;
        }
    } else if hidden_count != 0 {
        warnings.push(serde_json::json!({
            "code": "deckcraft_pdf_hidden_slides_omitted",
            "message": "Hidden slides are omitted from the printed page sequence.",
            "count": hidden_count,
        }));
    }
    let mut options = deckcraft_pdf::PdfOptions::default();
    let mapping = if args.to != super::Target::Pdf {
        let visible: Vec<_> = deck
            .slides
            .iter()
            .enumerate()
            .filter_map(|(index, slide)| (!slide.hidden).then_some(index))
            .collect();
        let count = visible.len() as u32;
        if count == 0 {
            return Err(load_error("DeckCraft found no visible slides".into()));
        }
        let pages = super::selected_pages(args.pages.as_deref(), count)?;
        options.slides = Some(
            pages
                .iter()
                .map(|page| visible[(*page - 1) as usize])
                .collect(),
        );
        Some(super::native_pdf::PageSelection { count, pages })
    } else {
        None
    };
    let pdf = deckcraft_pdf::export(&deck, &options).map_err(|err| load_error(err.to_string()))?;
    let font_check = super::font_check::inspect(&deck, options.slides.as_deref());
    if !font_check.missing_families.is_empty() {
        warnings.push(serde_json::json!({
            "code": "deckcraft_missing_font_family",
            "message": "DeckCraft could not find one or more requested text font families. Review the rendered pages for layout changes."
        }));
    }
    Ok(PresentationRender {
        pdf,
        mapping,
        font_check,
    })
}
