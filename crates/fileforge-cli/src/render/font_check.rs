//! Family availability for the selected slide model. No font installation or glyph inference.
use super::{MAX_FAMILY_CHARS, MAX_MISSING_FAMILIES};
use deckcraft_fonts::{script::slot_of, FontDb, FontSlot};
use deckcraft_model::resolve::{self, Ctx};
use deckcraft_model::text::TextBody;
use deckcraft_model::{Presentation, Shape, ShapeKind};
use std::collections::HashSet;

const MAX_NODES: usize = 50_000;
const MAX_TEXT_BYTES: usize = 2 * 1024 * 1024;
const MAX_LOOKUPS: usize = 256;
const MAX_GROUP_DEPTH: usize = 32;

#[derive(Default, serde::Serialize)]
pub(super) struct FontCheck {
    pub missing_families: Vec<String>,
    truncated: bool,
}

#[derive(Default)]
struct Scan {
    report: FontCheck,
    seen: HashSet<String>,
    nodes: usize,
    text_bytes: usize,
}

impl Scan {
    // Exhaustion ends the entire traversal, including loops over empty table rows and groups.
    fn visit(&mut self) -> Option<()> {
        self.nodes += 1;
        (self.nodes <= MAX_NODES).then_some(())
    }

    fn family(&mut self, name: &str) -> Option<()> {
        if name.len() > MAX_FAMILY_CHARS * 4
            || name.chars().count() > MAX_FAMILY_CHARS
            || name.chars().any(|c| {
                c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
        {
            self.report.truncated = true;
            return Some(());
        }
        let family = name.trim();
        if family.is_empty()
            || family.starts_with('.')
            || !self.seen.insert(family.to_ascii_lowercase())
        {
            return Some(());
        }
        if self.seen.len() > MAX_LOOKUPS {
            return None;
        }
        if !FontDb::global().has_family(family) {
            if self.report.missing_families.len() >= MAX_MISSING_FAMILIES {
                return None;
            }
            self.report.missing_families.push(family.to_owned());
        }
        Some(())
    }

    fn body(&mut self, ctx: &Ctx<'_>, shape: &Shape, body: &TextBody) -> Option<()> {
        for para in &body.paragraphs {
            self.visit()?;
            for run in &para.runs {
                self.visit()?;
                self.text_bytes += run.text.len();
                if self.text_bytes > MAX_TEXT_BYTES {
                    return None;
                }
                if run.text.trim().is_empty() {
                    continue;
                }
                let props = resolve::run(ctx, shape, para, &run.props);
                self.family(&resolve::font_family(ctx, &props))?;
                // An unused alternate face on a Latin-only run is not a missing-font signal.
                for (slot, face) in [
                    (FontSlot::EastAsian, props.font_ea.as_deref()),
                    (FontSlot::ComplexScript, props.font_cs.as_deref()),
                ] {
                    if let Some(name) = face {
                        if run.text.chars().any(|c| slot_of(c) == Some(slot)) {
                            self.family(&ctx.master.theme.font(name))?;
                        }
                    }
                }
            }
        }
        Some(())
    }

    fn shapes(&mut self, ctx: &Ctx<'_>, shapes: &[Shape], depth: usize) -> Option<()> {
        if depth > MAX_GROUP_DEPTH {
            return None;
        }
        for shape in shapes {
            self.visit()?;
            if shape.hidden {
                continue;
            }
            if let Some(body) = &shape.text {
                self.body(ctx, shape, body)?;
            }
            if let ShapeKind::Table(table) = &shape.kind {
                for row in &table.rows {
                    self.visit()?;
                    for cell in &row.cells {
                        self.visit()?;
                        if !cell.is_covered() {
                            self.body(ctx, shape, &cell.text)?;
                        }
                    }
                }
            }
            if !shape.children().is_empty() {
                self.shapes(ctx, shape.children(), depth + 1)?;
            }
        }
        Some(())
    }
}

pub(super) fn inspect(deck: &Presentation, selected: Option<&[usize]>) -> FontCheck {
    let mut scan = Scan::default();
    // DeckCraft receives zero-based source indices. Full PDF export skips hidden slides.
    for (index, slide) in deck.slides.iter().enumerate() {
        if slide.hidden || selected.is_some_and(|pages| !pages.contains(&index)) {
            continue;
        }
        let Some(ctx) = Ctx::for_slide(deck, slide) else {
            scan.report.truncated = true;
            continue;
        };
        if scan.shapes(&ctx, &slide.shapes, 0).is_none() {
            scan.report.truncated = true;
            break;
        }
    }
    scan.report
}

#[cfg(test)]
mod tests {
    use super::*;
    use deckcraft_model::table::Table;
    use deckcraft_model::text::{Run, RunProps};

    fn body(name: &str) -> TextBody {
        let mut body = TextBody::from_text("sample");
        body.paragraphs[0].runs[0].props.font = Some(name.into());
        body
    }

    fn check(shapes: Vec<Shape>) -> FontCheck {
        let mut deck = Presentation::default();
        let slide = std::sync::Arc::make_mut(&mut deck.slides[0]);
        slide.shapes = shapes;
        slide.notes = body("FileForgeHiddenNote");
        inspect(&deck, None)
    }

    #[test]
    fn table_cells_skip_covered_text_hidden_shapes_and_empty_runs() {
        let mut table = Table::new(1, 3, 300., 12.);
        let cells = &mut table.rows[0].cells;
        cells[0].text = body("FileForgeMissingCell");
        cells[1].text = body("fileforgemissingcell");
        cells[2].text = body("FileForgeCovered");
        cells[2].h_merge = true;
        let mut empty = body("FileForgeWhitespace");
        empty.paragraphs[0].runs[0].text = "   ".into();
        let report = check(vec![
            Shape {
                kind: ShapeKind::Table(table),
                ..Default::default()
            },
            Shape {
                text: Some(body("FileForgeHidden")),
                hidden: true,
                ..Default::default()
            },
            Shape {
                text: Some(empty),
                ..Default::default()
            },
        ]);
        assert_eq!(report.missing_families, ["FileForgeMissingCell"]);
        assert!(!report.truncated);
    }

    #[test]
    fn east_asian_family_requires_corresponding_text() {
        let mut body = body("FileForgeMissingPrimary");
        body.paragraphs[0].runs[0].props.font_ea = Some("FileForgeMissingCJK".into());
        let report = check(vec![Shape {
            text: Some(body.clone()),
            ..Default::default()
        }]);
        assert_eq!(report.missing_families, ["FileForgeMissingPrimary"]);
        body.paragraphs[0].runs[0].text.push('字');
        let report = check(vec![Shape {
            text: Some(body),
            ..Default::default()
        }]);
        assert_eq!(
            report.missing_families,
            ["FileForgeMissingPrimary", "FileForgeMissingCJK"]
        );
    }

    #[test]
    fn unsafe_names_and_overflow_are_omitted_and_reported() {
        for name in ["a\nb".to_owned(), "a\u{202e}b".to_owned(), "字".repeat(101)] {
            let report = check(vec![Shape {
                text: Some(body(&name)),
                ..Default::default()
            }]);
            assert!(report.truncated && report.missing_families.is_empty());
        }
        let mut body = body("FileForgeMissing0");
        for i in 1..=MAX_MISSING_FAMILIES {
            body.paragraphs[0].runs.push(Run::with(
                "x",
                RunProps {
                    font: Some(format!("FileForgeMissing{i}")),
                    ..Default::default()
                },
            ));
        }
        let report = check(vec![Shape {
            text: Some(body),
            ..Default::default()
        }]);
        assert_eq!(report.missing_families.len(), MAX_MISSING_FAMILIES);
        assert!(report.truncated);
    }
}
