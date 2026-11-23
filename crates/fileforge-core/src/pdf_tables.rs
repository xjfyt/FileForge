//! Opt-in geometry for closed, axis-aligned ruled grids in page content.
use super::{is_cjk_ish, Obj};
use serde::Serialize;
use std::collections::BTreeMap;

const EPS: f64 = 1.1; // Allow sub-point gaps where neighbouring rules meet.
const FILL_EPS: f64 = 0.05; // Adjacent painted cells must share their edges.
const BASELINE_EPS: f64 = 1.5;
const MAX_RULES: usize = 1024;
const MAX_RUNS: usize = 16_384;
const MAX_GRID_CELLS: usize = 4096;
const MAX_PAGE_CELL_CHECKS: usize = 1_000_000;
pub(super) const MAX_DOCUMENT_GEOMETRY_WORK: usize = 8_000_000;

#[derive(Clone, Copy)]
struct Point(f64, f64);

#[derive(Clone, Copy)]
struct Matrix([f64; 6]);

impl Default for Matrix {
    fn default() -> Self {
        Self([1., 0., 0., 1., 0., 0.])
    }
}

impl Matrix {
    fn read(args: &[Obj]) -> Option<Self> {
        let mut m = [0.; 6];
        for (i, value) in m.iter_mut().enumerate() {
            *value = args.get(i)?.as_real()?;
            if !value.is_finite() {
                return None;
            }
        }
        Some(Self(m))
    }

    fn at(self, x: f64, y: f64) -> Point {
        let [a, b, c, d, e, f] = self.0;
        Point(a * x + c * y + e, b * x + d * y + f)
    }

    fn concat(self, other: Self) -> Self {
        let [a, b, c, d, e, f] = other.0;
        let Point(x, y) = self.at(e, f);
        let [i, j, k, l, _, _] = self.0;
        Self([
            i * a + k * b,
            j * a + l * b,
            i * c + k * d,
            j * c + l * d,
            x,
            y,
        ])
    }

    fn translate(self, x: f64, y: f64) -> Self {
        let Point(x, y) = self.at(x, y);
        let [a, b, c, d, _, _] = self.0;
        Self([a, b, c, d, x, y])
    }
}

#[derive(Clone, Copy)]
struct Graphics {
    ctm: Matrix,
    horizontal_scale: f64,
    char_space: f64,
    word_space: f64,
    rise: f64,
    leading: f64,
    render_mode: i64,
    clipped: bool,
}

impl Default for Graphics {
    fn default() -> Self {
        Self {
            ctm: Matrix::default(),
            horizontal_scale: 1.,
            char_space: 0.,
            word_space: 0.,
            rise: 0.,
            leading: 0.,
            render_mode: 0,
            clipped: false,
        }
    }
}

#[derive(Clone, Copy)]
struct Rule {
    vertical: bool,
    fixed: f64,
    start: f64,
    end: f64,
}

#[derive(Clone, Copy)]
struct PaintedCell {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

impl PaintedCell {
    fn rectangle(ctm: Matrix, Point(x, y): Point, Point(px, py): Point) -> Option<Self> {
        let [a, b, c, d, _, _] = ctm.0;
        if !((b == 0. && c == 0.) || (a == 0. && d == 0.))
            || ![x, y, px, py]
                .iter()
                .all(|v| v.is_finite() && v.abs() < 1e6)
            || (x - px).abs() < 3.
            || (y - py).abs() < 3.
        {
            return None;
        }
        Some(Self {
            left: x.min(px),
            top: y.min(py),
            right: x.max(px),
            bottom: y.max(py),
        })
    }
}

struct Run {
    x: f64,
    y: f64,
    end_x: f64,
    size: f64,
    text: String,
    clipped: bool,
}

/// JSON cells are one-based. A merged cell is emitted once, at its anchor.
#[derive(Debug, Serialize)]
pub struct Cell {
    pub row: usize,
    pub column: usize,
    pub row_span: usize,
    pub column_span: usize,
    pub text: String,
}

/// An admitted table from page content rules, in top-to-bottom row order.
#[derive(Debug, Serialize)]
pub struct Table {
    pub page: u32,
    pub rows: usize,
    pub columns: usize,
    pub cells: Vec<Cell>,
}

#[derive(Default)]
pub(super) struct Geometry {
    state: Graphics,
    stack: Vec<Graphics>,
    line: Matrix,
    pen: f64,
    in_text: bool,
    path: Vec<Rule>,
    filled_path: Vec<Rule>,
    rectangle: Option<PaintedCell>,
    painted_cells: Vec<PaintedCell>,
    start: Option<Point>,
    current: Option<Point>,
    rules: Vec<Rule>,
    runs: Vec<Run>,
    limited: bool,
}

impl Geometry {
    pub(super) fn op(&mut self, op: &str, args: &[Obj]) {
        if self.limited {
            return;
        }
        let num = |i: usize| {
            args.get(i)
                .and_then(Obj::as_real)
                .filter(|v| v.is_finite())
                .unwrap_or_default()
        };
        let point = |m: Matrix, x, y| {
            let Point(x, y) = m.at(x, y);
            Point(x, -y)
        };
        match op {
            "q" if self.stack.len() == super::MAX_DEPTH => self.limited = true,
            "q" => self.stack.push(self.state),
            "Q" => {
                if let Some(state) = self.stack.pop() {
                    self.state = state;
                }
            }
            "cm" => {
                if let Some(m) = Matrix::read(args) {
                    self.state.ctm = self.state.ctm.concat(m);
                }
            }
            "BT" => {
                self.line = Matrix::default();
                self.pen = 0.;
                self.in_text = true;
            }
            "ET" => self.in_text = false,
            "Tm" => {
                if let Some(m) = Matrix::read(args) {
                    self.line = m;
                    self.pen = 0.;
                }
            }
            "Td" | "TD" => {
                if op == "TD" {
                    self.state.leading = -num(1);
                }
                self.line = self.line.translate(num(0), num(1));
                self.pen = 0.;
            }
            "\"" | "'" | "T*" => {
                if op == "\"" {
                    self.state.word_space = num(0);
                    self.state.char_space = num(1);
                }
                self.line = self.line.translate(0., -self.state.leading);
                self.pen = 0.;
            }
            "TL" => self.state.leading = num(0),
            "Tc" => self.state.char_space = num(0),
            "Tw" => self.state.word_space = num(0),
            "Tz" => self.state.horizontal_scale = num(0) / 100.,
            "Ts" => self.state.rise = num(0),
            "Tr" => self.state.render_mode = args.first().and_then(Obj::as_int).unwrap_or(0),
            "W" | "W*" => self.state.clipped = true,
            "m" => {
                self.rectangle = None;
                let p = point(self.state.ctm, num(0), num(1));
                self.start = Some(p);
                self.current = Some(p);
            }
            "l" => {
                self.rectangle = None;
                self.line_to(point(self.state.ctm, num(0), num(1)));
            }
            "re" => {
                let (x, y, w, h) = (num(0), num(1), num(2), num(3));
                let p = point(self.state.ctm, x, y);
                let opposite = point(self.state.ctm, x + w, y + h);
                self.rectangle = if self.current.is_none() {
                    PaintedCell::rectangle(self.state.ctm, p, opposite)
                } else {
                    None
                };
                self.start = Some(p);
                self.current = Some(p);
                self.filled_rule(p, opposite);
                for (a, b) in [(x + w, y), (x + w, y + h), (x, y + h), (x, y)] {
                    self.line_to(point(self.state.ctm, a, b));
                }
            }
            "h" => {
                if let Some(start) = self.start {
                    self.line_to(start);
                }
            }
            "c" | "v" | "y" => {
                self.rectangle = None;
                let offset = if op == "c" { 4 } else { 2 };
                self.current = Some(point(self.state.ctm, num(offset), num(offset + 1)));
            }
            "S" | "s" | "B" | "B*" | "b" | "b*" => {
                if matches!(op, "s" | "b" | "b*") {
                    if let Some(start) = self.start {
                        self.line_to(start);
                    }
                }
                if self.rules.len() + self.path.len() > MAX_RULES {
                    self.limited = true;
                } else {
                    self.rules.append(&mut self.path);
                }
                self.filled_path.clear();
                self.rectangle = None;
                self.start = None;
                self.current = None;
            }
            "f" | "F" | "f*" => {
                if self.rules.len() + self.filled_path.len() > MAX_RULES {
                    self.limited = true;
                } else {
                    self.rules.append(&mut self.filled_path);
                }
                let room_for_cell = self.painted_cells.len() <= MAX_RULES;
                if let Some(rectangle) = self
                    .rectangle
                    .take()
                    .filter(|_| room_for_cell && !self.state.clipped)
                {
                    self.painted_cells.push(rectangle);
                }
                self.path.clear();
                self.start = None;
                self.current = None;
            }
            "n" => {
                self.path.clear();
                self.filled_path.clear();
                self.rectangle = None;
                self.start = None;
                self.current = None;
            }
            _ => {}
        }
    }

    fn filled_rule(&mut self, Point(x, y): Point, Point(px, py): Point) {
        let [a, b, c, d, _, _] = self.state.ctm.0;
        if !((b == 0. && c == 0.) || (a == 0. && d == 0.))
            || ![x, y, px, py]
                .iter()
                .all(|v| v.is_finite() && v.abs() < 1e6)
        {
            return;
        }
        let (dx, dy) = ((px - x).abs(), (py - y).abs());
        let rule = if (0.1..=1.5).contains(&dx) && dy >= 3. {
            Rule {
                vertical: true,
                fixed: (x + px) / 2.,
                start: y.min(py),
                end: y.max(py),
            }
        } else if (0.1..=1.5).contains(&dy) && dx >= 3. {
            Rule {
                vertical: false,
                fixed: (y + py) / 2.,
                start: x.min(px),
                end: x.max(px),
            }
        } else {
            return;
        };
        if self.filled_path.len() == MAX_RULES {
            self.limited = true;
        } else {
            self.filled_path.push(rule);
        }
    }

    fn line_to(&mut self, p: Point) {
        if let Some(Point(x, y)) = self.current.replace(p) {
            let Point(px, py) = p;
            let (dx, dy) = ((px - x).abs(), (py - y).abs());
            if [x, y, px, py]
                .iter()
                .all(|v| v.is_finite() && v.abs() < 1e6)
            {
                let rule = if dx <= 0.15 && dy >= 3. {
                    Some(Rule {
                        vertical: true,
                        fixed: (x + px) / 2.,
                        start: y.min(py),
                        end: y.max(py),
                    })
                } else if dy <= 0.15 && dx >= 3. {
                    Some(Rule {
                        vertical: false,
                        fixed: (y + py) / 2.,
                        start: x.min(px),
                        end: x.max(px),
                    })
                } else {
                    None
                };
                if let Some(rule) = rule {
                    if self.path.len() == MAX_RULES {
                        self.limited = true;
                    } else {
                        self.path.push(rule);
                    }
                }
            }
        }
    }

    pub(super) fn adjust(&mut self, adjustment: f64) {
        self.pen += adjustment * self.state.horizontal_scale;
    }

    pub(super) fn text(
        &mut self,
        text: &str,
        advance: f64,
        size: f64,
        codes: usize,
        spaces: usize,
    ) {
        if self.limited || !self.in_text {
            return;
        }
        let m = self.state.ctm.concat(self.line);
        let Point(x, y) = m.at(self.pen, self.state.rise);
        self.pen += (advance
            + codes as f64 * self.state.char_space
            + spaces as f64 * self.state.word_space)
            * self.state.horizontal_scale;
        let Point(end_x, end_y) = m.at(self.pen, self.state.rise);
        if !text.is_empty()
            && !matches!(self.state.render_mode, 3 | 7)
            && m.0[0] > 0.
            && m.0[1].abs() < 0.001
            && m.0[2].abs() < 0.001
            && [x, y, end_x, end_y]
                .iter()
                .all(|v| v.is_finite() && v.abs() < 1e6)
        {
            if self.runs.len() == MAX_RUNS {
                self.limited = true;
                return;
            }
            self.runs.push(Run {
                x,
                y: -y,
                end_x,
                size: (size * m.0[0]).abs(),
                text: text.into(),
                clipped: self.state.clipped,
            });
        }
    }

    pub(super) fn finish(self, page: u32, work_left: &mut usize) -> (Vec<Table>, bool) {
        if self.limited {
            return (Vec::new(), true);
        }
        let rules = merge_rules(self.rules);
        let cost = rules.len() * rules.len().saturating_sub(1) / 2;
        if !charge(work_left, cost) {
            return (Vec::new(), true);
        }
        let mut sets = Sets::new(rules.len());
        for (i, a) in rules.iter().enumerate() {
            for (j, b) in rules.iter().enumerate().skip(i + 1) {
                if a.vertical == b.vertical {
                    continue;
                }
                let (h, v) = if a.vertical { (b, a) } else { (a, b) };
                if h.start - EPS <= v.fixed
                    && v.fixed <= h.end + EPS
                    && v.start - EPS <= h.fixed
                    && h.fixed <= v.end + EPS
                {
                    sets.union(i, j);
                }
            }
        }
        let mut groups = vec![Vec::new(); rules.len()];
        for (i, rule) in rules.into_iter().enumerate() {
            groups[sets.root(i)].push(rule);
        }
        let mut tables = Vec::new();
        let mut checks = 0usize;
        for rules in groups.into_iter().filter(|group| !group.is_empty()) {
            match grid(page, &rules, &self.runs, &mut checks, work_left) {
                Ok(Some(item)) => tables.push(item),
                Ok(None) => {}
                Err(()) => return (Vec::new(), true),
            }
        }
        if tables.is_empty() {
            if self.painted_cells.len() > MAX_RULES {
                return (Vec::new(), true);
            }
            if self.painted_cells.len() >= 2 {
                let runs: Vec<_> = self.runs.into_iter().filter(|run| !run.clipped).collect();
                match painted_rows(page, self.painted_cells, &runs, &mut checks, work_left) {
                    Ok(items) => tables = items,
                    Err(()) => return (Vec::new(), true),
                }
            }
        }
        tables.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
        (
            tables.into_iter().map(|(_, _, table)| table).collect(),
            false,
        )
    }
}

// Some producers paint each cell's background separately without stroking a
// border. Recover isolated rows only when the rectangles themselves meet.
fn painted_rows(
    page: u32,
    mut cells: Vec<PaintedCell>,
    runs: &[Run],
    checks: &mut usize,
    work_left: &mut usize,
) -> Result<Vec<LocatedTable>, ()> {
    if !charge(work_left, cells.len()) {
        return Err(());
    }
    cells.sort_by(|a, b| a.top.total_cmp(&b.top));
    let mut tables = Vec::new();
    let mut pending = cells.as_mut_slice();
    while let Some(first) = pending.first().copied() {
        let n = pending.partition_point(|cell| cell.top - first.top <= FILL_EPS);
        let (row, next) = pending.split_at_mut(n);
        pending = next;
        if row.len() < 2
            || row
                .iter()
                .any(|cell| (cell.bottom - first.bottom).abs() > FILL_EPS)
        {
            continue;
        }
        row.sort_by(|a, b| a.left.total_cmp(&b.left));
        if row
            .windows(2)
            .any(|pair| pair[0].right - pair[1].left > FILL_EPS)
        {
            continue;
        }
        let groups = row.chunk_by(|a, b| (a.right - b.left).abs() <= FILL_EPS);
        for band in groups.filter(|band| band.len() >= 2) {
            let left = band[0].left;
            let right = band[band.len() - 1].right;
            let mut rules = Vec::with_capacity(band.len() + 3);
            rules.extend([first.top, first.bottom].map(|fixed| Rule {
                vertical: false,
                fixed,
                start: left,
                end: right,
            }));
            rules.extend(
                band.iter()
                    .map(|cell| cell.left)
                    .chain([right])
                    .map(|fixed| Rule {
                        vertical: true,
                        fixed,
                        start: first.top,
                        end: first.bottom,
                    }),
            );
            if let Some(table) = grid(page, &rules, runs, checks, work_left)? {
                tables.push(table);
            }
        }
    }
    Ok(tables)
}

fn charge(work_left: &mut usize, amount: usize) -> bool {
    if let Some(remaining) = work_left.checked_sub(amount) {
        *work_left = remaining;
        true
    } else {
        false
    }
}

fn merge_rules(mut rules: Vec<Rule>) -> Vec<Rule> {
    rules.sort_by(|a, b| {
        a.vertical
            .cmp(&b.vertical)
            .then_with(|| a.fixed.total_cmp(&b.fixed))
    });
    let mut out: Vec<Rule> = Vec::new();
    let mut i = 0;
    while i < rules.len() {
        let anchor = rules[i];
        let count = rules[i..]
            .iter()
            .take_while(|r| r.vertical == anchor.vertical && r.fixed - anchor.fixed <= EPS)
            .count();
        let group = &mut rules[i..i + count];
        let fixed = group.iter().map(|r| r.fixed).sum::<f64>() / count as f64;
        group.sort_by(|a, b| a.start.total_cmp(&b.start));
        let mut active = Rule { fixed, ..group[0] };
        for rule in &group[1..] {
            if rule.start <= active.end + EPS {
                active.end = active.end.max(rule.end);
            } else {
                out.push(active);
                active = Rule { fixed, ..*rule };
            }
        }
        out.push(active);
        i += count;
    }
    out
}

struct Sets(Vec<usize>);

impl Sets {
    fn new(n: usize) -> Self {
        Self((0..n).collect())
    }
    fn root(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i];
        }
        i
    }
    fn union(&mut self, a: usize, b: usize) {
        let (a, b) = (self.root(a), self.root(b));
        self.0[b] = a;
    }
}

type LocatedTable = (f64, f64, Table);

fn grid(
    page: u32,
    rules: &[Rule],
    runs: &[Run],
    checks: &mut usize,
    work_left: &mut usize,
) -> Result<Option<LocatedTable>, ()> {
    let axes = |vertical| {
        let mut coords: Vec<_> = rules
            .iter()
            .filter(|r| r.vertical == vertical)
            .map(|r| r.fixed)
            .collect();
        coords.sort_by(f64::total_cmp);
        coords.dedup();
        coords
    };
    let (xs, ys) = (axes(true), axes(false));
    if xs.len() < 3 || ys.len() < 2 {
        return Ok(None);
    }
    let (cols, rows) = (xs.len() - 1, ys.len() - 1);
    let count = cols * rows;
    if count > MAX_GRID_CELLS || !charge(work_left, 4 * count) {
        return Err(());
    }
    let mut intervals: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for rule in rules {
        intervals
            .entry((rule.vertical, rule.fixed.to_bits()))
            .or_default()
            .push(rule);
    }
    let covered = |vertical, fixed: f64, start, end| {
        intervals
            .get(&(vertical, fixed.to_bits()))
            .is_some_and(|ranges| {
                let i = ranges.partition_point(|rule| rule.start <= start + EPS);
                i > 0 && ranges[i - 1].end + EPS >= end
            })
    };
    if ![xs[0], xs[cols]]
        .into_iter()
        .all(|x| covered(true, x, ys[0], ys[rows]))
        || ![ys[0], ys[rows]]
            .into_iter()
            .all(|y| covered(false, y, xs[0], xs[cols]))
    {
        return Ok(None);
    }
    let mut sets = Sets::new(count);
    for r in 0..rows {
        for c in 0..cols {
            let i = r * cols + c;
            if c + 1 < cols && !covered(true, xs[c + 1], ys[r], ys[r + 1]) {
                sets.union(i, i + 1);
            }
            if r + 1 < rows && !covered(false, ys[r + 1], xs[c], xs[c + 1]) {
                sets.union(i, i + cols);
            }
        }
    }
    let mut bounds = vec![None; count];
    for i in 0..count {
        let (r, c) = (i / cols, i % cols);
        let item = bounds[sets.root(i)].get_or_insert((r, c, r, c, 0));
        *item = (
            item.0.min(r),
            item.1.min(c),
            item.2.max(r),
            item.3.max(c),
            item.4 + 1,
        );
    }
    if bounds
        .iter()
        .flatten()
        .any(|&(r, c, last_r, last_c, n)| (last_r - r + 1) * (last_c - c + 1) != n)
    {
        return Ok(None);
    }
    *checks += runs.len();
    if *checks > MAX_PAGE_CELL_CHECKS || !charge(work_left, runs.len()) {
        return Err(());
    }
    let mut content = vec![Vec::new(); count];
    for run in runs {
        // The PDF baseline is below the centre of upright glyphs.
        let y = run.y - run.size * 0.25;
        let x = run.x + 0.15;
        if x < xs[0] || x >= xs[cols] || y < ys[0] || y >= ys[rows] {
            continue;
        }
        let c = xs.partition_point(|v| *v <= x) - 1;
        let r = ys.partition_point(|v| *v <= y) - 1;
        content[sets.root(r * cols + c)].push(run);
    }
    let mut cells = Vec::new();
    for (i, bound) in bounds.into_iter().enumerate() {
        let Some((r, c, last_r, last_c, _)) = bound else {
            continue;
        };
        cells.push(Cell {
            row: r + 1,
            column: c + 1,
            row_span: last_r - r + 1,
            column_span: last_c - c + 1,
            text: cell_text(&mut content[i]),
        });
    }
    if cells.iter().filter(|cell| !cell.text.is_empty()).count() < 2 {
        return Ok(None);
    }
    cells.sort_by_key(|cell| (cell.row, cell.column));
    Ok(Some((
        ys[0],
        xs[0],
        Table {
            page,
            rows,
            columns: cols,
            cells,
        },
    )))
}

fn cell_text(runs: &mut [&Run]) -> String {
    runs.sort_by(|a, b| a.y.total_cmp(&b.y).then_with(|| a.x.total_cmp(&b.x)));
    let mut text = String::new();
    let mut i = 0;
    while i < runs.len() {
        let y = runs[i].y;
        let count = runs[i..]
            .iter()
            .take_while(|r| r.y - y <= BASELINE_EPS)
            .count();
        let line = &mut runs[i..i + count];
        line.sort_by(|a, b| a.x.total_cmp(&b.x));
        let mut previous_end = f64::INFINITY;
        for run in line {
            let cjk_gap = text.chars().next_back().is_some_and(is_cjk_ish)
                && run.text.chars().next().is_some_and(is_cjk_ish);
            if run.x - previous_end > run.size.max(1.) * 0.18
                && !cjk_gap
                && !text.ends_with(char::is_whitespace)
                && !run.text.starts_with(char::is_whitespace)
            {
                text.push(' ');
            }
            text.push_str(&run.text);
            previous_end = run.end_x;
        }
        while text.ends_with([' ', '\t', '\r']) {
            text.pop();
        }
        text.push('\n');
        i += count;
    }
    text.trim().into()
}
