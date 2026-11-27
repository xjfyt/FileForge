use std::{env, fs::File, io::Read, ops::Range, sync::OnceLock};

use quick_xml::{events::Event, Reader};
use resvg::{tiny_skia, usvg};

const MAX_SVG: usize = 256 * 1024;
const MAX_PIXELS: u64 = 2_000_000;
const MAX_FONT: u64 = 24 * 1024 * 1024;

// Keep the original SVG capitalization (viewBox, gradients and markers),
// which the HTML DOM case-folds, and do not confuse text or nested SVGs with
// the next top-level image.
pub(super) fn ranges(folded: &str) -> Vec<Range<usize>> {
    let mut matches = Vec::new();
    let mut cursor = 0usize;
    let mut depth = 0u32;
    let mut root = 0usize;
    while let Some(relative) = folded[cursor..].find('<') {
        let start = cursor + relative;
        let tag = &folded[start + 1..];
        if let Some(comment) = tag.strip_prefix("!--") {
            let Some(end) = comment.find("-->") else {
                break;
            };
            cursor = start + 4 + end + 3;
            continue;
        }
        let closing = tag.starts_with('/');
        let name = tag
            .trim_start_matches('/')
            .split(|c: char| c.is_ascii_whitespace() || matches!(c, '>' | '/'))
            .next()
            .unwrap_or_default();
        if !name.starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '!' | '?')) {
            cursor = start + 1;
            continue;
        }
        let Some(end) = tag_end(tag) else { break };
        cursor = start + 1 + end + 1;
        let self_closing = tag[..end].trim_end().ends_with('/');
        if !closing && !self_closing && matches!(name, "style" | "script" | "title" | "textarea") {
            if let Some(end) = folded[cursor..].find(&format!("</{name}")) {
                cursor += end;
            }
        }
        if name != "svg" {
            continue;
        }
        if closing && depth > 0 {
            depth -= 1;
            if depth == 0 {
                matches.push(root..cursor);
            }
        } else if !closing {
            if depth == 0 {
                root = start;
            }
            if !self_closing {
                depth += 1;
            } else if depth == 0 {
                matches.push(root..cursor);
            }
        }
    }
    matches
}

fn tag_end(tag: &str) -> Option<usize> {
    let mut quote = None;
    for (index, byte) in tag.bytes().enumerate() {
        match (quote, byte) {
            (Some(open), close) if open == close => quote = None,
            (None, b'\'' | b'"') => quote = Some(byte),
            (None, b'>') => return Some(index),
            _ => {}
        }
    }
    None
}

pub(super) struct Raster {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub css_width: f32,
    pub css_height: f32,
}

fn fontdb() -> usvg::Options<'static> {
    static FONT: OnceLock<(std::sync::Arc<usvg::fontdb::Database>, String)> = OnceLock::new();
    let (fonts, family) = FONT.get_or_init(|| {
        let mut fontdb = usvg::fontdb::Database::new();
        let configured = env::var_os("FILEFORGE_HTML_FONT").map(std::path::PathBuf::from);
        let default = if cfg!(windows) {
            "C:/Windows/Fonts/msyh.ttc"
        } else {
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc"
        };
        if let Ok(file) = File::open(configured.unwrap_or_else(|| default.into())) {
            let mut data = Vec::new();
            if file.take(MAX_FONT + 1).read_to_end(&mut data).is_ok()
                && data.len() as u64 <= MAX_FONT
            {
                fontdb.load_font_data(data);
            }
        }
        let family = fontdb
            .faces()
            .find_map(|face| face.families.first())
            .map(|(name, _)| name.clone())
            .unwrap_or_else(|| "sans-serif".into());
        fontdb.set_sans_serif_family(family.clone());
        fontdb.set_serif_family(family.clone());
        (std::sync::Arc::new(fontdb), family)
    });
    usvg::Options {
        font_family: family.clone(),
        fontdb: fonts.clone(),
        languages: vec!["zh-CN".into(), "en".into()],
        image_href_resolver: usvg::ImageHrefResolver {
            // Embedded SVGs can reference further images recursively. Limit
            // this profile to direct vector content and keep file URLs out.
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    }
}

pub(super) fn render(svg: &str, max_width: f32, max_pixels: u64) -> Option<Raster> {
    if svg.len() > MAX_SVG || max_pixels == 0 || !(max_width.is_finite() && max_width > 0.0) {
        return None;
    }
    let svg = document_root(svg)?;
    let options = fontdb();
    if svg.to_ascii_lowercase().contains("<text") && options.fontdb.faces().next().is_none() {
        return None;
    }
    let tree = usvg::Tree::from_str(&svg, &options).ok()?;
    if tree.root().children().is_empty() {
        return None;
    }
    let size = tree.size();
    let w = size.width();
    let h = size.height();
    let fit = (max_width / w).min(900.0 / h).min(1.0);
    let css_width = w * fit;
    let css_height = h * fit;
    let scale = fit * 1.5;
    let width = (css_width * 1.5).ceil() as u32;
    let height = (css_height * 1.5).ceil() as u32;
    if u64::from(width) * u64::from(height) > MAX_PIXELS.min(max_pixels) {
        return None;
    }
    let mut pixmap = tiny_skia::Pixmap::new(width, height)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    Some(Raster {
        png: pixmap.encode_png().ok()?,
        width,
        height,
        css_width,
        css_height,
    })
}

fn document_root(svg: &str) -> Option<std::borrow::Cow<'_, str>> {
    let source = svg.trim_start_matches('\u{feff}').trim();
    let mut reader = Reader::from_str(source);
    loop {
        let offset = reader.buffer_position() as usize;
        match reader.read_event().ok()? {
            Event::Decl(_) | Event::Comment(_) | Event::PI(_) => {}
            Event::Text(text) if text.as_ref().trim_ascii().is_empty() => {}
            Event::Start(root) | Event::Empty(root) if root.name().as_ref() == "svg" => {
                let root_source = source.get(offset..)?;
                for attribute in root.attributes() {
                    if attribute.ok()?.key.as_ref() == "xmlns" {
                        return Some(std::borrow::Cow::Borrowed(root_source));
                    }
                }
                return Some(std::borrow::Cow::Owned(format!(
                    "<svg xmlns=\"http://www.w3.org/2000/svg\"{}",
                    root_source.get(4..)?
                )));
            }
            _ => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn renders_local_vector_shape_without_browser() {
        let svg = r#"<svg viewBox="0 0 64 16"><rect x="0" y="0" width="64" height="16" fill="red"/></svg>"#;
        let result = super::render(svg, 64.0, super::MAX_PIXELS).unwrap();
        assert_eq!((result.width, result.height), (96, 24));
        let image = image::load_from_memory(&result.png).unwrap().to_rgba8();
        assert_eq!(image.get_pixel(48, 12).0, [255, 0, 0, 255]);
        assert!(super::render(svg, 64.0, 96 * 24 - 1).is_none());
    }

    #[test]
    fn accepts_svg_prologs_and_rejects_non_svg_roots() {
        let source = r#"<?xml version="1.0"?> <!-- generated -->
            <svg viewBox="0 0 64 16"><rect width="64" height="16"/></svg>"#;
        assert!(super::render(source, 64.0, super::MAX_PIXELS).is_some());
        assert!(super::render("<x>", 64.0, super::MAX_PIXELS).is_none());
        assert!(super::render("笑>", 64.0, super::MAX_PIXELS).is_none());
    }
}
