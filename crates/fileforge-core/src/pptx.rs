//! Bounded Transitional PPTX slide-local stored text, never presentation rendering.
use crate::ooxml_compat::{
    OmissionLog, OoxmlCompatibility, OoxmlOptions, LOSS_EXTERNAL_TARGET, LOSS_OMITTED_PART,
    LOSS_OMITTED_RELATIONSHIP,
};
use crate::{xlsx, Diagnostic, Error, Format, Policy, Report};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::Path,
    time::Instant,
};
use xlsx::{ContentTypes, Node};
mod links;
pub mod notes;
pub mod slice;
pub use links::Hyperlink;
use links::Links;
pub const MAX_INPUT_BYTES: u64 = xlsx::MAX_INPUT_BYTES;
pub const MAX_JSON_BYTES: usize = xlsx::MAX_JSON_BYTES;
pub const MAX_SLIDES: usize = 256;
pub const MAX_SELECTION_BYTES: usize = 2048;
pub const MAX_SELECTION_TERMS: usize = 256;
pub const MAX_SHAPES: usize = 10_000;
pub const MAX_PARAGRAPHS: usize = 10_000;
pub const MAX_CACHED_FIELDS: usize = 10_000;
pub const MAX_TABLE_CELLS: usize = 10_000;
pub const MAX_RELATIONSHIPS: usize = 4096;
pub const MAX_RELATIONSHIP_BYTES: usize = 1024 * 1024;
pub const MAX_HYPERLINKS: usize = 10_000;
pub const MAX_HYPERLINK_METADATA_BYTES: usize = 1024 * 1024;
pub const MAX_PICTURE_METADATA_BYTES: usize = 1024 * 1024;
pub const MAX_OUTPUT_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_XML_NODES: usize = 250_000;
pub const MAX_XML_RETAINED_BYTES: usize = 32 * 1024 * 1024;
const P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
pub(crate) const MAIN_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml";
const LAYOUT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml";
const MASTER_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml";
const THEME_TYPE: &str = "application/vnd.openxmlformats-officedocument.theme+xml";
const SLIDE_TYPE: &str = "application/vnd.openxmlformats-officedocument.presentationml.slide+xml";
#[derive(Debug, Serialize)]
pub struct Presentation {
    pub format: &'static str,
    pub slides: Vec<Slide>,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection: Option<SelectionSummary>,
}
/// Explicit one-based slide indices or inclusive ranges, e.g. "1,3-5".
/// Selection filters output only, after complete presentation admission.
#[derive(Clone, Debug, Default)]
pub struct Selection {
    pub slides: Option<String>,
}
#[derive(Debug, Serialize)]
pub struct SelectionSummary {
    pub requested: String,
    pub source_slide_count: usize,
    pub returned_slide_count: usize,
    pub selected_indices: Vec<usize>,
    pub parsing_scope: &'static str,
}
#[derive(Debug, Serialize)]
pub struct Slide {
    pub index: usize,
    pub id: u32,
    pub part: String,
    pub hidden: bool,
    pub blocks: Vec<Block>,
    pub cached_fields: Vec<CachedField>,
    pub hyperlinks: Vec<Hyperlink>,
}
/// Untrusted stored field results, never evaluated or refreshed.
/// Spans are UTF-8 bytes in the slide-local indexed paragraph.
#[derive(Debug, Serialize)]
pub struct CachedField {
    pub paragraph_index: usize,
    pub start_byte: usize,
    pub end_byte: usize,
    pub id: String,
    pub field_type: String,
}
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Block {
    Paragraph {
        text: String,
    },
    Table {
        rows: Vec<Vec<Vec<String>>>,
    },
    Picture {
        #[serde(flatten)]
        reference: PictureReference,
    },
}
/// Untrusted declarations only. No image decoder, renderer or OCR is invoked.
#[derive(Debug, Serialize)]
pub struct PictureReference {
    pub index: usize,
    pub shape_id: u32,
    pub name: String,
    pub title: Option<String>,
    pub description: Option<String>,
    pub relationship_id: String,
    pub part: String,
    pub declared_content_type: String,
    pub image_payload_verified: bool,
    pub image_decoded: bool,
    pub ocr_performed: bool,
}
#[derive(Debug, Serialize)]
pub struct ExtractionReport {
    #[serde(flatten)]
    pub report: Report,
    pub presentation: Option<Presentation>,
}
#[derive(Default)]
struct Budget {
    shapes: usize,
    paragraphs: usize,
    cells: usize,
    text: usize,
    relations: usize,
    relation_bytes: usize,
    xml_nodes: usize,
    xml_bytes: usize,
    pictures: usize,
    picture_metadata_bytes: usize,
    hyperlinks: usize,
    hyperlink_metadata_bytes: usize,
    field_ids: BTreeSet<String>,
    fields: Vec<CachedField>,
    slide_paragraph_start: usize,
}
/// See `xlsx::invalid`: `FILEFORGE_TRACE_INVALID` reveals the call site.
#[track_caller]
fn invalid() -> Error {
    let message = if std::env::var_os("FILEFORGE_TRACE_INVALID").is_some() {
        format!(
            "Malformed or ambiguous PPTX structure [at {}]",
            std::panic::Location::caller()
        )
    } else {
        "Malformed or ambiguous PPTX structure".into()
    };
    Error {
        code: "invalid_pptx",
        message,
        exit_code: 2,
    }
}
fn unsupported(message: &str) -> Error {
    Error {
        code: "unsupported_pptx",
        message: message.into(),
        exit_code: 3,
    }
}
fn budget() -> Error {
    Error::security("PPTX extraction budget exceeded")
}
pub(crate) fn mapped(e: Error) -> Error {
    match e.code {
        "invalid_xlsx" => invalid(),
        "unsupported_xlsx" => unsupported(&e.message),
        _ if e.message.contains("XLSX extraction budget") => budget(),
        _ => e,
    }
}
fn charge(n: &mut usize, add: usize, limit: usize) -> Result<(), Error> {
    *n = n.checked_add(add).ok_or_else(budget)?;
    if *n > limit {
        return Err(budget());
    }
    Ok(())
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
fn only(n: &Node, ns: &str, names: &[&str]) -> Result<(), Error> {
    structural(n)?;
    // Name the first offending element so a corpus failure is actionable.
    if let Some(c) = n
        .children
        .iter()
        .find(|c| c.namespace != ns || !names.contains(&c.name.as_str()))
    {
        return Err(unsupported(&format!(
            "Unsupported PPTX element <{}> in <{}> (namespace {}); no partial presentation returned",
            c.name, n.name, c.namespace
        )));
    }
    Ok(())
}
fn unique<'a>(n: &'a Node, ns: &str, name: &str) -> Result<Option<&'a Node>, Error> {
    let mut found = n.children.iter().filter(|c| c.is(ns, name));
    let first = found.next();
    if found.next().is_some() {
        return Err(invalid());
    }
    Ok(first)
}
fn required<'a>(n: &'a Node, ns: &str, name: &str) -> Result<&'a Node, Error> {
    unique(n, ns, name)?.ok_or_else(|| invalid())
}
fn attr<'a>(n: &'a Node, ns: &str, name: &str) -> Option<&'a str> {
    n.attrs.get(&(ns.into(), name.into())).map(String::as_str)
}
fn boolean(n: &Node, name: &str, default: bool) -> Result<bool, Error> {
    match n.attr(name) {
        None => Ok(default),
        Some("true" | "1") => Ok(true),
        Some("false" | "0") => Ok(false),
        _ => Err(invalid()),
    }
}
fn scalar(n: &Node) -> Result<&str, Error> {
    if !n.children.is_empty() {
        return Err(invalid());
    }
    Ok(&n.text)
}
fn xml_charge(n: &Node, b: &mut Budget) -> Result<(), Error> {
    charge(&mut b.xml_nodes, 1, MAX_XML_NODES)?;
    charge(
        &mut b.xml_bytes,
        n.namespace.len() + n.name.len() + n.text.len(),
        MAX_XML_RETAINED_BYTES,
    )?;
    for ((ns, k), v) in &n.attrs {
        charge(
            &mut b.xml_bytes,
            ns.len() + k.len() + v.len(),
            MAX_XML_RETAINED_BYTES,
        )?;
    }
    for c in &n.children {
        xml_charge(c, b)?;
    }
    Ok(())
}
pub(crate) fn append(out: &mut String, s: &str) -> Result<(), Error> {
    if out
        .len()
        .checked_add(s.len())
        .is_none_or(|n| n > MAX_OUTPUT_BYTES)
    {
        return Err(budget());
    }
    out.push_str(s);
    Ok(())
}
// Formatting is intentionally not interpreted. This closed list excludes fields,
// hyperlinks, extensions, blips, audio, embedded objects and all text containers.
fn decoration(n: &Node) -> Result<(), Error> {
    structural(n)?;
    let a = [
        "xfrm",
        "off",
        "ext",
        "chOff",
        "chExt",
        "prstGeom",
        "avLst",
        "gd",
        "custGeom",
        "gdLst",
        "ahLst",
        "ahXY",
        "ahPolar",
        "cxnLst",
        "cxn",
        "pos",
        "rect",
        "pathLst",
        "path",
        "moveTo",
        "lnTo",
        "pt",
        "arcTo",
        "quadBezTo",
        "cubicBezTo",
        "close",
        "noFill",
        "solidFill",
        "gradFill",
        "gsLst",
        "gs",
        "lin",
        "path",
        "fillToRect",
        "tileRect",
        "pattFill",
        "fgClr",
        "bgClr",
        "srgbClr",
        "schemeClr",
        "sysClr",
        "scrgbClr",
        "hslClr",
        "prstClr",
        "tint",
        "shade",
        "alpha",
        "alphaOff",
        "alphaMod",
        "hue",
        "hueOff",
        "hueMod",
        "sat",
        "satOff",
        "satMod",
        "lum",
        "lumOff",
        "lumMod",
        "red",
        "redOff",
        "redMod",
        "green",
        "greenOff",
        "greenMod",
        "blue",
        "blueOff",
        "blueMod",
        "comp",
        "inv",
        "gray",
        "gamma",
        "invGamma",
        "ln",
        "prstDash",
        "custDash",
        "ds",
        "round",
        "bevel",
        "miter",
        "headEnd",
        "tailEnd",
        "effectLst",
        "effectDag",
        "outerShdw",
        "innerShdw",
        "prstShdw",
        "glow",
        "blur",
        "softEdge",
        "reflection",
        "duotone",
        "clrChange",
        "clrFrom",
        "clrTo",
        "clrRepl",
        "grayscl",
        "alphaBiLevel",
        "alphaCeiling",
        "alphaFloor",
        "alphaInv",
        "alphaRepl",
        "biLevel",
        "fillOverlay",
        "relOff",
        "xfrm",
        "cont",
        "effect",
        "scene3d",
        "camera",
        "lightRig",
        "rot",
        "backdrop",
        "anchor",
        "norm",
        "up",
        "sp3d",
        "bevelT",
        "bevelB",
        "extrusionClr",
        "contourClr",
        "lnRef",
        "fillRef",
        "effectRef",
        "fontRef",
        "spLocks",
        "grpSpLocks",
        "graphicFrameLocks",
        "cxnSpLocks",
        "stCxn",
        "endCxn",
        "latin",
        "ea",
        "cs",
        "sym",
        "highlight",
        "uLnTx",
        "uLn",
        "uFillTx",
        "uFill",
        "tabLst",
        "tab",
        "buClrTx",
        "buClr",
        "buSzTx",
        "buSzPct",
        "buSzPts",
        "buFontTx",
        "buFont",
        "buNone",
        "buAutoNum",
        "buChar",
        "defRPr",
        "rPr",
        "endParaRPr",
        "noAutofit",
        "normAutofit",
        "spAutoFit",
        "cell3D",
        "lnL",
        "lnR",
        "lnT",
        "lnB",
        "lnTlToBr",
        "lnBlToTr",
    ];
    let p = [
        "cNvPr",
        "cNvSpPr",
        "cNvGrpSpPr",
        "cNvGraphicFramePr",
        "cNvCxnSpPr",
        "nvPr",
        "ph",
    ];
    if !((n.namespace == A && a.contains(&n.name.as_str()))
        || (n.namespace == P && p.contains(&n.name.as_str())))
    {
        // Name the offending element: real producers add thousands of decorations,
        // and a generic message cannot tell a formatting hint from an object.
        return Err(unsupported(&format!(
            "Unsupported PPTX formatting, extension or object declaration <{}> (namespace {})",
            n.name, n.namespace
        )));
    }
    // Relationship attributes are never silently discarded in accepted content.
    if n.attrs.keys().any(|(ns, _)| ns == R) {
        return Err(unsupported(
            "PPTX relationship-bearing formatting is unsupported",
        ));
    }
    for c in &n.children {
        decoration(c)?;
    }
    Ok(())
}
fn props(n: &Node) -> Result<(), Error> {
    structural(n)?;
    for c in &n.children {
        decoration(c)?;
    }
    Ok(())
}
// Only called for the paragraph-property contexts already accepted below.
// Do not put these names in decoration(): spacing is not a generic decoration.
fn paragraph_props(n: &Node) -> Result<(), Error> {
    structural(n)?;
    let mut next_spacing = 0;
    for c in &n.children {
        if let Some(index) = ["lnSpc", "spcBef", "spcAft"]
            .iter()
            .position(|name| c.is(A, name))
        {
            // Optional spacing declarations precede other paragraph children,
            // in schema order, and cannot be repeated. Existing decorations
            // retain their previous checks and are not newly schema-validated.
            if index < next_spacing {
                return Err(invalid());
            }
            next_spacing = index + 1;
            paragraph_spacing(c)?;
        } else {
            next_spacing = 3;
            decoration(c)?;
        }
    }
    Ok(())
}
fn paragraph_spacing(n: &Node) -> Result<(), Error> {
    structural(n)?;
    if !n.attrs.is_empty() {
        return Err(unsupported("Unsupported paragraph spacing attributes"));
    }
    if n.children.len() != 1 {
        return Err(invalid());
    }
    let value = &n.children[0];
    let max = if value.is(A, "spcPts") {
        158_400
    } else if value.is(A, "spcPct") {
        13_200_000
    } else {
        return Err(unsupported("Unsupported paragraph spacing value"));
    };
    structural(value)?;
    if !value.children.is_empty()
        || value
            .attrs
            .keys()
            .any(|(ns, name)| !ns.is_empty() || name != "val")
    {
        return Err(unsupported("Unsupported paragraph spacing value structure"));
    }
    let val = value.attr("val").ok_or_else(|| invalid())?;
    // Deliberate subset: the integer encoding emitted by python-pptx, not the
    // OOXML percentage-string union. No float parsing, layout or inheritance.
    if val.ends_with('%') {
        return Err(unsupported(
            "Percentage-string paragraph spacing is unsupported",
        ));
    }
    if val.is_empty() {
        return Err(invalid());
    }
    if !val.bytes().all(|b| b.is_ascii_digit()) {
        return Err(unsupported(
            "Only unsigned decimal paragraph spacing is supported",
        ));
    }
    let number: u32 = val.parse().map_err(|_| invalid())?;
    if number > max {
        return Err(invalid());
    }
    Ok(())
}
fn paragraph(n: &Node, b: &mut Budget, links: &mut Links<'_>) -> Result<String, Error> {
    charge(&mut b.paragraphs, 1, MAX_PARAGRAPHS)?;
    only(n, A, &["pPr", "r", "br", "fld", "endParaRPr"])?;
    unique(n, A, "pPr")?;
    unique(n, A, "endParaRPr")?;
    let mut text = String::new();
    for c in &n.children {
        match c.name.as_str() {
            "pPr" => paragraph_props(c)?,
            "endParaRPr" => decoration(c)?,
            "r" => {
                only(c, A, &["rPr", "t"])?;
                let t = scalar(required(c, A, "t")?)?;
                if let Some(p) = unique(c, A, "rPr")? {
                    links.run_properties(p, b, text.len(), t.len())?;
                }
                charge(&mut b.text, t.len(), MAX_OUTPUT_BYTES)?;
                append(&mut text, t)?;
            }
            "fld" => {
                only(c, A, &["rPr", "pPr", "t"])?;
                if c.attrs
                    .keys()
                    .any(|(ns, name)| !ns.is_empty() || !["id", "type"].contains(&name.as_str()))
                {
                    return Err(unsupported("Unsupported cached field attributes"));
                }
                let id = attr(c, "", "id").ok_or_else(|| invalid())?;
                let bytes = id.as_bytes();
                if bytes.len() != 38
                    || bytes[0] != b'{'
                    || bytes[37] != b'}'
                    || bytes[1..37].iter().enumerate().any(|(i, v)| {
                        if [8, 13, 18, 23].contains(&i) {
                            *v != b'-'
                        } else {
                            !v.is_ascii_hexdigit()
                        }
                    })
                {
                    return Err(invalid());
                }
                let field_type = attr(c, "", "type").ok_or_else(|| invalid())?;
                if ![
                    "slidenum",
                    "datetime1",
                    "datetime2",
                    "datetime3",
                    "datetime4",
                    "datetime5",
                    "datetime6",
                    "datetime7",
                    "datetime8",
                    "datetime9",
                    "datetime10",
                    "datetime11",
                    "datetime12",
                    "datetime13",
                ]
                .contains(&field_type)
                {
                    return Err(unsupported("Unsupported cached field type"));
                }
                if b.field_ids.len() >= MAX_CACHED_FIELDS {
                    return Err(budget());
                }
                if !b.field_ids.insert(id.to_ascii_lowercase()) {
                    return Err(invalid());
                }
                if let Some(p) = unique(c, A, "rPr")? {
                    decoration(p)?;
                }
                if let Some(p) = unique(c, A, "pPr")? {
                    paragraph_props(p)?;
                }
                let t = required(c, A, "t")?;
                if t.attrs.keys().any(|(ns, name)| {
                    ns != "http://www.w3.org/XML/1998/namespace" || name != "space"
                }) {
                    return Err(unsupported("Unsupported cached text attributes"));
                }
                if attr(t, "http://www.w3.org/XML/1998/namespace", "space")
                    .is_some_and(|v| !["default", "preserve"].contains(&v))
                {
                    return Err(invalid());
                }
                let stored = scalar(t)?;
                charge(&mut b.text, stored.len(), MAX_OUTPUT_BYTES)?;
                let start_byte = text.len();
                append(&mut text, stored)?;
                b.fields.push(CachedField {
                    paragraph_index: b.paragraphs - b.slide_paragraph_start - 1,
                    start_byte,
                    end_byte: text.len(),
                    id: id.into(),
                    field_type: field_type.into(),
                });
            }
            "br" => {
                only(c, A, &["rPr"])?;
                if let Some(p) = unique(c, A, "rPr")? {
                    decoration(p)?;
                }
                charge(&mut b.text, 1, MAX_OUTPUT_BYTES)?;
                append(&mut text, "\n")?;
            }
            _ => return Err(invalid()),
        }
    }
    Ok(text)
}
fn text_body(n: &Node, b: &mut Budget, links: &mut Links<'_>) -> Result<Vec<String>, Error> {
    only(n, A, &["bodyPr", "lstStyle", "p"])?;
    props(required(n, A, "bodyPr")?)?;
    if let Some(s) = unique(n, A, "lstStyle")? {
        only(
            s,
            A,
            &[
                "defPPr", "lvl1pPr", "lvl2pPr", "lvl3pPr", "lvl4pPr", "lvl5pPr", "lvl6pPr",
                "lvl7pPr", "lvl8pPr", "lvl9pPr",
            ],
        )?;
        for p in &s.children {
            paragraph_props(p)?;
        }
    }
    let mut result = Vec::new();
    for p in &n.children {
        if p.is(A, "p") {
            result.push(paragraph(p, b, links)?);
        }
    }
    if result.is_empty() {
        return Err(invalid());
    }
    Ok(result)
}
fn nonvisual(n: &Node, names: &[&str]) -> Result<(), Error> {
    only(n, P, names)?;
    for name in names {
        decoration(required(n, P, name)?)?;
    }
    Ok(())
}
fn table(n: &Node, b: &mut Budget, links: &mut Links<'_>) -> Result<Block, Error> {
    only(n, A, &["tblPr", "tblGrid", "tr"])?;
    if let Some(p) = unique(n, A, "tblPr")? {
        structural(p)?;
        for c in &p.children {
            if c.is(A, "tableStyleId") {
                scalar(c)?;
            } else {
                decoration(c)?;
            }
        }
    }
    let grid = required(n, A, "tblGrid")?;
    only(grid, A, &["gridCol"])?;
    let columns = grid.children.len();
    if columns == 0 || columns > MAX_TABLE_CELLS {
        return Err(invalid());
    }
    for c in &grid.children {
        if !c.children.is_empty() {
            return Err(unsupported("Extended table grids are unsupported"));
        }
        structural(c)?;
    }
    let mut rows = Vec::new();
    for row in n.children.iter().filter(|c| c.is(A, "tr")) {
        only(row, A, &["tc"])?;
        if row.children.len() != columns {
            return Err(unsupported(
                "Only simple rectangular PPTX tables are supported",
            ));
        }
        let mut cells = Vec::new();
        for c in &row.children {
            charge(&mut b.cells, 1, MAX_TABLE_CELLS)?;
            for key in ["rowSpan", "gridSpan"] {
                if c.attr(key).is_some_and(|v| v != "1") {
                    return Err(unsupported("Merged PPTX table cells are unsupported"));
                }
            }
            for key in ["hMerge", "vMerge"] {
                if boolean(c, key, false)? {
                    return Err(unsupported("Merged PPTX table cells are unsupported"));
                }
            }
            only(c, A, &["txBody", "tcPr"])?;
            if let Some(p) = unique(c, A, "tcPr")? {
                props(p)?;
            }
            cells.push(text_body(required(c, A, "txBody")?, b, links)?);
        }
        rows.push(cells);
    }
    if rows.is_empty() {
        return Err(invalid());
    }
    Ok(Block::Table { rows })
}
struct Pictures<'a> {
    relations: Option<&'a BTreeMap<String, Relation>>,
    content_types: &'a ContentTypes,
    used: BTreeSet<String>,
}
// Only the embedded image ID may carry a picture relationship attribute.
fn picture_relationship_attributes(n: &Node) -> Result<(), Error> {
    for (ns, name) in n.attrs.keys() {
        if ns == R && !(n.is(A, "blip") && name == "embed") {
            return Err(unsupported(
                "Linked or relationship-bearing picture properties are unsupported",
            ));
        }
    }
    for c in &n.children {
        picture_relationship_attributes(c)?;
    }
    Ok(())
}
fn picture(n: &Node, b: &mut Budget, pictures: &mut Pictures<'_>) -> Result<Block, Error> {
    picture_relationship_attributes(n)?;
    only(n, P, &["nvPicPr", "blipFill", "spPr", "style"])?;
    let nv = required(n, P, "nvPicPr")?;
    only(nv, P, &["cNvPr", "cNvPicPr", "nvPr"])?;
    let info = required(nv, P, "cNvPr")?;
    // Reuse inert nonvisual checks; picture locks are a narrowly scoped addition.
    decoration(info)?;
    let locks = required(nv, P, "cNvPicPr")?;
    only(locks, A, &["picLocks"])?;
    if let Some(lock) = unique(locks, A, "picLocks")? {
        structural(lock)?;
        if !lock.children.is_empty() {
            return Err(unsupported("Extended picture locks are unsupported"));
        }
    }
    decoration(required(nv, P, "nvPr")?)?;
    props(required(n, P, "spPr")?)?;
    if let Some(style) = unique(n, P, "style")? {
        props(style)?;
    }
    let fill = required(n, P, "blipFill")?;
    only(fill, A, &["blip", "srcRect", "stretch", "tile"])?;
    let blip = required(fill, A, "blip")?;
    structural(blip)?;
    if !blip.children.is_empty() {
        return Err(unsupported(
            "Picture effects and image extensions are unsupported",
        ));
    }
    if attr(blip, R, "link").is_some()
        || blip
            .attrs
            .keys()
            .any(|(ns, name)| ns == R && name != "embed")
    {
        return Err(unsupported(
            "Linked or ambiguous pictures are unsupported and never fetched",
        ));
    }
    let id = attr(blip, R, "embed").ok_or_else(|| invalid())?;
    let relations = pictures.relations.ok_or_else(|| invalid())?;
    let part = related(relations, id, "image")?;
    let content_type = pictures
        .content_types
        .declared(part)
        .ok_or_else(|| invalid())?;
    if !["image/png", "image/jpeg"].contains(&content_type) {
        return Err(unsupported("Only declared PNG/JPEG picture references are supported; image payloads are not verified"));
    }
    if let Some(rect) = unique(fill, A, "srcRect")? {
        structural(rect)?;
        if !rect.children.is_empty() {
            return Err(invalid());
        }
    }
    let stretch = unique(fill, A, "stretch")?;
    let tile = unique(fill, A, "tile")?;
    if stretch.is_some() && tile.is_some() {
        return Err(invalid());
    }
    if let Some(stretch) = stretch {
        only(stretch, A, &["fillRect"])?;
        if let Some(rect) = unique(stretch, A, "fillRect")? {
            structural(rect)?;
            if !rect.children.is_empty() {
                return Err(invalid());
            }
        }
    }
    if let Some(tile) = tile {
        structural(tile)?;
        if !tile.children.is_empty() {
            return Err(invalid());
        }
    }
    let shape_id: u32 = info
        .required("id")
        .map_err(mapped)?
        .parse()
        .map_err(|_| invalid())?;
    let name = info.required("name").map_err(mapped)?;
    let title = info.attr("title");
    let description = info.attr("descr");
    charge(
        &mut b.picture_metadata_bytes,
        name.len()
            + title.map_or(0, str::len)
            + description.map_or(0, str::len)
            + id.len()
            + part.len()
            + content_type.len(),
        MAX_PICTURE_METADATA_BYTES,
    )?;
    charge(&mut b.pictures, 1, MAX_SHAPES)?;
    pictures.used.insert(id.into());
    Ok(Block::Picture {
        reference: PictureReference {
            index: b.pictures,
            shape_id,
            name: name.into(),
            title: title.map(str::to_owned),
            description: description.map(str::to_owned),
            relationship_id: id.into(),
            part: part.into(),
            declared_content_type: content_type.into(),
            image_payload_verified: false,
            image_decoded: false,
            ocr_performed: false,
        },
    })
}
fn shapes(
    n: &Node,
    b: &mut Budget,
    blocks: &mut Vec<Block>,
    pictures: &mut Pictures<'_>,
    links: &mut Links<'_>,
) -> Result<(), Error> {
    only(
        n,
        P,
        &[
            "nvGrpSpPr",
            "grpSpPr",
            "sp",
            "grpSp",
            "graphicFrame",
            "cxnSp",
            "pic",
        ],
    )?;
    nonvisual(
        required(n, P, "nvGrpSpPr")?,
        &["cNvPr", "cNvGrpSpPr", "nvPr"],
    )?;
    props(required(n, P, "grpSpPr")?)?;
    for s in &n.children {
        match s.name.as_str() {
            "nvGrpSpPr" | "grpSpPr" => (),
            "grpSp" => {
                charge(&mut b.shapes, 1, MAX_SHAPES)?;
                shapes(s, b, blocks, pictures, links)?;
            }
            "sp" => {
                charge(&mut b.shapes, 1, MAX_SHAPES)?;
                only(s, P, &["nvSpPr", "spPr", "style", "txBody"])?;
                nonvisual(required(s, P, "nvSpPr")?, &["cNvPr", "cNvSpPr", "nvPr"])?;
                props(required(s, P, "spPr")?)?;
                if let Some(p) = unique(s, P, "style")? {
                    props(p)?;
                }
                if let Some(t) = unique(s, P, "txBody")? {
                    for text in text_body(t, b, links)? {
                        blocks.push(Block::Paragraph { text });
                    }
                }
            }
            "pic" => {
                charge(&mut b.shapes, 1, MAX_SHAPES)?;
                blocks.push(picture(s, b, pictures)?);
            }
            "cxnSp" => {
                charge(&mut b.shapes, 1, MAX_SHAPES)?;
                only(s, P, &["nvCxnSpPr", "spPr", "style"])?;
                nonvisual(
                    required(s, P, "nvCxnSpPr")?,
                    &["cNvPr", "cNvCxnSpPr", "nvPr"],
                )?;
                props(required(s, P, "spPr")?)?;
                if let Some(p) = unique(s, P, "style")? {
                    props(p)?;
                }
            }
            "graphicFrame" => {
                charge(&mut b.shapes, 1, MAX_SHAPES)?;
                structural(s)?;
                if s.children.iter().any(|c| {
                    !(c.namespace == P && ["nvGraphicFramePr", "xfrm"].contains(&c.name.as_str())
                        || c.is(A, "graphic"))
                }) {
                    return Err(unsupported("Unsupported PPTX graphic frame"));
                }
                nonvisual(
                    required(s, P, "nvGraphicFramePr")?,
                    &["cNvPr", "cNvGraphicFramePr", "nvPr"],
                )?;
                props(required(s, P, "xfrm")?)?;
                let g = required(s, A, "graphic")?;
                only(g, A, &["graphicData"])?;
                let d = required(g, A, "graphicData")?;
                if d.attr("uri") != Some("http://schemas.openxmlformats.org/drawingml/2006/table") {
                    return Err(unsupported(&format!(
                        "Only simple table graphics are supported; charts and diagrams are unsupported (graphicData uri={:?})",
                        d.attr("uri")
                    )));
                }
                only(d, A, &["tbl"])?;
                blocks.push(table(required(d, A, "tbl")?, b, links)?);
            }
            _ => return Err(invalid()),
        }
    }
    Ok(())
}
#[derive(Debug)]
struct Relation {
    kind: String,
    target: String,
    external: bool,
}
fn relationships(
    n: &Node,
    base: &str,
    parts: &BTreeMap<String, Vec<u8>>,
    allow_text_hyperlinks: bool,
    b: &mut Budget,
    compat: OoxmlCompatibility,
    log: &mut OmissionLog,
) -> Result<BTreeMap<String, Relation>, Error> {
    if !n.is(REL, "Relationships") {
        return Err(invalid());
    }
    only(n, REL, &["Relationship"])?;
    let mut result = BTreeMap::new();
    for r in &n.children {
        structural(r)?;
        if !r.children.is_empty() {
            return Err(invalid());
        }
        let id = r.required("Id").map_err(mapped)?;
        let kind = r.required("Type").map_err(mapped)?;
        let raw = r.required("Target").map_err(mapped)?;
        if id.is_empty() || kind.is_empty() || raw.is_empty() {
            return Err(invalid());
        }
        let external = r.attr("TargetMode") == Some("External");
        if external && compat.is_lossy() {
            log.record(
                LOSS_EXTERNAL_TARGET,
                kind.rsplit('/').next().unwrap_or(kind).to_owned(),
            );
        }
        // `omitted` keeps every relationship inside the existing budget
        // accounting even when the compatibility policy drops it from the graph.
        let mut omitted = false;
        let target = match r.attr("TargetMode").unwrap_or("Internal") {
            "External" if allow_text_hyperlinks && kind == format!("{R}/hyperlink") => {
                // Newly admitted relationships get strict syntax checks. The
                // raw target is data, never a package path or network request.
                if !n.attrs.is_empty() || r.attrs.keys().any(|(ns, key)| !ns.is_empty() || !["Id", "Type", "Target", "TargetMode"].contains(&key.as_str())) {
                    return Err(unsupported("Unsupported hyperlink relationship attributes"));
                }
                raw.to_owned()
            }
            "External" if compat.is_lossy() => raw.to_owned(),
            "Internal" if kind != format!("{R}/hyperlink") => {
                let target = xlsx::resolve(base, raw).map_err(mapped)?;
                if !parts.contains_key(&target) {
                    if compat.is_lossy() {
                        // A dangling non-body part is omitted, not guessed.
                        log.record(
                            LOSS_OMITTED_RELATIONSHIP,
                            kind.rsplit('/').next().unwrap_or(kind).to_owned(),
                        );
                        omitted = true;
                        raw.to_owned()
                    } else {
                        return Err(invalid());
                    }
                } else {
                    target
                }
            }
            _ if compat.is_lossy() => {
                log.record(
                    LOSS_OMITTED_RELATIONSHIP,
                    kind.rsplit('/').next().unwrap_or(kind).to_owned(),
                );
                omitted = true;
                raw.to_owned()
            }
            _ => return Err(unsupported("Only slide-local inert external text hyperlinks are supported; other external relationships and internal hyperlinks are unsupported and never fetched")),
        };
        charge(&mut b.relations, 1, MAX_RELATIONSHIPS)?;
        charge(
            &mut b.relation_bytes,
            id.len() + kind.len() + target.len(),
            MAX_RELATIONSHIP_BYTES,
        )?;
        if omitted {
            continue;
        }
        if result
            .insert(
                id.into(),
                Relation {
                    kind: kind.into(),
                    target,
                    external,
                },
            )
            .is_some()
        {
            return Err(invalid());
        }
    }
    Ok(result)
}
fn related<'a>(
    rels: &'a BTreeMap<String, Relation>,
    id: &str,
    kind: &str,
) -> Result<&'a str, Error> {
    let r = rels.get(id).ok_or_else(|| invalid())?;
    if r.external || r.kind != format!("{R}/{kind}") {
        return Err(invalid());
    }
    Ok(&r.target)
}
fn xml_part<'a>(xml: &'a BTreeMap<String, Node>, name: &str) -> Result<&'a Node, Error> {
    xml.get(name).ok_or_else(|| invalid())
}
#[cfg(test)]
fn parse(bytes: &[u8]) -> Result<Presentation, Error> {
    parse_with_options(bytes, &OoxmlOptions::strict(), &mut OmissionLog::default())
}

fn parse_with_options(
    bytes: &[u8],
    options: &OoxmlOptions,
    log: &mut OmissionLog,
) -> Result<Presentation, Error> {
    if bytes.len() as u64 > options.max_input_bytes {
        return Err(budget());
    }
    let parts = xlsx::decode_parts_with_options(bytes, options, log).map_err(mapped)?;
    parse_parts_with_options(&parts, options.compatibility, log)
}
pub(crate) fn parse_parts_with_options(
    parts: &BTreeMap<String, Vec<u8>>,
    compat: OoxmlCompatibility,
    log: &mut OmissionLog,
) -> Result<Presentation, Error> {
    parse_body_parts(parts, compat, log, None)
}

fn parse_body_parts(
    parts: &BTreeMap<String, Vec<u8>>,
    compat: OoxmlCompatibility,
    log: &mut OmissionLog,
    verified_notes: Option<&BTreeSet<&str>>,
) -> Result<Presentation, Error> {
    let mut b = Budget::default();
    let mut xml = BTreeMap::new();
    for (name, data) in parts {
        if name.to_ascii_lowercase().ends_with("vbaproject.bin") {
            return Err(unsupported("Macro-enabled PPTX packages are unsupported"));
        }
        if name.ends_with(".xml") || name.ends_with(".rels") {
            let n = xlsx::xml(data).map_err(mapped)?;
            xml_charge(&n, &mut b)?;
            xml.insert(name.clone(), n);
        }
    }
    let content_types =
        ContentTypes::parse(xml_part(&xml, "[Content_Types].xml")?).map_err(mapped)?;
    let types = &content_types.overrides;
    let mut graph: BTreeMap<String, BTreeMap<String, Relation>> = BTreeMap::new();
    for (name, n) in &xml {
        if name.ends_with(".rels") {
            let (source, base) = if name == "_rels/.rels" {
                (String::new(), String::new())
            } else {
                let (base, file) = name.rsplit_once("/_rels/").ok_or_else(|| invalid())?;
                let source = format!(
                    "{base}/{}",
                    file.strip_suffix(".rels").ok_or_else(|| invalid())?
                );
                if !parts.contains_key(&source) {
                    return Err(invalid());
                }
                (source, base.into())
            };
            let allow_text_hyperlinks = types.get(&source).map(String::as_str) == Some(SLIDE_TYPE)
                && xml.get(&source).is_some_and(|node| node.is(P, "sld"));
            graph.insert(
                source,
                relationships(n, &base, parts, allow_text_hyperlinks, &mut b, compat, log)?,
            );
        }
    }
    let roots = graph.get("").ok_or_else(|| invalid())?;
    let mut mains = roots
        .values()
        .filter(|r| r.kind == format!("{R}/officeDocument"));
    let main = &mains.next().ok_or_else(|| invalid())?.target;
    if mains.next().is_some() {
        return Err(invalid());
    }
    if types.get(main).map(String::as_str) != Some(MAIN_TYPE) {
        return Err(unsupported(
            "Only Transitional non-macro PPTX presentations are supported",
        ));
    }
    let root = xml_part(&xml, main)?;
    if !root.is(P, "presentation") {
        return Err(unsupported("Only Transitional PresentationML is supported"));
    }
    let mut allowed = vec![
        "sldMasterIdLst",
        "sldIdLst",
        "sldSz",
        "notesSz",
        "defaultTextStyle",
    ];
    if verified_notes.is_some() {
        allowed.push("notesMasterIdLst");
    }
    only(root, P, &allowed)?;
    let rels = graph.get(main).ok_or_else(|| invalid())?;
    if let Some(masters) = unique(root, P, "notesMasterIdLst")? {
        only(masters, P, &["notesMasterId"])?;
        let mut targets = BTreeSet::new();
        for master in &masters.children {
            structural(master)?;
            let target = related(
                rels,
                attr(master, R, "id").ok_or_else(invalid)?,
                "notesMaster",
            )?;
            if !master.children.is_empty()
                || !targets.insert(target)
                || types.get(target).map(String::as_str) != Some(notes::NOTES_MASTER_TYPE)
            {
                return Err(invalid());
            }
        }
    }
    for name in ["sldSz", "notesSz"] {
        if let Some(n) = unique(root, P, name)? {
            structural(n)?;
            if !n.children.is_empty() {
                return Err(invalid());
            }
        }
    }
    if let Some(style) = unique(root, P, "defaultTextStyle")? {
        only(
            style,
            A,
            &[
                "defPPr", "lvl1pPr", "lvl2pPr", "lvl3pPr", "lvl4pPr", "lvl5pPr", "lvl6pPr",
                "lvl7pPr", "lvl8pPr", "lvl9pPr",
            ],
        )?;
        for p in &style.children {
            props(p)?;
        }
    }
    if let Some(masters) = unique(root, P, "sldMasterIdLst")? {
        only(masters, P, &["sldMasterId"])?;
        let mut master_ids = BTreeSet::new();
        let mut master_targets = BTreeSet::new();
        for m in &masters.children {
            structural(m)?;
            if !m.children.is_empty() {
                return Err(invalid());
            }
            let id: u32 = m
                .required("id")
                .map_err(mapped)?
                .parse()
                .map_err(|_| invalid())?;
            let target = related(
                rels,
                attr(m, R, "id").ok_or_else(|| invalid())?,
                "slideMaster",
            )?;
            if !master_ids.insert(id)
                || !master_targets.insert(target)
                || types.get(target).map(String::as_str) != Some(MASTER_TYPE)
            {
                return Err(invalid());
            }
        }
    }
    let entries = slide_entries(root, types, |id| related(rels, id, "slide"))?;
    let targets: BTreeSet<_> = entries.iter().map(|(_, target)| *target).collect();
    let mut slides = Vec::new();
    for (id, target) in entries {
        let slide = xml_part(&xml, target)?;
        let hidden = slide_hidden(slide)?;
        only(slide, P, &["cSld", "clrMapOvr"])?;
        if let Some(map) = unique(slide, P, "clrMapOvr")? {
            only(map, A, &["masterClrMapping", "overrideClrMapping"])?;
            for c in &map.children {
                structural(c)?;
                if !c.children.is_empty() {
                    return Err(invalid());
                }
            }
        }
        let common = required(slide, P, "cSld")?;
        only(common, P, &["bg", "spTree"])?;
        if let Some(bg) = unique(common, P, "bg")? {
            only(bg, P, &["bgPr", "bgRef"])?;
            for p in &bg.children {
                props(p)?;
            }
        }
        let mut blocks = Vec::new();
        b.slide_paragraph_start = b.paragraphs;
        let mut pictures = Pictures {
            relations: graph.get(target),
            content_types: &content_types,
            used: BTreeSet::new(),
        };
        let mut links = Links::new(graph.get(target));
        shapes(
            required(common, P, "spTree")?,
            &mut b,
            &mut blocks,
            &mut pictures,
            &mut links,
        )?;
        links.finish()?;
        if let Some(relations) = pictures.relations {
            if relations
                .iter()
                .any(|(id, r)| r.kind == format!("{R}/image") && !pictures.used.contains(id))
            {
                return Err(unsupported(
                    "Unreferenced slide-local image relationships are unsupported",
                ));
            }
        }
        slides.push(Slide {
            index: slides.len() + 1,
            id,
            part: target.into(),
            hidden,
            blocks,
            cached_fields: std::mem::take(&mut b.fields),
            hyperlinks: links.items,
        });
    }
    // Closed relationship classes. Layout/master/theme payloads are metadata only;
    // their stored text is intentionally not interpreted or inherited.
    for (source, relations) in &graph {
        for r in relations.values() {
            let suffix = r.kind.strip_prefix(&format!("{R}/"));
            let allowed = if source.is_empty() {
                suffix==Some("officeDocument") || suffix==Some("extended-properties") || suffix==Some("custom-properties") || r.kind=="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" || r.kind=="http://schemas.openxmlformats.org/package/2006/relationships/metadata/thumbnail"
            } else if source == main {
                suffix.is_some_and(|s| {
                    [
                        "slide",
                        "slideMaster",
                        "presProps",
                        "viewProps",
                        "tableStyles",
                        "theme",
                        "printerSettings",
                    ]
                    .contains(&s)
                }) || (verified_notes.is_some() && suffix == Some("notesMaster"))
            } else if targets.contains(source.as_str()) {
                matches!(suffix, Some("slideLayout" | "image"))
                    || (suffix == Some("hyperlink") && r.external)
                    || (suffix == Some("notesSlide")
                        && verified_notes.is_some_and(|notes| notes.contains(r.target.as_str())))
            } else if verified_notes.is_some_and(|notes| notes.contains(source.as_str())) {
                matches!(suffix, Some("slide" | "notesMaster"))
            } else {
                match types.get(source).map(String::as_str) {
                    Some(LAYOUT_TYPE) => {
                        suffix.is_some_and(|s| ["slideMaster", "image"].contains(&s))
                    }
                    Some(MASTER_TYPE) => {
                        suffix.is_some_and(|s| ["slideLayout", "theme", "image"].contains(&s))
                    }
                    Some(THEME_TYPE) => suffix == Some("image"),
                    Some(notes::NOTES_MASTER_TYPE) if verified_notes.is_some() => {
                        matches!(suffix, Some("theme" | "image"))
                    }
                    _ => false,
                }
            };
            if !allowed {
                // Under the explicit compatibility policy, relationship classes
                // outside the slide-local text graph (notes, comments, tags,
                // chart payloads, ...) are omitted and declared, never fetched.
                if compat.is_lossy() {
                    log.record(
                        LOSS_OMITTED_RELATIONSHIP,
                        format!("{}/{}", source, suffix.unwrap_or(&r.kind)),
                    );
                    continue;
                }
                return Err(unsupported(&format!(
                    "Unsupported PPTX relationship <{}> from <{}>; notes, comments, hyperlink or embedded content; no partial presentation returned",
                    suffix.unwrap_or(&r.kind),
                    source
                )));
            }
            let expected = match suffix {
                Some("slide") => Some((SLIDE_TYPE, P, "sld")),
                Some("slideLayout") => Some((LAYOUT_TYPE, P, "sldLayout")),
                Some("slideMaster") => Some((MASTER_TYPE, P, "sldMaster")),
                Some("theme") => Some((THEME_TYPE, A, "theme")),
                Some("notesSlide") => Some((notes::NOTES_TYPE, P, "notes")),
                Some("notesMaster") => Some((notes::NOTES_MASTER_TYPE, P, "notesMaster")),
                _ => None,
            };
            if let Some((kind, ns, root)) = expected {
                if types.get(&r.target).map(String::as_str) != Some(kind)
                    || !xml_part(&xml, &r.target)?.is(ns, root)
                {
                    return Err(invalid());
                }
            }
        }
    }
    // Layout/master inheritance is deliberately not traversed. Validate singleton
    // edges without recursively expanding their cyclic layout/master graph.
    for (source, relations) in &graph {
        for kind in ["slideLayout", "slideMaster"] {
            if (targets.contains(source.as_str())
                || types.get(source).map(String::as_str) == Some(LAYOUT_TYPE))
                && relations
                    .values()
                    .filter(|r| r.kind == format!("{R}/{kind}"))
                    .count()
                    > 1
            {
                return Err(invalid());
            }
        }
    }
    for (part, n) in &xml {
        if n.is(P, "sld") && !targets.contains(part.as_str()) {
            // WPS/PowerPoint "expanded" presentations keep legacy slide parts
            // that are no longer in sldIdLst. Under the explicit compatibility
            // policy they are ignored and declared; they are never rendered as
            // a second, hidden presentation.
            if compat.is_lossy() {
                log.record(LOSS_OMITTED_PART, format!("slide_xml/{part}"));
                continue;
            }
            return Err(unsupported("Unreferenced slide parts are unsupported"));
        }
    }
    // Reject orphan slides rather than silently omitting a second presentation.
    for (part, kind) in types {
        if kind == SLIDE_TYPE && !targets.contains(part.as_str()) {
            if compat.is_lossy() {
                log.record(LOSS_OMITTED_PART, format!("slide_content_type/{part}"));
                continue;
            }
            return Err(unsupported("Unreferenced slide parts are unsupported"));
        }
    }
    let text = if verified_notes.is_some() {
        // This projection builds its own bounded body+notes text from the blocks.
        String::new()
    } else {
        render_slides(&slides)?
    };
    Ok(Presentation {
        format: "pptx",
        slides,
        text,
        selection: None,
    })
}

pub(crate) fn slide_entries<'a>(
    root: &Node,
    types: &BTreeMap<String, String>,
    slide_target: impl Fn(&str) -> Result<&'a str, Error>,
) -> Result<Vec<(u32, &'a str)>, Error> {
    if !root.is(P, "presentation") {
        return Err(unsupported("Only Transitional PresentationML is supported"));
    }
    let list = required(root, P, "sldIdLst")?;
    only(list, P, &["sldId"])?;
    if list.children.len() > MAX_SLIDES {
        return Err(budget());
    }
    let mut ids = BTreeSet::new();
    let mut targets = BTreeSet::new();
    let mut entries = Vec::new();
    for entry in &list.children {
        structural(entry)?;
        if !entry.children.is_empty() {
            return Err(invalid());
        }
        let id: u32 = entry
            .required("id")
            .map_err(mapped)?
            .parse()
            .map_err(|_| invalid())?;
        if id < 256 || !ids.insert(id) {
            return Err(invalid());
        }
        let target = slide_target(attr(entry, R, "id").ok_or_else(|| invalid())?)?;
        if !targets.insert(target) || types.get(target).map(String::as_str) != Some(SLIDE_TYPE) {
            return Err(invalid());
        }
        entries.push((id, target));
    }
    Ok(entries)
}

pub(crate) fn slide_hidden(slide: &Node) -> Result<bool, Error> {
    if !slide.is(P, "sld") {
        return Err(invalid());
    }
    Ok(!boolean(slide, "show", true)?)
}

fn render_slides(slides: &[Slide]) -> Result<String, Error> {
    let mut text = String::new();
    for s in slides {
        if !text.is_empty() {
            append(&mut text, "\n")?;
        }
        append(
            &mut text,
            &format!(
                "[Slide {}{}]\n",
                s.index,
                if s.hidden { " (hidden)" } else { "" }
            ),
        )?;
        render_slide_blocks(s, &mut text)?;
    }
    Ok(text)
}

pub(crate) fn render_slide_blocks(s: &Slide, text: &mut String) -> Result<(), Error> {
    for block in &s.blocks {
        match block {
            Block::Paragraph { text: paragraph } => {
                append(text, paragraph)?;
                append(text, "\n")?;
            }
            Block::Picture { reference } => {
                append(
                    text,
                    &format!(
                        "[Picture {}: image content not extracted]\n",
                        reference.index
                    ),
                )?;
            }
            Block::Table { rows } => {
                for row in rows {
                    for (i, cell) in row.iter().enumerate() {
                        if i > 0 {
                            append(text, "\t")?;
                        }
                        for (j, paragraph) in cell.iter().enumerate() {
                            if j > 0 {
                                append(text, "\n")?;
                            }
                            append(text, paragraph)?;
                        }
                    }
                    append(text, "\n")?;
                }
            }
        }
    }
    Ok(())
}
fn selection_error() -> Error {
    Error { code: "invalid_slide_selection", message: "Use distinct one-based slide indices or inclusive ranges such as 1,3-5; no whitespace, leading zeros, overlaps, reversed ranges or indices outside the presentation".into(), exit_code: 2 }
}
pub(crate) fn selected_indices(spec: &str, source_count: usize) -> Result<BTreeSet<usize>, Error> {
    if spec.len() > MAX_SELECTION_BYTES {
        return Err(budget());
    }
    if spec.is_empty() {
        return Err(selection_error());
    }
    // A bounded pre-scan makes the term budget independent of duplicate/value
    // error precedence. The byte cap above bounds this scan before allocation.
    if spec.split(',').count() > MAX_SELECTION_TERMS {
        return Err(budget());
    }
    let mut selected = BTreeSet::new();
    let index = |value: &str| -> Result<usize, Error> {
        if value.is_empty() || value.starts_with('0') || !value.bytes().all(|c| c.is_ascii_digit())
        {
            return Err(selection_error());
        }
        let value: usize = value.parse().map_err(|_| selection_error())?;
        if value == 0 || value > source_count || value > MAX_SLIDES {
            return Err(selection_error());
        }
        Ok(value)
    };
    for term in spec.split(',') {
        let (first, last) = match term.split_once('-') {
            Some((first, last)) => (index(first)?, index(last)?),
            None => {
                let one = index(term)?;
                (one, one)
            }
        };
        if first > last {
            return Err(selection_error());
        }
        // Both endpoints were bounded before any range expansion.
        for value in first..=last {
            if !selected.insert(value) {
                return Err(selection_error());
            }
        }
    }
    Ok(selected)
}
fn select(mut presentation: Presentation, selection: &Selection) -> Result<Presentation, Error> {
    let Some(spec) = &selection.slides else {
        return Ok(presentation);
    };
    let source_slide_count = presentation.slides.len();
    let selected = selected_indices(spec, source_slide_count)?;
    // Retain original source order and indices, including global picture indices.
    presentation.slides.retain(|s| selected.contains(&s.index));
    presentation.text = render_slides(&presentation.slides)?;
    presentation.selection = Some(SelectionSummary {
        requested: spec.clone(),
        source_slide_count,
        returned_slide_count: presentation.slides.len(),
        selected_indices: selected.into_iter().collect(),
        parsing_scope: "full_presentation",
    });
    Ok(presentation)
}
/// All-or-error stored-slide extraction. Never writes or fetches external data.
pub fn extract(policy: &Policy, path: &Path) -> ExtractionReport {
    extract_with_selection(policy, path, &Selection::default())
}
/// Full package admission and source-wide budgets precede output selection.
pub fn extract_with_selection(
    policy: &Policy,
    path: &Path,
    selection: &Selection,
) -> ExtractionReport {
    extract_opened(policy, path, selection, policy.open(path))
}
pub(crate) fn extract_opened(
    policy: &Policy,
    path: &Path,
    selection: &Selection,
    file: Result<std::fs::File, Error>,
) -> ExtractionReport {
    extract_body(policy, path, selection, file, false, None).0
}

pub(crate) fn extract_with_notes(
    policy: &Policy,
    path: &Path,
    expected_sha256: Option<&str>,
) -> (ExtractionReport, Option<notes::PresentationNotes>) {
    extract_body(
        policy,
        path,
        &Selection::default(),
        policy.open(path),
        true,
        expected_sha256,
    )
}

fn extract_body(
    policy: &Policy,
    path: &Path,
    selection: &Selection,
    file: Result<std::fs::File, Error>,
    include_speaker_notes: bool,
    expected_sha256: Option<&str>,
) -> (ExtractionReport, Option<notes::PresentationNotes>) {
    let start = Instant::now();
    let mut report = Report::new(path);
    report.engine = "fileforge-pptx-subset";
    let options = policy.ooxml_options();
    let mut log = OmissionLog::default();
    let result = (|| {
        let file = file?;
        let size = file.metadata().map_err(Error::io)?.len();
        report.input.size_bytes = Some(size);
        let limit = options.max_input_bytes;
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
        if include_speaker_notes {
            // Admit the ZIP once. Check active notes while their text subtrees
            // are still unmodified, then normalize supported body metadata.
            report.input.size_bytes = Some(bytes.len() as u64);
            report.input.bytes_hashed = report.input.size_bytes;
            let digest = crate::sha256_bytes(&bytes);
            if let Some(expected) = expected_sha256 {
                crate::check_expected_sha256(expected, &digest)?;
            }
            report.input.sha256 = Some(digest);
            let mut parts = xlsx::decode_unmodified_parts(&bytes, &options).map_err(mapped)?;
            let notes = notes::parse(&parts, selection, options.compatibility, &mut log)?;
            if options.compatibility.is_lossy() {
                crate::ooxml_compat::normalize_pptx_with_speaker_notes(&mut parts, &mut log);
            }
            let active = notes
                .slides
                .iter()
                .filter_map(|s| s.notes_part.as_deref())
                .collect();
            let presentation =
                parse_body_parts(&parts, options.compatibility, &mut log, Some(&active))?;
            Ok((presentation, Some(notes)))
        } else {
            // Build the complete presentation before output selection.
            let presentation = select(parse_with_options(&bytes, &options, &mut log)?, selection)?;
            Ok((presentation, None))
        }
    })();
    let (presentation, notes) = match result {
        Ok((p, notes)) => {
            report.input.detected_format = Some(Format::OoxmlPresentation);
            report.input.evidence = Some("bounded_transitional_pptx_subset_parse");
            report.fidelity = "slide_local_stored_text_and_picture_references";
            if notes.is_some() {
                report.input.evidence = Some("bounded_transitional_pptx_body_and_notes_parse");
                report.fidelity = "slide_local_stored_text_and_speaker_note_paragraphs";
            }
            xlsx::apply_compatibility_losses(&mut report, log, options.compatibility);
            if notes.is_some() {
                report.notices.push(Diagnostic {
                    code: "pptx_body_and_speaker_notes_scope".into(),
                    message: "Stored slide-local paragraphs, simple tables, picture reference markers and active speaker-note body/plain-shape paragraphs only, in original slide order, including hidden and blank slides. Note-master inheritance, note chrome, image pixels, rendered layout and visual reading order are outside this projection. Active speaker notes were checked before lossy normalization. No relationship target is opened outside the package.".into(),
                });
            } else {
                report.notices.push(Diagnostic{code:"pptx_subset".into(),message:"Slide-local stored text and declared PNG/JPEG picture references only, in presentation relationship order and shape XML order, including blank and hidden slides. Not complete presentation content or visible/rendered text. Layout/master/theme text, placeholder inheritance, visibility, styling, generated bullets/numbering, visual reading order and rendering are not resolved; template prompts are not copied. Layout/master metadata is XML-parsed but not semantically interpreted; printer settings are ignored. Supported slide-local paragraphs and simple rectangular tables are preserved; formatting, non-picture shape names/alternative descriptions and non-text geometry are not reproduced. Supported paragraph line/before/after spacing declarations are validated but ignored; visual spacing and inheritance are not reproduced. Unsupported slide-local content and relationships fail the entire extraction. Picture references preserve untrusted shape names/title/alternative descriptions only as metadata; fixed text markers do not expose those strings as slide text. Picture MIME types are declarations, not image/payload verification. Image pixels are never decoded, exported, rendered or OCR-read, so pictured text and visuals are absent. Cropping, effects and visual placement are not reproduced. Supported slide-local field text is stored cache only and may be stale or arbitrary; field values are never evaluated, refreshed or verified against slide numbers or dates. Notes, comments, unsupported field types, charts, diagrams, media, embedded objects, linked images, internal hyperlinks, non-text links and other external relationships are unsupported. Table text uses tabs between cells; structured blocks retain cell boundaries. Package/schema validity and source authenticity are not established.".into()});
            }
            if p.slides.iter().any(|slide| !slide.hyperlinks.is_empty()) {
                report.warnings.push(Diagnostic { code: "pptx_hyperlinks".into(), message: "Supported slide-local text-run click targets are untrusted inert metadata in structured slide reports only. Targets may contain private paths, credentials or tokens; review before sharing reports or logs. They are never opened, fetched, executed, safety-checked or emitted as active links. Text/HTML/Markdown preserve labels only and omit destinations. A target string is not authorization to access it or evidence that it is a safe URL. Internal navigation, shape/picture/field/rollover links and other external relationships are unsupported.".into() });
            }
            if p.slides.iter().any(|slide| !slide.cached_fields.is_empty()) {
                report.warnings.push(Diagnostic {
                    code: "pptx_cached_fields".into(),
                    message: "This selection contains stored field text that may be stale or arbitrary; fields are not evaluated, refreshed or checked against actual dates or slide numbers.".into(),
                });
            }
            if p.slides.iter().any(|slide| slide.hidden) {
                report.warnings.push(Diagnostic {
                    code: "pptx_hidden_slides".into(),
                    message: "Selected output includes hidden slides, which may contain content absent from the normal slide show.".into(),
                });
            }
            if p.selection.is_some() {
                report.warnings.push(Diagnostic{code:"pptx_slide_selection".into(),message:"Slide selection filters output only after full presentation admission and source-wide budgets. Original slide and picture indices are preserved in source order; omitted slides have no placeholder blocks. This is not full-presentation output or a visual/rendered view.".into()});
            }
            (Some(p), notes)
        }
        Err(e) => {
            report.status = "failed";
            report.exit_code = e.exit_code;
            report.diagnostics.push(Diagnostic {
                code: e.code.into(),
                message: e.message,
            });
            report.losses.extend(log.into_diagnostics());
            (None, None)
        }
    };
    report.duration_ms = start.elapsed().as_millis();
    (
        ExtractionReport {
            report,
            presentation,
        },
        notes,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    fn archive(parts: &[(String, String)]) -> Vec<u8> {
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in parts {
            z.start_file(
                name,
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored),
            )
            .unwrap();
            z.write_all(data.as_bytes()).unwrap();
        }
        z.finish().unwrap().into_inner()
    }
    fn shape(text: &str) -> String {
        format!(
            r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="Text"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>"#
        )
    }
    fn slide(body: &str, hidden: bool) -> String {
        format!(
            r#"<p:sld xmlns:p="{P}" xmlns:a="{A}" xmlns:r="{R}" show="{}"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{body}</p:spTree></p:cSld></p:sld>"#,
            if hidden { "0" } else { "1" }
        )
    }
    fn parts(bodies: &[(&str, bool)]) -> Vec<(String, String)> {
        let mut types = format!(
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/ppt/presentation.xml" ContentType="{MAIN_TYPE}"/>"#
        );
        let mut list = String::new();
        let mut rels = format!(r#"<Relationships xmlns="{REL}">"#);
        let mut parts = vec![(
            "_rels/.rels".into(),
            format!(
                r#"<Relationships xmlns="{REL}"><Relationship Id="main" Type="{R}/officeDocument" Target="ppt/presentation.xml"/></Relationships>"#
            ),
        )];
        for (i, (body, hidden)) in bodies.iter().enumerate() {
            let number = bodies.len() - i;
            let name = format!("ppt/slides/slide{number}.xml");
            types += &format!(r#"<Override PartName="/{name}" ContentType="{SLIDE_TYPE}"/>"#);
            list += &format!(r#"<p:sldId id="{}" r:id="r{number}"/>"#, 256 + i);
            rels += &format!(
                r#"<Relationship Id="r{number}" Type="{R}/slide" Target="slides/slide{number}.xml"/>"#
            );
            parts.push((name, slide(body, *hidden)));
        }
        types += "</Types>";
        rels += "</Relationships>";
        parts.push(("[Content_Types].xml".into(), types));
        parts.push(("ppt/presentation.xml".into(),format!(r#"<p:presentation xmlns:p="{P}" xmlns:r="{R}"><p:sldIdLst>{list}</p:sldIdLst></p:presentation>"#)));
        parts.push(("ppt/_rels/presentation.xml.rels".into(), rels));
        parts
    }
    fn replace(parts: &mut [(String, String)], name: &str, from: &str, to: &str) {
        let s = &mut parts.iter_mut().find(|(n, _)| n == name).unwrap().1;
        assert!(s.contains(from));
        *s = s.replace(from, to);
    }
    fn link_parts(body: &str, relationships: &str) -> Vec<(String, String)> {
        let mut p = parts(&[(body, false)]);
        p.push((
            "ppt/slides/_rels/slide1.xml.rels".into(),
            format!(r#"<Relationships xmlns="{REL}">{relationships}</Relationships>"#),
        ));
        p
    }
    fn link_rel(id: &str, target: &str) -> String {
        format!(
            r#"<Relationship Id="{id}" Type="{R}/hyperlink" Target="{target}" TargetMode="External"/>"#
        )
    }
    fn linked_shape(text: &str, id: &str) -> String {
        shape(text).replace(
            "<a:r>",
            &format!(r#"<a:r><a:rPr><a:hlinkClick r:id="{id}"/></a:rPr>"#),
        )
    }
    #[test]
    fn text_hyperlinks_are_inert_metadata_with_exact_slide_local_utf8_spans() {
        let link = linked_shape("雪&#160;&#x2028;&lt;&amp;&gt;", "h");
        let body = link.replace(
            "<a:r><a:rPr>",
            "<a:r><a:t>prefix</a:t></a:r><a:br/><a:r><a:rPr>",
        );
        for target in [
            "https://example.invalid/?token=secret",
            "mailto:a@example.invalid",
            "file:///tmp/never-open",
            "../local/never-open",
            "javascript:alert(1)",
            "data:text/html,not-executed",
        ] {
            let p = parse(&archive(&link_parts(&body, &link_rel("h", target)))).unwrap();
            let slide = &p.slides[0];
            let h = &slide.hyperlinks[0];
            assert_eq!((h.paragraph_index, h.start_byte, h.end_byte), (0, 7, 18));
            assert_eq!(h.target, target);
            assert_eq!(h.target_mode, "External");
            assert_eq!(h.relationship_id, "h");
            assert_eq!(p.text, "[Slide 1]\nprefix\n雪\u{a0}\u{2028}<&>\n");
            assert!(!p.text.contains(target));
        }
        let body = linked_shape("", "h");
        let p = parse(&archive(&link_parts(&body, &link_rel("h", "not a URL")))).unwrap();
        assert_eq!(
            (
                p.slides[0].hyperlinks[0].start_byte,
                p.slides[0].hyperlinks[0].end_byte
            ),
            (0, 0)
        );
    }
    #[test]
    fn text_hyperlinks_fail_closed_for_actions_references_and_wrong_contexts() {
        let good = linked_shape("label", "h");
        let good_node = r#"<a:hlinkClick r:id="h"/>"#;
        for replacement in [
            "<a:hlinkClick/>",
            r#"<a:hlinkClick r:id=""/>"#,
            r#"<a:hlinkClick r:id="missing"/>"#,
            r#"<a:hlinkClick r:id="h" tooltip="private"/>"#,
            r#"<a:hlinkClick r:id="h" action="ppaction://hlinkshowjump?jump=nextslide"/>"#,
            r#"<a:hlinkClick r:id="h" history="true"/>"#,
            r#"<a:hlinkClick r:id="h"><a:snd r:embed="h"/></a:hlinkClick>"#,
            r#"<a:hlinkClick r:id="h"><a:extLst/></a:hlinkClick>"#,
            "<a:hlinkClick r:id=\"h\">\u{a0}</a:hlinkClick>",
            r#"<a:hlinkClick r:id="h"><![CDATA[hidden]]></a:hlinkClick>"#,
            r#"<a:hlinkClick r:id="h"/><a:hlinkClick r:id="h"/>"#,
            r#"<a:hlinkMouseOver r:id="h"/>"#,
            r#"<x:hlinkClick xmlns:x="urn:spoof" r:id="h"/>"#,
        ] {
            assert!(
                parse(&archive(&link_parts(
                    &good.replace(good_node, replacement),
                    &link_rel("h", "https://example.invalid")
                )))
                .is_err(),
                "{replacement}"
            );
        }
        for body in [
            shape("text").replace(
                "<a:p>",
                &format!("<a:p><a:pPr><a:defRPr>{good_node}</a:defRPr></a:pPr>"),
            ),
            shape("text").replace(
                "</a:p>",
                &format!("<a:endParaRPr>{good_node}</a:endParaRPr></a:p>"),
            ),
            shape("text").replace(
                "<a:r>",
                &format!("<a:br><a:rPr>{good_node}</a:rPr></a:br><a:r>"),
            ),
            shape("text").replace(
                "name=\"Text\"/>",
                &format!("name=\"Text\">{good_node}</p:cNvPr>"),
            ),
            shape("text").replace(
                "</a:r>",
                &format!(
                    "</a:r>{}",
                    field(1, "slidenum", "1")
                        .replace("<a:t>", &format!("<a:rPr>{good_node}</a:rPr><a:t>"))
                ),
            ),
        ] {
            assert!(parse(&archive(&link_parts(
                &body,
                &link_rel("h", "https://example.invalid")
            )))
            .is_err());
        }
        for relationship in [
            link_rel("h", "https://example.invalid")
                + &link_rel("unused", "https://example.invalid"),
            link_rel("h", "https://example.invalid").replace("/hyperlink", "/image"),
            link_rel("h", "../presentation.xml").replace("External", "Internal"),
            link_rel("h", "https://example.invalid").replace(" TargetMode=\"External\"", ""),
            link_rel("h", "https://example.invalid").replace(" Id=", " unknown=\"private\" Id="),
            link_rel("h", "https://example.invalid") + &link_rel("h", "https://other.invalid"),
        ] {
            assert!(
                parse(&archive(&link_parts(&good, &relationship))).is_err(),
                "{relationship}"
            );
        }
        // A valid link never masks an unrelated external relationship.
        let mixed = link_rel("h", "https://example.invalid")
            + &link_rel("image", "file:///secret").replace("/hyperlink", "/image");
        assert!(parse(&archive(&link_parts(&good, &mixed))).is_err());
    }
    #[test]
    fn text_hyperlink_budgets_are_global_and_count_every_occurrence() {
        let run = r#"<a:r><a:rPr><a:hlinkClick r:id="h"/></a:rPr><a:t/></a:r>"#;
        for count in [MAX_HYPERLINKS, MAX_HYPERLINKS + 1] {
            let body = shape("").replace("<a:r><a:t></a:t></a:r>", &run.repeat(count));
            let result = parse(&archive(&link_parts(
                &body,
                &link_rel("h", "https://x.invalid"),
            )));
            assert_eq!(result.is_ok(), count == MAX_HYPERLINKS);
            if let Err(e) = result {
                assert_eq!(e.exit_code, 4);
            }
        }
        // The occurrence budget is global, including a hidden later slide.
        for extra in [0, 1] {
            let first = shape("").replace("<a:r><a:t></a:t></a:r>", &run.repeat(5000));
            let second = shape("").replace("<a:r><a:t></a:t></a:r>", &run.repeat(5000 + extra));
            let mut ps = parts(&[(&first, false), (&second, true)]);
            for number in [1, 2] {
                ps.push((
                    format!("ppt/slides/_rels/slide{number}.xml.rels"),
                    format!(
                        r#"<Relationships xmlns="{REL}">{}</Relationships>"#,
                        link_rel("h", "https://x.invalid")
                    ),
                ));
            }
            let result = parse(&archive(&ps));
            assert_eq!(result.is_ok(), extra == 0);
            if let Err(e) = result {
                assert_eq!(e.exit_code, 4);
            }
        }
        // 16 occurrences * (one ID byte + 65527 target bytes + 8 mode bytes).
        for extra in [0, 1] {
            let target = "x".repeat(65527);
            let body = shape("").replace(
                "<a:r><a:t></a:t></a:r>",
                &(run.repeat(15) + &run.replace("\"h\"", "\"j\"")),
            );
            let rels = link_rel("h", &target) + &link_rel("j", &(target + &"x".repeat(extra)));
            let result = parse(&archive(&link_parts(&body, &rels)));
            assert_eq!(result.is_ok(), extra == 0);
            if let Err(e) = result {
                assert_eq!(e.exit_code, 4);
            }
        }
    }
    #[test]
    fn real_text_hyperlink_fixture_and_hidden_unselected_guards() {
        let p = parse(include_bytes!(
            "../tests/fixtures/python-pptx-text-links.pptx"
        ))
        .unwrap();
        assert_eq!(p.slides[0].hyperlinks.len(), 3);
        assert_eq!(p.slides[1].hyperlinks.len(), 1);
        assert_eq!(p.slides[0].hyperlinks[2].paragraph_index, 2);
        assert_eq!(p.slides[1].hyperlinks[0].paragraph_index, 0);
        assert!(!p.text.contains("example.invalid"));
        let body = linked_shape("hidden link", "h");
        let mut ps = parts(&[(&shape("selected"), false), (&body, true)]);
        ps.push((
            "ppt/slides/_rels/slide1.xml.rels".into(),
            format!(
                r#"<Relationships xmlns="{REL}">{}</Relationships>"#,
                link_rel("h", "https://example.invalid")
            ),
        ));
        let full = parse(&archive(&ps)).unwrap();
        assert!(full.slides[1].hidden);
        assert_eq!(full.slides[1].hyperlinks.len(), 1);
        let selected = select(
            full,
            &Selection {
                slides: Some("1".into()),
            },
        )
        .unwrap();
        assert!(selected.slides[0].hyperlinks.is_empty());
        replace(
            &mut ps,
            "ppt/slides/slide1.xml",
            "<a:hlinkClick ",
            "<a:hlinkClick action=\"evil\" ",
        );
        assert!(parse(&archive(&ps)).is_err());
    }

    #[test]
    fn python_pptx_paragraph_spacing_fixture_keeps_stored_text() {
        let p = parse(include_bytes!(
            "../tests/fixtures/python-pptx-paragraph-spacing.pptx"
        ))
        .unwrap();
        assert_eq!(p.text, "[Slide 1]\nformatted text\n");
        assert_eq!(p.slides.len(), 1);
    }
    #[test]
    fn paragraph_spacing_is_validated_but_never_rendered() {
        let original = shape("  雪&#160;&#x2028;\ttext  ");
        let expected = parse(&archive(&parts(&[(&original, false)]))).unwrap();
        for container in ["lnSpc", "spcBef", "spcAft"] {
            for (unit, values) in [
                ("spcPts", ["0", "1500", "158400"]),
                ("spcPct", ["0", "150000", "13200000"]),
            ] {
                for value in values {
                    let spacing =
                        format!("<a:{container}> \t<a:{unit} val=\"{value}\"/>\n</a:{container}>");
                    let body = original.replace("<a:p>", &format!("<a:p><a:pPr>{spacing}</a:pPr>"));
                    let result = parse(&archive(&parts(&[(&body, false)]))).unwrap();
                    assert_eq!(result.text, expected.text);
                    // Existing list-level declarations and cached-field pPr are
                    // paragraph contexts too, not a global decoration allowance.
                    for level in ["defPPr", "lvl1pPr", "lvl9pPr"] {
                        let body = original.replace(
                            "<a:lstStyle/>",
                            &format!("<a:lstStyle><a:{level}>{spacing}</a:{level}></a:lstStyle>"),
                        );
                        assert_eq!(
                            parse(&archive(&parts(&[(&body, false)]))).unwrap().text,
                            expected.text
                        );
                    }
                    let cached = field(1, "slidenum", "cache")
                        .replace("<a:t>", &format!("<a:pPr>{spacing}</a:pPr><a:t>"));
                    let body = original.replace("</a:r>", &format!("</a:r>{cached}"));
                    assert!(parse(&archive(&parts(&[(&body, false)])))
                        .unwrap()
                        .text
                        .contains("cache"));
                }
            }
        }
    }
    #[test]
    fn paragraph_spacing_rejects_hidden_content_and_ambiguous_values() {
        let good = "<a:spcAft><a:spcPts val=\"900\"/></a:spcAft>";
        let mut bad = vec![
            "<a:spcAft/>".to_string(),
            format!("{good}{good}"),
            format!("{good}<a:lnSpc><a:spcPts val=\"1\"/></a:lnSpc>"),
            format!("<a:defRPr/>{good}"),
            good.replace("/></a:spcAft>", "/><a:spcPct val=\"100000\"/></a:spcAft>"),
            good.replace("<a:spcAft>", "<a:spcAft r:id=\"evil\">"),
            good.replace("val=", "r:id=\"evil\" val="),
            good.replace("val=", "extra=\"x\" val="),
            good.replace("val=\"900\"", ""),
            good.replace("<a:spcPts", "<p:spcPts"),
            good.replace("/>", "><a:t>hidden</a:t></a:spcPts>"),
            good.replace("<a:spcPts val=\"900\"/>", "<a:extLst/>"),
        ];
        for value in [
            "-1",
            "158401",
            "999999999999999999999999",
            "1.5",
            "x",
            "",
            "+1",
            " 1",
            "1 ",
        ] {
            bad.push(good.replace("900", value));
        }
        for value in ["13200001", "-1", "150%", "abc%"] {
            bad.push(good.replace("spcPts", "spcPct").replace("900", value));
        }
        for text in [
            "hidden",
            "\u{00a0}",
            "\u{2028}",
            "&#160;",
            "<![CDATA[hidden]]>",
        ] {
            bad.push(good.replace("<a:spcAft>", &format!("<a:spcAft>{text}")));
            bad.push(good.replace("/>", &format!(">{text}</a:spcPts>")));
        }
        for spacing in bad {
            let body = shape("last").replace("<a:p>", &format!("<a:p><a:pPr>{spacing}</a:pPr>"));
            assert!(
                parse(&archive(&parts(&[(&shape("first"), false), (&body, true)]))).is_err(),
                "{spacing}"
            );
        }
        // Legal OOXML lexical forms outside this deliberately small subset
        // remain unsupported, not mislabeled as an invalid presentation.
        for (unit, val) in [("spcPct", "150%"), ("spcPts", "+1"), ("spcPts", " 1 ")] {
            let spacing = format!("<a:pPr><a:lnSpc><a:{unit} val=\"{val}\"/></a:lnSpc></a:pPr>");
            let body = shape("text").replace("<a:p>", &format!("<a:p>{spacing}"));
            assert_eq!(
                parse(&archive(&parts(&[(&body, false)]))).unwrap_err().code,
                "unsupported_pptx"
            );
        }
        for (old, new) in [
            ("<a:r>", format!("<a:r><a:rPr>{good}</a:rPr>")),
            ("<p:spPr/>", format!("<p:spPr>{good}</p:spPr>")),
            ("<a:bodyPr/>", format!("<a:bodyPr>{good}</a:bodyPr>")),
            ("<a:p>", format!("<a:p>{good}")),
        ] {
            let body = shape("safe").replace(old, &new);
            assert!(parse(&archive(&parts(&[(&body, false)]))).is_err());
        }
    }
    #[test]
    fn paragraph_spacing_does_not_relax_text_or_paragraph_budgets() {
        let spacing = "<a:pPr><a:lnSpc><a:spcPct val=\"150000\"/></a:lnSpc></a:pPr>";
        for bytes in [65_536, 65_537] {
            let body = shape(&"x".repeat(bytes)).replace("<a:p>", &format!("<a:p>{spacing}"));
            let result = parse(&archive(&parts(&[(&body, false)])));
            if bytes == 65_536 {
                assert!(result.is_ok());
            } else {
                assert_eq!(result.unwrap_err().exit_code, 4);
            }
        }
        for count in [MAX_PARAGRAPHS, MAX_PARAGRAPHS + 1] {
            let paragraphs = format!("<a:p>{spacing}<a:r><a:t>x</a:t></a:r></a:p>").repeat(count);
            let body = shape("").replace("<a:p><a:r><a:t></a:t></a:r></a:p>", &paragraphs);
            let result = parse(&archive(&parts(&[(&body, true)])));
            if count == MAX_PARAGRAPHS {
                assert!(result.is_ok());
            } else {
                assert_eq!(result.unwrap_err().exit_code, 4);
            }
        }
    }
    #[test]
    fn structural_text_requires_xml_whitespace_without_trimming_literals() {
        for space in ["", " ", "\t\r\n", "&#x9;&#xA;&#xD;"] {
            let content = shape("Alpha").replace("<a:r>", &format!("<a:r>{space}"));
            assert!(parse(&archive(&parts(&[(&content, false)])))
                .unwrap()
                .text
                .contains("Alpha"));
        }
        for text in ["\u{00a0}", "\u{2028}", "&#160;", "<![CDATA[\u{2028}]]>"] {
            for tag in ["p:sp", "p:txBody", "a:p", "a:r"] {
                let content = shape("last").replace(&format!("<{tag}>"), &format!("<{tag}>{text}"));
                assert_eq!(
                    parse(&archive(&parts(&[
                        (&shape("first"), false),
                        (&content, true)
                    ])))
                    .unwrap_err()
                    .code,
                    "invalid_pptx"
                );
            }
        }
        for text in [" ", "\u{00a0}", "\u{2028}", "雪😀"] {
            let deck = parse(&archive(&parts(&[(&shape(text), false)]))).unwrap();
            assert_eq!(deck.text, format!("[Slide 1]\n{text}\n"));
        }
    }
    #[test]
    fn stricter_structural_text_keeps_text_budget_and_ignored_layout_scope() {
        for bytes in [65_536, 65_537] {
            let result = parse(&archive(&parts(&[(&shape(&"x".repeat(bytes)), false)])));
            if bytes == 65_536 {
                assert!(result.is_ok());
            } else {
                assert_eq!(result.unwrap_err().exit_code, 4);
            }
        }
        // XML-valid auxiliary metadata is not newly subjected to content checks.
        let mut p = parts(&[(&shape("body"), false)]);
        p.push((
            "auxiliary.xml".into(),
            "<metadata>\u{00a0}</metadata>".into(),
        ));
        assert!(parse(&archive(&p)).unwrap().text.contains("body"));
    }
    #[test]
    fn relationship_order_blank_and_hidden() {
        let p = parse(&archive(&parts(&[
            (&shape("first &amp; 中文"), false),
            ("", true),
            (&shape("third"), false),
        ])))
        .unwrap();
        assert_eq!(p.slides.len(), 3);
        assert_eq!(p.slides[0].part, "ppt/slides/slide3.xml");
        assert!(p.slides[1].hidden);
        assert!(p.slides[1].blocks.is_empty());
        assert_eq!(
            p.text,
            "[Slide 1]\nfirst & 中文\n\n[Slide 2 (hidden)]\n\n[Slide 3]\nthird\n"
        );
    }
    #[test]
    fn group_runs_breaks_and_empty_paragraphs() {
        let child = shape("one").replace(
            "</a:r></a:p>",
            "</a:r><a:br/><a:r><a:t> two </a:t></a:r></a:p><a:p/>",
        );
        let group = format!(
            r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="3" name="group"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{child}</p:grpSp>"#
        );
        let p = parse(&archive(&parts(&[(&group, false)]))).unwrap();
        assert_eq!(p.slides[0].blocks.len(), 2);
        assert!(p.text.contains("one\n two \n\n"));
    }
    fn table_shape() -> String {
        String::from(
            r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="2" name="table"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="0" y="0"/><a:ext cx="1" cy="1"/></p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w="1"/><a:gridCol w="1"/></a:tblGrid><a:tr h="1"><a:tc><a:txBody><a:bodyPr/><a:p><a:r><a:t>A</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:p><a:r><a:t>B</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame>"#,
        )
    }
    #[test]
    fn rectangular_table() {
        let p = parse(&archive(&parts(&[(&table_shape(), false)]))).unwrap();
        assert!(p.text.contains("A\tB\n"));
        assert!(
            matches!(&p.slides[0].blocks[0],Block::Table{rows} if rows.len()==1 && rows[0].len()==2)
        );
    }
    #[test]
    fn unsupported_objects_fields_and_merged_tables() {
        for body in ["<p:audio/>".into(),"<p:oleObj/>".into(),"<p:contentPart/>".into(),"<mc:AlternateContent xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\"/>".into(),shape("x").replace("<a:r>",r#"<a:fld id="{00000000-0000-0000-0000-000000000001}" type="unknown">"#).replace("</a:r>","</a:fld>"),table_shape().replace("<a:tc>","<a:tc gridSpan=\"2\">"),table_shape().replace("drawingml/2006/table","drawingml/2006/chart")] { assert_eq!(parse(&archive(&parts(&[(&shape("safe"),false),(&body,false)]))).unwrap_err().code,"unsupported_pptx"); }
    }
    #[test]
    fn duplicate_or_missing_relationships_and_slides() {
        let base = parts(&[(&shape("a"), false), (&shape("b"), false)]);
        for (file, from, to) in [
            ("ppt/presentation.xml", "r:id=\"r1\"", "r:id=\"r2\""),
            ("ppt/presentation.xml", "id=\"257\"", "id=\"256\""),
            ("ppt/presentation.xml", "r:id=\"r1\"", "r:id=\"missing\""),
            ("ppt/_rels/presentation.xml.rels", "/slide\"", "/theme\""),
            (
                "ppt/_rels/presentation.xml.rels",
                "slides/slide1.xml",
                "slides/absent.xml",
            ),
        ] {
            let mut p = base.clone();
            replace(&mut p, file, from, to);
            assert!(parse(&archive(&p)).is_err());
        }
    }
    #[test]
    fn hostile_relationship_targets() {
        for target in [
            "../../../outside.xml",
            "https://example.invalid/x",
            "slides/%73lide1.xml",
            "slides/slide1.xml#fragment",
        ] {
            let mut p = parts(&[("", false)]);
            replace(
                &mut p,
                "ppt/_rels/presentation.xml.rels",
                "slides/slide1.xml",
                target,
            );
            assert!(parse(&archive(&p)).is_err());
        }
        let mut p = parts(&[("", false)]);
        replace(
            &mut p,
            "ppt/_rels/presentation.xml.rels",
            "Target=",
            "TargetMode=\"External\" Target=",
        );
        assert_eq!(parse(&archive(&p)).unwrap_err().code, "unsupported_pptx");
    }
    #[test]
    fn limits_and_xml_attacks() {
        let slides = vec![("", false); MAX_SLIDES + 1];
        assert_eq!(parse(&archive(&parts(&slides))).unwrap_err().exit_code, 4);
        let many = shape("x").replace(
            "</a:p>",
            &format!("</a:p>{}", "<a:p/>".repeat(MAX_PARAGRAPHS)),
        );
        assert_eq!(
            parse(&archive(&parts(&[(&many, false)])))
                .unwrap_err()
                .exit_code,
            4
        );
        for payload in ["<!DOCTYPE x [<!ENTITY y 'z'>]>", "<?bad x?>"] {
            let mut p = parts(&[("", false)]);
            let (_, s) = p
                .iter_mut()
                .find(|(n, _)| n == "ppt/slides/slide1.xml")
                .unwrap();
            s.insert_str(0, payload);
            assert!(parse(&archive(&p)).is_err());
        }
    }
    #[test]
    fn error_report_has_no_partial_presentation() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(
            d.path().join("x"),
            archive(&parts(&[(&shape("safe"), false), ("<p:audio/>", false)])),
        )
        .unwrap();
        let policy = Policy::new(d.path(), MAX_INPUT_BYTES).unwrap();
        let r = extract(&policy, Path::new("x"));
        assert_eq!(r.report.status, "failed");
        assert!(r.presentation.is_none());
    }
    #[test]
    fn real_producer_and_template_prompts() {
        let p = parse(include_bytes!("../tests/fixtures/python-pptx.pptx")).unwrap();
        assert_eq!(p.slides.len(), 1);
        assert!(p.text.contains("MARKER_PPTX_731"));
        assert!(p.text.contains("English and 中文测试"));
        assert!(!p.text.contains("Click to edit"));
    }
    #[test]
    fn orphan_slide_and_namespace_spoofing() {
        let mut p = parts(&[("", false)]);
        p.push((
            "ppt/slides/orphan.xml".into(),
            slide(&shape("secret"), false),
        ));
        assert!(parse(&archive(&p)).is_err());
        let mut p = parts(&[(&shape("secret"), false)]);
        replace(&mut p, "ppt/slides/slide1.xml", A, "urn:not-drawingml");
        assert!(parse(&archive(&p)).is_err());
    }
    #[test]
    fn aggregate_relationship_limits() {
        let mut p = parts(&[("", false)]);
        let mut extra = String::new();
        for i in 0..MAX_RELATIONSHIPS {
            extra += &format!(
                r#"<Relationship Id="extra{i}" Type="{R}/slide" Target="slides/slide1.xml"/>"#
            );
        }
        replace(
            &mut p,
            "ppt/_rels/presentation.xml.rels",
            "</Relationships>",
            &format!("{extra}</Relationships>"),
        );
        assert_eq!(parse(&archive(&p)).unwrap_err().exit_code, 4);
        let mut p = parts(&[("", false)]);
        let mut extra = String::new();
        for i in 0..33 {
            extra += &format!(
                r#"<Relationship Id="{}-{i}" Type="{R}/slide" Target="slides/slide1.xml"/>"#,
                "x".repeat(32768)
            );
        }
        replace(
            &mut p,
            "ppt/_rels/presentation.xml.rels",
            "</Relationships>",
            &format!("{extra}</Relationships>"),
        );
        assert_eq!(parse(&archive(&p)).unwrap_err().exit_code, 4);
    }
    #[test]
    fn aggregate_xml_limits_across_individually_valid_parts() {
        let mut p = parts(&[("", false)]);
        for i in 0..3 {
            p.push((
                format!("metadata{i}.xml"),
                format!("<x>{}</x>", "<n/>".repeat(90_000)),
            ));
        }
        assert_eq!(parse(&archive(&p)).unwrap_err().exit_code, 4);
        let mut p = parts(&[("", false)]);
        for i in 0..6 {
            p.push((
                format!("metadata{i}.xml"),
                format!(
                    r#"<x xmlns="{}">{}</x>"#,
                    "n".repeat(4096),
                    "<n/>".repeat(1500)
                ),
            ));
        }
        assert_eq!(parse(&archive(&p)).unwrap_err().exit_code, 4);
    }
    #[test]
    fn hidden_shape_text_is_stored_not_visible_text() {
        let body =
            shape("stored even when hidden").replace("name=\"Text\"", "name=\"Text\" hidden=\"1\"");
        let p = parse(&archive(&parts(&[(&body, false)]))).unwrap();
        assert!(p.text.contains("stored even when hidden"));
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("x"), archive(&parts(&[(&body, false)]))).unwrap();
        let policy = Policy::new(d.path(), MAX_INPUT_BYTES).unwrap();
        let r = extract(&policy, Path::new("x"));
        assert!(r
            .report
            .notices
            .iter()
            .any(|w| w.message.contains("visibility") && w.message.contains("not resolved")));
    }
    #[test]
    fn crc_and_exact_output_boundary() {
        let mut bytes = archive(&parts(&[(&shape("UNIQUE_MARKER"), false)]));
        let offset = bytes
            .windows(13)
            .position(|w| w == b"UNIQUE_MARKER")
            .unwrap();
        bytes[offset] = b'X';
        assert!(parse(&bytes).is_err());
        let mut text = String::new();
        append(&mut text, &"x".repeat(MAX_OUTPUT_BYTES)).unwrap();
        assert!(append(&mut text, "x").is_err());
        assert_eq!(text.len(), MAX_OUTPUT_BYTES);
    }
    fn pic() -> String {
        r#"<p:pic><p:nvPicPr><p:cNvPr id="2" name="Picture" title="untrusted title" descr="untrusted alt"/><p:cNvPicPr><a:picLocks noChangeAspect="1"/></p:cNvPicPr><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="image1"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr/></p:pic>"#.into()
    }
    fn picture_parts(body: &str) -> Vec<(String, String)> {
        let mut p = parts(&[(body, false)]);
        replace(
            &mut p,
            "[Content_Types].xml",
            "</Types>",
            r#"<Default Extension="png" ContentType="image/png"/></Types>"#,
        );
        p.push(("ppt/slides/_rels/slide1.xml.rels".into(),format!(r#"<Relationships xmlns="{REL}"><Relationship Id="image1" Type="{R}/image" Target="../media/image.png"/></Relationships>"#)));
        // Deliberately not a PNG. This route never verifies or decodes image payloads.
        p.push((
            "ppt/media/image.png".into(),
            "not a decoded or verified image".into(),
        ));
        p
    }
    #[test]
    fn picture_references_are_declared_metadata_not_verified_pixels() {
        let p = parse(&archive(&picture_parts(&pic()))).unwrap();
        let Block::Picture { reference } = &p.slides[0].blocks[0] else {
            panic!()
        };
        assert_eq!(reference.part, "ppt/media/image.png");
        assert_eq!(reference.declared_content_type, "image/png");
        assert_eq!(reference.description.as_deref(), Some("untrusted alt"));
        assert!(
            !reference.image_payload_verified
                && !reference.image_decoded
                && !reference.ocr_performed
        );
        assert_eq!(
            p.text,
            "[Slide 1]\n[Picture 1: image content not extracted]\n"
        );
        assert!(!p.text.contains("untrusted"));
        let mut parts = picture_parts(&pic());
        replace(
            &mut parts,
            "[Content_Types].xml",
            "</Types>",
            r#"<Override PartName="/ppt/media/image.png" ContentType="image/jpeg"/></Types>"#,
        );
        let p = parse(&archive(&parts)).unwrap();
        assert!(
            matches!(&p.slides[0].blocks[0],Block::Picture{reference} if reference.declared_content_type=="image/jpeg" && !reference.image_payload_verified)
        );
    }
    #[test]
    fn actual_png_fixture_retains_text_and_reference() {
        let p = parse(include_bytes!("../tests/fixtures/picture-reference.pptx")).unwrap();
        assert!(p.text.contains("MARKER_PPTX_731"));
        assert!(p.text.contains("[Picture 1: image content not extracted]"));
        assert!(
            matches!(p.slides[0].blocks.last(),Some(Block::Picture{reference}) if reference.description.as_deref()==Some("Red and blue test pixels") && reference.declared_content_type=="image/png")
        );
        assert!(!p.text.contains("Red and blue"));
    }
    #[test]
    fn picture_links_actions_media_and_effects_fail_closed() {
        for body in [
            pic().replace("<p:pic>", "<p:pic r:link=\"image1\">"),
            pic().replace("<p:cNvPicPr>", "<p:cNvPicPr r:link=\"image1\">"),
            pic().replace("r:embed=", "r:link="),
            pic().replace("r:embed=\"image1\"", "r:embed=\"image1\" r:link=\"image1\""),
            pic().replace(
                "<p:nvPr/>",
                "<p:nvPr><a:videoFile r:link=\"image1\"/></p:nvPr>",
            ),
            pic().replace("<p:nvPr/>", "<p:nvPr><p:oleObj/></p:nvPr>"),
            pic().replace(
                "descr=\"untrusted alt\"/>",
                "descr=\"untrusted alt\"><a:hlinkClick r:id=\"image1\"/></p:cNvPr>",
            ),
            pic().replace(
                "<a:blip r:embed=\"image1\"/>",
                "<a:blip r:embed=\"image1\"><a:extLst/></a:blip>",
            ),
            pic().replace("<a:stretch>", "<a:tile/><a:stretch>"),
        ] {
            assert!(parse(&archive(&picture_parts(&body))).is_err());
        }
    }
    #[test]
    fn image_relationship_and_type_attacks() {
        let base = picture_parts(&pic());
        for (file, from, to) in [
            ("ppt/slides/_rels/slide1.xml.rels", "/image\"", "/slide\""),
            (
                "ppt/slides/_rels/slide1.xml.rels",
                "Target=",
                "TargetMode=\"External\" Target=",
            ),
            (
                "ppt/slides/_rels/slide1.xml.rels",
                "../media/image.png",
                "../../../outside.png",
            ),
            (
                "ppt/slides/_rels/slide1.xml.rels",
                "../media/image.png",
                "../media/missing.png",
            ),
            (
                "ppt/slides/slide1.xml",
                "r:embed=\"image1\"",
                "r:embed=\"missing\"",
            ),
            ("[Content_Types].xml", "image/png", "image/svg+xml"),
            (
                "[Content_Types].xml",
                "image/png",
                "application/octet-stream",
            ),
            (
                "[Content_Types].xml",
                "Extension=\"png\"",
                "Extension=\"jpg\"",
            ),
            (
                "[Content_Types].xml",
                "</Types>",
                "<Default Extension=\"PNG\" ContentType=\"image/jpeg\"/></Types>",
            ),
        ] {
            let mut p = base.clone();
            replace(&mut p, file, from, to);
            assert!(parse(&archive(&p)).is_err(), "{file} {from} {to}");
        }
        let mut p = picture_parts("");
        assert!(parse(&archive(&p)).is_err());
        replace(
            &mut p,
            "ppt/slides/_rels/slide1.xml.rels",
            "</Relationships>",
            &format!(
                r#"<Relationship Id="image1" Type="{R}/image" Target="../media/image.png"/></Relationships>"#
            ),
        );
        assert!(parse(&archive(&p)).is_err());
    }
    #[test]
    fn repeated_image_refs_and_metadata_budget() {
        let body = pic().repeat(3);
        let p = parse(&archive(&picture_parts(&body))).unwrap();
        assert_eq!(p.slides[0].blocks.len(), 3);
        assert!(p.text.contains("[Picture 3:"));
        let long = pic().replace("untrusted alt", &"x".repeat(60_000));
        assert_eq!(
            parse(&archive(&picture_parts(&long.repeat(18))))
                .unwrap_err()
                .exit_code,
            4
        );
        let controls = pic().replace("untrusted alt", "line1&#xA;[Slide 999]&#x9;line2");
        let p = parse(&archive(&picture_parts(&controls))).unwrap();
        assert!(!p.text.contains("Slide 999"));
        assert!(
            matches!(&p.slides[0].blocks[0],Block::Picture{reference} if reference.description.as_deref()==Some("line1\n[Slide 999]\tline2"))
        );
    }
    fn selection(spec: &str) -> Selection {
        Selection {
            slides: Some(spec.into()),
        }
    }
    #[test]
    fn selection_preserves_source_order_blank_hidden_and_indices() {
        let p = parse(&archive(&parts(&[
            (&shape("one"), false),
            ("", true),
            (&shape("three"), false),
            (&shape("four"), false),
        ])))
        .unwrap();
        let p = select(p, &selection("4,2-3")).unwrap();
        assert_eq!(
            p.slides.iter().map(|s| s.index).collect::<Vec<_>>(),
            vec![2, 3, 4]
        );
        assert_eq!(p.slides[0].id, 257);
        assert!(p.slides[0].hidden);
        assert!(p.slides[0].blocks.is_empty());
        assert_eq!(
            p.text,
            "[Slide 2 (hidden)]\n\n[Slide 3]\nthree\n\n[Slide 4]\nfour\n"
        );
        let summary = p.selection.unwrap();
        assert_eq!(summary.source_slide_count, 4);
        assert_eq!(summary.returned_slide_count, 3);
        assert_eq!(summary.selected_indices, vec![2, 3, 4]);
        assert_eq!(summary.requested, "4,2-3");
        assert_eq!(summary.parsing_scope, "full_presentation");
    }
    #[test]
    fn selector_syntax_bounds_and_no_giant_range_expansion() {
        for spec in [
            "",
            "0",
            "01",
            "+1",
            "-1",
            "1-0",
            "3-1",
            "1,1",
            "1-3,3-4",
            "1,,2",
            ",1",
            "1,",
            "1--2",
            "1-2-3",
            " 1",
            "1 ",
            "1, 2",
            "1\n",
            "１",
            "257",
            "1-257",
            "9999999999999999999999999999999999",
        ] {
            assert_eq!(
                selected_indices(spec, 256).unwrap_err().code,
                "invalid_slide_selection",
                "{spec:?}"
            );
        }
        assert!(selected_indices("3", 2).is_err());
        assert!(selected_indices("1", 0).is_err());
        assert_eq!(selected_indices("256,1-255", 256).unwrap().len(), 256);
        assert_eq!(
            selected_indices("1-1", 1)
                .unwrap()
                .into_iter()
                .collect::<Vec<_>>(),
            vec![1]
        );
        assert_eq!(
            selected_indices(&"1".repeat(MAX_SELECTION_BYTES + 1), 256)
                .unwrap_err()
                .exit_code,
            4
        );
        let spec = format!(
            "{},1",
            (1..=256)
                .map(|n| n.to_string())
                .collect::<Vec<_>>()
                .join(",")
        );
        assert_eq!(selected_indices(&spec, 256).unwrap_err().exit_code, 4);
        let repeated = vec!["1"; MAX_SELECTION_TERMS + 1].join(",");
        assert_eq!(selected_indices(&repeated, 256).unwrap_err().exit_code, 4);
        assert_eq!(
            selected_indices(&vec!["1"; MAX_SELECTION_TERMS].join(","), 256)
                .unwrap_err()
                .exit_code,
            2
        );
    }
    #[test]
    fn default_selection_keeps_output_unchanged_and_all_selection_keeps_text() {
        let bytes = archive(&parts(&[(&shape("one"), false), ("", true)]));
        let original = parse(&bytes).unwrap();
        let default = select(parse(&bytes).unwrap(), &Selection::default()).unwrap();
        assert_eq!(default.text, original.text);
        assert!(default.selection.is_none());
        let all = select(parse(&bytes).unwrap(), &selection("2,1")).unwrap();
        assert_eq!(all.text, original.text);
        assert_eq!(all.slides.len(), original.slides.len());
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("x"), bytes).unwrap();
        let policy = Policy::new(d.path(), MAX_INPUT_BYTES).unwrap();
        assert!(extract(&policy, Path::new("x"))
            .presentation
            .unwrap()
            .selection
            .is_none());
    }
    #[test]
    fn selection_cannot_bypass_unsupported_unselected_content_or_shape_budget() {
        let d = tempfile::tempdir().unwrap();
        let policy = Policy::new(d.path(), MAX_INPUT_BYTES).unwrap();
        std::fs::write(
            d.path().join("x"),
            archive(&parts(&[
                (&shape("selected safe"), false),
                ("<p:audio/>", false),
            ])),
        )
        .unwrap();
        let report = extract_with_selection(&policy, Path::new("x"), &selection("1"));
        assert_eq!(report.report.exit_code, 3);
        assert!(report.presentation.is_none());
        let template_shape = shape("");
        let empty_shape = format!(
            "{}</p:sp>",
            template_shape.split_once("<p:txBody>").unwrap().0
        );
        let many = empty_shape.repeat(MAX_SHAPES);
        std::fs::write(
            d.path().join("x"),
            archive(&parts(&[(&shape("selected safe"), false), (&many, false)])),
        )
        .unwrap();
        let report = extract_with_selection(&policy, Path::new("x"), &selection("1"));
        assert_eq!(report.report.exit_code, 4);
        assert!(report.presentation.is_none());
    }
    #[test]
    fn selection_does_not_renumber_global_picture_references() {
        let mut p = parts(&[(&pic(), false), (&pic(), false), (&pic(), false)]);
        replace(
            &mut p,
            "[Content_Types].xml",
            "</Types>",
            r#"<Default Extension="png" ContentType="image/png"/></Types>"#,
        );
        p.push(("ppt/media/image.png".into(), "unverified bytes".into()));
        for i in 1..=3 {
            p.push((format!("ppt/slides/_rels/slide{i}.xml.rels"),format!(r#"<Relationships xmlns="{REL}"><Relationship Id="image1" Type="{R}/image" Target="../media/image.png"/></Relationships>"#)));
        }
        let p = select(parse(&archive(&p)).unwrap(), &selection("3")).unwrap();
        assert_eq!(p.slides.len(), 1);
        assert_eq!(p.slides[0].index, 3);
        assert!(matches!(&p.slides[0].blocks[0],Block::Picture{reference} if reference.index==3));
        assert_eq!(
            p.text,
            "[Slide 3]\n[Picture 3: image content not extracted]\n"
        );
    }
    #[test]
    fn invalid_selection_returns_no_presentation_and_valid_selection_warns() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(
            d.path().join("x"),
            archive(&parts(&[(&shape("one"), false), (&shape("two"), false)])),
        )
        .unwrap();
        let policy = Policy::new(d.path(), MAX_INPUT_BYTES).unwrap();
        let r = extract_with_selection(&policy, Path::new("x"), &selection("3"));
        assert_eq!(r.report.exit_code, 2);
        assert!(r.presentation.is_none());
        let r = extract_with_selection(&policy, Path::new("x"), &selection("2"));
        assert_eq!(r.report.exit_code, 0);
        assert!(r
            .report
            .warnings
            .iter()
            .any(|w| w.code == "pptx_slide_selection"));
        assert_eq!(r.presentation.unwrap().slides[0].index, 2);
    }
    fn field(id: usize, kind: &str, value: &str) -> String {
        format!(
            r#"<a:fld id="{{00000000-0000-0000-0000-{id:012x}}}" type="{kind}"><a:t>{value}</a:t></a:fld>"#
        )
    }
    #[test]
    fn cached_fields_keep_stored_text_and_slide_local_byte_spans() {
        let shaped =
            shape("雪😀").replace("</a:r>", &format!("</a:r>{}", field(1, "slidenum", "999")));
        let table = table_shape()
            .replacen("<a:r><a:t>", "<a:r><a:t>é", 1)
            .replacen(
                "</a:r>",
                &format!("</a:r>{}", field(2, "datetime13", "stale")),
                1,
            );
        let second = shape("x").replace("</a:r>", &format!("</a:r>{}", field(3, "datetime1", "")));
        let p = parse(&archive(&parts(&[
            (&(shaped + &table), false),
            (&second, true),
        ])))
        .unwrap();
        let f = &p.slides[0].cached_fields;
        assert_eq!(f.len(), 2);
        assert_eq!(
            (f[0].paragraph_index, f[0].start_byte, f[0].end_byte),
            (0, 7, 10)
        );
        assert_eq!(f[1].paragraph_index, 1);
        assert!(p.text.contains("雪😀999"));
        assert!(p.text.contains("stale"));
        assert_eq!(
            (
                p.slides[1].cached_fields[0].paragraph_index,
                p.slides[1].cached_fields[0].start_byte,
                p.slides[1].cached_fields[0].end_byte
            ),
            (0, 1, 1)
        );
        let selected = select(p, &selection("2")).unwrap();
        assert_eq!(selected.slides.len(), 1);
        assert_eq!(
            selected.slides[0].cached_fields[0].id,
            "{00000000-0000-0000-0000-000000000003}"
        );
    }
    #[test]
    fn cached_field_validation_and_source_wide_budget() {
        let good = field(1, "slidenum", "7");
        for bad in [
            good.replace("slidenum", "custom"),
            good.replace(" type=\"slidenum\"", ""),
            good.replace(" id=", " a:id="),
            good.replace(" type=", " type=\"slidenum\" type="),
            good.replace("<a:t>", "<a:rPr/><a:rPr/><a:t>"),
            good.replace("<a:t>", "<a:rPr><a:hlinkClick r:id=\"evil\"/></a:rPr><a:t>"),
            good.replace("<a:t>", "<a:t xml:space=\"bad\">"),
            good.replace("000000000001", "bad"),
            good.replace("<a:t>7</a:t>", ""),
            good.replace("<a:t>7</a:t>", "<a:t>7</a:t><a:t>8</a:t>"),
            good.replace("<a:t>", "<a:t url=\"evil\">"),
            good.replace("<a:t>7</a:t>", "<a:t><a:r/></a:t>"),
            good.replace(" type=", " extra=\"x\" type="),
            format!("{good}{good}"),
            format!("{good}<a:lnSpc><a:spcPts val=\"1\"/></a:lnSpc>"),
            format!("<a:defRPr/>{good}"),
            good.replace("<a:t>7</a:t>", "<a:r><a:t>x</a:t></a:r>"),
        ] {
            let shape = shape("safe").replace("</a:r>", &format!("</a:r>{bad}"));
            assert!(
                parse(&archive(&parts(&[(&shape, false)]))).is_err(),
                "{bad}"
            );
        }
        let first = shape("").replace("</a:r>", &format!("</a:r>{}", field(10, "slidenum", "")));
        let second = first.replace("00000000000a", "00000000000A");
        assert!(parse(&archive(&parts(&[(&first, false), (&second, false)]))).is_err());
        let fields = (0..MAX_CACHED_FIELDS)
            .map(|i| field(i, "slidenum", ""))
            .collect::<String>();
        let shaped = shape("").replace("</a:r>", &format!("</a:r>{fields}"));
        let p = parse(&archive(&parts(&[(&shaped, false)]))).unwrap();
        assert_eq!(p.slides[0].cached_fields.len(), MAX_CACHED_FIELDS);
        let extra = shape("").replace(
            "</a:r>",
            &format!("</a:r>{}", field(MAX_CACHED_FIELDS, "slidenum", "")),
        );
        assert_eq!(
            parse(&archive(&parts(&[(&shaped, false), (&extra, false)])))
                .unwrap_err()
                .exit_code,
            4
        );
        for n in 1..=13 {
            let s = shape("").replace(
                "</a:r>",
                &format!("</a:r>{}", field(n, &format!("datetime{n}"), "cache")),
            );
            assert!(parse(&archive(&parts(&[(&s, false)]))).is_ok());
        }
    }
}
