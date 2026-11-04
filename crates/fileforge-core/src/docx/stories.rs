//! Opt-in header/footer stored text. References are declarations, never pagination.
use super::*;
use std::collections::{BTreeMap, BTreeSet};
pub const MAX_STORY_PARTS: usize = 32;
pub const MAX_STORY_REFERENCES: usize = 1024;
pub const MAX_STORY_METADATA_BYTES: usize = 1024 * 1024;
pub const MAX_IGNORABLE_BYTES: usize = 1024;
pub const MAX_IGNORABLE_PREFIXES: usize = 16;
pub const MAX_STYLE_REFERENCE_BYTES: usize = 1024 * 1024;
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
    pub paragraph_styles: Vec<numbering::ParagraphStyle>,
    pub compatibility_ignorable: Option<String>,
    pub cached_fields: Vec<fields::CachedField>,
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
const MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";
fn compatibility(root: &Node, bytes: &[u8]) -> Result<Option<String>, Error> {
    use quick_xml::{
        events::Event,
        name::{QName, ResolveResult},
        reader::NsReader,
    };
    if root
        .attrs
        .keys()
        .any(|(ns, key)| ns != MC || key != "Ignorable")
    {
        return Err(unsupported("Unsupported header/footer root attributes"));
    }
    let Some(value) = root.attrs.get(&(MC.into(), "Ignorable".into())) else {
        return Ok(None);
    };
    if value.len() > MAX_IGNORABLE_BYTES {
        return Err(budget());
    }
    let prefixes = value.split_ascii_whitespace().collect::<Vec<_>>();
    if prefixes.is_empty() {
        return Err(invalid());
    }
    if prefixes.len() > MAX_IGNORABLE_PREFIXES {
        return Err(budget());
    }
    let mut seen = BTreeSet::new();
    for prefix in &prefixes {
        let mut chars = prefix.bytes();
        if !chars
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
            || !chars.all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
            || ["xml", "xmlns"].contains(prefix)
            || !seen.insert(*prefix)
        {
            return Err(invalid());
        }
    }
    // The complete part has already passed the bounded XML parser. Resolve only
    // the root's in-scope prefixes; this never enables MC skip/fallback behavior.
    let text = std::str::from_utf8(bytes).map_err(|_| invalid())?;
    let mut reader = NsReader::from_str(text);
    loop {
        match reader.read_event().map_err(|_| invalid())? {
            Event::Start(_) | Event::Empty(_) => {
                for prefix in prefixes {
                    let name = format!("{prefix}:probe");
                    let (resolved, _) = reader.resolver().resolve_element(QName(name.as_bytes()));
                    match resolved {
                        ResolveResult::Bound(ns)
                            if !ns.as_ref().is_empty()
                                && !ns.as_ref().contains(&b'&')
                                && !ns
                                    .as_ref()
                                    .iter()
                                    .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
                                && ![
                                    W.as_bytes(),
                                    R.as_bytes(),
                                    MC.as_bytes(),
                                    b"http://www.w3.org/XML/1998/namespace",
                                    b"http://www.w3.org/2000/xmlns/",
                                ]
                                .contains(&ns.as_ref()) => {}
                        _ => return Err(invalid()),
                    }
                }
                return Ok(Some(value.clone()));
            }
            Event::Eof => return Err(invalid()),
            _ => (),
        }
    }
}
fn reject_complex(n: &Node) -> Result<(), Error> {
    if n.is(W, "pStyle") && n.attrs.keys().any(|(ns, key)| ns != W || key != "val") {
        return Err(unsupported(
            "Unsupported auxiliary paragraph style attributes",
        ));
    }
    if n.namespace == W && ["hyperlink", "numPr", "sectPr"].contains(&n.name.as_str()) {
        return Err(unsupported(
            "Header/footer hyperlinks, numbering and section declarations are unsupported",
        ));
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
    pub style_reference_bytes: usize,
    pub fields: usize,
    pub field_metadata_bytes: usize,
}
pub(super) fn extract(
    requests: BTreeMap<String, Requested>,
    parts: &BTreeMap<String, Vec<u8>>,
    types: &BTreeMap<String, String>,
    totals: &mut Totals,
    primary_style_ids: &BTreeSet<&str>,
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
        let compatibility_ignorable = compatibility(&root, parts.get(&part).ok_or_else(invalid)?)?;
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
            allow_page_fields: true,
            cached_fields: Vec::new(),
            pictures: None,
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
        totals.fields = totals
            .fields
            .checked_add(links.cached_fields.len())
            .ok_or_else(budget)?;
        for field in &links.cached_fields {
            totals.field_metadata_bytes = totals
                .field_metadata_bytes
                .checked_add(field.stored_instruction.len())
                .ok_or_else(budget)?;
        }
        if totals.fields > fields::MAX_FIELDS
            || totals.field_metadata_bytes > fields::MAX_FIELD_METADATA_BYTES
        {
            return Err(budget());
        }
        for style in &mut links.numbering.paragraph_styles {
            style.primary_style_exists = primary_style_ids.contains(style.style_id.as_str());
            totals.style_reference_bytes = totals
                .style_reference_bytes
                .checked_add(style.style_id.len())
                .ok_or_else(budget)?;
            if totals.style_reference_bytes > MAX_STYLE_REFERENCE_BYTES {
                return Err(budget());
            }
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
            paragraph_styles: links.numbering.paragraph_styles,
            compatibility_ignorable,
            cached_fields: links.cached_fields,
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
         Totals {blocks:0,paragraphs:0,cells:0,text_bytes:0,markdown_bytes:0,breaks:0,xml_nodes:0,style_reference_bytes:0,fields:0,field_metadata_bytes:0})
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
                let result = extract(requests, &parts, &types, &mut totals, &BTreeSet::new());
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
    #[test]
    fn common_style_and_declared_compatibility_are_inert_and_bounded() {
        for exists in [true, false] {
            let (requests, mut parts, types, mut totals) = case();
            parts.insert("word/h.xml".into(),format!(r#"<w:hdr xmlns:w="{W}" xmlns:mc="{MC}" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml" mc:Ignorable="w14"><w:p><w:pPr><w:pStyle w:val="Header"/></w:pPr><w:r><w:t>雪 header</w:t></w:r></w:p></w:hdr>"#).into_bytes());
            let ids = if exists {
                BTreeSet::from(["Header"])
            } else {
                BTreeSet::new()
            };
            let out = extract(requests, &parts, &types, &mut totals, &ids).unwrap();
            assert_eq!(out[0].text, "雪 header");
            assert_eq!(out[0].paragraph_styles[0].primary_style_exists, exists);
            assert_eq!(out[0].paragraph_styles[0].paragraph_index, 0);
            assert_eq!(out[0].compatibility_ignorable.as_deref(), Some("w14"));
        }
        for excess in [false, true] {
            let (requests, mut parts, types, mut totals) = case();
            parts.insert("word/h.xml".into(),format!(r#"<w:hdr xmlns:w="{W}"><w:p><w:pPr><w:pStyle w:val="Header"/></w:pPr></w:p></w:hdr>"#).into_bytes());
            totals.style_reference_bytes = MAX_STYLE_REFERENCE_BYTES - 6 + usize::from(excess);
            assert_eq!(
                extract(requests, &parts, &types, &mut totals, &BTreeSet::new()).is_ok(),
                !excess
            );
        }
    }
    #[test]
    fn ignorable_never_skips_unknown_content_or_undeclared_namespaces() {
        let valid = format!(
            r#"<w:hdr xmlns:w="{W}" xmlns:mc="{MC}" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml" mc:Ignorable="w14"><w:p/></w:hdr>"#
        );
        for bad in [
            valid.replace(
                "http://schemas.microsoft.com/office/word/2010/wordml",
                "http://schemas.openxmlformats.org/wordprocessingm&#108;/2006/main",
            ),
            valid.replace(
                "http://schemas.microsoft.com/office/word/2010/wordml",
                "urn:bad&#32;namespace",
            ),
            valid.replace(
                "http://schemas.microsoft.com/office/word/2010/wordml",
                "urn:bad&#9;namespace",
            ),
            valid.replace("Ignorable=\"w14\"", "Ignorable=\"missing\""),
            valid.replace("Ignorable=\"w14\"", "Ignorable=\"w14 w14\""),
            valid.replace("Ignorable=\"w14\"", "Ignorable=\"w14:bad\""),
            valid.replace("Ignorable=\"w14\"", "Ignorable=\"w\""),
            valid.replace("<w:p/>", "<w14:unknown/>"),
            valid.replace("<w:p/>", "<w:p><w14:unknown/></w:p>"),
            valid.replace("mc:Ignorable=", "mc:MustUnderstand="),
            valid.replace(
                "<w:p/>",
                "<w:p><w:pPr><w:pStyle w:val=\"Header\" bad=\"x\"/></w:pPr></w:p>",
            ),
            valid.replace("<w:p/>", "<w:p><w:pPr><w:pStyle w:val=\"\"/></w:pPr></w:p>"),
        ] {
            let (requests, mut parts, types, mut totals) = case();
            parts.insert("word/h.xml".into(), bad.clone().into_bytes());
            assert!(
                extract(requests, &parts, &types, &mut totals, &BTreeSet::new()).is_err(),
                "{bad}"
            );
        }
    }
    #[test]
    fn compatibility_prefix_budget_has_exact_boundaries() {
        for size in [MAX_IGNORABLE_BYTES, MAX_IGNORABLE_BYTES + 1] {
            let prefix = "x".repeat(size);
            let bytes=format!(r#"<w:hdr xmlns:w="{W}" xmlns:mc="{MC}" xmlns:{prefix}="urn:extension" mc:Ignorable="{prefix}"/>"#).into_bytes();
            let root = xlsx::xml(&bytes).unwrap();
            assert_eq!(
                compatibility(&root, &bytes).is_ok(),
                size == MAX_IGNORABLE_BYTES
            );
        }
        for count in [MAX_IGNORABLE_PREFIXES, MAX_IGNORABLE_PREFIXES + 1] {
            let decls = (0..count)
                .map(|i| format!(r#" xmlns:x{i}="urn:extension:{i}""#))
                .collect::<String>();
            let prefixes = (0..count)
                .map(|i| format!("x{i}"))
                .collect::<Vec<_>>()
                .join(" ");
            let bytes = format!(
                r#"<w:hdr xmlns:w="{W}" xmlns:mc="{MC}"{decls} mc:Ignorable="{prefixes}"/>"#
            )
            .into_bytes();
            let root = xlsx::xml(&bytes).unwrap();
            assert_eq!(
                compatibility(&root, &bytes).is_ok(),
                count == MAX_IGNORABLE_PREFIXES
            );
        }
    }
    #[test]
    fn field_count_and_instruction_metadata_share_document_budget() {
        for (which, limit, added) in [
            ("count", fields::MAX_FIELDS, 1),
            ("metadata", fields::MAX_FIELD_METADATA_BYTES, 4),
        ] {
            for excess in [false, true] {
                let (requests, mut parts, types, mut totals) = case();
                parts.insert("word/h.xml".into(),format!(r#"<w:hdr xmlns:w="{W}"><w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>PAGE</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t/></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p></w:hdr>"#).into_bytes());
                if which == "count" {
                    totals.fields = limit - added + usize::from(excess);
                } else {
                    totals.field_metadata_bytes = limit - added + usize::from(excess);
                }
                let result = extract(requests, &parts, &types, &mut totals, &BTreeSet::new());
                assert_eq!(result.is_ok(), !excess, "{which}");
                if let Err(e) = result {
                    assert_eq!(e.exit_code, 4);
                }
            }
        }
    }
}
