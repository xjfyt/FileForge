//! Narrow, bounded Transitional XLSX extraction. No calculation or rendering.
use crate::ooxml_compat::{
    self, OmissionLog, OoxmlCompatibility, OoxmlOptions, LOSS_COMPATIBILITY_POLICY,
    LOSS_EXTERNAL_TARGET, LOSS_OMITTED_MARKUP, MAX_COMPAT_DECODED_BYTES, MAX_COMPAT_PART_BYTES,
};
use crate::{Diagnostic, Error, Format, Policy, Report};
use quick_xml::{events::Event, name::ResolveResult, reader::NsReader};
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashSet},
    io::{Cursor, Read},
    path::Path,
    time::Instant,
};

mod named_range;
pub use named_range::NamedRangeSummary;
pub mod print;

pub const MAX_INPUT_BYTES: u64 = 4 * 1024 * 1024;
pub const MAX_JSON_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_PART_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_DECODED_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_SHEETS: usize = 32;
pub const MAX_DEFINED_NAMES: usize = 512;
pub const MAX_DEFINED_NAME_BYTES: usize = 1024;
pub const MAX_DEFINED_NAME_EXPRESSION_BYTES: usize = 16 * 1024;
pub const MAX_DEFINED_NAMES_TEXT_BYTES: usize = 64 * 1024;
pub const MAX_CELLS: usize = 100_000;
pub const MAX_NAMED_RANGE_PAGE_CELLS: usize = 2_000;
pub const MAX_NAMED_RANGE_PAGES: usize = 8;
pub const MAX_NAMED_RANGE_BATCH_CELLS: usize = 8_000;
pub const MAX_TEXT_BYTES: usize = 64 * 1024;
pub const MAX_SHARED_FORMULA_GROUPS: usize = 1024;
pub const MAX_ARRAY_FORMULAS: usize = 128;
pub const MAX_MERGED_RANGES: usize = 1024;
pub const MAX_CELL_FORMATS: usize = 4096;
pub const MAX_CUSTOM_NUMBER_FORMATS: usize = 1024;
const MAX_RETAINED_TEXT: usize = 8 * 1024 * 1024;
/// Data attributes per element. Namespace declarations are charged separately:
/// Word/WPS producers routinely put 40+ `xmlns:*` declarations on the document
/// root, and counting those as data attributes rejected ordinary documents as
/// "budget exceeded" even though the declarations are discarded by the parser.
const MAX_XML_ATTRIBUTES: usize = 32;
const MAX_XML_NS_DECLARATIONS: usize = 128;
const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const OFFICE_REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const TYPES: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
pub(crate) const BOOK_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml";
const SHEET_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml";

#[derive(Debug, Serialize)]
pub struct Workbook {
    pub format: &'static str,
    pub calculation_performed: bool,
    pub cached_values_freshness: &'static str,
    pub date_system: &'static str,
    pub sheets: Vec<Sheet>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number_format_metadata: Option<NumberFormatMetadata>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection: Option<SelectionSummary>,
}
#[derive(Debug, Serialize)]
pub struct Sheet {
    pub name: String,
    pub visibility: String,
    pub part: String,
    pub cells: Vec<Cell>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub array_formulas: Vec<ArrayFormula>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub merged_ranges: Vec<CellRange>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub formula_anchors: Vec<FormulaAnchorContext>,
}
#[derive(Debug, Serialize)]
pub struct Cell {
    /// One-based worksheet coordinates; omitted cells are not materialized.
    pub row: u32,
    pub column: u32,
    pub style_index: Option<u32>,
    pub formula: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub formula_metadata: Option<FormulaMetadata>,
    /// None means no stored value, including a missing formula cache.
    pub value: Option<Value>,
}
/// Selection filters the returned sparse cells, never the parsing/security work.
#[derive(Clone, Debug, Default)]
pub struct Selection {
    pub sheet: Option<SheetSelector>,
    pub range: Option<String>,
}
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "by", content = "value", rename_all = "snake_case")]
pub enum SheetSelector {
    Name(String),
    Index(usize),
}
#[derive(Debug, Serialize)]
pub struct SelectionSummary {
    pub requested_sheet: Option<SheetSelector>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub defined_name: Option<NamedRangeSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cell_page: Option<CellPageSummary>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cell_pages: Vec<CellPageSummary>,
    pub range: Option<CellRange>,
    pub source_sheet_count: usize,
    pub source_cell_count: usize,
    pub returned_sheet_count: usize,
    pub returned_cell_count: usize,
    pub formula_anchor_count: usize,
    pub parsing_scope: &'static str,
    pub metadata_scope: &'static str,
}
/// Bounds for returning a slice of the validated sparse cells in a named range.
#[derive(Clone, Copy, Debug)]
pub struct NamedRangeCellPage {
    pub offset: usize,
    pub max_cells: usize,
}

#[derive(Clone, Copy)]
struct NamedRangePagination {
    first: NamedRangeCellPage,
    pages: Option<usize>,
}

impl NamedRangePagination {
    fn validate(self) -> Result<(), Error> {
        self.first.validate()?;
        if let Some(pages) = self.pages {
            if !(2..=MAX_NAMED_RANGE_PAGES).contains(&pages)
                || self.first.max_cells * pages > MAX_NAMED_RANGE_BATCH_CELLS
            {
                return Err(selection_error(
                    "Named range requests 2 to 8 pages and at most 8000 cells in total",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Serialize)]
pub struct CellPageSummary {
    pub offset: usize,
    pub max_cells: usize,
    pub total_cells: usize,
    pub returned_cells: usize,
    pub next_offset: Option<usize>,
    pub complete: bool,
}

impl NamedRangeCellPage {
    fn validate(self) -> Result<(), Error> {
        if self.offset > MAX_CELLS || !(1..=MAX_NAMED_RANGE_PAGE_CELLS).contains(&self.max_cells) {
            return Err(selection_error(
                "Named range cell page offset or limit exceeds its bounds",
            ));
        }
        Ok(())
    }

    fn summary(self, total_cells: usize) -> Result<CellPageSummary, Error> {
        if self.offset > total_cells {
            return Err(selection_error(
                "Named range cell offset exceeds the selected sparse cell count",
            ));
        }
        let returned_cells = self.max_cells.min(total_cells - self.offset);
        let end = self.offset + returned_cells;
        Ok(CellPageSummary {
            offset: self.offset,
            max_cells: self.max_cells,
            total_cells,
            returned_cells,
            next_offset: (end < total_cells).then_some(end),
            complete: end == total_cells,
        })
    }
}

/// Formula-only context for returned members whose anchor is omitted from output.
/// Deliberately excludes the anchor's stored value and style.
#[derive(Debug, Serialize)]
pub struct FormulaAnchorContext {
    pub row: u32,
    pub column: u32,
    pub formula: String,
    pub formula_metadata: FormulaMetadata,
    pub outside_selected_range: bool,
}
/// Declarations only: format inheritance, locale and display rendering are unresolved.
#[derive(Debug, Serialize)]
pub struct NumberFormatMetadata {
    pub interpretation: &'static str,
    pub declared_codes_preserved: bool,
    pub custom_number_formats: Vec<CustomNumberFormat>,
    pub cell_formats: Vec<CellFormatDeclaration>,
    pub base_style_count: usize,
}
#[derive(Debug, Serialize)]
pub struct CustomNumberFormat {
    pub id: u32,
    pub code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub declared_code: Option<String>,
}
#[derive(Debug, Serialize)]
pub struct CellFormatDeclaration {
    pub number_format_id: Option<u32>,
    pub base_style_index: Option<u32>,
    pub apply_number_format: Option<bool>,
}
/// Inclusive, one-based coordinates. This does not materialize any cells.
#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
pub struct CellRange {
    pub start_row: u32,
    pub start_column: u32,
    pub end_row: u32,
    pub end_column: u32,
}
impl CellRange {
    fn contains(self, row: u32, column: u32) -> bool {
        (self.start_row..=self.end_row).contains(&row)
            && (self.start_column..=self.end_column).contains(&column)
    }
    fn overlaps(self, other: Self) -> bool {
        self.start_row <= other.end_row
            && other.start_row <= self.end_row
            && self.start_column <= other.end_column
            && other.start_column <= self.end_column
    }
}
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FormulaMetadata {
    SharedAnchor {
        shared_index: u32,
        range: CellRange,
    },
    SharedFollower {
        shared_index: u32,
        anchor_row: u32,
        anchor_column: u32,
        anchor_precedes_follower: bool,
    },
    ArrayAnchor {
        range: CellRange,
    },
    ArrayMember {
        anchor_row: u32,
        anchor_column: u32,
    },
}
#[derive(Debug, Serialize)]
pub struct ArrayFormula {
    pub anchor_row: u32,
    pub anchor_column: u32,
    pub range: CellRange,
}
#[derive(Debug, Serialize, PartialEq)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum Value {
    String(String),
    Number(String),
    Boolean(bool),
    Error(String),
    Date(String),
}
#[derive(Debug, Serialize)]
pub struct ExtractionReport {
    #[serde(flatten)]
    pub report: Report,
    pub workbook: Option<Workbook>,
}
/// Set `FILEFORGE_TRACE_INVALID` to include the rejecting call site in the
/// diagnostic. Off by default so report text stays stable for callers.
#[track_caller]
fn invalid() -> Error {
    let message = if std::env::var_os("FILEFORGE_TRACE_INVALID").is_some() {
        format!(
            "Malformed or ambiguous XLSX structure [at {}]",
            std::panic::Location::caller()
        )
    } else {
        "Malformed or ambiguous XLSX structure".into()
    };
    Error {
        code: "invalid_xlsx",
        message,
        exit_code: 2,
    }
}
fn unsupported(message: &str) -> Error {
    Error {
        code: "unsupported_xlsx",
        message: message.into(),
        exit_code: 3,
    }
}
fn budget() -> Error {
    Error::security("XLSX extraction budget exceeded")
}
fn string(b: &[u8]) -> Result<String, Error> {
    std::str::from_utf8(b)
        .map(str::to_owned)
        .map_err(|_| invalid())
}
fn ns(r: ResolveResult<'_>) -> Result<String, Error> {
    match r {
        ResolveResult::Bound(n) => string(n.as_ref()),
        ResolveResult::Unbound => Ok(String::new()),
        ResolveResult::Unknown(_) => Err(invalid()),
    }
}
#[derive(Debug)]
pub(crate) struct Node {
    pub(crate) namespace: String,
    pub(crate) name: String,
    pub(crate) attrs: BTreeMap<(String, String), String>,
    pub(crate) text: String,
    pub(crate) children: Vec<Node>,
}
impl Node {
    pub(crate) fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .take_while(|((namespace, _), _)| namespace.is_empty())
            .find_map(|((_, local), value)| (local == name).then_some(value.as_str()))
    }
    pub(crate) fn required(&self, name: &str) -> Result<&str, Error> {
        self.attr(name).ok_or_else(invalid)
    }
    pub(crate) fn is(&self, namespace: &str, name: &str) -> bool {
        self.namespace == namespace && self.name == name
    }
    fn child(&self, name: &str) -> Result<Option<&Node>, Error> {
        let mut found = self.children.iter().filter(|n| n.is(MAIN, name));
        let result = found.next();
        if found.next().is_some() {
            return Err(invalid());
        }
        Ok(result)
    }
}
// Expanded namespace names are charged per use, not just once in the source XML.
fn xml_bytes(retained: &mut usize, additional: usize) -> Result<(), Error> {
    *retained = retained.checked_add(additional).ok_or_else(budget)?;
    if *retained > MAX_PART_BYTES {
        return Err(budget());
    }
    Ok(())
}
fn xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r') || (c >= ' ' && !matches!(c, '\u{fffe}' | '\u{ffff}'))
}
pub(crate) fn xml(bytes: &[u8]) -> Result<Node, Error> {
    read_xml(bytes, false)
}

/// Read only the first element and its attributes. The caller owns ZIP payload
/// integrity checks. Element descendants and closing tags are not parsed.
pub(crate) fn xml_root(bytes: &[u8]) -> Result<Node, Error> {
    read_xml(bytes, true)
}

fn read_xml(bytes: &[u8], root_only: bool) -> Result<Node, Error> {
    let text =
        std::str::from_utf8(bytes).map_err(|_| unsupported("Only UTF-8 XML is supported"))?;
    if text.chars().any(|c| !xml_char(c)) {
        return Err(invalid());
    }
    let mut reader = NsReader::from_str(text);
    reader.config_mut().check_comments = true;
    let mut stack: Vec<Node> = Vec::new();
    let mut root = None;
    let mut nodes = 0usize;
    let mut events = 0usize;
    let mut retained_xml = 0usize;
    loop {
        let event = reader.read_event().map_err(|_| invalid())?;
        events += 1;
        if events > 400_000 {
            return Err(budget());
        }
        match event {
            Event::Start(ref e) | Event::Empty(ref e) => {
                nodes += 1;
                if nodes > 100_000 || stack.len() >= 64 {
                    return Err(budget());
                }
                let (namespace, local) = reader.resolver().resolve_element(e.name());
                let mut node = Node {
                    namespace: ns(namespace)?,
                    name: string(local.as_ref())?,
                    attrs: BTreeMap::new(),
                    text: String::new(),
                    children: vec![],
                };
                xml_bytes(&mut retained_xml, node.namespace.len() + node.name.len())?;
                let mut attributes = 0usize;
                let mut declarations = 0usize;
                for a in e.attributes() {
                    let a = a.map_err(|_| invalid())?;
                    if a.key.as_ref() == b"xmlns" || a.key.as_ref().starts_with(b"xmlns:") {
                        declarations += 1;
                        if declarations > MAX_XML_NS_DECLARATIONS {
                            return Err(budget());
                        }
                        continue;
                    }
                    attributes += 1;
                    if attributes > MAX_XML_ATTRIBUTES {
                        return Err(budget());
                    }
                    let (namespace, local) = reader.resolver().resolve_attribute(a.key);
                    let value = a
                        .decoded_and_normalized_value(
                            quick_xml::XmlVersion::Implicit1_0,
                            reader.decoder(),
                        )
                        .map_err(|_| invalid())?
                        .into_owned();
                    if value.len() > MAX_TEXT_BYTES {
                        return Err(budget());
                    }
                    if value.chars().any(|c| !xml_char(c)) {
                        return Err(invalid());
                    }
                    let key = (ns(namespace)?, string(local.as_ref())?);
                    xml_bytes(&mut retained_xml, key.0.len() + key.1.len() + value.len())?;
                    if node.attrs.insert(key, value).is_some() {
                        return Err(invalid());
                    }
                }
                if root_only {
                    return Ok(node);
                }
                if matches!(event, Event::Empty(_)) {
                    attach(&mut stack, &mut root, node)?;
                } else {
                    stack.push(node);
                }
            }
            Event::End(_) => {
                let node = stack.pop().ok_or_else(invalid)?;
                attach(&mut stack, &mut root, node)?;
            }
            Event::Text(e) => {
                let t = e
                    .xml_content(quick_xml::XmlVersion::Implicit1_0)
                    .map_err(|_| invalid())?;
                xml_bytes(&mut retained_xml, t.len())?;
                add_text(&mut stack, &t)?;
            }
            Event::CData(e) => {
                let t = e
                    .xml_content(quick_xml::XmlVersion::Implicit1_0)
                    .map_err(|_| invalid())?;
                xml_bytes(&mut retained_xml, t.len())?;
                add_text(&mut stack, &t)?;
            }
            Event::GeneralRef(e) => {
                let name = e.decode().map_err(|_| invalid())?;
                let escaped = format!("&{name};");
                let decoded = quick_xml::escape::unescape(&escaped).map_err(|_| invalid())?;
                if decoded.chars().any(|c| !xml_char(c)) {
                    return Err(invalid());
                }
                xml_bytes(&mut retained_xml, decoded.len())?;
                add_text(&mut stack, &decoded)?;
            }
            Event::Decl(e) => {
                if root.is_some() || !stack.is_empty() || events != 1 {
                    return Err(invalid());
                }
                if e.version().map_err(|_| invalid())?.as_ref() != b"1.0" {
                    return Err(unsupported("Only XML 1.0 is supported"));
                }
                if let Some(encoding) = e.encoding() {
                    if !encoding
                        .map_err(|_| invalid())?
                        .eq_ignore_ascii_case(b"UTF-8")
                    {
                        return Err(unsupported("Only UTF-8 XML is supported"));
                    }
                }
            }
            Event::DocType(_) | Event::PI(_) => {
                return Err(unsupported(
                    "DTD and processing instructions are unsupported",
                ))
            }
            Event::Comment(_) => (),
            Event::Eof => break,
        }
    }
    if !stack.is_empty() {
        return Err(invalid());
    }
    root.ok_or_else(invalid)
}
fn attach(stack: &mut [Node], root: &mut Option<Node>, node: Node) -> Result<(), Error> {
    if let Some(parent) = stack.last_mut() {
        parent.children.push(node);
    } else if root.replace(node).is_some() {
        return Err(invalid());
    }
    Ok(())
}
fn add_text(stack: &mut [Node], text: &str) -> Result<(), Error> {
    if let Some(node) = stack.last_mut() {
        if node.text.len() + text.len() > MAX_TEXT_BYTES {
            return Err(budget());
        }
        node.text.push_str(text);
    } else if !text.trim().is_empty() {
        return Err(invalid());
    }
    Ok(())
}
pub(crate) fn structural(node: &Node) -> Result<(), Error> {
    if !node.text.trim().is_empty() {
        return Err(invalid());
    }
    Ok(())
}
fn only(node: &Node, allowed: &[&str]) -> Result<(), Error> {
    structural(node)?;
    // Name the first offending element: a real-world corpus should not require
    // a debugger to find out which out-of-subset structure caused a rejection.
    if let Some(n) = node
        .children
        .iter()
        .find(|n| n.namespace != MAIN || !allowed.contains(&n.name.as_str()))
    {
        return Err(unsupported(&format!(
            "Unsupported spreadsheet XML element <{}> in <{}> (namespace {}); no partial workbook returned",
            n.name, node.name, n.namespace
        )));
    }
    Ok(())
}
// Cell containers have element-only content. Limit this stricter check to
// XLSX cells and string wrappers; structural() is shared with other formats.
fn cell_only(node: &Node, allowed: &[&str]) -> Result<(), Error> {
    if !node
        .text
        .bytes()
        .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
    {
        return Err(invalid());
    }
    only(node, allowed)
}
fn scalar(node: &Node) -> Result<&str, Error> {
    if !node.children.is_empty() {
        return Err(invalid());
    }
    Ok(&node.text)
}
pub(crate) fn resolve(base: &str, target: &str) -> Result<String, Error> {
    if target.is_empty() || target.contains(['\\', ':', '%', '?', '#', '\0']) {
        return Err(invalid());
    }
    let mut pieces: Vec<&str> = if target.starts_with('/') {
        vec![]
    } else {
        base.split('/').filter(|p| !p.is_empty()).collect()
    };
    for part in target.trim_start_matches('/').split('/') {
        match part {
            "" | "." => return Err(invalid()),
            ".." => {
                if pieces.pop().is_none() {
                    return Err(invalid());
                }
            }
            _ => pieces.push(part),
        }
    }
    Ok(pieces.join("/"))
}
pub(crate) struct Relation {
    pub(crate) kind: String,
    pub(crate) target: String,
}
pub(crate) fn relationships(
    node: &Node,
    base: &str,
    parts: &BTreeMap<String, Vec<u8>>,
    compat: OoxmlCompatibility,
    log: &mut OmissionLog,
) -> Result<BTreeMap<String, Relation>, Error> {
    relationships_with_targets(node, base, |target| parts.contains_key(target), compat, log)
}

pub(crate) fn relationships_with_targets(
    node: &Node,
    base: &str,
    target_exists: impl Fn(&str) -> bool,
    compat: OoxmlCompatibility,
    log: &mut OmissionLog,
) -> Result<BTreeMap<String, Relation>, Error> {
    if !node.is(REL, "Relationships") {
        return Err(invalid());
    }
    structural(node)?;
    let mut result = BTreeMap::new();
    for r in &node.children {
        if !r.is(REL, "Relationship") || !r.children.is_empty() {
            return Err(invalid());
        }
        structural(r)?;
        let mode = r.attr("TargetMode").unwrap_or("Internal");
        if mode != "Internal" {
            if compat.is_lossy() {
                // External targets stay inert: the URL is never opened or
                // fetched, and the relationship is omitted from the graph.
                let kind = r.attr("Type").unwrap_or("unknown");
                log.record(
                    LOSS_EXTERNAL_TARGET,
                    kind.rsplit('/').next().unwrap_or(kind).to_owned(),
                );
                continue;
            }
            return Err(unsupported(
                "External relationships are unsupported and never fetched",
            ));
        }
        let target = resolve(base, r.required("Target")?)?;
        if !target_exists(&target) {
            return Err(invalid());
        }
        let id = r.required("Id")?;
        if id.is_empty() {
            return Err(invalid());
        }
        if result
            .insert(
                id.into(),
                Relation {
                    kind: r.required("Type")?.into(),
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
pub(crate) fn content_types(node: &Node) -> Result<BTreeMap<String, String>, Error> {
    if !node.is(TYPES, "Types") {
        return Err(invalid());
    }
    structural(node)?;
    let mut result = BTreeMap::new();
    let mut defaults = HashSet::new();
    for n in &node.children {
        if n.namespace != TYPES || !n.children.is_empty() {
            return Err(invalid());
        }
        structural(n)?;
        let t = n.required("ContentType")?;
        if t.contains("macroEnabled") || t.contains("vbaProject") {
            return Err(unsupported("Macro-enabled packages are unsupported"));
        }
        match n.name.as_str() {
            "Override" => {
                let p = n.required("PartName")?;
                if !p.starts_with('/') || result.insert(resolve("", p)?, t.into()).is_some() {
                    return Err(invalid());
                }
            }
            "Default" => {
                if !defaults.insert(n.required("Extension")?.to_owned()) {
                    return Err(invalid());
                }
            }
            _ => return Err(invalid()),
        }
    }
    Ok(result)
}
pub(crate) fn part_xml(parts: &BTreeMap<String, Vec<u8>>, name: &str) -> Result<Node, Error> {
    xml(parts.get(name).ok_or_else(invalid)?)
}
fn rich_text(node: &Node) -> Result<String, Error> {
    cell_only(node, &["t", "r"])?;
    let mut result = String::new();
    if node.children.iter().any(|n| n.name == "t") && node.children.len() != 1 {
        return Err(invalid());
    }
    for n in &node.children {
        let t = if n.name == "t" {
            scalar(n)?
        } else {
            cell_only(n, &["rPr", "t"])?;
            scalar(n.child("t")?.ok_or_else(invalid)?)?
        };
        let decoded = decode_xstring(t)?;
        if result.len() + decoded.len() > MAX_TEXT_BYTES {
            return Err(budget());
        }
        result.push_str(&decoded);
    }
    Ok(result)
}
// Decode OOXML escaped UTF-16 units once, without reinterpreting escaped underscores.
fn decode_xstring(text: &str) -> Result<String, Error> {
    let mut units = Vec::new();
    let mut i = 0;
    while i < text.len() {
        let rest = &text[i..];
        let b = rest.as_bytes();
        if b.len() >= 7
            && b[0] == b'_'
            && b[1] == b'x'
            && b[6] == b'_'
            && b[2..6].iter().all(u8::is_ascii_hexdigit)
        {
            units.push(u16::from_str_radix(&rest[2..6], 16).map_err(|_| invalid())?);
            i += 7;
        } else {
            let c = rest.chars().next().ok_or_else(invalid)?;
            let mut pair = [0u16; 2];
            units.extend_from_slice(c.encode_utf16(&mut pair));
            i += c.len_utf8();
        }
    }
    String::from_utf16(&units).map_err(|_| invalid())
}
fn coordinate(text: &str) -> Result<(u32, u32), Error> {
    let mut col = 0u32;
    let mut row = 0u32;
    let mut digit = false;
    for c in text.bytes() {
        if c.is_ascii_uppercase() && !digit {
            col = col
                .checked_mul(26)
                .and_then(|n| n.checked_add((c - b'A' + 1) as u32))
                .ok_or_else(invalid)?;
        } else if c.is_ascii_digit() {
            if !digit && c == b'0' {
                return Err(invalid());
            }
            digit = true;
            row = row
                .checked_mul(10)
                .and_then(|n| n.checked_add((c - b'0') as u32))
                .ok_or_else(invalid)?;
        } else {
            return Err(invalid());
        }
    }
    if !(1..=1_048_576).contains(&row) || !(1..=16_384).contains(&col) {
        return Err(invalid());
    }
    Ok((row, col))
}
fn number(s: &str) -> bool {
    if s.is_empty()
        || s.trim() != s
        || !s
            .bytes()
            .all(|b| b.is_ascii_digit() || b"+-.eE".contains(&b))
    {
        return false;
    }
    s.parse::<f64>().is_ok_and(f64::is_finite)
}
fn parse_cell(n: &Node, strings: &[String]) -> Result<Cell, Error> {
    cell_only(n, &["v", "is", "f"])?;
    if n.attr("cm").is_some() || n.attr("vm").is_some() {
        return Err(unsupported("Cell/value metadata is unsupported"));
    }
    let (row, column) = coordinate(n.required("r")?)?;
    let style_index = n
        .attr("s")
        .map(|s| s.parse().map_err(|_| invalid()))
        .transpose()?;
    let (formula, formula_metadata) = match n.child("f")? {
        None => (None, None),
        Some(f) => parse_formula(f, row, column)?,
    };
    let has_formula = formula.is_some() || formula_metadata.is_some();
    let v = n.child("v")?.map(scalar).transpose()?;
    let inline = n.child("is")?;
    let value = match n.attr("t").unwrap_or("n") {
        "inlineStr" => {
            if v.is_some() || has_formula {
                return Err(invalid());
            }
            // CT_Cell permits an absent <is>. Common writers use this for a
            // stored blank cell; distinguish it from an explicit empty string.
            inline.map(rich_text).transpose()?.map(Value::String)
        }
        typ => {
            if inline.is_some() {
                return Err(invalid());
            }
            match v {
                None => None,
                Some("") if typ == "n" => None,
                Some(s) => Some(match typ {
                    "s" => {
                        if has_formula {
                            return Err(unsupported("Formula shared-string cache is unsupported"));
                        }
                        let i = s.parse::<usize>().map_err(|_| invalid())?;
                        Value::String(strings.get(i).ok_or_else(invalid)?.clone())
                    }
                    "n" if number(s) => Value::Number(s.into()),
                    "b" if matches!(s, "0" | "1") => Value::Boolean(s == "1"),
                    "e" => Value::Error(s.into()),
                    "str" => Value::String(decode_xstring(s)?),
                    "d" => Value::Date(s.into()),
                    _ => return Err(invalid()),
                }),
            }
        }
    };
    // Validate the declared type even when a cached value is absent.
    if !matches!(
        n.attr("t").unwrap_or("n"),
        "n" | "s" | "b" | "e" | "str" | "d" | "inlineStr"
    ) {
        return Err(invalid());
    }
    Ok(Cell {
        row,
        column,
        style_index,
        formula,
        formula_metadata,
        value,
    })
}
fn cell_range(text: &str) -> Result<CellRange, Error> {
    cell_range_with(text, coordinate)
}

fn cell_range_with(
    text: &str,
    parse_coordinate: impl Fn(&str) -> Result<(u32, u32), Error>,
) -> Result<CellRange, Error> {
    let (first, last) = text.split_once(':').unwrap_or((text, text));
    let (start_row, start_column) = parse_coordinate(first)?;
    let (end_row, end_column) = parse_coordinate(last)?;
    if start_row > end_row || start_column > end_column {
        return Err(invalid());
    }
    Ok(CellRange {
        start_row,
        start_column,
        end_row,
        end_column,
    })
}
fn merged_ranges(sheet: &Node) -> Result<Vec<CellRange>, Error> {
    let Some(merges) = sheet.child("mergeCells")? else {
        return Ok(Vec::new());
    };
    only(merges, &["mergeCell"])?;
    if merges.children.len() > MAX_MERGED_RANGES {
        return Err(budget());
    }
    if let Some(count) = merges.attr("count") {
        if count.parse::<usize>().map_err(|_| invalid())? != merges.children.len() {
            return Err(invalid());
        }
    }
    let mut ranges: Vec<CellRange> = Vec::new();
    for merge in &merges.children {
        structural(merge)?;
        if !merge.children.is_empty() {
            return Err(invalid());
        }
        let range = cell_range(merge.required("ref")?)?;
        // <=1024 ranges gives <=523,776 comparisons, independent of area.
        if ranges.iter().any(|existing| existing.overlaps(range)) {
            return Err(invalid());
        }
        ranges.push(range);
    }
    Ok(ranges)
}
fn parse_formula(
    f: &Node,
    row: u32,
    column: u32,
) -> Result<(Option<String>, Option<FormulaMetadata>), Error> {
    let text = scalar(f)?;
    match f.attr("t").unwrap_or("normal") {
        "normal" => {
            if text.is_empty() || f.attr("si").is_some() || f.attr("ref").is_some() {
                return Err(invalid());
            }
            Ok((Some(text.into()), None))
        }
        "shared" => {
            let shared_index = f.required("si")?.parse::<u32>().map_err(|_| invalid())?;
            if text.is_empty() {
                if f.attr("ref").is_some() {
                    return Err(invalid());
                }
                // Anchor identity is resolved after reading the complete sheet.
                Ok((
                    None,
                    Some(FormulaMetadata::SharedFollower {
                        shared_index,
                        anchor_row: 0,
                        anchor_column: 0,
                        anchor_precedes_follower: false,
                    }),
                ))
            } else {
                let range = cell_range(f.required("ref")?)?;
                if !range.contains(row, column) {
                    return Err(invalid());
                }
                Ok((
                    Some(text.into()),
                    Some(FormulaMetadata::SharedAnchor {
                        shared_index,
                        range,
                    }),
                ))
            }
        }
        "array" => {
            if text.is_empty() || f.attr("si").is_some() {
                return Err(invalid());
            }
            let range = cell_range(f.required("ref")?)?;
            if (range.start_row, range.start_column) != (row, column) {
                return Err(invalid());
            }
            Ok((
                Some(text.into()),
                Some(FormulaMetadata::ArrayAnchor { range }),
            ))
        }
        "dataTable" => Err(unsupported("Data-table formulas are unsupported")),
        _ => Err(unsupported("Unsupported formula type")),
    }
}
fn validate_formulas(cells: &mut [Cell]) -> Result<Vec<ArrayFormula>, Error> {
    let mut shared = BTreeMap::new();
    let mut indices = HashSet::new();
    let mut arrays: Vec<ArrayFormula> = Vec::new();
    for (source_index, cell) in cells.iter().enumerate() {
        match cell.formula_metadata {
            Some(FormulaMetadata::SharedAnchor {
                shared_index,
                range,
            }) => {
                indices.insert(shared_index);
                if shared
                    .insert(shared_index, (cell.row, cell.column, range, source_index))
                    .is_some()
                {
                    return Err(invalid());
                }
            }
            Some(FormulaMetadata::SharedFollower { shared_index, .. }) => {
                indices.insert(shared_index);
            }
            Some(FormulaMetadata::ArrayAnchor { range }) => {
                if arrays.len() >= MAX_ARRAY_FORMULAS {
                    return Err(budget());
                }
                if arrays.iter().any(|a| a.range.overlaps(range)) {
                    return Err(invalid());
                }
                arrays.push(ArrayFormula {
                    anchor_row: cell.row,
                    anchor_column: cell.column,
                    range,
                });
            }
            _ => (),
        }
        if indices.len() > MAX_SHARED_FORMULA_GROUPS {
            return Err(budget());
        }
    }
    for (source_index, cell) in cells.iter_mut().enumerate() {
        if let Some(FormulaMetadata::SharedFollower {
            shared_index,
            anchor_row,
            anchor_column,
            anchor_precedes_follower,
        }) = &mut cell.formula_metadata
        {
            let (row, column, range, anchor_index) =
                shared.get(shared_index).ok_or_else(invalid)?;
            if !range.contains(cell.row, cell.column) {
                return Err(invalid());
            }
            *anchor_row = *row;
            *anchor_column = *column;
            *anchor_precedes_follower = *anchor_index < source_index;
        }
        // At most 128 ranges and 100,000 actual cells: no range-area expansion.
        if let Some(array) = arrays
            .iter()
            .find(|a| a.range.contains(cell.row, cell.column))
        {
            if (cell.row, cell.column) == (array.anchor_row, array.anchor_column) {
                continue;
            }
            if cell.formula.is_some() || cell.formula_metadata.is_some() {
                return Err(invalid());
            }
            cell.formula_metadata = Some(FormulaMetadata::ArrayMember {
                anchor_row: array.anchor_row,
                anchor_column: array.anchor_column,
            });
        }
    }
    arrays.sort_by_key(|a| (a.anchor_row, a.anchor_column));
    Ok(arrays)
}
// Count actual inflater output; never let a ZIP size header truncate the stream.
pub(crate) fn inflate(input: &[u8], limit: usize) -> Result<Vec<u8>, Error> {
    let mut decoder = flate2::Decompress::new(false);
    let mut result = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        let before_in = decoder.total_in();
        let before_out = decoder.total_out();
        let offset = usize::try_from(before_in).map_err(|_| invalid())?;
        let status = decoder
            .decompress(
                &input[offset..],
                &mut buffer,
                flate2::FlushDecompress::Finish,
            )
            .map_err(|_| invalid())?;
        let produced = usize::try_from(decoder.total_out() - before_out).map_err(|_| invalid())?;
        if result.len() + produced > limit {
            return Err(budget());
        }
        result.extend_from_slice(&buffer[..produced]);
        if status == flate2::Status::StreamEnd {
            if decoder.total_in() != input.len() as u64 {
                return Err(invalid());
            }
            return Ok(result);
        }
        if decoder.total_in() == before_in && produced == 0 {
            return Err(invalid());
        }
    }
}
pub(crate) fn decode_parts(bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, Error> {
    decode_parts_with_options(bytes, &OoxmlOptions::strict(), &mut OmissionLog::default())
}

/// Validate the complete package while retaining only parts consumed by the caller.
pub(crate) fn decode_selected_parts(
    bytes: &[u8],
    selected: &[&str],
) -> Result<BTreeMap<String, Vec<u8>>, Error> {
    decode_parts_retaining(bytes, &OoxmlOptions::strict(), Some(selected))
}

/// Bounded ZIP admission shared by the three OOXML extractors. The strict path
/// is byte-for-byte the historical behaviour; the lossy path only widens the
/// source/part budgets and normalizes in-memory XML parts afterwards.
pub(crate) fn decode_parts_with_options(
    bytes: &[u8],
    options: &OoxmlOptions,
    log: &mut OmissionLog,
) -> Result<BTreeMap<String, Vec<u8>>, Error> {
    let mut parts = decode_unmodified_parts(bytes, options)?;
    if options.compatibility.is_lossy() {
        ooxml_compat::normalize_parts_with_protection(&mut parts, log, options.preserve_names);
    }
    Ok(parts)
}

/// Validate every package part before consumers inspect unmodified XML subtrees.
pub(crate) fn decode_unmodified_parts(
    bytes: &[u8],
    options: &OoxmlOptions,
) -> Result<BTreeMap<String, Vec<u8>>, Error> {
    decode_parts_retaining(bytes, options, None)
}

fn decode_parts_retaining(
    bytes: &[u8],
    options: &OoxmlOptions,
    selected: Option<&[&str]>,
) -> Result<BTreeMap<String, Vec<u8>>, Error> {
    // A mislabelled file is a container mismatch, not a security incident.
    // Reporting that distinction avoids the misleading `security_rejected`
    // that a ZIP-metadata scan produces for e.g. encrypted `.xlsx` blobs.
    if !bytes.starts_with(b"PK\x03\x04") {
        return Err(Error {
            code: "ooxml_container_mismatch",
            message: "Input does not begin with a ZIP local file header; a filename extension does not determine the container. No OOXML part was decoded.".into(),
            exit_code: 3,
        });
    }
    crate::container::inspect(&mut Cursor::new(bytes), bytes.len() as u64, &mut 0)?;
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| invalid())?;
    let mut parts = BTreeMap::new();
    let mut total = 0usize;
    let (part_limit, total_limit) = if options.compatibility.is_lossy() {
        (MAX_COMPAT_PART_BYTES, MAX_COMPAT_DECODED_BYTES)
    } else {
        (MAX_PART_BYTES, MAX_DECODED_BYTES)
    };
    for i in 0..zip.len() {
        let f = zip.by_index_raw(i).map_err(|_| invalid())?;
        let name = f.name().to_owned();
        if f.size() > part_limit as u64 {
            return Err(budget());
        }
        let limit = part_limit.min(total_limit.saturating_sub(total));
        let start = usize::try_from(f.data_start().ok_or_else(invalid)?).map_err(|_| invalid())?;
        let length = usize::try_from(f.compressed_size()).map_err(|_| invalid())?;
        let compressed = bytes
            .get(start..start.checked_add(length).ok_or_else(invalid)?)
            .ok_or_else(invalid)?;
        let data = match f.compression() {
            zip::CompressionMethod::Stored => {
                if compressed.len() > limit {
                    return Err(budget());
                }
                compressed.to_vec()
            }
            zip::CompressionMethod::Deflated => inflate(compressed, limit)?,
            _ => {
                return Err(unsupported(
                    "Only stored and deflated ZIP entries are supported",
                ))
            }
        };
        if data.len() as u64 != f.size() || crc32fast::hash(&data) != f.crc32() {
            return Err(invalid());
        }
        total += data.len();
        if selected.is_none_or(|parts| parts.contains(&name.as_str()))
            && parts.insert(name, data).is_some()
        {
            return Err(invalid());
        }
    }
    Ok(parts)
}
fn optional_u32(node: &Node, name: &str) -> Result<Option<u32>, Error> {
    node.attr(name)
        .map(|s| s.parse().map_err(|_| invalid()))
        .transpose()
}
fn optional_bool(node: &Node, name: &str) -> Result<Option<bool>, Error> {
    node.attr(name)
        .map(|s| match s {
            "1" | "true" => Ok(true),
            "0" | "false" => Ok(false),
            _ => Err(invalid()),
        })
        .transpose()
}
fn checked_records<'a>(
    root: &'a Node,
    name: &str,
    child: &str,
    limit: usize,
) -> Result<&'a [Node], Error> {
    let Some(records) = root.child(name)? else {
        return Ok(&[]);
    };
    only(records, &[child])?;
    if records.children.len() > limit {
        return Err(budget());
    }
    if let Some(count) = records.attr("count") {
        if count.parse::<usize>().map_err(|_| invalid())? != records.children.len() {
            return Err(invalid());
        }
    }
    Ok(&records.children)
}
fn read_number_formats(
    parts: &BTreeMap<String, Vec<u8>>,
    types: &BTreeMap<String, String>,
    relations: &BTreeMap<String, Relation>,
    compat: OoxmlCompatibility,
    log: &mut OmissionLog,
) -> Result<(Option<NumberFormatMetadata>, usize), Error> {
    let kind = format!("{OFFICE_REL}/styles");
    let mut styles = relations.values().filter(|r| r.kind == kind);
    let Some(style) = styles.next() else {
        // An unreferenced conventional part is ambiguous rather than an implicit fallback.
        if parts.contains_key("xl/styles.xml") {
            return Err(invalid());
        }
        return Ok((None, 0));
    };
    if styles.next().is_some()
        || types.get(&style.target).map(String::as_str)
            != Some("application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml")
    {
        return Err(invalid());
    }
    let root = part_xml(parts, &style.target)?;
    if !root.is(MAIN, "styleSheet") {
        return Err(invalid());
    }
    only(
        &root,
        &[
            "numFmts",
            "fonts",
            "fills",
            "borders",
            "cellStyleXfs",
            "cellXfs",
            "cellStyles",
            "dxfs",
            "tableStyles",
            "colors",
        ],
    )?;
    let mut custom_number_formats = Vec::new();
    let mut ids = HashSet::new();
    let mut retained = 0usize;
    for n in checked_records(&root, "numFmts", "numFmt", MAX_CUSTOM_NUMBER_FORMATS)? {
        structural(n)?;
        if !n.children.is_empty() {
            return Err(invalid());
        }
        let id = n
            .required("numFmtId")?
            .parse::<u32>()
            .map_err(|_| invalid())?;
        if id < 164 || !ids.insert(id) {
            return Err(invalid());
        }
        let declared = n.required("formatCode")?;
        let code = decode_xstring(declared)?;
        if code.len() > MAX_TEXT_BYTES {
            return Err(budget());
        }
        let declared_code = (declared != code).then(|| declared.to_owned());
        retained += code.len() + declared_code.as_ref().map_or(0, String::len);
        if retained > MAX_RETAINED_TEXT {
            return Err(budget());
        }
        custom_number_formats.push(CustomNumberFormat {
            id,
            code,
            declared_code,
        });
    }
    let base = checked_records(&root, "cellStyleXfs", "xf", MAX_CELL_FORMATS)?;
    let cells = checked_records(&root, "cellXfs", "xf", MAX_CELL_FORMATS)?;
    let mut cell_formats = Vec::new();
    for (is_cell, records) in [(false, base), (true, cells)] {
        for xf in records {
            only(xf, &["alignment", "protection"])?;
            let mut number_format_id = optional_u32(xf, "numFmtId")?;
            if number_format_id.is_some_and(|id| id >= 164 && !ids.contains(&id)) {
                if compat.is_lossy() {
                    // A dangling custom format id is display metadata only: it
                    // never changes a stored cell value. Declare the omission.
                    log.record(LOSS_OMITTED_MARKUP, "xl/styles.xml<xf@numFmtId>");
                    number_format_id = None;
                } else {
                    return Err(invalid());
                }
            }
            let mut base_style_index = optional_u32(xf, "xfId")?;
            if base_style_index.is_some_and(|id| !is_cell || id as usize >= base.len()) {
                if compat.is_lossy() {
                    log.record(LOSS_OMITTED_MARKUP, "xl/styles.xml<xf@xfId>");
                    base_style_index = None;
                } else {
                    return Err(invalid());
                }
            }
            let apply_number_format = optional_bool(xf, "applyNumberFormat")?;
            if is_cell {
                cell_formats.push(CellFormatDeclaration {
                    number_format_id,
                    base_style_index,
                    apply_number_format,
                });
            }
        }
    }
    Ok((
        Some(NumberFormatMetadata {
            interpretation: "declared_only_not_effective",
            declared_codes_preserved: true,
            custom_number_formats,
            cell_formats,
            base_style_count: base.len(),
        }),
        retained,
    ))
}
fn validate_style_index(
    index: Option<u32>,
    metadata: &Option<NumberFormatMetadata>,
) -> Result<(), Error> {
    let count = metadata.as_ref().map_or(0, |m| m.cell_formats.len());
    let index = index.unwrap_or(0) as usize;
    if (count == 0 && index != 0) || (count > 0 && index >= count) {
        return Err(invalid());
    }
    Ok(())
}
pub(crate) fn parse(bytes: &[u8]) -> Result<Workbook, Error> {
    parse_with_options(bytes, &OoxmlOptions::strict(), &mut OmissionLog::default())
}

/// Same bounded subset as `parse`, with an explicit admission policy and an
/// omission ledger that the caller surfaces as `report.losses`.
pub(crate) fn parse_with_options(
    bytes: &[u8],
    options: &OoxmlOptions,
    log: &mut OmissionLog,
) -> Result<Workbook, Error> {
    parse_workbook(bytes, options, log, false).map(|(workbook, _)| workbook)
}

fn parse_workbook(
    bytes: &[u8],
    options: &OoxmlOptions,
    log: &mut OmissionLog,
    include_defined_names: bool,
) -> Result<(Workbook, Vec<DefinedName>), Error> {
    if bytes.len() as u64 > options.max_input_bytes {
        return Err(budget());
    }
    let parts = decode_parts_with_options(bytes, options, log)?;
    let types = content_types(&part_xml(&parts, "[Content_Types].xml")?)?;
    // Validate all relationship files, even for content omitted from extraction.
    for (name, data) in &parts {
        if name.ends_with(".rels") && name != "_rels/.rels" {
            let (base, file) = name.rsplit_once("/_rels/").ok_or_else(invalid)?;
            let source = format!("{base}/{}", file.strip_suffix(".rels").ok_or_else(invalid)?);
            if !parts.contains_key(&source) {
                return Err(invalid());
            }
            relationships(&xml(data)?, base, &parts, options.compatibility, log)?;
        }
        if name.to_ascii_lowercase().ends_with("vbaproject.bin") {
            return Err(unsupported("Macro-enabled packages are unsupported"));
        }
    }
    let roots = relationships(
        &part_xml(&parts, "_rels/.rels")?,
        "",
        &parts,
        options.compatibility,
        log,
    )?;
    let office_kind = format!("{OFFICE_REL}/officeDocument");
    let mut books = roots.values().filter(|r| r.kind == office_kind);
    let book = books.next().ok_or_else(invalid)?;
    if books.next().is_some() {
        return Err(invalid());
    }
    if book.target != "xl/workbook.xml" {
        return Err(unsupported(
            "Only conventional xl/workbook.xml placement is supported",
        ));
    }
    if types.get(&book.target).map(String::as_str) != Some(BOOK_TYPE) {
        return Err(unsupported(
            "Only Transitional XLSX workbooks are supported",
        ));
    }
    let relations = relationships(
        &part_xml(&parts, "xl/_rels/workbook.xml.rels")?,
        "xl",
        &parts,
        options.compatibility,
        log,
    )?;
    let (number_format_metadata, style_text_bytes) =
        read_number_formats(&parts, &types, &relations, options.compatibility, log)?;
    let root = part_xml(&parts, &book.target)?;
    if !root.is(MAIN, "workbook") {
        return Err(unsupported(
            "Only Transitional XLSX namespaces are supported",
        ));
    }
    only(
        &root,
        &[
            "fileVersion",
            "fileSharing",
            "workbookPr",
            "workbookProtection",
            "bookViews",
            "sheets",
            "definedNames",
            "calcPr",
        ],
    )?;
    let date_system = match root.child("workbookPr")?.and_then(|p| p.attr("date1904")) {
        None | Some("0" | "false") => "1900",
        Some("1" | "true") => "1904",
        _ => return Err(invalid()),
    };
    let mut strings = Vec::new();
    let mut retained = style_text_bytes;
    let shared_kind = format!("{OFFICE_REL}/sharedStrings");
    let mut shared = relations.values().filter(|r| r.kind == shared_kind);
    if let Some(r) = shared.next() {
        if shared.next().is_some() {
            return Err(invalid());
        }
        if types.get(&r.target).map(String::as_str)
            != Some("application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml")
        {
            return Err(invalid());
        }
        let sst = part_xml(&parts, &r.target)?;
        if !sst.is(MAIN, "sst") {
            return Err(invalid());
        }
        only(&sst, &["si"])?;
        // Count attributes are deliberately ignored, never allocation hints.
        for si in &sst.children {
            let s = rich_text(si)?;
            retained += s.len();
            if strings.len() >= MAX_CELLS || retained > MAX_RETAINED_TEXT {
                return Err(budget());
            }
            strings.push(s);
        }
    }
    let entries = sheet_entries(&root, &types, &relations)?;
    let mut sheets = Vec::new();
    let mut cells_total = 0usize;
    for SheetEntry {
        name,
        target,
        visibility,
        ..
    } in entries
    {
        let sheet = part_xml(&parts, target)?;
        if !sheet.is(MAIN, "worksheet") {
            return Err(invalid());
        }
        only(
            &sheet,
            &[
                "sheetPr",
                "dimension",
                "sheetViews",
                "sheetFormatPr",
                "cols",
                "sheetData",
                "sheetProtection",
                "autoFilter",
                "mergeCells",
                "conditionalFormatting",
                "dataValidations",
                "hyperlinks",
                "printOptions",
                "pageMargins",
                "pageSetup",
                "headerFooter",
                "drawing",
                "legacyDrawing",
                "tableParts",
            ],
        )?;
        let merged_ranges = merged_ranges(&sheet)?;
        let data = sheet.child("sheetData")?.ok_or_else(invalid)?;
        only(data, &["row"])?;
        let mut cells = Vec::new();
        let mut positions = HashSet::new();
        let mut rows = HashSet::new();
        for row in &data.children {
            only(row, &["c"])?;
            let row_number = row.required("r")?.parse::<u32>().map_err(|_| invalid())?;
            if !(1..=1_048_576).contains(&row_number) || !rows.insert(row_number) {
                return Err(invalid());
            }
            for c in &row.children {
                if cells_total >= MAX_CELLS {
                    return Err(budget());
                }
                let cell = parse_cell(c, &strings)?;
                validate_style_index(cell.style_index, &number_format_metadata)?;
                if cell.row != row_number || !positions.insert((cell.row, cell.column)) {
                    return Err(invalid());
                }
                retained += cell.formula.as_ref().map_or(0, String::len)
                    + match &cell.value {
                        Some(
                            Value::String(s) | Value::Number(s) | Value::Date(s) | Value::Error(s),
                        ) => s.len(),
                        _ => 0,
                    };
                if retained > MAX_RETAINED_TEXT {
                    return Err(budget());
                }
                cells_total += 1;
                cells.push(cell);
            }
        }
        let array_formulas = validate_formulas(&mut cells)?;
        cells.sort_by_key(|c| (c.row, c.column));
        sheets.push(Sheet {
            name,
            visibility: visibility.into(),
            part: target.into(),
            cells,
            array_formulas,
            merged_ranges,
            formula_anchors: Vec::new(),
        });
    }
    let definitions = if include_defined_names {
        defined_names(&root, sheets.len())?
    } else {
        Vec::new()
    };
    let workbook = Workbook {
        format: "xlsx",
        calculation_performed: false,
        cached_values_freshness: "unknown",
        date_system,
        sheets,
        number_format_metadata,
        selection: None,
    };
    Ok((workbook, definitions))
}

/// A stored name declaration. The expression is data, not evaluated or resolved.
#[derive(Debug, Serialize)]
pub struct DefinedName {
    pub name: String,
    pub expression: String,
    /// A one-based index in source sheet order, or None for workbook scope.
    pub local_sheet_index: Option<usize>,
    pub hidden: Option<bool>,
}

pub(crate) fn defined_names(root: &Node, sheet_count: usize) -> Result<Vec<DefinedName>, Error> {
    let Some(names) = root.child("definedNames")? else {
        return Ok(Vec::new());
    };
    only(names, &["definedName"])?;
    if names.children.len() > MAX_DEFINED_NAMES {
        return Err(budget());
    }
    let mut retained = 0;
    let mut entries = Vec::with_capacity(names.children.len());
    for item in &names.children {
        if !item.children.is_empty() {
            return Err(invalid());
        }
        let name = item.required("name")?;
        if name.trim().is_empty() {
            return Err(invalid());
        }
        retained += name.len() + item.text.len();
        if name.len() > MAX_DEFINED_NAME_BYTES
            || item.text.len() > MAX_DEFINED_NAME_EXPRESSION_BYTES
            || retained > MAX_DEFINED_NAMES_TEXT_BYTES
        {
            return Err(budget());
        }
        let local_sheet_index = optional_u32(item, "localSheetId")?.map(|index| index as usize);
        if local_sheet_index.is_some_and(|index| index >= sheet_count) {
            return Err(invalid());
        }
        entries.push(DefinedName {
            name: name.to_owned(),
            expression: item.text.clone(),
            local_sheet_index: local_sheet_index.map(|index| index + 1),
            hidden: optional_bool(item, "hidden")?,
        });
    }
    Ok(entries)
}

pub(crate) struct SheetEntry<'a> {
    pub(crate) name: String,
    pub(crate) id: u32,
    pub(crate) target: &'a str,
    pub(crate) visibility: &'a str,
}

pub(crate) fn sheet_entries<'a>(
    root: &'a Node,
    types: &BTreeMap<String, String>,
    relations: &'a BTreeMap<String, Relation>,
) -> Result<Vec<SheetEntry<'a>>, Error> {
    if !root.is(MAIN, "workbook") {
        return Err(unsupported(
            "Only Transitional XLSX namespaces are supported",
        ));
    }
    let sheet_nodes = root.child("sheets")?.ok_or_else(invalid)?;
    only(sheet_nodes, &["sheet"])?;
    if sheet_nodes.children.is_empty() || sheet_nodes.children.len() > MAX_SHEETS {
        return Err(budget());
    }
    let mut sheets = Vec::new();
    let mut names = HashSet::new();
    let mut targets = HashSet::new();
    let mut ids = HashSet::new();
    for n in &sheet_nodes.children {
        if !n.children.is_empty() {
            return Err(invalid());
        }
        let name = decode_xstring(n.required("name")?)?;
        if name.is_empty() || !names.insert(name.to_lowercase()) {
            return Err(invalid());
        }
        let id = n
            .required("sheetId")?
            .parse::<u32>()
            .map_err(|_| invalid())?;
        if id == 0 || !ids.insert(id) {
            return Err(invalid());
        }
        let rel_id = n
            .attrs
            .get(&(OFFICE_REL.into(), "id".into()))
            .ok_or_else(invalid)?;
        let r = relations.get(rel_id).ok_or_else(invalid)?;
        if r.kind != format!("{OFFICE_REL}/worksheet") {
            return Err(unsupported(
                "Only worksheets, not chart or macro sheets, are supported",
            ));
        }
        if !targets.insert(r.target.as_str())
            || types.get(&r.target).map(String::as_str) != Some(SHEET_TYPE)
        {
            return Err(invalid());
        }
        let visibility = n.attr("state").unwrap_or("visible");
        if !matches!(visibility, "visible" | "hidden" | "veryHidden") {
            return Err(invalid());
        }
        sheets.push(SheetEntry {
            name,
            id,
            target: &r.target,
            visibility,
        });
    }
    Ok(sheets)
}
fn selection_error(message: &str) -> Error {
    Error {
        code: "invalid_xlsx_selection",
        message: message.into(),
        exit_code: 2,
    }
}
fn apply_selection(workbook: Workbook, selection: &Selection) -> Result<Workbook, Error> {
    filter_workbook(workbook, selection, None, None)
}

fn filter_workbook(
    mut workbook: Workbook,
    selection: &Selection,
    named: Option<(&str, &[DefinedName])>,
    pagination: Option<NamedRangePagination>,
) -> Result<Workbook, Error> {
    if selection.sheet.is_none() && selection.range.is_none() && named.is_none() {
        return Ok(workbook);
    }
    let mut range = selection
        .range
        .as_ref()
        .map(|text| {
            cell_range(text).map_err(|_| {
                selection_error(
                    "Range must be an uppercase A1 cell or A1:B2 rectangle within worksheet bounds",
                )
            })
        })
        .transpose()?;
    let source_sheet_count = workbook.sheets.len();
    let source_cell_count = workbook.sheets.iter().map(|s| s.cells.len()).sum();
    let mut index = match &selection.sheet {
        None => None,
        Some(SheetSelector::Index(index)) => {
            if *index == 0 || *index > source_sheet_count {
                return Err(selection_error(
                    "Sheet index is one-based and must identify an existing worksheet",
                ));
            }
            Some(index - 1)
        }
        Some(SheetSelector::Name(name)) => Some(
            workbook
                .sheets
                .iter()
                .position(|s| s.name == *name)
                .ok_or_else(|| Error {
                    code: "xlsx_sheet_not_found",
                    message: "Requested exact worksheet name was not found".into(),
                    exit_code: 2,
                })?,
        ),
    };
    let defined_name = if let Some((name, names)) = named {
        let (target, bounds, summary) = named_range::resolve(&workbook, names, name, index)?;
        index = Some(target);
        range = Some(bounds);
        Some(summary)
    } else {
        None
    };
    if let Some(index) = index {
        workbook.sheets = workbook
            .sheets
            .into_iter()
            .enumerate()
            .filter_map(|(i, s)| (i == index).then_some(s))
            .collect();
    }
    let mut cell_page = None;
    let mut cell_pages = Vec::new();
    if let Some(range) = range {
        for sheet in &mut workbook.sheets {
            let page_bounds = if let Some(pagination) = pagination {
                let matched = sheet
                    .cells
                    .iter()
                    .filter(|c| range.contains(c.row, c.column));
                let total = matched.clone().count();
                let first = pagination.first;
                let summary = first.summary(total)?;
                let returned = if let Some(count) = pagination.pages {
                    cell_pages.push(summary);
                    for _ in 1..count {
                        let Some(offset) = cell_pages.last().and_then(|p| p.next_offset) else {
                            break;
                        };
                        cell_pages.push(NamedRangeCellPage { offset, ..first }.summary(total)?);
                    }
                    cell_pages.iter().map(|page| page.returned_cells).sum()
                } else {
                    let returned = summary.returned_cells;
                    cell_page = Some(summary);
                    returned
                };
                // Cells were sorted by row and column during validation. The
                // first and last matching coordinates bound this contiguous slice.
                let mut selected = matched
                    .skip(first.offset)
                    .take(returned)
                    .map(|cell| (cell.row, cell.column));
                selected
                    .next()
                    .map(|first| (first, selected.last().unwrap_or(first)))
            } else {
                None
            };
            let coordinate_is_returned = |row, column| {
                range.contains(row, column)
                    && (pagination.is_none()
                        || page_bounds
                            .is_some_and(|(first, last)| (first..=last).contains(&(row, column))))
            };
            let mut anchors = HashSet::new();
            for cell in &sheet.cells {
                let (row, column) = match cell.formula_metadata {
                    Some(FormulaMetadata::SharedFollower {
                        anchor_row,
                        anchor_column,
                        ..
                    })
                    | Some(FormulaMetadata::ArrayMember {
                        anchor_row,
                        anchor_column,
                    }) => (anchor_row, anchor_column),
                    _ => continue,
                };
                if coordinate_is_returned(cell.row, cell.column)
                    && !coordinate_is_returned(row, column)
                {
                    anchors.insert((row, column));
                }
            }
            // Original sheet validation already established every anchor. Include
            // formula context only: never copy out-of-range cached cell values.
            if !anchors.is_empty() {
                for cell in &sheet.cells {
                    if anchors.contains(&(cell.row, cell.column)) {
                        sheet.formula_anchors.push(FormulaAnchorContext {
                            row: cell.row,
                            column: cell.column,
                            formula: cell.formula.clone().ok_or_else(invalid)?,
                            formula_metadata: cell.formula_metadata.clone().ok_or_else(invalid)?,
                            outside_selected_range: !range.contains(cell.row, cell.column),
                        });
                    }
                }
            }
            if sheet.formula_anchors.len() != anchors.len() {
                return Err(invalid());
            }
            sheet
                .cells
                .retain(|cell| coordinate_is_returned(cell.row, cell.column));
        }
    }
    workbook.selection = Some(SelectionSummary {
        requested_sheet: selection.sheet.clone(),
        defined_name,
        cell_page,
        cell_pages,
        range,
        source_sheet_count,
        source_cell_count,
        returned_sheet_count: workbook.sheets.len(),
        returned_cell_count: workbook.sheets.iter().map(|s| s.cells.len()).sum(),
        formula_anchor_count: workbook
            .sheets
            .iter()
            .map(|s| s.formula_anchors.len())
            .sum(),
        parsing_scope: "entire_workbook",
        metadata_scope: "entire_selected_sheets_and_workbook_number_formats",
    });
    Ok(workbook)
}
/// Extract an admitted UTF-8 Transitional XLSX subset using the confined handle.
pub fn extract(policy: &Policy, path: &Path) -> ExtractionReport {
    extract_selected(policy, path, &Selection::default())
}
/// Parse the entire workbook under unchanged budgets, then filter returned cells.
/// Selection is not a privacy boundary: metadata and formula context may refer outside it.
pub fn extract_selected(policy: &Policy, path: &Path, selection: &Selection) -> ExtractionReport {
    extract_selected_opened(policy, path, selection, policy.open(path))
}

/// Surface compatibility omissions as report losses and downgrade fidelity.
/// Shared by the XLSX/DOCX/PPTX extractors so the three formats cannot drift.
pub(crate) fn apply_compatibility_losses(
    report: &mut Report,
    log: OmissionLog,
    compat: OoxmlCompatibility,
) {
    let losses = log.into_diagnostics();
    if losses.is_empty() {
        return;
    }
    report.fidelity = "lossy_partial_content";
    report.warnings.push(Diagnostic {
        code: LOSS_COMPATIBILITY_POLICY.to_owned(),
        message: format!(
            "OOXML 兼容策略为 {}：只省略已声明且不含正文文本的元数据/扩展结构与惰性外部关系；所有省略项见 losses。结果为部分内容，不是完整文档还原。安全策略（容器元数据、宏、VBA、路径越界、预算）未放宽。",
            compat.as_str()
        ),
    });
    report.losses.extend(losses);
}

/// Resolve a single static local defined name, then apply the same sparse range filter.
/// The input digest identifies the exact bounded bytes passed to the XLSX decoder.
pub fn extract_named_range(
    policy: &Policy,
    path: &Path,
    name: &str,
    sheet: Option<SheetSelector>,
    expected_sha256: Option<&str>,
) -> ExtractionReport {
    extract_named_range_with_page(policy, path, name, sheet, expected_sha256, None)
}

/// Filter output after whole-package validation. Every page uses the same input checks.
pub fn extract_named_range_with_page(
    policy: &Policy,
    path: &Path,
    name: &str,
    sheet: Option<SheetSelector>,
    expected_sha256: Option<&str>,
    page: Option<NamedRangeCellPage>,
) -> ExtractionReport {
    extract_named_range_paginated(
        policy,
        path,
        name,
        sheet,
        expected_sha256,
        page.map(|first| NamedRangePagination { first, pages: None }),
    )
}

/// Return consecutive pages from one validated workbook snapshot.
pub fn extract_named_range_with_pages(
    policy: &Policy,
    path: &Path,
    name: &str,
    sheet: Option<SheetSelector>,
    expected_sha256: Option<&str>,
    first: NamedRangeCellPage,
    pages: usize,
) -> ExtractionReport {
    extract_named_range_paginated(
        policy,
        path,
        name,
        sheet,
        expected_sha256,
        Some(NamedRangePagination {
            first,
            pages: Some(pages),
        }),
    )
}

fn extract_named_range_paginated(
    policy: &Policy,
    path: &Path,
    name: &str,
    sheet: Option<SheetSelector>,
    expected_sha256: Option<&str>,
    pagination: Option<NamedRangePagination>,
) -> ExtractionReport {
    let file = pagination
        .map(NamedRangePagination::validate)
        .transpose()
        .and_then(|_| {
            expected_sha256
                .map(crate::validate_expected_sha256)
                .transpose()
        })
        .and_then(|_| policy.open(path));
    extract_opened_with_filter(
        policy,
        path,
        &Selection { sheet, range: None },
        Some(name),
        expected_sha256,
        pagination,
        file,
    )
}

pub(crate) fn extract_selected_opened(
    policy: &Policy,
    path: &Path,
    selection: &Selection,
    file: Result<std::fs::File, Error>,
) -> ExtractionReport {
    extract_opened_with_filter(policy, path, selection, None, None, None, file)
}

fn extract_opened_with_filter(
    policy: &Policy,
    path: &Path,
    selection: &Selection,
    name: Option<&str>,
    expected_sha256: Option<&str>,
    pagination: Option<NamedRangePagination>,
    file: Result<std::fs::File, Error>,
) -> ExtractionReport {
    let start = Instant::now();
    let mut report = Report::new(path);
    report.engine = "fileforge-xlsx-subset";
    let mut options = policy.ooxml_options();
    if name.is_some() {
        // The explicit reader validates this collection. Default extraction
        // still applies its existing omission policy to name metadata.
        options.preserve_names = &["definedNames"];
    }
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
        match name {
            Some(name) => {
                if name.len() > MAX_DEFINED_NAME_BYTES {
                    return Err(budget());
                }
                if name.trim().is_empty() {
                    return Err(selection_error("Requested defined name must not be blank"));
                }
                let digest = crate::sha256_bytes(&bytes);
                report.input.size_bytes = Some(bytes.len() as u64);
                report.input.bytes_hashed = report.input.size_bytes;
                if let Some(expected) = expected_sha256 {
                    crate::check_expected_sha256(expected, &digest)?;
                }
                report.input.sha256 = Some(digest);
                let (workbook, definitions) = parse_workbook(&bytes, &options, &mut log, true)?;
                filter_workbook(workbook, selection, Some((name, &definitions)), pagination)
            }
            None => apply_selection(parse_with_options(&bytes, &options, &mut log)?, selection),
        }
    })();
    let workbook = match result {
        Ok(workbook) => {
            report.input.detected_format = Some(Format::OoxmlSpreadsheet);
            report.input.evidence = Some("bounded_transitional_xlsx_subset_parse");
            report.fidelity = "structured_data_only";
            apply_compatibility_losses(&mut report, log, options.compatibility);
            if workbook.sheets.iter().any(|sheet| {
                !sheet.formula_anchors.is_empty()
                    || !sheet.array_formulas.is_empty()
                    || sheet
                        .cells
                        .iter()
                        .any(|cell| cell.formula.is_some() || cell.formula_metadata.is_some())
            }) {
                report.warnings.push(Diagnostic {
                    code: "xlsx_formula_caches".into(),
                    message: "Selected output contains formulas or formula context. Values are producer-stored caches, may be absent or stale, and are never recalculated or verified against formula expressions.".into(),
                });
            }
            if workbook
                .sheets
                .iter()
                .any(|sheet| sheet.visibility != "visible")
            {
                report.warnings.push(Diagnostic {
                    code: "xlsx_hidden_sheets".into(),
                    message: "Selected output includes hidden/veryHidden worksheets, which may expose cells normally absent from the visible workbook.".into(),
                });
            }
            if workbook.selection.is_some() {
                report.notices.push(Diagnostic { code:"xlsx_selection".into(),message:"Selection filters sparse cell results after the entire workbook is parsed under unchanged budgets. Sheet metadata and formula-only anchor context may refer outside the range; selection is not a privacy boundary. Empty selected areas return zero cells, not filled blanks.".into() });
            }
            report.notices.push(Diagnostic { code:"xlsx_subset".into(),message:"Stored cell data only. Formula caches may be absent or stale; formulas are not evaluated or expanded. Shared followers and array members are identified by formula_metadata; absent array cells are not materialized. Merged ranges are metadata only; cells are not filled or altered. Number-format metadata is declared only, not effective: inheritance and locale are unresolved. Other styles, rich-text formatting, charts, images, tables and print layout are not reproduced. Numbers and dates preserve stored lexical values, not displayed formatting.".into() });
            Some(workbook)
        }
        Err(e) => {
            report.status = "failed";
            report.exit_code = e.exit_code;
            report.diagnostics.push(Diagnostic {
                code: e.code.into(),
                message: e.message,
            });
            // Keep omissions visible even on failure: they explain which
            // declared structures the compatibility policy had already removed.
            report.losses.extend(log.into_diagnostics());
            None
        }
    };
    report.duration_ms = start.elapsed().as_millis();
    ExtractionReport { report, workbook }
}

pub(crate) struct ContentTypes {
    pub(crate) overrides: BTreeMap<String, String>,
    pub(crate) defaults: BTreeMap<String, String>,
}
impl ContentTypes {
    pub(crate) fn parse(n: &Node) -> Result<Self, Error> {
        let overrides = content_types(n)?;
        let mut defaults = BTreeMap::new();
        for child in &n.children {
            if child.name == "Default" {
                let ext = child.required("Extension")?;
                if ext.is_empty() || !ext.bytes().all(|c| c.is_ascii_alphanumeric()) {
                    return Err(invalid());
                }
                let content_type = child.required("ContentType")?;
                if defaults
                    .insert(ext.to_ascii_lowercase(), content_type.into())
                    .is_some()
                {
                    return Err(invalid());
                }
            }
        }
        Ok(Self {
            overrides,
            defaults,
        })
    }
    pub(crate) fn declared(&self, part: &str) -> Option<&str> {
        self.overrides.get(part).map(String::as_str).or_else(|| {
            let extension = part
                .rsplit('/')
                .next()?
                .rsplit_once('.')?
                .1
                .to_ascii_lowercase();
            self.defaults.get(&extension).map(String::as_str)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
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
    fn fixture(cells: &str) -> Vec<(String, String)> {
        vec![
            (
                "[Content_Types].xml".into(),
                format!(
                    r#"<Types xmlns="{TYPES}"><Override PartName="/xl/workbook.xml" ContentType="{BOOK_TYPE}"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="{SHEET_TYPE}"/></Types>"#
                ),
            ),
            (
                "_rels/.rels".into(),
                format!(
                    r#"<Relationships xmlns="{REL}"><Relationship Id="book" Type="{OFFICE_REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#
                ),
            ),
            (
                "xl/workbook.xml".into(),
                format!(
                    r#"<workbook xmlns="{MAIN}" xmlns:r="{OFFICE_REL}"><workbookPr date1904="1"/><sheets><sheet name="雪" sheetId="1" state="hidden" r:id="sheet"/></sheets></workbook>"#
                ),
            ),
            (
                "xl/_rels/workbook.xml.rels".into(),
                format!(
                    r#"<Relationships xmlns="{REL}"><Relationship Id="sheet" Type="{OFFICE_REL}/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#
                ),
            ),
            (
                "xl/worksheets/sheet1.xml".into(),
                format!(
                    r#"<worksheet xmlns="{MAIN}"><dimension ref="A1:XFD1048576"/><sheetData>{cells}</sheetData></worksheet>"#
                ),
            ),
        ]
    }
    fn parse_cells(cells: &str) -> Result<Workbook, Error> {
        parse(&archive(&fixture(cells), false))
    }
    #[test]
    fn stored_and_deflated_sparse_types_and_formulas() {
        let cells = r#"<row r="1"><c r="A1" t="inlineStr"><is><t>雪 &amp; ice</t></is></c><c r="B1" t="b"><v>1</v></c><c r="C1"><f>1+2</f><v>3</v></c><c r="D1"><f>2+2</f></c><c r="E1" t="str"><f>""</f><v></v></c><c r="F1" t="e"><v>#DIV/0!</v></c></row><row r="1048576"><c r="XFD1048576" s="0"><v>001.00</v></c></row>"#;
        for deflated in [false, true] {
            let book = parse(&archive(&fixture(cells), deflated)).unwrap();
            assert_eq!(book.date_system, "1904");
            assert_eq!(book.sheets[0].visibility, "hidden");
            let c = &book.sheets[0].cells;
            assert_eq!(c.len(), 7);
            assert_eq!(c[0].value, Some(Value::String("雪 & ice".into())));
            assert_eq!(c[2].formula.as_deref(), Some("1+2"));
            assert_eq!(c[3].value, None);
            assert_eq!(c[4].value, Some(Value::String("".into())));
            assert_eq!((c[6].row, c[6].column), (1_048_576, 16_384));
            assert_eq!(c[6].value, Some(Value::Number("001.00".into())));
        }
    }
    #[test]
    fn empty_sheet_and_namespace_prefixes() {
        assert!(parse_cells("").unwrap().sheets[0].cells.is_empty());
        let mut p = fixture("");
        p[4].1 = format!(r#"<m:worksheet xmlns:m="{MAIN}"><m:sheetData/></m:worksheet>"#);
        assert!(parse(&archive(&p, false)).is_ok());
    }
    #[test]
    fn shared_strings_ignore_count_and_decode_escapes() {
        let mut p =
            fixture(r#"<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c></row>"#);
        p[3].1=p[3].1.replace("</Relationships>",&format!(r#"<Relationship Id="strings" Type="{OFFICE_REL}/sharedStrings" Target="sharedStrings.xml"/></Relationships>"#));
        p[0].1=p[0].1.replace("</Types>",r#"<Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/></Types>"#);
        p.push(("xl/sharedStrings.xml".into(),format!(r#"<sst xmlns="{MAIN}" uniqueCount="18446744073709551615"><si><r><t>_xD83D__xDE00_</t></r></si><si><t>_x005F_x0041_</t></si></sst>"#)));
        let b = parse(&archive(&p, true)).unwrap();
        assert_eq!(b.sheets[0].cells[0].value, Some(Value::String("😀".into())));
        assert_eq!(
            b.sheets[0].cells[1].value,
            Some(Value::String("_x0041_".into()))
        );
    }
    #[test]
    fn empty_numeric_formula_cache_is_absent_not_zero() {
        let b = parse_cells(r#"<row r="1"><c r="A1"><f>1+1</f><v/></c><c r="B1"><v/></c></row>"#)
            .unwrap();
        assert_eq!(b.sheets[0].cells[0].formula.as_deref(), Some("1+1"));
        assert_eq!(b.sheets[0].cells[0].value, None);
        assert_eq!(b.sheets[0].cells[1].value, None);
    }
    #[test]
    fn absent_inline_string_is_a_stored_blank_not_an_empty_string() {
        let cells = r#"<row r="1"><c r="A1" t="inlineStr" s="0"/><c r="B1" t="inlineStr"> </c><c r="C1" t="inlineStr"><is/></c><c r="D1" t="inlineStr"><is><t/></is></c><c r="F1"/></row>"#;
        for deflated in [false, true] {
            let b = parse(&archive(&fixture(cells), deflated)).unwrap();
            let c = &b.sheets[0].cells;
            assert_eq!(c.len(), 5);
            assert_eq!(c[0].value, None);
            assert_eq!(c[0].style_index, Some(0));
            assert_eq!(c[1].value, None);
            assert_eq!(c[2].value, Some(Value::String(String::new())));
            assert_eq!(c[3].value, Some(Value::String(String::new())));
            assert_eq!(c[4].value, None);
            assert_eq!((c[4].row, c[4].column), (1, 6));
            assert!(c
                .iter()
                .all(|cell| cell.formula.is_none() && cell.formula_metadata.is_none()));
        }
    }
    #[test]
    fn absent_inline_string_accepts_only_xml_whitespace() {
        for text in ["", " ", "\t", "\r", "\n", " \t\r\n", "&#x9;&#xA;&#xD;"] {
            let cells = format!(r#"<row r="1"><c r="A1" t="inlineStr">{text}</c></row>"#);
            assert_eq!(parse_cells(&cells).unwrap().sheets[0].cells[0].value, None);
        }
        for text in [
            "\u{00a0}",
            "\u{0085}",
            "\u{1680}",
            "\u{2003}",
            "\u{2028}",
            "\u{2029}",
            "\u{3000}",
            " &#160;\t",
            "<![CDATA[\u{2028}]]>",
        ] {
            let cells = format!(r#"<row r="1"><c r="A1" t="inlineStr">{text}</c></row>"#);
            assert_eq!(
                parse_cells(&cells).unwrap_err().code,
                "invalid_xlsx",
                "{text:?}"
            );
        }
        // Actual string contents, including one ordinary space, are not blank cells.
        for text in [" ", "\u{00a0}", "\u{2028}"] {
            let cells = format!(
                r#"<row r="1"><c r="A1" t="inlineStr"><is><t xml:space="preserve">{text}</t></is></c></row>"#
            );
            assert_eq!(
                parse_cells(&cells).unwrap().sheets[0].cells[0].value,
                Some(Value::String(text.into()))
            );
        }
    }
    #[test]
    fn blank_inline_strings_do_not_admit_conflicting_or_invalid_content() {
        for body in [
            "<v/>",
            "<v>1</v>",
            "<f>1+1</f>",
            "<f/>",
            r#"<f t="shared" si="1"/>"#,
            r#"<f t="array" ref="A1:B1">1+1</f>"#,
            "<is/><is/>",
            "<is/><v/>",
            "<is><t>x</t></is><f>1+1</f>",
            "unexpected text",
            "<unknown/>",
            r#"<is xmlns="urn:unexpected"/>"#,
            "<is><t><unknown/></t></is>",
        ] {
            let cells = format!(r#"<row r="1"><c r="A1" t="inlineStr">{body}</c></row>"#);
            assert!(parse_cells(&cells).is_err(), "{body}");
        }
        let too_large = format!(
            r#"<row r="1"><c r="A1" t="inlineStr"/><c r="B1" t="inlineStr"><is><t>{}</t></is></c></row>"#,
            "x".repeat(MAX_TEXT_BYTES + 1)
        );
        assert_eq!(parse_cells(&too_large).unwrap_err().exit_code, 4);
    }
    #[test]
    fn escapes_do_not_cross_rich_text_nodes() {
        let book=parse_cells(r#"<row r="1"><c r="A1" t="inlineStr"><is><r><t>_x00</t></r><r><t>41_</t></r></is></c></row>"#).unwrap();
        assert_eq!(
            book.sheets[0].cells[0].value,
            Some(Value::String("_x0041_".into()))
        );
    }
    #[test]
    fn malformed_cells_and_unsupported_formulas_fail() {
        for cells in [
            r#"<row r="1"><c r="A1"><v>NaN</v></c></row>"#,
            r#"<row r="1"><c r="A1"/><c r="A1"/></row>"#,
            r#"<row r="1"><c r="A2"/></row>"#,
            r#"<row r="1"><c r="A1" t="s"><v>9</v></c></row>"#,
            r#"<row r="1"><c r="A1"><f t="shared" si="0">A2</f></c></row>"#,
            r#"<row r="1"><c r="XFE1"/></row>"#,
            r#"<row r="1"><c r="A0"/></row>"#,
            r#"<row r="1"><c r="A1" t="bad"/></row>"#,
            r#"<row r="1"><c r="A1"><v>1</v><v>2</v></c></row>"#,
        ] {
            assert!(parse_cells(cells).is_err(), "{cells}");
        }
    }
    #[test]
    fn relationship_target_type_duplicates_and_external_fail() {
        for (from, to) in [
            (
                "Target=\"worksheets/sheet1.xml\"",
                "Target=\"https://example.com/a\" TargetMode=\"External\"",
            ),
            (
                "Target=\"worksheets/sheet1.xml\"",
                "Target=\"../../../etc/passwd\"",
            ),
            (
                "Target=\"worksheets/sheet1.xml\"",
                "Target=\"worksheets/%73heet1.xml\"",
            ),
            ("/worksheet\"", "/chartsheet\""),
        ] {
            let mut p = fixture("");
            p[3].1 = p[3].1.replace(from, to);
            assert!(parse(&archive(&p, false)).is_err());
        }
        let mut p = fixture("");
        p[3].1=p[3].1.replace("</Relationships>",&format!(r#"<Relationship Id="sheet" Type="{OFFICE_REL}/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#));
        assert!(parse(&archive(&p, false)).is_err());
        let mut p = fixture("");
        p[0].1 = p[0].1.replace(SHEET_TYPE, BOOK_TYPE);
        assert!(parse(&archive(&p, false)).is_err());
    }
    #[test]
    fn xml_security_and_structure() {
        for s in [
            "<!DOCTYPE x [<!ENTITY a 'x'>]><x>&a;</x>",
            "<x>&undefined;</x>",
            "<x/ ><y/>",
            "<x/><y/>",
            "<x>",
            "<x a='1' a='2'/>",
            "<x>&#0;</x>",
            "<x a='&#0;'/>",
            "<x><!-- a -- b --></x>",
            "<x>\u{ffff}</x>",
            "<u:x/>",
            "<?xml version='1.0' encoding='UTF-16'?><x/>",
        ] {
            assert!(xml(s.as_bytes()).is_err(), "{s}");
        }
        let deep = format!("{}{}", "<x>".repeat(65), "</x>".repeat(65));
        assert_eq!(xml(deep.as_bytes()).unwrap_err().exit_code, 4);
        let huge = format!("<x>{}</x>", "a".repeat(MAX_TEXT_BYTES + 1));
        assert_eq!(xml(huge.as_bytes()).unwrap_err().exit_code, 4);
    }
    #[test]
    fn inflater_checks_actual_size_end_and_trailing_bytes() {
        let input = vec![b'x'; 10000];
        let mut encoder =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(&input).unwrap();
        let compressed = encoder.finish().unwrap();
        assert_eq!(inflate(&compressed, 10000).unwrap(), input);
        assert_eq!(inflate(&compressed, 9999).unwrap_err().exit_code, 4);
        let mut trailing = compressed.clone();
        trailing.extend(b"junk");
        assert!(inflate(&trailing, 10000).is_err());
        assert!(inflate(&compressed[..compressed.len() - 1], 10000).is_err());
    }
    #[test]
    fn crc_and_declared_length_mismatch_fail() {
        let mut bytes = archive(&fixture(""), false);
        let data = 30 + "[Content_Types].xml".len();
        bytes[data] ^= 1;
        assert!(parse(&bytes).is_err());
        let mut bytes = archive(&fixture(""), true);
        let first_size = u32::from_le_bytes(bytes[22..26].try_into().unwrap());
        bytes[22..26].copy_from_slice(&(first_size - 1).to_le_bytes());
        let central = bytes.windows(4).position(|p| p == b"PK\x01\x02").unwrap();
        bytes[central + 24..central + 28].copy_from_slice(&(first_size - 1).to_le_bytes());
        assert!(parse(&bytes).is_err());
    }
    #[test]
    fn retained_shared_string_expansion_is_bounded() {
        let rows = (1..=129)
            .map(|r| format!(r#"<row r="{r}"><c r="A{r}" t="s"><v>0</v></c></row>"#))
            .collect::<String>();
        let mut p = fixture(&rows);
        p[3].1=p[3].1.replace("</Relationships>",&format!(r#"<Relationship Id="strings" Type="{OFFICE_REL}/sharedStrings" Target="sharedStrings.xml"/></Relationships>"#));
        p[0].1=p[0].1.replace("</Types>",r#"<Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/></Types>"#);
        p.push((
            "xl/sharedStrings.xml".into(),
            format!(
                r#"<sst xmlns="{MAIN}"><si><t>{}</t></si></sst>"#,
                "x".repeat(MAX_TEXT_BYTES)
            ),
        ));
        assert_eq!(parse(&archive(&p, true)).unwrap_err().exit_code, 4);
    }
    #[test]
    fn part_and_input_budgets_and_xml_counters() {
        assert_eq!(
            parse(&vec![0; MAX_INPUT_BYTES as usize + 1])
                .unwrap_err()
                .exit_code,
            4
        );
        let attrs = (0..33).map(|i| format!(" a{i}='x'")).collect::<String>();
        assert_eq!(
            xml(format!("<x{attrs}/>").as_bytes())
                .unwrap_err()
                .exit_code,
            4
        );
        let nodes = format!("<x>{}</x>", "<n/>".repeat(100_000));
        assert_eq!(xml(nodes.as_bytes()).unwrap_err().exit_code, 4);
        let data = vec![b'a'; MAX_PART_BYTES + 1];
        let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        e.write_all(&data).unwrap();
        assert_eq!(
            inflate(&e.finish().unwrap(), MAX_PART_BYTES)
                .unwrap_err()
                .exit_code,
            4
        );
    }
    #[test]
    fn inherited_namespace_amplification_is_bounded() {
        let text = format!(
            "<x xmlns='{}'>{}</x>",
            "u".repeat(64 * 1024),
            "<a/>".repeat(130)
        );
        assert_eq!(xml(text.as_bytes()).unwrap_err().exit_code, 4);
    }
    #[test]
    fn cdata_and_text_normalize_xml_line_endings() {
        let ordinary = xml(b"<x>a\r\nb\rc</x>").unwrap();
        let cdata = xml(b"<x><![CDATA[a\r\nb\rc]]></x>").unwrap();
        assert_eq!(ordinary.text, "a\nb\nc");
        assert_eq!(cdata.text, ordinary.text);
        // Character references denote the referenced character, not a source line ending.
        assert_eq!(xml(b"<x>a&#13;b</x>").unwrap().text, "a\rb");
    }
    #[test]
    fn shared_followers_resolve_after_anchor_order_without_expansion() {
        let b=parse_cells(r#"<row r="2"><c r="B2"><f t="shared" si="7"/><v>4</v></c></row><row r="1"><c r="B1"><f t="shared" si="7" ref="B1:B3">A1*2</f><v>2</v></c></row><row r="3"><c r="B3"><f t="shared" si="7"/></c></row>"#).unwrap();
        let c = &b.sheets[0].cells;
        assert_eq!(c[0].formula.as_deref(), Some("A1*2"));
        assert_eq!(c[1].formula, None);
        assert_eq!(c[1].value, Some(Value::Number("4".into())));
        assert_eq!(
            c[1].formula_metadata,
            Some(FormulaMetadata::SharedFollower {
                shared_index: 7,
                anchor_row: 1,
                anchor_column: 2,
                anchor_precedes_follower: false,
            })
        );
        assert_eq!(c[2].value, None);
        assert!(matches!(
            c[2].formula_metadata,
            Some(FormulaMetadata::SharedFollower {
                anchor_precedes_follower: true,
                ..
            })
        ));
        assert_eq!(c.len(), 3);
    }
    #[test]
    fn shared_groups_reject_missing_duplicate_outside_and_malformed() {
        for content in [
            r#"<row r="1"><c r="A1"><f t="shared" si="1"/></c></row>"#,
            r#"<row r="1"><c r="A1"><f t="shared" si="1" ref="A1:B1">1</f></c><c r="B1"><f t="shared" si="1" ref="A1:B1">2</f></c></row>"#,
            r#"<row r="1"><c r="A1"><f t="shared" si="1" ref="A1">1</f></c><c r="B1"><f t="shared" si="1"/></c></row>"#,
            r#"<row r="1"><c r="A1"><f t="shared" ref="A1">1</f></c></row>"#,
            r#"<row r="1"><c r="A1"><f t="shared" si="1" ref="B2:A1">1</f></c></row>"#,
            r#"<row r="1"><c r="A1"><f t="shared" si="1" ref="A1:B1"/></c></row>"#,
            r#"<row r="1"><c r="A1" t="inlineStr"><f t="shared" si="1"/><is><t>x</t></is></c></row>"#,
            r#"<row r="1"><c r="A1"><f t="shared" si="4294967296" ref="A1">1</f></c></row>"#,
        ] {
            assert!(parse_cells(content).is_err(), "{content}");
        }
    }
    #[test]
    fn array_ranges_mark_cached_members_without_filling_missing_cells() {
        let b=parse_cells(r#"<row r="1"><c r="A1"><f t="array" ref="A1:XFD1048576">ROW(A1:A10)</f><v>1</v></c><c r="B1"><v>2</v></c></row><row r="1048576"><c r="XFD1048576"/></row>"#).unwrap();
        let s = &b.sheets[0];
        assert_eq!(s.cells.len(), 3);
        assert_eq!(s.array_formulas.len(), 1);
        assert_eq!(s.array_formulas[0].range.end_row, 1_048_576);
        assert_eq!(s.cells[1].formula, None);
        assert_eq!(
            s.cells[1].formula_metadata,
            Some(FormulaMetadata::ArrayMember {
                anchor_row: 1,
                anchor_column: 1
            })
        );
        assert_eq!(s.cells[2].formula_metadata, s.cells[1].formula_metadata);
    }
    #[test]
    fn array_conflicts_and_data_tables_fail() {
        for content in [
            r#"<row r="1"><c r="B1"><f t="array" ref="A1:B1">1</f></c></row>"#,
            r#"<row r="1"><c r="A1"><f t="array" ref="A1:B1">1</f></c><c r="B1"><f t="array" ref="B1:C1">2</f></c></row>"#,
            r#"<row r="1"><c r="A1"><f t="array" ref="A1:B1">1</f></c><c r="B1"><f>2</f></c></row>"#,
            r#"<row r="1"><c r="A1"><f t="array" ref="A1:B1">1</f></c><c r="B1"><f t="shared" si="1" ref="B1">2</f></c></row>"#,
            r#"<row r="1"><c r="A1"><f t="array" si="1" ref="A1">1</f></c></row>"#,
            r#"<row r="1"><c r="A1"><f t="array" ref="A1"/></c></row>"#,
            r#"<row r="1"><c r="A1"><f t="dataTable" ref="A1:B2"/></c></row>"#,
        ] {
            assert!(parse_cells(content).is_err(), "{content}");
        }
    }
    #[test]
    fn formula_group_budgets() {
        let shared = (1..=MAX_SHARED_FORMULA_GROUPS + 1)
            .map(|r| {
                format!(
                    r#"<row r="{r}"><c r="A{r}"><f t="shared" si="{r}" ref="A{r}">1</f></c></row>"#
                )
            })
            .collect::<String>();
        assert_eq!(parse_cells(&shared).unwrap_err().exit_code, 4);
        let arrays = (1..=MAX_ARRAY_FORMULAS + 1)
            .map(|r| format!(r#"<row r="{r}"><c r="A{r}"><f t="array" ref="A{r}">1</f></c></row>"#))
            .collect::<String>();
        assert_eq!(parse_cells(&arrays).unwrap_err().exit_code, 4);
    }
    #[test]
    fn same_shared_index_is_scoped_to_each_sheet() {
        let mut p = fixture(
            r#"<row r="1"><c r="A1"><f t="shared" si="0" ref="A1:B1">1</f></c><c r="B1"><f t="shared" si="0"/></c></row>"#,
        );
        p[0].1=p[0].1.replace("</Types>",&format!(r#"<Override PartName="/xl/worksheets/sheet2.xml" ContentType="{SHEET_TYPE}"/></Types>"#));
        p[2].1 = p[2].1.replace(
            "</sheets>",
            r#"<sheet name="second" sheetId="2" r:id="sheet2"/></sheets>"#,
        );
        p[3].1=p[3].1.replace("</Relationships>",&format!(r#"<Relationship Id="sheet2" Type="{OFFICE_REL}/worksheet" Target="worksheets/sheet2.xml"/></Relationships>"#));
        p.push(("xl/worksheets/sheet2.xml".into(),format!(r#"<worksheet xmlns="{MAIN}"><sheetData><row r="1"><c r="C1"><f t="shared" si="0" ref="C1:D1">7</f></c><c r="D1"><f t="shared" si="0"/></c></row></sheetData></worksheet>"#)));
        let b = parse(&archive(&p, true)).unwrap();
        assert_eq!(
            b.sheets[1].cells[1].formula_metadata,
            Some(FormulaMetadata::SharedFollower {
                shared_index: 0,
                anchor_row: 1,
                anchor_column: 3,
                anchor_precedes_follower: true,
            })
        );
    }
    fn fixture_merges(cells: &str, merges: &str) -> Vec<u8> {
        let mut p = fixture(cells);
        p[4].1 = p[4]
            .1
            .replace("</worksheet>", &format!("{merges}</worksheet>"));
        archive(&p, true)
    }
    #[test]
    fn merge_metadata_preserves_sparse_and_subordinate_cells() {
        let b=parse(&fixture_merges(r#"<row r="1"><c r="A1" t="inlineStr"><is><t>anchor</t></is></c><c r="B1"><v>42</v></c></row>"#,r#"<mergeCells count="2"><mergeCell ref="A1:B2"/><mergeCell ref="D4:XFD1048576"/></mergeCells>"#)).unwrap();
        let s = &b.sheets[0];
        assert_eq!(s.merged_ranges.len(), 2);
        assert_eq!(s.merged_ranges[1].end_row, 1_048_576);
        assert_eq!(s.cells.len(), 2);
        assert_eq!((s.cells[1].row, s.cells[1].column), (1, 2));
        assert_eq!(s.cells[1].value, Some(Value::Number("42".into())));
        assert_eq!(s.cells[0].value, Some(Value::String("anchor".into())));
    }
    #[test]
    fn merged_range_validation_rejects_ambiguity() {
        for merges in [
            r#"<mergeCells><mergeCell ref="A1:B2"/><mergeCell ref="A1:B2"/></mergeCells>"#,
            r#"<mergeCells><mergeCell ref="A1:B2"/><mergeCell ref="B2:C3"/></mergeCells>"#,
            r#"<mergeCells><mergeCell ref="B2:C3"/><mergeCell ref="A1:D4"/></mergeCells>"#,
            r#"<mergeCells><mergeCell ref="B1:A1"/></mergeCells>"#,
            r#"<mergeCells><mergeCell ref="A2:A1"/></mergeCells>"#,
            r#"<mergeCells><mergeCell ref="A0:B1"/></mergeCells>"#,
            r#"<mergeCells><mergeCell ref="A1:XFE2"/></mergeCells>"#,
            r#"<mergeCells><mergeCell ref="A1:A1048577"/></mergeCells>"#,
            r#"<mergeCells><mergeCell ref="A1:B2:C3"/></mergeCells>"#,
            r#"<mergeCells count="2"><mergeCell ref="A1:B2"/></mergeCells>"#,
            r#"<mergeCells><mergeCell/></mergeCells>"#,
            r#"<mergeCells/><mergeCells/>"#,
            r#"<mergeCells><mergeCell ref="A1"><t>x</t></mergeCell></mergeCells>"#,
        ] {
            assert!(parse(&fixture_merges("", merges)).is_err(), "{merges}");
        }
    }
    #[test]
    fn adjacent_merges_and_empty_metadata_are_supported() {
        let b=parse(&fixture_merges("",r#"<mergeCells count="3"><mergeCell ref="A1:B2"/><mergeCell ref="C1:D2"/><mergeCell ref="A3"/></mergeCells>"#)).unwrap();
        assert_eq!(b.sheets[0].merged_ranges.len(), 3);
        assert!(b.sheets[0].cells.is_empty());
        assert!(parse(&fixture_merges("", r#"<mergeCells count="0"/>"#))
            .unwrap()
            .sheets[0]
            .merged_ranges
            .is_empty());
    }
    #[test]
    fn merged_range_count_is_bounded_before_pairwise_validation() {
        let ranges = (1..=MAX_MERGED_RANGES + 1)
            .map(|r| format!(r#"<mergeCell ref="A{r}:B{r}"/>"#))
            .collect::<String>();
        let xml = format!("<mergeCells>{ranges}</mergeCells>");
        assert_eq!(parse(&fixture_merges("", &xml)).unwrap_err().exit_code, 4);
        let ranges = (1..=MAX_MERGED_RANGES)
            .map(|r| format!(r#"<mergeCell ref="A{r}:B{r}"/>"#))
            .collect::<String>();
        let xml = format!("<mergeCells>{ranges}</mergeCells>");
        assert_eq!(
            parse(&fixture_merges("", &xml)).unwrap().sheets[0]
                .merged_ranges
                .len(),
            MAX_MERGED_RANGES
        );
    }
    fn fixture_styles(cells: &str, styles: &str) -> Vec<(String, String)> {
        let mut p = fixture(cells);
        p[0].1=p[0].1.replace("</Types>",r#"<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/></Types>"#);
        p[3].1=p[3].1.replace("</Relationships>",&format!(r#"<Relationship Id="styles" Type="{OFFICE_REL}/styles" Target="styles.xml"/></Relationships>"#));
        p.push((
            "xl/styles.xml".into(),
            format!(r#"<styleSheet xmlns="{MAIN}">{styles}</styleSheet>"#),
        ));
        p
    }
    #[test]
    fn declared_number_formats_preserve_values_and_inheritance_flags() {
        let p = fixture_styles(
            r#"<row r="1"><c r="A1" s="1"><v>001.00</v></c><c r="B1" s="2"><v>45000</v></c></row>"#,
            r#"<numFmts count="1"><numFmt numFmtId="164" formatCode="_x005F_0.00&amp;quot;"/></numFmts><cellStyleXfs count="1"><xf numFmtId="14"/></cellStyleXfs><cellXfs count="3"><xf/><xf numFmtId="164" xfId="0" applyNumberFormat="false"/><xf numFmtId="14" xfId="0" applyNumberFormat="1"/></cellXfs>"#,
        );
        let b = parse(&archive(&p, true)).unwrap();
        let m = b.number_format_metadata.as_ref().unwrap();
        assert_eq!(m.interpretation, "declared_only_not_effective");
        assert!(m.declared_codes_preserved);
        assert_eq!(m.custom_number_formats[0].code, "_0.00&quot;");
        assert_eq!(
            m.custom_number_formats[0].declared_code.as_deref(),
            Some("_x005F_0.00&quot;")
        );
        assert_eq!(m.base_style_count, 1);
        assert_eq!(m.cell_formats[0].number_format_id, None);
        assert_eq!(m.cell_formats[0].apply_number_format, None);
        assert_eq!(m.cell_formats[1].base_style_index, Some(0));
        assert_eq!(m.cell_formats[1].apply_number_format, Some(false));
        assert_eq!(
            b.sheets[0].cells[0].value,
            Some(Value::Number("001.00".into()))
        );
        assert_eq!(
            b.sheets[0].cells[1].value,
            Some(Value::Number("45000".into()))
        );
        assert_eq!(b.date_system, "1904");
    }
    #[test]
    fn absent_styles_allow_only_implicit_default() {
        assert!(
            parse_cells(r#"<row r="1"><c r="A1" s="0"><v>1</v></c></row>"#)
                .unwrap()
                .number_format_metadata
                .is_none()
        );
        assert!(parse_cells(r#"<row r="1"><c r="A1" s="1"><v>1</v></c></row>"#).is_err());
        let p = fixture_styles(r#"<row r="1"><c r="A1" s="0"/></row>"#, "");
        assert!(parse(&archive(&p, false)).is_ok());
        let mut p = fixture_styles("", "");
        p[3].1 = format!(
            r#"<Relationships xmlns="{REL}"><Relationship Id="sheet" Type="{OFFICE_REL}/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#
        );
        assert!(parse(&archive(&p, false)).is_err());
    }
    #[test]
    fn style_indices_custom_ids_and_unsupported_records_are_checked() {
        for styles in [
            r#"<numFmts><numFmt numFmtId="164" formatCode="0"/><numFmt numFmtId="164" formatCode="0.0"/></numFmts>"#,
            r#"<numFmts><numFmt numFmtId="14" formatCode="0"/></numFmts>"#,
            r#"<cellXfs><xf numFmtId="164"/></cellXfs>"#,
            r#"<cellXfs><xf xfId="0"/></cellXfs>"#,
            r#"<cellStyleXfs><xf/></cellStyleXfs><cellXfs><xf xfId="1"/></cellXfs>"#,
            r#"<cellXfs><xf applyNumberFormat="maybe"/></cellXfs>"#,
            r#"<cellXfs count="2"><xf/></cellXfs>"#,
            r#"<cellXfs><xf/></cellXfs><cellXfs><xf/></cellXfs>"#,
            r#"<extLst/>"#,
            r#"<cellXfs><xf><extLst/></xf></cellXfs>"#,
        ] {
            assert!(
                parse(&archive(&fixture_styles("", styles), false)).is_err(),
                "{styles}"
            );
        }
        let p = fixture_styles(
            r#"<row r="1"><c r="A1" s="1"/></row>"#,
            r#"<cellXfs><xf numFmtId="0"/></cellXfs>"#,
        );
        assert!(parse(&archive(&p, false)).is_err());
        let mut p = fixture_styles("", "");
        p[0].1 = p[0].1.replace(
            "spreadsheetml.styles+xml",
            "spreadsheetml.sharedStrings+xml",
        );
        assert!(parse(&archive(&p, false)).is_err());
        let mut p = fixture_styles("", "");
        p[3].1=p[3].1.replace("</Relationships>",&format!(r#"<Relationship Id="styles2" Type="{OFFICE_REL}/styles" Target="styles.xml"/></Relationships>"#));
        assert!(parse(&archive(&p, false)).is_err());
    }
    #[test]
    fn style_record_caps_use_actual_counts_not_allocating_hints() {
        let xfs = format!(
            "<cellXfs>{}</cellXfs>",
            "<xf/>".repeat(MAX_CELL_FORMATS + 1)
        );
        assert_eq!(
            parse(&archive(&fixture_styles("", &xfs), true))
                .unwrap_err()
                .exit_code,
            4
        );
        let base = format!(
            "<cellStyleXfs>{}</cellStyleXfs>",
            "<xf/>".repeat(MAX_CELL_FORMATS + 1)
        );
        assert_eq!(
            parse(&archive(&fixture_styles("", &base), true))
                .unwrap_err()
                .exit_code,
            4
        );
        let formats = (0..MAX_CUSTOM_NUMBER_FORMATS + 1)
            .map(|i| format!(r#"<numFmt numFmtId="{}" formatCode="0"/>"#, 164 + i))
            .collect::<String>();
        let formats = format!("<numFmts>{formats}</numFmts>");
        assert_eq!(
            parse(&archive(&fixture_styles("", &formats), true))
                .unwrap_err()
                .exit_code,
            4
        );
        let p = fixture_styles(
            "",
            r#"<cellXfs count="18446744073709551615"><xf/></cellXfs>"#,
        );
        assert!(parse(&archive(&p, false)).is_err());
    }
    fn two_sheet_fixture(second_cells: &str) -> Vec<u8> {
        let mut p = fixture(r#"<row r="1"><c r="A1"><v>1</v></c><c r="C1"><v>3</v></c></row>"#);
        p[0].1=p[0].1.replace("</Types>",&format!(r#"<Override PartName="/xl/worksheets/sheet2.xml" ContentType="{SHEET_TYPE}"/></Types>"#));
        p[2].1 = p[2].1.replace(
            "</sheets>",
            r#"<sheet name="Second 雪" sheetId="2" state="veryHidden" r:id="sheet2"/></sheets>"#,
        );
        p[3].1=p[3].1.replace("</Relationships>",&format!(r#"<Relationship Id="sheet2" Type="{OFFICE_REL}/worksheet" Target="worksheets/sheet2.xml"/></Relationships>"#));
        p.push((
            "xl/worksheets/sheet2.xml".into(),
            format!(
                r#"<worksheet xmlns="{MAIN}"><sheetData>{second_cells}</sheetData></worksheet>"#
            ),
        ));
        archive(&p, true)
    }
    #[test]
    fn select_exact_sheet_name_or_one_based_index() {
        let bytes = two_sheet_fixture(r#"<row r="2"><c r="B2"><v>22</v></c></row>"#);
        for selector in [
            SheetSelector::Name("Second 雪".into()),
            SheetSelector::Index(2),
        ] {
            let b = apply_selection(
                parse(&bytes).unwrap(),
                &Selection {
                    sheet: Some(selector),
                    range: None,
                },
            )
            .unwrap();
            assert_eq!(b.sheets.len(), 1);
            assert_eq!(b.sheets[0].name, "Second 雪");
            assert_eq!(b.sheets[0].visibility, "veryHidden");
            assert_eq!(b.sheets[0].cells[0].row, 2);
            let selection = b.selection.unwrap();
            assert_eq!(selection.source_sheet_count, 2);
            assert_eq!(selection.source_cell_count, 3);
            assert_eq!(selection.returned_cell_count, 1);
        }
        for selector in [
            SheetSelector::Name("second 雪".into()),
            SheetSelector::Index(0),
            SheetSelector::Index(3),
        ] {
            assert_eq!(
                apply_selection(
                    parse(&bytes).unwrap(),
                    &Selection {
                        sheet: Some(selector),
                        range: None
                    }
                )
                .unwrap_err()
                .exit_code,
                2
            );
        }
    }
    #[test]
    fn selection_sparse_range_all_sheets_and_empty_area() {
        let bytes = two_sheet_fixture(r#"<row r="2"><c r="B2"><v>22</v></c></row>"#);
        let b = apply_selection(
            parse(&bytes).unwrap(),
            &Selection {
                sheet: None,
                range: Some("B1:C2".into()),
            },
        )
        .unwrap();
        assert_eq!(b.sheets.len(), 2);
        assert_eq!(b.sheets[0].cells.len(), 1);
        assert_eq!(b.sheets[0].cells[0].column, 3);
        assert_eq!(b.sheets[1].cells[0].row, 2);
        let b = apply_selection(
            parse(&bytes).unwrap(),
            &Selection {
                sheet: None,
                range: Some("XFD1048576".into()),
            },
        )
        .unwrap();
        assert_eq!(b.sheets.len(), 2);
        assert!(b.sheets.iter().all(|s| s.cells.is_empty()));
        assert_eq!(b.selection.unwrap().returned_cell_count, 0);
        let b = apply_selection(parse(&bytes).unwrap(), &Selection::default()).unwrap();
        assert!(b.selection.is_none());
    }
    #[test]
    fn invalid_selection_ranges_are_errors_not_truncation() {
        for range in [
            "",
            "a1",
            "A:A",
            "1:2",
            "A0",
            "A1:XFE2",
            "B2:A1",
            "Sheet!A1",
            "A1:B2:C3",
            "A1:A1048577",
            " A1",
        ] {
            let b = parse_cells("").unwrap();
            let e = apply_selection(
                b,
                &Selection {
                    sheet: None,
                    range: Some(range.into()),
                },
            )
            .unwrap_err();
            assert_eq!(e.code, "invalid_xlsx_selection");
            assert_eq!(e.exit_code, 2);
        }
    }
    #[test]
    fn selected_formula_members_have_minimal_outside_anchor_context() {
        let b=parse_cells(r#"<row r="1"><c r="A1" t="str"><f t="array" ref="A1:A3">ARRAY()</f><v>secret-cache</v></c><c r="C1"><f t="shared" si="4" ref="C1:C3">B1*2</f><v>999</v></c></row><row r="2"><c r="A2" t="str"><v>selected</v></c><c r="C2"><f t="shared" si="4"/><v>2</v></c></row><row r="3"><c r="C3"><f t="shared" si="4"/></c></row>"#).unwrap();
        let b = apply_selection(
            b,
            &Selection {
                sheet: None,
                range: Some("A2:C3".into()),
            },
        )
        .unwrap();
        let s = &b.sheets[0];
        assert_eq!(s.cells.len(), 3);
        assert_eq!(s.formula_anchors.len(), 2);
        assert_eq!(s.formula_anchors[0].formula, "ARRAY()");
        assert_eq!(s.formula_anchors[1].formula, "B1*2");
        assert!(!format!("{:?}", s.formula_anchors).contains("secret-cache"));
        assert!(!format!("{:?}", s.formula_anchors).contains("999"));
        assert!(s.formula_anchors.iter().all(|a| a.outside_selected_range));
        assert_eq!(s.array_formulas.len(), 1);
        assert_eq!(b.selection.unwrap().formula_anchor_count, 2);
    }
    #[test]
    fn selection_preserves_full_metadata_and_avoids_duplicate_anchor_context() {
        let bytes = fixture_merges(
            r#"<row r="1"><c r="A1"><f t="shared" si="0" ref="A1:A2">1</f></c></row><row r="2"><c r="A2"><f t="shared" si="0"/></c></row>"#,
            r#"<mergeCells><mergeCell ref="D4:F8"/></mergeCells>"#,
        );
        let b = apply_selection(
            parse(&bytes).unwrap(),
            &Selection {
                sheet: None,
                range: Some("A1:A2".into()),
            },
        )
        .unwrap();
        assert!(b.sheets[0].formula_anchors.is_empty());
        assert_eq!(b.sheets[0].merged_ranges.len(), 1);
        assert_eq!(b.sheets[0].merged_ranges[0].start_column, 4);
    }
    #[test]
    fn selection_does_not_bypass_other_sheet_validation_or_input_budget() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("bad.xlsx"),
            two_sheet_fixture(r#"<row r="1"><c r="A1"><f t="shared" si="4"/></c></row>"#),
        )
        .unwrap();
        std::fs::write(
            dir.path().join("large.xlsx"),
            vec![0; MAX_INPUT_BYTES as usize + 1],
        )
        .unwrap();
        let policy = Policy::new(dir.path(), MAX_INPUT_BYTES * 2).unwrap();
        let selection = Selection {
            sheet: Some(SheetSelector::Index(1)),
            range: Some("A1".into()),
        };
        let bad = extract_selected(&policy, Path::new("bad.xlsx"), &selection);
        assert!(bad.workbook.is_none());
        assert_eq!(bad.report.exit_code, 2);
        let large = extract_selected(&policy, Path::new("large.xlsx"), &selection);
        assert!(large.workbook.is_none());
        assert_eq!(large.report.exit_code, 4);
    }
    #[test]
    fn cell_structural_whitespace_is_xml_only_for_every_value_type() {
        let cases = [
            r#"<c r="A1">BODY</c>"#,
            r#"<c r="A1">BODY<v>1</v></c>"#,
            r#"<c r="A1" t="n">BODY<v>2</v></c>"#,
            r#"<c r="A1" t="b">BODY<v>1</v></c>"#,
            r#"<c r="A1" t="e">BODY<v>#N/A</v></c>"#,
            r#"<c r="A1" t="d">BODY<v>2026-01-01</v></c>"#,
            r#"<c r="A1" t="str">BODY<v>x</v></c>"#,
            r#"<c r="A1" t="s">BODY<v>0</v></c>"#,
            r#"<c r="A1" t="inlineStr">BODY<is><t>x</t></is></c>"#,
            r#"<c r="A1">BODY<f>1+1</f><v>2</v></c>"#,
        ];
        let strings = [String::from("shared text")];
        let parse = |source: &str| {
            let source = source.replacen("<c ", &format!(r#"<c xmlns="{MAIN}" "#), 1);
            parse_cell(&xml(source.as_bytes()).unwrap(), &strings)
        };
        for case in cases {
            let expected = parse(&case.replace("BODY", "")).unwrap();
            for whitespace in ["", " ", "\t", "\r", "\n", " \t\r\n", "&#x9;&#xA;&#xD;"] {
                let cell = parse(&case.replace("BODY", whitespace)).unwrap();
                assert_eq!(cell.value, expected.value);
                assert_eq!(cell.formula, expected.formula);
            }
            for text in [
                "\u{00a0}",
                "\u{2028}",
                "&#160;",
                "&#x2028;",
                "<![CDATA[\u{00a0}]]>",
                " \u{2028}\t",
            ] {
                assert_eq!(
                    parse(&case.replace("BODY", text)).unwrap_err().code,
                    "invalid_xlsx",
                    "{case} {text:?}"
                );
            }
        }
    }
    #[test]
    fn string_wrappers_reject_structural_text_but_preserve_literals_and_whitelists() {
        for name in ["is", "si"] {
            for body in ["BODY<t>x</t>", "<r>BODY<t>x</t></r>", "BODY"] {
                for text in ["\u{00a0}", "\u{2028}", "&#160;", "<![CDATA[\u{2028}]]>"] {
                    let source = format!(
                        r#"<{name} xmlns="{MAIN}">{}</{name}>"#,
                        body.replace("BODY", text)
                    );
                    assert_eq!(
                        rich_text(&xml(source.as_bytes()).unwrap())
                            .unwrap_err()
                            .code,
                        "invalid_xlsx"
                    );
                }
                for space in [" ", "\t\r\n", "&#x9;&#xA;&#xD;"] {
                    let source = format!(
                        r#"<{name} xmlns="{MAIN}">{}</{name}>"#,
                        body.replace("BODY", space)
                    );
                    assert_eq!(
                        rich_text(&xml(source.as_bytes()).unwrap()).unwrap(),
                        if body == "BODY" { "" } else { "x" }
                    );
                }
            }
            for text in ["", " ", "\u{00a0}", "\u{2028}", "雪\u{00a0}😀"] {
                for content in [
                    format!(r#"<t xml:space="preserve">{text}</t>"#),
                    format!(r#"<r><rPr><b/></rPr><t xml:space="preserve">{text}</t></r>"#),
                ] {
                    let source = format!(r#"<{name} xmlns="{MAIN}">{content}</{name}>"#);
                    assert_eq!(rich_text(&xml(source.as_bytes()).unwrap()).unwrap(), text);
                }
            }
            for unsupported in [
                r#"<rPh sb="0" eb="1"><t>x</t></rPh>"#,
                r#"<phoneticPr fontId="0"/>"#,
                "<extLst/>",
            ] {
                let source = format!(r#"<{name} xmlns="{MAIN}">{unsupported}</{name}>"#);
                assert_eq!(
                    rich_text(&xml(source.as_bytes()).unwrap())
                        .unwrap_err()
                        .code,
                    "unsupported_xlsx"
                );
            }
        }
        // Scalar cached text and formula text are content, not structural spacing.
        let text = " \u{00a0}\u{2028}";
        let source = format!(r#"<c xmlns="{MAIN}" r="A1" t="str"><f>{text}</f><v>{text}</v></c>"#);
        let cell = parse_cell(&xml(source.as_bytes()).unwrap(), &[]).unwrap();
        assert_eq!(cell.formula.as_deref(), Some(text));
        assert_eq!(cell.value, Some(Value::String(text.into())));
    }
    #[test]
    fn xstring_escapes() {
        assert_eq!(decode_xstring("a_x0041__x000D_b").unwrap(), "aA\rb");
        assert!(decode_xstring("_xD800_").is_err());
    }
    #[test]
    fn policy_handle_and_all_or_error_report() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("ok.xlsx"), archive(&fixture(""), false)).unwrap();
        std::fs::write(dir.path().join("bad.xlsx"), b"not zip").unwrap();
        let policy = Policy::new(dir.path(), MAX_INPUT_BYTES).unwrap();
        assert_eq!(extract(&policy, Path::new("ok.xlsx")).report.exit_code, 0);
        let bad = extract(&policy, Path::new("bad.xlsx"));
        assert!(bad.workbook.is_none());
        assert_ne!(bad.report.exit_code, 0);
    }
}
