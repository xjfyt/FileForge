//! Explicit body-table merge geometry. Default extraction never calls this parser.
use super::*;

/// Source anchor geometry in the rectangular table grid (all indices zero-based).
/// Covered slots in Block::Table.rows are empty paragraph vectors, never copies.
#[derive(Debug, Serialize)]
pub struct MergedCell {
    pub block_index: usize,
    pub row_index: usize,
    pub column_index: usize,
    pub row_span: usize,
    pub column_span: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Vertical {
    None,
    Restart,
    Continue,
}

fn declaration(node: &Node) -> Result<Option<&str>, Error> {
    structural(node)?;
    if !node.children.is_empty() || node.attrs.keys().any(|(ns, key)| ns != W || key != "val") {
        return Err(unsupported("Unsupported merge declaration"));
    }
    Ok(node
        .attrs
        .get(&(W.into(), "val".into()))
        .map(String::as_str))
}

fn geometry(cell: &Node) -> Result<(usize, Vertical), Error> {
    validate_table_cell_mode(cell, true)?;
    let Some(properties) = unique(cell, "tcPr")? else {
        return Ok((1, Vertical::None));
    };
    let span = match unique(properties, "gridSpan")? {
        None => 1,
        Some(node) => {
            let value = declaration(node)?.ok_or_else(invalid)?;
            if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
                return Err(unsupported("Only positive decimal gridSpan is supported"));
            }
            let value: usize = value.parse().map_err(|_| budget())?;
            if value == 0 {
                return Err(invalid());
            }
            if value > MAX_TABLE_CELLS {
                return Err(budget());
            }
            value
        }
    };
    let vertical = match unique(properties, "vMerge")? {
        None => Vertical::None,
        Some(node) => match declaration(node)? {
            None | Some("continue") => Vertical::Continue,
            Some("restart") => Vertical::Restart,
            _ => return Err(unsupported("Unsupported vMerge value")),
        },
    };
    Ok((span, vertical))
}

pub(super) fn table(
    node: &Node,
    cells: &mut usize,
    paragraphs: &mut usize,
    links: &mut Links<'_>,
    block_index: usize,
    merges: &mut Vec<MergedCell>,
) -> Result<Block, Error> {
    validate_table_structure(node)?;
    let declared_width = unique(node, "tblGrid")?.map(|grid| grid.children.len());
    let mut width = None;
    let mut rows = Vec::new();
    // Only immediately preceding vertical anchors can be continued. Maps store
    // one entry per anchor, so split/shifted continuations cannot match.
    let mut previous: BTreeMap<usize, usize> = BTreeMap::new();
    for row in node.children.iter().filter(|n| n.name == "tr") {
        validate_table_row(row)?;
        let row_index = rows.len();
        let mut columns = Vec::new();
        let mut current = BTreeMap::new();
        for cell in row.children.iter().filter(|n| n.name == "tc") {
            let (span, vertical) = geometry(cell)?;
            *cells = cells.checked_add(span).ok_or_else(budget)?;
            if *cells > MAX_TABLE_CELLS {
                return Err(budget());
            }
            let column_index = columns.len();
            let mut contents = Vec::new();
            for paragraph in cell.children.iter().filter(|n| n.name == "p") {
                contents.push(table_cell_paragraph(paragraph, paragraphs, links, 0)?);
            }
            validate_table_cell_content(&contents)?;
            if vertical == Vertical::Continue {
                let index = *previous.get(&column_index).ok_or_else(|| {
                    unsupported("Vertical continuation requires a matching preceding anchor")
                })?;
                let anchor = &mut merges[index];
                if anchor.column_span != span || contents.iter().any(|text| !text.is_empty()) {
                    return Err(unsupported(
                        "Vertical continuation must be empty and match its anchor span",
                    ));
                }
                anchor.row_span += 1;
                current.insert(column_index, index);
                columns.push(Vec::new());
            } else {
                if span > 1 || vertical == Vertical::Restart {
                    let index = merges.len();
                    merges.push(MergedCell {
                        block_index,
                        row_index,
                        column_index,
                        row_span: 1,
                        column_span: span,
                    });
                    if vertical == Vertical::Restart {
                        current.insert(column_index, index);
                    }
                }
                columns.push(contents);
            }
            for _ in 1..span {
                columns.push(Vec::new());
            }
        }
        if columns.is_empty()
            || width.is_some_and(|value| value != columns.len())
            || declared_width.is_some_and(|value| value != columns.len())
        {
            return Err(unsupported(
                "Merged-cell mode requires a complete rectangular grid",
            ));
        }
        width = Some(columns.len());
        rows.push(columns);
        previous = current;
    }
    if rows.is_empty() {
        return Err(invalid());
    }
    Ok(Block::Table { rows })
}
