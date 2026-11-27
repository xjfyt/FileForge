use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    collections::HashMap,
    io::{Cursor, Read, Write},
};

use base64::{engine::general_purpose::STANDARD, Engine};
use office_oxide::{
    ir::{
        CellVerticalAlign, Element, Image, ImageFormat, InlineContent, List, ListItem, ListStyle,
        Metadata, Section, Table, TableAlignment, TableCell, TableRow, TextSpan,
    },
    DocumentFormat, DocumentIR,
};
use pdf_oxide::html_css::{
    css::{
        apply_inline_declarations, cascade, parse_declaration_list, parse_stylesheet,
        resolve_stylesheet, ComputedStyles, MediaContext, Rule, Stylesheet,
    },
    html::{Dom, NodeId, NodeKind},
};

use super::INPUT_LIMIT;
mod math;
mod mermaid;
mod style;
use style::{
    attr, background, border, cell_padding, expand_font_shorthand, keyword, length, page_setup,
    BlockStyle, TextStyle,
};

const MAX_NODES: usize = 24_000;
const MAX_DEPTH: usize = 64;
const MAX_SELECTOR_WORK: usize = 4_000_000;
const MAX_RULES: usize = 4_000;
const MAX_PICTURE_PIXELS: u32 = 32_000_000;
const MAX_DIAGRAM_PIXELS: u64 = 5_000_000;
const MAX_DIAGRAMS: usize = 24;

pub(super) fn convert(html: &str, dom: &Dom) -> Option<Vec<u8>> {
    if dom.nodes.len() > MAX_NODES
        || dom
            .find_element(|_, a| attr(a, "xmlns:o").is_some())
            .is_some()
    {
        return None;
    }
    // CSS selectors traverse ancestors as well as the node being styled.
    let mut depths = Vec::with_capacity(dom.nodes.len());
    for node in &dom.nodes {
        let depth = node.parent.map_or(0, |p| depths[p as usize] + 1);
        if depth > MAX_DEPTH {
            return None;
        }
        depths.push(depth);
    }
    let style_sources = dom
        .nodes
        .iter()
        .filter_map(|n| match &n.kind {
            NodeKind::RawText { host_tag, body } if host_tag == "style" => Some(body.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    let parsed = parse_stylesheet(&style_sources).ok()?;
    let default = style::default_page();
    let media = MediaContext {
        width_px: style::content_width(&default),
        height_px: 930.0,
        print: true,
    };
    let resolved = resolve_stylesheet(&parsed, media);
    if resolved.rules.len() > MAX_RULES
        || dom.nodes.len().saturating_mul(resolved.rules.len()) > MAX_SELECTOR_WORK
    {
        return None;
    }
    let page = page_setup(&resolved.page_rules, default);
    let mut sheet = Stylesheet {
        rules: resolved.rules.into_iter().map(Rule::Qualified).collect(),
    };
    for rule in &mut sheet.rules {
        if let Rule::Qualified(rule) = rule {
            expand_font_shorthand(&mut rule.declarations);
        }
    }
    let converter = Converter {
        dom,
        css: &sheet,
        page_width: style::content_width(&page),
        svg: svg_sources(dom, html),
        diagram_pixels: Cell::new(MAX_DIAGRAM_PIXELS),
        diagram_slots: Cell::new(MAX_DIAGRAMS),
        equations: RefCell::new(math::Equations::default()),
    };
    let elements = converter.children(
        Dom::ROOT,
        &ComputedStyles::default(),
        &TextStyle::default(),
        &BlockStyle::default(),
    )?;
    if elements.is_empty() {
        return None;
    }
    let doc = DocumentIR {
        metadata: Metadata {
            format: DocumentFormat::Docx,
            ..Default::default()
        },
        sections: vec![Section {
            elements,
            page_setup: Some(page),
            ..Default::default()
        }],
    };
    let mut output = Cursor::new(Vec::new());
    office_oxide::create::create_from_ir_to_writer(&doc, DocumentFormat::Docx, &mut output).ok()?;
    finish_docx(output, converter.equations.into_inner())
}

fn finish_docx(output: Cursor<Vec<u8>>, equations: math::Equations) -> Option<Vec<u8>> {
    let mut package = zip::ZipArchive::new(output).ok()?;
    if equations.is_empty() && package.index_for_name("word/numbering.xml").is_none() {
        return Some(package.into_inner().into_inner());
    }
    let mut normalized = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..package.len() {
        let mut entry = package.by_index(index).ok()?;
        let part = entry.name().ok()?.into_owned();
        let updated = match part.as_str() {
            "word/numbering.xml" => {
                let mut xml = String::new();
                entry.read_to_string(&mut xml).ok()?;
                normalize_list_levels(&xml)?
            }
            "word/document.xml" if !equations.is_empty() => {
                let mut xml = String::new();
                entry.read_to_string(&mut xml).ok()?;
                equations.inject(&xml)?
            }
            _ => {
                normalized.raw_copy_file(entry).ok()?;
                continue;
            }
        };
        normalized
            .start_file(
                part,
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated),
            )
            .ok()?;
        normalized.write_all(updated.as_bytes()).ok()?;
    }
    Some(normalized.finish().ok()?.into_inner())
}

fn normalize_list_levels(source: &str) -> Option<String> {
    let mut numbering = String::with_capacity(source.len());
    for fragment in source.split_inclusive("</w:lvl>") {
        let Some((prefix, level)) = fragment.rsplit_once("<w:lvl w:ilvl=\"") else {
            numbering.push_str(fragment);
            continue;
        };
        let (level, contents) = level.split_once("\">")?;
        let indent = 540 * (u32::from(level.parse::<u8>().ok()?) + 1);
        let contents = contents.strip_suffix("</w:lvl>")?;
        numbering.push_str(prefix);
        numbering.push_str(&format!(r#"<w:lvl w:ilvl="{level}">"#));
        // Office Oxide's generated abstract levels omit the start and
        // indentation. Word's omitted start defaults to zero. Per-instance
        // startOverride values for HTML start/value continue to take priority.
        if !contents.contains("<w:start ") {
            numbering.push_str(r#"<w:start w:val="1"/>"#);
        }
        numbering.push_str(contents);
        if !contents.contains("<w:pPr") {
            numbering.push_str(&format!(
                r#"<w:pPr><w:tabs><w:tab w:val="num" w:pos="{indent}"/></w:tabs><w:ind w:left="{indent}" w:hanging="240"/></w:pPr>"#
            ));
        }
        numbering.push_str("</w:lvl>");
    }
    Some(numbering)
}

struct Converter<'h, 's> {
    dom: &'h Dom,
    css: &'s Stylesheet<'s>,
    page_width: f32,
    svg: HashMap<NodeId, &'h str>,
    diagram_pixels: Cell<u64>,
    diagram_slots: Cell<usize>,
    equations: RefCell<math::Equations>,
}

fn svg_sources<'a>(dom: &Dom, html: &'a str) -> HashMap<NodeId, &'a str> {
    let ranges = super::svg::ranges(&html.to_ascii_lowercase());
    let outer: Vec<_> = dom
        .nodes
        .iter()
        .enumerate()
        .filter_map(|(index, node)| {
            if !matches!(&node.kind, NodeKind::Element {tag, ..} if tag == "svg") {
                return None;
            }
            let mut parent = node.parent;
            while let Some(id) = parent {
                let node = dom.node(id);
                if matches!(&node.kind, NodeKind::Element {tag, ..} if tag == "svg") {
                    return None;
                }
                parent = node.parent;
            }
            Some(index as NodeId)
        })
        .collect();
    if outer.len() != ranges.len() {
        return HashMap::new();
    }
    outer
        .into_iter()
        .zip(ranges)
        .filter_map(|(id, range)| Some((id, html.get(range)?)))
        .collect()
}

fn mermaid_source<'a>(
    dom: &Dom,
    id: NodeId,
    tag: &str,
    attrs: &'a [(String, String)],
) -> Option<Cow<'a, str>> {
    if attr(attrs, "data-type") == Some("mermaid") {
        let source = attr(attrs, "content").or_else(|| attr(attrs, "data-content"))?;
        // A rendered diagram from the editor has priority over its source.
        if branch_has_svg(dom, id) {
            return None;
        }
        return (!source.trim().is_empty()).then_some(Cow::Borrowed(source));
    }
    if tag != "pre" {
        return None;
    }
    let code = dom.node(id).children.iter().copied().find(|&child| {
        matches!(&dom.node(child).kind, NodeKind::Element {tag, attrs}
            if tag == "code"
                && attr(attrs, "class").is_some_and(|class| class.split_ascii_whitespace().any(|c| c == "language-mermaid")))
    })?;
    let mut source = String::new();
    fn text(dom: &Dom, id: NodeId, output: &mut String) {
        if let NodeKind::Text(text) = &dom.node(id).kind {
            output.push_str(text);
        }
        for &child in &dom.node(id).children {
            text(dom, child, output);
        }
    }
    text(dom, code, &mut source);
    (!source.trim().is_empty()).then_some(Cow::Owned(source))
}

fn branch_has_svg(dom: &Dom, id: NodeId) -> bool {
    matches!(&dom.node(id).kind, NodeKind::Element {tag, ..} if tag == "svg")
        || dom
            .node(id)
            .children
            .iter()
            .any(|&child| branch_has_svg(dom, child))
}

struct Flow<'a> {
    elements: Vec<Element>,
    runs: Vec<InlineContent>,
    space: bool,
    block: &'a BlockStyle,
}

impl Flow<'_> {
    fn text(&mut self, value: &str, style: &TextStyle) {
        if style.pre {
            for (i, line) in value.split('\n').enumerate() {
                if i > 0 {
                    self.runs.push(InlineContent::LineBreak);
                }
                if !line.is_empty() {
                    style.push_text(&mut self.runs, line.to_owned());
                }
            }
            return;
        }
        let mut text = String::new();
        for ch in value.chars() {
            if matches!(ch, ' ' | '\t' | '\n' | '\r' | '\u{c}') {
                self.space =
                    !text.is_empty() || matches!(self.runs.last(), Some(InlineContent::Text(_)));
            } else {
                if std::mem::take(&mut self.space) {
                    text.push(' ');
                }
                text.push(ch);
            }
        }
        if !text.is_empty() {
            style.push_text(&mut self.runs, text);
        }
    }

    fn flush(&mut self) {
        self.space = false;
        if self.runs.is_empty() {
            return;
        }
        self.elements
            .push(self.block.paragraph(std::mem::take(&mut self.runs)));
    }
}

impl<'h: 's, 's> Converter<'h, 's> {
    fn styles(&self, id: NodeId, parent: &ComputedStyles<'s>) -> Option<ComputedStyles<'s>> {
        let node = self.dom.element(id)?;
        let mut styles = cascade(self.css, node, Some(parent));
        let inline = match &self.dom.node(id).kind {
            NodeKind::Element { attrs, .. } => attr(attrs, "style"),
            _ => None,
        };
        if let Some(source) = inline {
            let mut declarations = parse_declaration_list(source).ok()?;
            expand_font_shorthand(&mut declarations);
            apply_inline_declarations(&mut styles, &declarations);
        }
        Some(styles)
    }

    fn children(
        &self,
        id: NodeId,
        css: &ComputedStyles<'s>,
        text: &TextStyle,
        block: &BlockStyle,
    ) -> Option<Vec<Element>> {
        let mut flow = Flow {
            elements: Vec::new(),
            runs: Vec::new(),
            space: false,
            block,
        };
        for &kid in &self.dom.node(id).children {
            self.emit(kid, css, text, &mut flow)?;
        }
        flow.flush();
        if !flow.elements.is_empty() {
            if block.page_before {
                mark_page_break(&mut flow.elements);
            }
            if block.page_after {
                flow.elements.push(Element::PageBreak);
            }
        }
        Some(flow.elements)
    }

    fn emit(
        &self,
        id: NodeId,
        parent: &ComputedStyles<'s>,
        parent_text: &TextStyle,
        flow: &mut Flow<'_>,
    ) -> Option<()> {
        let tag = match &self.dom.node(id).kind {
            NodeKind::Text(text) => {
                flow.text(text, parent_text);
                return Some(());
            }
            NodeKind::Element { tag, attrs } => (tag.as_str(), attrs.as_slice()),
            _ => return Some(()),
        };
        let (tag, attrs) = tag;
        if matches!(
            tag,
            "head" | "title" | "style" | "script" | "template" | "noscript" | "meta" | "link"
        ) {
            return Some(());
        }
        let styles = self.styles(id, parent)?;
        if hidden(&styles, attrs) {
            return Some(());
        }
        let mut text = TextStyle::from_css(parent_text, &styles, tag);
        text.apply_presentational_attributes(&styles, tag, attrs);
        if tag == "a" {
            text.hyperlink = attr(attrs, "href")
                .filter(|url| permitted_link(url))
                .map(str::to_owned);
        }
        let classes = attr(attrs, "class").unwrap_or_default();
        let is_katex = classes
            .split_ascii_whitespace()
            .any(|class| class == "katex");
        let tex = (attr(attrs, "data-type") == Some("formula"))
            .then(|| attr(attrs, "tex").or_else(|| attr(attrs, "data-tex")))
            .flatten();
        if let Some(math_node) = (tag == "math").then_some(id).or_else(|| {
            (is_katex || tex.is_some())
                .then(|| math::find_math(self.dom, id))
                .flatten()
        }) {
            let equation = math::from_mathml(self.dom, math_node);
            self.emit_equation(equation, &text, flow);
            return Some(());
        }
        if let Some(tex) = tex.filter(|tex| !tex.trim().is_empty()) {
            self.emit_equation(math::from_tex(tex), &text, flow);
            return Some(());
        }
        if let Some(source) = mermaid_source(self.dom, id, tag, attrs) {
            flow.flush();
            let diagram = if self.begin_diagram() {
                mermaid::render(&source)
            } else {
                None
            };
            if let Some(image) =
                diagram.and_then(|svg| self.raster_diagram(&svg, self.page_width, Some(&source)))
            {
                flow.elements.push(Element::Image(image));
            } else {
                let code = TextStyle::from_css(&text, &styles, "pre");
                flow.text(&source, &code);
                flow.flush();
            }
            return Some(());
        }
        if attr(attrs, "data-list-level").is_some()
            && attr(attrs, "class").is_some_and(|class| {
                class
                    .split_ascii_whitespace()
                    .any(|name| name == "prosemirror-flat-list")
            })
        {
            if let Some(list) = self.flat_list(id, &styles, &text, attrs) {
                flow.flush();
                flow.elements.push(Element::List(list));
                return Some(());
            }
        }
        match tag {
            "br" => {
                flow.runs.push(InlineContent::LineBreak);
                flow.space = false;
            }
            "hr" => {
                flow.flush();
                flow.elements.push(Element::ThematicBreak);
            }
            "img" => {
                if let Some(image) = self.image(attrs, &styles, &text) {
                    flow.flush();
                    flow.elements.push(Element::Image(image));
                } else if attr(attrs, "src")
                    .is_some_and(|src| src.starts_with("data:image/svg+xml"))
                {
                    if let Some(alt) = attr(attrs, "alt").filter(|alt| !alt.is_empty()) {
                        flow.text(alt, &text);
                    }
                } else if attr(attrs, "src").is_some_and(|src| src.starts_with("data:")) {
                    // The print route can handle some raster formats outside the writer profile.
                    return None;
                } else if let Some(alt) = attr(attrs, "alt") {
                    flow.text(alt, &text);
                }
            }
            "svg" => {
                let diagram = self.svg.get(&id).filter(|_| self.begin_diagram());
                if let Some(image) = diagram.and_then(|source| {
                    self.raster_diagram(source, self.page_width, attr(attrs, "aria-label"))
                }) {
                    flow.flush();
                    flow.elements.push(Element::Image(image));
                    // The SVG rasterizer doesn't support HTML labels in
                    // foreignObject. Preserve those labels as editable text.
                    self.svg_foreign_text(id, &text, flow);
                } else {
                    self.svg_text(id, &text, flow);
                }
            }
            "input"
                if attr(attrs, "type")
                    .is_some_and(|kind| kind.eq_ignore_ascii_case("checkbox")) =>
            {
                flow.text(
                    if attr(attrs, "checked").is_some() {
                        "☑"
                    } else {
                        "☐"
                    },
                    &text,
                );
            }
            "ol" | "ul" => {
                flow.flush();
                for list in self.lists(id, &styles, &text, tag == "ol", attrs)? {
                    flow.elements.push(Element::List(list));
                }
            }
            "table" => {
                flow.flush();
                let width = declared_width(&styles, attrs, text.size, self.page_width);
                let table_width = width.unwrap_or(self.page_width);
                let mut table = Table {
                    border: border(&styles, text.size, true),
                    width_twips: width.map(style::twips),
                    alignment: match attr(attrs, "align") {
                        Some("center") => Some(TableAlignment::Center),
                        Some("right") => Some(TableAlignment::Right),
                        _ if keyword(&styles, "margin-left") == Some("auto")
                            && keyword(&styles, "margin-right") == Some("auto") =>
                        {
                            Some(TableAlignment::Center)
                        }
                        _ => None,
                    },
                    indent_left_twips: length(&styles, "margin-left", text.size, self.page_width)
                        .map(|v| (v * 15.0).round() as i32),
                    ..Default::default()
                };
                self.rows(id, &styles, &text, false, table_width, &mut table)?;
                if !table.rows.is_empty() {
                    let widths =
                        self.table_column_widths(id, &styles, &text, table_width, &mut table)?;
                    if !widths.is_empty() {
                        table.column_widths_twips = widths;
                    }
                    flow.elements.push(Element::Table(table));
                }
            }
            _ if is_block(tag, &styles) => {
                flow.flush();
                let mut block = BlockStyle::from_css(&styles, &text, tag, self.page_width);
                block.apply_alignment(&styles, attrs);
                // Word has paragraph and cell shading, so paint nested block
                // content with its closest HTML surface where none is declared.
                block.fill = block.fill.or(flow.block.fill);
                flow.elements
                    .extend(self.children(id, &styles, &text, &block)?);
            }
            _ => {
                if let Some(fill) = text.fill {
                    text.highlight = Some(fill);
                }
                let margin_space = |key| {
                    length(&styles, key, text.size, self.page_width)
                        .is_some_and(|value| value >= 4.0)
                };
                // An inline speaker badge or adjacent timestamp may have
                // no textual separator. Retain the visual boundary without
                // turning these fragments into separate paragraphs.
                if margin_space("margin-left") && !flow.runs.is_empty() {
                    flow.space = true;
                }
                for &kid in &self.dom.node(id).children {
                    self.emit(kid, &styles, &text, flow)?;
                }
                if margin_space("margin-right") && !flow.runs.is_empty() {
                    flow.space = true;
                }
            }
        }
        Some(())
    }

    fn emit_equation(&self, equation: math::Equation, text: &TextStyle, flow: &mut Flow<'_>) {
        if equation.block {
            flow.flush();
        }
        if let Some(mark) = self.equations.borrow_mut().register(&equation) {
            if std::mem::take(&mut flow.space) && !flow.runs.is_empty() {
                text.push_text(&mut flow.runs, " ".into());
            }
            flow.runs.push(InlineContent::Text(TextSpan {
                text: mark,
                ..Default::default()
            }));
        } else {
            flow.text(&equation.fallback, text);
        }
        if equation.block {
            flow.flush();
        }
    }

    fn begin_diagram(&self) -> bool {
        let slots = self.diagram_slots.get();
        if slots == 0 || self.diagram_pixels.get() == 0 {
            return false;
        }
        self.diagram_slots.set(slots - 1);
        true
    }

    fn raster_diagram(&self, source: &str, max_width: f32, alt: Option<&str>) -> Option<Image> {
        let svg = super::svg::render(source, max_width, self.diagram_pixels.get())?;
        let remaining = self
            .diagram_pixels
            .get()
            .checked_sub(u64::from(svg.width) * u64::from(svg.height))?;
        self.diagram_pixels.set(remaining);
        Some(Image {
            alt_text: alt.map(str::to_owned),
            data: Some(svg.png),
            format: Some(ImageFormat::Png),
            pixel_width: Some(svg.width),
            pixel_height: Some(svg.height),
            display_width_emu: Some((svg.css_width * 9525.0).max(9525.0) as u64),
            display_height_emu: Some((svg.css_height * 9525.0).max(9525.0) as u64),
            ..Default::default()
        })
    }

    fn svg_foreign_text(&self, id: NodeId, style: &TextStyle, flow: &mut Flow<'_>) {
        if matches!(&self.dom.node(id).kind, NodeKind::Element {tag, ..} if tag == "foreignobject")
        {
            self.svg_text(id, style, flow);
        } else {
            for &child in &self.dom.node(id).children {
                self.svg_foreign_text(child, style, flow);
            }
        }
    }

    fn svg_text(&self, id: NodeId, style: &TextStyle, flow: &mut Flow<'_>) {
        for &child in &self.dom.node(id).children {
            match &self.dom.node(child).kind {
                NodeKind::Text(text) => {
                    flow.text(text, style);
                    flow.space = true;
                }
                NodeKind::Element { tag, .. }
                    if !matches!(tag.as_str(), "style" | "script" | "defs") =>
                {
                    self.svg_text(child, style, flow);
                }
                _ => {}
            }
        }
    }

    fn flat_list(
        &self,
        id: NodeId,
        css: &ComputedStyles<'s>,
        text: &TextStyle,
        attrs: &[(String, String)],
    ) -> Option<List> {
        let level = attr(attrs, "data-list-level")?
            .parse::<u8>()
            .ok()?
            .saturating_sub(1)
            .min(8);
        let ordered = attr(attrs, "data-list-kind")? == "ordered";
        let member = |name| {
            self.dom.node(id).children.iter().find_map(|&child| {
                let NodeKind::Element { attrs, .. } = &self.dom.node(child).kind else {
                    return None;
                };
                attr(attrs, "class")?
                    .split_ascii_whitespace()
                    .any(|part| part == name)
                    .then_some(child)
            })
        };
        let marker = member("list-marker").and_then(|node| {
            self.dom.node(node).children.iter().find_map(|&child| {
                let NodeKind::Text(text) = &self.dom.node(child).kind else {
                    return None;
                };
                Some(text.trim())
            })
        })?;
        let block = BlockStyle::from_css(css, text, "li", self.page_width);
        let mut content = self.children(member("list-content")?, css, text, &block)?;
        block.apply_list_spacing(&mut content);
        let (start_number, marker_pattern, style) = if ordered {
            let (suffix_start, _) = marker.char_indices().find(|(_, ch)| !ch.is_ascii_digit())?;
            let number = marker[..suffix_start]
                .parse::<u32>()
                .ok()
                .filter(|n| *n > 0)?;
            let suffix = &marker[suffix_start..];
            if !matches!(suffix, "." | ")" | "、") {
                return None;
            }
            (
                Some(number),
                Some(format!("%{}{suffix}", level + 1)),
                Some(ListStyle::Decimal),
            )
        } else {
            let style = match marker {
                "•" | "●" => ListStyle::Bullet,
                "○" | "◦" => ListStyle::Circle,
                "◼" | "▪" | "■" => ListStyle::Square,
                "–" | "-" => ListStyle::Dash,
                _ => return None,
            };
            (None, None, Some(style))
        };
        if !matches!(content.first(), Some(Element::Paragraph(_))) {
            return None;
        }
        Some(List {
            ordered,
            start_number,
            marker_pattern,
            style,
            level,
            items: vec![ListItem {
                content,
                nested: None,
            }],
            ..Default::default()
        })
    }

    fn lists(
        &self,
        id: NodeId,
        css: &ComputedStyles<'s>,
        text: &TextStyle,
        ordered: bool,
        attrs: &[(String, String)],
    ) -> Option<Vec<List>> {
        let mut groups = Vec::new();
        let mut list = List {
            ordered,
            start_number: list_start(attrs, "start"),
            style: list_style(css, attrs),
            ..Default::default()
        };
        let reversed = ordered && attr(attrs, "reversed").is_some();
        let count = self.dom.node(id).children.iter().filter(|&&child| {
            matches!(&self.dom.node(child).kind,NodeKind::Element {tag,..} if tag=="li")
        }).count() as u32;
        let mut next = list
            .start_number
            .unwrap_or(if reversed { count.max(1) } else { 1 });
        for &kid in &self.dom.node(id).children {
            let NodeKind::Element { tag, attrs } = &self.dom.node(kid).kind else {
                continue;
            };
            if tag != "li" {
                continue;
            }
            let css = self.styles(kid, css)?;
            if hidden(&css, attrs) {
                continue;
            }
            let text = TextStyle::from_css(text, &css, tag);
            let block = BlockStyle::from_css(&css, &text, tag, self.page_width);
            let mut content = self.children(kid, &css, &text, &block)?;
            let nested = match content.last_mut() {
                Some(Element::List(nested)) => {
                    let nested = std::mem::take(nested);
                    content.pop();
                    Some(nested)
                }
                _ => None,
            };
            block.apply_list_spacing(&mut content);
            if let Some(value) = list_start(attrs, "value").filter(|_| ordered) {
                next = value;
                if !list.items.is_empty() {
                    let previous = std::mem::take(&mut list.items);
                    groups.push(List {
                        items: previous,
                        ..list.clone()
                    });
                }
                list.start_number = Some(next);
            }
            list.items.push(ListItem { content, nested });
            if reversed {
                let items = std::mem::take(&mut list.items);
                groups.push(List {
                    start_number: Some(next),
                    items,
                    ..list.clone()
                });
            }
            next = if reversed {
                next.saturating_sub(1).max(1)
            } else {
                next.saturating_add(1)
            };
        }
        if !list.items.is_empty() {
            groups.push(list);
        }
        Some(groups)
    }

    fn table_column_widths(
        &self,
        id: NodeId,
        css: &ComputedStyles<'s>,
        text: &TextStyle,
        width: f32,
        table: &mut Table,
    ) -> Option<Vec<u32>> {
        let row_count = table.rows.len();
        let writer_columns = table
            .rows
            .iter()
            .map(|row| row.cells.iter().map(|cell| cell.col_span as usize).sum())
            .max()?;
        let mut active = Vec::<usize>::new();
        let mut columns = Vec::<u32>::new();
        for (row_index, row) in table.rows.iter_mut().enumerate() {
            let mut cursor = 0;
            for cell in &row.cells {
                let span = cell.col_span as usize;
                while let Some((offset, _)) = active[cursor.min(active.len())..]
                    .iter()
                    .take(span)
                    .enumerate()
                    .find(|(_, end)| **end > row_index)
                {
                    cursor += offset + 1;
                }
                let end = cursor + span;
                if end > 64 {
                    return None;
                }
                if end > active.len() {
                    active.resize(end, 0);
                    columns.resize(end, 0);
                }
                active[cursor..end].fill((row_index + cell.row_span as usize).min(row_count));
                if let Some(cell_width) = cell.width_twips {
                    let share = (cell_width / cell.col_span.max(1)).max(1);
                    for column in &mut columns[cursor..end] {
                        if span == 1 || *column == 0 {
                            *column = (*column).max(share);
                        }
                    }
                }
                cursor = end;
            }
            // Office Oxide writes vertical-merge continuations only while
            // searching for the next cell. When merges cover the remaining
            // columns, a blank cell makes it visit them and is itself dropped
            // because the table grid is then full.
            if active
                .get(cursor..writer_columns)
                .is_some_and(|tail| !tail.is_empty() && tail.iter().all(|&end| end > row_index))
            {
                row.cells.push(TableCell::default());
            }
        }
        let mut column_index = 0usize;
        for &group in &self.dom.node(id).children {
            let NodeKind::Element { tag, attrs } = &self.dom.node(group).kind else {
                continue;
            };
            if tag != "colgroup" {
                continue;
            }
            let group_css = self.styles(group, css)?;
            let group_width = declared_width(&group_css, attrs, text.size, width);
            for &col in &self.dom.node(group).children {
                let NodeKind::Element { tag, attrs } = &self.dom.node(col).kind else {
                    continue;
                };
                if tag != "col" {
                    continue;
                }
                let col_css = self.styles(col, &group_css)?;
                let col_width = declared_width(&col_css, attrs, text.size, width).or(group_width);
                let span = attr(attrs, "span")
                    .and_then(|v| v.parse::<usize>().ok())
                    .unwrap_or(1)
                    .max(1);
                let end = column_index.saturating_add(span).min(columns.len());
                if let Some(px) = col_width {
                    columns[column_index..end].fill(style::twips(px).max(1));
                }
                column_index = end;
            }
        }
        if columns.iter().all(|&value| value == 0) && keyword(css, "table-layout") != Some("fixed")
        {
            return Some(Vec::new());
        }
        let available = style::twips(width).max(1);
        let taken: u32 = columns.iter().sum();
        let unspecified = columns.iter().filter(|&&value| value == 0).count() as u32;
        let fallback = available
            .saturating_sub(taken)
            .checked_div(unspecified)
            .unwrap_or(0)
            .max(1);
        columns
            .iter_mut()
            .filter(|value| **value == 0)
            .for_each(|value| *value = fallback);
        let total = columns.iter().sum::<u32>().max(1);
        if total > available || table.width_twips.is_some() {
            for value in &mut columns {
                *value = ((*value as u64 * available as u64) / total as u64).max(1) as u32;
            }
        }
        Some(columns)
    }

    fn rows(
        &self,
        id: NodeId,
        css: &ComputedStyles<'s>,
        text: &TextStyle,
        header: bool,
        table_width: f32,
        table: &mut Table,
    ) -> Option<()> {
        for &kid in &self.dom.node(id).children {
            let NodeKind::Element { tag, attrs } = &self.dom.node(kid).kind else {
                continue;
            };
            let css = self.styles(kid, css)?;
            if hidden(&css, attrs) {
                continue;
            }
            let text = TextStyle::from_css(text, &css, tag);
            if matches!(tag.as_str(), "thead" | "tbody" | "tfoot") {
                self.rows(kid, &css, &text, tag == "thead", table_width, table)?;
            } else if tag == "tr" {
                let mut row = TableRow {
                    is_header: header,
                    repeat_as_header: header,
                    allow_break: false,
                    height_twips: length(&css, "height", text.size, self.page_width)
                        .map(style::twips),
                    ..Default::default()
                };
                for &cell in &self.dom.node(kid).children {
                    let NodeKind::Element { tag, attrs } = &self.dom.node(cell).kind else {
                        continue;
                    };
                    if !matches!(tag.as_str(), "td" | "th") {
                        continue;
                    }
                    let styles = self.styles(cell, &css)?;
                    if hidden(&styles, attrs) {
                        continue;
                    }
                    let text = TextStyle::from_css(&text, &styles, tag);
                    let cell_width = declared_width(&styles, attrs, text.size, table_width);
                    let mut block = BlockStyle::from_css(
                        &styles,
                        &text,
                        tag,
                        cell_width.unwrap_or(table_width),
                    );
                    block.apply_alignment(&styles, attrs);
                    let shading = block.fill.take().or_else(|| background(&css));
                    let content = self.children(cell, &styles, &text, &block)?;
                    let span = |key| {
                        attr(attrs, key)
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or(1)
                            .clamp(1, 64)
                    };
                    let vertical_align = match keyword(&styles, "vertical-align") {
                        Some("top") => Some(CellVerticalAlign::Top),
                        Some("middle") => Some(CellVerticalAlign::Center),
                        Some("bottom") => Some(CellVerticalAlign::Bottom),
                        _ => None,
                    };
                    row.cells.push(TableCell {
                        content,
                        col_span: span("colspan"),
                        row_span: span("rowspan"),
                        background_color: shading,
                        border: border(&styles, text.size, false),
                        vertical_align,
                        width_twips: cell_width.map(style::twips),
                        padding: cell_padding(&styles, text.size, table_width),
                        ..Default::default()
                    });
                }
                if !row.cells.is_empty() {
                    table.rows.push(row);
                }
            } else if tag == "caption" {
                let caption = self.children(kid, &css, &text, &BlockStyle::default())?;
                table.caption = caption.iter().find_map(|el| match el {
                    Element::Paragraph(p) => Some(office_oxide::ir::inline_to_text(&p.content)),
                    _ => None,
                });
            }
        }
        Some(())
    }

    fn image(
        &self,
        attrs: &[(String, String)],
        css: &ComputedStyles<'s>,
        text: &TextStyle,
    ) -> Option<Image> {
        let input = attr(attrs, "src")?.strip_prefix("data:")?;
        let (mime, content) = input.split_once(";base64,")?;
        if content.len() > INPUT_LIMIT {
            return None;
        }
        let data = if content.bytes().any(|b| b.is_ascii_whitespace()) {
            let content: String = content
                .chars()
                .filter(|c| !c.is_ascii_whitespace())
                .collect();
            STANDARD.decode(content).ok()?
        } else {
            STANDARD.decode(content).ok()?
        };
        if mime == "image/svg+xml" {
            if !self.begin_diagram() {
                return None;
            }
            let max_width =
                declared_width(css, attrs, text.size, self.page_width).unwrap_or(self.page_width);
            return self.raster_diagram(
                std::str::from_utf8(&data).ok()?,
                max_width,
                attr(attrs, "alt"),
            );
        }
        let format = match (mime, image::guess_format(&data).ok()?) {
            ("image/png" | "application/octet-stream", image::ImageFormat::Png) => ImageFormat::Png,
            ("image/jpeg" | "image/jpg" | "application/octet-stream", image::ImageFormat::Jpeg) => {
                ImageFormat::Jpeg
            }
            ("image/bmp" | "application/octet-stream", image::ImageFormat::Bmp) => ImageFormat::Bmp,
            _ => return None,
        };
        let (w, h) = image::ImageReader::new(Cursor::new(&data))
            .with_guessed_format()
            .ok()?
            .into_dimensions()
            .ok()?;
        if w == 0 || h == 0 || w.saturating_mul(h) > MAX_PICTURE_PIXELS {
            return None;
        }
        let ratio = w as f32 / h as f32;
        let dimension = |key| {
            length(css, key, text.size, self.page_width)
                .or_else(|| attr(attrs, key)?.parse::<f32>().ok())
                .filter(|n| n.is_finite() && *n > 0.0)
        };
        let width = dimension("width");
        let height = dimension("height");
        let width = width
            .or_else(|| height.map(|h| h * ratio))
            .unwrap_or(w as f32);
        let height = height.unwrap_or(width / ratio);
        let max_width = length(css, "max-width", text.size, self.page_width)
            .map_or(self.page_width, |v| v.min(self.page_width));
        let scale = (max_width / width).min(640.0 / height).min(1.0);
        Some(Image {
            alt_text: attr(attrs, "alt").map(str::to_owned),
            data: Some(data),
            format: Some(format),
            pixel_width: Some(w),
            pixel_height: Some(h),
            display_width_emu: Some((width * scale * 9525.0).max(9525.0) as u64),
            display_height_emu: Some((height * scale * 9525.0).max(9525.0) as u64),
            ..Default::default()
        })
    }
}

fn list_start(attrs: &[(String, String)], key: &str) -> Option<u32> {
    attr(attrs, key)
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|n| *n > 0)
}

fn list_style(css: &ComputedStyles<'_>, attrs: &[(String, String)]) -> Option<ListStyle> {
    let value = keyword(css, "list-style-type")
        .or_else(|| keyword(css, "list-style"))
        .or_else(|| attr(attrs, "type"))?;
    match value {
        "1" | "decimal" => Some(ListStyle::Decimal),
        "a" | "lower-alpha" | "lower-latin" => Some(ListStyle::LowerAlpha),
        "A" | "upper-alpha" | "upper-latin" => Some(ListStyle::UpperAlpha),
        "i" | "lower-roman" => Some(ListStyle::LowerRoman),
        "I" | "upper-roman" => Some(ListStyle::UpperRoman),
        "disc" => Some(ListStyle::Bullet),
        "circle" => Some(ListStyle::Circle),
        "square" => Some(ListStyle::Square),
        _ => None,
    }
}

fn declared_width(
    css: &ComputedStyles<'_>,
    attrs: &[(String, String)],
    size: f32,
    available: f32,
) -> Option<f32> {
    length(css, "width", size, available)
        .or_else(|| {
            let raw = attr(attrs, "width")?.trim();
            if let Some(ratio) = raw.strip_suffix('%') {
                Some(available * ratio.parse::<f32>().ok()? / 100.0)
            } else {
                raw.parse::<f32>().ok()
            }
        })
        .filter(|value| value.is_finite() && *value > 0.0)
        .map(|value| value.min(available))
}

fn mark_page_break(elements: &mut Vec<Element>) {
    match elements.first_mut() {
        Some(Element::Paragraph(p)) => p.page_break_before = true,
        Some(Element::Heading(h)) => h.page_break_before = true,
        Some(_) => elements.insert(0, Element::PageBreak),
        None => {}
    }
}

fn hidden(css: &ComputedStyles<'_>, attrs: &[(String, String)]) -> bool {
    attr(attrs, "hidden").is_some()
        || keyword(css, "display") == Some("none")
        || matches!(keyword(css, "visibility"), Some("hidden" | "collapse"))
}

fn permitted_link(url: &str) -> bool {
    let Some((scheme, _)) = url.split_once(':') else {
        return false;
    };
    url.len() <= 4096
        && !url.chars().any(char::is_control)
        && ["http", "https", "mailto"]
            .iter()
            .any(|s| scheme.eq_ignore_ascii_case(s))
}

fn is_block(tag: &str, css: &ComputedStyles<'_>) -> bool {
    if let Some(display) = keyword(css, "display") {
        return matches!(
            display,
            "block" | "flex" | "grid" | "flow-root" | "list-item"
        );
    }
    matches!(
        tag,
        "html"
            | "body"
            | "article"
            | "section"
            | "aside"
            | "header"
            | "footer"
            | "main"
            | "nav"
            | "div"
            | "p"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "blockquote"
            | "pre"
            | "figure"
            | "figcaption"
            | "dt"
            | "dd"
            | "dl"
            | "address"
    )
}

#[cfg(test)]
mod tests {
    fn convert(html: &str) -> Option<Vec<u8>> {
        super::convert(html, &pdf_oxide::html_css::html::parse_document(html))
    }

    use super::*;
    use std::io::Read;

    #[test]
    fn preserves_editable_math_and_falls_back_to_formula_source() {
        let html = r#"<style>.katex-mathml{display:none}</style>
          <p>Before <span class="katex">
            <span class="katex-mathml"><math><semantics>
              <mfrac><mi>x</mi><msup><mi>y</mi><mn>2</mn></msup></mfrac>
              <annotation encoding="application/x-tex">\frac{x}{y^2}</annotation>
            </semantics></math></span>
            <span class="katex-html">DUPLICATE VISUAL FORMULA</span>
          </span> After</p>
          <div data-type="formula" tex="\sqrt{x_1}"></div>
          <div data-type="formula" tex="\unknownMigrate{UNHANDLED_FORMULA}"></div>"#;
        let mut archive = zip::ZipArchive::new(Cursor::new(convert(html).unwrap())).unwrap();
        let mut xml = String::new();
        archive
            .by_name("word/document.xml")
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        for expected in [
            "<m:oMath ",
            "<m:f>",
            "<m:sSup>",
            "<m:oMathPara ",
            "<m:rad>",
            "<m:sSub>",
            "\\unknownMigrate{UNHANDLED_FORMULA}",
        ] {
            assert!(xml.contains(expected), "missing {expected}: {xml}");
        }
        assert!(!xml.contains("DUPLICATE") && !xml.contains("FCMATH"));
        assert!(xml.find("Before").unwrap() < xml.find("<m:f>").unwrap());
        assert!(xml.find("<m:f>").unwrap() < xml.find("After").unwrap());
    }

    #[test]
    fn embeds_multiple_rendered_and_source_mermaid_diagrams() {
        let svg = r#"<svg viewBox="0 0 64 32"><rect width="64" height="32" fill="red"/></svg>"#;
        let encoded = STANDARD.encode(svg);
        let content = format!(
            r#"
          <div class="mw-md-mermaid">{svg}</div>
          <div class="mw-md-mermaid"><svg viewBox="0 0 64 28"><circle cx="30" cy="12" r="8"/></svg></div>
          <img alt="Embedded Mermaid" src="data:image/svg+xml;base64,{encoded}">
          <div data-type="mermaid" content="flowchart LR
            A[Start] --&gt; B[Done]"></div>
          <pre><code class="language-mermaid">sequenceDiagram
            Alice-&gt;&gt;Bob: Hello</code></pre>
          <div data-type="mermaid" content="unknown custom syntax&#10;VISIBLE-SOURCE"></div>
          <p>AFTER-GRAPHS</p>"#
        );
        let mut archive = zip::ZipArchive::new(Cursor::new(convert(&content).unwrap())).unwrap();
        assert_eq!(
            archive
                .file_names()
                .filter_map(Result::ok)
                .filter(|name| name.starts_with("word/media/"))
                .count(),
            5
        );
        let mut xml = String::new();
        archive
            .by_name("word/document.xml")
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        assert!(xml.contains("VISIBLE-SOURCE"));
        assert!(xml.contains("AFTER-GRAPHS"));
        assert!(!xml.contains(">sequenceDiagram<"), "rendered source leaked");
    }

    #[test]
    fn retains_source_table_position_cell_merges_and_inline_styles() {
        let output = convert(
            r#"<!doctype html>
            <style>
            @page { size: a4; margin: 20mm; }
            h1 { color: #164e83; text-align: center; }
            td { border: 1px solid #d4daea; }
            td p { border: 1px solid #3975ad; }
            .hidden { display: none }
            </style>
            <h1>会议纪要</h1>
            <p>Before <em>斜体</em> <a href="https://example.com">citation</a></p>
            <table><thead><tr><th colspan="2">任务</th></tr></thead>
            <tbody><tr><td rowspan="2" style="background-color: #e6f3ff">甲</td><td>第1项</td></tr>
            <tr><td><p>第2项</p></td></tr></tbody></table>
            <p>After</p><p class="hidden">Do not export</p>
            <ol start="4"><li>执行<ul><li>复核</li></ul></li></ol>"#,
        )
        .unwrap();
        let mut archive = zip::ZipArchive::new(Cursor::new(output)).unwrap();
        let mut xml = String::new();
        archive
            .by_name("word/document.xml")
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        assert!(xml.find("Before").unwrap() < xml.find("<w:tbl>").unwrap());
        assert!(xml.find("</w:tbl>").unwrap() < xml.find("After").unwrap());
        for expected in [
            "会议纪要",
            "164E83",
            "E6F3FF",
            "<w:jc w:val=\"center\"",
            "<w:gridSpan w:val=\"2\"",
            "<w:vMerge",
            "<w:tcBorders",
            "<w:tblHeader",
            "<w:hyperlink",
            "<w:i",
            "<w:ilvl w:val=\"1\"",
            "第2项",
            "w:top=\"1134\"",
        ] {
            assert!(xml.contains(expected), "missing {expected}: {xml}");
        }
        assert_eq!(xml.matches("<w:pBdr>").count(), 1, "{xml}");
        assert!(!xml.contains("Do not export"));
    }

    #[test]
    fn embeds_detected_inline_raster_and_preserves_explicit_print_breaks() {
        let mut png = Cursor::new(Vec::new());
        image::RgbImage::new(24, 12)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let source = format!(
            "<p>Before</p><img src=\"data:application/octet-stream;base64,{}\" alt=\"chart\" style=\"width:12px\"><section style=\"break-before:page\"><p>Next</p></section>",
            STANDARD.encode(png.into_inner()),
        );
        let mut archive = zip::ZipArchive::new(Cursor::new(convert(&source).unwrap())).unwrap();
        assert!(archive.by_name("word/media/image1.png").is_ok());
        let mut xml = String::new();
        archive
            .by_name("word/document.xml")
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        assert!(xml.contains("<w:pageBreakBefore"));
        assert!(xml.contains("cx=\"114300\" cy=\"57150\""));
    }

    #[test]
    fn keeps_vertical_merge_continuations_at_both_table_edges() {
        let html = r#"<table style="width:100%;table-layout:fixed">
          <thead><tr><th rowspan="2">First</th><th colspan="2">Middle</th><th rowspan="2">Last</th></tr>
          <tr><th>One</th><th>Two</th></tr></thead>
          <tbody><tr><td>A</td><td>B</td><td>C</td><td>D</td></tr></tbody></table>"#;
        let mut package = zip::ZipArchive::new(Cursor::new(convert(html).unwrap())).unwrap();
        let mut xml = String::new();
        package
            .by_name("word/document.xml")
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        let rows: Vec<_> = xml.split("</w:tr>").collect();
        assert_eq!(xml.matches(r#"<w:vMerge w:val="restart"/>"#).count(), 2);
        assert_eq!(rows[1].matches("<w:vMerge/>").count(), 2);
        assert_eq!(rows[1].matches("<w:tc>").count(), 4);
        assert_eq!(rows[2].matches("<w:tc>").count(), 4);
    }

    #[test]
    fn converts_mixed_font_styles_numbering_and_column_geometry() {
        let html = r##"<style>body{font:15px/1.6 Arial,'Microsoft YaHei',sans-serif;color:#192e48}
            ol{list-style-type:upper-roman}li{margin-bottom:7px}td{padding:7px 9px}</style>
            <body><header style="background:linear-gradient(90deg,#173e64,#376e9c);color:white">
            <h1>White over a gradient</h1></header>
            <p>Latino 中文 <font color="#18345A" face="SimSun">传统字体</font>
            <span style="text-decoration:underline double">双划线</span></p>
            <div class="prosemirror-flat-list" data-list-level="1" data-list-kind="ordered">
              <span class="list-marker">1.</span><div class="list-content"><p>默认起始</p></div>
            </div>
            <div class="prosemirror-flat-list" data-list-level="2" data-list-kind="ordered">
              <span class="list-marker">8) </span><div class="list-content"><p>编辑器列表</p></div>
            </div><ol start="4"><li><p>第一项</p><ul style="list-style-type:square"><li>嵌套项</li></ul></li>
              <li value="10"><p>重启编号</p></li></ol>
            <table width="300"><colgroup><col width="100"><col width="200"></colgroup>
              <tr><td align="right">右侧</td><td>第二列</td></tr></table></body>"##;
        let mut archive = zip::ZipArchive::new(Cursor::new(convert(html).unwrap())).unwrap();
        let xml = |archive: &mut zip::ZipArchive<Cursor<Vec<u8>>>, path| {
            let mut text = String::new();
            archive
                .by_name(path)
                .unwrap()
                .read_to_string(&mut text)
                .unwrap();
            text
        };
        let document = xml(&mut archive, "word/document.xml");
        for marker in [
            r#"w:ascii="Arial""#,
            r#"w:eastAsia="Microsoft YaHei""#,
            r#"w:eastAsia="SimSun""#,
            r#"<w:color w:val="192E48""#,
            r#"<w:color w:val="18345A""#,
            r#"w:fill="173E64""#,
            r#"<w:u w:val="double""#,
            r#"w:after="105""#,
            r#"<w:gridCol w:w="1500""#,
            r#"<w:gridCol w:w="3000""#,
            "<w:tcMar>",
            r#"<w:jc w:val="right""#,
        ] {
            assert!(document.contains(marker), "missing {marker}: {document}");
        }
        assert!(!document.contains(">8) </w:t>"));
        let numbering = xml(&mut archive, "word/numbering.xml");
        for marker in [
            r#"<w:lvl w:ilvl="0"><w:start w:val="1"/>"#,
            r#"<w:lvl w:ilvl="1"><w:start w:val="1"/>"#,
            r#"<w:ind w:left="540" w:hanging="240"/>"#,
            r#"<w:ind w:left="1080" w:hanging="240"/>"#,
            r#"w:numFmt w:val="upperRoman""#,
            r#"w:lvlText w:val="%2)""#,
            r#"w:startOverride w:val="4""#,
            r#"w:startOverride w:val="8""#,
            r#"w:startOverride w:val="10""#,
        ] {
            assert!(numbering.contains(marker), "missing {marker}: {numbering}");
        }
        assert!(!numbering.contains(r#"w:startOverride w:val="1""#));
    }
}
