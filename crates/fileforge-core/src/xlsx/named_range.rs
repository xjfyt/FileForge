//! Resolve a literal local XLSX defined name into existing sparse selection bounds.
use super::{cell_range_with, coordinate, invalid, CellRange, DefinedName, Workbook};
use crate::Error;
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct NamedRangeSummary {
    pub requested_name: String,
    /// One-based scope of the declaration. None denotes workbook scope.
    pub local_sheet_index: Option<usize>,
    /// One-based source index of the referenced worksheet.
    pub resolved_sheet_index: usize,
}

pub(super) fn resolve(
    workbook: &Workbook,
    names: &[DefinedName],
    requested: &str,
    sheet: Option<usize>,
) -> Result<(usize, CellRange, NamedRangeSummary), Error> {
    let exact = || names.iter().filter(|entry| entry.name == requested);
    let definition = match sheet {
        Some(index) => {
            match unique(exact().filter(|entry| entry.local_sheet_index == Some(index + 1)))? {
                Some(local) => Some(local),
                None => unique(exact().filter(|entry| entry.local_sheet_index.is_none()))?,
            }
        }
        None => unique(exact())?,
    }
    .ok_or_else(|| Error {
        code: "xlsx_defined_name_not_found",
        message: "Exact defined name was not found in the requested scope".into(),
        exit_code: 2,
    })?;
    let (sheet_name, bounds) = static_range(&definition.expression)?;
    let target = workbook
        .sheets
        .iter()
        .position(|candidate| candidate.name == sheet_name)
        .ok_or_else(unsupported_range)?;
    if sheet.is_some_and(|index| index != target) {
        return Err(unsupported_range());
    }
    Ok((
        target,
        bounds,
        NamedRangeSummary {
            requested_name: requested.to_owned(),
            local_sheet_index: definition.local_sheet_index,
            resolved_sheet_index: target + 1,
        },
    ))
}

fn unique<'a>(
    mut entries: impl Iterator<Item = &'a DefinedName>,
) -> Result<Option<&'a DefinedName>, Error> {
    let first = entries.next();
    if entries.next().is_some() {
        return Err(Error {
            code: "xlsx_defined_name_ambiguous",
            message: "More than one exact defined-name declaration matches the requested scope"
                .into(),
            exit_code: 2,
        });
    }
    Ok(first)
}

fn unsupported_range() -> Error {
    Error {
        code: "xlsx_defined_name_unsupported",
        message: "Defined name must reference one local worksheet and one static A1 cell or rectangle in the requested scope".into(),
        exit_code: 3,
    }
}

fn static_range(expression: &str) -> Result<(String, CellRange), Error> {
    let expression = expression.strip_prefix('=').unwrap_or(expression);
    let (sheet, area) = expression.rsplit_once('!').ok_or_else(unsupported_range)?;
    let name = if let Some(quoted) = sheet.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        let mut chars = quoted.chars();
        let mut name = String::new();
        while let Some(ch) = chars.next() {
            if ch == '\'' && chars.next() != Some('\'') {
                return Err(unsupported_range());
            }
            name.push(ch);
        }
        name
    } else if sheet
        .chars()
        .all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '.'))
    {
        sheet.to_owned()
    } else {
        return Err(unsupported_range());
    };
    if name.is_empty() || name.contains(['[', ']', ':']) {
        return Err(unsupported_range());
    }
    let bounds = cell_range_with(area, anchored_coordinate).map_err(|_| unsupported_range())?;
    Ok((name, bounds))
}

fn anchored_coordinate(text: &str) -> Result<(u32, u32), Error> {
    let text = text.strip_prefix('$').unwrap_or(text);
    let split = text.bytes().take_while(u8::is_ascii_uppercase).count();
    let (column, row) = text.split_at(split);
    let row = row.strip_prefix('$').unwrap_or(row);
    if column.is_empty() || column.len() > 3 || row.is_empty() || row.len() > 7 {
        return Err(invalid());
    }
    if !row.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid());
    }
    coordinate(&format!("{column}{row}"))
}
