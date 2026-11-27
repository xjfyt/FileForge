//! Static HTML conversion adapted from FileConvert's editable Word pipeline.
use pdf_oxide::html_css::html::parse_document;

mod docx;
mod svg;

pub(super) const INPUT_LIMIT: usize = 8 * 1024 * 1024;

pub(super) fn editable_docx(source: &str) -> Result<Vec<u8>, &'static str> {
    let html = source.strip_prefix('\u{feff}').unwrap_or(source);
    let dom = parse_document(html);
    let active = dom.find_element(|tag, attributes| {
        matches!(tag, "script" | "iframe" | "canvas" | "object" | "embed")
            || attributes.iter().any(|(key, value)| {
                key.starts_with("on")
                    || (matches!(key.as_str(), "href" | "src" | "xlink:href")
                        && value
                            .trim_start()
                            .to_ascii_lowercase()
                            .starts_with("javascript:"))
            })
    });
    if active.is_some() {
        return Err("HTML conversion accepts static documents");
    }
    docx::convert(html, &dom).ok_or("HTML is outside the editable Word subset or its layout budget")
}
