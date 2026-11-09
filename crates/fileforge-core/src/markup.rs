//! Lenient XML reading shared by the ODF and EPUB extractors.
//!
//! OOXML parts are strict XML and go through the validating reader in
//! [`crate::xlsx`]. ODF and EPUB are a different problem: their documents
//! routinely carry a DOCTYPE, processing instructions and HTML named entities,
//! all of which are legal in their own dialects. This reader therefore keeps the
//! structure it needs (elements, attributes, text, numeric and named references)
//! and ignores everything else, with hard budgets so a hostile package cannot
//! exhaust memory.
use quick_xml::events::Event;
use quick_xml::{Reader, XmlVersion};

pub(crate) const MAX_NODES: usize = 200_000;
pub(crate) const MAX_DEPTH: usize = 128;
pub(crate) const MAX_TEXT_BYTES: usize = 16 * 1024 * 1024;
const MAX_ATTRIBUTES: usize = 256;

#[derive(Debug)]
pub(crate) enum Node {
    Text(String),
    Element(Element),
}

/// An element with its namespace prefix removed, so `text:p` and `t:p` (with a
/// different prefix bound to the same namespace) are both `p`.
#[derive(Debug)]
pub(crate) struct Element {
    pub(crate) name: String,
    pub(crate) attrs: Vec<(String, String)>,
    pub(crate) children: Vec<Node>,
}

impl Element {
    pub(crate) fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    pub(crate) fn is(&self, name: &str) -> bool {
        self.name == name
    }

    pub(crate) fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|child| match child {
            Node::Element(element) => Some(element),
            Node::Text(_) => None,
        })
    }

    /// All descendant text, in document order. Elements that never carry text
    /// (`script`, `style`) stop the descent.
    pub(crate) fn text(&self) -> String {
        let mut out = String::new();
        self.collect_text(&mut out);
        out
    }

    fn collect_text(&self, out: &mut String) {
        if matches!(self.name.as_str(), "script" | "style") {
            return;
        }
        for child in &self.children {
            match child {
                Node::Text(text) => out.push_str(text),
                Node::Element(element) => element.collect_text(out),
            }
        }
    }

    /// Depth-first collection of every element called `name`.
    pub(crate) fn descendants<'a>(&'a self, name: &str, out: &mut Vec<&'a Element>) {
        for child in self.elements() {
            if child.is(name) {
                out.push(child);
            }
            child.descendants(name, out);
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum ParseError {
    Malformed,
    Budget,
}

fn local(name: &[u8]) -> String {
    let name = match name.iter().rposition(|b| *b == b':') {
        Some(index) => &name[index + 1..],
        None => name,
    };
    String::from_utf8_lossy(name).into_owned()
}

/// Map a named reference to its character. Numeric references are handled by
/// the caller; only the names that actually appear in packaged documents are
/// listed, and anything else is dropped rather than passed through as markup.
fn entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "ensp" => '\u{2002}',
        "emsp" => '\u{2003}',
        "thinsp" => '\u{2009}',
        "shy" => '\u{ad}',
        "ndash" => '–',
        "mdash" => '—',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "hellip" => '…',
        "bull" => '•',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        _ => return None,
    })
}

fn push_text(stack: &mut [Element], text: &str) {
    let Some(top) = stack.last_mut() else {
        return;
    };
    if text.is_empty() {
        return;
    }
    if let Some(Node::Text(existing)) = top.children.last_mut() {
        existing.push_str(text);
    } else {
        top.children.push(Node::Text(text.to_owned()));
    }
}

fn attach(
    stack: &mut [Element],
    root: &mut Option<Element>,
    element: Element,
) -> Result<(), ParseError> {
    match stack.last_mut() {
        Some(parent) => {
            parent.children.push(Node::Element(element));
            Ok(())
        }
        None => {
            if root.is_some() {
                return Err(ParseError::Malformed);
            }
            *root = Some(element);
            Ok(())
        }
    }
}

pub(crate) fn parse(bytes: &[u8]) -> Result<Element, ParseError> {
    let mut reader = Reader::from_reader(bytes);
    let mut stack: Vec<Element> = Vec::new();
    let mut root: Option<Element> = None;
    let mut nodes = 0usize;
    let mut text_bytes = 0usize;
    loop {
        let event = reader.read_event().map_err(|_| ParseError::Malformed)?;
        match event {
            Event::Start(ref e) | Event::Empty(ref e) => {
                nodes += 1;
                if nodes > MAX_NODES || stack.len() >= MAX_DEPTH {
                    return Err(ParseError::Budget);
                }
                let mut attrs = Vec::new();
                for attribute in e.attributes() {
                    let attribute = attribute.map_err(|_| ParseError::Malformed)?;
                    let key = attribute.key.as_ref();
                    // Namespace declarations are not content.
                    if key == b"xmlns" || key.starts_with(b"xmlns:") {
                        continue;
                    }
                    if attrs.len() >= MAX_ATTRIBUTES {
                        return Err(ParseError::Budget);
                    }
                    let value = match attribute
                        .decoded_and_normalized_value(XmlVersion::Implicit1_0, reader.decoder())
                    {
                        Ok(value) => value.into_owned(),
                        Err(_) => String::from_utf8_lossy(&attribute.value).into_owned(),
                    };
                    attrs.push((local(key), value));
                }
                let element = Element {
                    name: local(e.name().as_ref()),
                    attrs,
                    children: Vec::new(),
                };
                if matches!(event, Event::Empty(_)) {
                    attach(&mut stack, &mut root, element)?;
                } else {
                    stack.push(element);
                }
            }
            Event::End(_) => {
                let element = stack.pop().ok_or(ParseError::Malformed)?;
                attach(&mut stack, &mut root, element)?;
            }
            Event::Text(ref e) => {
                let text = e
                    .xml_content(XmlVersion::Implicit1_0)
                    .map_err(|_| ParseError::Malformed)?;
                text_bytes += text.len();
                if text_bytes > MAX_TEXT_BYTES {
                    return Err(ParseError::Budget);
                }
                push_text(&mut stack, &text);
            }
            Event::CData(ref e) => {
                let text = e
                    .xml_content(XmlVersion::Implicit1_0)
                    .map_err(|_| ParseError::Malformed)?;
                text_bytes += text.len();
                if text_bytes > MAX_TEXT_BYTES {
                    return Err(ParseError::Budget);
                }
                push_text(&mut stack, &text);
            }
            Event::GeneralRef(ref e) => {
                let name = e.decode().map_err(|_| ParseError::Malformed)?;
                if let Some(character) = resolve_reference(&name).or_else(|| entity(&name)) {
                    let mut buffer = [0u8; 4];
                    push_text(&mut stack, character.encode_utf8(&mut buffer));
                }
            }
            Event::Eof => break,
            // Comments, declarations, doctypes and processing instructions
            // carry no text; ODF and EPUB both use them in normal documents.
            _ => {}
        }
    }
    if !stack.is_empty() {
        return Err(ParseError::Malformed);
    }
    root.ok_or(ParseError::Malformed)
}

fn resolve_reference(name: &str) -> Option<char> {
    let digits = name.strip_prefix('#')?;
    let code = if let Some(hex) = digits
        .strip_prefix('x')
        .or_else(|| digits.strip_prefix('X'))
    {
        u32::from_str_radix(hex, 16).ok()?
    } else {
        digits.parse::<u32>().ok()?
    };
    char::from_u32(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixed_names_are_reduced_to_local_names() {
        let element = parse(br#"<text:p xmlns:text="urn:t" text:c="3">hi</text:p>"#).unwrap();
        assert_eq!(element.name, "p");
        assert_eq!(element.attr("c"), Some("3"));
        assert_eq!(element.text(), "hi");
    }

    #[test]
    fn doctype_and_processing_instructions_are_tolerated() {
        let source = br#"<?xml version="1.0"?><?mso-application?><!DOCTYPE html><html><body>ok</body></html>"#;
        assert_eq!(parse(source).unwrap().name, "html");
    }

    #[test]
    fn named_and_numeric_references_are_decoded() {
        let element = parse(br#"<p>a&amp;b&#65;&#x4e2d;&unknown;</p>"#).unwrap();
        assert_eq!(element.text(), "a&bA中");
    }

    #[test]
    fn text_nodes_keep_document_order_across_children() {
        let element = parse(br#"<p>a<b>c</b>d</p>"#).unwrap();
        assert_eq!(element.text(), "acd");
    }

    #[test]
    fn script_bodies_are_not_text() {
        let element = parse(br#"<p>a<script>var x=1</script>b</p>"#).unwrap();
        assert_eq!(element.text(), "ab");
    }

    #[test]
    fn unclosed_document_is_rejected() {
        assert_eq!(parse(br#"<p>a"#).unwrap_err(), ParseError::Malformed);
    }
}
