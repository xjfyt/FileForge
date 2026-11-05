//! Explicit body-inline DrawingML picture references, not layout or decoded pixels.
use super::*;
use std::collections::BTreeSet;
pub const MAX_PICTURES: usize = 10_000;
pub const MAX_METADATA_BYTES: usize = 1024 * 1024;
const WP: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const PIC: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";
#[derive(Debug, Serialize)]
pub struct Picture {
    pub index: usize,
    pub paragraph_index: usize,
    pub start_byte: usize,
    pub end_byte: usize,
    pub relationship_id: String,
    pub part: String,
    pub declared_content_type: String,
    pub drawing_id: u32,
    pub drawing_name: String,
    pub drawing_title: Option<String>,
    pub drawing_description: Option<String>,
    pub picture_name: String,
    pub picture_title: Option<String>,
    pub picture_description: Option<String>,
    pub image_payload_verified: bool,
    pub image_decoded: bool,
}
pub(super) struct Context<'a> {
    pub relations: &'a BTreeMap<String, Relation>,
    pub types: &'a xlsx::ContentTypes,
    items: Vec<Picture>,
    used: BTreeSet<String>,
    ids: BTreeSet<u32>,
    bytes: usize,
}
fn attrs(n: &Node, names: &[&str]) -> Result<(), Error> {
    if n.attrs
        .keys()
        .any(|(ns, key)| !ns.is_empty() || !names.contains(&key.as_str()))
    {
        return Err(unsupported("Unsupported inline picture attributes"));
    }
    Ok(())
}
fn children(n: &Node, names: &[(&str, &str)]) -> Result<(), Error> {
    structural(n)?;
    let mut previous = None;
    for c in &n.children {
        let i = names
            .iter()
            .position(|(ns, name)| c.is(ns, name))
            .ok_or_else(|| unsupported("Unsupported inline picture content"))?;
        if previous.is_some_and(|p| p >= i) {
            return Err(invalid());
        }
        previous = Some(i);
    }
    Ok(())
}
fn one<'a>(n: &'a Node, ns: &str, name: &str) -> Result<&'a Node, Error> {
    n.children
        .iter()
        .find(|c| c.is(ns, name))
        .ok_or_else(invalid)
}
fn leaf(n: &Node, names: &[&str]) -> Result<(), Error> {
    children(n, &[])?;
    attrs(n, names)
}
fn number(n: &Node, key: &str, signed: bool) -> Result<(), Error> {
    let s = n.required(key).map_err(mapped)?;
    if signed {
        s.parse::<i32>().map_err(|_| invalid())?;
    } else {
        s.parse::<u32>().map_err(|_| invalid())?;
    }
    Ok(())
}
fn boolean(n: &Node, key: &str) -> Result<(), Error> {
    if n.attr(key)
        .is_some_and(|v| !matches!(v, "0" | "1" | "true" | "false" | "on" | "off"))
    {
        return Err(invalid());
    }
    Ok(())
}
fn rectangle(n: &Node) -> Result<(), Error> {
    leaf(n, &["l", "t", "r", "b"])?;
    for key in ["l", "t", "r", "b"] {
        if let Some(value) = n.attr(key) {
            let value = value.parse::<i32>().map_err(|_| invalid())?;
            if !(-100000..=100000).contains(&value) {
                return Err(unsupported(
                    "Inline picture crop declaration exceeds supported range",
                ));
            }
        }
    }
    Ok(())
}
fn locks(n: &Node, name: &str) -> Result<(), Error> {
    attrs(n, &[])?;
    children(n, &[(A, name)])?;
    if let Some(lock) = n.children.first() {
        leaf(lock, &["noChangeAspect"])?;
        boolean(lock, "noChangeAspect")?;
    }
    Ok(())
}
impl<'a> Context<'a> {
    pub fn new(relations: &'a BTreeMap<String, Relation>, types: &'a xlsx::ContentTypes) -> Self {
        Self {
            relations,
            types,
            items: Vec::new(),
            used: BTreeSet::new(),
            ids: BTreeSet::new(),
            bytes: 0,
        }
    }
    pub fn record(
        &mut self,
        n: &Node,
        paragraph_index: usize,
        start_byte: usize,
    ) -> Result<String, Error> {
        if self.items.len() >= MAX_PICTURES {
            return Err(budget());
        }
        attrs(n, &[])?;
        children(n, &[(WP, "inline")])?;
        let inline = one(n, WP, "inline")?;
        attrs(inline, &["distT", "distB", "distL", "distR"])?;
        for key in ["distT", "distB", "distL", "distR"] {
            if inline.attr(key).is_some() {
                number(inline, key, false)?;
            }
        }
        children(
            inline,
            &[
                (WP, "extent"),
                (WP, "effectExtent"),
                (WP, "docPr"),
                (WP, "cNvGraphicFramePr"),
                (A, "graphic"),
            ],
        )?;
        let extent = one(inline, WP, "extent")?;
        leaf(extent, &["cx", "cy"])?;
        number(extent, "cx", false)?;
        number(extent, "cy", false)?;
        if let Some(effect) = inline.children.iter().find(|c| c.is(WP, "effectExtent")) {
            leaf(effect, &["l", "t", "r", "b"])?;
            for key in ["l", "t", "r", "b"] {
                number(effect, key, true)?;
            }
        }
        let docpr = one(inline, WP, "docPr")?;
        leaf(docpr, &["id", "name", "title", "descr"])?;
        let drawing_id = docpr
            .required("id")
            .map_err(mapped)?
            .parse::<u32>()
            .map_err(|_| invalid())?;
        if drawing_id == 0 || !self.ids.insert(drawing_id) {
            return Err(invalid());
        }
        docpr.required("name").map_err(mapped)?;
        if let Some(frame) = inline
            .children
            .iter()
            .find(|c| c.is(WP, "cNvGraphicFramePr"))
        {
            locks(frame, "graphicFrameLocks")?;
        }
        let graphic = one(inline, A, "graphic")?;
        attrs(graphic, &[])?;
        children(graphic, &[(A, "graphicData")])?;
        let data = one(graphic, A, "graphicData")?;
        attrs(data, &["uri"])?;
        if data.attr("uri") != Some(PIC) {
            return Err(unsupported("Only inline DrawingML pictures are supported"));
        }
        children(data, &[(PIC, "pic")])?;
        let pic = one(data, PIC, "pic")?;
        attrs(pic, &[])?;
        children(pic, &[(PIC, "nvPicPr"), (PIC, "blipFill"), (PIC, "spPr")])?;
        let nv = one(pic, PIC, "nvPicPr")?;
        attrs(nv, &[])?;
        children(nv, &[(PIC, "cNvPr"), (PIC, "cNvPicPr")])?;
        let info = one(nv, PIC, "cNvPr")?;
        leaf(info, &["id", "name", "title", "descr"])?;
        number(info, "id", false)?;
        info.required("name").map_err(mapped)?;
        locks(one(nv, PIC, "cNvPicPr")?, "picLocks")?;
        let fill = one(pic, PIC, "blipFill")?;
        attrs(fill, &[])?;
        children(fill, &[(A, "blip"), (A, "srcRect"), (A, "stretch")])?;
        let blip = one(fill, A, "blip")?;
        children(blip, &[])?;
        if blip
            .attrs
            .keys()
            .any(|(ns, key)| !((ns == R && key == "embed") || (ns.is_empty() && key == "cstate")))
        {
            return Err(unsupported(
                "Linked or extended inline pictures are unsupported",
            ));
        }
        if blip
            .attr("cstate")
            .is_some_and(|v| !matches!(v, "email" | "screen" | "print" | "hqprint" | "none"))
        {
            return Err(invalid());
        }
        let id = blip
            .attrs
            .get(&(R.into(), "embed".into()))
            .ok_or_else(invalid)?;
        let relation = self.relations.get(id).ok_or_else(invalid)?;
        if relation.kind != format!("{R}/image") || relation.mode != "Internal" {
            return Err(invalid());
        }
        if let Some(overridden) = self.types.overrides.get(&relation.target) {
            if let Some(extension) = relation
                .target
                .rsplit('/')
                .next()
                .and_then(|leaf| leaf.rsplit_once('.'))
                .map(|(_, ext)| ext.to_ascii_lowercase())
            {
                if self
                    .types
                    .defaults
                    .get(&extension)
                    .is_some_and(|default| default != overridden)
                {
                    return Err(invalid());
                }
            }
        }
        let mime = self.types.declared(&relation.target).ok_or_else(invalid)?;
        if !["image/png", "image/jpeg"].contains(&mime) {
            return Err(unsupported(
                "Only declared PNG/JPEG inline pictures are supported",
            ));
        }
        if let Some(rect) = fill.children.iter().find(|c| c.is(A, "srcRect")) {
            rectangle(rect)?;
        }
        let stretch = one(fill, A, "stretch")?;
        attrs(stretch, &[])?;
        children(stretch, &[(A, "fillRect")])?;
        rectangle(one(stretch, A, "fillRect")?)?;
        let shape = one(pic, PIC, "spPr")?;
        attrs(shape, &[])?;
        children(shape, &[(A, "xfrm"), (A, "prstGeom")])?;
        if let Some(transform) = shape.children.iter().find(|c| c.is(A, "xfrm")) {
            attrs(transform, &["rot", "flipH", "flipV"])?;
            if transform.attr("rot").is_some() {
                number(transform, "rot", true)?;
            }
            boolean(transform, "flipH")?;
            boolean(transform, "flipV")?;
            children(transform, &[(A, "off"), (A, "ext")])?;
            let off = one(transform, A, "off")?;
            leaf(off, &["x", "y"])?;
            number(off, "x", true)?;
            number(off, "y", true)?;
            let ext = one(transform, A, "ext")?;
            leaf(ext, &["cx", "cy"])?;
            number(ext, "cx", false)?;
            number(ext, "cy", false)?;
        }
        let geom = one(shape, A, "prstGeom")?;
        attrs(geom, &["prst"])?;
        if geom.attr("prst") != Some("rect") {
            return Err(unsupported(
                "Only rectangular inline picture geometry declarations are supported",
            ));
        }
        children(geom, &[(A, "avLst")])?;
        if let Some(adjustments) = geom.children.first() {
            leaf(adjustments, &[])?;
        }
        self.used.insert(id.clone());
        let mut bytes = id.len() + relation.target.len() + mime.len();
        for props in [docpr, info] {
            for key in ["name", "title", "descr"] {
                bytes = bytes
                    .checked_add(props.attr(key).map_or(0, str::len))
                    .ok_or_else(budget)?;
            }
        }
        self.bytes = self.bytes.checked_add(bytes).ok_or_else(budget)?;
        if self.bytes > MAX_METADATA_BYTES {
            return Err(budget());
        }
        let index = self.items.len() + 1;
        let marker = format!("[Picture {index}: image content not extracted]");
        self.items.push(Picture {
            index,
            paragraph_index,
            start_byte,
            end_byte: start_byte + marker.len(),
            relationship_id: id.clone(),
            part: relation.target.clone(),
            declared_content_type: mime.into(),
            drawing_id,
            drawing_name: docpr.attr("name").unwrap().into(),
            drawing_title: docpr.attr("title").map(str::to_owned),
            drawing_description: docpr.attr("descr").map(str::to_owned),
            picture_name: info.attr("name").unwrap().into(),
            picture_title: info.attr("title").map(str::to_owned),
            picture_description: info.attr("descr").map(str::to_owned),
            image_payload_verified: false,
            image_decoded: false,
        });
        Ok(marker)
    }
    pub fn finish(self) -> Result<Vec<Picture>, Error> {
        for (id, r) in self.relations {
            if r.kind == format!("{R}/image") && !self.used.contains(id) {
                return Err(unsupported(
                    "Unreferenced main-document image relationships are unsupported",
                ));
            }
        }
        Ok(self.items)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    fn drawing(id: u32) -> String {
        format!(
            r#"<w:drawing xmlns:wp="{WP}" xmlns:a="{A}" xmlns:pic="{PIC}"><wp:inline distT="0"><wp:extent cx="914400" cy="457200"/><wp:docPr id="{id}" name="drawing" descr="PRIVATE_ALT"/><wp:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect="1"/></wp:cNvGraphicFramePr><a:graphic><a:graphicData uri="{PIC}"><pic:pic><pic:nvPicPr><pic:cNvPr id="0" name="picture"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="image"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing>"#
        )
    }
    fn parts(body: &str) -> BTreeMap<String, Vec<u8>> {
        let mut parts = BTreeMap::new();
        let png = xlsx::decode_parts(include_bytes!(
            "../../tests/fixtures/picture-reference.pptx"
        ))
        .unwrap()
        .into_iter()
        .find(|(name, _)| name.ends_with(".png"))
        .unwrap()
        .1;
        for (name, data) in [
            (
                "[Content_Types].xml",
                format!(
                    r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/word/document.xml" ContentType="{DOC_TYPE}"/><Override PartName="/word/media/picture.bin" ContentType="image/png"/></Types>"#
                ),
            ),
            (
                "_rels/.rels",
                format!(
                    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="doc" Type="{R}/officeDocument" Target="word/document.xml"/></Relationships>"#
                ),
            ),
            (
                "word/_rels/document.xml.rels",
                format!(
                    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="image" Type="{R}/image" Target="media/picture.bin"/></Relationships>"#
                ),
            ),
            (
                "word/document.xml",
                format!(
                    r#"<w:document xmlns:w="{W}" xmlns:r="{R}"><w:body>{body}</w:body></w:document>"#
                ),
            ),
        ] {
            parts.insert(name.into(), data.into_bytes());
        }
        parts.insert("word/media/picture.bin".into(), png);
        parts
    }
    fn archive(parts: &BTreeMap<String, Vec<u8>>) -> Vec<u8> {
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in parts {
            z.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            z.write_all(data).unwrap();
        }
        z.finish().unwrap().into_inner()
    }
    #[test]
    fn inline_unicode_spans_tables_and_repeated_part_export() {
        let body=format!("<w:p><w:r><w:t>雪😀</w:t>{}<w:t>é</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r>{}</w:r></w:p></w:tc></w:tr></w:tbl>",drawing(1),drawing(2));
        let parts = parts(&body);
        assert!(parse_parts(&parts, false, false).is_err());
        let doc = parse_parts(&parts, false, true).unwrap();
        let pictures = doc.pictures.unwrap();
        assert_eq!(pictures.len(), 2);
        assert_eq!(pictures[0].start_byte, 7);
        assert_eq!(pictures[1].paragraph_index, 1);
        assert!(!doc.text.contains("PRIVATE_ALT"));
        assert!(doc.text.contains("[Picture 2:"));
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("doc"), archive(&parts)).unwrap();
        let policy = Policy::new(dir.path(), 64 * 1024 * 1024).unwrap();
        let image = crate::docx_image::extract(&policy, Path::new("doc"), 2);
        assert_eq!(image.report.exit_code, 0, "{:?}", image.report.diagnostics);
        assert_eq!(image.metadata.unwrap().references.len(), 2);
        assert_eq!(image.bytes.unwrap(), parts["word/media/picture.bin"]);
        let mut jpeg = parts;
        *jpeg.get_mut("word/media/picture.bin").unwrap() =
            include_bytes!("../../tests/fixtures/encoder-baseline-rgb.jpg").to_vec();
        let types = String::from_utf8(jpeg["[Content_Types].xml"].clone())
            .unwrap()
            .replace("image/png", "image/jpeg");
        jpeg.insert("[Content_Types].xml".into(), types.into_bytes());
        std::fs::write(dir.path().join("doc"), archive(&jpeg)).unwrap();
        let image = crate::docx_image::extract(&policy, Path::new("doc"), 1);
        assert_eq!(image.report.exit_code, 0);
        assert!(!image.metadata.unwrap().jpeg.unwrap().entropy_data_validated);
    }
    #[test]
    fn unsupported_drawing_and_malicious_relations_fail_entirely() {
        let valid = drawing(1);
        for bad in [
            valid.replace("wp:inline", "wp:anchor"),
            valid.replace("r:embed", "r:link"),
            valid.replace("noChangeAspect=\"1\"", "unknown=\"1\""),
            valid.replace(
                "<a:blip r:embed=\"image\"/>",
                "<a:blip r:embed=\"image\"><a:extLst/></a:blip>",
            ),
            valid.replace("<a:avLst/>", "<a:avLst><a:gd/></a:avLst>"),
            valid.replace(
                "http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic>",
                "urn:wrong\"><pic:pic>",
            ),
        ] {
            let p = parts(&format!("<w:p><w:r><w:t>prefix</w:t>{bad}</w:r></w:p>"));
            assert!(parse_parts(&p, false, true).is_err());
        }
        let body = format!("<w:p><w:r>{valid}{valid}</w:r></w:p>");
        assert!(parse_parts(&parts(&body), false, true).is_err());
        for replace in [
            "Target=\"https://invalid/\" TargetMode=\"External\"",
            "Target=\"../../escape\"",
            "Target=\"missing.png\"",
        ] {
            let mut p = parts(&format!("<w:p><w:r>{valid}</w:r></w:p>"));
            let rel = String::from_utf8(p["word/_rels/document.xml.rels"].clone())
                .unwrap()
                .replace("Target=\"media/picture.bin\"", replace);
            p.insert("word/_rels/document.xml.rels".into(), rel.into_bytes());
            assert!(parse_parts(&p, false, true).is_err());
        }
        assert!(parse_parts(&parts("<w:p/>"), false, true).is_err());
    }
    #[test]
    fn defaults_metadata_and_full_document_budgets_are_shared() {
        let mut p = parts(&format!("<w:p><w:r>{}</w:r></w:p>", drawing(1)));
        let data = p.remove("word/media/picture.bin").unwrap();
        p.insert("word/media/picture.PNG".into(), data);
        for name in ["[Content_Types].xml", "word/_rels/document.xml.rels"] {
            let text = String::from_utf8(p[name].clone())
                .unwrap()
                .replace("picture.bin", "picture.PNG");
            p.insert(name.into(), text.into_bytes());
        }
        let types = String::from_utf8(p["[Content_Types].xml"].clone())
            .unwrap()
            .replace(
                "<Override PartName=\"/word/media/picture.PNG\" ContentType=\"image/png\"/>",
                "<Default Extension=\"png\" ContentType=\"image/png\"/>",
            );
        p.insert("[Content_Types].xml".into(), types.clone().into_bytes());
        assert!(parse_parts(&p, false, true).is_ok());
        p.insert(
            "[Content_Types].xml".into(),
            types
                .replace(
                    "</Types>",
                    "<Default Extension=\"PNG\" ContentType=\"image/jpeg\"/></Types>",
                )
                .into_bytes(),
        );
        assert!(parse_parts(&p, false, true).is_err());
        p.insert("[Content_Types].xml".into(), types.into_bytes());
        for name in ["unused1.xml", "unused2.xml"] {
            p.insert(
                name.into(),
                format!("<root>{}</root>", "<n/>".repeat(51000)).into_bytes(),
            );
        }
        assert_eq!(parse_parts(&p, false, true).unwrap_err().exit_code, 4);
    }
    #[test]
    fn non_xml_style_target_and_picture_metadata_cannot_escape_shared_limits() {
        let mut p = parts(&format!("<w:p><w:r>{}</w:r></w:p>", drawing(1)));
        let types = String::from_utf8(p["[Content_Types].xml"].clone()).unwrap().replace("</Types>", "<Override PartName=\"/word/styles.bin\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/></Types>");
        p.insert("[Content_Types].xml".into(), types.into_bytes());
        let rel = String::from_utf8(p["word/_rels/document.xml.rels"].clone()).unwrap().replace("</Relationships>", &format!("<Relationship Id=\"styles\" Type=\"{R}/styles\" Target=\"styles.bin\"/></Relationships>"));
        p.insert("word/_rels/document.xml.rels".into(), rel.into_bytes());
        p.insert(
            "word/styles.bin".into(),
            format!(
                "<w:styles xmlns:w=\"{W}\">{}</w:styles>",
                "<w:latentStyles/>".repeat(51000)
            )
            .into_bytes(),
        );
        p.insert(
            "unused.xml".into(),
            format!("<root>{}</root>", "<n/>".repeat(51000)).into_bytes(),
        );
        assert_eq!(parse_parts(&p, false, true).unwrap_err().exit_code, 4);
        let types_node = xlsx::xml(br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="png" ContentType="image/png"/></Types>"#).unwrap();
        let types = xlsx::ContentTypes::parse(&types_node).unwrap();
        let relations = BTreeMap::from([(
            "image".into(),
            Relation {
                kind: format!("{R}/image"),
                target: "word/media/a.png".into(),
                mode: "Internal".into(),
            },
        )]);
        let mut context = Context::new(&relations, &types);
        context.bytes = MAX_METADATA_BYTES;
        let node = xlsx::xml(
            format!("<w:r xmlns:w=\"{W}\" xmlns:r=\"{R}\">{}</w:r>", drawing(1)).as_bytes(),
        )
        .unwrap();
        assert_eq!(
            context
                .record(&node.children[0], 0, 0)
                .unwrap_err()
                .exit_code,
            4
        );
    }
    #[test]
    fn html_picture_mode_keeps_body_order_and_omits_source_picture_metadata() {
        let body=format!("<w:p><w:r><w:t>雪😀before</w:t>{}<w:t>&lt;script&gt;after</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>cell</w:t>{}</w:r></w:p></w:tc></w:tr></w:tbl>",drawing(1),drawing(2));
        let p = parts(&body);
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("doc"), archive(&p)).unwrap();
        let policy = Policy::new(dir.path(), MAX_INPUT_BYTES).unwrap();
        assert!(crate::docx_html::convert(&policy, Path::new("doc"))
            .1
            .is_none());
        let (report, html) =
            crate::docx_html::convert_with_pictures(&policy, Path::new("doc"), true);
        assert_eq!(report.exit_code, 0, "{:?}", report.diagnostics);
        let html = html.unwrap();
        assert!(
            html.contains("雪😀before[Picture 1: image content not extracted]&lt;script&gt;after")
        );
        assert!(html.contains("<td><p>cell[Picture 2: image content not extracted]</p>"));
        for forbidden in ["PRIVATE_ALT", "picture.bin", "r:embed", "<img", "<script>"] {
            assert!(!html.contains(forbidden));
        }
        assert!(report
            .losses
            .iter()
            .any(|l| l.code == "docx_picture_content_omitted" && l.message.starts_with("2 ")));
        let mut p = p;
        *p.get_mut("word/media/picture.bin").unwrap() = b"not a decoded image".to_vec();
        std::fs::write(dir.path().join("doc"), archive(&p)).unwrap();
        assert_eq!(
            crate::docx_html::convert_with_pictures(&policy, Path::new("doc"), true)
                .1
                .unwrap(),
            html
        );
    }
    #[test]
    fn html_picture_mode_keeps_relationship_and_global_budget_failures() {
        let base = parts(&format!("<w:p><w:r>{}</w:r></w:p>", drawing(1)));
        let dir = tempfile::tempdir().unwrap();
        let policy = Policy::new(dir.path(), MAX_INPUT_BYTES).unwrap();
        let mut cases = Vec::new();
        for replacement in [
            "Target=\"https://evil.invalid/p.png\" TargetMode=\"External\"",
            "Target=\"../../escape.png\"",
        ] {
            let mut p = base.clone();
            let rel = p.get_mut("word/_rels/document.xml.rels").unwrap();
            *rel = String::from_utf8(rel.clone())
                .unwrap()
                .replace("Target=\"media/picture.bin\"", replacement)
                .into_bytes();
            cases.push(p);
        }
        let mut anchor = base.clone();
        let xml = anchor.get_mut("word/document.xml").unwrap();
        *xml = String::from_utf8(xml.clone())
            .unwrap()
            .replace("wp:inline", "wp:anchor")
            .into_bytes();
        cases.push(anchor);
        let mut unknown = base.clone();
        let xml = unknown.get_mut("word/document.xml").unwrap();
        *xml = String::from_utf8(xml.clone())
            .unwrap()
            .replace("</w:body>", "<w:altChunk/></w:body>")
            .into_bytes();
        cases.push(unknown);
        let mut overflow = base.clone();
        overflow.insert(
            "unused.xml".into(),
            format!("<root>{}</root>", "<n/>".repeat(100000)).into_bytes(),
        );
        cases.push(overflow);
        for p in cases {
            std::fs::write(dir.path().join("doc"), archive(&p)).unwrap();
            let (report, html) =
                crate::docx_html::convert_with_pictures(&policy, Path::new("doc"), true);
            assert_ne!(report.exit_code, 0);
            assert!(html.is_none());
        }
    }
}
