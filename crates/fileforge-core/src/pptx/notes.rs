//! Explicit read of stored speaker notes, independent of slide body extraction.
use super::*;

pub(super) const NOTES_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml";
pub(super) const NOTES_MASTER_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.notesMaster+xml";

#[derive(Debug, Serialize)]
pub struct NotesReport {
    #[serde(flatten)]
    pub report: Report,
    pub presentation_notes: Option<PresentationNotes>,
}

#[derive(Debug, Serialize)]
pub struct PresentationNotes {
    pub source_slide_count: usize,
    pub slides: Vec<SlideNotes>,
}

#[derive(Debug, Serialize)]
pub struct SlideNotes {
    pub index: usize,
    pub id: u32,
    pub hidden: bool,
    #[serde(skip)]
    pub(crate) slide_part: String,
    pub notes_part: Option<String>,
    pub paragraphs: Vec<String>,
}

fn read_xml(
    parts: &BTreeMap<String, Vec<u8>>,
    name: &str,
    budget: &mut Budget,
) -> Result<Node, Error> {
    let data = parts.get(name).ok_or_else(invalid)?;
    let node = xlsx::xml(data).map_err(mapped)?;
    xml_charge(&node, budget)?;
    Ok(node)
}

fn read_relationships(
    parts: &BTreeMap<String, Vec<u8>>,
    source: &str,
    allow_slide_links: bool,
    budget: &mut Budget,
) -> Result<BTreeMap<String, Relation>, Error> {
    let (base, leaf) = source.rsplit_once('/').unwrap_or(("", source));
    let path = match (base, leaf) {
        ("", "") => "_rels/.rels".into(),
        ("", leaf) => format!("_rels/{leaf}.rels"),
        (base, leaf) => format!("{base}/_rels/{leaf}.rels"),
    };
    if !parts.contains_key(&path) {
        return Ok(BTreeMap::new());
    }
    let root = read_xml(parts, &path, budget)?;
    if !root.attrs.is_empty()
        || root.children.iter().any(|relation| {
            relation.attrs.keys().any(|(namespace, name)| {
                !namespace.is_empty()
                    || !["Id", "Type", "Target", "TargetMode"].contains(&name.as_str())
            })
        })
    {
        return Err(unsupported(
            "Unsupported speaker notes relationship attributes",
        ));
    }
    // Apply strict relationship checks even when package compatibility is lossy.
    // A missing/invalid notes edge cannot be downgraded to an empty note.
    relationships(
        &root,
        base,
        parts,
        allow_slide_links,
        budget,
        OoxmlCompatibility::Strict,
        &mut OmissionLog::default(),
    )
}

fn single_target<'a>(
    relations: &'a BTreeMap<String, Relation>,
    role: &str,
) -> Result<Option<&'a str>, Error> {
    let kind = format!("{R}/{role}");
    let mut matching = relations.values().filter(|relation| relation.kind == kind);
    let Some(first) = matching.next() else {
        return Ok(None);
    };
    if first.external || matching.next().is_some() {
        return Err(invalid());
    }
    Ok(Some(&first.target))
}

fn notes_text(root: &Node, budget: &mut Budget) -> Result<Vec<String>, Error> {
    if !root.is(P, "notes") {
        return Err(invalid());
    }
    only(root, P, &["cSld", "clrMapOvr"])?;
    let common = required(root, P, "cSld")?;
    only(common, P, &["bg", "spTree"])?;
    let tree = required(common, P, "spTree")?;
    only(tree, P, &["nvGrpSpPr", "grpSpPr", "sp"])?;
    let mut paragraphs = Vec::new();
    for shape in tree.children.iter().filter(|shape| shape.is(P, "sp")) {
        charge(&mut budget.shapes, 1, MAX_SHAPES)?;
        only(shape, P, &["nvSpPr", "spPr", "style", "txBody"])?;
        let metadata = required(shape, P, "nvSpPr")?;
        nonvisual(metadata, &["cNvPr", "cNvSpPr", "nvPr"])?;
        let props = required(metadata, P, "nvPr")?;
        let placeholder = unique(props, P, "ph")?;
        if matches!(
            placeholder.and_then(|value| value.attr("type")),
            Some("sldImg" | "sldNum" | "hdr" | "ftr" | "dt")
        ) {
            continue;
        }
        if let Some(placeholder) = placeholder {
            if placeholder.attr("type") != Some("body") {
                return Err(unsupported("Unsupported speaker notes placeholder type"));
            }
        }
        if let Some(body) = unique(shape, P, "txBody")? {
            let mut links = Links::new(None);
            budget.slide_paragraph_start = budget.paragraphs;
            paragraphs.extend(text_body(body, budget, &mut links)?);
            links.finish()?;
            if !budget.fields.is_empty() {
                return Err(unsupported(
                    "Cached fields in speaker notes are unsupported",
                ));
            }
        }
    }
    Ok(paragraphs)
}

pub(super) fn parse(
    parts: &BTreeMap<String, Vec<u8>>,
    selection: &Selection,
    compatibility: OoxmlCompatibility,
    log: &mut OmissionLog,
) -> Result<PresentationNotes, Error> {
    if parts
        .keys()
        .any(|name| name.to_ascii_lowercase().ends_with("vbaproject.bin"))
    {
        return Err(unsupported("Macro-enabled PPTX packages are unsupported"));
    }
    let mut budget = Budget::default();
    let content_types = read_xml(parts, "[Content_Types].xml", &mut budget)?;
    let types = ContentTypes::parse(&content_types)
        .map_err(mapped)?
        .overrides;
    let main = read_relationships(parts, "", false, &mut budget)?;
    let main = single_target(&main, "officeDocument")?.ok_or_else(invalid)?;
    if types.get(main).map(String::as_str) != Some(MAIN_TYPE) {
        return Err(unsupported(
            "Only Transitional non-macro PPTX presentations are supported",
        ));
    }
    let presentation = read_xml(parts, main, &mut budget)?;
    let slide_relations = read_relationships(parts, main, false, &mut budget)?;
    let entries = slide_entries(&presentation, &types, |id| {
        related(&slide_relations, id, "slide")
    })?;
    let source_slide_count = entries.len();
    let selected = selection
        .slides
        .as_deref()
        .map(|spec| selected_indices(spec, source_slide_count))
        .transpose()?;
    let mut slides = Vec::new();
    let mut assigned_notes = BTreeSet::new();
    for (position, (id, path)) in entries.into_iter().enumerate() {
        let index = position + 1;
        let slide = read_xml(parts, path, &mut budget)?;
        let hidden = slide_hidden(&slide)?;
        let slide_notes = read_relationships(parts, path, true, &mut budget)?;
        let notes_part = single_target(&slide_notes, "notesSlide")?;
        let mut paragraphs = Vec::new();
        if let Some(notes) = notes_part {
            if types.get(notes).map(String::as_str) != Some(NOTES_TYPE)
                || !assigned_notes.insert(notes.to_owned())
            {
                return Err(invalid());
            }
            let relations = read_relationships(parts, notes, false, &mut budget)?;
            if relations.values().any(|relation| {
                !matches!(
                    relation
                        .kind
                        .strip_prefix(R)
                        .and_then(|kind| kind.strip_prefix('/')),
                    Some("slide" | "notesMaster")
                )
            }) {
                return Err(unsupported("Unsupported speaker notes relationship"));
            }
            if single_target(&relations, "slide")? != Some(path) {
                return Err(invalid());
            }
            if let Some(master) = single_target(&relations, "notesMaster")? {
                if types.get(master).map(String::as_str) != Some(NOTES_MASTER_TYPE) {
                    return Err(invalid());
                }
            }
            let root = read_xml(parts, notes, &mut budget)?;
            paragraphs = notes_text(&root, &mut budget)?;
        }
        if selected
            .as_ref()
            .is_none_or(|indices| indices.contains(&index))
        {
            slides.push(SlideNotes {
                index,
                id,
                hidden,
                slide_part: path.to_owned(),
                notes_part: notes_part.map(str::to_owned),
                paragraphs,
            });
        }
    }
    for (path, kind) in &types {
        if kind == NOTES_TYPE && !assigned_notes.contains(path) {
            if !compatibility.is_lossy() {
                return Err(unsupported(
                    "Unreferenced speaker notes parts are unsupported",
                ));
            }
            if !parts.contains_key(path) {
                return Err(invalid());
            }
            // Unreachable notes contribute no text and their links are never followed.
            log.record(LOSS_OMITTED_PART, "unreferenced speaker notes part");
        }
    }
    Ok(PresentationNotes {
        source_slide_count,
        slides,
    })
}

/// Read source-ordered note paragraphs from an admitted Transitional PPTX.
pub fn extract(policy: &Policy, path: &Path, selection: &Selection) -> NotesReport {
    let start = Instant::now();
    let mut report = Report::new(path);
    report.engine = "fileforge-pptx-speaker-notes";
    let mut options = policy.ooxml_options();
    // Check note shape and text subtrees before any lossy omission can hide
    // unsupported relationships or markup. Ordinary slide bodies are not read.
    options.preserve_names = &["cSld"];
    let mut log = OmissionLog::default();
    let result = (|| {
        let file = policy.open(path)?;
        let size = file.metadata().map_err(Error::io)?.len();
        report.input.size_bytes = Some(size);
        if size > options.max_input_bytes {
            return Err(budget());
        }
        let mut bytes = Vec::new();
        file.take(options.max_input_bytes + 1)
            .read_to_end(&mut bytes)
            .map_err(Error::io)?;
        report.input.bytes_probed = bytes.len();
        if bytes.len() as u64 > options.max_input_bytes {
            return Err(budget());
        }
        let parts = xlsx::decode_parts_with_options(&bytes, &options, &mut log).map_err(mapped)?;
        parse(&parts, selection, options.compatibility, &mut log)
    })();
    let presentation_notes = match result {
        Ok(notes) => {
            report.input.detected_format = Some(Format::OoxmlPresentation);
            report.input.evidence = Some("bounded_pptx_speaker_note_graph_parse");
            report.fidelity = "stored_speaker_note_paragraphs_only";
            xlsx::apply_compatibility_losses(&mut report, log, options.compatibility);
            report.notices.push(Diagnostic {
                code: "pptx_speaker_notes_scope".into(),
                message: "Stored body-placeholder and plain text-shape paragraphs only. Slide bodies, note-master inheritance, slide images, dates, headers, footers and page numbers are not extracted. Selection filters emitted slides after note checks on the full presentation. No link target is accessed and no rendering or OCR is performed.".into(),
            });
            Some(notes)
        }
        Err(error) => {
            report.status = "failed";
            report.exit_code = error.exit_code;
            report.diagnostics.push(Diagnostic {
                code: error.code.into(),
                message: error.message,
            });
            None
        }
    };
    report.duration_ms = start.elapsed().as_millis();
    NotesReport {
        report,
        presentation_notes,
    }
}
