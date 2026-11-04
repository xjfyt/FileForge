//! Conservative, bounded Transitional DOCX body text extraction, not rendering.
use crate::{xlsx, Diagnostic, Error, Format, Policy, Report};
use serde::Serialize;
use std::{io::Read, path::Path, time::Instant};
use xlsx::Node;
pub const MAX_INPUT_BYTES: u64 = xlsx::MAX_INPUT_BYTES;
pub const MAX_JSON_BYTES: usize = xlsx::MAX_JSON_BYTES;
pub const MAX_BLOCKS: usize = 10_000;
pub const MAX_TABLE_CELLS: usize = 10_000;
pub const MAX_OUTPUT_BYTES: usize = 8 * 1024 * 1024;
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const DOC_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
#[derive(Debug, Serialize)]
pub struct Document {
    pub format: &'static str,
    pub blocks: Vec<Block>,
    pub text: String,
    pub markdown: String,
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
fn invalid() -> Error {
    Error {
        code: "invalid_docx",
        message: "Malformed or ambiguous DOCX structure".into(),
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
fn mapped(e: Error) -> Error {
    match e.code {
        "invalid_xlsx" => invalid(),
        "unsupported_xlsx" => unsupported(&e.message),
        _ if e.message.contains("XLSX extraction budget") => budget(),
        _ => e,
    }
}
fn structural(n: &Node) -> Result<(), Error> {
    xlsx::structural(n).map_err(mapped)
}
fn only(n: &Node, names: &[&str]) -> Result<(), Error> {
    structural(n)?;
    if n.children
        .iter()
        .any(|c| c.namespace != W || !names.contains(&c.name.as_str()))
    {
        return Err(unsupported(
            "Unsupported DOCX content or markup; no partial document returned",
        ));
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
// Property trees can alter interpretation (hidden text, numbering, revisions,
// embedded objects). Admit only explicitly enumerated formatting declarations.
fn property(n: &Node, allowed: &[&str]) -> Result<(), Error> {
    only(n, allowed)?;
    for c in &n.children {
        structural(c)?;
        if !c.children.is_empty() {
            return Err(unsupported(
                "Nested DOCX formatting declarations are unsupported",
            ));
        }
    }
    Ok(())
}
fn paragraph(n: &Node) -> Result<String, Error> {
    only(n, &["pPr", "r", "bookmarkStart", "bookmarkEnd", "proofErr"])?;
    if let Some(p) = unique(n, "pPr")? {
        property(
            p,
            &[
                "pStyle",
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
    let mut result = String::new();
    for c in &n.children {
        match c.name.as_str() {
            "pPr" => (),
            "bookmarkStart" | "bookmarkEnd" | "proofErr" => {
                structural(c)?;
                if !c.children.is_empty() {
                    return Err(invalid());
                }
            }
            "r" => {
                only(
                    c,
                    &["rPr", "t", "tab", "br", "cr", "noBreakHyphen", "softHyphen"],
                )?;
                if let Some(p) = unique(c, "rPr")? {
                    property(
                        p,
                        &[
                            "rStyle",
                            "rFonts",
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
                for t in &c.children {
                    if t.name == "rPr" {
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
                                .get(&(W.into(), "type".into()))
                                .is_some_and(|s| s != "textWrapping")
                            {
                                return Err(unsupported("Page and column breaks are unsupported"));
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
                    append(&mut result, value)?;
                }
            }
            _ => return Err(invalid()),
        }
    }
    Ok(result)
}
fn table(n: &Node, cells: &mut usize, paragraphs: &mut usize) -> Result<Block, Error> {
    only(n, &["tblPr", "tblGrid", "tr"])?;
    if let Some(p) = unique(n, "tblPr")? {
        property(
            p,
            &[
                "tblStyle",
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
    let mut rows = Vec::new();
    let mut width = None;
    for row in n.children.iter().filter(|c| c.name == "tr") {
        only(row, &["trPr", "tc"])?;
        if let Some(p) = unique(row, "trPr")? {
            property(p, &["cantSplit", "trHeight", "tblHeader", "jc"])?;
        }
        let mut columns = Vec::new();
        for cell in row.children.iter().filter(|c| c.name == "tc") {
            *cells += 1;
            if *cells > MAX_TABLE_CELLS {
                return Err(budget());
            }
            only(cell, &["tcPr", "p"])?;
            if let Some(p) = unique(cell, "tcPr")? {
                property(
                    p,
                    &[
                        "tcW",
                        "shd",
                        "vAlign",
                        "noWrap",
                        "textDirection",
                        "tcFitText",
                        "hideMark",
                    ],
                )?;
            }
            let mut contents = Vec::new();
            for p in cell.children.iter().filter(|c| c.name == "p") {
                *paragraphs += 1;
                if *paragraphs > MAX_BLOCKS {
                    return Err(budget());
                }
                contents.push(paragraph(p)?);
            }
            if contents.is_empty() {
                return Err(invalid());
            }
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
fn render(blocks: &[Block]) -> Result<(String, String), Error> {
    let mut text = String::new();
    let mut md = String::new();
    for (i, b) in blocks.iter().enumerate() {
        if i > 0 {
            append(&mut text, "\n\n")?;
            append(&mut md, "\n\n")?;
        }
        match b {
            Block::Paragraph { text: p } => {
                append(&mut text, p)?;
                append(&mut md, &markdown_text(p))?;
            }
            Block::Table { rows } => {
                append(&mut md, "<table>\n")?;
                for (ri, row) in rows.iter().enumerate() {
                    if ri > 0 {
                        append(&mut text, "\n")?;
                    }
                    append(&mut md, "<tr>")?;
                    for (ci, cell) in row.iter().enumerate() {
                        if ci > 0 {
                            append(&mut text, "\t")?;
                        }
                        append(&mut text, &cell.join("\n"))?;
                        append(&mut md, "<td>")?;
                        for p in cell {
                            append(&mut md, "<p>")?;
                            append(&mut md, &html_text(p))?;
                            append(&mut md, "</p>")?;
                        }
                        append(&mut md, "</td>")?;
                    }
                    append(&mut md, "</tr>\n")?;
                }
                append(&mut md, "</table>")?;
            }
        }
    }
    Ok((text, md))
}
fn parse(bytes: &[u8]) -> Result<Document, Error> {
    if bytes.len() as u64 > MAX_INPUT_BYTES {
        return Err(budget());
    }
    let parts = xlsx::decode_parts(bytes).map_err(mapped)?;
    let types =
        xlsx::content_types(&xlsx::part_xml(&parts, "[Content_Types].xml").map_err(mapped)?)
            .map_err(mapped)?;
    // Parse .xml-named parts and validate .rels-named relationship parts,
    // including omitted metadata. This is not full package/schema validation.
    for (name, data) in &parts {
        if name.to_ascii_lowercase().ends_with("vbaproject.bin") {
            return Err(unsupported("Macro-enabled packages are unsupported"));
        }
        if name.ends_with(".xml") {
            xlsx::xml(data).map_err(mapped)?;
        }
        if name.ends_with(".rels") && name != "_rels/.rels" {
            let (base, file) = name.rsplit_once("/_rels/").ok_or_else(invalid)?;
            let source = format!("{base}/{}", file.strip_suffix(".rels").ok_or_else(invalid)?);
            if !parts.contains_key(&source) {
                return Err(invalid());
            }
            let rels = xlsx::relationships(&xlsx::xml(data).map_err(mapped)?, base, &parts)
                .map_err(mapped)?;
            for r in rels.values() {
                if !["styles", "settings", "webSettings", "fontTable", "theme", "numbering", "customXml", "customXmlProps"]
                    .iter()
                    .any(|s| r.kind == format!("{R}/{s}"))
                    && r.kind != "http://schemas.microsoft.com/office/2007/relationships/stylesWithEffects"
                {
                    return Err(unsupported("Only body text with supported metadata relationships is supported; headers, footers, notes, links and embedded content are unsupported"));
                }
            }
        }
    }
    let roots = xlsx::relationships(
        &xlsx::part_xml(&parts, "_rels/.rels").map_err(mapped)?,
        "",
        &parts,
    )
    .map_err(mapped)?;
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
    let root = xlsx::part_xml(&parts, &doc.target).map_err(mapped)?;
    if !root.is(W, "document") {
        return Err(unsupported(
            "Only Transitional WordprocessingML is supported",
        ));
    }
    only(&root, &["body"])?;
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
        if !body.children.last().is_some_and(|n| n.name == "sectPr") {
            return Err(invalid());
        }
    }
    let mut blocks = Vec::new();
    let mut paragraphs = 0;
    let mut cells = 0;
    for n in &body.children {
        if n.name == "sectPr" {
            continue;
        }
        if blocks.len() >= MAX_BLOCKS {
            return Err(budget());
        }
        blocks.push(if n.name == "p" {
            paragraphs += 1;
            if paragraphs > MAX_BLOCKS {
                return Err(budget());
            }
            Block::Paragraph {
                text: paragraph(n)?,
            }
        } else {
            table(n, &mut cells, &mut paragraphs)?
        });
    }
    let (text, markdown) = render(&blocks)?;
    Ok(Document {
        format: "docx",
        blocks,
        text,
        markdown,
    })
}
/// All-or-error extraction through the confined input handle. Does not write files.
pub fn extract(policy: &Policy, path: &Path) -> ExtractionReport {
    let start = Instant::now();
    let mut report = Report::new(path);
    report.engine = "fileforge-docx-subset";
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
    let document = match result {
        Ok(doc) => {
            report.input.detected_format = Some(Format::OoxmlWord);
            report.input.evidence = Some("bounded_transitional_docx_subset_parse");
            report.fidelity = "body_text_only";
            report.warnings.push(Diagnostic{code:"docx_subset".into(),message:"Stored body text only, in XML order; not visible/rendered text. Paragraphs and simple rectangular table cells are preserved; plain text uses tabs between cells. Markdown escapes text and uses HTML tables without inventing headers. Formatting, styles, pagination, bookmarks, proofing marks and auxiliary metadata (including numbering definitions and custom XML) are not reproduced. Style inheritance, visibility and visual reading order are unresolved; inherited hidden text may be included, and generated list labels may be absent. Markdown whitespace may normalize when rendered; structured blocks and plain text preserve source text. Unsupported content fails the entire extraction; external relationships are never fetched.".into()});
            Some(doc)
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
    ExtractionReport { report, document }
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
            "<w:p><w:pPr><w:numPr/></w:pPr><w:r><w:t>list</w:t></w:r></w:p>",
            "<w:p><w:ins><w:r><w:t>tracked</w:t></w:r></w:ins></w:p>",
            "<w:p><w:r><w:instrText>field</w:instrText></w:r></w:p>",
            "<w:p><w:hyperlink><w:r><w:t>link</w:t></w:r></w:hyperlink></w:p>",
            "<w:altChunk/>",
            "<w:sectPr><w:headerReference/></w:sectPr>",
            "<w:tbl><w:tr><w:tc><w:tcPr><w:gridSpan/></w:tcPr><w:p/></w:tc></w:tr></w:tbl>",
        ] {
            assert_eq!(body(s).unwrap_err().exit_code, 3, "{s}");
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
            ("hyperlink", "https://example.test/", "External"),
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
}
