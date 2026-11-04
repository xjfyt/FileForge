//! Opt-in header/footer stored text. References are declarations, never pagination.
use super::*;
use std::collections::{BTreeMap, BTreeSet};
pub const MAX_STORY_PARTS: usize = 32;
pub const MAX_STORY_REFERENCES: usize = 1024;
pub const MAX_STORY_METADATA_BYTES: usize = 1024 * 1024;
pub const MAX_TOTAL_XML_NODES: usize = 100_000;
#[derive(Debug, Serialize)]
pub struct Story {
    pub kind: &'static str,
    pub part: String,
    pub references: Vec<Reference>,
    pub blocks: Vec<Block>,
    pub text: String,
    pub markdown: String,
    pub layout_breaks: Vec<LayoutBreak>,
}
#[derive(Debug, Serialize)]
pub struct Reference {
    pub section_declaration_index: usize,
    pub relationship_id: String,
    pub reference_type: String,
}
pub(super) struct Requested {
    pub kind: &'static str,
    pub references: Vec<Reference>,
}
pub(super) fn count_xml(n: &Node, count: &mut usize) -> Result<(), Error> {
    *count += 1;
    if *count > MAX_TOTAL_XML_NODES {
        return Err(budget());
    }
    for c in &n.children {
        count_xml(c, count)?;
    }
    Ok(())
}
fn section(
    n: &mut Node,
    index: usize,
    relations: &BTreeMap<String, Relation>,
    requests: &mut BTreeMap<String, Requested>,
    total: &mut usize,
    used: &mut BTreeSet<String>,
    metadata_bytes: &mut usize,
) -> Result<(), Error> {
    let mut seen = BTreeSet::new();
    for c in &n.children {
        if c.namespace != W || !["headerReference", "footerReference"].contains(&c.name.as_str()) {
            continue;
        }
        structural(c)?;
        if !c.children.is_empty()
            || c.attrs
                .keys()
                .any(|(ns, key)| !((ns == R && key == "id") || (ns == W && key == "type")))
        {
            return Err(invalid());
        }
        let id = c.attrs.get(&(R.into(), "id".into())).ok_or_else(invalid)?;
        let typ = c
            .attrs
            .get(&(W.into(), "type".into()))
            .ok_or_else(invalid)?;
        if id.is_empty()
            || !["first", "even", "default"].contains(&typ.as_str())
            || !seen.insert((c.name.as_str(), typ.as_str()))
        {
            return Err(invalid());
        }
        let kind = if c.name == "headerReference" {
            "header"
        } else {
            "footer"
        };
        let rel = relations.get(id).ok_or_else(invalid)?;
        if rel.kind != format!("{R}/{kind}") || rel.mode != "Internal" {
            return Err(invalid());
        }
        *total += 1;
        if *total > MAX_STORY_REFERENCES {
            return Err(budget());
        }
        if !requests.contains_key(&rel.target) && requests.len() >= MAX_STORY_PARTS {
            return Err(budget());
        }
        let additional = id.len()
            + typ.len()
            + if requests.contains_key(&rel.target) {
                0
            } else {
                rel.target.len()
            };
        *metadata_bytes = metadata_bytes.checked_add(additional).ok_or_else(budget)?;
        if *metadata_bytes > MAX_STORY_METADATA_BYTES {
            return Err(budget());
        }
        let request = requests
            .entry(rel.target.clone())
            .or_insert_with(|| Requested {
                kind,
                references: Vec::new(),
            });
        if request.kind != kind {
            return Err(invalid());
        }
        request.references.push(Reference {
            section_declaration_index: index,
            relationship_id: id.clone(),
            reference_type: typ.clone(),
        });
        used.insert(id.clone());
    }
    n.children.retain(|c| {
        !(c.namespace == W && ["headerReference", "footerReference"].contains(&c.name.as_str()))
    });
    property(
        n,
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
    Ok(())
}
pub(super) fn references(
    root: &mut Node,
    relations: &BTreeMap<String, Relation>,
) -> Result<BTreeMap<String, Requested>, Error> {
    let mut result = BTreeMap::new();
    let mut total = 0;
    let mut metadata_bytes = 0;
    let mut index = 0;
    let mut used = BTreeSet::new();
    let body = root
        .children
        .iter_mut()
        .find(|n| n.is(W, "body"))
        .ok_or_else(invalid)?;
    for node in &mut body.children {
        if node.is(W, "sectPr") {
            section(
                node,
                index,
                relations,
                &mut result,
                &mut total,
                &mut used,
                &mut metadata_bytes,
            )?;
            index += 1;
        } else if node.is(W, "p") {
            unique(node, "pPr")?;
            if let Some(props) = node.children.iter_mut().find(|n| n.is(W, "pPr")) {
                unique(props, "sectPr")?;
                if let Some(sec) = props.children.iter_mut().find(|n| n.is(W, "sectPr")) {
                    section(
                        sec,
                        index,
                        relations,
                        &mut result,
                        &mut total,
                        &mut used,
                        &mut metadata_bytes,
                    )?;
                    index += 1;
                }
                props.children.retain(|n| !n.is(W, "sectPr"));
            }
        }
    }
    if relations.iter().any(|(id, r)| {
        [format!("{R}/header"), format!("{R}/footer")].contains(&r.kind) && !used.contains(id)
    }) {
        return Err(unsupported(
            "Unreferenced header/footer relationships are unsupported",
        ));
    }
    Ok(result)
}
fn reject_complex(n: &Node) -> Result<(), Error> {
    if n.namespace == W && ["hyperlink", "numPr", "pStyle", "sectPr"].contains(&n.name.as_str()) {
        return Err(unsupported("Header/footer hyperlinks, numbering, paragraph styles and section declarations are unsupported"));
    }
    for c in &n.children {
        reject_complex(c)?;
    }
    Ok(())
}
pub(super) struct Totals {
    pub blocks: usize,
    pub paragraphs: usize,
    pub cells: usize,
    pub text_bytes: usize,
    pub markdown_bytes: usize,
    pub breaks: usize,
    pub xml_nodes: usize,
}
pub(super) fn extract(
    requests: BTreeMap<String, Requested>,
    parts: &BTreeMap<String, Vec<u8>>,
    types: &BTreeMap<String, String>,
    totals: &mut Totals,
) -> Result<Vec<Story>, Error> {
    let mut result = Vec::new();
    for (part, request) in requests {
        let expected = format!(
            "application/vnd.openxmlformats-officedocument.wordprocessingml.{}+xml",
            request.kind
        );
        if types.get(&part) != Some(&expected) {
            return Err(invalid());
        }
        let root = xlsx::part_xml(parts, &part).map_err(mapped)?;
        if !part.ends_with(".xml") {
            count_xml(&root, &mut totals.xml_nodes)?;
        }
        let expected_root = if request.kind == "header" {
            "hdr"
        } else {
            "ftr"
        };
        if !root.is(W, expected_root) {
            return Err(invalid());
        }
        only(&root, &["p", "tbl"])?;
        if !root.attrs.is_empty() {
            return Err(unsupported("Unsupported header/footer root attributes"));
        }
        reject_complex(&root)?;
        let rel_path = if let Some((base, leaf)) = part.rsplit_once('/') {
            format!("{base}/_rels/{leaf}.rels")
        } else {
            format!("_rels/{part}.rels")
        };
        if let Some(data) = parts.get(&rel_path) {
            let rels = xlsx::xml(data).map_err(mapped)?;
            if !rels.children.is_empty() {
                return Err(unsupported(
                    "Header/footer part relationships are unsupported",
                ));
            }
        }
        let empty = BTreeMap::new();
        let mut links = Links {
            relations: &empty,
            items: Vec::new(),
            bytes: 0,
            numbering: numbering::Numbering::default(),
            layout_breaks: Vec::new(),
        };
        let paragraph_base = totals.paragraphs;
        let mut blocks = Vec::new();
        for n in &root.children {
            totals.blocks += 1;
            if totals.blocks > MAX_BLOCKS {
                return Err(budget());
            }
            blocks.push(if n.is(W, "p") {
                totals.paragraphs += 1;
                if totals.paragraphs > MAX_BLOCKS {
                    return Err(budget());
                }
                Block::Paragraph {
                    text: paragraph(n, totals.paragraphs - paragraph_base - 1, &mut links)?,
                }
            } else {
                table(
                    n,
                    &mut totals.cells,
                    &mut totals.paragraphs,
                    &mut links,
                    paragraph_base,
                )?
            });
        }
        let (text, markdown) = render(&blocks)?;
        totals.text_bytes = totals
            .text_bytes
            .checked_add(text.len())
            .ok_or_else(budget)?;
        totals.markdown_bytes = totals
            .markdown_bytes
            .checked_add(markdown.len())
            .ok_or_else(budget)?;
        totals.breaks = totals
            .breaks
            .checked_add(links.layout_breaks.len())
            .ok_or_else(budget)?;
        if totals.text_bytes > MAX_OUTPUT_BYTES
            || totals.markdown_bytes > MAX_OUTPUT_BYTES
            || totals.breaks > MAX_LAYOUT_BREAKS
        {
            return Err(budget());
        }
        result.push(Story {
            kind: request.kind,
            part,
            references: request.references,
            blocks,
            text,
            markdown,
            layout_breaks: links.layout_breaks,
        });
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    type Case = (
        BTreeMap<String, Requested>,
        BTreeMap<String, Vec<u8>>,
        BTreeMap<String, String>,
        Totals,
    );
    fn case() -> Case {
        (BTreeMap::from([("word/h.xml".into(),Requested{kind:"header",references:Vec::new()})]),
         BTreeMap::from([("word/h.xml".into(),format!(r#"<w:hdr xmlns:w="{W}"><w:p><w:r><w:t>x</w:t><w:br w:type="page"/></w:r></w:p></w:hdr>"#).into_bytes())]),
         BTreeMap::from([("word/h.xml".into(),"application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml".into())]),
         Totals {blocks:0,paragraphs:0,cells:0,text_bytes:0,markdown_bytes:0,breaks:0,xml_nodes:0})
    }
    #[test]
    fn cumulative_output_and_break_limits_have_exact_boundaries() {
        for (field, limit, added) in [
            ("text", MAX_OUTPUT_BYTES, 2),
            ("markdown", MAX_OUTPUT_BYTES, 4),
            ("breaks", MAX_LAYOUT_BREAKS, 1),
        ] {
            for excess in [false, true] {
                let (requests, parts, types, mut totals) = case();
                let before = limit - added + usize::from(excess);
                match field {
                    "text" => totals.text_bytes = before,
                    "markdown" => totals.markdown_bytes = before,
                    _ => totals.breaks = before,
                };
                let result = extract(requests, &parts, &types, &mut totals);
                assert_eq!(result.is_ok(), !excess, "{field}");
                if let Err(e) = result {
                    assert_eq!(e.exit_code, 4);
                }
            }
        }
    }
    #[test]
    fn cumulative_reference_bytes_are_checked_before_copying() {
        let rels = BTreeMap::from([(
            "h".into(),
            Relation {
                kind: format!("{R}/header"),
                target: "word/h.xml".into(),
                mode: "Internal".into(),
            },
        )]);
        for excess in [false, true] {
            let mut node=xlsx::xml(format!(r#"<w:sectPr xmlns:w="{W}" xmlns:r="{R}"><w:headerReference w:type="default" r:id="h"/></w:sectPr>"#).as_bytes()).unwrap();
            let mut requests = BTreeMap::new();
            let mut total = 0;
            let mut used = BTreeSet::new();
            let mut bytes = MAX_STORY_METADATA_BYTES - (1 + 7 + 10) + usize::from(excess);
            assert_eq!(
                section(
                    &mut node,
                    0,
                    &rels,
                    &mut requests,
                    &mut total,
                    &mut used,
                    &mut bytes
                )
                .is_ok(),
                !excess
            );
        }
    }
}
