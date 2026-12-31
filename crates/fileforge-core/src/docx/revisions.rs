//! Explicit read-only revision views of the main WordprocessingML story.
//! Validate both sides while the original XML is still intact. Only validated
//! text runs can be promoted into the existing paragraph and table readers.
use super::{
    invalid, mapped, only, run_properties, structural, unique, unsupported, xlsx, Error, Node, W,
};
use crate::ooxml_compat::{normalize_parts_with_protection, OmissionLog, OoxmlOptions};
use std::collections::BTreeMap;

const MAIN: &str = "word/document.xml";
const XML: &str = "http://www.w3.org/XML/1998/namespace";
const MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";
// MS-DOCX §2.12.2.1 and §5.8. The timestamp does not select a revision.
const W16DU: &str = "http://schemas.microsoft.com/office/word/2023/wordml/word16du";

/// The requested read-only projection of all supported body text changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevisionView {
    Accepted,
    Rejected,
}

impl RevisionView {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Rejected => "rejected",
        }
    }
}

pub(super) fn decode_parts(
    bytes: &[u8],
    options: &OoxmlOptions,
    log: &mut OmissionLog,
) -> Result<BTreeMap<String, Vec<u8>>, Error> {
    let mut parts = xlsx::decode_unmodified_parts(bytes, options).map_err(mapped)?;
    if options.compatibility.is_lossy() {
        // Delay *only* the main part's normalization. In particular, compatibility
        // omissions must never conceal a revision under a property or drawing.
        let main = parts.remove(MAIN).ok_or_else(invalid)?;
        normalize_parts_with_protection(&mut parts, log, options.preserve_names);
        parts.insert(MAIN.to_owned(), main);
    }
    Ok(parts)
}

fn unsupported_change() -> Error {
    unsupported("DOCX revision views require simple inline text insertions or deletions in body paragraphs; no partial document returned")
}

fn revision_markup(name: &str) -> bool {
    matches!(
        name,
        "ins"
            | "del"
            | "delText"
            | "delInstrText"
            | "rPrChange"
            | "pPrChange"
            | "sectPrChange"
            | "numberingChange"
            | "tblPrChange"
            | "tblPrExChange"
            | "tblGridChange"
            | "trPrChange"
            | "tcPrChange"
            | "cellIns"
            | "cellDel"
            | "cellMerge"
            | "moveFrom"
            | "moveTo"
            | "moveFromRangeStart"
            | "moveFromRangeEnd"
            | "moveToRangeStart"
            | "moveToRangeEnd"
            | "customXmlInsRangeStart"
            | "customXmlInsRangeEnd"
            | "customXmlDelRangeStart"
            | "customXmlDelRangeEnd"
            | "customXmlMoveFromRangeStart"
            | "customXmlMoveFromRangeEnd"
            | "customXmlMoveToRangeStart"
            | "customXmlMoveToRangeEnd"
            | "conflictIns"
            | "conflictDel"
            | "customXmlConflictInsRangeStart"
            | "customXmlConflictInsRangeEnd"
            | "customXmlConflictDelRangeStart"
            | "customXmlConflictDelRangeEnd"
            | "customXmlConflictInsertionRangeStart"
            | "customXmlConflictInsertionRangeEnd"
            | "customXmlConflictDeletionRangeStart"
            | "customXmlConflictDeletionRangeEnd"
    )
}

/// Validate an entire change even if this view will omit it.
fn validate_change(change: &Node) -> Result<(), Error> {
    only(change, &["r"])?;
    // The XML reader already enforces uniqueness by expanded attribute name.
    if change.attrs.keys().any(|(ns, name)| {
        !matches!(
            (ns.as_str(), name.as_str()),
            (W, "id" | "author" | "date") | (W16DU, "dateUtc")
        )
    }) {
        return Err(unsupported_change());
    }
    if change
        .attrs
        .get(&(W.into(), "id".into()))
        .and_then(|id| id.trim_ascii().parse::<u64>().ok())
        .is_none()
    {
        return Err(invalid());
    }
    let expected = if change.is(W, "ins") { "t" } else { "delText" };
    let mut has_text = false;
    for run in &change.children {
        only(run, &["rPr", expected])?;
        run_properties(run)?;
        for (index, leaf) in run.children.iter().enumerate() {
            if leaf.is(W, "rPr") && index == 0 {
                continue;
            }
            if !leaf.is(W, expected)
                || !leaf.children.is_empty()
                || leaf.attrs.iter().any(|((ns, name), value)| {
                    ns != XML
                        || name != "space"
                        || !matches!(value.as_str(), "default" | "preserve")
                })
            {
                return Err(unsupported_change());
            }
            has_text |= !leaf.text.is_empty();
        }
    }
    if !has_text {
        return Err(unsupported_change());
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Document,
    Body,
    Table,
    Row,
    Cell,
    Paragraph,
    Other,
}

pub(super) fn project(document: &mut Node, view: RevisionView) -> Result<(), Error> {
    walk(document, Scope::Document, view)?;
    for child in &document.children {
        if !child.is(W, "body") {
            background_alternatives(child)?;
        }
    }
    Ok(())
}

// Lossy normalization may omit a root AlternateContent only when *every*
// alternative is purely decorative. Never select a branch by its prefix list.
// Strict mode still rejects the wrapper in the ordinary root admission check.
fn background_alternatives(node: &Node) -> Result<(), Error> {
    let reject = || unsupported("Only plain background alternatives may accompany the DOCX body");
    if !node.is(MC, "AlternateContent") || !node.attrs.is_empty() {
        return Err(reject());
    }
    structural(node)?;
    let mut has_choice = false;
    let mut has_fallback = false;
    let mut has_background = false;
    for branch in &node.children {
        if has_fallback {
            return Err(reject());
        }
        if branch.is(MC, "Choice")
            && branch.attrs.len() == 1
            && branch
                .attr("Requires")
                .is_some_and(|value| !value.trim().is_empty())
        {
            has_choice = true;
        } else if has_choice && branch.is(MC, "Fallback") && branch.attrs.is_empty() {
            has_fallback = true;
        } else {
            return Err(reject());
        }
        only(branch, &["background"])?;
        if let Some(bg) = unique(branch, "background")? {
            structural(bg)?;
            if !bg.children.is_empty()
                || bg.attrs.keys().any(|(ns, name)| {
                    ns != W
                        || !matches!(
                            name.as_str(),
                            "color" | "themeColor" | "themeShade" | "themeTint"
                        )
                })
            {
                return Err(reject());
            }
            has_background = true;
        }
    }
    if !has_background {
        return Err(reject());
    }
    Ok(())
}

fn walk(node: &mut Node, scope: Scope, view: RevisionView) -> Result<(), Error> {
    use Scope::*;
    let mut changed = false;
    for child in &mut node.children {
        if scope == Paragraph && (child.is(W, "ins") || child.is(W, "del")) {
            validate_change(child)?;
            changed = true;
            continue;
        }
        if revision_markup(&child.name) {
            return Err(unsupported_change());
        }
        let next = match (scope, child.namespace.as_str(), child.name.as_str()) {
            (Document, W, "body") => Body,
            (Body, W, "tbl") => Table,
            (Table, W, "tr") => Row,
            (Row, W, "tc") => Cell,
            (Body | Cell, W, "p") => Paragraph,
            _ => Other,
        };
        walk(child, next, view)?;
    }
    if changed {
        let children = std::mem::take(&mut node.children);
        node.children.reserve(children.len());
        for child in children {
            let visible_in = match (child.namespace.as_str(), child.name.as_str()) {
                (W, "ins") => RevisionView::Accepted,
                (W, "del") => RevisionView::Rejected,
                _ => {
                    node.children.push(child);
                    continue;
                }
            };
            if view != visible_in {
                continue;
            }
            for mut run in child.children {
                if view == RevisionView::Rejected {
                    for leaf in &mut run.children {
                        if leaf.is(W, "delText") {
                            leaf.name = "t".into();
                        }
                    }
                }
                node.children.push(run);
            }
        }
    }
    Ok(())
}
