//! Conservative, bounded Transitional DOCX body text extraction, not rendering.
use crate::ooxml_compat::{
    OmissionLog, OoxmlCompatibility, LOSS_EXTERNAL_TARGET, LOSS_OMITTED_RELATIONSHIP,
};
use crate::{xlsx, Diagnostic, Error, Format, Policy, Report};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    io::{Cursor, Read},
    path::Path,
    time::Instant,
};
use xlsx::Node;
pub mod fields;
pub mod images;
pub mod merged_cells;
pub mod navigation;
pub mod numbering;
mod revisions;
mod sections;
pub mod stories;
pub use revisions::RevisionView;
pub const MAX_INPUT_BYTES: u64 = xlsx::MAX_INPUT_BYTES;
pub const MAX_JSON_BYTES: usize = xlsx::MAX_JSON_BYTES;
pub const MAX_BLOCKS: usize = 10_000;
pub const MAX_TABLE_CELLS: usize = 10_000;
pub const MAX_OUTPUT_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_RELATIONSHIPS: usize = 4096;
pub const MAX_HYPERLINKS: usize = 10_000;
pub const MAX_LAYOUT_BREAKS: usize = 10_000;
pub const MAX_LINK_METADATA_BYTES: usize = 1024 * 1024;
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const VML: &str = "urn:schemas-microsoft-com:vml";
pub(crate) const DOC_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";

/// Check an admitted DOCX's main XML for a legacy VML text box followed by
/// an ordinary text run in the same paragraph. This checks XML elements only.
pub fn has_vml_textbox_order_risk(source: &[u8]) -> Result<bool, Error> {
    fn contains_textbox(node: &Node) -> bool {
        node.is(VML, "textbox") && node.children.iter().any(|child| child.is(W, "txbxContent"))
            || node.children.iter().any(contains_textbox)
    }

    fn paragraph_has_box_before_text(node: &Node) -> bool {
        if node.is(W, "p") {
            let mut seen_box = false;
            for item in node
                .children
                .iter()
                .filter(|child| child.is(W, "r"))
                .flat_map(|run| &run.children)
            {
                if seen_box && item.is(W, "t") {
                    return true;
                }
                seen_box |= item.is(W, "pict") && contains_textbox(item);
            }
        }
        node.children.iter().any(paragraph_has_box_before_text)
    }

    let mut zip = zip::ZipArchive::new(Cursor::new(source)).map_err(|_| invalid())?;
    let xml = crate::container::read_declaration(&mut zip, "word/document.xml", MAX_INPUT_BYTES)?;
    let root = xlsx::xml(&xml).map_err(mapped)?;
    if !root.is(W, "document") {
        return Err(invalid());
    }
    let body = unique(&root, "body")?.ok_or_else(invalid)?;
    Ok(paragraph_has_box_before_text(body))
}
#[derive(Debug, Serialize)]
pub struct Document {
    pub format: &'static str,
    pub blocks: Vec<Block>,
    pub text: String,
    pub markdown: String,
    pub hyperlinks: Vec<Hyperlink>,
    pub layout_breaks: Vec<LayoutBreak>,
    pub numbering: numbering::Numbering,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub header_footer_stories: Option<Vec<stories::Story>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pictures: Option<Vec<images::Picture>>,
    /// Present only in explicit merged-cell mode; indices are zero-based.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merged_cells: Option<Vec<merged_cells::MergedCell>>,
}
/// Offsets are UTF-8 byte offsets into the indexed paragraph's text.
/// Paragraph indices include table-cell paragraphs in body encounter order.
#[derive(Debug, Serialize)]
pub struct Hyperlink {
    pub paragraph_index: usize,
    pub start_byte: usize,
    pub end_byte: usize,
    pub relationship_id: Option<String>,
    pub target: Option<String>,
    pub target_mode: Option<String>,
    pub anchor: Option<String>,
}
/// Explicit source page/column breaks, not calculated pagination.
/// byte_offset points at the replacement LF in the indexed paragraph.
#[derive(Debug, Serialize)]
pub struct LayoutBreak {
    pub paragraph_index: usize,
    pub byte_offset: usize,
    pub kind: &'static str,
}
struct Relation {
    kind: String,
    target: String,
    mode: String,
}
#[derive(Default)]
struct RelationshipBudget {
    count: usize,
    bytes: usize,
}
struct Links<'a> {
    relations: &'a BTreeMap<String, Relation>,
    items: Vec<Hyperlink>,
    bytes: usize,
    numbering: numbering::Numbering,
    layout_breaks: Vec<LayoutBreak>,
    allow_page_fields: bool,
    cached_fields: Vec<fields::CachedField>,
    pictures: Option<images::Context<'a>>,
}
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Block {
    Paragraph { text: String },
    Table { rows: Vec<Vec<Vec<String>>> },
}
#[derive(Debug, Serialize)]
pub struct ExtractionReport {
    #[serde(flatten)]
    pub report: Report,
    pub document: Option<Document>,
}
/// See `xlsx::invalid`: `FILEFORGE_TRACE_INVALID` reveals the call site.
#[track_caller]
fn invalid() -> Error {
    let message = if std::env::var_os("FILEFORGE_TRACE_INVALID").is_some() {
        format!(
            "Malformed or ambiguous DOCX structure [at {}]",
            std::panic::Location::caller()
        )
    } else {
        "Malformed or ambiguous DOCX structure".into()
    };
    Error {
        code: "invalid_docx",
        message,
        exit_code: 2,
    }
}
fn unsupported(message: &str) -> Error {
    Error {
        code: "unsupported_docx",
        message: message.into(),
        exit_code: 3,
    }
}
fn budget() -> Error {
    Error::security("DOCX extraction budget exceeded")
}
pub(crate) fn mapped(e: Error) -> Error {
    match e.code {
        "invalid_xlsx" => invalid(),
        "unsupported_xlsx" => unsupported(&e.message),
        _ if e.message.contains("XLSX extraction budget") => budget(),
        _ => e,
    }
}
fn structural(n: &Node) -> Result<(), Error> {
    // Element-only content permits XML S, not arbitrary Unicode whitespace.
    // Keep this format-local; actual text and the shared XML parser are unchanged.
    if n.text
        .bytes()
        .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
    {
        Ok(())
    } else {
        Err(invalid())
    }
}
fn only(n: &Node, names: &[&str]) -> Result<(), Error> {
    structural(n)?;
    // Name the first offending element so a corpus failure is actionable.
    if let Some(c) = n
        .children
        .iter()
        .find(|c| c.namespace != W || !names.contains(&c.name.as_str()))
    {
        return Err(unsupported(&format!(
            "Unsupported DOCX element <{}> in <{}> (namespace {}); no partial document returned",
            c.name, n.name, c.namespace
        )));
    }
    Ok(())
}
fn unique<'a>(n: &'a Node, name: &str) -> Result<Option<&'a Node>, Error> {
    let mut it = n.children.iter().filter(|c| c.is(W, name));
    let first = it.next();
    if it.next().is_some() {
        return Err(invalid());
    }
    Ok(first)
}
fn append(s: &mut String, text: &str) -> Result<(), Error> {
    if s.len()
        .checked_add(text.len())
        .is_none_or(|n| n > MAX_OUTPUT_BYTES)
    {
        return Err(budget());
    }
    s.push_str(text);
    Ok(())
}
// Formatting declarations admitted only to retain table text, not to render them.
fn table_format_container(n: &Node) -> Result<(), Error> {
    structural(n)?;
    if !n.attrs.is_empty() {
        return Err(unsupported(
            "Unsupported table formatting container attributes",
        ));
    }
    let borders = matches!(n.name.as_str(), "tblBorders" | "tcBorders");
    let sides: &[&str] = if borders {
        &[
            "top", "left", "bottom", "right", "insideH", "insideV", "start", "end", "tl2br",
            "tr2bl",
        ]
    } else {
        &["top", "left", "bottom", "right", "start", "end"]
    };
    only(n, sides)?;
    let mut seen = std::collections::BTreeSet::new();
    for c in &n.children {
        structural(c)?;
        if !c.children.is_empty() || !seen.insert(c.name.as_str()) {
            return Err(invalid());
        }
        if n.name == "tblBorders" && ["tl2br", "tr2bl"].contains(&c.name.as_str()) {
            return Err(unsupported("Diagonal table borders are unsupported"));
        }
        let allowed: &[&str] = if borders {
            &[
                "val",
                "sz",
                "space",
                "color",
                "shadow",
                "frame",
                "themeColor",
                "themeTint",
                "themeShade",
            ]
        } else {
            &["w", "type"]
        };
        if c.attrs
            .keys()
            .any(|(ns, key)| ns != W || !allowed.contains(&key.as_str()))
        {
            return Err(unsupported("Unsupported table formatting attributes"));
        }
        let value = |name: &str| c.attrs.get(&(W.into(), name.into())).map(String::as_str);
        if borders {
            let style = value("val").ok_or_else(invalid)?;
            if ![
                "nil",
                "none",
                "single",
                "thick",
                "double",
                "dotted",
                "dashed",
                "dotDash",
                "dotDotDash",
                "triple",
                "wave",
                "doubleWave",
                "dashSmallGap",
                "dashDotStroked",
                "threeDEmboss",
                "threeDEngrave",
                "outset",
                "inset",
            ]
            .contains(&style)
            {
                return Err(unsupported("Unsupported table border style"));
            }
            for (name, max) in [("sz", 96u32), ("space", 31)] {
                if let Some(v) = value(name) {
                    bounded_unsigned(v, max)?;
                }
            }
            if value("color").is_some_and(|v| {
                v != "auto" && !(v.len() == 6 && v.bytes().all(|b| b.is_ascii_hexdigit()))
            }) {
                return Err(invalid());
            }
            for name in ["shadow", "frame"] {
                if value(name)
                    .is_some_and(|v| !["0", "1", "true", "false", "on", "off"].contains(&v))
                {
                    return Err(invalid());
                }
            }
            if value("themeColor").is_some_and(|v| {
                ![
                    "dark1",
                    "light1",
                    "dark2",
                    "light2",
                    "accent1",
                    "accent2",
                    "accent3",
                    "accent4",
                    "accent5",
                    "accent6",
                    "hyperlink",
                    "followedHyperlink",
                    "background1",
                    "text1",
                    "background2",
                    "text2",
                    "none",
                ]
                .contains(&v)
            }) {
                return Err(invalid());
            }
            for name in ["themeTint", "themeShade"] {
                if value(name)
                    .is_some_and(|v| v.len() != 2 || !v.bytes().all(|b| b.is_ascii_hexdigit()))
                {
                    return Err(invalid());
                }
            }
        } else {
            if value("type") != Some("dxa") {
                return Err(unsupported("Only explicit dxa table margins are supported"));
            }
            bounded_unsigned(value("w").ok_or_else(invalid)?, 31680)?;
        }
    }
    Ok(())
}
fn bounded_unsigned(v: &str, max: u32) -> Result<(), Error> {
    if v.is_empty()
        || !v.bytes().all(|b| b.is_ascii_digit())
        || v.parse::<u32>().map_or(true, |n| n > max)
    {
        return Err(invalid());
    }
    Ok(())
}
// Property trees can alter interpretation (hidden text, numbering, revisions,
// embedded objects). Admit only explicitly enumerated formatting declarations.
// A direct paragraph declaration, distinct from the w:tab text token in runs.
// Styles and numbering retain their existing validation and interpretation.
fn paragraph_tab_stops(n: &Node) -> Result<(), Error> {
    only(n, &["tab"])?;
    if !n.attrs.is_empty() {
        return Err(unsupported(
            "Unsupported custom tab stop container attributes",
        ));
    }
    if n.children.is_empty() {
        return Err(invalid());
    }
    for tab in &n.children {
        structural(tab)?;
        if !tab.children.is_empty() {
            return Err(unsupported("Nested custom tab stop content is unsupported"));
        }
        let (mut value, mut position, mut leader) = (None, None, None);
        for ((ns, key), v) in &tab.attrs {
            if ns != W {
                return Err(unsupported("Unsupported custom tab stop attributes"));
            }
            match key.as_str() {
                "val" => value = Some(v.as_str()),
                "pos" => position = Some(v.as_str()),
                "leader" => leader = Some(v.as_str()),
                _ => return Err(unsupported("Unsupported custom tab stop attributes")),
            }
        }
        let value = value.ok_or_else(invalid)?;
        if ![
            "clear", "left", "start", "center", "right", "end", "decimal", "bar", "num",
        ]
        .contains(&value)
        {
            return Err(unsupported("Unsupported custom tab stop alignment"));
        }
        if leader.is_some_and(|v| {
            !["none", "dot", "hyphen", "underscore", "heavy", "middleDot"].contains(&v)
        }) {
            return Err(unsupported("Unsupported custom tab stop leader"));
        }
        let position = position.ok_or_else(invalid)?;
        let digits = position.strip_prefix('-').unwrap_or(position);
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(unsupported(
                "Only signed decimal custom tab positions are supported",
            ));
        }
        let position: i32 = position
            .parse()
            .map_err(|_| unsupported("Unsupported custom tab position range"))?;
        // Word's implementation range, not a claim about all schema integers.
        if !(-31_680..=31_680).contains(&position) {
            return Err(unsupported("Unsupported custom tab position range"));
        }
    }
    Ok(())
}
fn property(n: &Node, allowed: &[&str]) -> Result<(), Error> {
    only(n, allowed)?;
    for c in &n.children {
        structural(c)?;
        if n.is(W, "pPr") && c.is(W, "tabs") {
            unique(n, "tabs")?;
            paragraph_tab_stops(c)?;
            continue;
        }
        if n.is(W, "pPr") && c.is(W, "numPr") {
            numbering::declaration(c)?;
            continue;
        }
        if (n.is(W, "tblPr") && ["tblBorders", "tblCellMar"].contains(&c.name.as_str()))
            || (n.is(W, "tcPr") && ["tcBorders", "tcMar"].contains(&c.name.as_str()))
        {
            unique(n, &c.name)?;
            table_format_container(c)?;
            continue;
        }
        if !c.children.is_empty() {
            return Err(unsupported(
                "Nested DOCX formatting declarations are unsupported",
            ));
        }
    }
    Ok(())
}
fn run_properties(c: &Node) -> Result<(), Error> {
    if let Some(p) = unique(c, "rPr")? {
        // This exception is local to actual run properties. Do not extend the
        // generic formatting whitelist or silently drop nested source content.
        if let Some(hint) = unique(p, "noProof")? {
            structural(hint)?;
            if !hint.children.is_empty()
                || hint.attrs.keys().any(|(ns, name)| ns != W || name != "val")
            {
                return Err(unsupported(
                    "Unsupported noProof attributes or nested content",
                ));
            }
            if hint
                .attrs
                .values()
                .any(|value| !["0", "1", "true", "false", "on", "off"].contains(&value.as_str()))
            {
                return Err(unsupported("Unsupported noProof on/off lexical value"));
            }
        }
        property(
            p,
            &[
                "rStyle",
                "rFonts",
                "noProof",
                "b",
                "bCs",
                "i",
                "iCs",
                "caps",
                "smallCaps",
                "strike",
                "dstrike",
                "outline",
                "shadow",
                "emboss",
                "imprint",
                "color",
                "spacing",
                "w",
                "kern",
                "position",
                "sz",
                "szCs",
                "highlight",
                "u",
                "effect",
                "bdr",
                "shd",
                "fitText",
                "vertAlign",
                "rtl",
                "cs",
                "lang",
                "eastAsianLayout",
            ],
        )?;
    }
    Ok(())
}
fn append_run(
    c: &Node,
    result: &mut String,
    paragraph_index: usize,
    layout_breaks: &mut Vec<LayoutBreak>,
) -> Result<(), Error> {
    append_run_with_pictures(c, result, paragraph_index, layout_breaks, None)
}
fn append_run_with_pictures(
    c: &Node,
    result: &mut String,
    paragraph_index: usize,
    layout_breaks: &mut Vec<LayoutBreak>,
    mut pictures: Option<&mut images::Context<'_>>,
) -> Result<(), Error> {
    let allowed = if pictures.is_some() {
        &[
            "rPr",
            "t",
            "tab",
            "br",
            "cr",
            "noBreakHyphen",
            "softHyphen",
            "drawing",
        ][..]
    } else {
        &["rPr", "t", "tab", "br", "cr", "noBreakHyphen", "softHyphen"][..]
    };
    only(c, allowed)?;
    run_properties(c)?;
    for t in &c.children {
        if t.name == "rPr" {
            continue;
        }
        if t.is(W, "drawing") {
            let marker = pictures.as_deref_mut().ok_or_else(invalid)?.record(
                t,
                paragraph_index,
                result.len(),
            )?;
            append(result, &marker)?;
            continue;
        }
        if !t.children.is_empty() {
            return Err(invalid());
        }
        let value = match t.name.as_str() {
            "t" => t.text.as_str(),
            "tab" => {
                structural(t)?;
                "\t"
            }
            "br" => {
                structural(t)?;
                if t.attrs
                    .keys()
                    .any(|(ns, name)| ns != W || !["type", "clear"].contains(&name.as_str()))
                {
                    return Err(unsupported("Unsupported break attributes"));
                }
                let kind = t
                    .attrs
                    .get(&(W.into(), "type".into()))
                    .map(String::as_str)
                    .unwrap_or("textWrapping");
                if !["textWrapping", "page", "column"].contains(&kind) {
                    return Err(unsupported("Unsupported break type"));
                }
                if let Some(clear) = t.attrs.get(&(W.into(), "clear".into())) {
                    if !["none", "left", "right", "all"].contains(&clear.as_str()) {
                        return Err(invalid());
                    }
                    if kind != "textWrapping" && clear != "none" {
                        return Err(unsupported(
                            "Text wrapping clearance on page/column breaks is unsupported",
                        ));
                    }
                }
                if kind != "textWrapping" {
                    if layout_breaks.len() >= MAX_LAYOUT_BREAKS {
                        return Err(budget());
                    }
                    layout_breaks.push(LayoutBreak {
                        paragraph_index,
                        byte_offset: result.len(),
                        kind: if kind == "page" { "page" } else { "column" },
                    });
                }
                "\n"
            }
            "cr" => {
                structural(t)?;
                "\n"
            }
            "noBreakHyphen" => {
                structural(t)?;
                "\u{2011}"
            }
            "softHyphen" => {
                structural(t)?;
                "\u{00ad}"
            }
            _ => return Err(invalid()),
        };
        append(result, value)?;
    }

    Ok(())
}
fn paragraph(n: &Node, paragraph_index: usize, links: &mut Links<'_>) -> Result<String, Error> {
    only(
        n,
        &[
            "pPr",
            "r",
            "hyperlink",
            "bookmarkStart",
            "bookmarkEnd",
            "proofErr",
        ],
    )?;
    if let Some(p) = unique(n, "pPr")? {
        property(
            p,
            &[
                "pStyle",
                "numPr",
                "tabs",
                "keepNext",
                "keepLines",
                "pageBreakBefore",
                "widowControl",
                "spacing",
                "ind",
                "jc",
                "outlineLvl",
                "contextualSpacing",
                "suppressAutoHyphens",
                "snapToGrid",
                "bidi",
                "textAlignment",
            ],
        )?;
    }
    if let Some(p) = unique(n, "pPr")? {
        if let Some(num) = unique(p, "numPr")? {
            links.numbering.record(paragraph_index, num)?;
        }
    }
    if let Some(p) = unique(n, "pPr")? {
        if let Some(style) = unique(p, "pStyle")? {
            links.numbering.record_style(paragraph_index, style)?;
        }
    }
    let mut result = String::new();
    let mut field_parser = fields::Parser::default();
    for c in &n.children {
        if links.allow_page_fields && field_parser.active() && !c.is(W, "r") {
            return Err(unsupported(
                "Field cannot cross non-run content or paragraph boundaries",
            ));
        }
        match c.name.as_str() {
            "pPr" => (),
            "bookmarkStart" | "bookmarkEnd" | "proofErr" => {
                structural(c)?;
                if !c.children.is_empty() {
                    return Err(invalid());
                }
            }
            "r" if links.allow_page_fields => field_parser.run(
                c,
                &mut result,
                paragraph_index,
                &mut links.layout_breaks,
                &mut links.cached_fields,
            )?,
            "r" => append_run_with_pictures(
                c,
                &mut result,
                paragraph_index,
                &mut links.layout_breaks,
                links.pictures.as_mut(),
            )?,
            "hyperlink" => {
                only(c, &["r"])?;
                // Do not silently discard alternate destinations or frame semantics.
                if c.attrs.keys().any(|(ns, name)| {
                    !((ns == R && name == "id")
                        || (ns == W && ["anchor", "history"].contains(&name.as_str())))
                }) {
                    return Err(unsupported("Unsupported hyperlink attributes"));
                }
                if c.attrs.get(&(W.into(), "history".into())).is_some_and(|v| {
                    !["0", "1", "true", "false", "on", "off"].contains(&v.as_str())
                }) {
                    return Err(invalid());
                }
                let id = c.attrs.get(&(R.into(), "id".into()));
                let anchor = c.attrs.get(&(W.into(), "anchor".into()));
                if id.is_some_and(String::is_empty)
                    || anchor.is_some_and(String::is_empty)
                    || (id.is_none() && anchor.is_none())
                {
                    return Err(invalid());
                }
                let rel = id
                    .map(|id| links.relations.get(id).ok_or_else(invalid))
                    .transpose()?;
                if rel.is_some_and(|r| r.kind != format!("{R}/hyperlink")) {
                    return Err(invalid());
                }
                let bytes = id.map_or(0, String::len)
                    + anchor.map_or(0, String::len)
                    + rel.map_or(0, |r| r.target.len() + r.mode.len());
                links.bytes = links.bytes.checked_add(bytes).ok_or_else(budget)?;
                if links.items.len() >= MAX_HYPERLINKS || links.bytes > MAX_LINK_METADATA_BYTES {
                    return Err(budget());
                }
                let start_byte = result.len();
                for run in &c.children {
                    append_run(run, &mut result, paragraph_index, &mut links.layout_breaks)?;
                }
                links.items.push(Hyperlink {
                    paragraph_index,
                    start_byte,
                    end_byte: result.len(),
                    relationship_id: id.cloned(),
                    target: rel.map(|r| r.target.clone()),
                    target_mode: rel.map(|r| r.mode.clone()),
                    anchor: anchor.cloned(),
                });
            }
            _ => return Err(invalid()),
        }
    }
    field_parser.finish()?;
    Ok(result)
}
// Context-local admission helpers. Keep validation at its existing encounter
// point: no whole-table pre-scan, new whitelist, or alternate content parser.
#[inline(always)]
fn validate_table_structure(n: &Node) -> Result<(), Error> {
    only(n, &["tblPr", "tblGrid", "tr"])?;
    if let Some(p) = unique(n, "tblPr")? {
        property(
            p,
            &[
                "tblStyle",
                "tblBorders",
                "tblCellMar",
                "tblW",
                "jc",
                "tblInd",
                "tblLayout",
                "tblLook",
                "tblCaption",
                "tblDescription",
            ],
        )?;
    }
    if let Some(grid) = unique(n, "tblGrid")? {
        property(grid, &["gridCol"])?;
    }
    Ok(())
}
#[inline(always)]
fn validate_table_row(row: &Node) -> Result<(), Error> {
    only(row, &["trPr", "tc"])?;
    if let Some(p) = unique(row, "trPr")? {
        property(p, &["cantSplit", "trHeight", "tblHeader", "jc"])?;
    }
    Ok(())
}
#[inline(always)]
fn validate_table_cell(cell: &Node) -> Result<(), Error> {
    validate_table_cell_mode(cell, false)
}
fn validate_table_cell_mode(cell: &Node, include_merges: bool) -> Result<(), Error> {
    only(cell, &["tcPr", "p"])?;
    if let Some(p) = unique(cell, "tcPr")? {
        const BASIC: &[&str] = &[
            "tcW",
            "tcBorders",
            "tcMar",
            "shd",
            "vAlign",
            "noWrap",
            "textDirection",
            "tcFitText",
            "hideMark",
        ];
        const MERGED: &[&str] = &[
            "tcW",
            "tcBorders",
            "tcMar",
            "shd",
            "vAlign",
            "noWrap",
            "textDirection",
            "tcFitText",
            "hideMark",
            "gridSpan",
            "vMerge",
        ];
        property(p, if include_merges { MERGED } else { BASIC })?;
    }
    Ok(())
}
#[inline(always)]
fn table_cell_paragraph(
    p: &Node,
    paragraphs: &mut usize,
    links: &mut Links<'_>,
    paragraph_base: usize,
) -> Result<String, Error> {
    *paragraphs += 1;
    if *paragraphs > MAX_BLOCKS {
        return Err(budget());
    }
    paragraph(p, *paragraphs - paragraph_base - 1, links)
}
#[inline(always)]
fn validate_table_cell_content(contents: &[String]) -> Result<(), Error> {
    if contents.is_empty() {
        return Err(invalid());
    }
    Ok(())
}
fn table(
    n: &Node,
    cells: &mut usize,
    paragraphs: &mut usize,
    links: &mut Links<'_>,
    paragraph_base: usize,
) -> Result<Block, Error> {
    validate_table_structure(n)?;
    let mut rows = Vec::new();
    let mut width = None;
    for row in n.children.iter().filter(|c| c.name == "tr") {
        validate_table_row(row)?;
        let mut columns = Vec::new();
        for cell in row.children.iter().filter(|c| c.name == "tc") {
            *cells += 1;
            if *cells > MAX_TABLE_CELLS {
                return Err(budget());
            }
            validate_table_cell(cell)?;
            let mut contents = Vec::new();
            for p in cell.children.iter().filter(|c| c.name == "p") {
                contents.push(table_cell_paragraph(p, paragraphs, links, paragraph_base)?);
            }
            validate_table_cell_content(&contents)?;
            columns.push(contents);
        }
        if columns.is_empty() || width.is_some_and(|w| w != columns.len()) {
            return Err(unsupported(
                "Empty or irregular DOCX table rows are unsupported",
            ));
        }
        width = Some(columns.len());
        rows.push(columns);
    }
    if rows.is_empty() {
        return Err(invalid());
    }
    Ok(Block::Table { rows })
}
fn markdown_text(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\n' => out.push_str("  \n"),
            c if c.is_ascii_punctuation() => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}
fn html_text(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\n', "<br />")
}
/// Select an output representation without changing package validation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Representation {
    Text,
    Markdown,
}
fn render(blocks: &[Block]) -> Result<(String, String), Error> {
    render_selected(blocks, None)
}
fn render_selected(
    blocks: &[Block],
    representation: Option<Representation>,
) -> Result<(String, String), Error> {
    let want_text = representation != Some(Representation::Markdown);
    let want_markdown = representation != Some(Representation::Text);
    let mut text = String::new();
    let mut md = String::new();
    for (i, b) in blocks.iter().enumerate() {
        if i > 0 {
            if want_text {
                append(&mut text, "\n\n")?;
            }
            if want_markdown {
                append(&mut md, "\n\n")?;
            }
        }
        match b {
            Block::Paragraph { text: p } => {
                if want_text {
                    append(&mut text, p)?;
                }
                if want_markdown {
                    append(&mut md, &markdown_text(p))?;
                }
            }
            Block::Table { rows } => {
                if want_markdown {
                    append(&mut md, "<table>\n")?;
                }
                for (ri, row) in rows.iter().enumerate() {
                    if want_text && ri > 0 {
                        append(&mut text, "\n")?;
                    }
                    if want_markdown {
                        append(&mut md, "<tr>")?;
                    }
                    for (ci, cell) in row.iter().enumerate() {
                        if want_text && ci > 0 {
                            append(&mut text, "\t")?;
                        }
                        if want_text {
                            append(&mut text, &cell.join("\n"))?;
                        }
                        if want_markdown {
                            append(&mut md, "<td>")?;
                            for p in cell {
                                append(&mut md, "<p>")?;
                                append(&mut md, &html_text(p))?;
                                append(&mut md, "</p>")?;
                            }
                            append(&mut md, "</td>")?;
                        }
                    }
                    if want_markdown {
                        append(&mut md, "</tr>\n")?;
                    }
                }
                if want_markdown {
                    append(&mut md, "</table>")?;
                }
            }
        }
    }
    Ok((text, md))
}
// The two compatibility arguments are threaded through every relationship
// reader so that losses are never recorded on a path that can later fail.
#[allow(clippy::too_many_arguments)]
fn relationships(
    node: &Node,
    base: &str,
    parts: &BTreeMap<String, Vec<u8>>,
    allow_hyperlinks: bool,
    strict_attributes: bool,
    budget_state: &mut RelationshipBudget,
    compat: OoxmlCompatibility,
    log: &mut OmissionLog,
) -> Result<BTreeMap<String, Relation>, Error> {
    const REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
    if !node.is(REL, "Relationships") {
        return Err(invalid());
    }
    structural(node)?;
    if strict_attributes && !node.attrs.is_empty() {
        return Err(invalid());
    }
    let mut result = BTreeMap::new();
    for n in &node.children {
        if !n.is(REL, "Relationship") || !n.children.is_empty() {
            return Err(invalid());
        }
        structural(n)?;
        if strict_attributes
            && n.attrs.keys().any(|(ns, key)| {
                !ns.is_empty() || !["Id", "Type", "Target", "TargetMode"].contains(&key.as_str())
            })
        {
            return Err(invalid());
        }
        let id = n.required("Id").map_err(mapped)?;
        let kind = n.required("Type").map_err(mapped)?;
        let raw = n.required("Target").map_err(mapped)?;
        let mode = n.attr("TargetMode").unwrap_or("Internal");
        if id.is_empty() || kind.is_empty() || raw.is_empty() {
            return Err(invalid());
        }
        if mode == "External" && compat.is_lossy() {
            // Inert metadata only: targets are recorded, never fetched.
            log.record(
                LOSS_EXTERNAL_TARGET,
                kind.rsplit('/').next().unwrap_or(kind).to_owned(),
            );
        }
        let target = match mode {
            "Internal" => {
                let target = xlsx::resolve(base, raw).map_err(mapped)?;
                if !parts.contains_key(&target) {
                    return Err(invalid());
                }
                if kind == format!("{R}/hyperlink") {
                    raw.to_owned()
                } else {
                    target
                }
            }
            "External" if allow_hyperlinks && kind == format!("{R}/hyperlink") => raw.to_owned(),
            "External" if compat.is_lossy() => raw.to_owned(),
            "External" => return Err(unsupported("Only inert external hyperlink relationships are supported; targets are never fetched")),
            _ => return Err(invalid()),
        };
        budget_state.count += 1;
        budget_state.bytes = budget_state
            .bytes
            .checked_add(id.len() + kind.len() + target.len() + mode.len())
            .ok_or_else(budget)?;
        if budget_state.count > MAX_RELATIONSHIPS || budget_state.bytes > MAX_LINK_METADATA_BYTES {
            return Err(budget());
        }
        if result
            .insert(
                id.into(),
                Relation {
                    kind: kind.into(),
                    target,
                    mode: mode.into(),
                },
            )
            .is_some()
        {
            return Err(invalid());
        }
    }
    Ok(result)
}
#[cfg(test)]
fn parse(bytes: &[u8]) -> Result<Document, Error> {
    parse_with_options(bytes, false)
}
#[cfg(test)]
fn parse_with_options(bytes: &[u8], include_stories: bool) -> Result<Document, Error> {
    if bytes.len() as u64 > MAX_INPUT_BYTES {
        return Err(budget());
    }
    let parts = xlsx::decode_parts(bytes).map_err(mapped)?;
    parse_parts(&parts, include_stories, false)
}
#[cfg(test)]
pub(crate) fn parse_parts(
    parts: &BTreeMap<String, Vec<u8>>,
    include_stories: bool,
    include_pictures: bool,
) -> Result<Document, Error> {
    parse_parts_selected(parts, include_stories, include_pictures, None)
}
#[cfg(test)]
fn parse_parts_selected(
    parts: &BTreeMap<String, Vec<u8>>,
    include_stories: bool,
    include_pictures: bool,
    representation: Option<Representation>,
) -> Result<Document, Error> {
    parse_parts_mode(
        parts,
        include_stories,
        include_pictures,
        representation,
        false,
    )
}
#[cfg(test)]
fn parse_parts_mode(
    parts: &BTreeMap<String, Vec<u8>>,
    include_stories: bool,
    include_pictures: bool,
    representation: Option<Representation>,
    include_merges: bool,
) -> Result<Document, Error> {
    parse_parts_mode_with_options(
        parts,
        include_stories,
        include_pictures,
        representation,
        include_merges,
        OoxmlCompatibility::Strict,
        &mut OmissionLog::default(),
    )
}

/// Compatibility-aware body parser. The strict wrapper above keeps every
/// existing unit test on the historical admission policy.
pub(crate) fn parse_parts_mode_with_options(
    parts: &BTreeMap<String, Vec<u8>>,
    include_stories: bool,
    include_pictures: bool,
    representation: Option<Representation>,
    include_merges: bool,
    compat: OoxmlCompatibility,
    log: &mut OmissionLog,
) -> Result<Document, Error> {
    parse_body(
        parts,
        include_stories,
        include_pictures,
        representation,
        include_merges,
        compat,
        log,
        None,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn parse_body(
    parts: &BTreeMap<String, Vec<u8>>,
    include_stories: bool,
    include_pictures: bool,
    representation: Option<Representation>,
    include_merges: bool,
    compat: OoxmlCompatibility,
    log: &mut OmissionLog,
    mut navigation: Option<&mut navigation::Metadata>,
    revision_view: Option<RevisionView>,
) -> Result<Document, Error> {
    if include_merges && (include_stories || include_pictures) {
        return Err(unsupported(
            "Merged cells cannot be combined with pictures or auxiliary stories",
        ));
    }
    if include_stories && include_pictures {
        return Err(unsupported(
            "Pictures and auxiliary stories cannot be combined",
        ));
    }
    let extended = include_stories || include_pictures;
    let mut xml_nodes = 0;
    // Picture admission and export share this single parsed XML graph. Non-.xml
    // metadata targets are parsed and charged when their relationship is resolved.
    let mut parsed = BTreeMap::new();
    if include_pictures {
        for (name, data) in parts {
            if name.ends_with(".xml") || name.ends_with(".rels") {
                let node = xlsx::xml(data).map_err(mapped)?;
                stories::count_xml(&node, &mut xml_nodes)?;
                parsed.insert(name.clone(), node);
            }
        }
    }
    let type_node = if include_pictures {
        parsed.remove("[Content_Types].xml").ok_or_else(invalid)?
    } else {
        xlsx::part_xml(parts, "[Content_Types].xml").map_err(mapped)?
    };
    let picture_types = if include_pictures {
        Some(xlsx::ContentTypes::parse(&type_node).map_err(mapped)?)
    } else {
        None
    };
    let types = xlsx::content_types(&type_node).map_err(mapped)?;
    let mut relationship_budget = RelationshipBudget::default();
    let mut document_relations = BTreeMap::new();
    // Parse .xml-named parts and validate .rels-named relationship parts,
    // including omitted metadata. This is not full package/schema validation.
    for (name, data) in parts {
        if name.to_ascii_lowercase().ends_with("vbaproject.bin") {
            return Err(unsupported("Macro-enabled packages are unsupported"));
        }
        if name.ends_with(".xml") && !include_pictures {
            if name == "[Content_Types].xml" {
                // Already fully parsed above, and still owned in this scope.
                // Charge the original tree at the same traversal position; do
                // not retain other trees or bypass any XML/aggregate budget.
                if extended {
                    stories::count_xml(&type_node, &mut xml_nodes)?;
                }
            } else {
                let node = xlsx::xml(data).map_err(mapped)?;
                if extended {
                    stories::count_xml(&node, &mut xml_nodes)?;
                }
            }
        }
        if name.ends_with(".rels") && name != "_rels/.rels" {
            let (base, file) = name.rsplit_once("/_rels/").ok_or_else(invalid)?;
            let source = format!("{base}/{}", file.strip_suffix(".rels").ok_or_else(invalid)?);
            if !parts.contains_key(&source) {
                return Err(invalid());
            }
            let rel_node = if include_pictures {
                parsed.remove(name).ok_or_else(invalid)?
            } else {
                xlsx::xml(data).map_err(mapped)?
            };
            if extended && !include_pictures {
                stories::count_xml(&rel_node, &mut xml_nodes)?;
            }
            let rels = relationships(
                &rel_node,
                base,
                parts,
                source == "word/document.xml",
                extended,
                &mut relationship_budget,
                compat,
                log,
            )?;
            for r in rels.values() {
                if !["styles", "settings", "webSettings", "fontTable", "theme", "numbering", "customXml", "customXmlProps"]
                    .iter()
                    .any(|s| r.kind == format!("{R}/{s}"))
                    && r.kind != "http://schemas.microsoft.com/office/2007/relationships/stylesWithEffects"
                    && !(source=="word/document.xml" && r.kind==format!("{R}/hyperlink"))
                    && !(include_pictures && source=="word/document.xml" && r.kind==format!("{R}/image"))
                    && !(include_stories && source=="word/document.xml" && [format!("{R}/header"),format!("{R}/footer")].contains(&r.kind))
                {
                    if compat.is_lossy() {
                        // Non-body relationship (image, header/footer, notes,
                        // glossary, custom XML). Its target part is still
                        // admitted and never interpreted; the omission is
                        // declared so the caller cannot mistake this for a
                        // complete document.
                        log.record(
                            LOSS_OMITTED_RELATIONSHIP,
                            r.kind.rsplit('/').next().unwrap_or(&r.kind).to_owned(),
                        );
                        continue;
                    }
                    return Err(unsupported("Only body text with supported metadata relationships is supported; headers, footers, notes and embedded content are unsupported"));
                }
            }
            if source == "word/document.xml" {
                document_relations = rels;
            }
        }
    }
    let root_relations = if include_pictures {
        parsed.remove("_rels/.rels").ok_or_else(invalid)?
    } else {
        xlsx::part_xml(parts, "_rels/.rels").map_err(mapped)?
    };
    if extended && !include_pictures {
        stories::count_xml(&root_relations, &mut xml_nodes)?;
    }
    let roots = relationships(
        &root_relations,
        "",
        parts,
        false,
        extended,
        &mut relationship_budget,
        compat,
        log,
    )?;
    let mut docs = roots
        .values()
        .filter(|r| r.kind == format!("{R}/officeDocument"));
    let doc = docs.next().ok_or_else(invalid)?;
    if docs.next().is_some() {
        return Err(invalid());
    }
    if doc.target != "word/document.xml"
        || types.get(&doc.target).map(String::as_str) != Some(DOC_TYPE)
    {
        return Err(unsupported(
            "Only conventional Transitional DOCX word/document.xml is supported",
        ));
    }
    let mut root = if include_pictures {
        parsed.remove(&doc.target).ok_or_else(invalid)?
    } else {
        xlsx::part_xml(parts, &doc.target).map_err(mapped)?
    };
    if !root.is(W, "document") {
        return Err(unsupported(
            "Only Transitional WordprocessingML is supported",
        ));
    }
    if let Some(view) = revision_view {
        // Validate both sides against the original tree. Lossy normalization
        // can otherwise hide unsupported revisions in formatting or drawings.
        revisions::project(&mut root, view)?;
        if compat.is_lossy() {
            crate::ooxml_compat::normalize_projected_docx(&mut root, log).map_err(mapped)?;
        }
    }
    only(&root, &["body"])?;
    unique(&root, "body")?.ok_or_else(invalid)?;
    let story_requests = if include_stories {
        Some(stories::references(&mut root, &document_relations)?)
    } else {
        sections::discard_body_declarations(&mut root)?;
        None
    };
    let body = unique(&root, "body")?.ok_or_else(invalid)?;
    only(body, &["p", "tbl", "sectPr"])?;
    if let Some(p) = unique(body, "sectPr")? {
        property(
            p,
            &[
                "pgSz",
                "pgMar",
                "cols",
                "docGrid",
                "type",
                "titlePg",
                "textDirection",
                "bidi",
                "rtlGutter",
                "formProt",
                "vAlign",
            ],
        )?;
        if body.children.last().is_none_or(|n| n.name != "sectPr") {
            return Err(invalid());
        }
    }
    let mut metadata_part =
        |kind: &str, content_type: &str| -> Result<Option<(String, Node)>, Error> {
            let mut matches = document_relations
                .values()
                .filter(|r| r.kind == format!("{R}/{kind}"));
            let result = matches.next();
            if matches.next().is_some() {
                return Err(invalid());
            }
            result
                .map(|r| {
                    if types.get(&r.target).map(String::as_str) != Some(content_type) {
                        return Err(invalid());
                    }
                    let node = if include_pictures && r.target.ends_with(".xml") {
                        parsed.remove(&r.target).ok_or_else(invalid)?
                    } else {
                        xlsx::part_xml(parts, &r.target).map_err(mapped)?
                    };
                    if extended && !r.target.ends_with(".xml") {
                        stories::count_xml(&node, &mut xml_nodes)?;
                    }
                    Ok((r.target.clone(), node))
                })
                .transpose()
        };
    let numbering_part = metadata_part(
        "numbering",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml",
    )?;
    let styles_part = metadata_part(
        "styles",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml",
    )?;
    if let Some(nav) = &mut navigation {
        nav.read_declarations(
            &roots,
            &types,
            parts,
            styles_part.as_ref().map(|(_, node)| node),
        )?;
    }
    let mut numbering = numbering::parse(
        numbering_part.as_ref().map(|(_, n)| n),
        styles_part.as_ref().map(|(_, n)| n),
    )?;
    numbering.set_sources(numbering_part.map(|(p, _)| p), styles_part.map(|(p, _)| p))?;
    let mut links = Links {
        relations: &document_relations,
        items: Vec::new(),
        bytes: 0,
        numbering,
        layout_breaks: Vec::new(),
        allow_page_fields: false,
        cached_fields: Vec::new(),
        pictures: picture_types
            .as_ref()
            .map(|types| images::Context::new(&document_relations, types)),
    };
    let mut blocks = Vec::new();
    let mut block_count = 0;
    let mut merged_cells = include_merges.then(Vec::new);
    let mut paragraphs = 0;
    let mut cells = 0;
    for n in &body.children {
        if n.name == "sectPr" {
            continue;
        }
        if block_count >= MAX_BLOCKS {
            return Err(budget());
        }
        let block = if n.name == "p" {
            paragraphs += 1;
            if paragraphs > MAX_BLOCKS {
                return Err(budget());
            }
            Block::Paragraph {
                text: paragraph(n, paragraphs - 1, &mut links)?,
            }
        } else if let Some(merges) = &mut merged_cells {
            merged_cells::table(
                n,
                &mut cells,
                &mut paragraphs,
                &mut links,
                block_count,
                merges,
            )?
        } else {
            table(n, &mut cells, &mut paragraphs, &mut links, 0)?
        };
        block_count += 1;
        if let Some(nav) = &mut navigation {
            if !nav.record(block_count, n, &block)? {
                continue;
            }
        }
        blocks.push(block);
    }
    let (text, markdown) = if navigation.is_some() {
        (String::new(), String::new())
    } else {
        render_selected(&blocks, representation)?
    };
    let mut totals = stories::Totals {
        blocks: block_count,
        paragraphs,
        cells,
        text_bytes: text.len(),
        markdown_bytes: markdown.len(),
        breaks: links.layout_breaks.len(),
        xml_nodes,
        fields: 0,
        field_metadata_bytes: 0,
        style_reference_bytes: links
            .numbering
            .paragraph_styles
            .iter()
            .map(|s| s.style_id.len())
            .sum(),
    };
    let primary_style_ids = links
        .numbering
        .style_declarations
        .iter()
        .map(|s| s.id.as_str())
        .collect();
    let header_footer_stories = story_requests
        .map(|requests| stories::extract(requests, parts, &types, &mut totals, &primary_style_ids))
        .transpose()?;
    let pictures = links.pictures.map(images::Context::finish).transpose()?;
    Ok(Document {
        format: "docx",
        blocks,
        text,
        markdown,
        hyperlinks: links.items,
        layout_breaks: links.layout_breaks,
        numbering: links.numbering,
        header_footer_stories,
        pictures,
        merged_cells,
    })
}
/// All-or-error extraction through the confined input handle. Does not write files.
pub fn extract(policy: &Policy, path: &Path) -> ExtractionReport {
    extract_with_stories(policy, path, false)
}

/// Read the ordinary body projection and bind its report to the exact admitted bytes.
pub fn extract_body_with_revision(
    policy: &Policy,
    path: &Path,
    expected_sha256: Option<&str>,
) -> ExtractionReport {
    extract_body_view(policy, path, expected_sha256, None)
}

pub(crate) fn extract_body_view(
    policy: &Policy,
    path: &Path,
    expected_sha256: Option<&str>,
    view: Option<RevisionView>,
) -> ExtractionReport {
    // Validate before opening the source. Keep a failed open as a report diagnostic.
    let source = (|| {
        if let Some(expected) = expected_sha256 {
            crate::validate_expected_sha256(expected)?;
        }
        policy.open(path)
    })();
    extract_opened_mode(
        policy,
        path,
        ExtractionMode {
            revision: Some(SourceRevision {
                expected_sha256,
                view,
            }),
            ..ExtractionMode::default()
        },
        source,
    )
}
/// Opt-in isolated header/footer stories; body representations remain body-only.
pub fn extract_with_stories(
    policy: &Policy,
    path: &Path,
    include_stories: bool,
) -> ExtractionReport {
    extract_opened(policy, path, include_stories, policy.open(path))
}
pub(crate) fn extract_opened(
    policy: &Policy,
    path: &Path,
    include_stories: bool,
    file: Result<std::fs::File, Error>,
) -> ExtractionReport {
    extract_opened_options(policy, path, include_stories, false, file)
}
pub fn extract_with_pictures(policy: &Policy, path: &Path) -> ExtractionReport {
    extract_opened_options(policy, path, false, true, policy.open(path))
}
pub(crate) fn extract_opened_options(
    policy: &Policy,
    path: &Path,
    include_stories: bool,
    include_pictures: bool,
    file: Result<std::fs::File, Error>,
) -> ExtractionReport {
    extract_opened_selected(policy, path, include_stories, include_pictures, None, file)
}
/// Complete source validation, with only the requested body representation built.
/// Does not expose a partial Document as a full extraction report.
pub fn extract_representation(
    policy: &Policy,
    path: &Path,
    representation: Representation,
) -> (Report, Option<String>) {
    let extracted = extract_opened_selected(
        policy,
        path,
        false,
        false,
        Some(representation),
        policy.open(path),
    );
    let content = extracted.document.map(|document| match representation {
        Representation::Text => document.text,
        Representation::Markdown => document.markdown,
    });
    (extracted.report, content)
}
pub(crate) fn extract_opened_for_html(
    policy: &Policy,
    path: &Path,
    include_pictures: bool,
    include_merges: bool,
    file: Result<std::fs::File, Error>,
) -> ExtractionReport {
    // Keep the body-text budget without building unused Markdown.
    extract_opened_mode(
        policy,
        path,
        ExtractionMode {
            include_pictures,
            include_merges,
            representation: Some(Representation::Text),
            ..ExtractionMode::default()
        },
        file,
    )
}

fn extract_opened_selected(
    policy: &Policy,
    path: &Path,
    include_stories: bool,
    include_pictures: bool,
    representation: Option<Representation>,
    file: Result<std::fs::File, Error>,
) -> ExtractionReport {
    extract_opened_mode(
        policy,
        path,
        ExtractionMode {
            include_stories,
            include_pictures,
            representation,
            ..ExtractionMode::default()
        },
        file,
    )
}
/// Explicit gridSpan/vMerge support in a full body report, without visual rendering.
pub fn extract_with_merged_cells(policy: &Policy, path: &Path) -> ExtractionReport {
    extract_opened_mode(
        policy,
        path,
        ExtractionMode {
            include_merges: true,
            ..ExtractionMode::default()
        },
        policy.open(path),
    )
}

struct SourceRevision<'a> {
    expected_sha256: Option<&'a str>,
    view: Option<RevisionView>,
}

#[derive(Default)]
struct ExtractionMode<'a> {
    include_stories: bool,
    include_pictures: bool,
    representation: Option<Representation>,
    include_merges: bool,
    revision: Option<SourceRevision<'a>>,
}

fn extract_opened_mode(
    policy: &Policy,
    path: &Path,
    mode: ExtractionMode<'_>,
    file: Result<std::fs::File, Error>,
) -> ExtractionReport {
    let ExtractionMode {
        include_stories,
        include_pictures,
        representation,
        include_merges,
        revision,
    } = mode;
    let start = Instant::now();
    let mut report = Report::new(path);
    report.engine = "fileforge-docx-subset";
    let mut options = policy.ooxml_options();
    // `w:drawing` is inert decoration for plain text extraction, but the
    // explicit `--include-pictures` command needs it to emit picture markers.
    if include_pictures {
        options.preserve_names = &["drawing"];
    }
    let mut log = OmissionLog::default();
    let result = (|| {
        let bytes = read_input(file?, options.max_input_bytes, &mut report)?;
        if let Some(revision) = &revision {
            let digest = crate::sha256_bytes(&bytes);
            if let Some(expected) = revision.expected_sha256 {
                crate::check_expected_sha256(expected, &digest)?;
            }
            report.input.size_bytes = Some(bytes.len() as u64);
            report.input.bytes_hashed = report.input.size_bytes;
            report.input.sha256 = Some(digest);
        }
        if let Some(view) = revision.and_then(|r| r.view) {
            let parts = revisions::decode_parts(&bytes, &options, &mut log)?;
            return parse_body(
                &parts,
                false,
                false,
                None,
                false,
                options.compatibility,
                &mut log,
                None,
                Some(view),
            );
        }
        let parts = xlsx::decode_parts_with_options(&bytes, &options, &mut log).map_err(mapped)?;
        parse_parts_mode_with_options(
            &parts,
            include_stories,
            include_pictures,
            representation,
            include_merges,
            options.compatibility,
            &mut log,
        )
    })();
    let document = match result {
        Ok(doc) => {
            report.input.detected_format = Some(Format::OoxmlWord);
            report.input.evidence = Some("bounded_transitional_docx_subset_parse");
            report.fidelity = if include_merges {
                "stored_body_text_and_merge_geometry"
            } else if include_pictures {
                "stored_body_text_and_inline_picture_references"
            } else if include_stories {
                "stored_body_and_separate_header_footer_stories"
            } else {
                "body_text_only"
            };
            xlsx::apply_compatibility_losses(&mut report, log, options.compatibility);
            if !doc.hyperlinks.is_empty() {
                report.warnings.push(Diagnostic {
                    code: "docx_hyperlinks".into(),
                    message: "Stored hyperlink targets are untrusted inert metadata and may contain private paths or tokens. They are not fetched, safety-checked or emitted as active links; text and HTML representations preserve labels only.".into(),
                });
            }
            if include_merges && representation.is_none() {
                report.warnings.push(Diagnostic {code:"docx_merged_cells".into(),message:"Explicit body gridSpan/vMerge subset. Zero-based merged_cells metadata records anchor geometry; rows, text and Markdown use a rectangular grid with empty covered positions and anchor text only. Markdown does not render merged geometry. Vertical continuation paragraphs must be empty; paragraph indices still count them. Legacy hMerge, omitted grid positions, nested tables and nonempty continuation cells are unsupported. No visual layout, style inheritance or visibility is resolved; default extraction and conversions still reject merges.".into()});
            }
            if include_pictures {
                report.warnings.push(Diagnostic {code:"docx_inline_pictures".into(),message:"Explicit body-inline picture references and generated missing-image text markers only, in XML order; not visual reading order or rendering. Image payloads are not checked, decoded, exported or OCR-read by extraction. Source names/alt text are untrusted metadata, not body text. Layout, size, crop, rotation, effects and visibility are not applied; default extraction and conversion still reject pictures. Raw image export is a separate explicit file command and may expose otherwise invisible pixels and private metadata.".into()});
            }
            if include_stories {
                report.warnings.push(Diagnostic { code:"docx_header_footer_stories".into(), message:"Header/footer parts are separate stored-text stories, never appended to body representations. References are declarations only; page counts, section application, inheritance, visibility and visual order are not resolved. Shared parts are returned once in lexical part order. Auxiliary paragraph/run/table style references remain unresolved and may imply hidden text or missing generated numbering; numbering declarations, hyperlinks, unsupported fields and embedded content are unsupported; PAGE/NUMPAGES text is source cache only, may be stale or arbitrary and is never evaluated, refreshed or verified against actual page counts; compatibility prefix declarations never authorize skipping unknown content; no external relationships are followed.".into() });
            }
            report.notices.push(Diagnostic{code:"docx_subset".into(),message:"Stored body text only, in XML order; not visible/rendered text. Paragraphs and simple rectangular table cells are preserved; admitted table/cell borders and explicit dxa margins are formatting declarations only and are not reproduced; plain text uses tabs between cells. Markdown escapes text and uses HTML tables without inventing headers. Explicit page/column breaks become LF with source metadata; actual pagination and column layout are not calculated. Formatting, styles, pagination, bookmarks, proofing marks and auxiliary custom XML are not reproduced. Supported direct noProof hints are validated but not applied; spelling and grammar checks are not performed. Supported direct custom tab stop positions, alignment and leaders are validated but ignored; stored TAB characters are preserved, without visual alignment, generated leaders or style inheritance. Supported body paragraph section settings are validated and ignored without adding page/column breaks, changing paragraph order or reading auxiliary stories for output; page size, margins, columns and first-page layout are not rendered. Selected numbering and primary-style declarations are retained as metadata only. Style inheritance, visibility and visual reading order are unresolved; inherited hidden text may be included, and generated list labels are not produced. Numbering metadata contains direct declarations only; defaults, style links, conditional/table styles and stylesWithEffects are not resolved. Markdown whitespace may normalize when rendered; structured blocks and plain text preserve source text. Unsupported content fails the entire extraction; hyperlink targets are untrusted inert metadata, never fetched, safety-checked or emitted as live Markdown links. Targets may retain sensitive query values or credentials; review before sharing the report. Anchors are unresolved; other external relationships are rejected.".into()});
            Some(doc)
        }
        Err(e) => {
            report.status = "failed";
            report.exit_code = e.exit_code;
            report.diagnostics.push(Diagnostic {
                code: e.code.into(),
                message: e.message,
            });
            report.losses.extend(log.into_diagnostics());
            None
        }
    };
    report.duration_ms = start.elapsed().as_millis();
    ExtractionReport { report, document }
}

fn read_input(file: std::fs::File, limit: u64, report: &mut Report) -> Result<Vec<u8>, Error> {
    let size = file.metadata().map_err(Error::io)?.len();
    report.input.size_bytes = Some(size);
    if size > limit {
        return Err(budget());
    }
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(Error::io)?;
    report.input.bytes_probed = bytes.len();
    if bytes.len() as u64 > limit {
        return Err(budget());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    mod revision_views;
    fn archive(parts: &[(String, String)], deflated: bool) -> Vec<u8> {
        let mut out = Vec::new();
        let mut directory = Vec::new();
        for (name, text) in parts {
            let bytes = text.as_bytes();
            let offset = out.len();
            let data = if deflated {
                let mut e =
                    flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                e.write_all(bytes).unwrap();
                e.finish().unwrap()
            } else {
                bytes.to_vec()
            };
            let mut local = vec![0u8; 30];
            local[..4].copy_from_slice(b"PK\x03\x04");
            local[8..10].copy_from_slice(&(if deflated { 8u16 } else { 0 }).to_le_bytes());
            local[14..18].copy_from_slice(&crc32fast::hash(bytes).to_le_bytes());
            local[18..22].copy_from_slice(&(data.len() as u32).to_le_bytes());
            local[22..26].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
            local[26..28].copy_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend(&local);
            out.extend(name.as_bytes());
            out.extend(&data);
            let mut central = vec![0u8; 46];
            central[..4].copy_from_slice(b"PK\x01\x02");
            central[10..12].copy_from_slice(&local[8..10]);
            central[16..28].copy_from_slice(&local[14..26]);
            central[28..30].copy_from_slice(&(name.len() as u16).to_le_bytes());
            central[42..46].copy_from_slice(&(offset as u32).to_le_bytes());
            directory.extend(central);
            directory.extend(name.as_bytes());
        }
        let mut end = vec![0u8; 22];
        end[..4].copy_from_slice(b"PK\x05\x06");
        end[8..10].copy_from_slice(&(parts.len() as u16).to_le_bytes());
        end[10..12].copy_from_slice(&(parts.len() as u16).to_le_bytes());
        end[12..16].copy_from_slice(&(directory.len() as u32).to_le_bytes());
        end[16..20].copy_from_slice(&(out.len() as u32).to_le_bytes());
        out.extend(directory);
        out.extend(end);
        out
    }

    const REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
    const TYPES: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
    fn fixture(body: &str) -> Vec<(String, String)> {
        vec![
            (
                "[Content_Types].xml".into(),
                format!(
                    r#"<Types xmlns="{TYPES}"><Override PartName="/word/document.xml" ContentType="{DOC_TYPE}"/></Types>"#
                ),
            ),
            (
                "_rels/.rels".into(),
                format!(
                    r#"<Relationships xmlns="{REL}"><Relationship Id="main" Type="{R}/officeDocument" Target="word/document.xml"/></Relationships>"#
                ),
            ),
            (
                "word/document.xml".into(),
                format!(r#"<w:document xmlns:w="{W}"><w:body>{body}</w:body></w:document>"#),
            ),
        ]
    }
    fn body(s: &str) -> Result<Document, Error> {
        parse(&archive(&fixture(s), true))
    }
    // Ordinary hand-authored table examples, using the existing valid package fixture.
    fn merged_body(source: &str) -> Document {
        let parts = fixture(source)
            .into_iter()
            .map(|(name, xml)| (name, xml.into_bytes()))
            .collect();
        parse_parts_mode(&parts, false, false, None, true).unwrap()
    }
    #[test]
    fn merged_cells_confined_public_api_reports_geometry() {
        let source = r#"<w:tbl>
            <w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>中文 anchor</w:t></w:r></w:p><w:p><w:r><w:t>Second</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/><w:vMerge/></w:tcPr><w:p/></w:tc></w:tr>
            </w:tbl>"#;
        let dir = tempfile::tempdir().unwrap();
        let policy = Policy::new(dir.path(), MAX_INPUT_BYTES).unwrap();
        // Both ordinary stored and deflated packages exercise the confined handle
        // and complete extraction report, rather than only the XML entrypoint.
        for deflated in [false, true] {
            let bytes = archive(&fixture(source), deflated);
            std::fs::write(dir.path().join("merged.docx"), &bytes).unwrap();
            let report = extract_with_merged_cells(&policy, Path::new("merged.docx"));
            assert_eq!(report.report.exit_code, 0);
            assert_eq!(
                report.report.fidelity,
                "stored_body_text_and_merge_geometry"
            );
            assert_eq!(report.report.input.size_bytes, Some(bytes.len() as u64));
            assert!(report
                .report
                .warnings
                .iter()
                .any(|w| w.code == "docx_merged_cells"));
            let document = report.document.unwrap();
            assert_eq!(document.text, "中文 anchor\nSecond\t\n\t");
            assert_eq!(
                serde_json::to_value(document.merged_cells).unwrap(),
                serde_json::json!([
                    {"block_index": 0, "row_index": 0, "column_index": 0, "row_span": 2, "column_span": 2}
                ])
            );
            let default = extract(&policy, Path::new("merged.docx"));
            assert_eq!(default.report.exit_code, 3);
            assert!(default.document.is_none());
            assert!(default
                .report
                .diagnostics
                .iter()
                .any(|d| d.code == "unsupported_docx"));
        }
    }
    #[test]
    fn merged_cells_opt_in_preserves_plain_table_serialization() {
        let source = "<w:tbl><w:tr><w:tc><w:p><w:r><w:t>A</w:t></w:r></w:p></w:tc></w:tr></w:tbl>";
        let default = body(source).unwrap();
        let merged = merged_body(source);
        let default_json = serde_json::to_value(&default).unwrap();
        let mut merged_json = serde_json::to_value(&merged).unwrap();
        assert!(default_json.get("merged_cells").is_none());
        assert_eq!(merged_json["merged_cells"], serde_json::json!([]));
        merged_json.as_object_mut().unwrap().remove("merged_cells");
        assert_eq!(default_json, merged_json);
    }
    #[test]
    fn merged_cells_opt_in_preserves_combined_anchor_and_blank_grid() {
        let source = r#"<w:p><w:r><w:t>Intro</w:t></w:r></w:p>
            <w:tbl><w:tblGrid><w:gridCol w:w="100"/><w:gridCol w:w="100"/><w:gridCol w:w="100"/></w:tblGrid>
            <w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>A &amp; B</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>C</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/><w:vMerge/></w:tcPr><w:p/></w:tc><w:tc><w:p><w:r><w:t>D</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
        // The same normal merged table remains unsupported without explicit opt-in.
        assert_eq!(body(source).unwrap_err().code, "unsupported_docx");
        let document = merged_body(source);
        assert_eq!(document.text, "Intro\n\nA & B\t\tC\n\t\tD");
        assert!(document
            .markdown
            .contains("<td><p>A &amp; B</p></td><td></td><td><p>C</p></td>"));
        let merges = document.merged_cells.as_ref().unwrap();
        assert_eq!(merges.len(), 1);
        let anchor = &merges[0];
        assert_eq!(
            (anchor.block_index, anchor.row_index, anchor.column_index),
            (1, 0, 0)
        );
        assert_eq!((anchor.row_span, anchor.column_span), (2, 2));
        let Block::Table { rows } = &document.blocks[1] else {
            panic!("table expected")
        };
        assert_eq!(rows[0][0], vec!["A & B"]);
        assert!(rows[0][1].is_empty());
        assert!(rows[1][0].is_empty());
        assert!(rows[1][1].is_empty());
    }
    #[test]
    fn merged_cells_separate_horizontal_and_vertical_tables() {
        let source = r#"<w:tbl><w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p><w:r><w:t>Wide</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
            <w:tbl><w:tr><w:tc><w:tcPr><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>Tall</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:tcPr><w:vMerge w:val="continue"/></w:tcPr><w:p/></w:tc></w:tr>
            <w:tr><w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc></w:tr>
            <w:tr><w:tc><w:p><w:r><w:t>Next</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
        let document = merged_body(source);
        let merges = document.merged_cells.unwrap();
        assert_eq!(merges.len(), 2);
        assert_eq!(
            (
                merges[0].block_index,
                merges[0].row_span,
                merges[0].column_span
            ),
            (0, 1, 2)
        );
        assert_eq!(
            (
                merges[1].block_index,
                merges[1].row_span,
                merges[1].column_span
            ),
            (1, 3, 1)
        );
        assert_eq!(document.text, "Wide\t\n\nTall\n\n\nNext");
    }
    #[test]
    fn merged_cells_nonzero_parallel_anchors_keep_source_paragraph_indices() {
        // Normal four-column table: the merge at column 1 ends before the
        // independent merge at column 3. Covered grid slots are not paragraphs.
        let source = r#"<w:p><w:r><w:t>Intro</w:t></w:r></w:p>
            <w:tbl><w:tblGrid><w:gridCol w:w="100"/><w:gridCol w:w="100"/><w:gridCol w:w="100"/><w:gridCol w:w="100"/></w:tblGrid>
            <w:tr>
              <w:tc><w:p><w:r><w:t>L0</w:t></w:r></w:p></w:tc>
              <w:tc><w:tcPr><w:gridSpan w:val="2"/><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>Wide</w:t></w:r></w:p></w:tc>
              <w:tc><w:tcPr><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>Tall</w:t></w:r></w:p></w:tc>
            </w:tr>
            <w:tr>
              <w:tc><w:p><w:r><w:t>L1</w:t></w:r></w:p></w:tc>
              <w:tc><w:tcPr><w:gridSpan w:val="2"/><w:vMerge/></w:tcPr><w:p/></w:tc>
              <w:tc><w:tcPr><w:vMerge w:val="continue"/></w:tcPr><w:p/></w:tc>
            </w:tr>
            <w:tr>
              <w:tc><w:p><w:r><w:t>L2</w:t></w:r></w:p></w:tc>
              <w:tc><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc>
              <w:tc><w:p><w:r><w:t>C</w:t></w:r></w:p></w:tc>
              <w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc>
            </w:tr></w:tbl>
            <w:p><w:pPr><w:numPr><w:numId w:val="0"/></w:numPr></w:pPr><w:hyperlink w:anchor="after"><w:r><w:t>After</w:t></w:r></w:hyperlink></w:p>"#;
        let document = merged_body(source);
        let merges = document.merged_cells.as_ref().unwrap();
        assert_eq!(merges.len(), 2);
        assert_eq!(
            (
                merges[0].block_index,
                merges[0].row_index,
                merges[0].column_index,
                merges[0].row_span,
                merges[0].column_span
            ),
            (1, 0, 1, 2, 2),
        );
        assert_eq!(
            (
                merges[1].block_index,
                merges[1].row_index,
                merges[1].column_index,
                merges[1].row_span,
                merges[1].column_span
            ),
            (1, 0, 3, 3, 1),
        );
        let Block::Table { rows } = &document.blocks[1] else {
            panic!("table expected")
        };
        assert_eq!(rows.iter().map(Vec::len).collect::<Vec<_>>(), vec![4, 4, 4]);
        assert_eq!(rows[0][1], vec!["Wide"]);
        assert_eq!(rows[0][3], vec!["Tall"]);
        assert!(rows[0][2].is_empty());
        assert!(rows[1][1..].iter().all(Vec::is_empty));
        assert_eq!(rows[2][1], vec!["B"]);
        assert_eq!(rows[2][2], vec!["C"]);
        assert!(rows[2][3].is_empty());
        assert_eq!(
            document.text,
            "Intro\n\nL0\tWide\t\tTall\nL1\t\t\t\nL2\tB\tC\t\n\nAfter"
        );
        // One introductory paragraph plus ten actual table-cell paragraphs.
        assert_eq!(document.hyperlinks.len(), 1);
        let link = &document.hyperlinks[0];
        assert_eq!(
            (link.paragraph_index, link.start_byte, link.end_byte),
            (11, 0, 5)
        );
        assert_eq!(link.anchor.as_deref(), Some("after"));
        assert_eq!(document.numbering.paragraphs.len(), 1);
        assert_eq!(document.numbering.paragraphs[0].paragraph_index, 11);
        // numId=0 is a legal explicit cancellation, requiring no numbering part.
        assert_eq!(
            document.numbering.paragraphs[0].declaration.number_id,
            Some(0)
        );
    }
    #[test]
    fn body_paragraph_sections_preserve_text_and_ignore_only_layout() {
        let margin = r#"<w:pgMar w:top="-31680" w:right="0" w:bottom="31680" w:left="1" w:header="720" w:footer="720" w:gutter="0"/>"#;
        for kind in [
            "nextPage",
            "nextColumn",
            "continuous",
            "evenPage",
            "oddPage",
        ] {
            for boolean in ["true", "false", "on", "off", "1", "0"] {
                let section = format!(
                    r#"<w:sectPr w:rsidR="a0b1c2d3"><w:type w:val="{kind}"/><w:pgSz w:w="0" w:h="31680" w:orient="landscape" w:code="65535"/>{margin}<w:cols w:num="45" w:space="31680" w:equalWidth="{boolean}" w:sep="{boolean}"/><w:titlePg w:val="{boolean}"/><w:docGrid w:type="linesAndChars" w:linePitch="31680" w:charSpace="-2147483648"/></w:sectPr>"#
                );
                let source = format!("<w:p><w:pPr>{section}</w:pPr><w:r><w:t>雪\u{00a0}\u{2028}</w:t><w:tab/><w:t>end</w:t></w:r></w:p><w:p/><w:p><w:r><w:t>last</w:t></w:r></w:p>");
                let d = body(&source).unwrap();
                assert_eq!(d.text, "雪\u{00a0}\u{2028}\tend\n\n\n\nlast");
                assert_eq!(d.blocks.len(), 3);
                assert!(d.layout_breaks.is_empty());
                assert!(d.header_footer_stories.is_none());
            }
        }
        for declaration in [
            "<w:sectPr/>",
            "<w:sectPr> \t\r\n<w:type/><w:pgSz/><w:cols/><w:titlePg/><w:docGrid/></w:sectPr>",
        ] {
            assert_eq!(
                body(&format!("<w:p><w:pPr>{declaration}</w:pPr></w:p>"))
                    .unwrap()
                    .text,
                ""
            );
        }
        // These remain ordinary stored paragraph/line breaks, not a section map.
        let d = body(r#"<w:p><w:pPr><w:sectPr/></w:pPr><w:r><w:t>a</w:t><w:br w:type="page"/><w:t>b</w:t></w:r></w:p>"#).unwrap();
        assert_eq!(d.text, "a\nb");
        assert_eq!(d.layout_breaks.len(), 1);
    }

    #[test]
    fn body_paragraph_sections_reject_unsupported_declarations_and_contexts() {
        let declarations = [
            r#"<w:sectPr r:id="missing"/>"#,
            r#"<w:sectPr w:unknown="x"/>"#,
            r#"<w:sectPr w:rsidR="nothex00"/>"#,
            r#"<w:sectPr w:rsidR="0000000"/>"#,
            r#"<w:sectPr><w:headerReference w:type="default" r:id="h"/></w:sectPr>"#,
            r#"<w:sectPr><w:footerReference w:type="even" r:id="f"/></w:sectPr>"#,
            r#"<w:sectPr><w:printerSettings r:id="p"/></w:sectPr>"#,
            r#"<w:sectPr><w:sectPrChange/></w:sectPr>"#,
            r#"<w:sectPr><w:pgNumType w:start="3"/></w:sectPr>"#,
            r#"<w:sectPr><w:footnotePr/></w:sectPr>"#,
            r#"<w:sectPr><w:cols><w:col w:w="720"/></w:cols></w:sectPr>"#,
            r#"<w:sectPr><w:pgSz/><w:type/></w:sectPr>"#,
            r#"<w:sectPr><w:pgSz/><w:pgSz/></w:sectPr>"#,
            r#"<w:sectPr><w:type w:val="bogus"/></w:sectPr>"#,
            r#"<w:sectPr><w:pgSz r:id="missing"/></w:sectPr>"#,
            r#"<w:sectPr><w:pgSz w:w="31681"/></w:sectPr>"#,
            r#"<w:sectPr><w:pgSz w:w="+12"/></w:sectPr>"#,
            r#"<w:sectPr><w:pgSz w:w="12pt"/></w:sectPr>"#,
            r#"<w:sectPr><w:pgSz w:w=" 12 " /></w:sectPr>"#,
            r#"<w:sectPr><w:pgSz w:w="１２"/></w:sectPr>"#,
            r#"<w:sectPr><w:pgSz w:orient="notportrait"/></w:sectPr>"#,
            r#"<w:sectPr><w:pgSz w:code="65536"/></w:sectPr>"#,
            r#"<w:sectPr><w:pgMar w:top="1"/></w:sectPr>"#,
            r#"<w:sectPr><w:cols w:num="0"/></w:sectPr>"#,
            r#"<w:sectPr><w:cols w:num="46"/></w:sectPr>"#,
            r#"<w:sectPr><w:cols w:space="31681"/></w:sectPr>"#,
            r#"<w:sectPr><w:titlePg w:val="yes"/></w:sectPr>"#,
            r#"<w:sectPr><w:docGrid w:type="unknown"/></w:sectPr>"#,
            r#"<w:sectPr><w:docGrid w:linePitch="-1"/></w:sectPr>"#,
            r#"<w:sectPr><w:docGrid w:charSpace="2147483648"/></w:sectPr>"#,
            r#"<w:sectPr><w:r><w:t>lost</w:t></w:r></w:sectPr>"#,
            r#"<w:sectPr xmlns:x="urn:wrong"><x:type/></w:sectPr>"#,
            "<w:sectPr>\u{00a0}</w:sectPr>",
            "<w:sectPr><w:type>\u{2028}</w:type></w:sectPr>",
        ];
        for declaration in declarations {
            let source = format!("<w:p><w:r><w:t>prefix</w:t></w:r></w:p><w:p><w:pPr>{declaration}</w:pPr><w:r><w:t>tail</w:t></w:r></w:p>");
            let parts = xlsx::decode_parts(&archive(&fixture(&source), false)).unwrap();
            for representation in [
                None,
                Some(Representation::Text),
                Some(Representation::Markdown),
            ] {
                assert!(
                    parse_parts_selected(&parts, false, false, representation).is_err(),
                    "{declaration}"
                );
            }
            assert!(parse_parts(&parts, false, true).is_err(), "{declaration}");
        }
        for source in [
            "<w:p><w:pPr><w:sectPr/><w:sectPr/></w:pPr></w:p>",
            "<w:p><w:pPr><w:sectPr/><w:jc w:val=\"left\"/></w:pPr></w:p>",
            "<w:tbl><w:tr><w:tc><w:p><w:pPr><w:sectPr/></w:pPr></w:p></w:tc></w:tr></w:tbl>",
            "<w:p><w:r><w:rPr><w:sectPr/></w:rPr></w:r></w:p>",
            "<w:p><w:pPr><w:sectPr/></w:pPr><w:fldSimple w:instr=\"PAGE\"/></w:p>",
        ] {
            assert!(body(source).is_err(), "{source}");
        }
    }

    #[test]
    fn body_paragraph_sections_keep_full_package_budgets_and_story_policy() {
        for count in [65536, 65537] {
            let source = format!(
                "<w:p><w:pPr><w:sectPr>{}</w:sectPr></w:pPr></w:p>",
                " ".repeat(count)
            );
            let result = body(&source);
            assert_eq!(result.is_ok(), count == 65536);
            if let Err(e) = result {
                assert_eq!(e.exit_code, 4);
            }
        }
        for count in [MAX_BLOCKS, MAX_BLOCKS + 1] {
            let source = "<w:p><w:pPr><w:sectPr/></w:pPr></w:p>".repeat(count);
            let result = body(&source);
            assert_eq!(result.is_ok(), count == MAX_BLOCKS);
            if let Err(e) = result {
                assert_eq!(e.exit_code, 4);
            }
        }
        let good = "<w:p><w:pPr><w:sectPr/></w:pPr><w:r><w:t>body</w:t></w:r></w:p>";
        let mut p = fixture(good);
        p.push(("unused.xml".into(), "<truncated>".into()));
        assert_eq!(parse(&archive(&p, false)).unwrap_err().exit_code, 2);
        let refs = format!(
            "{good}<w:sectPr><w:headerReference w:type=\"default\" r:id=\"h\"/></w:sectPr>"
        );
        let p = story_fixture(
            &refs,
            &story_rel("h", "header", "header1.xml"),
            &[(
                "word/header1.xml",
                "header",
                "<w:p><w:r><w:t>private header</w:t></w:r></w:p>",
            )],
        );
        assert_eq!(parse(&archive(&p, false)).unwrap_err().exit_code, 3);
        let d = parse_with_options(&archive(&p, false), true).unwrap();
        assert_eq!(d.text, "body");
        assert_eq!(d.header_footer_stories.unwrap()[0].text, "private header");
        let hidden = "<w:p><w:pPr><w:sectPr/></w:pPr><w:r><w:t>private header</w:t></w:r></w:p>";
        let p = story_fixture(
            &refs,
            &story_rel("h", "header", "header1.xml"),
            &[("word/header1.xml", "header", hidden)],
        );
        assert!(parse_with_options(&archive(&p, false), true).is_err());
    }

    #[test]
    fn real_python_docx_sections_fixture_preserves_body_without_enabling_stories() {
        let bytes = include_bytes!("../tests/fixtures/python-docx-sections.docx");
        let d = parse(bytes).unwrap();
        let stories = parse_with_options(bytes, true).unwrap();
        assert_eq!(d.text, stories.text);
        assert_eq!(d.markdown, stories.markdown);
        assert_eq!(d.blocks.len(), 12);
        assert!(d.text.starts_with("Before\t雪\u{00a0}\u{2028}<&>"));
        assert!(d.text.ends_with("Table stays in body order"));
        assert!(d.layout_breaks.is_empty());
        assert!(d.header_footer_stories.is_none());
        assert!(stories.header_footer_stories.unwrap().is_empty());
    }

    #[test]
    fn direct_no_proof_preserves_stored_text_without_checking_spelling() {
        for declaration in [
            "<w:noProof/>",
            "<w:noProof w:val=\"true\"/>",
            "<w:noProof w:val=\"false\"/>",
            "<w:noProof w:val=\"on\"/>",
            "<w:noProof w:val=\"off\"/>",
            "<w:noProof w:val=\"1\"/>",
            "<w:noProof w:val=\"0\"> \t\r\n</w:noProof>",
        ] {
            let run = format!("<w:r><w:rPr>{declaration}</w:rPr><w:t>雪&#160;&#x2028;&lt;&amp;&gt;</w:t><w:tab/><w:t>end</w:t></w:r>");
            for source in [
                format!("<w:p>{run}</w:p>"),
                format!("<w:tbl><w:tr><w:tc><w:p>{run}</w:p></w:tc></w:tr></w:tbl>"),
                format!("<w:p><w:hyperlink w:anchor=\"source\">{run}</w:hyperlink></w:p>"),
            ] {
                let original = body(&source.replace(declaration, "")).unwrap();
                let d = body(&source).unwrap();
                assert_eq!(format!("{d:?}"), format!("{original:?}"));
                assert!(d.text.contains("雪\u{a0}\u{2028}<&>\tend"));
            }
        }
        let d = parse(include_bytes!(
            "../tests/fixtures/python-docx-no-proof.docx"
        ))
        .unwrap();
        assert_eq!(d.blocks.len(), 4);
        assert!(d.text.contains("code_identifier <&>\tproofing enabled"));
    }
    #[test]
    fn direct_no_proof_rejects_unrecognized_or_content_bearing_declarations() {
        for declaration in [
            "<w:noProof w:val=\"TRUE\"/>",
            "<w:noProof w:val=\" true \"/>",
            "<w:noProof w:val=\"\"/>",
            "<w:noProof w:val=\"2\"/>",
            "<w:noProof unknown=\"x\"/>",
            "<w:noProof r:id=\"x\"/>",
            "<w:noProof val=\"true\"/>",
            "<w:noProof w:val=\"true\" w:other=\"x\"/>",
            "<w:noProof>text</w:noProof>",
            "<w:noProof>&#160;</w:noProof>",
            "<w:noProof><![CDATA[\u{2028}]]></w:noProof>",
            "<w:noProof><w:t>private</w:t></w:noProof>",
            "<w:noProof><w:noProof/></w:noProof>",
            "<w:noProof/><w:noProof/>",
            "<x:noProof xmlns:x=\"urn:spoof\"/>",
        ] {
            let source =
                format!("<w:p><w:r><w:rPr>{declaration}</w:rPr><w:t>label</w:t></w:r></w:p>");
            assert!(body(&source).is_err(), "{declaration}");
        }
        // Do not make noProof a generic property, text element or hidden-text override.
        for source in [
            "<w:p><w:pPr><w:noProof/></w:pPr><w:r><w:t>x</w:t></w:r></w:p>",
            "<w:p><w:r><w:noProof/><w:t>x</w:t></w:r></w:p>",
            "<w:p><w:r><w:rPr><w:noProof/><w:vanish/></w:rPr><w:t>hidden</w:t></w:r></w:p>",
            "<w:p><w:r><w:rPr><w:noProof/><w:webHidden w:val=\"0\"/></w:rPr><w:t>x</w:t></w:r></w:p>",
            "<w:p><w:r><w:rPr><w:noProof/><w:snapToGrid/></w:rPr><w:t>x</w:t></w:r></w:p>",
        ] { assert!(body(source).is_err()); }
    }
    #[test]
    fn direct_no_proof_preserves_story_admission_and_global_budgets() {
        let refs = r#"<w:sectPr><w:headerReference w:type="default" r:id="h"/></w:sectPr>"#;
        let story = "<w:p><w:r><w:rPr><w:noProof/></w:rPr><w:t>header text</w:t></w:r></w:p>";
        let ps = story_fixture(
            refs,
            &story_rel("h", "header", "header1.xml"),
            &[("word/header1.xml", "header", story)],
        );
        let bytes = archive(&ps, true);
        assert!(parse(&bytes).is_err());
        let d = parse_with_options(&bytes, true).unwrap();
        assert_eq!(d.header_footer_stories.unwrap()[0].text, "header text");
        let bad = story.replace("<w:noProof/>", "<w:noProof r:id=\"missing\"/>");
        let ps = story_fixture(
            refs,
            &story_rel("h", "header", "header1.xml"),
            &[("word/header1.xml", "header", &bad)],
        );
        assert!(parse_with_options(&archive(&ps, true), true).is_err());
        for count in [MAX_BLOCKS, MAX_BLOCKS + 1] {
            let source =
                "<w:p><w:r><w:rPr><w:noProof/></w:rPr><w:t>x</w:t></w:r></w:p>".repeat(count);
            let result = body(&source);
            assert_eq!(result.is_ok(), count == MAX_BLOCKS);
            if let Err(e) = result {
                assert_eq!(e.exit_code, 4);
            }
        }
    }
    #[test]
    fn direct_tab_stops_preserve_text_without_applying_formatting() {
        for val in [
            "clear", "left", "start", "center", "right", "end", "decimal", "bar", "num",
        ] {
            for leader in [
                None,
                Some("none"),
                Some("dot"),
                Some("hyphen"),
                Some("underscore"),
                Some("heavy"),
                Some("middleDot"),
            ] {
                let leader = leader
                    .map(|v| format!(" w:leader=\"{v}\""))
                    .unwrap_or_default();
                for pos in ["-31680", "-1", "0", "1440", "31680"] {
                    let source = format!("<w:p><w:pPr><w:tabs> \t<w:tab w:val=\"{val}\" w:pos=\"{pos}\"{leader}/>\n</w:tabs></w:pPr><w:r><w:t>  雪&#160;&#x2028;</w:t><w:tab/><w:t>123.45</w:t></w:r></w:p>");
                    assert_eq!(body(&source).unwrap().text, "  雪\u{a0}\u{2028}\t123.45");
                }
            }
        }
        // Duplicate positions are independent ignored declarations; no fake
        // effective-style resolution, sorting or deduplication is performed.
        assert_eq!(body(r#"<w:p><w:pPr><w:tabs><w:tab w:val="clear" w:pos="1440"/><w:tab w:val="right" w:pos="1440"/></w:tabs></w:pPr><w:r><w:tab/></w:r></w:p>"#).unwrap().text, "\t");
    }
    #[test]
    fn direct_tab_stops_reject_text_relationships_and_unknown_structure() {
        let good = r#"<w:tabs><w:tab w:val="left" w:pos="1440"/></w:tabs>"#;
        let mut bad = vec![
            "<w:tabs/>".into(),
            format!("{good}{good}"),
            good.replace(
                "<w:tabs>",
                &format!("<w:tabs xmlns:r=\"{R}\" r:id=\"external\">"),
            ),
            good.replace(
                "w:pos=",
                &format!("xmlns:r=\"{R}\" r:id=\"external\" w:pos="),
            ),
            good.replace("w:pos=", "extra=\"secret\" w:pos="),
            good.replace(" w:pos=\"1440\"", ""),
            good.replace(" w:val=\"left\"", ""),
            good.replace("w:pos", "pos"),
            good.replace("<w:tab ", "<fake:tab xmlns:fake=\"urn:other\" "),
            good.replace("/>", "><w:t>HIDDEN</w:t></w:tab>"),
            good.replace("<w:tab w:val=\"left\" w:pos=\"1440\"/>", "<w:ins/>"),
            good.replace("<w:tab w:val=\"left\" w:pos=\"1440\"/>", "<w:extLst/>"),
            good.replace("w:pos=", "w:leader=\"unknown\" w:pos="),
        ];
        for pos in [
            "-31681",
            "31681",
            "999999999999999999999",
            "",
            "-",
            "+1",
            " 1 ",
            "1pt",
            "1.5",
            "１２",
        ] {
            bad.push(good.replace("1440", pos));
        }
        for val in ["list", "unknown", ""] {
            bad.push(good.replace("left", val));
        }
        for text in [
            "HIDDEN",
            "\u{a0}",
            "\u{2028}",
            "&#160;",
            "<![CDATA[HIDDEN]]>",
        ] {
            bad.push(good.replace("<w:tabs>", &format!("<w:tabs>{text}")));
            bad.push(good.replace("/>", &format!(">{text}</w:tab>")));
        }
        for tabs in bad {
            let source = format!("<w:p><w:r><w:t>FIRST_PRIVATE</w:t></w:r></w:p><w:p><w:pPr>{tabs}</w:pPr><w:r><w:t>LAST_PRIVATE</w:t></w:r></w:p>");
            assert!(body(&source).is_err(), "{tabs}");
        }
        for pos in ["-31681", "31681", "+1", " 1 ", "1pt"] {
            let source = format!("<w:p><w:pPr>{}</w:pPr></w:p>", good.replace("1440", pos));
            assert_eq!(body(&source).unwrap_err().code, "unsupported_docx");
        }
        for source in [
            format!("<w:p><w:r><w:rPr>{good}</w:rPr><w:t>text</w:t></w:r></w:p>"),
            format!("<w:p>{good}</w:p>"),
            format!("<w:sectPr>{good}</w:sectPr>"),
        ] {
            assert!(body(&source).is_err());
        }
    }
    #[test]
    fn direct_tab_stops_keep_text_and_paragraph_budgets() {
        let prop = r#"<w:pPr><w:tabs><w:tab w:val="left" w:pos="1440"/></w:tabs></w:pPr>"#;
        for bytes in [65536, 65537] {
            let source = format!(
                "<w:p>{prop}<w:r><w:t>{}</w:t></w:r></w:p>",
                "x".repeat(bytes)
            );
            let result = body(&source);
            if bytes == 65536 {
                assert!(result.is_ok());
            } else {
                assert_eq!(result.unwrap_err().exit_code, 4);
            }
        }
        for count in [MAX_BLOCKS, MAX_BLOCKS + 1] {
            let source = format!("<w:p>{prop}<w:r><w:t>x</w:t></w:r></w:p>").repeat(count);
            let result = body(&source);
            if count == MAX_BLOCKS {
                assert!(result.is_ok());
            } else {
                assert_eq!(result.unwrap_err().exit_code, 4);
            }
        }
    }
    #[test]
    fn real_python_docx_tab_stops_fixture_and_optional_story_context() {
        let d = parse(include_bytes!(
            "../tests/fixtures/python-docx-tab-stops.docx"
        ))
        .unwrap();
        assert_eq!(d.blocks.len(), 2);
        assert!(d.text.contains("Invoice\t123.45\t雪"));
        assert!(d.text.contains("cell\tvalue"));
        let tabs =
            r#"<w:pPr><w:tabs><w:tab w:val="right" w:pos="1440" w:leader="dot"/></w:tabs></w:pPr>"#;
        let refs = r#"<w:sectPr><w:headerReference w:type="default" r:id="h"/></w:sectPr>"#;
        let story =
            format!("<w:p>{tabs}<w:r><w:t>header</w:t><w:tab/><w:t>value</w:t></w:r></w:p>");
        let p = story_fixture(
            refs,
            &story_rel("h", "header", "header1.xml"),
            &[("word/header1.xml", "header", &story)],
        );
        assert!(parse(&archive(&p, true)).is_err());
        let d = parse_with_options(&archive(&p, true), true).unwrap();
        assert_eq!(d.header_footer_stories.unwrap()[0].text, "header\tvalue");
        let bad = story.replace("<w:tabs>", "<w:tabs>&#160;");
        let p = story_fixture(
            refs,
            &story_rel("h", "header", "header1.xml"),
            &[("word/header1.xml", "header", &bad)],
        );
        assert!(parse_with_options(&archive(&p, true), true).is_err());
    }
    #[test]
    fn structural_text_requires_xml_whitespace_without_trimming_literals() {
        for space in ["", " ", "\t\r\n", "&#x9;&#xA;&#xD;"] {
            let source = format!("<w:p>{space}<w:r>{space}<w:t>Alpha</w:t></w:r></w:p>");
            assert_eq!(body(&source).unwrap().text, "Alpha");
        }
        for text in ["\u{00a0}", "\u{2028}", "&#160;", "<![CDATA[\u{2028}]]>"] {
            for source in [
                format!("{text}<w:p/>"),
                format!("<w:p>{text}<w:r><w:t>x</w:t></w:r></w:p>"),
                format!("<w:p><w:r>{text}<w:t>x</w:t></w:r></w:p>"),
                format!("<w:p><w:r><w:tab>{text}</w:tab></w:r></w:p>"),
            ] {
                assert_eq!(body(&source).unwrap_err().code, "invalid_docx");
            }
        }
        for text in [" ", "\u{00a0}", "\u{2028}", "雪😀"] {
            assert_eq!(
                body(&format!(
                    r#"<w:p><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#
                ))
                .unwrap()
                .text,
                text
            );
        }
    }
    #[test]
    fn stricter_structural_text_preserves_text_and_whole_xml_budgets() {
        for bytes in [65_536, 65_537] {
            let source = format!("<w:p><w:r><w:t>{}</w:t></w:r></w:p>", "x".repeat(bytes));
            let result = body(&source);
            if bytes == 65_536 {
                assert_eq!(result.unwrap().text.len(), bytes);
            } else {
                assert_eq!(result.unwrap_err().exit_code, 4);
            }
        }
        // A late bad run must not be hidden behind earlier supported text.
        let source =
            "<w:p><w:r><w:t>first</w:t></w:r></w:p><w:p><w:r>\u{00a0}<w:t>last</w:t></w:r></w:p>";
        let parts = fixture(source);
        let bytes = archive(&parts, true);
        for representation in [
            None,
            Some(Representation::Text),
            Some(Representation::Markdown),
        ] {
            let decoded = xlsx::decode_parts(&bytes).unwrap();
            assert_eq!(
                parse_parts_selected(&decoded, false, false, representation)
                    .unwrap_err()
                    .code,
                "invalid_docx"
            );
        }
    }
    #[test]
    fn reused_content_types_keep_exact_extended_node_accounting() {
        let mut parts = fixture("<w:p/>");
        let extra_types = (0..1000)
            .map(|i| format!(r#"<Default Extension="x{i}" ContentType="application/xml"/>"#))
            .collect::<String>();
        parts[0].1 = parts[0].1.replace("</Types>", &(extra_types + "</Types>"));
        let mut base = 0;
        for (_, xml) in &parts {
            stories::count_xml(&xlsx::xml(xml.as_bytes()).unwrap(), &mut base).unwrap();
        }
        // The type tree must still count exactly once, alongside all other XML.
        let remaining = stories::MAX_TOTAL_XML_NODES - base - 1;
        for extra in [0, 1] {
            let mut parts = parts.clone();
            parts.push((
                "unused.xml".into(),
                format!("<x>{}</x>", "<n/>".repeat(remaining + extra)),
            ));
            let bytes = archive(&parts, true);
            assert!(parse(&bytes).is_ok()); // No new global cap for default mode.
            let decoded = xlsx::decode_parts(&bytes).unwrap();
            for (stories, pictures) in [(true, false), (false, true)] {
                let result = parse_parts(&decoded, stories, pictures);
                assert_eq!(result.is_ok(), extra == 0);
                if let Err(e) = result {
                    assert_eq!(e.exit_code, 4);
                }
            }
        }
    }
    #[test]
    fn reused_content_types_keep_exact_xml_event_budget() {
        // Types start/end, one Override and EOF account for four events.
        for extra in [0, 1] {
            let mut parts = fixture("<w:p/>");
            let comments = "<!--x-->".repeat(400_000 - 4 + extra);
            parts[0].1 = parts[0].1.replace("</Types>", &(comments + "</Types>"));
            let decoded = xlsx::decode_parts(&archive(&parts, true)).unwrap();
            for (stories, pictures) in [(false, false), (true, false), (false, true)] {
                let result = parse_parts(&decoded, stories, pictures);
                assert_eq!(result.is_ok(), extra == 0);
                if let Err(e) = result {
                    assert_eq!(e.exit_code, 4);
                }
            }
        }
    }
    #[test]
    fn reused_content_types_do_not_skip_full_xml_validation() {
        let original = fixture("<w:p/>");
        let normal = &original[0].1;
        let bad = [
            (normal.replace("</Types>", "</Wrong>"), 2),
            (format!("<!DOCTYPE Types>{normal}"), 3),
            (format!("<?unsafe instruction?>{normal}"), 3),
            (
                normal.replace(
                    "</Types>",
                    &("<x>".repeat(65) + &"</x>".repeat(65) + "</Types>"),
                ),
                4,
            ),
            (
                normal.replace("application/", &("a".repeat(65_537) + "application/")),
                4,
            ),
            (
                normal.replace("</Types>", &("<x/>".repeat(100_000) + "</Types>")),
                4,
            ),
        ];
        for (xml, exit) in bad {
            let mut parts = original.clone();
            parts[0].1 = xml;
            let decoded = xlsx::decode_parts(&archive(&parts, true)).unwrap();
            for (stories, pictures) in [(false, false), (true, false), (false, true)] {
                assert_eq!(
                    parse_parts(&decoded, stories, pictures)
                        .unwrap_err()
                        .exit_code,
                    exit
                );
            }
            for selected in [Representation::Text, Representation::Markdown] {
                assert_eq!(
                    parse_parts_selected(&decoded, false, false, Some(selected))
                        .unwrap_err()
                        .exit_code,
                    exit
                );
            }
        }
        let mut parts = original;
        parts.push(("z-omitted.xml".into(), "<broken>".into()));
        let decoded = xlsx::decode_parts(&archive(&parts, true)).unwrap();
        assert!(parse_parts(&decoded, false, false).is_err());
    }
    #[test]
    fn stored_deflated_order_unicode_and_tables() {
        let p = fixture(
            r#"<w:p><w:r><w:t xml:space="preserve">雪 &amp; </w:t><w:tab/><w:t>ice</w:t><w:br/><w:t>end</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>A</w:t></w:r></w:p><w:p/></w:tc><w:tc><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:r><w:t>last</w:t></w:r></w:p>"#,
        );
        for deflated in [false, true] {
            let doc = parse(&archive(&p, deflated)).unwrap();
            assert_eq!(doc.blocks.len(), 3);
            assert_eq!(doc.text, "雪 & \tice\nend\n\nA\n\tB\n\nlast");
            assert!(doc.markdown.contains("<td><p>A</p><p></p></td>"));
            assert!(!doc.markdown.contains("<th>"));
        }
    }
    #[test]
    fn selected_representations_keep_independent_exact_output_budgets() {
        let blocks = [Block::Paragraph {
            text: "&".repeat(MAX_OUTPUT_BYTES),
        }];
        let (text, markdown) = render_selected(&blocks, Some(Representation::Text)).unwrap();
        assert_eq!(text.len(), MAX_OUTPUT_BYTES);
        assert!(markdown.is_empty());
        assert_eq!(render(&blocks).unwrap_err().exit_code, 4);
        assert_eq!(
            render_selected(&blocks, Some(Representation::Markdown))
                .unwrap_err()
                .exit_code,
            4
        );
        let over = [Block::Paragraph {
            text: "x".repeat(MAX_OUTPUT_BYTES + 1),
        }];
        assert_eq!(
            render_selected(&over, Some(Representation::Text))
                .unwrap_err()
                .exit_code,
            4
        );
        let ordinary = [Block::Paragraph {
            text: "雪<&>😀\n\"'".into(),
        }];
        let both = render(&ordinary).unwrap();
        assert_eq!(
            render_selected(&ordinary, Some(Representation::Text))
                .unwrap()
                .0,
            both.0
        );
        assert_eq!(
            render_selected(&ordinary, Some(Representation::Markdown))
                .unwrap()
                .1,
            both.1
        );
    }
    #[test]
    fn markdown_and_html_are_literal() {
        let doc=body("<w:p><w:r><w:t># [x](javascript:bad) &lt;script&gt;&amp;</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>&lt;img&gt;|&amp;</w:t></w:r></w:p></w:tc></w:tr></w:tbl>").unwrap();
        assert!(doc
            .markdown
            .starts_with(r"\# \[x\]\(javascript\:bad\) &lt;script&gt;&amp;"));
        assert!(doc.markdown.contains("&lt;img&gt;|&amp;"));
        assert!(!doc.markdown.contains("<script>"));
    }
    #[test]
    fn content_and_interpretation_are_not_silently_dropped() {
        for s in [
            "<w:p><w:r><w:drawing/></w:r></w:p>",
            "<w:p><w:r><w:rPr><w:vanish/></w:rPr><w:t>hidden</w:t></w:r></w:p>",
            "<w:p><w:pPr><w:numPr><w:numberingChange/></w:numPr></w:pPr><w:r><w:t>list</w:t></w:r></w:p>",
            "<w:p><w:ins><w:r><w:t>tracked</w:t></w:r></w:ins></w:p>",
            "<w:p><w:r><w:instrText>field</w:instrText></w:r></w:p>",
            "<w:p><w:hyperlink><w:r><w:t>link</w:t></w:r></w:hyperlink></w:p>",
            "<w:altChunk/>",
            "<w:sectPr><w:headerReference/></w:sectPr>",
            "<w:tbl><w:tr><w:tc><w:tcPr><w:gridSpan/></w:tcPr><w:p/></w:tc></w:tr></w:tbl>",
        ] {
            assert!(body(s).is_err(), "{s}");
        }
        assert_eq!(
            body("<w:p>outside<w:r><w:t>inside</w:t></w:r></w:p>")
                .unwrap_err()
                .exit_code,
            2
        );
        assert!(body("<w:p><w:r><w:t>a<w:t>b</w:t>c</w:t></w:r></w:p>").is_err());
    }
    #[test]
    fn relationships_and_content_types_fail_closed() {
        for (kind, target, mode) in [
            ("image", "https://example.test/", "External"),
            ("header", "header.xml", "Internal"),
            ("styles", "../missing.xml", "Internal"),
        ] {
            let mut p = fixture("<w:p/>");
            p.push(("word/_rels/document.xml.rels".into(),format!(r#"<Relationships xmlns="{REL}"><Relationship Id="r1" Type="{R}/{kind}" Target="{target}" TargetMode="{mode}"/></Relationships>"#)));
            p.push(("word/header.xml".into(), "<x/>".into()));
            assert!(parse(&archive(&p, true)).is_err());
        }
        let mut p = fixture("<w:p/>");
        p[0].1 = p[0].1.replace(
            DOC_TYPE,
            "application/vnd.ms-word.document.macroEnabled.main+xml",
        );
        assert_eq!(parse(&archive(&p, false)).unwrap_err().exit_code, 3);
    }
    #[test]
    fn malformed_crc_dtd_depth_and_text_budgets() {
        let mut bytes = archive(&fixture("<w:p/>"), false);
        bytes[30 + "[Content_Types].xml".len()] ^= 1;
        assert_eq!(parse(&bytes).unwrap_err().code, "invalid_docx");
        let mut p = fixture("<w:p/>");
        p[2].1 = "<!DOCTYPE x [<!ENTITY y 'boom'>]><x/>".into();
        assert_eq!(parse(&archive(&p, false)).unwrap_err().exit_code, 3);
        let mut p = fixture("<w:p/>");
        p[2].1 = format!("{}{}", "<x>".repeat(65), "</x>".repeat(65));
        assert_eq!(parse(&archive(&p, false)).unwrap_err().exit_code, 4);
        assert_eq!(
            body(&format!(
                "<w:p><w:r><w:t>{}</w:t></w:r></w:p>",
                "x".repeat(65537)
            ))
            .unwrap_err()
            .exit_code,
            4
        );
        assert_eq!(
            body(&"<w:p/>".repeat(MAX_BLOCKS + 1))
                .unwrap_err()
                .exit_code,
            4
        );
    }
    #[test]
    fn confined_handle_all_or_error() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("doc"), archive(&fixture("<w:p/>"), true)).unwrap();
        let policy = Policy::new(dir.path(), MAX_INPUT_BYTES).unwrap();
        assert_eq!(extract(&policy, Path::new("doc")).report.exit_code, 0);
        std::fs::write(
            dir.path().join("doc"),
            archive(&fixture("<w:p/><w:altChunk/>"), true),
        )
        .unwrap();
        let bad = extract(&policy, Path::new("doc"));
        assert!(bad.document.is_none());
        assert_eq!(bad.report.exit_code, 3);
    }
    #[test]
    fn python_docx_producer_smoke() {
        // Generated by python-docx: title, Unicode paragraph, and 2x2 table.
        let doc = parse(include_bytes!("../tests/fixtures/python-docx.docx")).unwrap();
        assert_eq!(doc.blocks.len(), 3);
        assert_eq!(
            doc.text,
            "FileForge POC\n\nMARKER_DOCX_731 English and 中文测试.\n\nItem\tCount\nApple\t42"
        );
    }
    #[test]
    fn source_whitespace_preserved_despite_markdown_rendering() {
        let doc =
            body("<w:p><w:r><w:t xml:space='preserve'>    &lt;hello&gt;  </w:t></w:r></w:p><w:p/>")
                .unwrap();
        assert_eq!(doc.text, "    <hello>  \n\n");
        assert!(doc.markdown.starts_with("    &lt;hello&gt;  "));
    }
    fn link_fixture(body: &str, relations: &str) -> Vec<(String, String)> {
        let mut p = fixture(body);
        p[2].1 = p[2]
            .1
            .replace("<w:document ", &format!(r#"<w:document xmlns:r="{R}" "#));
        p.push((
            "word/_rels/document.xml.rels".into(),
            format!(r#"<Relationships xmlns="{REL}">{relations}</Relationships>"#),
        ));
        p
    }
    fn external(id: &str, target: &str) -> String {
        format!(
            r#"<Relationship Id="{id}" Type="{R}/hyperlink" Target="{target}" TargetMode="External"/>"#
        )
    }
    #[test]
    fn hyperlinks_are_ordered_inert_and_byte_indexed() {
        let body = r#"<w:p><w:r><w:t>雪</w:t></w:r><w:hyperlink r:id="link" w:anchor="bookmark"><w:r><w:t>😀[x]</w:t><w:tab/><w:br/></w:r></w:hyperlink><w:r><w:t>end</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p/><w:p><w:hyperlink w:anchor="missing"><w:r><w:t>inside</w:t></w:r></w:hyperlink></w:p></w:tc></w:tr></w:tbl>"#;
        for target in [
            "javascript:alert(1)",
            "file:///etc/passwd",
            "https://example.invalid/?token=secret&amp;x=&quot;&lt;&gt;",
            "data:text/html,&lt;script&gt;x&lt;/script&gt;",
        ] {
            let d = parse(&archive(
                &link_fixture(body, &external("link", target)),
                true,
            ))
            .unwrap();
            assert_eq!(d.hyperlinks.len(), 2);
            let l = &d.hyperlinks[0];
            assert_eq!((l.paragraph_index, l.start_byte, l.end_byte), (0, 3, 12));
            assert_eq!(l.anchor.as_deref(), Some("bookmark"));
            let Block::Paragraph { text } = &d.blocks[0] else {
                panic!()
            };
            assert_eq!(&text[l.start_byte..l.end_byte], "😀[x]\t\n");
            assert_eq!(d.hyperlinks[1].paragraph_index, 2);
            assert_eq!(d.hyperlinks[1].target, None);
            assert!(!d.markdown.contains("javascript:"));
            assert!(!d.markdown.contains("file:///"));
            assert!(!d.markdown.contains("href="));
            assert!(!d.markdown.contains("](data:"));
        }
    }
    #[test]
    fn hyperlink_invalid_references_and_nested_content_fail() {
        for (body, rels) in [
            (
                r#"<w:p><w:hyperlink r:id="missing"/></w:p>"#.to_owned(),
                external("other", "https://example.invalid/"),
            ),
            (
                r#"<w:p><w:hyperlink r:id="link"/></w:p>"#.to_owned(),
                external("link", "x") + &external("link", "y"),
            ),
            (
                r#"<w:p><w:hyperlink r:id="link"/></w:p>"#.to_owned(),
                format!(r#"<Relationship Id="link" Type="{R}/styles" Target="document.xml"/>"#),
            ),
            (
                r#"<w:p><w:hyperlink w:anchor="x"><w:hyperlink w:anchor="y"/></w:hyperlink></w:p>"#
                    .to_owned(),
                String::new(),
            ),
            (
                r#"<w:p><w:hyperlink w:anchor="x"><w:r><w:drawing/></w:r></w:hyperlink></w:p>"#
                    .to_owned(),
                String::new(),
            ),
            (
                r#"<w:p><w:hyperlink w:anchor=""/></w:p>"#.to_owned(),
                String::new(),
            ),
            (
                r#"<w:p><w:hyperlink w:anchor="x" w:docLocation="other"/></w:p>"#.to_owned(),
                String::new(),
            ),
        ] {
            assert!(parse(&archive(&link_fixture(&body, &rels), false)).is_err());
        }
        let mut p = link_fixture("<w:p/>", &external("link", "https://example.invalid/"));
        p[3].0 = "word/_rels/styles.xml.rels".into();
        p.push(("word/styles.xml".into(), "<x/>".into()));
        assert_eq!(parse(&archive(&p, false)).unwrap_err().exit_code, 3);
        let mut p = fixture("<w:p/>");
        p[1].1 = p[1].1.replace(
            "</Relationships>",
            &format!("{}</Relationships>", external("link", "x")),
        );
        assert_eq!(parse(&archive(&p, false)).unwrap_err().exit_code, 3);
    }
    #[test]
    fn hyperlink_metadata_and_relationship_budgets() {
        let links = format!(
            "<w:p>{}</w:p>",
            r#"<w:hyperlink w:anchor="x"/>"#.repeat(MAX_HYPERLINKS + 1)
        );
        assert_eq!(body(&links).unwrap_err().exit_code, 4);
        let rels = (0..MAX_RELATIONSHIPS)
            .map(|i| external(&format!("r{i}"), "x"))
            .collect::<String>();
        // Main root officeDocument relation also counts.
        assert_eq!(
            parse(&archive(&link_fixture("<w:p/>", &rels), true))
                .unwrap_err()
                .exit_code,
            4
        );
        let long = "x".repeat(65536);
        let links = format!("<w:p>{}</w:p>", r#"<w:hyperlink r:id="link"/>"#.repeat(17));
        assert_eq!(
            parse(&archive(
                &link_fixture(&links, &external("link", &long)),
                true
            ))
            .unwrap_err()
            .exit_code,
            4
        );
    }
    #[test]
    fn python_docx_hyperlink_producer() {
        let d = parse(include_bytes!(
            "../tests/fixtures/python-docx-hyperlinks.docx"
        ))
        .unwrap();
        assert_eq!(d.text, "雪 链接😀 after\n\ncell contact");
        assert_eq!(d.hyperlinks.len(), 2);
        assert_eq!(
            (d.hyperlinks[0].start_byte, d.hyperlinks[0].end_byte),
            (4, 14)
        );
        assert_eq!(
            d.hyperlinks[0].target.as_deref(),
            Some("https://example.invalid/docs?q=1&x=2")
        );
        assert_eq!(d.hyperlinks[1].paragraph_index, 1);
        assert!(!d.markdown.contains("https://"));
    }
    #[test]
    fn internal_hyperlink_targets_and_independent_relationship_byte_cap() {
        let contents =
            r#"<w:p><w:hyperlink r:id="local"><w:r><w:t>local</w:t></w:r></w:hyperlink></w:p>"#;
        let rel = format!(
            r#"<Relationship Id="local" Type="{R}/hyperlink" Target="../word/document.xml"/>"#
        );
        let doc = parse(&archive(&link_fixture(contents, &rel), false)).unwrap();
        assert_eq!(
            doc.hyperlinks[0].target.as_deref(),
            Some("../word/document.xml")
        );
        assert_eq!(doc.hyperlinks[0].target_mode.as_deref(), Some("Internal"));
        assert!(parse(&archive(
            &link_fixture(
                contents,
                &rel.replace("../word/document.xml", "missing.xml")
            ),
            false
        ))
        .is_err());
        let rels = (0..17)
            .map(|i| external(&format!("r{i}"), &"x".repeat(65536)))
            .collect::<String>();
        assert_eq!(
            parse(&archive(&link_fixture("<w:p/>", &rels), true))
                .unwrap_err()
                .exit_code,
            4
        );
        let rels = (0..MAX_RELATIONSHIPS - 1)
            .map(|i| external(&format!("r{i}"), "x"))
            .collect::<String>();
        assert!(parse(&archive(&link_fixture("<w:p/>", &rels), true)).is_ok());
        let links = format!(
            "<w:p>{}</w:p>",
            r#"<w:hyperlink w:anchor="x"/>"#.repeat(MAX_HYPERLINKS)
        );
        assert_eq!(body(&links).unwrap().hyperlinks.len(), MAX_HYPERLINKS);
    }
    #[test]
    fn python_docx_lists_preserve_declarations_without_labels() {
        let doc = parse(include_bytes!("../tests/fixtures/python-docx-lists.docx")).unwrap();
        assert_eq!(doc.text, "First item\n\nSecond item\n\nDirect item");
        assert_eq!(doc.markdown, doc.text);
        assert_eq!(doc.numbering.paragraph_styles.len(), 2);
        assert_eq!(doc.numbering.paragraph_styles[0].style_id, "ListNumber");
        assert!(doc.numbering.paragraph_styles[0].primary_style_exists);
        assert_eq!(doc.numbering.paragraphs.len(), 1);
        assert_eq!(doc.numbering.paragraphs[0].paragraph_index, 2);
        assert_eq!(doc.numbering.paragraphs[0].declaration.number_id, Some(7));
        assert_eq!(doc.numbering.paragraphs[0].declaration.level, None);
        assert_eq!(
            doc.numbering.source_part.as_deref(),
            Some("word/numbering.xml")
        );
        assert_eq!(
            doc.numbering.styles_source_part.as_deref(),
            Some("word/styles.xml")
        );
    }
    #[test]
    fn explicit_layout_breaks_preserve_offsets_and_context() {
        let d = body(r#"<w:p/><w:p><w:r><w:t>雪😀</w:t><w:br w:type="page"/><w:br w:type="column"/><w:br/><w:cr/></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:hyperlink w:anchor="x"><w:r><w:t>é</w:t><w:br w:type="page"/><w:t>Z</w:t></w:r></w:hyperlink></w:p></w:tc></w:tr></w:tbl>"#).unwrap();
        assert_eq!(d.layout_breaks.len(), 3);
        assert_eq!(
            (
                d.layout_breaks[0].paragraph_index,
                d.layout_breaks[0].byte_offset,
                d.layout_breaks[0].kind
            ),
            (1, 7, "page")
        );
        assert_eq!(
            (
                d.layout_breaks[1].paragraph_index,
                d.layout_breaks[1].byte_offset,
                d.layout_breaks[1].kind
            ),
            (1, 8, "column")
        );
        assert_eq!(
            (
                d.layout_breaks[2].paragraph_index,
                d.layout_breaks[2].byte_offset
            ),
            (2, 2)
        );
        assert_eq!(
            (d.hyperlinks[0].start_byte, d.hyperlinks[0].end_byte),
            (0, 4)
        );
        assert!(d.text.contains("雪😀\n\n\n\n"));
        assert!(d.text.ends_with("é\nZ"));
        assert!(d.markdown.contains("é<br />Z"));
    }
    #[test]
    fn layout_break_validation_and_atomic_budget() {
        for br in [
            r#"<w:br w:type="bad"/>"#,
            r#"<w:br w:type=""/>"#,
            r#"<w:br w:type="page" w:clear="left"/>"#,
            r#"<w:br w:clear="bad"/>"#,
            r#"<w:br other="page"/>"#,
            r#"<w:br w:type="page"><w:t>x</w:t></w:br>"#,
            r#"<w:br w:type="page">x</w:br>"#,
            r#"<w:br w:type="page" w:type="column"/>"#,
        ] {
            assert!(
                body(&format!("<w:p><w:r><w:t>prefix</w:t>{br}</w:r></w:p>")).is_err(),
                "{br}"
            );
        }
        let breaks = r#"<w:br w:type="page"/>"#.repeat(MAX_LAYOUT_BREAKS);
        assert_eq!(
            body(&format!("<w:p><w:r>{breaks}</w:r></w:p>"))
                .unwrap()
                .layout_breaks
                .len(),
            MAX_LAYOUT_BREAKS
        );
        assert_eq!(
            body(&format!(
                "<w:p><w:r>{breaks}<w:br w:type=\"column\"/></w:r></w:p>"
            ))
            .unwrap_err()
            .exit_code,
            4
        );
        let old = body(
            r#"<w:p><w:r><w:br/><w:br w:type="textWrapping" w:clear="all"/><w:cr/></w:r></w:p>"#,
        )
        .unwrap();
        assert_eq!(old.text, "\n\n\n");
        assert!(old.layout_breaks.is_empty());
    }
    fn formatted_table(properties: &str, cell_properties: &str) -> String {
        format!("<w:tbl><w:tblPr>{properties}</w:tblPr><w:tr><w:tc><w:tcPr>{cell_properties}</w:tcPr><w:p><w:r><w:t>雪 &amp; é</w:t></w:r></w:p></w:tc></w:tr></w:tbl>")
    }
    #[test]
    fn table_borders_and_margins_do_not_change_stored_text() {
        let table = formatted_table(
            r#"<w:tblBorders><w:top w:val="single" w:sz="8" w:space="0" w:color="auto"/><w:insideH w:val="dotted" w:themeColor="accent1" w:themeTint="FF" w:themeShade="00"/></w:tblBorders><w:tblCellMar><w:left w:w="120" w:type="dxa"/><w:right w:w="31680" w:type="dxa"/></w:tblCellMar>"#,
            r#"<w:tcBorders><w:tl2br w:val="double" w:sz="96" w:space="31" w:color="aBcD09" w:shadow="true" w:frame="0"/></w:tcBorders><w:tcMar><w:top w:w="0" w:type="dxa"/></w:tcMar>"#,
        );
        let formatted = body(&table).unwrap();
        let plain = body(&formatted_table("", "")).unwrap();
        assert_eq!(formatted.text, "雪 & é");
        assert_eq!(formatted.text, plain.text);
        assert_eq!(formatted.markdown, plain.markdown);
        match (&formatted.blocks[0], &plain.blocks[0]) {
            (Block::Table { rows: a }, Block::Table { rows: b }) => assert_eq!(a, b),
            _ => panic!("expected table blocks"),
        }
    }
    #[test]
    fn table_formatting_fails_closed_for_malformed_or_unsupported_declarations() {
        for props in [
            r#"<w:tblBorders unknown="x"/>"#,
            r#"<w:tblBorders><w:top w:val="single"/><w:top w:val="double"/></w:tblBorders>"#,
            r#"<w:tblBorders/><w:tblBorders/>"#,
            r#"<w:tblBorders><w:unknown w:val="single"/></w:tblBorders>"#,
            r#"<w:tblBorders><w:top w:val="single"><w:t>x</w:t></w:top></w:tblBorders>"#,
            r#"<w:tblBorders><w:top w:val="single">x</w:top></w:tblBorders>"#,
            r#"<w:tblBorders><w:top w:val="single" w:bad="x"/></w:tblBorders>"#,
            r#"<w:tblBorders><w:top w:val="artBorder"/></w:tblBorders>"#,
            r#"<w:tblBorders><w:top/></w:tblBorders>"#,
            r#"<w:tblBorders><w:top w:val="single" w:sz="97"/></w:tblBorders>"#,
            r#"<w:tblBorders><w:top w:val="single" w:space="32"/></w:tblBorders>"#,
            r#"<w:tblBorders><w:top w:val="single" w:color="javascript:evil"/></w:tblBorders>"#,
            r#"<w:tblBorders><w:top w:val="single" w:shadow="yes"/></w:tblBorders>"#,
            r#"<w:tblBorders><w:top w:val="single" w:themeTint="FFF"/></w:tblBorders>"#,
            r#"<w:tblBorders><w:top w:val="single" w:themeColor="invalid"/></w:tblBorders>"#,
            r#"<w:tblBorders><w:tl2br w:val="single"/></w:tblBorders>"#,
            r#"<w:tblCellMar><w:left w:w="31681" w:type="dxa"/></w:tblCellMar>"#,
            r#"<w:tblCellMar><w:left w:w="-1" w:type="dxa"/></w:tblCellMar>"#,
            r#"<w:tblCellMar><w:left w:w="999999999999999999999" w:type="dxa"/></w:tblCellMar>"#,
            r#"<w:tblCellMar><w:left w:w="20"/></w:tblCellMar>"#,
            r#"<w:tblCellMar><w:left w:w="20" w:type="pct"/></w:tblCellMar>"#,
            r#"<w:tblCellMar><w:left w:type="dxa"/></w:tblCellMar>"#,
        ] {
            assert!(body(&formatted_table(props, "")).is_err(), "{props}");
        }
        assert!(body(&formatted_table("", r#"<w:tcMar/><w:tcMar/>"#)).is_err());
        assert!(body(&formatted_table("", r#"<w:gridSpan w:val="2"/>"#)).is_err());
        assert!(body(&formatted_table("", r#"<w:vMerge/>"#)).is_err());
    }
    fn story_fixture(
        body: &str,
        rels: &str,
        stories: &[(&str, &str, &str)],
    ) -> Vec<(String, String)> {
        let mut p = link_fixture(body, rels);
        for (part, kind, contents) in stories {
            p[0].1=p[0].1.replace("</Types>",&format!(r#"<Override PartName="/{part}" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml"/></Types>"#));
            let root = if *kind == "header" { "hdr" } else { "ftr" };
            p.push((
                (*part).into(),
                format!(r#"<w:{root} xmlns:w="{W}">{contents}</w:{root}>"#),
            ));
        }
        p
    }
    fn story_rel(id: &str, kind: &str, target: &str) -> String {
        format!(r#"<Relationship Id="{id}" Type="{R}/{kind}" Target="{target}"/>"#)
    }
    #[test]
    fn optional_stories_preserve_body_and_deduplicate_shared_parts() {
        let refs = r#"<w:headerReference w:type="default" r:id="h"/><w:headerReference w:type="first" r:id="alias"/>"#;
        let source_body = format!(
            r#"<w:p><w:pPr><w:sectPr>{refs}</w:sectPr></w:pPr><w:r><w:t>body</w:t></w:r></w:p><w:sectPr>{refs}<w:footerReference w:type="default" r:id="f"/></w:sectPr>"#
        );
        let rels = story_rel("h", "header", "header1.xml")
            + &story_rel("alias", "header", "header1.xml")
            + &story_rel("f", "footer", "footer1.xml");
        let p=story_fixture(&source_body,&rels,&[("word/header1.xml","header",r#"<w:p><w:r><w:t>雪😀</w:t><w:br w:type="page"/></w:r></w:p>"#),("word/footer1.xml","footer","<w:tbl><w:tr><w:tc><w:p><w:r><w:t>footer</w:t></w:r></w:p></w:tc></w:tr></w:tbl>")]);
        let bytes = archive(&p, true);
        assert!(parse(&bytes).is_err());
        let d = parse_with_options(&bytes, true).unwrap();
        assert_eq!(d.text, "body");
        assert_eq!(d.markdown, "body");
        assert!(d.layout_breaks.is_empty());
        let stories = d.header_footer_stories.unwrap();
        assert_eq!(stories.len(), 2);
        assert_eq!(stories[0].kind, "footer");
        assert_eq!(stories[0].text, "footer");
        assert_eq!(stories[1].references.len(), 4);
        assert_eq!(stories[1].references[2].section_declaration_index, 1);
        assert_eq!(stories[1].layout_breaks[0].paragraph_index, 0);
        assert_eq!(stories[1].layout_breaks[0].byte_offset, 7);
        assert!(body("<w:p/>").unwrap().header_footer_stories.is_none());
    }
    #[test]
    fn story_relationship_and_content_attacks_fail_closed() {
        let body = r#"<w:sectPr><w:headerReference w:type="default" r:id="h"/></w:sectPr>"#;
        let rel = story_rel("h", "header", "header1.xml");
        let original = story_fixture(body, &rel, &[("word/header1.xml", "header", "<w:p/>")]);
        for (old, new) in [
            ("Target=\"header1.xml\"", "Target=\"../../../escape\""),
            (
                "Target=\"header1.xml\"",
                "Target=\"https://example.invalid/h\" TargetMode=\"External\"",
            ),
            ("/header\"", "/footer\""),
            ("Id=\"h\"", "Id=\"different\""),
            (" Id=", " unknown=\"x\" Id="),
        ] {
            let mut p = original.clone();
            let r = p
                .iter_mut()
                .find(|(n, _)| n == "word/_rels/document.xml.rels")
                .unwrap();
            r.1 = r.1.replace(old, new);
            assert!(
                parse_with_options(&archive(&p, true), true).is_err(),
                "{new}"
            );
        }
        for content in [
            "<w:p><w:r><w:drawing/></w:r></w:p>",
            "<w:p><w:fldSimple/></w:p>",
            "<w:p><w:pPr><w:numPr/></w:pPr></w:p>",
            "<w:p><w:hyperlink/></w:p>",
            "<w:p><w:pPr><w:numPr><w:numId w:val=\"1\"/></w:numPr></w:pPr></w:p>",
        ] {
            assert!(parse_with_options(
                &archive(
                    &story_fixture(body, &rel, &[("word/header1.xml", "header", content)]),
                    true
                ),
                true
            )
            .is_err());
        }
        let mut p = original.clone();
        p[0].1 = p[0]
            .1
            .replace("wordprocessingml.header+xml", "wordprocessingml.footer+xml");
        assert!(parse_with_options(&archive(&p, true), true).is_err());
        let mut p = original.clone();
        p.last_mut().unwrap().1 = p.last().unwrap().1.replace("w:hdr", "w:ftr");
        assert!(parse_with_options(&archive(&p, true), true).is_err());
        let duplicate = body.replace(
            "</w:sectPr>",
            r#"<w:headerReference w:type="default" r:id="h"/></w:sectPr>"#,
        );
        assert!(parse_with_options(
            &archive(
                &story_fixture(
                    &duplicate,
                    &rel,
                    &[("word/header1.xml", "header", "<w:p/>")]
                ),
                true
            ),
            true
        )
        .is_err());
        assert!(parse_with_options(
            &archive(
                &story_fixture("<w:p/>", &rel, &[("word/header1.xml", "header", "<w:p/>")]),
                true
            ),
            true
        )
        .is_err());
    }
    #[test]
    fn story_budgets_are_shared_not_per_part() {
        let refs = r#"<w:sectPr><w:headerReference w:type="default" r:id="h"/></w:sectPr>"#;
        let rel = story_rel("h", "header", "header1.xml");
        let body = format!("{}{refs}", "<w:p/>".repeat(5000));
        let story = "<w:p/>".repeat(5000);
        assert!(parse_with_options(
            &archive(
                &story_fixture(&body, &rel, &[("word/header1.xml", "header", &story)]),
                true
            ),
            true
        )
        .is_ok());
        let extra = story + "<w:p/>";
        assert_eq!(
            parse_with_options(
                &archive(
                    &story_fixture(&body, &rel, &[("word/header1.xml", "header", &extra)]),
                    true
                ),
                true
            )
            .unwrap_err()
            .exit_code,
            4
        );
        let sections=(0..stories::MAX_STORY_REFERENCES).map(|_|r#"<w:p><w:pPr><w:sectPr><w:headerReference w:type="default" r:id="h"/></w:sectPr></w:pPr></w:p>"#).collect::<String>();
        assert!(parse_with_options(
            &archive(
                &story_fixture(&sections, &rel, &[("word/header1.xml", "header", "<w:p/>")]),
                true
            ),
            true
        )
        .is_ok());
        assert_eq!(
            parse_with_options(
                &archive(
                    &story_fixture(
                        &(sections + refs),
                        &rel,
                        &[("word/header1.xml", "header", "<w:p/>")]
                    ),
                    true
                ),
                true
            )
            .unwrap_err()
            .exit_code,
            4
        );
    }
    #[test]
    fn unique_story_part_limit_and_xml_budget_are_global() {
        for count in [stories::MAX_STORY_PARTS, stories::MAX_STORY_PARTS + 1] {
            let mut body = String::new();
            let mut rels = String::new();
            let mut sources = Vec::new();
            for i in 0..count {
                body.push_str(&format!(r#"<w:p><w:pPr><w:sectPr><w:headerReference w:type="default" r:id="h{i}"/></w:sectPr></w:pPr></w:p>"#));
                rels.push_str(&story_rel(&format!("h{i}"), "header", &format!("h{i}.xml")));
                sources.push(format!("word/h{i}.xml"));
            }
            let story_args = sources
                .iter()
                .map(|s| (s.as_str(), "header", "<w:p/>"))
                .collect::<Vec<_>>();
            let result = parse_with_options(
                &archive(&story_fixture(&body, &rels, &story_args), true),
                true,
            );
            assert_eq!(result.is_ok(), count == stories::MAX_STORY_PARTS);
            if let Err(e) = result {
                assert_eq!(e.exit_code, 4);
            }
        }
        let body = r#"<w:sectPr><w:headerReference w:type="default" r:id="h"/></w:sectPr>"#;
        let mut p = story_fixture(
            body,
            &story_rel("h", "header", "h.xml"),
            &[("word/h.xml", "header", "<w:p/>")],
        );
        for i in 0..2 {
            p.push((
                format!("unused{i}.xml"),
                format!("<x>{}</x>", "<n/>".repeat(51000)),
            ));
        }
        assert_eq!(
            parse_with_options(&archive(&p, true), true)
                .unwrap_err()
                .exit_code,
            4
        );
    }
    #[test]
    fn metadata_xml_budget_does_not_depend_on_filename_extension() {
        for name in ["styles.xml", "styles.bin"] {
            let mut p = link_fixture("<w:p/>", &story_rel("s", "styles", name));
            p[0].1=p[0].1.replace("</Types>",&format!(r#"<Override PartName="/word/{name}" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/></Types>"#));
            p.push((
                format!("word/{name}"),
                format!(
                    r#"<w:styles xmlns:w="{W}">{}</w:styles>"#,
                    "<w:latentStyles/>".repeat(51000)
                ),
            ));
            p.push((
                "unused.xml".into(),
                format!("<x>{}</x>", "<n/>".repeat(51000)),
            ));
            assert_eq!(
                parse_with_options(&archive(&p, true), true)
                    .unwrap_err()
                    .exit_code,
                4,
                "{name}"
            );
        }
    }
    #[test]
    fn common_header_and_footer_styles_reference_primary_catalog_without_inheritance() {
        let refs = r#"<w:sectPr><w:headerReference w:type="default" r:id="h"/><w:footerReference w:type="default" r:id="f"/></w:sectPr>"#;
        let rels = story_rel("h", "header", "h.xml")
            + &story_rel("f", "footer", "f.xml")
            + &story_rel("s", "styles", "styles.xml");
        let mut p = story_fixture(
            refs,
            &rels,
            &[
                (
                    "word/h.xml",
                    "header",
                    r#"<w:p><w:pPr><w:pStyle w:val="Header"/></w:pPr><w:r><w:t>header</w:t></w:r></w:p>"#,
                ),
                (
                    "word/f.xml",
                    "footer",
                    r#"<w:p><w:pPr><w:pStyle w:val="Footer"/></w:pPr><w:r><w:t>footer</w:t></w:r></w:p>"#,
                ),
            ],
        );
        p[0].1=p[0].1.replace("</Types>",r#"<Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/></Types>"#);
        p.push(("word/styles.xml".into(),format!(r#"<w:styles xmlns:w="{W}"><w:style w:type="paragraph" w:styleId="Header"/><w:style w:type="paragraph" w:styleId="Footer"/></w:styles>"#)));
        for (_, xml) in p
            .iter_mut()
            .filter(|(n, _)| n == "word/h.xml" || n == "word/f.xml")
        {
            *xml=xml.replace(&format!(r#"xmlns:w="{W}""#),&format!(r#"xmlns:w="{W}" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml" mc:Ignorable="w14""#));
        }
        let d = parse_with_options(&archive(&p, true), true).unwrap();
        assert!(d.text.is_empty());
        assert!(d.numbering.paragraph_styles.is_empty());
        let stories = d.header_footer_stories.unwrap();
        assert_eq!(stories.len(), 2);
        for story in stories {
            assert!(story.paragraph_styles[0].primary_style_exists);
            assert_eq!(story.paragraph_styles[0].paragraph_index, 0);
            assert_eq!(story.compatibility_ignorable.as_deref(), Some("w14"));
        }
    }
    #[test]
    fn page_fields_are_auxiliary_only_and_do_not_cross_paragraphs() {
        let field = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>99</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
        let aux = format!("<w:tbl><w:tr><w:tc><w:p/><w:p>{field}</w:p></w:tc></w:tr></w:tbl>");
        let refs = r#"<w:sectPr><w:headerReference w:type="default" r:id="h"/></w:sectPr>"#;
        let p = story_fixture(
            refs,
            &story_rel("h", "header", "h.xml"),
            &[("word/h.xml", "header", &aux)],
        );
        let d = parse_with_options(&archive(&p, true), true).unwrap();
        let stories = d.header_footer_stories.unwrap();
        assert_eq!(stories[0].cached_fields[0].paragraph_index, 1);
        assert_eq!(stories[0].cached_fields[0].end_byte, 2);
        assert!(d.text.is_empty());
        assert!(body(&format!("<w:p>{field}</w:p>")).is_err());
        let broken = aux.replace(
            "<w:instrText> PAGE </w:instrText></w:r>",
            "<w:instrText> PAGE </w:instrText></w:r></w:p><w:p>",
        );
        assert!(parse_with_options(
            &archive(
                &story_fixture(
                    refs,
                    &story_rel("h", "header", "h.xml"),
                    &[("word/h.xml", "header", &broken)]
                ),
                true
            ),
            true
        )
        .is_err());
    }
    #[test]
    fn field_metadata_is_aggregate_across_distinct_stories() {
        let instruction = " ".repeat(fields::MAX_INSTRUCTION_BYTES - 4) + "PAGE";
        let field = format!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>{instruction}</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t/></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#
        );
        let body = r#"<w:sectPr><w:headerReference w:type="default" r:id="h"/><w:footerReference w:type="default" r:id="f"/></w:sectPr>"#;
        let rels = story_rel("h", "header", "h.xml") + &story_rel("f", "footer", "f.xml");
        let first = format!("<w:p>{}</w:p>", field.repeat(2048));
        for extra in [false, true] {
            let second = format!("<w:p>{}</w:p>", field.repeat(2048 + usize::from(extra)));
            let result = parse_with_options(
                &archive(
                    &story_fixture(
                        body,
                        &rels,
                        &[
                            ("word/h.xml", "header", &first),
                            ("word/f.xml", "footer", &second),
                        ],
                    ),
                    true,
                ),
                true,
            );
            assert_eq!(result.is_ok(), !extra);
            if let Err(e) = result {
                assert_eq!(e.exit_code, 4);
            }
        }
    }
}
