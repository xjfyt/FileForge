//! Stored complex PAGE/NUMPAGES results only. Never evaluates field instructions.
use super::*;
pub const MAX_FIELDS: usize = 10_000;
pub const MAX_INSTRUCTION_BYTES: usize = 256;
pub const MAX_FIELD_METADATA_BYTES: usize = 1024 * 1024;
#[derive(Debug, Serialize)]
pub struct CachedField {
    pub paragraph_index: usize,
    pub start_byte: usize,
    pub end_byte: usize,
    pub field_type: &'static str,
    pub stored_instruction: String,
    pub locked: Option<bool>,
    pub dirty: Option<bool>,
    pub cache_refreshed: bool,
}
#[derive(Default, PartialEq)]
enum Phase {
    #[default]
    Outside,
    Instruction,
    Result,
}
#[derive(Default)]
pub(super) struct Parser {
    phase: Phase,
    instruction: String,
    field_type: Option<&'static str>,
    start_byte: usize,
    cached_text_seen: bool,
    locked: Option<bool>,
    dirty: Option<bool>,
}
fn boolean(n: &Node, name: &str) -> Result<Option<bool>, Error> {
    n.attrs
        .get(&(W.into(), name.into()))
        .map(|v| match v.as_str() {
            "0" | "false" | "off" => Ok(false),
            "1" | "true" | "on" => Ok(true),
            _ => Err(invalid()),
        })
        .transpose()
}
impl Parser {
    pub(super) fn active(&self) -> bool {
        self.phase != Phase::Outside
    }
    pub(super) fn finish(&self) -> Result<(), Error> {
        if self.active() {
            Err(invalid())
        } else {
            Ok(())
        }
    }
    pub(super) fn run(
        &mut self,
        node: &Node,
        text: &mut String,
        paragraph_index: usize,
        breaks: &mut Vec<LayoutBreak>,
        fields: &mut Vec<CachedField>,
    ) -> Result<(), Error> {
        let special = node
            .children
            .iter()
            .any(|n| n.is(W, "fldChar") || n.is(W, "instrText"));
        if !special {
            if self.phase == Phase::Instruction {
                return Err(unsupported(
                    "Field instruction phase accepts instrText runs only",
                ));
            }
            if self.phase == Phase::Result {
                for t in node.children.iter().filter(|n| n.is(W, "t")) {
                    if t.attrs.keys().any(|(ns, key)| {
                        ns != "http://www.w3.org/XML/1998/namespace" || key != "space"
                    }) || t
                        .attrs
                        .values()
                        .any(|v| !["default", "preserve"].contains(&v.as_str()))
                    {
                        return Err(invalid());
                    }
                }
            }
            append_run(node, text, paragraph_index, breaks)?;
            if self.phase == Phase::Result && node.children.iter().any(|n| n.is(W, "t")) {
                self.cached_text_seen = true;
            }
            return Ok(());
        }
        only(node, &["rPr", "fldChar", "instrText"])?;
        run_properties(node)?;
        let mut content = node.children.iter().filter(|n| !n.is(W, "rPr"));
        let token = content.next().ok_or_else(invalid)?;
        if content.next().is_some() || !token.children.is_empty() {
            return Err(invalid());
        }
        if token.is(W, "instrText") {
            if self.phase != Phase::Instruction {
                return Err(invalid());
            }
            if token
                .attrs
                .keys()
                .any(|(ns, key)| ns != "http://www.w3.org/XML/1998/namespace" || key != "space")
            {
                return Err(unsupported("Unsupported field instruction attributes"));
            }
            if token
                .attrs
                .values()
                .any(|v| !["preserve", "default"].contains(&v.as_str()))
            {
                return Err(invalid());
            }
            if self
                .instruction
                .len()
                .checked_add(token.text.len())
                .is_none_or(|n| n > MAX_INSTRUCTION_BYTES)
            {
                return Err(budget());
            }
            self.instruction.push_str(&token.text);
            return Ok(());
        }
        structural(token)?;
        if token.attrs.keys().any(|(ns, key)| {
            ns != W || !["fldCharType", "fldLock", "dirty"].contains(&key.as_str())
        }) {
            return Err(unsupported("Unsupported field boundary attributes"));
        }
        let kind = token
            .attrs
            .get(&(W.into(), "fldCharType".into()))
            .ok_or_else(invalid)?;
        if kind != "begin"
            && (token.attrs.contains_key(&(W.into(), "fldLock".into()))
                || token.attrs.contains_key(&(W.into(), "dirty".into())))
        {
            return Err(unsupported("Field flags are supported on begin only"));
        }
        match (kind.as_str(), &self.phase) {
            ("begin", Phase::Outside) => {
                self.phase = Phase::Instruction;
                self.instruction.clear();
                self.cached_text_seen = false;
                self.field_type = None;
                self.locked = boolean(token, "fldLock")?;
                self.dirty = boolean(token, "dirty")?;
            }
            ("separate", Phase::Instruction) => {
                let tokens = self
                    .instruction
                    .split_ascii_whitespace()
                    .collect::<Vec<_>>();
                let name = match tokens.as_slice() {
                    [name] => *name,
                    [name, "\\*", "MERGEFORMAT"] => *name,
                    _ => return Err(unsupported(
                        "Only stored PAGE/NUMPAGES fields with optional MERGEFORMAT are supported",
                    )),
                };
                self.field_type = Some(match name {
                    "PAGE" => "PAGE",
                    "NUMPAGES" => "NUMPAGES",
                    _ => return Err(unsupported("Unsupported field instruction; never executed")),
                });
                self.start_byte = text.len();
                self.phase = Phase::Result;
            }
            ("end", Phase::Result) => {
                if !self.cached_text_seen {
                    return Err(unsupported("Field has no explicit stored text cache"));
                }
                if fields.len() >= MAX_FIELDS {
                    return Err(budget());
                }
                fields.push(CachedField {
                    paragraph_index,
                    start_byte: self.start_byte,
                    end_byte: text.len(),
                    field_type: self.field_type.ok_or_else(invalid)?,
                    stored_instruction: std::mem::take(&mut self.instruction),
                    locked: self.locked,
                    dirty: self.dirty,
                    cache_refreshed: false,
                });
                self.phase = Phase::Outside;
            }
            _ => return Err(invalid()),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const BEGIN: &str =
        r#"<w:r><w:fldChar w:fldCharType="begin" w:fldLock="true" w:dirty="1"/></w:r>"#;
    const SEP: &str = r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#;
    const END: &str = r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
    fn code(s: &str) -> String {
        format!("<w:r><w:instrText>{s}</w:instrText></w:r>")
    }
    fn cache(s: &str) -> String {
        format!("<w:r><w:t>{s}</w:t></w:r>")
    }
    fn field(s: &str, t: &str) -> String {
        format!("{BEGIN}{}{SEP}{}{END}", code(s), cache(t))
    }
    fn parse_runs(s: &str) -> Result<(String, Vec<CachedField>), Error> {
        let root =
            xlsx::xml(format!(r#"<w:p xmlns:w="{W}">{s}</w:p>"#).as_bytes()).map_err(mapped)?;
        let mut parser = Parser::default();
        let mut text = String::new();
        let mut breaks = Vec::new();
        let mut fields = Vec::new();
        for r in &root.children {
            parser.run(r, &mut text, 0, &mut breaks, &mut fields)?;
        }
        parser.finish()?;
        Ok((text, fields))
    }
    #[test]
    fn stored_cache_offsets_split_instructions_flags_and_empty_cache() {
        let s = format!(
            "{}{BEGIN}{}{SEP}{}{END}{}",
            cache("雪😀"),
            code(" PA") + &code("GE \\* MERGEFORMAT "),
            cache("999"),
            field("NUMPAGES", "")
        );
        let (text, f) = parse_runs(&s).unwrap();
        assert_eq!(text, "雪😀999");
        assert_eq!(f.len(), 2);
        assert_eq!((f[0].start_byte, f[0].end_byte), (7, 10));
        assert_eq!(f[0].field_type, "PAGE");
        assert_eq!(f[0].locked, Some(true));
        assert_eq!(f[0].dirty, Some(true));
        assert!(!f[0].cache_refreshed);
        assert_eq!((f[1].start_byte, f[1].end_byte), (10, 10));
        assert_eq!(f[1].field_type, "NUMPAGES");
    }
    #[test]
    fn unsupported_instructions_malformed_sequences_and_missing_cache_fail() {
        let good = field("PAGE", "1");
        for s in [
            code("PAGE"),
            BEGIN.into(),
            SEP.into(),
            END.into(),
            format!("{BEGIN}{}{END}", code("PAGE")),
            format!("{BEGIN}{}{SEP}{END}", code("PAGE")),
            format!(
                "{BEGIN}{}{SEP}{BEGIN}{}{END}{END}",
                code("PAGE"),
                cache("1")
            ),
            good.replace(END, ""),
            good.replace(SEP, &format!("{SEP}{SEP}")),
            field("HYPERLINK https://example.invalid", "x"),
            field("INCLUDETEXT file:///private", "x"),
            field("PAGE \\* Arabic", "1"),
            field("PAGE NUMPAGES", "1"),
            field("= 1+1", "2"),
            field("PAGE", "1").replace("<w:t>", "<w:t w:bad=\"x\">"),
            good.replace("w:dirty=\"1\"", "w:dirty=\"yes\""),
            good.replace("<w:instrText>", "<w:instrText w:bad=\"x\">"),
            good.replace(
                "<w:instrText>PAGE</w:instrText>",
                "<w:instrText><w:t>PAGE</w:t></w:instrText>",
            ),
            format!("{BEGIN}{}{SEP}{}{END}", cache("PAGE"), cache("1")),
        ] {
            assert!(parse_runs(&s).is_err(), "{s}");
        }
    }
    #[test]
    fn instruction_byte_limit_is_exact() {
        let exact = " ".repeat(MAX_INSTRUCTION_BYTES - 4) + "PAGE";
        assert!(parse_runs(&field(&exact, "1")).is_ok());
        assert_eq!(
            parse_runs(&field(&(exact + " "), "1"))
                .unwrap_err()
                .exit_code,
            4
        );
    }
}
