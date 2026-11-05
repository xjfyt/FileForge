//! Only direct slide-local text-run click links, never live links or actions.
use super::*;

#[derive(Debug, Serialize)]
pub struct Hyperlink {
    /// Zero-based among all paragraphs on this slide, including table cells.
    pub paragraph_index: usize,
    /// Half-open UTF-8 byte span in the stored paragraph text.
    pub start_byte: usize,
    pub end_byte: usize,
    pub relationship_id: String,
    pub target: String,
    pub target_mode: &'static str,
}

pub(super) struct Links<'a> {
    relations: Option<&'a BTreeMap<String, Relation>>,
    used: BTreeSet<&'a str>,
    pub items: Vec<Hyperlink>,
}
impl<'a> Links<'a> {
    pub fn new(relations: Option<&'a BTreeMap<String, Relation>>) -> Self {
        Self {
            relations,
            used: BTreeSet::new(),
            items: Vec::new(),
        }
    }
    pub fn run_properties(
        &mut self,
        n: &Node,
        b: &mut Budget,
        start_byte: usize,
        length: usize,
    ) -> Result<(), Error> {
        // Preserve the older rPr decoration checks, except for this exact direct
        // child. Do not add hlinkClick to the recursive decoration whitelist.
        structural(n)?;
        if !n.is(A, "rPr") || n.attrs.keys().any(|(ns, _)| ns == R) {
            return Err(unsupported(
                "PPTX relationship-bearing run properties are unsupported",
            ));
        }
        unique(n, A, "hlinkClick")?;
        for c in &n.children {
            if !c.is(A, "hlinkClick") {
                decoration(c)?;
                continue;
            }
            structural(c)?;
            if !c.children.is_empty() || c.attrs.keys().any(|(ns, name)| ns != R || name != "id") {
                return Err(unsupported("Only direct text-run click links with a relationship ID and no actions or extensions are supported"));
            }
            let id = attr(c, R, "id")
                .filter(|id| !id.is_empty())
                .ok_or_else(invalid)?;
            let (key, rel) = self
                .relations
                .and_then(|rels| rels.get_key_value(id))
                .ok_or_else(invalid)?;
            if rel.kind != format!("{R}/hyperlink") || !rel.external {
                return Err(invalid());
            }
            charge(&mut b.hyperlinks, 1, MAX_HYPERLINKS)?;
            charge(
                &mut b.hyperlink_metadata_bytes,
                id.len() + rel.target.len() + "External".len(),
                MAX_HYPERLINK_METADATA_BYTES,
            )?;
            let end_byte = start_byte.checked_add(length).ok_or_else(budget)?;
            self.items.push(Hyperlink {
                paragraph_index: b.paragraphs - b.slide_paragraph_start - 1,
                start_byte,
                end_byte,
                relationship_id: id.into(),
                target: rel.target.clone(),
                target_mode: "External",
            });
            self.used.insert(key.as_str());
        }
        Ok(())
    }
    pub fn finish(&self) -> Result<(), Error> {
        if self.relations.is_some_and(|rels| {
            rels.iter().any(|(id, r)| {
                r.kind == format!("{R}/hyperlink") && !self.used.contains(id.as_str())
            })
        }) {
            return Err(unsupported(
                "Unreferenced slide-local hyperlink relationships are unsupported",
            ));
        }
        Ok(())
    }
}
