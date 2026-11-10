//! Bounded EPUB stored-text extraction.
//!
//! An EPUB is a ZIP package with an OPF manifest. Text is read from the
//! documents the spine lists, in spine order, so the output follows the reading
//! order the publisher declared. Stylesheets, images, fonts and media overlays
//! are ignored; nothing is rendered.
use crate::markup::{self, Element, Node, ParseError};
use crate::textutil::normalize_lines;
use crate::{Diagnostic, Error, Format, Policy, Report};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::time::Instant;

pub const MAX_INPUT_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_TEXT_CHARS: usize = 8 * 1024 * 1024;
pub const MAX_JSON_BYTES: usize = 32 * 1024 * 1024;
const MAX_DOCUMENTS: usize = 5_000;

fn invalid(message: impl Into<String>) -> Error {
    Error {
        code: "invalid_epub",
        message: message.into(),
        exit_code: 2,
    }
}
fn unsupported(message: impl Into<String>) -> Error {
    Error {
        code: "unsupported_epub",
        message: message.into(),
        exit_code: 3,
    }
}
fn budget() -> Error {
    Error {
        code: "security_rejected",
        message: "EPUB extraction budget exceeded".into(),
        exit_code: 4,
    }
}
fn encrypted() -> Error {
    Error {
        code: "encrypted_document",
        message:
            "EPUB package declares a content document as encrypted (META-INF/encryption.xml); FileForge does not decrypt publications and returned no text."
                .into(),
        exit_code: 3,
    }
}
fn markup_error(error: ParseError) -> Error {
    match error {
        ParseError::Malformed => invalid("Malformed XML in the EPUB package"),
        ParseError::Budget => budget(),
    }
}

pub use crate::stored::{Document, ExtractionReport, Section};

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(value) = hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
                out.push(value);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Join `href` onto the directory of the document that referenced it.
///
/// A reference that climbs above the package root is rejected rather than
/// clamped, because the resolved name would no longer identify the part the
/// publication meant.
fn resolve(base_dir: &str, href: &str) -> Option<String> {
    let href = href.split(['#', '?']).next().unwrap_or("");
    if href.is_empty() {
        return None;
    }
    let href = percent_decode(href);
    let mut parts: Vec<&str> = Vec::new();
    if !href.starts_with('/') {
        for segment in base_dir.split('/').filter(|s| !s.is_empty()) {
            parts.push(segment);
        }
    }
    for segment in href.trim_start_matches('/').split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

fn directory_of(path: &str) -> &str {
    match path.rfind('/') {
        Some(index) => &path[..index],
        None => "",
    }
}

/// Find the package document the container points at.
fn opf_path(parts: &BTreeMap<String, Vec<u8>>) -> Result<String, Error> {
    let container = parts
        .get("META-INF/container.xml")
        .ok_or_else(|| invalid("EPUB package has no META-INF/container.xml"))?;
    let root = markup::parse(container).map_err(markup_error)?;
    let mut rootfiles = Vec::new();
    root.descendants("rootfile", &mut rootfiles);
    rootfiles
        .iter()
        .find_map(|element| element.attr("full-path"))
        .map(str::to_owned)
        .ok_or_else(|| invalid("EPUB container declares no rootfile full-path"))
}

struct ManifestItem {
    href: String,
    media_type: String,
}

fn read_opf(parts: &BTreeMap<String, Vec<u8>>, opf: &str) -> Result<Vec<String>, Error> {
    let bytes = parts
        .get(opf)
        .ok_or_else(|| invalid("EPUB package document is missing from the archive"))?;
    let root = markup::parse(bytes).map_err(markup_error)?;
    let base = directory_of(opf);
    let mut manifest = BTreeMap::new();
    let mut items = Vec::new();
    root.descendants("item", &mut items);
    for item in items {
        let Some(id) = item.attr("id") else { continue };
        let Some(href) = item.attr("href") else {
            continue;
        };
        let Some(path) = resolve(base, href) else {
            continue;
        };
        manifest.insert(
            id.to_owned(),
            ManifestItem {
                href: path,
                media_type: item.attr("media-type").unwrap_or("").to_owned(),
            },
        );
    }
    let mut refs = Vec::new();
    root.descendants("itemref", &mut refs);
    let mut spine = Vec::new();
    for reference in refs {
        let Some(idref) = reference.attr("idref") else {
            continue;
        };
        let Some(item) = manifest.get(idref) else {
            continue;
        };
        if !is_document(&item.media_type) {
            continue;
        }
        spine.push(item.href.clone());
    }
    Ok(spine)
}

fn is_document(media_type: &str) -> bool {
    media_type.is_empty()
        || matches!(
            media_type,
            "application/xhtml+xml" | "text/html" | "application/xml" | "text/xml"
        )
}

/// Documents named by the zip order, used when the spine is unusable.
fn fallback_documents(parts: &BTreeMap<String, Vec<u8>>) -> Vec<String> {
    parts
        .keys()
        .filter(|name| !name.starts_with("META-INF/"))
        .filter(|name| {
            let lower = name.to_ascii_lowercase();
            lower.ends_with(".xhtml") || lower.ends_with(".html") || lower.ends_with(".htm")
        })
        .cloned()
        .collect()
}

fn is_block(name: &str) -> bool {
    matches!(
        name,
        "address"
            | "article"
            | "aside"
            | "blockquote"
            | "body"
            | "caption"
            | "dd"
            | "div"
            | "dl"
            | "dt"
            | "figcaption"
            | "figure"
            | "footer"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "hr"
            | "li"
            | "main"
            | "nav"
            | "ol"
            | "p"
            | "pre"
            | "section"
            | "table"
            | "tbody"
            | "tfoot"
            | "thead"
            | "tr"
            | "ul"
    )
}

/// Byte ceiling while one document is being read. Re-counting characters on
/// every append would make a long chapter quadratic; the exact limit is
/// enforced once, in [`assemble`].
const MAX_DOCUMENT_BYTES: usize = MAX_TEXT_CHARS * 4;

fn block_text(element: &Element, out: &mut String) {
    if out.len() >= MAX_DOCUMENT_BYTES {
        return;
    }
    for child in &element.children {
        match child {
            Node::Text(text) => out.push_str(text),
            Node::Element(inner) => match inner.name.as_str() {
                // Never content: markup, styles and metadata.
                "script" | "style" | "head" | "title" | "meta" | "link" => {}
                "br" => out.push('\n'),
                "td" | "th" => {
                    if !out.is_empty() && !out.ends_with(['\n', '\t']) {
                        out.push('\t');
                    }
                    block_text(inner, out);
                }
                "img" | "image" | "hr" => {}
                name => {
                    let block = is_block(name);
                    if block && !out.is_empty() && !out.ends_with('\n') {
                        out.push('\n');
                    }
                    block_text(inner, out);
                    if block && !out.ends_with('\n') {
                        out.push('\n');
                    }
                }
            },
        }
    }
}

fn document_text(bytes: &[u8]) -> Result<(String, String), Error> {
    let root = markup::parse(bytes).map_err(markup_error)?;
    let mut titles = Vec::new();
    root.descendants("title", &mut titles);
    let title = titles.first().map(|title| title.text()).unwrap_or_default();
    let mut bodies = Vec::new();
    root.descendants("body", &mut bodies);
    let target = bodies.first().copied().unwrap_or(&root);
    let mut text = String::new();
    block_text(target, &mut text);
    Ok((title, normalize_lines(&text, false)))
}

fn assemble(sections: Vec<Section>) -> Result<Document, Error> {
    let text = normalize_lines(
        &sections
            .iter()
            .map(|section| format!("--- {} ---\n{}", section.name, section.text))
            .collect::<Vec<_>>()
            .join("\n\n"),
        false,
    );
    if text.chars().count() > MAX_TEXT_CHARS {
        return Err(budget());
    }
    if text.trim().is_empty() {
        return Err(unsupported(
            "EPUB package contains no readable document text",
        ));
    }
    Ok(Document {
        format: "epub",
        text,
        sections,
    })
}

/// Resources the package declares as encrypted.
///
/// EPUB font obfuscation also uses `META-INF/encryption.xml` but names only
/// font files, which never carry body text. A spine document in this list means
/// the text itself is locked, so it has to be refused rather than returned as
/// decoded noise.
fn encrypted_resources(parts: &BTreeMap<String, Vec<u8>>) -> Vec<String> {
    let Some(bytes) = parts.get("META-INF/encryption.xml") else {
        return Vec::new();
    };
    let Ok(root) = markup::parse(bytes) else {
        return Vec::new();
    };
    let mut references = Vec::new();
    root.descendants("CipherReference", &mut references);
    references
        .iter()
        .filter_map(|reference| reference.attr("URI"))
        .filter_map(|uri| resolve("", uri))
        .collect()
}

fn parse_package(bytes: &[u8]) -> Result<Document, Error> {
    let parts = crate::xlsx::decode_parts(bytes).map_err(|error| {
        if error.code == "invalid_xlsx" {
            invalid("EPUB package is not a readable ZIP container")
        } else {
            error
        }
    })?;
    let opf = opf_path(&parts)?;
    let mut spine = read_opf(&parts, &opf)?;
    if spine.is_empty() {
        spine = fallback_documents(&parts);
    }
    if spine.is_empty() {
        return Err(unsupported("EPUB package declares no readable documents"));
    }
    if spine.len() > MAX_DOCUMENTS {
        return Err(budget());
    }
    let locked = encrypted_resources(&parts);
    if spine.iter().any(|path| locked.contains(path)) {
        return Err(encrypted());
    }
    let mut sections = Vec::with_capacity(spine.len());
    for (index, path) in spine.iter().enumerate() {
        let Some(bytes) = parts.get(path) else {
            continue;
        };
        let (title, text) = document_text(bytes)?;
        let name = if title.trim().is_empty() {
            match path.rsplit('/').next() {
                Some(name) => name.to_owned(),
                None => format!("Document {}", index + 1),
            }
        } else {
            normalize_lines(&title, false).replace('\n', " ")
        };
        sections.push(Section { name, text });
    }
    assemble(sections)
}

pub fn extract(policy: &Policy, path: &Path) -> ExtractionReport {
    extract_opened(policy, path, policy.open(path))
}

pub(crate) fn extract_opened(
    policy: &Policy,
    path: &Path,
    file: Result<File, Error>,
) -> ExtractionReport {
    let start = Instant::now();
    let mut report = Report::new(path);
    report.engine = "fileforge-epub";
    report.fidelity = "stored_text_only_no_layout";
    let result = (|| {
        let file = file?;
        let size = file.metadata().map_err(Error::io)?.len();
        report.input.size_bytes = Some(size);
        let limit = policy.max_bytes.min(MAX_INPUT_BYTES);
        if size > limit {
            return Err(budget());
        }
        let mut bytes = Vec::new();
        let read = file.take(limit + 1).read_to_end(&mut bytes);
        report.input.bytes_probed = bytes.len();
        read.map_err(Error::io)?;
        if bytes.len() as u64 > limit {
            return Err(budget());
        }
        report.input.detected_format = Some(Format::Epub);
        report.input.evidence = Some("epub_opf_spine");
        parse_package(&bytes)
    })();
    let mut document = None;
    match result {
        Ok(parsed) => {
            report.status = "success";
            document = Some(parsed);
        }
        Err(error) => {
            report.status = "failed";
            report.exit_code = error.exit_code;
            report.diagnostics.push(Diagnostic {
                code: error.code.into(),
                message: error.message,
            });
        }
    }
    report.duration_ms = start.elapsed().as_millis();
    ExtractionReport { report, document }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testzip::package;

    const CONTAINER: &str = r#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#;

    fn opf(spine: &[&str]) -> String {
        let items: String = spine
            .iter()
            .enumerate()
            .map(|(index, href)| {
                format!(r#"<item id="i{index}" href="{href}" media-type="application/xhtml+xml"/>"#)
            })
            .collect();
        let refs: String = (0..spine.len())
            .map(|index| format!(r#"<itemref idref="i{index}"/>"#))
            .collect();
        format!(
            r#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="2.0">
                 <manifest>{items}</manifest><spine>{refs}</spine></package>"#
        )
    }

    fn chapter(title: &str, body: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html PUBLIC "-//W3C//DTD XHTML 1.1//EN" "http://www.w3.org/TR/xhtml11/DTD/xhtml11.dtd">
<html xmlns="http://www.w3.org/1999/xhtml"><head><title>{title}</title>
<style>p{{color:red}}</style></head><body>{body}</body></html>"#
        )
    }

    fn book(spine: &[(&str, &str)]) -> Vec<u8> {
        let hrefs: Vec<&str> = spine.iter().map(|(name, _)| *name).collect();
        let mut entries: Vec<(String, Vec<u8>)> = vec![
            ("mimetype".into(), b"application/epub+zip".to_vec()),
            (
                "META-INF/container.xml".into(),
                CONTAINER.as_bytes().to_vec(),
            ),
            ("OEBPS/content.opf".into(), opf(&hrefs).into_bytes()),
        ];
        for (name, content) in spine {
            entries.push((format!("OEBPS/{name}"), content.as_bytes().to_vec()));
        }
        let borrowed: Vec<(&str, &[u8])> = entries
            .iter()
            .map(|(name, data)| (name.as_str(), data.as_slice()))
            .collect();
        package(&borrowed)
    }

    #[test]
    fn spine_order_decides_reading_order() {
        let archive = book(&[
            ("ch2.xhtml", &chapter("Second", "<p>two</p>")),
            ("ch1.xhtml", &chapter("First", "<p>one</p>")),
        ]);
        let document = parse_package(&archive).unwrap();
        assert_eq!(document.format, "epub");
        assert_eq!(document.sections.len(), 2);
        assert_eq!(document.sections[0].name, "Second");
        assert!(document.text.starts_with("--- Second ---"));
        assert!(document.text.contains("--- First ---\none"));
    }

    #[test]
    fn block_elements_separate_lines_and_inline_runs_join() {
        let archive = book(&[(
            "c.xhtml",
            &chapter("T", "<h1>Head</h1><p>a <em>b</em><br/>c</p>"),
        )]);
        let document = parse_package(&archive).unwrap();
        assert_eq!(document.sections[0].text, "Head\na b\nc");
    }

    #[test]
    fn scripts_styles_and_head_are_not_text() {
        let archive = book(&[("c.xhtml", &chapter("T", "<p>x</p><script>var a=1</script>"))]);
        let document = parse_package(&archive).unwrap();
        assert_eq!(document.sections[0].text, "x");
    }

    #[test]
    fn table_cells_are_tab_delimited() {
        let archive = book(&[(
            "c.xhtml",
            &chapter("T", "<table><tr><td>a</td><td>b</td></tr></table>"),
        )]);
        let document = parse_package(&archive).unwrap();
        assert_eq!(document.sections[0].text, "a\tb");
    }

    #[test]
    fn references_cannot_climb_above_the_package_root() {
        // Two levels up from OEBPS/text is the package root, which is legal;
        // one more level is outside the package and is dropped.
        assert_eq!(
            resolve("OEBPS/text", "../../etc/passwd").as_deref(),
            Some("etc/passwd")
        );
        assert_eq!(resolve("OEBPS/text", "../../../etc/passwd"), None);
        assert_eq!(resolve("OEBPS", "../../a.xhtml"), None);
        assert_eq!(
            resolve("OEBPS/text", "../images/a.png").as_deref(),
            Some("OEBPS/images/a.png")
        );
        assert_eq!(
            resolve("", "/Text/a.xhtml").as_deref(),
            Some("Text/a.xhtml")
        );
        assert_eq!(
            resolve("OEBPS", "a%20b.xhtml").as_deref(),
            Some("OEBPS/a b.xhtml")
        );
        assert_eq!(
            resolve("OEBPS", "c.xhtml#frag").as_deref(),
            Some("OEBPS/c.xhtml")
        );
    }

    #[test]
    fn missing_spine_falls_back_to_document_order() {
        let archive = package(&[
            ("mimetype", b"application/epub+zip"),
            ("META-INF/container.xml", CONTAINER.as_bytes()),
            (
                "OEBPS/content.opf",
                br#"<?xml version="1.0"?><package><manifest/><spine/></package>"#,
            ),
            ("OEBPS/a.xhtml", chapter("A", "<p>one</p>").as_bytes()),
            ("OEBPS/b.xhtml", chapter("B", "<p>two</p>").as_bytes()),
        ]);
        let document = parse_package(&archive).unwrap();
        assert_eq!(document.sections.len(), 2);
        assert!(document.text.contains("one") && document.text.contains("two"));
    }

    #[test]
    fn encrypted_content_documents_are_refused() {
        let encryption = r#"<?xml version="1.0"?>
<encryption xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <EncryptedData><CipherData><CipherReference URI="OEBPS/c.xhtml"/></CipherData></EncryptedData>
</encryption>"#;
        let content = chapter("C", "<p>secret</p>");
        let archive = package(&[
            ("mimetype", b"application/epub+zip"),
            ("META-INF/container.xml", CONTAINER.as_bytes()),
            ("META-INF/encryption.xml", encryption.as_bytes()),
            ("OEBPS/content.opf", opf(&["c.xhtml"]).as_bytes()),
            ("OEBPS/c.xhtml", content.as_bytes()),
        ]);
        assert_eq!(
            parse_package(&archive).unwrap_err().code,
            "encrypted_document"
        );
    }

    #[test]
    fn font_obfuscation_does_not_block_the_text() {
        // Font obfuscation names a font, never a content document.
        let encryption = r#"<?xml version="1.0"?>
<encryption><EncryptedData><CipherData><CipherReference URI="OEBPS/fonts/a.otf"/></CipherData></EncryptedData></encryption>"#;
        let archive = package(&[
            ("mimetype", b"application/epub+zip"),
            ("META-INF/container.xml", CONTAINER.as_bytes()),
            ("META-INF/encryption.xml", encryption.as_bytes()),
            ("OEBPS/content.opf", opf(&["c.xhtml"]).as_bytes()),
            ("OEBPS/c.xhtml", chapter("C", "<p>readable</p>").as_bytes()),
        ]);
        assert_eq!(
            parse_package(&archive).unwrap().sections[0].text,
            "readable"
        );
    }

    #[test]
    fn package_without_container_is_invalid() {
        let archive = package(&[("mimetype", b"application/epub+zip")]);
        assert_eq!(parse_package(&archive).unwrap_err().code, "invalid_epub");
    }

    #[test]
    fn empty_publication_is_unsupported() {
        let archive = package(&[
            ("mimetype", b"application/epub+zip"),
            ("META-INF/container.xml", CONTAINER.as_bytes()),
            ("OEBPS/content.opf", opf(&["c.xhtml"]).as_bytes()),
        ]);
        assert_eq!(
            parse_package(&archive).unwrap_err().code,
            "unsupported_epub"
        );
    }
}
