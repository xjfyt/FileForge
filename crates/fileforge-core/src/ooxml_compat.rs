//! Explicit, auditable compatibility layer for real-world OOXML packages.
//!
//! FileForge's extractors intentionally implement a **strict subset**: an unknown
//! element or relationship fails the whole extraction instead of silently
//! dropping content. Real Office/WPS files, however, routinely carry metadata
//! that has nothing to do with stored body text - `mc:AlternateContent`,
//! `extLst`, `customXml`, thumbnails, drawing anchors, East-Asian typography
//! hints, external hyperlink relationships. Under the strict subset one such
//! part makes an otherwise readable document fail with `unsupported_*`.
//!
//! This module adds a second, **explicitly requested** admission mode. It never
//! guesses and never silently drops text:
//!
//! * Only a finite, documented allowlist of *omittable markup names* is removed,
//!   and only when the element's whole subtree carries no non-whitespace text.
//!   Anything that could contain body text stays in place and still fails.
//! * Every removal is counted and surfaced in the report's `losses` array, and
//!   `fidelity` is downgraded. A successful result therefore states what it
//!   omitted rather than pretending to be complete.
//! * Security decisions are untouched: ZIP metadata inspection, CRC checks,
//!   macro/VBA rejection, path jails, XML depth/node budgets and content-type
//!   checks still run on the original package before any normalization.
//! * Normalization rewrites **in-memory XML parts only**. The source file, the
//!   ZIP container and every binary part stay byte-identical.
//!
//! The approach mirrors MiWork's `anydoc` package layering (bounded archive
//! admission + required-part checks + explicit extension handling) and its
//! `ooxml_zip` package-rewrite idea, but keeps FileForge's fail-closed contract:
//! we choose "omit and declare", never "guess and succeed".

use crate::{xlsx, Diagnostic};
use std::collections::BTreeMap;

/// Admission policy for a single OOXML extraction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OoxmlCompatibility {
    /// Historical behaviour: any out-of-subset structure fails the extraction.
    #[default]
    Strict,
    /// Admit packages whose only out-of-subset structures are declared omittable
    /// metadata. Report every omission; never fetch external targets.
    Lossy,
}

impl OoxmlCompatibility {
    pub fn is_lossy(self) -> bool {
        self == Self::Lossy
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Strict => "strict",
            Self::Lossy => "lossy",
        }
    }
}

/// Hard ceiling for a source package under the compatibility policy. The user's
/// `--max-bytes` still applies and may only lower it.
pub const MAX_COMPAT_INPUT_BYTES: u64 = 64 * 1024 * 1024;
/// Per-part / total decompressed ceilings in lossy mode. Still bounded; chosen
/// well below MiWork `anydoc`'s 128 MiB / 512 MiB conversion limits.
pub const MAX_COMPAT_PART_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_COMPAT_DECODED_BYTES: usize = 128 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct OoxmlOptions {
    pub compatibility: OoxmlCompatibility,
    /// Effective source-byte ceiling, already intersected with `--max-bytes`.
    pub max_input_bytes: u64,
    /// Local names that must survive normalization for this particular command.
    /// `docx --include-pictures` needs `w:drawing` to emit picture references;
    /// other commands are free to omit it as inert decoration.
    pub preserve_names: &'static [&'static str],
}

impl OoxmlOptions {
    /// Strict subset with the historical 4 MiB source ceiling.
    pub fn strict() -> Self {
        Self::strict_with_max(xlsx::MAX_INPUT_BYTES)
    }
    /// Strict subset whose ceiling is also bounded by the user's `--max-bytes`.
    /// The historical rule was `min(--max-bytes, 4 MiB)`; losing that
    /// intersection would silently relax the input budget in strict mode.
    pub fn strict_with_max(policy_max_bytes: u64) -> Self {
        Self {
            compatibility: OoxmlCompatibility::Strict,
            max_input_bytes: policy_max_bytes.min(xlsx::MAX_INPUT_BYTES),
            preserve_names: &[],
        }
    }
    /// Compatibility policy bounded by both `--max-bytes` and the hard ceiling.
    pub fn lossy(policy_max_bytes: u64) -> Self {
        Self {
            compatibility: OoxmlCompatibility::Lossy,
            max_input_bytes: policy_max_bytes.min(MAX_COMPAT_INPUT_BYTES),
            preserve_names: &[],
        }
    }
}

/// Diagnostic codes emitted into `report.losses`.
pub const LOSS_OMITTED_MARKUP: &str = "ooxml_omitted_markup";
pub const LOSS_OMITTED_RELATIONSHIP: &str = "ooxml_omitted_relationship";
pub const LOSS_EXTERNAL_TARGET: &str = "ooxml_external_target_inert";
pub const LOSS_OMITTED_SHAPE: &str = "ooxml_omitted_shape";
pub const LOSS_OMITTED_PART: &str = "ooxml_omitted_orphan_part";
pub const LOSS_TEXTBOX_LINEARIZED: &str = "ooxml_textbox_linearized";
pub const LOSS_COMPATIBILITY_POLICY: &str = "ooxml_compatibility_policy";

/// Aggregated omission ledger. Bounded by the number of distinct keys, not by
/// the size of the input: reports stay small even for a package with 10k hints.
#[derive(Debug, Default)]
pub struct OmissionLog {
    entries: BTreeMap<&'static str, BTreeMap<String, usize>>,
    total: usize,
}

impl OmissionLog {
    pub fn record(&mut self, kind: &'static str, detail: impl Into<String>) {
        *self
            .entries
            .entry(kind)
            .or_default()
            .entry(detail.into())
            .or_insert(0) += 1;
        self.total += 1;
    }
    pub fn total(&self) -> usize {
        self.total
    }
    pub fn is_empty(&self) -> bool {
        self.total == 0
    }
    /// Convert to report losses. One diagnostic per kind, with a bounded,
    /// deterministic detail list so JSON size cannot grow with node count.
    pub fn into_diagnostics(self) -> Vec<Diagnostic> {
        let mut result = Vec::new();
        for (kind, details) in self.entries {
            let mut names: Vec<_> = details.into_iter().collect();
            names.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            let shown: Vec<String> = names
                .iter()
                .take(12)
                .map(|(name, count)| format!("{name}×{count}"))
                .collect();
            let suffix = if names.len() > shown.len() {
                format!("；另有 {} 类未列出", names.len() - shown.len())
            } else {
                String::new()
            };
            let message = match kind {
                LOSS_OMITTED_MARKUP => format!(
                    "兼容策略省略了不含正文文本的扩展/元数据元素，这些内容不在提取结果中：{}{}。含文本的结构从未省略。",
                    shown.join("、"),
                    suffix
                ),
                LOSS_OMITTED_RELATIONSHIP => format!(
                    "兼容策略省略了非正文关系类型（图片、页眉页脚、批注、自定义 XML 等），对应内容不在提取结果中：{}{}。",
                    shown.join("、"),
                    suffix
                ),
                LOSS_EXTERNAL_TARGET => format!(
                    "外部关系目标保留为惰性元数据，从不访问或下载：{}{}。",
                    shown.join("、"),
                    suffix
                ),
                LOSS_OMITTED_SHAPE => format!(
                    "兼容策略省略了不含正文文本的图形框（图表 / SmartArt / OLE 等），其图形内容不在提取结果中：{}{}。",
                    shown.join("、"),
                    suffix
                ),
                LOSS_OMITTED_PART => format!(
                    "包内存在未被演示文稿引用的孤立部件，其文本不属于放映内容，已按兼容策略忽略：{}{}。",
                    shown.join("、"),
                    suffix
                ),
                LOSS_TEXTBOX_LINEARIZED => format!(
                    "VML / DrawingML 文本框中的文字被线性化为正文文本，文本框的位置、层级与阅读顺序不再保留：{}{}。未丢弃任何文字。",
                    shown.join("、"),
                    suffix
                ),
                _ => format!("{}：{}{}", kind, shown.join("、"), suffix),
            };
            result.push(Diagnostic {
                code: kind.to_owned(),
                message,
            });
        }
        result
    }
}

/// Markup that is **known** to be non-textual metadata. Only these local names
/// may be removed, and only when `carries_text` is false. Names that the strict
/// parsers require (`p`, `r`, `t`, `v`, `sheetData`, `body`, `sld`, ...) are
/// deliberately absent: a missing name here means "still fail", never "guess".
///
/// Sources: observed WPS/Office producers in the acceptance corpus, ECMA-376
/// extension namespaces (`mc`, `xr`, `x14/x15`, `p14/p15`, `a16`), and MiWork
/// `anydoc`'s AlternateContent / extension handling.
const OMITTABLE_NAMES: &[&str] = &[
    // MCE / versioned extensions
    "AlternateContent",
    "Choice",
    "Fallback",
    "extLst",
    "ext",
    "revisionPtr",
    "absPath",
    "calcFeatures",
    "feature",
    "creationId",
    "guide",
    "clr",
    "tags",
    "custDataLst",
    "contentPart",
    "clrMapOvr",
    "transition",
    "timing",
    "sldLayoutIdLst",
    // Spreadsheet workbook / worksheet metadata
    "phoneticPr",
    "drawing",
    "legacyDrawing",
    "tableParts",
    "controls",
    "oleObjects",
    "picture",
    "customSheetViews",
    "customProperties",
    "smartTags",
    "ignoredErrors",
    "webPublishItems",
    "rowBreaks",
    "colBreaks",
    "sortState",
    "hyperlinks",
    "printOptions",
    "pageMargins",
    "pageSetup",
    "headerFooter",
    "dataValidations",
    "conditionalFormatting",
    "autoFilter",
    "sheetProtection",
    "sheetCalcPr",
    "customWorkbookViews",
    "pivotCaches",
    "externalReferences",
    "definedName",
    "oleSize",
    "fileRecoveryPr",
    "fileSharing",
    // Wordprocessing metadata / East-Asian typography hints
    "kinsoku",
    "wordWrap",
    "overflowPunct",
    "topLinePunct",
    "autoSpaceDE",
    "autoSpaceDN",
    "adjustRightInd",
    "suppressOverlap",
    "mirrorIndents",
    "lastRenderedPageBreak",
    "pict",
    "object",
    "sdtPr",
    "sdtEndPr",
    "commentRangeStart",
    "commentRangeEnd",
    "commentReference",
    "footnoteReference",
    "endnoteReference",
    "separator",
    "continuationSeparator",
    "tblPrEx",
    "trPrEx",
    "tcPrEx",
    "tblPrChange",
    "cellIns",
    "cellDel",
    "cellMerge",
    "bookmarkStart",
    "bookmarkEnd",
    "proofErr",
    "lang",
    "eastAsianLayout",
    "fitText",
    "highlight",
    "shd",
    "compat",
    "docVars",
    "rsids",
    "annotationRef",
    "noProofHint",
    "printerSettings",
    "headerReference",
    "footerReference",
    "footnotePr",
    "endnotePr",
    // DrawingML / picture scaffolding (all attribute-only in this subset)
    "blip",
    "blipFill",
    "srcRect",
    "stretch",
    "tile",
    "fillRect",
    "prstGeom",
    "avLst",
    "off",
    "xfrm",
    "spPr",
    "nvPicPr",
    "cNvPr",
    "cNvPicPr",
    "nvPr",
    "graphic",
    "graphicData",
    "docPr",
    "effectExtent",
    "extent",
    "inline",
    "anchor",
    "spLocks",
    "latin",
    "ea",
    "cs",
    "solidFill",
    "srgbClr",
    "schemeClr",
    "noFill",
    "buNone",
    "spcPct",
    "lnSpc",
    "spcBef",
    "spcAft",
    "lumMod",
    "lumOff",
    "prstDash",
    "ln",
    "defRPr",
    "a16",
    "cNvSpPr",
    "nvSpPr",
    "nvGrpSpPr",
    "grpSpPr",
    // Presentation-level lists outside the slide-local text subset
    "notesMasterIdLst",
    "handoutMasterIdLst",
    "custShowLst",
    "photoAlbum",
    "embeddedFontLst",
    "defaultTextStyle",
];

/// Local names that the strict parsers **require or explicitly admit**. These
/// form the skeleton the extractors walk to find stored text. Pruning one would
/// (a) turn a well-formed `unsupported_*` into a misleading `invalid_*`, or
/// (b) silently detach text from its container. They are never removed, even
/// when the same local name also appears in `OMITTABLE_NAMES` (DrawingML reuses
/// names such as `ext`, `blipFill`, `spPr`, `xfrm` in both metadata and
/// structural positions).
///
/// Kept in sync with the `only()` / `required()` lists in `docx.rs`, `xlsx.rs`
/// and `pptx.rs`; over-protecting is harmless (the package then simply fails
/// with its original, accurate diagnostic), under-protecting is not.
const PROTECTED_NAMES: &[&str] = &[
    // Shared text-bearing elements and their direct containers.
    "t",
    "r",
    "p",
    "pPr",
    "rPr",
    "endParaRPr",
    "tab",
    "br",
    "cr",
    "noBreakHyphen",
    "softHyphen",
    "instrText",
    "delText",
    "delInstrText",
    "fldSimple",
    "hyperlink",
    "bookmarkStart",
    "bookmarkEnd",
    "proofErr",
    "fld",
    "body",
    "document",
    "sectPr",
    // Wordprocessing table skeleton.
    "tbl",
    "tblPr",
    "tblGrid",
    "gridCol",
    "tr",
    "trPr",
    "tc",
    "tcPr",
    // PresentationML skeleton (all of these appear in a `required()` call).
    "presentation",
    "sld",
    "cSld",
    "spTree",
    "sp",
    "grpSp",
    "grpSpPr",
    "nvGrpSpPr",
    "nvSpPr",
    "spPr",
    "pic",
    "nvPicPr",
    "cNvPr",
    "cNvSpPr",
    "cNvGrpSpPr",
    "cNvGraphicFramePr",
    "cNvCxnSpPr",
    "cNvPicPr",
    "nvPr",
    "ph",
    "blipFill",
    "blip",
    "graphicFrame",
    "nvGraphicFramePr",
    "xfrm",
    "graphic",
    "graphicData",
    "txBody",
    "bodyPr",
    "lstStyle",
    "sldIdLst",
    "sldId",
    "sldMasterIdLst",
    "sldMasterId",
    "sldSz",
    "notesSz",
    "defaultTextStyle",
    "clrMapOvr",
    "masterClrMapping",
    "overrideClrMapping",
    "bg",
    "bgPr",
    "bgRef",
    "style",
    // SpreadsheetML skeleton.
    "workbook",
    "worksheet",
    "sheetData",
    "row",
    "c",
    "v",
    "is",
    "f",
    "sheets",
    "sheet",
    "sst",
    "si",
    "styleSheet",
    "numFmts",
    "numFmt",
    "fonts",
    "font",
    "fills",
    "fill",
    "borders",
    "border",
    "cellStyleXfs",
    "cellXfs",
    "xf",
    "cellStyles",
    "cellStyle",
    "dxfs",
    "dxf",
    "tableStyles",
    "colors",
    "fileVersion",
    "workbookPr",
    "workbookProtection",
    "bookViews",
    "workbookView",
    "definedNames",
    "calcPr",
    "sheetPr",
    "dimension",
    "sheetViews",
    "sheetView",
    "sheetFormatPr",
    "cols",
    "col",
    "mergeCells",
    "mergeCell",
    "sheetProtection",
    "autoFilter",
    "conditionalFormatting",
    "dataValidations",
    "printOptions",
    "pageMargins",
    "pageSetup",
    "headerFooter",
    "hyperlinks",
    "legacyDrawing",
    "tableParts",
    "alignment",
    "protection",
    // Package-level parts are parsed by dedicated readers, never pruned.
    "Relationships",
    "Relationship",
    "Types",
    "Default",
    "Override",
];

/// Some local names are structural in one parent but pure metadata in another.
/// `w:rPr` inside `w:r` carries run text properties and must be preserved;
/// the same element inside `w:pPr` describes the paragraph mark only.
const CONTEXTUAL_OMITTABLE: &[(&str, &str)] = &[
    ("pPr", "rPr"),
    ("tblPr", "tblPrChange"),
    ("trPr", "trPrChange"),
    ("tcPr", "tcPrChange"),
    ("pPr", "pPrChange"),
    ("rPr", "rPrChange"),
    ("sectPr", "sectPrChange"),
];

/// Only elements the strict extractors actually read as stored text count as
/// "text". Real producers put numeric coordinates in `wp:posOffset`, `a:off`,
/// `c:v` and similar layout elements; treating those as body text would keep
/// otherwise inert drawings forever and make every Word shape a hard failure.
const TEXT_ELEMENTS: &[&str] = &[
    "t",
    "v",
    "f",
    "instrText",
    "delText",
    "delInstrText",
    "fldSimple",
];

fn carries_text(node: &xlsx::Node) -> bool {
    (TEXT_ELEMENTS.contains(&node.name.as_str()) && !node.text.trim().is_empty())
        || node.children.iter().any(carries_text)
}

const NS_W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const TABLE_GRAPHIC_URI: &str = "http://schemas.openxmlformats.org/drawingml/2006/table";
/// Wordprocessing containers that may wrap a legacy VML / DrawingML textbox.
/// Only handled directly beneath `w:r`, where replacing them with `w:t` keeps
/// the stored text inside a well-formed run.
const TEXTBOX_CONTAINERS: &[&str] = &["pict", "object", "drawing"];

fn collect_run_text(node: &xlsx::Node, out: &mut String) {
    if node.name == "t" {
        out.push_str(&node.text);
    } else {
        for c in &node.children {
            collect_run_text(c, out);
        }
    }
}

/// Collect paragraph-level text from `w:txbxContent`. Paragraph boundaries are
/// preserved as newlines; everything else (shape geometry, fill, anchor) is
/// deliberately discarded and declared as a loss.
fn textbox_paragraphs(node: &xlsx::Node, out: &mut Vec<String>) {
    if node.name == "txbxContent" {
        for c in &node.children {
            if c.name == "p" {
                let mut text = String::new();
                collect_run_text(c, &mut text);
                if !text.trim().is_empty() {
                    out.push(text);
                }
            } else {
                textbox_paragraphs(c, out);
            }
        }
        return;
    }
    for c in &node.children {
        textbox_paragraphs(c, out);
    }
}

/// A `p:graphicFrame` whose `a:graphicData` declares a chart / SmartArt / OLE
/// payload. The strict subset only understands table graphics; such a frame
/// carries no slide-local text and can be omitted as a whole shape.
fn non_table_graphic_frame(node: &xlsx::Node) -> bool {
    node.name == "graphicFrame"
        && node.children.iter().any(|c| {
            c.name == "graphic"
                && c.children
                    .iter()
                    .any(|g| g.name == "graphicData" && g.attr("uri") != Some(TABLE_GRAPHIC_URI))
        })
}

fn word_section_page_numbering(node: &xlsx::Node) -> bool {
    node.is(NS_W, "pgNumType")
        && node.children.is_empty()
        && node
            .text
            .bytes()
            .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
        && node.attrs.keys().all(|(ns, name)| {
            ns == NS_W && matches!(name.as_str(), "start" | "fmt" | "chapStyle" | "chapSep")
        })
}

fn prune(
    node: &mut xlsx::Node,
    part: &str,
    log: &mut OmissionLog,
    parent: &str,
    grandparent: &str,
    preserve_names: &[&str],
) {
    let word_part = part.starts_with("word/");
    let word_section =
        word_part && node.is(NS_W, "sectPr") && matches!(grandparent, "body" | "pPr");
    node.children.retain_mut(|child| {
        let name = child.name.as_str();

        // Explicit consumers (e.g. original inline picture export) validate
        // the complete subtree themselves. Pruning its geometry/references
        // would corrupt that graph before the strict consumer can inspect it.
        if preserve_names.contains(&name) {
            return true;
        }

        // 1) Never discard stored text. A textbox inside a run becomes a plain
        //    `w:t`, so the words survive even though the shape does not.
        if word_part && parent == "r" && TEXTBOX_CONTAINERS.contains(&name) {
            let mut paragraphs = Vec::new();
            textbox_paragraphs(child, &mut paragraphs);
            if !paragraphs.is_empty() {
                log.record(LOSS_TEXTBOX_LINEARIZED, format!("{part}<r/{}>", name));
                *child = xlsx::Node {
                    namespace: NS_W.to_owned(),
                    name: "t".to_owned(),
                    attrs: BTreeMap::new(),
                    text: paragraphs.join("\n"),
                    children: Vec::new(),
                };
                return true;
            }
        }

        // 2) Whole-shape omission for non-textual chart/SmartArt/OLE frames.
        if non_table_graphic_frame(child) && !carries_text(child) {
            log.record(LOSS_OMITTED_SHAPE, format!("{part}<{parent}/graphicFrame>"));
            return false;
        }

        let protected = preserve_names.contains(&name) || PROTECTED_NAMES.contains(&name);
        let contextual = CONTEXTUAL_OMITTABLE.contains(&(parent, name))
            || (word_section && word_section_page_numbering(child));
        // `a:hlinkClick` is a stored text hyperlink only as `a:r/a:rPr` direct
        // child; every other position is a formatting hint that `decoration()`
        // rejects. Keep the real links, omit the inert hints.
        let hlink_hint = name == "hlinkClick" && !(parent == "rPr" && grandparent == "r");
        let generic = !protected && OMITTABLE_NAMES.contains(&name);
        if (contextual || hlink_hint || generic) && !carries_text(child) {
            log.record(LOSS_OMITTED_MARKUP, format!("{part}<{parent}/{}>", name));
            false
        } else {
            // Clone the short local name so the recursive call can borrow the
            // child mutably without holding an immutable borrow of it.
            let next_parent = child.name.clone();
            prune(child, part, log, &next_parent, parent, preserve_names);
            true
        }
    });
}

/// Normalize XML parts **in memory**. Parts that cannot be parsed, or that need
/// no change, are left byte-identical; the strict parser then produces exactly
/// the diagnostic it would have produced before.
#[cfg(test)]
pub(crate) fn normalize_parts(parts: &mut BTreeMap<String, Vec<u8>>, log: &mut OmissionLog) {
    normalize_parts_with_protection(parts, log, &[]);
}

pub(crate) fn normalize_parts_with_protection(
    parts: &mut BTreeMap<String, Vec<u8>>,
    log: &mut OmissionLog,
    preserve_names: &[&str],
) {
    normalize_parts_inner(parts, log, preserve_names, false);
}

/// The revision-aware DOCX reader owns the original main-story tree until
/// both accepted and rejected content have passed its structural checks.
pub(crate) fn normalize_projected_docx(
    node: &mut xlsx::Node,
    log: &mut OmissionLog,
) -> Result<(), crate::Error> {
    let before = log.total();
    prune(node, "word/document.xml", log, "", "", &[]);
    if log.total() != before {
        // Retain the same XML limits as normalize_parts_inner, including text
        // produced by the compatibility reader's textbox linearization.
        *node = xlsx::xml(&serialize(node))?;
    }
    Ok(())
}

pub(crate) fn normalize_pptx_with_speaker_notes(
    parts: &mut BTreeMap<String, Vec<u8>>,
    log: &mut OmissionLog,
) {
    normalize_parts_inner(parts, log, &["notesMasterIdLst"], true);
}

fn normalize_parts_inner(
    parts: &mut BTreeMap<String, Vec<u8>>,
    log: &mut OmissionLog,
    preserve_names: &[&str],
    preserve_speaker_notes: bool,
) {
    let names: Vec<String> = parts
        .keys()
        .filter(|n| n.ends_with(".xml") && *n != "[Content_Types].xml")
        .cloned()
        .collect();
    for name in names {
        let mut node = match parts.get(&name).and_then(|data| xlsx::xml(data).ok()) {
            Some(node) => node,
            None => continue,
        };
        if preserve_speaker_notes
            && node.is(
                "http://schemas.openxmlformats.org/presentationml/2006/main",
                "notes",
            )
        {
            continue;
        }
        let before = log.total();
        prune(&mut node, &name, log, "", "", preserve_names);
        if log.total() == before {
            continue;
        }
        let rewritten = serialize(&node);
        // Defensive: normalization must never make a part *harder* to parse.
        // If the regenerated XML does not pass the same strict XML reader, keep
        // the original bytes and let the normal diagnostic path report it.
        if xlsx::xml(&rewritten).is_err() {
            continue;
        }
        if let Some(slot) = parts.get_mut(&name) {
            *slot = rewritten;
        }
    }
}

const XML_NAMESPACE: &str = "http://www.w3.org/XML/1998/namespace";

fn collect_namespaces(node: &xlsx::Node, out: &mut Vec<String>) {
    if !node.namespace.is_empty()
        && node.namespace != XML_NAMESPACE
        && !out.contains(&node.namespace)
    {
        out.push(node.namespace.clone());
    }
    for (ns, _) in node.attrs.keys() {
        if !ns.is_empty() && *ns != XML_NAMESPACE && !out.contains(ns) {
            out.push(ns.clone());
        }
    }
    for child in &node.children {
        collect_namespaces(child, out);
    }
}

fn qualified(namespace: &str, local: &str, prefixes: &BTreeMap<String, String>) -> String {
    if namespace.is_empty() {
        local.to_owned()
    } else if namespace == XML_NAMESPACE {
        format!("xml:{local}")
    } else {
        format!("{}:{local}", prefixes[namespace])
    }
}

fn escape_text(value: &str, out: &mut String) {
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\r' => out.push_str("&#13;"),
            _ => out.push(c),
        }
    }
}

fn escape_attr(value: &str, out: &mut String) {
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '"' => out.push_str("&quot;"),
            '\r' => out.push_str("&#13;"),
            '\n' => out.push_str("&#10;"),
            '\t' => out.push_str("&#9;"),
            _ => out.push(c),
        }
    }
}

fn write_node(
    node: &xlsx::Node,
    prefixes: &BTreeMap<String, String>,
    root: bool,
    out: &mut String,
) {
    let name = qualified(&node.namespace, &node.name, prefixes);
    out.push('<');
    out.push_str(&name);
    if root {
        for (uri, prefix) in prefixes {
            out.push_str(" xmlns:");
            out.push_str(prefix);
            out.push_str("=\"");
            escape_attr(uri, out);
            out.push('"');
        }
    }
    for ((ns, local), value) in &node.attrs {
        out.push(' ');
        out.push_str(&qualified(ns, local, prefixes));
        out.push_str("=\"");
        escape_attr(value, out);
        out.push('"');
    }
    if node.children.is_empty() && node.text.is_empty() {
        out.push_str("/>");
        return;
    }
    out.push('>');
    escape_text(&node.text, out);
    for child in &node.children {
        write_node(child, prefixes, false, out);
    }
    out.push_str("</");
    out.push_str(&name);
    out.push('>');
}

/// Rebuild well-formed XML from the parsed tree. Namespace URIs - not the
/// original prefixes - are authoritative, so generated prefixes are equivalent
/// for every downstream check. Attribute values and text are re-escaped.
fn serialize(node: &xlsx::Node) -> Vec<u8> {
    let mut namespaces = Vec::new();
    collect_namespaces(node, &mut namespaces);
    namespaces.sort();
    let prefixes: BTreeMap<String, String> = namespaces
        .into_iter()
        .enumerate()
        .map(|(i, uri)| (uri, format!("n{i}")))
        .collect();
    let mut out = String::new();
    write_node(node, &prefixes, true, &mut out);
    out.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

    #[test]
    fn non_textual_extension_markup_is_removed_and_logged() {
        let source = format!(
            "<w:document xmlns:w=\"{W}\"><w:body><w:p><w:pPr><w:kinsoku/><w:bidi/></w:pPr><w:r><w:t>正文</w:t></w:r></w:p></w:body></w:document>"
        );
        let mut parts = BTreeMap::from([("word/document.xml".to_owned(), source.into_bytes())]);
        let mut log = OmissionLog::default();
        normalize_parts(&mut parts, &mut log);
        assert_eq!(log.total(), 1, "kinsoku should be omitted");
        let rewritten = parts.get("word/document.xml").unwrap();
        let node = xlsx::xml(rewritten).unwrap();
        assert!(format!("{node:?}").contains("正文"));
        assert!(!String::from_utf8_lossy(rewritten).contains("kinsoku"));
        let losses = log.into_diagnostics();
        assert_eq!(losses[0].code, LOSS_OMITTED_MARKUP);
    }

    #[test]
    fn markup_carrying_text_is_never_omitted() {
        let source = format!(
            "<w:document xmlns:w=\"{W}\"><w:body><w:p><w:drawing><w:t>不得丢弃</w:t></w:drawing></w:p></w:body></w:document>"
        );
        let mut parts =
            BTreeMap::from([("word/document.xml".to_owned(), source.clone().into_bytes())]);
        let mut log = OmissionLog::default();
        normalize_parts(&mut parts, &mut log);
        assert_eq!(log.total(), 0);
        assert_eq!(parts["word/document.xml"], source.as_bytes());
    }

    #[test]
    fn unparseable_or_unchanged_parts_stay_byte_identical() {
        let good = format!("<w:document xmlns:w=\"{W}\"><w:body/></w:document>");
        let mut parts = BTreeMap::from([
            ("word/document.xml".to_owned(), good.as_bytes().to_vec()),
            ("word/broken.xml".to_owned(), b"<not xml".to_vec()),
            ("word/media/image1.png".to_owned(), vec![1, 2, 3]),
        ]);
        let original = parts.clone();
        let mut log = OmissionLog::default();
        normalize_parts(&mut parts, &mut log);
        assert_eq!(parts, original);
        assert!(log.is_empty());
    }

    #[test]
    fn serialization_round_trips_namespaces_attributes_and_entities() {
        let source = format!(
            "<w:document xmlns:w=\"{W}\" xmlns:r=\"urn:rel\"><w:body><w:p r:id=\"a&amp;b\"><w:r><w:t>x &lt; y &amp; z</w:t></w:r></w:p></w:body></w:document>"
        );
        let mut parts = BTreeMap::from([("word/document.xml".to_owned(), source.into_bytes())]);
        // Force a rewrite by adding an omittable element.
        let forced = format!(
            "<w:document xmlns:w=\"{W}\" xmlns:r=\"urn:rel\"><w:body><w:p r:id=\"a&amp;b\"><w:kinsoku/><w:r><w:t>x &lt; y &amp; z</w:t></w:r></w:p></w:body></w:document>"
        );
        parts.insert("word/document.xml".into(), forced.into_bytes());
        let mut log = OmissionLog::default();
        normalize_parts(&mut parts, &mut log);
        let node = xlsx::xml(&parts["word/document.xml"]).unwrap();
        // kinsoku was pruned, so the paragraph now holds only the run.
        let text = &node.children[0].children[0].children[0].children[0].text;
        assert_eq!(text, "x < y & z");
        assert_eq!(node.children[0].children[0].attr("id"), None);
        assert_eq!(
            node.children[0].children[0]
                .attrs
                .get(&("urn:rel".to_owned(), "id".to_owned()))
                .map(String::as_str),
            Some("a&b")
        );
    }

    #[test]
    fn options_keep_strict_budget_and_bound_lossy_budget() {
        assert_eq!(OoxmlOptions::strict().max_input_bytes, 4 * 1024 * 1024);
        assert_eq!(OoxmlOptions::strict().compatibility.as_str(), "strict");
        assert_eq!(OoxmlOptions::lossy(1024).max_input_bytes, 1024);
        assert_eq!(
            OoxmlOptions::lossy(u64::MAX).max_input_bytes,
            MAX_COMPAT_INPUT_BYTES
        );
        // `--max-bytes` must still lower the strict subset's 4 MiB ceiling.
        assert_eq!(OoxmlOptions::strict_with_max(1).max_input_bytes, 1);
        assert_eq!(
            OoxmlOptions::strict_with_max(u64::MAX).max_input_bytes,
            4 * 1024 * 1024
        );
    }

    #[test]
    fn structural_names_are_never_pruned_even_if_listed_as_metadata() {
        // `p:sp` requires `nvSpPr` / `spPr`; both also appear in the metadata
        // name list. Pruning them would turn `unsupported_pptx` into a bogus
        // `invalid_pptx` instead of extracting the stored text.
        let p = "http://schemas.openxmlformats.org/presentationml/2006/main";
        let source =
            format!("<p:spTree xmlns:p=\"{p}\"><p:nvSpPr/><p:spPr/><p:extLst/></p:spTree>");
        let mut parts = BTreeMap::from([("ppt/slides/slide1.xml".to_owned(), source.into_bytes())]);
        let mut log = OmissionLog::default();
        normalize_parts(&mut parts, &mut log);
        let rewritten = String::from_utf8(parts["ppt/slides/slide1.xml"].clone()).unwrap();
        assert!(rewritten.contains("nvSpPr"), "{rewritten}");
        assert!(rewritten.contains("spPr"), "{rewritten}");
        assert!(!rewritten.contains("extLst"), "{rewritten}");
        assert_eq!(log.total(), 1);
    }

    #[test]
    fn textbox_text_is_hoisted_into_a_text_element() {
        let source = format!(
            "<w:document xmlns:w=\"{W}\" xmlns:v=\"urn:vml\"><w:body><w:p><w:r><w:pict><v:shape><v:textbox><w:txbxContent><w:p><w:r><w:t>框内文字</w:t></w:r></w:p></w:txbxContent></v:textbox></v:shape></w:pict><w:t>后续</w:t></w:r></w:p></w:body></w:document>"
        );
        let mut parts = BTreeMap::from([("word/document.xml".to_owned(), source.into_bytes())]);
        let mut log = OmissionLog::default();
        normalize_parts(&mut parts, &mut log);
        let rewritten = String::from_utf8(parts["word/document.xml"].clone()).unwrap();
        assert!(rewritten.contains("框内文字"), "{rewritten}");
        assert!(rewritten.contains("后续"), "{rewritten}");
        assert!(!rewritten.contains("pict"), "{rewritten}");
        let losses = log.into_diagnostics();
        assert!(losses.iter().any(|d| d.code == LOSS_TEXTBOX_LINEARIZED));
    }

    #[test]
    fn layout_coordinate_text_does_not_block_omission() {
        let source = format!(
            "<w:document xmlns:w=\"{W}\"><w:body><w:p><w:r><w:drawing><wp:posOffset xmlns:wp=\"urn:wp\">16535409</wp:posOffset></w:drawing><w:t>保留</w:t></w:r></w:p></w:body></w:document>"
        );
        let mut parts = BTreeMap::from([("word/document.xml".to_owned(), source.into_bytes())]);
        let mut log = OmissionLog::default();
        normalize_parts(&mut parts, &mut log);
        let rewritten = String::from_utf8(parts["word/document.xml"].clone()).unwrap();
        assert!(rewritten.contains("保留"), "{rewritten}");
        assert!(!rewritten.contains("drawing"), "{rewritten}");
    }
}
