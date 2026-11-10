//! Prepare a private XLSX copy with a selected visible worksheet and print area.
use super::{
    cell_range, content_types, decode_xstring, relationships, xml, Node, MAIN, OFFICE_REL,
    SHEET_TYPE,
};
use crate::{
    ooxml_compat::{OmissionLog, OoxmlCompatibility},
    standard_office_package, Error,
};
use quick_xml::{
    events::{BytesEnd, BytesStart, BytesText, Event},
    name::ResolveResult,
    reader::NsReader,
    Writer,
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashSet},
    io::{Cursor, Read, Seek, Write},
};
use zip::{result::ZipError, write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

const WORKBOOK: &str = "xl/workbook.xml";
const MAX_SELECTION_PART_BYTES: u64 = 1024 * 1024;
pub const MAX_PRINT_CELLS: u64 = 1_000_000;

#[derive(Debug, Serialize)]
pub struct PrintSelection {
    pub sheet: String,
    pub range: Option<String>,
}

fn malformed() -> Error {
    Error {
        code: "invalid_xlsx_print_workbook",
        message: "Expected an ordinary XLSX worksheet and unambiguous workbook print metadata"
            .into(),
        exit_code: 2,
    }
}

fn zip_output_error(error: ZipError) -> Error {
    match error {
        ZipError::Io(error) => Error::io(error),
        _ => malformed(),
    }
}

fn unsupported(message: impl Into<String>) -> Error {
    Error {
        code: "unsupported_xlsx_print_selection",
        message: message.into(),
        exit_code: 3,
    }
}

fn invalid_range() -> Error {
    Error {
        code: "invalid_xlsx_print_range",
        message: "Use an in-bounds A1 cell or increasing rectangle, for example A1 or A1:B10"
            .into(),
        exit_code: 2,
    }
}

fn read_xml(archive: &mut ZipArchive<Cursor<&[u8]>>, part: &str) -> Result<Vec<u8>, Error> {
    let file = archive.by_name(part).map_err(|_| malformed())?;
    if file.size() > MAX_SELECTION_PART_BYTES {
        return Err(Error::security(
            "XLSX print metadata exceeds its byte budget",
        ));
    }
    let mut bytes = Vec::new();
    file.take(MAX_SELECTION_PART_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| malformed())?;
    if bytes.len() as u64 > MAX_SELECTION_PART_BYTES {
        return Err(Error::security(
            "XLSX print metadata exceeds its byte budget",
        ));
    }
    Ok(bytes)
}

fn print_formula(sheet: &str, input: &str) -> Result<String, Error> {
    let range = cell_range(input).map_err(|_| invalid_range())?;
    let rows = u64::from(range.end_row - range.start_row + 1);
    let columns = u64::from(range.end_column - range.start_column + 1);
    if rows * columns > MAX_PRINT_CELLS {
        return Err(Error::security(
            "XLSX print area exceeds the selected cell budget",
        ));
    }
    let absolute = |cell: &str| {
        let (column, row) = cell.split_at(
            cell.find(|c: char| c.is_ascii_digit())
                .expect("checked coordinate"),
        );
        format!("${column}${row}")
    };
    let (start, end) = input.split_once(':').unwrap_or((input, input));
    Ok(format!(
        "'{}'!{}:{}",
        sheet.replace('\'', "''"),
        absolute(start),
        absolute(end)
    ))
}

fn occurrences(node: &Node, name: &str) -> usize {
    usize::from(node.is(MAIN, name))
        + node
            .children
            .iter()
            .map(|child| occurrences(child, name))
            .sum::<usize>()
}

struct Plan {
    selected: usize,
    hide_sheets: Vec<bool>,
    keep_names: Vec<bool>,
    has_names: bool,
    formula: Option<String>,
}

fn plan(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    workbook: &Node,
    target: &str,
    formula: Option<String>,
) -> Result<Plan, Error> {
    let parts: BTreeMap<_, _> = archive
        .file_names()
        .map(|name| (name.to_owned(), Vec::new()))
        .collect();
    if parts
        .keys()
        .any(|name| name.to_ascii_lowercase().starts_with("_xmlsignatures/"))
    {
        return Err(unsupported(
            "Sheet selection requires an unsigned XLSX package",
        ));
    }
    let types = content_types(&xml(&read_xml(archive, "[Content_Types].xml")?)?)?;
    let mut log = OmissionLog::default();
    let roots = relationships(
        &xml(&read_xml(archive, "_rels/.rels")?)?,
        "",
        &parts,
        OoxmlCompatibility::Strict,
        &mut log,
    )?;
    let office_kind = format!("{OFFICE_REL}/officeDocument");
    let mut books = roots.values().filter(|rel| rel.kind == office_kind);
    if books.next().is_none_or(|rel| rel.target != WORKBOOK) || books.next().is_some() {
        return Err(malformed());
    }
    let rels = relationships(
        &xml(&read_xml(archive, "xl/_rels/workbook.xml.rels")?)?,
        "xl",
        &parts,
        OoxmlCompatibility::Strict,
        &mut log,
    )?;
    let sheets = workbook.child("sheets")?.ok_or_else(malformed)?;
    let names = workbook.child("definedNames")?;
    let views = workbook.child("bookViews")?;
    let defined = names.map_or(&[][..], |node| node.children.as_slice());
    let view_count = views.map_or(0, |node| {
        node.children
            .iter()
            .filter(|view| view.is(MAIN, "workbookView"))
            .count()
    });
    // Prevent alternate markup from defining a different sheet list, print
    // scope or active workbook view. Unrelated metadata stays byte-for-byte.
    if !workbook.is(MAIN, "workbook")
        || sheets.children.is_empty()
        || occurrences(workbook, "sheets") != 1
        || occurrences(workbook, "sheet") != sheets.children.len()
        || occurrences(workbook, "definedNames") != usize::from(names.is_some())
        || occurrences(workbook, "definedName") != defined.len()
        || occurrences(workbook, "workbookView") != view_count
    {
        return Err(malformed());
    }
    let mut selected = None;
    let mut names_seen = HashSet::new();
    let mut targets_seen = HashSet::new();
    let mut sheet_ids = HashSet::new();
    let mut hide_sheets = Vec::new();
    let relationship_key = (OFFICE_REL.into(), "id".into());
    let worksheet_kind = format!("{OFFICE_REL}/worksheet");
    for (index, sheet) in sheets.children.iter().enumerate() {
        if !sheet.is(MAIN, "sheet") || !sheet.children.is_empty() || !sheet.text.trim().is_empty() {
            return Err(malformed());
        }
        let name = decode_xstring(sheet.attr("name").ok_or_else(malformed)?)?;
        let valid_name = !name.is_empty()
            && !name.contains(['[', ']', ':', '*', '?', '/', '\\'])
            && !name.chars().any(char::is_control);
        let unique_id = sheet
            .attr("sheetId")
            .and_then(|id| id.parse::<u32>().ok())
            .is_some_and(|id| id != 0 && sheet_ids.insert(id));
        if !valid_name || !unique_id || !names_seen.insert(name.to_lowercase()) {
            return Err(malformed());
        }
        let rel = sheet
            .attrs
            .get(&relationship_key)
            .and_then(|id| rels.get(id))
            .ok_or_else(malformed)?;
        if rel.kind != worksheet_kind
            || types.get(&rel.target).map(String::as_str) != Some(SHEET_TYPE)
        {
            return Err(unsupported(
                "Sheet selection supports workbooks containing ordinary worksheets",
            ));
        }
        if !targets_seen.insert(&rel.target) {
            return Err(malformed());
        }
        let visibility = sheet.attr("state").unwrap_or("visible");
        if !matches!(visibility, "visible" | "hidden" | "veryHidden") {
            return Err(malformed());
        }
        if name == target {
            if visibility != "visible" {
                return Err(unsupported("The selected worksheet is hidden"));
            }
            selected = Some(index);
        }
        hide_sheets.push(name != target && visibility == "visible");
    }
    let selected = selected.ok_or_else(|| Error {
        code: "xlsx_print_sheet_not_found",
        message: "The XLSX has no worksheet with that exact name".into(),
        exit_code: 2,
    })?;
    let mut print_names = HashSet::new();
    let mut keep_names = Vec::new();
    for name in defined {
        if !name.is(MAIN, "definedName") || !name.children.is_empty() {
            return Err(malformed());
        }
        let id = name.attr("name").ok_or_else(malformed)?;
        let area = id.eq_ignore_ascii_case("_xlnm.Print_Area");
        let title = id.eq_ignore_ascii_case("_xlnm.Print_Titles");
        if area || title {
            let index = name
                .attr("localSheetId")
                .and_then(|id| id.parse::<usize>().ok())
                .filter(|&index| index < sheets.children.len())
                .ok_or_else(malformed)?;
            if !print_names.insert((index, area)) {
                return Err(malformed());
            }
            keep_names.push(index == selected && formula.is_none());
        } else {
            keep_names.push(true);
        }
    }
    Ok(Plan {
        selected,
        hide_sheets,
        keep_names,
        has_names: names.is_some(),
        formula,
    })
}

fn change_attributes<'a>(
    tag: &BytesStart<'a>,
    replacements: &[(&str, &str)],
) -> Result<BytesStart<'a>, Error> {
    let mut edited = tag.clone();
    edited.clear_attributes();
    for attribute in tag.attributes() {
        let attribute = attribute.map_err(|_| malformed())?;
        if !replacements
            .iter()
            .any(|(key, _)| attribute.key.as_ref() == key.as_bytes())
        {
            edited.push_attribute(attribute);
        }
    }
    for &attribute in replacements {
        edited.push_attribute(attribute);
    }
    Ok(edited)
}

fn write_area(writer: &mut Writer<Vec<u8>>, index: &str, formula: &str) -> Result<(), Error> {
    let tag = BytesStart::new("definedName").with_attributes([
        ("xmlns", MAIN),
        ("name", "_xlnm.Print_Area"),
        ("localSheetId", index),
    ]);
    writer.write_event(Event::Start(tag)).map_err(Error::io)?;
    writer
        .write_event(Event::Text(BytesText::new(formula)))
        .map_err(Error::io)?;
    writer
        .write_event(Event::End(BytesEnd::new("definedName")))
        .map_err(Error::io)
}

fn write_names(writer: &mut Writer<Vec<u8>>, index: &str, formula: &str) -> Result<(), Error> {
    let names = BytesStart::new("definedNames").with_attributes([("xmlns", MAIN)]);
    writer.write_event(Event::Start(names)).map_err(Error::io)?;
    write_area(writer, index, formula)?;
    writer
        .write_event(Event::End(BytesEnd::new("definedNames")))
        .map_err(Error::io)
}

#[derive(Clone, Copy, PartialEq)]
enum Section {
    Other,
    Sheets,
    Names,
    Views,
}

fn rewrite(original: &[u8], plan: &Plan) -> Result<Vec<u8>, Error> {
    let mut reader = NsReader::from_reader(original);
    let mut writer = Writer::new(Vec::with_capacity(original.len() + 256));
    let mut depth = 0usize;
    let mut section = Section::Other;
    let mut sheet_index = 0;
    let mut name_index = 0;
    let mut new_names = plan.formula.as_deref().filter(|_| !plan.has_names);
    let empty_names = plan.formula.is_none() && !plan.keep_names.contains(&true);
    let index = plan.selected.to_string();
    loop {
        let event = reader.read_event().map_err(|_| malformed())?;
        match &event {
            Event::Start(tag) | Event::Empty(tag) => {
                let opened = matches!(event, Event::Start(_));
                let (namespace, local) = reader.resolver().resolve_element(tag.name());
                let name = if matches!(namespace, ResolveResult::Bound(ns) if ns.as_ref() == MAIN.as_bytes())
                {
                    local.as_ref()
                } else {
                    b""
                };
                if depth == 1 {
                    if matches!(
                        name,
                        b"calcPr"
                            | b"oleSize"
                            | b"customWorkbookViews"
                            | b"pivotCaches"
                            | b"smartTagPr"
                            | b"smartTagTypes"
                            | b"webPublishing"
                            | b"fileRecoveryPr"
                            | b"webPublishObjects"
                            | b"extLst"
                    ) {
                        if let Some(formula) = new_names.take() {
                            write_names(&mut writer, &index, formula)?;
                        }
                    }
                    section = match name {
                        b"sheets" => Section::Sheets,
                        b"definedNames" => Section::Names,
                        b"bookViews" => Section::Views,
                        _ => Section::Other,
                    };
                    if section == Section::Names {
                        if empty_names {
                            if opened {
                                reader.read_to_end(tag.name()).map_err(|_| malformed())?;
                            }
                            section = Section::Other;
                            continue;
                        }
                        if !opened {
                            if let Some(formula) = plan.formula.as_deref() {
                                writer
                                    .write_event(Event::Start(tag.clone()))
                                    .map_err(Error::io)?;
                                write_area(&mut writer, &index, formula)?;
                                writer
                                    .write_event(Event::End(tag.to_end()))
                                    .map_err(Error::io)?;
                                section = Section::Other;
                                continue;
                            }
                        }
                    }
                }
                let edited = if depth == 2 && section == Section::Sheets && name == b"sheet" {
                    let hide = *plan.hide_sheets.get(sheet_index).ok_or_else(malformed)?;
                    sheet_index += 1;
                    hide.then(|| change_attributes(tag, &[("state", "hidden")]))
                        .transpose()?
                } else if depth == 2 && section == Section::Names && name == b"definedName" {
                    let keep = *plan.keep_names.get(name_index).ok_or_else(malformed)?;
                    name_index += 1;
                    if !keep {
                        if opened {
                            reader.read_to_end(tag.name()).map_err(|_| malformed())?;
                        }
                        continue;
                    }
                    None
                } else if depth == 2 && section == Section::Views && name == b"workbookView" {
                    Some(change_attributes(
                        tag,
                        &[("activeTab", &index), ("firstSheet", &index)],
                    )?)
                } else {
                    None
                };
                if opened {
                    depth += 1;
                }
                if let Some(edited) = edited {
                    let event = if opened {
                        Event::Start(edited)
                    } else {
                        Event::Empty(edited)
                    };
                    writer.write_event(event).map_err(Error::io)?;
                    continue;
                }
            }
            Event::End(_) => {
                if depth == 2 && section == Section::Names {
                    if let Some(formula) = plan.formula.as_deref() {
                        write_area(&mut writer, &index, formula)?;
                    }
                }
                if depth == 1 {
                    if let Some(formula) = new_names.take() {
                        write_names(&mut writer, &index, formula)?;
                    }
                }
                depth = depth.checked_sub(1).ok_or_else(malformed)?;
            }
            Event::Eof => break,
            _ => {}
        }
        writer.write_event(event).map_err(Error::io)?;
    }
    Ok(writer.into_inner())
}

/// Write a selection-only copy to a private destination. The original archive
/// is immutable, and its other compressed parts are copied without decoding.
pub fn prepare<W: Write + Seek>(
    source: &[u8],
    target: &str,
    range: Option<&str>,
    output: W,
) -> Result<PrintSelection, Error> {
    if standard_office_package(source)? != Some("xlsx") {
        return Err(unsupported(
            "Sheet selection requires a standard XLSX package",
        ));
    }
    let formula = range
        .map(|range| print_formula(target, range))
        .transpose()?;
    let mut archive = ZipArchive::new(Cursor::new(source)).map_err(|_| malformed())?;
    let workbook = read_xml(&mut archive, WORKBOOK)?;
    let plan = plan(&mut archive, &xml(&workbook)?, target, formula)?;
    let workbook = rewrite(&workbook, &plan)?;
    let mut writer = ZipWriter::new(output);
    for index in 0..archive.len() {
        let part = archive.by_index_raw(index).map_err(|_| malformed())?;
        if part.name() == WORKBOOK {
            writer
                .start_file(
                    WORKBOOK,
                    SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
                )
                .map_err(zip_output_error)?;
            writer.write_all(&workbook).map_err(Error::io)?;
        } else {
            writer.raw_copy_file(part).map_err(zip_output_error)?;
        }
    }
    writer.finish().map_err(zip_output_error)?;
    Ok(PrintSelection {
        sheet: target.into(),
        range: range.map(str::to_owned),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: &str = "_xlnm.Print_Area";
    const TITLE: &str = "_xlnm.Print_Titles";
    const SHEET: &str = "O'Brian & 中文";

    fn archive(names: &str) -> Vec<u8> {
        let book = format!(
            r#"<w:workbook xmlns:w="{MAIN}" xmlns:r="{OFFICE_REL}">
          <w:bookViews><w:workbookView activeTab="0"/></w:bookViews>
          <w:sheets>
            <w:sheet name="Other" sheetId="5" r:id="a" />
            <w:sheet name="O'Brian &amp; 中文" sheetId="8" r:id="b" />
            <w:sheet name="Secret" sheetId="9" r:id="c" state="veryHidden" />
          </w:sheets>{names}<w:calcPr calcId="1"/>
        </w:workbook>"#
        );
        let types = format!(
            r#"<Types xmlns="{}">
            <Override PartName="/{WORKBOOK}" ContentType="{}"/>
            <Override PartName="/xl/worksheets/one.xml" ContentType="{SHEET_TYPE}"/>
            <Override PartName="/xl/worksheets/two.xml" ContentType="{SHEET_TYPE}"/>
            <Override PartName="/xl/worksheets/three.xml" ContentType="{SHEET_TYPE}"/>
            </Types>"#,
            super::super::TYPES,
            super::super::BOOK_TYPE
        );
        let roots = format!(
            r#"<Relationships xmlns="{}"><Relationship Id="root" Type="{OFFICE_REL}/officeDocument" Target="{WORKBOOK}"/></Relationships>"#,
            super::super::REL
        );
        let rels = format!(
            r#"<Relationships xmlns="{}">
            <Relationship Id="a" Type="{OFFICE_REL}/worksheet" Target="worksheets/one.xml"/>
            <Relationship Id="b" Type="{OFFICE_REL}/worksheet" Target="worksheets/two.xml"/>
            <Relationship Id="c" Type="{OFFICE_REL}/worksheet" Target="worksheets/three.xml"/>
            </Relationships>"#,
            super::super::REL
        );
        crate::testzip::package(&[
            ("[Content_Types].xml", types.as_bytes()),
            ("_rels/.rels", roots.as_bytes()),
            (WORKBOOK, book.as_bytes()),
            ("xl/_rels/workbook.xml.rels", rels.as_bytes()),
            ("xl/worksheets/one.xml", b"formula source part"),
            ("xl/worksheets/two.xml", b"selected sheet part"),
            ("xl/worksheets/three.xml", b"hidden sheet part"),
        ])
    }

    fn prepare_book(source: &[u8], range: Option<&str>) -> Node {
        let mut output = Cursor::new(Vec::new());
        let selection = prepare(source, SHEET, range, &mut output).unwrap();
        assert_eq!(selection.sheet, SHEET);
        assert_eq!(selection.range.as_deref(), range);
        let mut before = ZipArchive::new(Cursor::new(source)).unwrap();
        let mut after = ZipArchive::new(Cursor::new(output.get_ref().as_slice())).unwrap();
        assert_eq!(before.len(), after.len());
        for index in 0..before.len() {
            let name = before.by_index_raw(index).unwrap().name().to_owned();
            if name != WORKBOOK {
                assert_eq!(
                    read_xml(&mut before, &name).unwrap(),
                    read_xml(&mut after, &name).unwrap()
                );
            }
        }
        xml(&read_xml(&mut after, WORKBOOK).unwrap()).unwrap()
    }

    #[test]
    fn explicit_rectangle_replaces_print_metadata_and_hides_other_visible_sheets() {
        let source = archive(&format!(
            r#"<w:definedNames>
          <w:definedName name="{AREA}" localSheetId="0">Other!$A$1:$C$4</w:definedName>
          <w:definedName name="{AREA}" localSheetId="1">Old!</w:definedName>
          <w:definedName name="{TITLE}" localSheetId="1">Old!$1:$1</w:definedName>
          <w:definedName name="KeepMe">Other!$B$2</w:definedName>
        </w:definedNames>"#
        ));
        let book = prepare_book(&source, Some("A4:B10"));
        let sheets = &book.child("sheets").unwrap().unwrap().children;
        assert_eq!(
            sheets
                .iter()
                .map(|sheet| sheet.attr("state"))
                .collect::<Vec<_>>(),
            [Some("hidden"), None, Some("veryHidden")]
        );
        assert_eq!(
            book.child("bookViews").unwrap().unwrap().children[0].attr("activeTab"),
            Some("1")
        );
        let names = &book.child("definedNames").unwrap().unwrap().children;
        assert_eq!(names.len(), 2);
        assert_eq!(names[0].attr("name"), Some("KeepMe"));
        assert_eq!(names[0].text, "Other!$B$2");
        assert_eq!(names[1].attr("name"), Some(AREA));
        assert_eq!(names[1].attr("localSheetId"), Some("1"));
        assert_eq!(names[1].text, "'O''Brian & 中文'!$A$4:$B$10");
    }

    #[test]
    fn selection_preserves_target_print_area_and_can_add_names_at_schema_position() {
        let original = archive(&format!(
            r#"<w:definedNames><w:definedName name="{AREA}" localSheetId="1">Existing</w:definedName></w:definedNames>"#
        ));
        let book = prepare_book(&original, None);
        assert_eq!(
            book.child("definedNames").unwrap().unwrap().children[0].text,
            "Existing"
        );
        for original in [archive(""), archive("<w:definedNames/>")] {
            let book = prepare_book(&original, Some("A1"));
            assert_eq!(
                book.children
                    .iter()
                    .map(|node| node.name.as_str())
                    .collect::<Vec<_>>(),
                ["bookViews", "sheets", "definedNames", "calcPr"]
            );
            assert!(book.child("definedNames").unwrap().unwrap().children[0]
                .text
                .ends_with("!$A$1:$A$1"));
        }
    }

    #[test]
    fn selection_rejects_hidden_missing_ambiguous_and_out_of_budget_requests() {
        let source = archive("");
        let error = |sheet, range| {
            prepare(&source, sheet, range, Cursor::new(Vec::new()))
                .unwrap_err()
                .code
        };
        assert_eq!(error("Secret", None), "unsupported_xlsx_print_selection");
        assert_eq!(error("Missing", None), "xlsx_print_sheet_not_found");
        for invalid in ["XFE1", "A1048577", "B9:A8", "A0", "A1:B2,C3"] {
            assert_eq!(error(SHEET, Some(invalid)), "invalid_xlsx_print_range");
        }
        assert_eq!(error(SHEET, Some("A1:XFD1048576")), "security_rejected");
        let ambiguous = archive("<w:definedNames/><w:definedNames/>");
        assert!(prepare(&ambiguous, SHEET, Some("A1"), Cursor::new(Vec::new())).is_err());
    }
}
