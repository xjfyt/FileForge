//! Bounded Transitional PPTX slide-local stored text, never presentation rendering.
use crate::{xlsx, Diagnostic, Error, Format, Policy, Report};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::Path,
    time::Instant,
};
use xlsx::Node;
pub const MAX_INPUT_BYTES: u64 = xlsx::MAX_INPUT_BYTES;
pub const MAX_JSON_BYTES: usize = xlsx::MAX_JSON_BYTES;
pub const MAX_SLIDES: usize = 256;
pub const MAX_SHAPES: usize = 10_000;
pub const MAX_PARAGRAPHS: usize = 10_000;
pub const MAX_TABLE_CELLS: usize = 10_000;
pub const MAX_RELATIONSHIPS: usize = 4096;
pub const MAX_RELATIONSHIP_BYTES: usize = 1024 * 1024;
pub const MAX_OUTPUT_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_XML_NODES: usize = 250_000;
pub const MAX_XML_RETAINED_BYTES: usize = 32 * 1024 * 1024;
const P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const MAIN_TYPE: &str =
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
}
#[derive(Debug, Serialize)]
pub struct Slide {
    pub index: usize,
    pub id: u32,
    pub part: String,
    pub hidden: bool,
    pub blocks: Vec<Block>,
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
}
fn invalid() -> Error {
    Error {
        code: "invalid_pptx",
        message: "Malformed or ambiguous PPTX structure".into(),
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
fn mapped(e: Error) -> Error {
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
    xlsx::structural(n).map_err(mapped)
}
fn only(n: &Node, ns: &str, names: &[&str]) -> Result<(), Error> {
    structural(n)?;
    if n.children
        .iter()
        .any(|c| c.namespace != ns || !names.contains(&c.name.as_str()))
    {
        return Err(unsupported(
            "Unsupported PPTX slide-local content; no partial presentation returned",
        ));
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
    unique(n, ns, name)?.ok_or_else(invalid)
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
fn append(out: &mut String, s: &str) -> Result<(), Error> {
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
        return Err(unsupported(
            "Unsupported PPTX formatting, extension or object declaration",
        ));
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
fn paragraph(n: &Node, b: &mut Budget) -> Result<String, Error> {
    charge(&mut b.paragraphs, 1, MAX_PARAGRAPHS)?;
    only(n, A, &["pPr", "r", "br", "endParaRPr"])?;
    unique(n, A, "pPr")?;
    unique(n, A, "endParaRPr")?;
    let mut text = String::new();
    for c in &n.children {
        match c.name.as_str() {
            "pPr" => props(c)?,
            "endParaRPr" => decoration(c)?,
            "r" => {
                only(c, A, &["rPr", "t"])?;
                if let Some(p) = unique(c, A, "rPr")? {
                    decoration(p)?;
                }
                let t = scalar(required(c, A, "t")?)?;
                charge(&mut b.text, t.len(), MAX_OUTPUT_BYTES)?;
                append(&mut text, t)?;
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
fn text_body(n: &Node, b: &mut Budget) -> Result<Vec<String>, Error> {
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
            props(p)?;
        }
    }
    let mut result = Vec::new();
    for p in &n.children {
        if p.is(A, "p") {
            result.push(paragraph(p, b)?);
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
fn table(n: &Node, b: &mut Budget) -> Result<Block, Error> {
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
            cells.push(text_body(required(c, A, "txBody")?, b)?);
        }
        rows.push(cells);
    }
    if rows.is_empty() {
        return Err(invalid());
    }
    Ok(Block::Table { rows })
}
fn shapes(n: &Node, b: &mut Budget, blocks: &mut Vec<Block>) -> Result<(), Error> {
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
                shapes(s, b, blocks)?;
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
                    for text in text_body(t, b)? {
                        blocks.push(Block::Paragraph { text });
                    }
                }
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
                    return Err(unsupported("Only simple table graphics are supported; charts and diagrams are unsupported"));
                }
                only(d, A, &["tbl"])?;
                blocks.push(table(required(d, A, "tbl")?, b)?);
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
}
fn relationships(
    n: &Node,
    base: &str,
    parts: &BTreeMap<String, Vec<u8>>,
    b: &mut Budget,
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
        if r.attr("TargetMode").is_some_and(|s| s != "Internal") {
            return Err(unsupported(
                "External PPTX relationships are unsupported and never fetched",
            ));
        }
        let id = r.required("Id").map_err(mapped)?;
        let kind = r.required("Type").map_err(mapped)?;
        if id.is_empty() || kind.is_empty() {
            return Err(invalid());
        }
        let target = xlsx::resolve(base, r.required("Target").map_err(mapped)?).map_err(mapped)?;
        if !parts.contains_key(&target) {
            return Err(invalid());
        }
        charge(&mut b.relations, 1, MAX_RELATIONSHIPS)?;
        charge(
            &mut b.relation_bytes,
            id.len() + kind.len() + target.len(),
            MAX_RELATIONSHIP_BYTES,
        )?;
        if result
            .insert(
                id.into(),
                Relation {
                    kind: kind.into(),
                    target,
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
    let r = rels.get(id).ok_or_else(invalid)?;
    if r.kind != format!("{R}/{kind}") {
        return Err(invalid());
    }
    Ok(&r.target)
}
fn xml_part<'a>(xml: &'a BTreeMap<String, Node>, name: &str) -> Result<&'a Node, Error> {
    xml.get(name).ok_or_else(invalid)
}
fn parse(bytes: &[u8]) -> Result<Presentation, Error> {
    if bytes.len() as u64 > MAX_INPUT_BYTES {
        return Err(budget());
    }
    let parts = xlsx::decode_parts(bytes).map_err(mapped)?;
    let mut b = Budget::default();
    let mut xml = BTreeMap::new();
    for (name, data) in &parts {
        if name.to_ascii_lowercase().ends_with("vbaproject.bin") {
            return Err(unsupported("Macro-enabled PPTX packages are unsupported"));
        }
        if name.ends_with(".xml") || name.ends_with(".rels") {
            let n = xlsx::xml(data).map_err(mapped)?;
            xml_charge(&n, &mut b)?;
            xml.insert(name.clone(), n);
        }
    }
    let types = xlsx::content_types(xml_part(&xml, "[Content_Types].xml")?).map_err(mapped)?;
    let mut graph: BTreeMap<String, BTreeMap<String, Relation>> = BTreeMap::new();
    for (name, n) in &xml {
        if name.ends_with(".rels") {
            let (source, base) = if name == "_rels/.rels" {
                (String::new(), String::new())
            } else {
                let (base, file) = name.rsplit_once("/_rels/").ok_or_else(invalid)?;
                let source = format!("{base}/{}", file.strip_suffix(".rels").ok_or_else(invalid)?);
                if !parts.contains_key(&source) {
                    return Err(invalid());
                }
                (source, base.into())
            };
            graph.insert(source, relationships(n, &base, &parts, &mut b)?);
        }
    }
    let roots = graph.get("").ok_or_else(invalid)?;
    let mut mains = roots
        .values()
        .filter(|r| r.kind == format!("{R}/officeDocument"));
    let main = &mains.next().ok_or_else(invalid)?.target;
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
    only(
        root,
        P,
        &[
            "sldMasterIdLst",
            "sldIdLst",
            "sldSz",
            "notesSz",
            "defaultTextStyle",
        ],
    )?;
    let rels = graph.get(main).ok_or_else(invalid)?;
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
            let target = related(rels, attr(m, R, "id").ok_or_else(invalid)?, "slideMaster")?;
            if !master_ids.insert(id)
                || !master_targets.insert(target)
                || types.get(target).map(String::as_str) != Some(MASTER_TYPE)
            {
                return Err(invalid());
            }
        }
    }
    let list = required(root, P, "sldIdLst")?;
    only(list, P, &["sldId"])?;
    if list.children.len() > MAX_SLIDES {
        return Err(budget());
    }
    let mut ids = BTreeSet::new();
    let mut targets = BTreeSet::new();
    let mut slides = Vec::new();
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
        let target = related(rels, attr(entry, R, "id").ok_or_else(invalid)?, "slide")?;
        if !targets.insert(target.to_owned())
            || types.get(target).map(String::as_str) != Some(SLIDE_TYPE)
        {
            return Err(invalid());
        }
        let slide = xml_part(&xml, target)?;
        if !slide.is(P, "sld") {
            return Err(invalid());
        }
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
        shapes(required(common, P, "spTree")?, &mut b, &mut blocks)?;
        slides.push(Slide {
            index: slides.len() + 1,
            id,
            part: target.into(),
            hidden: !boolean(slide, "show", true)?,
            blocks,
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
                })
            } else if targets.contains(source) {
                suffix == Some("slideLayout")
            } else {
                match types.get(source).map(String::as_str) {
                    Some(LAYOUT_TYPE) => {
                        suffix.is_some_and(|s| ["slideMaster", "image"].contains(&s))
                    }
                    Some(MASTER_TYPE) => {
                        suffix.is_some_and(|s| ["slideLayout", "theme", "image"].contains(&s))
                    }
                    Some(THEME_TYPE) => suffix == Some("image"),
                    _ => false,
                }
            };
            if !allowed {
                return Err(unsupported("Unsupported PPTX relationship, notes, comments, hyperlink or embedded content; no partial presentation returned"));
            }
            let expected = match suffix {
                Some("slide") => Some((SLIDE_TYPE, P, "sld")),
                Some("slideLayout") => Some((LAYOUT_TYPE, P, "sldLayout")),
                Some("slideMaster") => Some((MASTER_TYPE, P, "sldMaster")),
                Some("theme") => Some((THEME_TYPE, A, "theme")),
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
            if (targets.contains(source)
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
        if n.is(P, "sld") && !targets.contains(part) {
            return Err(unsupported("Unreferenced slide parts are unsupported"));
        }
    }
    // Reject orphan slides rather than silently omitting a second presentation.
    for (part, kind) in &types {
        if kind == SLIDE_TYPE && !targets.contains(part) {
            return Err(unsupported("Unreferenced slide parts are unsupported"));
        }
    }
    let mut text = String::new();
    for s in &slides {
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
        for block in &s.blocks {
            match block {
                Block::Paragraph { text: t } => {
                    append(&mut text, t)?;
                    append(&mut text, "\n")?;
                }
                Block::Table { rows } => {
                    for row in rows {
                        for (i, cell) in row.iter().enumerate() {
                            if i > 0 {
                                append(&mut text, "\t")?;
                            }
                            for (j, p) in cell.iter().enumerate() {
                                if j > 0 {
                                    append(&mut text, "\n")?;
                                }
                                append(&mut text, p)?;
                            }
                        }
                        append(&mut text, "\n")?;
                    }
                }
            }
        }
    }
    Ok(Presentation {
        format: "pptx",
        slides,
        text,
    })
}
/// All-or-error stored-slide extraction. Never writes or fetches external data.
pub fn extract(policy: &Policy, path: &Path) -> ExtractionReport {
    let start = Instant::now();
    let mut report = Report::new(path);
    report.engine = "fileforge-pptx-subset";
    let result = (|| {
        let file = policy.open(path)?;
        let size = file.metadata().map_err(Error::io)?.len();
        report.input.size_bytes = Some(size);
        let limit = policy.max_bytes.min(MAX_INPUT_BYTES);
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
        parse(&bytes)
    })();
    let presentation = match result {
        Ok(p) => {
            report.input.detected_format = Some(Format::OoxmlPresentation);
            report.input.evidence = Some("bounded_transitional_pptx_subset_parse");
            report.fidelity = "slide_local_stored_text_only";
            report.warnings.push(Diagnostic{code:"pptx_subset".into(),message:"Slide-local stored text only, in presentation relationship order and shape XML order, including blank and hidden slides. Not complete presentation content or visible/rendered text. Layout/master/theme text, placeholder inheritance, visibility, styling, generated bullets/numbering, visual reading order and rendering are not resolved; template prompts are not copied. Layout/master metadata is XML-parsed but not semantically interpreted; printer settings are ignored. Supported slide-local paragraphs and simple rectangular tables are preserved; formatting, shape names/alternative descriptions and non-text geometry are not reproduced. Unsupported slide-local content and relationships fail the entire extraction. Notes, comments, fields, images/OCR, charts, diagrams, media, embedded objects and external links are unsupported. Table text uses tabs between cells; structured blocks retain cell boundaries. Package/schema validity and source authenticity are not established.".into()});
            Some(p)
        }
        Err(e) => {
            report.status = "failed";
            report.exit_code = e.exit_code;
            report.diagnostics.push(Diagnostic {
                code: e.code.into(),
                message: e.message,
            });
            None
        }
    };
    report.duration_ms = start.elapsed().as_millis();
    ExtractionReport {
        report,
        presentation,
    }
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
        for body in ["<p:pic/>".into(),"<p:oleObj/>".into(),"<p:contentPart/>".into(),"<mc:AlternateContent xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\"/>".into(),shape("x").replace("<a:r>","<a:fld>").replace("</a:r>","</a:fld>"),table_shape().replace("<a:tc>","<a:tc gridSpan=\"2\">"),table_shape().replace("drawingml/2006/table","drawingml/2006/chart")] { assert_eq!(parse(&archive(&parts(&[(&shape("safe"),false),(&body,false)]))).unwrap_err().code,"unsupported_pptx"); }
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
            archive(&parts(&[(&shape("safe"), false), ("<p:pic/>", false)])),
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
            .warnings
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
}
