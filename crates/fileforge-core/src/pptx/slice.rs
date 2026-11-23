use super::{
    budget, charge, invalid, mapped, selected_indices, slide_entries, unsupported, A, MAIN_TYPE,
    MAX_RELATIONSHIPS, MAX_RELATIONSHIP_BYTES, P, R, REL, SLIDE_TYPE,
};
use crate::{ooxml_compat::OoxmlOptions, xlsx, Error};
use quick_xml::{
    events::{BytesStart, Event},
    name::ResolveResult,
    NsReader,
};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    io::{Cursor, Write},
};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

const TYPES: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const SECTION_NS: &str = "http://schemas.microsoft.com/office/powerpoint/2010/main";

pub const MAX_INPUT_BYTES: u64 = crate::ooxml_compat::MAX_COMPAT_INPUT_BYTES;
pub const MAX_OUTPUT_BYTES: u64 = 128 * 1024 * 1024;

pub struct Slice {
    pub bytes: Vec<u8>,
    pub source_slide_count: usize,
    pub slides: Vec<usize>,
    pub dropped_root_relationships: usize,
    pub dropped_presentation_settings: usize,
    pub dropped_slide_relationships: usize,
}

struct Relationship<'a> {
    id: &'a str,
    kind: &'a str,
    target: Option<String>,
}

fn relationships<'a>(
    root: &'a xlsx::Node,
    directory: &str,
    relation_count: &mut usize,
    relation_bytes: &mut usize,
) -> Result<BTreeMap<&'a str, Relationship<'a>>, Error> {
    if !root.is(REL, "Relationships") {
        return Err(invalid());
    }
    xlsx::structural(root).map_err(mapped)?;
    let mut relations = BTreeMap::new();
    for node in &root.children {
        if !node.is(REL, "Relationship") || !node.children.is_empty() {
            return Err(invalid());
        }
        xlsx::structural(node).map_err(mapped)?;
        let id = node.required("Id").map_err(mapped)?;
        let kind = node.required("Type").map_err(mapped)?;
        let raw = node.required("Target").map_err(mapped)?;
        if id.is_empty() || kind.is_empty() || raw.is_empty() {
            return Err(invalid());
        }
        charge(relation_count, 1, MAX_RELATIONSHIPS)?;
        charge(
            relation_bytes,
            id.len() + kind.len() + raw.len(),
            MAX_RELATIONSHIP_BYTES,
        )?;
        let target = match node.attr("TargetMode").unwrap_or("Internal") {
            "Internal" => Some(xlsx::resolve(directory, raw).map_err(mapped)?),
            "External" => None,
            _ => return Err(invalid()),
        };
        if relations
            .insert(id, Relationship { id, kind, target })
            .is_some()
        {
            return Err(invalid());
        }
    }
    Ok(relations)
}

pub fn export(source: Vec<u8>, spec: &str) -> Result<Slice, Error> {
    if source.len() as u64 > MAX_INPUT_BYTES {
        return Err(budget());
    }
    // Reuse complete ZIP admission, CRC verification and decompression budgets;
    // the extraction compatibility normalizer would remove needed layout parts.
    let parts = xlsx::decode_unmodified_parts(&source, &OoxmlOptions::lossy(MAX_INPUT_BYTES))
        .map_err(mapped)?;
    if parts.keys().any(|p| {
        p.rsplit('/')
            .next()
            .is_some_and(|leaf| leaf.eq_ignore_ascii_case("vbaProject.bin"))
    }) {
        return Err(unsupported("Macro-enabled PPTX packages are unsupported"));
    }
    let types_xml = xlsx::part_xml(&parts, "[Content_Types].xml").map_err(mapped)?;
    let types = xlsx::ContentTypes::parse(&types_xml).map_err(mapped)?;
    let root_xml = xlsx::part_xml(&parts, "_rels/.rels").map_err(mapped)?;
    let (mut relation_count, mut relation_bytes) = (0, 0);
    let root = relationships(&root_xml, "", &mut relation_count, &mut relation_bytes)?;
    let office_type = format!("{R}/officeDocument");
    let mut main_edges = root.values().filter(|r| r.kind == office_type);
    let main_rel = main_edges.next().ok_or_else(invalid)?;
    let main = main_rel.target.as_deref().ok_or_else(invalid)?;
    if main_edges.next().is_some() || types.declared(main) != Some(MAIN_TYPE) {
        return Err(unsupported(
            "Expected one Transitional PPTX presentation part",
        ));
    }
    let presentation = xlsx::part_xml(&parts, main).map_err(mapped)?;
    let (dir, main_rels_name) = relation_path(main);
    let main_rels_xml = xlsx::part_xml(&parts, &main_rels_name).map_err(mapped)?;
    let main_rels = relationships(
        &main_rels_xml,
        dir,
        &mut relation_count,
        &mut relation_bytes,
    )?;
    let slide_kind = format!("{R}/slide");
    let entries = slide_entries(&presentation, &types.overrides, |id| {
        let mapping = main_rels.get(id).ok_or_else(invalid)?;
        let target = mapping.target.as_deref().ok_or_else(invalid)?;
        if mapping.kind != slide_kind || !parts.contains_key(target) {
            return Err(invalid());
        }
        Ok(target)
    })?;
    let selected = selected_indices(spec, entries.len())?;
    let mut result = Slice {
        bytes: Vec::new(),
        source_slide_count: entries.len(),
        slides: selected.iter().copied().collect(),
        dropped_root_relationships: 0,
        dropped_presentation_settings: 0,
        dropped_slide_relationships: 0,
    };
    if selected.len() == entries.len() {
        result.bytes = source;
        return Ok(result);
    }

    let selected_ids: BTreeSet<_> = selected.iter().map(|n| entries[n - 1].0).collect();
    let selected_targets: BTreeSet<_> = selected.iter().map(|n| entries[n - 1].1).collect();
    let mut presentation_settings = 0;
    let mut in_slide_list = false;
    let rewritten_main = rewrite(&parts[main], |reader, element, depth| {
        if depth == 1 {
            in_slide_list = named(reader, element, P, "sldIdLst");
        }
        if depth == 2 && in_slide_list && named(reader, element, P, "sldId") {
            let id = attr(reader, element, "", "id")?
                .and_then(|value| value.parse::<u32>().ok())
                .ok_or_else(invalid)?;
            return Ok(!selected_ids.contains(&id));
        }
        let removal = (depth == 1 && named(reader, element, P, "custShowLst"))
            || named(reader, element, SECTION_NS, "sectionLst");
        presentation_settings += usize::from(removal);
        Ok(removal)
    })?;
    let mut rewrites = BTreeMap::from([
        (main.to_owned(), rewritten_main),
        (
            "_rels/.rels".into(),
            rewrite_relationships(&parts["_rels/.rels"], |id| id != main_rel.id)?,
        ),
    ]);
    result.dropped_root_relationships = root.len() - 1;
    result.dropped_presentation_settings = presentation_settings;
    let mut retained = BTreeSet::from(["_rels/.rels".to_owned(), main.to_owned()]);
    let mut pending = VecDeque::from([main.to_owned()]);
    while let Some(part) = pending.pop_front() {
        let (dir, rels_name) = relation_path(&part);
        let Some(rels_bytes) = parts.get(&rels_name) else {
            continue;
        };
        let tree;
        let opened;
        let rels = if part == main {
            &main_rels
        } else {
            tree = xlsx::xml(rels_bytes).map_err(mapped)?;
            opened = relationships(&tree, dir, &mut relation_count, &mut relation_bytes)?;
            &opened
        };
        let mut remove = BTreeSet::new();
        for relation in rels.values() {
            let Some(target) = relation.target.as_deref() else {
                continue;
            };
            if part == main
                && matches!(
                    relation.kind.rsplit('/').next(),
                    Some("viewProps" | "presProps")
                )
            {
                remove.insert(relation.id);
                result.dropped_presentation_settings += 1;
                continue;
            }
            if (relation.kind == slide_kind || types.declared(target) == Some(SLIDE_TYPE))
                && !selected_targets.contains(target)
            {
                remove.insert(relation.id);
                if part != main {
                    result.dropped_slide_relationships += 1;
                }
                continue;
            }
            if !parts.contains_key(target) || types.declared(target).is_none() {
                return Err(invalid());
            }
            if retained.insert(target.to_owned()) {
                pending.push_back(target.to_owned());
            }
        }

        if remove.len() != rels.len() {
            retained.insert(rels_name.clone());
            if !remove.is_empty() {
                rewrites.insert(
                    rels_name,
                    rewrite_relationships(rels_bytes, |id| remove.contains(id))?,
                );
            }
        }
        if part != main && !remove.is_empty() && part.ends_with(".xml") {
            rewrites.insert(
                part.clone(),
                rewrite(&parts[&part], |reader, element, _| {
                    if ["hlinkClick", "hlinkMouseOver", "hlinkHover"]
                        .iter()
                        .any(|name| named(reader, element, A, name))
                    {
                        return Ok(attr(reader, element, R, "id")?
                            .is_some_and(|id| remove.contains(id.as_str())));
                    }
                    Ok(false)
                })?,
            );
        }
    }
    rewrites.insert(
        "[Content_Types].xml".into(),
        rewrite(&parts["[Content_Types].xml"], |reader, element, depth| {
            if depth == 1 && named(reader, element, TYPES, "Override") {
                let name = attr(reader, element, "", "PartName")?.ok_or_else(invalid)?;
                return Ok(!retained.contains(&xlsx::resolve("", &name).map_err(mapped)?));
            }
            Ok(false)
        })?,
    );
    retained.insert("[Content_Types].xml".into());
    drop(parts);

    let mut source_zip = ZipArchive::new(Cursor::new(source)).map_err(|_| invalid())?;
    let mut output = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for name in retained {
        if let Some(bytes) = rewrites.remove(&name) {
            output.start_file(&name, options).map_err(|_| invalid())?;
            output.write_all(&bytes).map_err(|_| invalid())?;
        } else {
            output
                .raw_copy_file(source_zip.by_name(&name).map_err(|_| invalid())?)
                .map_err(|_| invalid())?;
        }
    }
    result.bytes = output.finish().map_err(|_| invalid())?.into_inner();
    if result.bytes.len() as u64 > MAX_OUTPUT_BYTES {
        return Err(budget());
    }
    Ok(result)
}

fn relation_path(part: &str) -> (&str, String) {
    match part.rsplit_once('/') {
        Some((dir, leaf)) => (dir, format!("{dir}/_rels/{leaf}.rels")),
        None => ("", format!("_rels/{part}.rels")),
    }
}

fn named(reader: &NsReader<&[u8]>, element: &BytesStart<'_>, ns: &str, local: &str) -> bool {
    element.local_name().as_ref() == local.as_bytes()
        && matches!(reader.resolver().resolve_element(element.name()).0,
            ResolveResult::Bound(namespace) if namespace.as_ref() == ns.as_bytes())
}

fn attr(
    reader: &NsReader<&[u8]>,
    element: &BytesStart<'_>,
    ns: &str,
    local: &str,
) -> Result<Option<String>, Error> {
    for attribute in element.attributes() {
        let attribute = attribute.map_err(|_| invalid())?;
        let resolved = reader.resolver().resolve_attribute(attribute.key).0;
        if attribute.key.local_name().as_ref() == local.as_bytes()
            && match resolved {
                ResolveResult::Bound(namespace) => namespace.as_ref() == ns.as_bytes(),
                ResolveResult::Unbound => ns.is_empty(),
                ResolveResult::Unknown(_) => false,
            }
        {
            return attribute
                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .map(|value| Some(value.into_owned()))
                .map_err(|_| invalid());
        }
    }
    Ok(None)
}

fn rewrite_relationships(
    xml: &[u8],
    mut remove: impl FnMut(&str) -> bool,
) -> Result<Vec<u8>, Error> {
    rewrite(xml, |reader, element, depth| {
        if depth != 1 || !named(reader, element, REL, "Relationship") {
            return Ok(false);
        }
        let id = attr(reader, element, "", "Id")?.ok_or_else(invalid)?;
        Ok(remove(&id))
    })
}

// Remove raw element spans while preserving unaffected XML, including namespace
// prefixes and extension attributes unknown to the extraction parser.
fn rewrite(
    xml: &[u8],
    mut remove: impl FnMut(&NsReader<&[u8]>, &BytesStart<'_>, usize) -> Result<bool, Error>,
) -> Result<Vec<u8>, Error> {
    const UTF8_BOM: &[u8] = b"\xef\xbb\xbf";
    let mut out = Vec::new();
    // The reader skips the BOM before counting positions. Slice the same
    // BOM-free input that it counts, then keep the marker in the output.
    let xml = if let Some(payload) = xml.strip_prefix(UTF8_BOM) {
        out.extend_from_slice(UTF8_BOM);
        payload
    } else {
        xml
    };
    let mut reader = NsReader::from_reader(xml);
    let mut previous = 0;
    let mut depth = 0usize;
    loop {
        let start = reader.buffer_position() as usize;
        let (element, empty) = match reader.read_event().map_err(|_| invalid())? {
            Event::Start(element) => (element, false),
            Event::Empty(element) => (element, true),
            Event::End(_) => {
                depth = depth.checked_sub(1).ok_or_else(invalid)?;
                continue;
            }
            Event::DocType(_) => return Err(Error::security("DOCTYPE is unsupported in OOXML")),
            Event::Eof => break,
            _ => continue,
        };
        if remove(&reader, &element, depth)? {
            if !empty {
                reader.read_to_end(element.name()).map_err(|_| invalid())?;
            }
            out.extend_from_slice(&xml[previous..start]);
            previous = reader.buffer_position() as usize;
        } else if !empty {
            depth += 1;
        }
    }
    if depth != 0 {
        return Err(invalid());
    }
    out.extend_from_slice(&xml[previous..]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let content_types = format!(
            r#"<Types xmlns="{TYPES}">
          <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
          <Default Extension="xml" ContentType="application/xml"/>
          <Default Extension="png" ContentType="image/png"/>
          <Override PartName="/ppt/presentation.xml" ContentType="{MAIN_TYPE}"/>
          <Override PartName="/ppt/slides/a.xml" ContentType="{SLIDE_TYPE}"/>
          <Override PartName="/ppt/slides/b.xml" ContentType="{SLIDE_TYPE}"/>
          <Override PartName="/ppt/slides/c.xml" ContentType="{SLIDE_TYPE}"/>
        </Types>"#
        );
        let root_relationships = format!(
            r#"<Relationships xmlns="{REL}">
            <Relationship Id="rDeck" Type="{R}/officeDocument" Target="ppt/presentation.xml"/>
            <Relationship Id="rCore" Type="{R}/metadata/core-properties" Target="docProps/core.xml"/>
        </Relationships>"#
        );
        let main = format!(
            r#"<p:presentation xmlns:p="{P}" xmlns:r="{R}" xmlns:p14="{SECTION_NS}">
            <p:sldIdLst><p:sldId id="256" r:id="rA"/><p:sldId id="260" r:id="rB"/><p:sldId id="261" r:id="rC"/></p:sldIdLst>
            <p:sldSz cx="8000" cy="9000"/><p:custShowLst><p:custShow/></p:custShowLst>
            <p:extLst><p:ext uri="sections"><p14:sectionLst/></p:ext></p:extLst>
        </p:presentation>"#
        );
        let presentation_relationships = format!(
            r#"<Relationships xmlns="{REL}">
            <Relationship Id="rA" Type="{R}/slide" Target="slides/a.xml"/>
            <Relationship Id="rB" Type="{R}/slide" Target="slides/b.xml"/>
            <Relationship Id="rC" Type="{R}/slide" Target="slides/c.xml"/>
            <Relationship Id="rView" Type="{R}/viewProps" Target="view.xml"/>
        </Relationships>"#
        );
        let slide_relationships = format!(
            r#"<Relationships xmlns="{REL}">
            <Relationship Id="rLinked" Type="{R}/slide" Target="b.xml"/>
            <Relationship Id="rNotes" Type="{R}/notesSlide" Target="../notes/notes.xml"/>
            <Relationship Id="rPicture" Type="{R}/image" Target="../media/kept.png"/>
            <Relationship Id="rExternal" Type="{R}/hyperlink" Target="https://example.invalid/" TargetMode="External"/>
        </Relationships>"#
        );
        let a = format!(
            r#"<p:sld xmlns:p="{P}" xmlns:a="{A}" xmlns:r="{R}"><a:hlinkClick r:id="rLinked"/><a:hlinkClick r:id="rExternal"/><a:blip r:embed="rPicture"/><a:t>Selected A</a:t></p:sld>"#
        );
        let b = format!(r#"<p:sld xmlns:p="{P}"><p:cSld name="Discarded B"/></p:sld>"#);
        let c = format!(r#"<p:sld xmlns:p="{P}" show="0"><p:cSld name="Hidden C"/></p:sld>"#);
        let notes_relationships = format!(
            r#"<Relationships xmlns="{REL}"><Relationship Id="rBack" Type="{R}/slide" Target="../slides/a.xml"/></Relationships>"#
        );
        for (name, content) in [
            ("[Content_Types].xml", content_types),
            ("_rels/.rels", format!("\u{feff}{root_relationships}")),
            ("ppt/presentation.xml", main),
            (
                "ppt/_rels/presentation.xml.rels",
                presentation_relationships,
            ),
            ("ppt/slides/a.xml", a),
            ("ppt/slides/b.xml", b),
            ("ppt/slides/c.xml", c),
            ("ppt/slides/_rels/a.xml.rels", slide_relationships),
            (
                "ppt/notes/notes.xml",
                "<simple>Speaker notes</simple>".into(),
            ),
            ("ppt/notes/_rels/notes.xml.rels", notes_relationships),
            ("ppt/view.xml", "<view/>".into()),
            ("docProps/core.xml", "<properties/>".into()),
            ("ppt/media/kept.png", "opaque selected asset".into()),
            ("ppt/media/orphan.png", "opaque discarded asset".into()),
        ] {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(content.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn selected_parts_keep_layout_and_drop_removed_slide_links() {
        let source = fixture();
        let original =
            xlsx::decode_unmodified_parts(&source, &OoxmlOptions::lossy(MAX_INPUT_BYTES)).unwrap();
        let slice = export(source, "3,1").unwrap();
        assert_eq!(slice.source_slide_count, 3);
        assert_eq!(slice.slides, [1, 3]);
        assert_eq!(slice.dropped_root_relationships, 1);
        assert_eq!(slice.dropped_presentation_settings, 3);
        assert_eq!(slice.dropped_slide_relationships, 1);
        let parts =
            xlsx::decode_unmodified_parts(&slice.bytes, &OoxmlOptions::lossy(MAX_INPUT_BYTES))
                .unwrap();
        assert!(parts["_rels/.rels"].starts_with(b"\xef\xbb\xbf"));
        let root = xlsx::xml(&parts["_rels/.rels"]).unwrap();
        assert_eq!(root.children.len(), 1);
        assert_eq!(root.children[0].attr("Id"), Some("rDeck"));
        let main = str::from_utf8(&parts["ppt/presentation.xml"]).unwrap();
        assert!(main.contains(r#"cx="8000" cy="9000""#));
        assert!(main.find("rA").unwrap() < main.find("rC").unwrap());
        assert!(
            !main.contains("rB") && !main.contains("custShowLst") && !main.contains("sectionLst")
        );
        let a = str::from_utf8(&parts["ppt/slides/a.xml"]).unwrap();
        assert!(a.contains("Selected A") && a.contains("rExternal") && !a.contains("rLinked"));
        for path in [
            "ppt/slides/c.xml",
            "ppt/notes/notes.xml",
            "ppt/media/kept.png",
            "ppt/notes/_rels/notes.xml.rels",
        ] {
            assert_eq!(parts[path], original[path]);
        }
        for path in [
            "ppt/slides/b.xml",
            "ppt/media/orphan.png",
            "ppt/view.xml",
            "docProps/core.xml",
        ] {
            assert!(!parts.contains_key(path), "{path}");
        }
        assert!(!str::from_utf8(&parts["[Content_Types].xml"])
            .unwrap()
            .contains("slides/b.xml"));
        assert_eq!(
            export(slice.bytes.clone(), "1-2").unwrap().bytes,
            slice.bytes
        );
    }

    #[test]
    fn all_slides_are_an_exact_copy_and_invalid_selection_fails() {
        let bytes = fixture();
        assert_eq!(export(bytes.clone(), "1-3").unwrap().bytes, bytes);
        assert_eq!(
            export(bytes, "2,2").err().unwrap().code,
            "invalid_slide_selection"
        );
    }
}
