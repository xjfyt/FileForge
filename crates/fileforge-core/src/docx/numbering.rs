//! Numbering declarations only. No effective styles, counters or list labels.
use super::{budget, invalid, only, structural, unique, unsupported, Node, W};
use crate::Error;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
pub const MAX_NUMBERING_DEFINITIONS: usize = 1024;
pub const MAX_NUMBERING_METADATA_BYTES: usize = 1024 * 1024;
#[derive(Debug, Default, Serialize)]
pub struct Numbering {
    pub interpretation: &'static str,
    pub source_part: Option<String>,
    pub styles_source_part: Option<String>,
    pub abstract_numbers: Vec<AbstractNumber>,
    pub instances: Vec<NumberInstance>,
    pub style_declarations: Vec<StyleDeclaration>,
    pub document_defaults: Option<Declaration>,
    pub paragraphs: Vec<ParagraphNumbering>,
    pub paragraph_styles: Vec<ParagraphStyle>,
    #[serde(skip)]
    retained_bytes: usize,
}
#[derive(Debug, Serialize)]
pub struct ParagraphStyle {
    pub paragraph_index: usize,
    pub style_id: String,
    pub primary_style_exists: bool,
}
#[derive(Debug, Serialize)]
pub struct AbstractNumber {
    pub id: u32,
    pub multi_level_type: Option<String>,
    pub style_link: Option<String>,
    pub numbering_style_link: Option<String>,
    pub levels: Vec<Level>,
}
#[derive(Debug, Serialize)]
pub struct NumberInstance {
    pub id: u32,
    pub abstract_id: u32,
    pub overrides: Vec<LevelOverride>,
}
#[derive(Debug, Serialize)]
pub struct LevelOverride {
    pub level: u8,
    pub start_override: Option<i32>,
    pub definition: Option<Level>,
}
#[derive(Debug, Serialize)]
pub struct Level {
    pub level: u8,
    pub start: Option<i32>,
    pub format: Option<String>,
    pub text: Option<String>,
    pub restart: Option<u8>,
    pub suffix: Option<String>,
    pub paragraph_style: Option<String>,
    pub legal_numbering: Option<bool>,
}
#[derive(Debug, Serialize)]
pub struct Declaration {
    pub number_id: Option<u32>,
    pub level: Option<u8>,
}
#[derive(Debug, Serialize)]
pub struct ParagraphNumbering {
    pub paragraph_index: usize,
    #[serde(flatten)]
    pub declaration: Declaration,
}
#[derive(Debug, Serialize)]
pub struct StyleDeclaration {
    pub id: String,
    pub style_type: Option<String>,
    pub is_default: Option<bool>,
    pub based_on: Option<String>,
    pub numbering: Option<Declaration>,
}
fn attr<'a>(n: &'a Node, key: &str) -> Option<&'a str> {
    n.attrs.get(&(W.into(), key.into())).map(String::as_str)
}
fn val(n: &Node) -> Result<&str, Error> {
    structural(n)?;
    if !n.children.is_empty() {
        return Err(invalid());
    }
    attr(n, "val").ok_or_else(invalid)
}
fn integer(n: &Node) -> Result<u32, Error> {
    val(n)?.parse().map_err(|_| invalid())
}
fn level_id(n: &Node) -> Result<u8, Error> {
    let id = attr(n, "ilvl")
        .ok_or_else(invalid)?
        .parse::<u8>()
        .map_err(|_| invalid())?;
    if id > 8 {
        return Err(invalid());
    }
    Ok(id)
}
fn boolean(n: &Node) -> Result<bool, Error> {
    structural(n)?;
    if !n.children.is_empty() {
        return Err(invalid());
    }
    match attr(n, "val").unwrap_or("true") {
        "1" | "true" | "on" => Ok(true),
        "0" | "false" | "off" => Ok(false),
        _ => Err(invalid()),
    }
}
fn optional_text(n: &Node, name: &str, bytes: &mut usize) -> Result<Option<String>, Error> {
    unique(n, name)?
        .map(|c| {
            let text = val(c)?;
            charge(bytes, text.len())?;
            Ok(text.to_owned())
        })
        .transpose()
}
fn charge(bytes: &mut usize, n: usize) -> Result<(), Error> {
    *bytes = bytes.checked_add(n).ok_or_else(budget)?;
    if *bytes > MAX_NUMBERING_METADATA_BYTES {
        return Err(budget());
    }
    Ok(())
}
pub(super) fn declaration(n: &Node) -> Result<Declaration, Error> {
    only(n, &["ilvl", "numId"])?;
    let number_id = unique(n, "numId")?.map(integer).transpose()?;
    let level = unique(n, "ilvl")?
        .map(|n| {
            let v = integer(n)?;
            if v > 8 {
                return Err(invalid());
            }
            Ok(v as u8)
        })
        .transpose()?;
    Ok(Declaration { number_id, level })
}
fn level(n: &Node, bytes: &mut usize) -> Result<Level, Error> {
    only(
        n,
        &[
            "start",
            "numFmt",
            "lvlRestart",
            "pStyle",
            "isLgl",
            "suff",
            "lvlText",
            "lvlJc",
            "pPr",
            "rPr",
        ],
    )?;
    if unique(n, "lvlText")?.is_some_and(|n| attr(n, "null").is_some())
        || unique(n, "numFmt")?.is_some_and(|n| attr(n, "format").is_some())
    {
        return Err(unsupported(
            "Numbering null-label and custom-format attributes are unsupported",
        ));
    }
    // Formatting declarations are not interpreted, but revision/content trees fail closed.
    if let Some(p) = unique(n, "pPr")? {
        only(
            p,
            &["tabs", "ind", "jc", "spacing", "keepNext", "keepLines"],
        )?;
        for c in &p.children {
            if c.name == "tabs" {
                only(c, &["tab"])?;
                for tab in &c.children {
                    structural(tab)?;
                    if !tab.children.is_empty() {
                        return Err(invalid());
                    }
                }
            } else {
                structural(c)?;
                if !c.children.is_empty() {
                    return Err(unsupported("Unsupported numbering formatting tree"));
                }
            }
        }
    }
    if let Some(p) = unique(n, "rPr")? {
        super::property(p, &["rFonts", "b", "i", "color", "sz", "szCs", "hint"])?;
    }
    if let Some(jc) = unique(n, "lvlJc")? {
        val(jc)?;
    }
    let restart = unique(n, "lvlRestart")?
        .map(|n| {
            let v = integer(n)?;
            if v > 9 {
                return Err(invalid());
            }
            Ok(v as u8)
        })
        .transpose()?;
    let result = Level {
        level: level_id(n)?,
        start: unique(n, "start")?
            .map(|n| val(n)?.parse().map_err(|_| invalid()))
            .transpose()?,
        format: optional_text(n, "numFmt", bytes)?,
        text: optional_text(n, "lvlText", bytes)?,
        restart,
        suffix: optional_text(n, "suff", bytes)?,
        paragraph_style: optional_text(n, "pStyle", bytes)?,
        legal_numbering: unique(n, "isLgl")?.map(boolean).transpose()?,
    };
    if result.format.as_deref().is_some_and(|s| {
        ![
            "decimal",
            "upperRoman",
            "lowerRoman",
            "upperLetter",
            "lowerLetter",
            "decimalZero",
            "bullet",
            "none",
        ]
        .contains(&s)
    }) {
        return Err(unsupported(
            "Unknown or unsupported numbering format declaration",
        ));
    }
    if result
        .suffix
        .as_deref()
        .is_some_and(|s| !["tab", "space", "nothing"].contains(&s))
    {
        return Err(invalid());
    }
    Ok(result)
}
pub(super) fn parse(root: Option<&Node>, styles: Option<&Node>) -> Result<Numbering, Error> {
    let mut result = Numbering {
        interpretation: "declared_only_labels_and_effective_styles_unresolved",
        ..Default::default()
    };
    let mut bytes = 0;
    if let Some(root) = root {
        if !root.is(W, "numbering") {
            return Err(invalid());
        }
        only(root, &["abstractNum", "num", "numIdMacAtCleanup"])?;
        if let Some(n) = unique(root, "numIdMacAtCleanup")? {
            integer(n)?;
        }
        let mut abstract_ids = BTreeSet::new();
        let mut num_ids = BTreeSet::new();
        for n in &root.children {
            match n.name.as_str() {
                "abstractNum" => {
                    if result.abstract_numbers.len() >= MAX_NUMBERING_DEFINITIONS {
                        return Err(budget());
                    }
                    only(
                        n,
                        &[
                            "nsid",
                            "multiLevelType",
                            "tmpl",
                            "name",
                            "styleLink",
                            "numStyleLink",
                            "lvl",
                        ],
                    )?;
                    let id = attr(n, "abstractNumId")
                        .ok_or_else(invalid)?
                        .parse()
                        .map_err(|_| invalid())?;
                    if !abstract_ids.insert(id) {
                        return Err(invalid());
                    }
                    for name in ["nsid", "tmpl", "name"] {
                        if let Some(c) = unique(n, name)? {
                            val(c)?;
                        }
                    }
                    let mut levels = Vec::new();
                    let mut ids = BTreeSet::new();
                    for n in n.children.iter().filter(|n| n.name == "lvl") {
                        let l = level(n, &mut bytes)?;
                        if !ids.insert(l.level) {
                            return Err(invalid());
                        }
                        levels.push(l);
                    }
                    result.abstract_numbers.push(AbstractNumber {
                        id,
                        multi_level_type: optional_text(n, "multiLevelType", &mut bytes)?,
                        style_link: optional_text(n, "styleLink", &mut bytes)?,
                        numbering_style_link: optional_text(n, "numStyleLink", &mut bytes)?,
                        levels,
                    });
                }
                "num" => {
                    if result.instances.len() >= MAX_NUMBERING_DEFINITIONS {
                        return Err(budget());
                    }
                    only(n, &["abstractNumId", "lvlOverride"])?;
                    let id = attr(n, "numId")
                        .ok_or_else(invalid)?
                        .parse::<u32>()
                        .map_err(|_| invalid())?;
                    if id == 0 || !num_ids.insert(id) {
                        return Err(invalid());
                    }
                    let abstract_id = integer(unique(n, "abstractNumId")?.ok_or_else(invalid)?)?;
                    let mut overrides = Vec::new();
                    let mut ids = BTreeSet::new();
                    for o in n.children.iter().filter(|n| n.name == "lvlOverride") {
                        only(o, &["startOverride", "lvl"])?;
                        let index = level_id(o)?;
                        if !ids.insert(index) {
                            return Err(invalid());
                        }
                        let start_override = unique(o, "startOverride")?
                            .map(|n| val(n)?.parse::<i32>().map_err(|_| invalid()))
                            .transpose()?;
                        let definition = unique(o, "lvl")?
                            .map(|n| level(n, &mut bytes))
                            .transpose()?;
                        if definition.as_ref().is_some_and(|d| d.level != index) {
                            return Err(invalid());
                        }
                        if start_override.is_none() && definition.is_none() {
                            return Err(invalid());
                        }
                        overrides.push(LevelOverride {
                            level: index,
                            start_override,
                            definition,
                        });
                    }
                    result.instances.push(NumberInstance {
                        id,
                        abstract_id,
                        overrides,
                    });
                }
                _ => (),
            }
        }
        for num in &result.instances {
            let abstract_num = result
                .abstract_numbers
                .iter()
                .find(|a| a.id == num.abstract_id)
                .ok_or_else(invalid)?;
            for o in &num.overrides {
                if o.definition.is_none() && !abstract_num.levels.iter().any(|l| l.level == o.level)
                {
                    return Err(invalid());
                }
            }
        }
    }
    if let Some(styles) = styles {
        if !styles.is(W, "styles") {
            return Err(invalid());
        }
        structural(styles)?;
        let mut ids = BTreeSet::new();
        if let Some(defaults) = unique(styles, "docDefaults")? {
            if let Some(p) = unique(defaults, "pPrDefault")? {
                if let Some(p) = unique(p, "pPr")? {
                    if let Some(n) = unique(p, "numPr")? {
                        result.document_defaults = Some(declaration(n)?);
                    }
                }
            }
        }
        for s in styles.children.iter().filter(|n| n.is(W, "style")) {
            if result.style_declarations.len() >= MAX_NUMBERING_DEFINITIONS {
                return Err(budget());
            }
            let id = attr(s, "styleId").ok_or_else(invalid)?;
            if id.is_empty() || !ids.insert(id.to_owned()) {
                return Err(invalid());
            }
            charge(&mut bytes, id.len())?;
            let style_type = attr(s, "type").map(str::to_owned);
            charge(&mut bytes, style_type.as_ref().map_or(0, String::len))?;
            let is_default = attr(s, "default")
                .map(|v| match v {
                    "1" | "true" | "on" => Ok(true),
                    "0" | "false" | "off" => Ok(false),
                    _ => Err(invalid()),
                })
                .transpose()?;
            let numbering = unique(s, "pPr")?
                .and_then(|p| p.children.iter().find(|n| n.is(W, "numPr")))
                .map(declaration)
                .transpose()?;
            if let Some(p) = unique(s, "pPr")? {
                unique(p, "numPr")?;
            }
            result.style_declarations.push(StyleDeclaration {
                id: id.into(),
                style_type,
                is_default,
                based_on: optional_text(s, "basedOn", &mut bytes)?,
                numbering,
            });
        }
        let style_index: BTreeMap<_, _> = result
            .style_declarations
            .iter()
            .map(|s| (s.id.as_str(), s))
            .collect();
        // Retain links as declarations, but reject missing bases and cycles.
        for style in &result.style_declarations {
            let mut seen = BTreeSet::new();
            let mut current = style;
            while let Some(base) = &current.based_on {
                if seen.len() >= 64 {
                    return Err(budget());
                }
                if !seen.insert(&current.id) {
                    return Err(invalid());
                }
                current = style_index
                    .get(base.as_str())
                    .copied()
                    .ok_or_else(invalid)?;
            }
        }
    }
    if let Some(d) = &result.document_defaults {
        result.validate(d)?;
    }
    for s in &result.style_declarations {
        if let Some(d) = &s.numbering {
            result.validate(d)?;
        }
    }
    let style_ids: BTreeSet<_> = result
        .style_declarations
        .iter()
        .map(|s| s.id.as_str())
        .collect();
    for a in &result.abstract_numbers {
        if a.multi_level_type
            .as_deref()
            .is_some_and(|t| !["singleLevel", "multilevel", "hybridMultilevel"].contains(&t))
        {
            return Err(unsupported("Unsupported multi-level numbering declaration"));
        }
        for reference in a
            .style_link
            .iter()
            .chain(a.numbering_style_link.iter())
            .chain(a.levels.iter().filter_map(|l| l.paragraph_style.as_ref()))
        {
            if !style_ids.contains(reference.as_str()) {
                return Err(invalid());
            }
        }
    }
    for n in &result.instances {
        for level in n.overrides.iter().filter_map(|o| o.definition.as_ref()) {
            if level
                .paragraph_style
                .as_ref()
                .is_some_and(|id| !style_ids.contains(id.as_str()))
            {
                return Err(invalid());
            }
        }
    }
    result.retained_bytes = bytes;
    Ok(result)
}
impl Numbering {
    pub(super) fn set_sources(
        &mut self,
        numbering: Option<String>,
        styles: Option<String>,
    ) -> Result<(), Error> {
        charge(
            &mut self.retained_bytes,
            numbering.as_ref().map_or(0, String::len) + styles.as_ref().map_or(0, String::len),
        )?;
        self.source_part = numbering;
        self.styles_source_part = styles;
        Ok(())
    }
    pub(super) fn record_style(&mut self, paragraph_index: usize, n: &Node) -> Result<(), Error> {
        let id = val(n)?;
        if id.is_empty() {
            return Err(invalid());
        }
        if self.paragraph_styles.len() >= super::MAX_BLOCKS {
            return Err(budget());
        }
        charge(&mut self.retained_bytes, id.len())?;
        self.paragraph_styles.push(ParagraphStyle {
            paragraph_index,
            style_id: id.into(),
            primary_style_exists: self.style_declarations.iter().any(|s| s.id == id),
        });
        Ok(())
    }
    fn validate(&self, d: &Declaration) -> Result<(), Error> {
        if let Some(id) = d.number_id.filter(|id| *id != 0) {
            let instance = self
                .instances
                .iter()
                .find(|n| n.id == id)
                .ok_or_else(invalid)?;
            if let Some(level) = d.level {
                let a = self
                    .abstract_numbers
                    .iter()
                    .find(|n| n.id == instance.abstract_id)
                    .ok_or_else(invalid)?;
                if !a.levels.iter().any(|l| l.level == level)
                    && !instance
                        .overrides
                        .iter()
                        .any(|o| o.level == level && o.definition.is_some())
                    && a.numbering_style_link.is_none()
                {
                    return Err(invalid());
                }
            }
        }
        Ok(())
    }
    pub(super) fn record(&mut self, paragraph_index: usize, n: &Node) -> Result<(), Error> {
        let d = declaration(n)?;
        self.validate(&d)?;
        if self.paragraphs.len() >= super::MAX_BLOCKS {
            return Err(budget());
        }
        self.paragraphs.push(ParagraphNumbering {
            paragraph_index,
            declaration: d,
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn xml(s: &str) -> Node {
        crate::xlsx::xml(s.as_bytes()).unwrap()
    }
    fn numbering(s: &str) -> Node {
        xml(&format!(r#"<w:numbering xmlns:w="{W}">{s}</w:numbering>"#))
    }
    fn styles(s: &str) -> Node {
        xml(&format!(r#"<w:styles xmlns:w="{W}">{s}</w:styles>"#))
    }
    const BASIC: &str = r#"<w:abstractNum w:abstractNumId="2"><w:multiLevelType w:val="singleLevel"/><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum><w:num w:numId="7"><w:abstractNumId w:val="2"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="5"/></w:lvlOverride></w:num>"#;
    #[test]
    fn declarations_defaults_overrides_and_suppression_remain_distinct() {
        let styles = styles(
            r#"<w:docDefaults><w:pPrDefault><w:pPr><w:numPr><w:numId w:val="7"/></w:numPr></w:pPr></w:pPrDefault></w:docDefaults><w:style w:styleId="Normal" w:type="paragraph" w:default="1"/><w:style w:styleId="List" w:type="paragraph"><w:basedOn w:val="Normal"/><w:pPr><w:numPr><w:ilvl w:val="0"/></w:numPr></w:pPr></w:style>"#,
        );
        let mut n = parse(Some(&numbering(BASIC)), Some(&styles)).unwrap();
        assert_eq!(n.instances[0].overrides[0].start_override, Some(5));
        assert_eq!(n.abstract_numbers[0].levels[0].text.as_deref(), Some("%1."));
        assert_eq!(n.document_defaults.as_ref().unwrap().number_id, Some(7));
        assert_eq!(n.document_defaults.as_ref().unwrap().level, None);
        assert_eq!(
            n.style_declarations[1]
                .numbering
                .as_ref()
                .unwrap()
                .number_id,
            None
        );
        n.record(
            3,
            &xml(&format!(
                r#"<w:numPr xmlns:w="{W}"><w:numId w:val="0"/></w:numPr>"#
            )),
        )
        .unwrap();
        assert_eq!(n.paragraphs[0].declaration.number_id, Some(0));
        assert_eq!(n.paragraphs[0].declaration.level, None);
    }
    #[test]
    fn missing_duplicate_unsupported_and_malformed_fail() {
        for s in [
            BASIC.replace("w:val=\"2\"", "w:val=\"99\""),
            format!("{BASIC}{BASIC}"),
            BASIC.replace("decimal", "custom"),
            BASIC.replace("w:ilvl=\"0\"", "w:ilvl=\"9\""),
            BASIC.replace("<w:startOverride w:val=\"5\"/>", ""),
            BASIC.replace("<w:startOverride w:val=\"5\"/>", r#"<w:lvl w:ilvl="1"/>"#),
            format!(r#"{BASIC}<w:numPicBullet w:numPicBulletId="1"/>"#),
        ] {
            assert!(parse(Some(&numbering(&s)), None).is_err(), "{s}");
        }
        let n = parse(Some(&numbering(BASIC)), None).unwrap();
        assert!(n
            .validate(&Declaration {
                number_id: Some(9),
                level: None
            })
            .is_err());
        assert!(n
            .validate(&Declaration {
                number_id: Some(7),
                level: Some(1)
            })
            .is_err());
        assert!(n
            .validate(&Declaration {
                number_id: Some(0),
                level: Some(1)
            })
            .is_ok());
        for s in [
            r#"<w:style w:styleId="A"><w:basedOn w:val="missing"/></w:style>"#,
            r#"<w:style w:styleId="A"><w:basedOn w:val="A"/></w:style>"#,
            r#"<w:style w:styleId="A"/><w:style w:styleId="A"/>"#,
            r#"<w:docDefaults><w:pPrDefault><w:pPr><w:numPr><w:numId w:val="8"/></w:numPr></w:pPr></w:pPrDefault></w:docDefaults>"#,
        ] {
            assert!(parse(Some(&numbering(BASIC)), Some(&styles(s))).is_err());
        }
    }
    #[test]
    fn definition_style_depth_and_retained_text_budgets() {
        let defs = (0..=MAX_NUMBERING_DEFINITIONS)
            .map(|id| format!(r#"<w:abstractNum w:abstractNumId="{id}"/>"#))
            .collect::<String>();
        assert_eq!(
            parse(Some(&numbering(&defs)), None).unwrap_err().exit_code,
            4
        );
        let declarations = (0..=MAX_NUMBERING_DEFINITIONS)
            .map(|id| format!(r#"<w:style w:styleId="s{id}"/>"#))
            .collect::<String>();
        assert_eq!(
            parse(None, Some(&styles(&declarations)))
                .unwrap_err()
                .exit_code,
            4
        );
        let chain = (0..66)
            .map(|id| {
                format!(
                    r#"<w:style w:styleId="s{id}"><w:basedOn w:val="s{}"/></w:style>"#,
                    id + 1
                )
            })
            .collect::<String>()
            + r#"<w:style w:styleId="s66"/>"#;
        assert_eq!(parse(None, Some(&styles(&chain))).unwrap_err().exit_code, 4);
        let mut n = parse(None, None).unwrap();
        let style = xml(&format!(
            r#"<w:pStyle xmlns:w="{W}" w:val="{}"/>"#,
            "x".repeat(65536)
        ));
        for i in 0..16 {
            n.record_style(i, &style).unwrap();
        }
        assert_eq!(n.record_style(16, &style).unwrap_err().exit_code, 4);
    }
    #[test]
    fn override_definition_and_semantic_attribute_checks() {
        let both=BASIC.replace(r#"<w:startOverride w:val="5"/>"#,r#"<w:startOverride w:val="5"/><w:lvl w:ilvl="0"><w:start w:val="2"/><w:numFmt w:val="bullet"/><w:lvlText w:val="•"/></w:lvl>"#);
        let n = parse(Some(&numbering(&both)), None).unwrap();
        let over = &n.instances[0].overrides[0];
        assert_eq!(over.start_override, Some(5));
        assert_eq!(over.definition.as_ref().unwrap().start, Some(2));
        for text in [
            both.replace(r#"<w:start w:val="2"/>"#, r#"<w:pStyle w:val="missing"/>"#),
            BASIC.replace(
                r#"<w:lvlText w:val="%1."/>"#,
                r#"<w:lvlText w:val="%1." w:null="true"/>"#,
            ),
            BASIC.replace(
                r#"<w:numFmt w:val="decimal"/>"#,
                r#"<w:numFmt w:val="decimal" w:format="custom"/>"#,
            ),
            BASIC.replace("singleLevel", "unexpected"),
        ] {
            assert!(parse(Some(&numbering(&text)), None).is_err());
        }
        let mut n = parse(None, None).unwrap();
        n.record_style(
            0,
            &xml(&format!(r#"<w:pStyle xmlns:w="{W}" w:val="Unresolved"/>"#)),
        )
        .unwrap();
        assert!(!n.paragraph_styles[0].primary_style_exists);
    }
}
