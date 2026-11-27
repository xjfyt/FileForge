use office_oxide::ir::{
    BorderLine, BorderStyle, CellPadding, Element, Heading, InlineContent, LineSpacing, PageSetup,
    Paragraph, ParagraphAlignment, ParagraphBorder, TableBorder, TextSpan, UnderlineStyle,
    VerticalAlign,
};
use pdf_oxide::html_css::css::{
    parse_color, parse_length, parse_property, CalcContext, Color, ComponentValue, ComputedStyles,
    Declaration, PageRule, Token, Value,
};

pub(super) fn attr<'a>(attributes: &'a [(String, String)], key: &str) -> Option<&'a str> {
    attributes
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, v)| v.as_str())
}

pub(super) fn default_page() -> PageSetup {
    PageSetup {
        width_twips: 11906,
        height_twips: 16838,
        margin_top_twips: 1440,
        margin_right_twips: 1440,
        margin_bottom_twips: 1440,
        margin_left_twips: 1440,
        ..Default::default()
    }
}

pub(super) fn content_width(page: &PageSetup) -> f32 {
    page.width_twips
        .saturating_sub(page.margin_left_twips + page.margin_right_twips) as f32
        / 15.0
}

pub(super) fn page_setup(rules: &[PageRule<'_>], mut page: PageSetup) -> PageSetup {
    for rule in rules.iter().filter(|r| r.selectors.is_empty()) {
        for decl in &rule.declarations {
            let ctx = context(16.0, 794.0);
            match decl.name.as_ref() {
                "size" => {
                    let terms: Vec<_> = decl.value.iter().filter(|v| !is_space(v)).collect();
                    let mut width = page.width_twips;
                    let mut height = page.height_twips;
                    let mut landscape = None;
                    let mut dimensions = Vec::new();
                    for term in terms {
                        match first_keyword(std::slice::from_ref(term)) {
                            Some("a4") => (width, height) = (11906, 16838),
                            Some("a3") => (width, height) = (16838, 23811),
                            Some("a5") => (width, height) = (8391, 11906),
                            Some("letter") => (width, height) = (12240, 15840),
                            Some("legal") => (width, height) = (12240, 20160),
                            Some("landscape") => landscape = Some(true),
                            Some("portrait") => landscape = Some(false),
                            _ => {
                                if let Some(n) = parse_length(std::slice::from_ref(term), "size")
                                    .ok()
                                    .and_then(|v| v.resolve(&ctx))
                                {
                                    dimensions.push(twips(n));
                                }
                            }
                        }
                    }
                    if let [w, h] = dimensions.as_slice() {
                        if (3600..=31_680).contains(w) && (3600..=31_680).contains(h) {
                            (width, height) = (*w, *h);
                        }
                    }
                    if landscape.is_some_and(|value| value != (width > height)) {
                        std::mem::swap(&mut width, &mut height);
                    }
                    page.width_twips = width;
                    page.height_twips = height;
                    page.landscape = width > height;
                }
                "margin" => {
                    if let Some([top, right, bottom, left]) = sides(&decl.value, "margin", &ctx) {
                        page.margin_top_twips = twips(top);
                        page.margin_right_twips = twips(right);
                        page.margin_bottom_twips = twips(bottom);
                        page.margin_left_twips = twips(left);
                    }
                }
                key @ ("margin-top" | "margin-right" | "margin-bottom" | "margin-left") => {
                    if let Some(v) = parse_length(&decl.value, key)
                        .ok()
                        .and_then(|v| v.resolve(&ctx))
                    {
                        let edge = match key {
                            "margin-top" => &mut page.margin_top_twips,
                            "margin-right" => &mut page.margin_right_twips,
                            "margin-bottom" => &mut page.margin_bottom_twips,
                            _ => &mut page.margin_left_twips,
                        };
                        *edge = twips(v);
                    }
                }
                _ => {}
            }
        }
    }
    if content_width(&page) < 100.0
        || page
            .height_twips
            .saturating_sub(page.margin_top_twips + page.margin_bottom_twips)
            < 1500
    {
        default_page()
    } else {
        page
    }
}

fn is_space(value: &ComponentValue<'_>) -> bool {
    matches!(value, ComponentValue::Token(Token::Whitespace))
}

fn first_keyword<'a>(values: &'a [ComponentValue<'_>]) -> Option<&'a str> {
    match values.iter().find(|v| !is_space(v))? {
        ComponentValue::Token(Token::Ident(s)) => Some(s),
        _ => None,
    }
}

pub(super) fn expand_font_shorthand(declarations: &mut Vec<Declaration<'_>>) {
    if !declarations.iter().any(|decl| decl.name == "font") {
        return;
    }
    *declarations = std::mem::take(declarations)
        .into_iter()
        .flat_map(|decl| {
            if decl.name != "font" {
                return vec![decl];
            }
            let values: Vec<_> = decl.value.iter().filter(|v| !is_space(v)).collect();
            let Some(size_index) = values.iter().position(|v| {
                matches!(
                    v,
                    ComponentValue::Token(Token::Dimension { .. } | Token::Percentage(_))
                )
            }) else {
                return Vec::new();
            };
            let mut family_start = size_index + 1;
            let mut line_height = None;
            if matches!(
                values.get(family_start),
                Some(ComponentValue::Token(Token::Delim('/')))
            ) {
                line_height = values.get(family_start + 1).copied();
                family_start += 2;
            }
            let Some(family_head) = values.get(family_start) else {
                return Vec::new();
            };
            // Retain family token whitespace for unquoted names such as Noto Sans.
            let family_index = decl
                .value
                .iter()
                .position(|v| std::ptr::eq(v, *family_head))
                .expect("family token belongs to this declaration");
            let part = |name: &'static str, value: Vec<_>| Declaration {
                name: name.into(),
                value,
                important: decl.important,
                location: decl.location,
            };
            let mut parts = vec![
                part("font-size", vec![values[size_index].clone()]),
                part("font-family", decl.value[family_index..].to_vec()),
                part(
                    "line-height",
                    vec![line_height.cloned().unwrap_or_else(normal)],
                ),
            ];
            for (key, names) in [
                ("font-style", &["italic", "oblique"][..]),
                ("font-weight", &["bold", "bolder", "lighter"][..]),
            ] {
                let token = values[..size_index].iter().find(|v| {
                    let value = first_keyword(std::slice::from_ref(v));
                    value.is_some_and(|name| names.contains(&name))
                        || (key == "font-weight"
                            && matches!(v, ComponentValue::Token(Token::Number(_))))
                });
                if let Some(token) = token {
                    parts.push(part(key, vec![(**token).clone()]));
                } else {
                    parts.push(part(key, vec![normal()]));
                }
            }
            parts
        })
        .collect();
}

fn normal<'a>() -> ComponentValue<'a> {
    ComponentValue::Token(Token::Ident("normal".into()))
}

pub(super) fn keyword<'a>(css: &'a ComputedStyles<'_>, key: &str) -> Option<&'a str> {
    first_keyword(&css.get(key)?.value)
}

fn value(css: &ComputedStyles<'_>, key: &str) -> Option<Value> {
    parse_property(key, &css.get(key)?.value).ok()
}

fn context(font_px: f32, width_px: f32) -> CalcContext {
    CalcContext {
        parent_px: width_px,
        font_size_px: font_px,
        viewport_w_px: width_px,
        viewport_h_px: 1122.0,
        ..Default::default()
    }
}

pub(super) fn length(css: &ComputedStyles<'_>, key: &str, font: f32, width: f32) -> Option<f32> {
    let length = parse_length(&css.get(key)?.value, key).ok()?;
    length
        .resolve(&context(font, width))
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(-WIDTH_LIMIT, WIDTH_LIMIT))
}

pub(super) fn edges(
    css: &ComputedStyles<'_>,
    key: &str,
    font: f32,
    width: f32,
) -> [Option<f32>; 4] {
    let shorthand = css
        .get(key)
        .and_then(|v| sides(&v.value, key, &context(font, width)));
    std::array::from_fn(|index| {
        let side = ["top", "right", "bottom", "left"][index];
        length(css, &format!("{key}-{side}"), font, width).or(shorthand.map(|values| values[index]))
    })
}

pub(super) fn cell_padding(css: &ComputedStyles<'_>, font: f32, width: f32) -> Option<CellPadding> {
    let [top, right, bottom, left] =
        edges(css, "padding", font, width).map(|value| value.map(twips));
    (top.is_some() || right.is_some() || bottom.is_some() || left.is_some()).then_some(
        CellPadding {
            top_twips: top,
            right_twips: right,
            bottom_twips: bottom,
            left_twips: left,
        },
    )
}

const WIDTH_LIMIT: f32 = 2000.0;

pub(super) fn twips(px: f32) -> u32 {
    (15.0 * px.clamp(0.0, WIDTH_LIMIT)).round() as u32
}

fn signed_twips(px: f32) -> i32 {
    (15.0 * px.clamp(-WIDTH_LIMIT, WIDTH_LIMIT)).round() as i32
}

fn sides(values: &[ComponentValue<'_>], property: &str, ctx: &CalcContext) -> Option<[f32; 4]> {
    let Value::List(list) = parse_property(property, values).ok()? else {
        return None;
    };
    let parts: Vec<_> = list
        .iter()
        .map(|v| match v {
            Value::Length(l) => l.resolve(ctx).unwrap_or(0.0),
            _ => 0.0,
        })
        .collect();
    match parts.as_slice() {
        [all] => Some([*all; 4]),
        [tb, rl] => Some([*tb, *rl, *tb, *rl]),
        [top, rl, bottom] => Some([*top, *rl, *bottom, *rl]),
        [top, right, bottom, left] => Some([*top, *right, *bottom, *left]),
        _ => None,
    }
}

fn rgb(color: Color) -> Option<[u8; 3]> {
    composite(color, [255; 3])
}

fn composite(color: Color, backdrop: [u8; 3]) -> Option<[u8; 3]> {
    // Word shading and text colors are opaque. Preserve their appearance
    // by flattening CSS alpha against the current HTML surface.
    let rgb = [color.r, color.g, color.b];
    (color.a > 0.0).then(|| {
        std::array::from_fn(|index| {
            (rgb[index] * 255.0 * color.a + f32::from(backdrop[index]) * (1.0 - color.a)).round()
                as u8
        })
    })
}

fn html_color(raw: &str) -> Option<[u8; 3]> {
    let normalized = raw
        .strip_prefix('#')
        .filter(|value| value.len() == 6)
        .or_else(|| (raw.len() == 6).then_some(raw));
    if let Some(rgb) = normalized.and_then(|value| u32::from_str_radix(value, 16).ok()) {
        return Some([(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8]);
    }
    let declaration = format!("color:{raw}");
    let mut parsed = pdf_oxide::html_css::css::parse_declaration_list(&declaration).ok()?;
    parse_color(&parsed.pop()?.value, "color")
        .ok()
        .and_then(rgb)
}

fn color_component(parts: &[ComponentValue<'_>], name: &str) -> Option<[u8; 3]> {
    component_color(parts, name).and_then(rgb)
}

fn component_color(parts: &[ComponentValue<'_>], name: &str) -> Option<Color> {
    parts.iter().find_map(|part| match part {
        ComponentValue::Function {
            name: function,
            body,
        } if matches!(function.as_ref(), "linear-gradient" | "radial-gradient") => {
            body.iter().find_map(|token| {
                parse_color(std::slice::from_ref(token), name)
                    .ok()
                    .filter(|color| color.a > 0.0)
            })
        }
        _ => parse_color(std::slice::from_ref(part), name)
            .ok()
            .filter(|color| color.a > 0.0),
    })
}

pub(super) fn background(css: &ComputedStyles<'_>) -> Option<[u8; 3]> {
    background_color(css).and_then(rgb)
}

fn background_color(css: &ComputedStyles<'_>) -> Option<Color> {
    match value(css, "background-color") {
        Some(Value::Color(color)) => Some(color),
        _ => component_color(&css.get("background")?.value, "background-color"),
    }
}

fn border_line(css: &ComputedStyles<'_>, edge: &str, font: f32) -> Option<BorderLine> {
    let side = format!("border-{edge}");
    let style_key = format!("{side}-style");
    let tokens = css.get(&side).or_else(|| css.get("border"));
    let style = |style| match style {
        "none" | "hidden" => Some(BorderStyle::None),
        "solid" => Some(BorderStyle::Single),
        "double" => Some(BorderStyle::Double),
        "dotted" => Some(BorderStyle::Dotted),
        "dashed" => Some(BorderStyle::Dashed),
        _ => None,
    };
    let style = keyword(css, &style_key)
        .and_then(style)
        .or_else(|| keyword(css, "border-style").and_then(style))
        .or_else(|| {
            tokens?
                .value
                .iter()
                .filter_map(|part| first_keyword(std::slice::from_ref(part)))
                .find_map(style)
        })?;
    let width = length(css, &format!("{side}-width"), font, 0.0)
        .or_else(|| length(css, "border-width", font, 0.0))
        .or_else(|| {
            tokens?.value.iter().find_map(|v| {
                parse_length(std::slice::from_ref(v), &side)
                    .ok()?
                    .resolve(&context(font, 0.0))
            })
        });
    if width.is_some_and(|w| w <= 0.0) {
        return None;
    }
    let color = css
        .get(&format!("{side}-color"))
        .or_else(|| css.get("border-color"))
        .and_then(|v| color_component(&v.value, "border-color"))
        .or_else(|| color_component(&tokens?.value, "border-color"));
    Some(BorderLine {
        style,
        color,
        size: Some((width.unwrap_or(1.0) * 6.0).round().clamp(2.0, 96.0) as u32),
        space: None,
    })
}

pub(super) fn border(css: &ComputedStyles<'_>, font: f32, inside: bool) -> Option<TableBorder> {
    let top = border_line(css, "top", font);
    let right = border_line(css, "right", font);
    let bottom = border_line(css, "bottom", font);
    let left = border_line(css, "left", font);
    if top.is_none() && right.is_none() && bottom.is_none() && left.is_none() {
        return None;
    }
    Some(TableBorder {
        inside_h: if inside { top.clone() } else { None },
        inside_v: if inside { right.clone() } else { None },
        top,
        right,
        bottom,
        left,
    })
}

fn heading_level(tag: &str) -> Option<u8> {
    match tag.as_bytes() {
        [b'h', level @ b'1'..=b'6'] => Some(level - b'0'),
        _ => None,
    }
}

#[derive(Clone)]
pub(super) struct TextStyle {
    pub size: f32,
    pub pre: bool,
    pub highlight: Option<[u8; 3]>,
    pub hyperlink: Option<String>,
    pub fill: Option<[u8; 3]>,
    surface: [u8; 3],
    bold: bool,
    italic: bool,
    strike: bool,
    underline: bool,
    underline_style: UnderlineStyle,
    font: Option<String>,
    east_asian_font: Option<String>,
    color: Option<[u8; 3]>,
    vertical: Option<VerticalAlign>,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            size: 16.0,
            pre: false,
            highlight: None,
            hyperlink: None,
            fill: None,
            surface: [255; 3],
            bold: false,
            italic: false,
            strike: false,
            underline: false,
            underline_style: UnderlineStyle::Single,
            font: None,
            east_asian_font: None,
            color: None,
            vertical: None,
        }
    }
}

impl TextStyle {
    pub(super) fn from_css(parent: &Self, css: &ComputedStyles<'_>, tag: &str) -> Self {
        let own = |k| css.get(k).filter(|v| !v.inherited);
        let fill = background_color(css).and_then(|color| composite(color, parent.surface));
        let surface = fill.unwrap_or(parent.surface);
        let size = own("font-size")
            .and_then(|v| parse_length(&v.value, "font-size").ok())
            .and_then(|v| v.resolve(&context(parent.size, parent.size)))
            .unwrap_or_else(|| {
                heading_level(tag).map_or(parent.size, |level| {
                    parent.size * [2.0, 1.5, 1.17, 1.0, 0.83, 0.75][level as usize - 1]
                })
            });
        let bold = own("font-weight")
            .and_then(|v| parse_property("font-weight", &v.value).ok())
            .map_or(
                parent.bold || matches!(tag, "b" | "strong" | "th") || heading_level(tag).is_some(),
                |value| match value {
                    Value::Number(v) => v >= 600.0,
                    Value::Keyword(s) => matches!(s.as_str(), "bold" | "bolder"),
                    _ => parent.bold,
                },
            );
        let italic = own("font-style")
            .and_then(|v| first_keyword(&v.value))
            .map_or(parent.italic || matches!(tag, "i" | "em" | "cite"), |s| {
                matches!(s, "italic" | "oblique")
            });
        let family = |v| match v {
            Value::Str(name) | Value::Keyword(name) => match name.to_ascii_lowercase().as_str() {
                "system-ui" | "-apple-system" | "blinkmacsystemfont" => None,
                "sans-serif" => Some("Microsoft YaHei".into()),
                "serif" => Some("SimSun".into()),
                "monospace" => Some("Consolas".into()),
                _ if !name.chars().any(char::is_control) && name.len() <= 128 => Some(name),
                _ => None,
            },
            _ => None,
        };
        let families = own("font-family")
            .and_then(|v| parse_property("font-family", &v.value).ok())
            .map(|v| {
                if let Value::List(families) = v {
                    families
                        .into_iter()
                        .filter_map(family)
                        .collect::<Vec<String>>()
                } else {
                    family(v).into_iter().collect()
                }
            });
        let font = families
            .as_ref()
            .and_then(|names| names.first().cloned())
            .or_else(|| {
                if matches!(tag, "code" | "pre" | "kbd" | "samp") {
                    Some("Consolas".into())
                } else {
                    parent.font.clone()
                }
            });
        let east_asian_font = if let Some(families) = &families {
            families.iter().find(|name| cjk_family(name)).cloned()
        } else {
            parent.east_asian_font.clone()
        };
        let decoration = own("text-decoration-line").or_else(|| own("text-decoration"));
        let decorates = |name| {
            decoration.is_some_and(|v| {
                v.value
                    .iter()
                    .any(|part| first_keyword(std::slice::from_ref(part)) == Some(name))
            })
        };
        let underline = parent.underline
            || (!decorates("none") && (matches!(tag, "u" | "ins") || decorates("underline")));
        let underline_style = match own("text-decoration-style")
            .and_then(|value| first_keyword(&value.value))
            .or_else(|| {
                decoration?.value.iter().find_map(|part| {
                    let value = first_keyword(std::slice::from_ref(part))?;
                    matches!(value, "solid" | "double" | "dotted" | "dashed" | "wavy")
                        .then_some(value)
                })
            }) {
            Some("double") => UnderlineStyle::Double,
            Some("dotted") => UnderlineStyle::Dotted,
            Some("dashed") => UnderlineStyle::Dash,
            Some("wavy") => UnderlineStyle::Wave,
            Some("solid") => UnderlineStyle::Single,
            _ => parent.underline_style.clone(),
        };
        Self {
            size: if size.is_finite() {
                size.clamp(5.0, 160.0)
            } else {
                parent.size
            },
            pre: match keyword(css, "white-space") {
                Some("pre" | "pre-wrap" | "break-spaces") => true,
                Some("normal" | "nowrap") if own("white-space").is_some() => false,
                _ => parent.pre || tag == "pre",
            },
            bold,
            italic,
            strike: parent.strike
                || matches!(tag, "s" | "del" | "strike")
                || decorates("line-through"),
            underline,
            underline_style,
            font,
            east_asian_font,
            highlight: parent
                .highlight
                .or_else(|| (tag == "mark").then_some([255, 255, 0])),
            hyperlink: parent.hyperlink.clone(),
            fill,
            surface,
            color: own("color")
                .and_then(|v| parse_color(&v.value, "color").ok())
                .and_then(|color| composite(color, surface))
                .or(parent.color),
            vertical: match own("vertical-align").and_then(|entry| first_keyword(&entry.value)) {
                Some("super") => Some(VerticalAlign::Superscript),
                Some("sub") => Some(VerticalAlign::Subscript),
                Some("baseline") => None,
                _ => match tag {
                    "sup" => Some(VerticalAlign::Superscript),
                    "sub" => Some(VerticalAlign::Subscript),
                    _ => parent.vertical.clone(),
                },
            },
        }
    }

    pub(super) fn apply_presentational_attributes(
        &mut self,
        css: &ComputedStyles<'_>,
        tag: &str,
        attrs: &[(String, String)],
    ) {
        let declared = |key| css.get(key).is_some_and(|value| !value.inherited);
        if tag == "mark" && !declared("background-color") && !declared("background") {
            self.highlight = attr(attrs, "data-color")
                .and_then(html_color)
                .or(self.highlight);
        }
        if tag != "font" {
            return;
        }
        if !declared("font-family") {
            self.font = attr(attrs, "face")
                .and_then(|value| {
                    value
                        .split(',')
                        .map(str::trim)
                        .find(|name| !name.is_empty())
                })
                .filter(|name| name.len() <= 128 && !name.chars().any(char::is_control))
                .map(str::to_owned)
                .or(self.font.take());
            self.east_asian_font = self.font.as_ref().filter(|name| cjk_family(name)).cloned();
        }
        if !declared("color") {
            self.color = attr(attrs, "color").and_then(html_color).or(self.color);
        }
    }

    pub(super) fn span(&self, text: String) -> TextSpan {
        TextSpan {
            text,
            bold: self.bold,
            italic: self.italic,
            strikethrough: self.strike,
            hyperlink: self.hyperlink.clone(),
            font_size_half_pt: Some((self.size * 1.5).round() as u32),
            color: self.color,
            font_name: self.font.clone(),
            highlight: self.highlight,
            underline: self.underline.then(|| self.underline_style.clone()),
            vertical_align: self.vertical.clone(),
            ..Default::default()
        }
    }

    pub(super) fn push_text(&self, output: &mut Vec<InlineContent>, text: String) {
        let Some(fallback) = self
            .east_asian_font
            .as_ref()
            .filter(|font| self.font.as_ref() != Some(font))
        else {
            output.push(InlineContent::Text(self.span(text)));
            return;
        };
        let mut start = 0;
        let mut current = None;
        let make_span = |text: &str, east_asian: Option<bool>| {
            let mut span = self.span(text.to_owned());
            if east_asian == Some(true) {
                span.font_name = Some(fallback.clone());
            }
            InlineContent::Text(span)
        };
        for (offset, ch) in text.char_indices() {
            if ch.is_ascii_whitespace() {
                continue;
            }
            let east_asian = is_east_asian(ch);
            if current.is_some_and(|prior| prior != east_asian) {
                output.push(make_span(&text[start..offset], current));
                start = offset;
            }
            current = Some(east_asian);
        }
        output.push(make_span(&text[start..], current));
    }
}

fn is_east_asian(ch: char) -> bool {
    matches!(ch as u32, 0x2e80..=0x9fff | 0xac00..=0xd7af | 0xf900..=0xfaff | 0xff00..=0xffef | 0x20000..=0x323af)
}

fn cjk_family(name: &str) -> bool {
    let key = name.to_ascii_lowercase();
    key.chars().any(is_east_asian)
        || [
            "microsoft yahei",
            "simsun",
            "simhei",
            "pingfang",
            "noto sans cjk",
            "noto serif cjk",
            "hiragino",
            "meiryo",
            "malgun",
            "yu gothic",
            "yu mincho",
            "source han",
            "wenquanyi",
        ]
        .iter()
        .any(|candidate| key.starts_with(candidate))
}

#[derive(Default)]
pub(super) struct BlockStyle {
    level: Option<u8>,
    align: Option<ParagraphAlignment>,
    margins: [Option<f32>; 4],
    indent: Option<i32>,
    line: Option<LineSpacing>,
    pub fill: Option<[u8; 3]>,
    border: Option<ParagraphBorder>,
    pub page_before: bool,
    pub page_after: bool,
    keep: bool,
}

impl BlockStyle {
    pub(super) fn from_css(
        css: &ComputedStyles<'_>,
        text: &TextStyle,
        tag: &str,
        width: f32,
    ) -> Self {
        let margins = edges(css, "margin", text.size, width);
        let align = match keyword(css, "text-align") {
            Some("center") => Some(ParagraphAlignment::Center),
            Some("right" | "end") => Some(ParagraphAlignment::Right),
            Some("justify") => Some(ParagraphAlignment::Justify),
            Some("left" | "start") => Some(ParagraphAlignment::Left),
            _ if tag == "th" => Some(ParagraphAlignment::Center),
            _ => None,
        };
        let line = match value(css, "line-height") {
            // CSS unitless line heights multiply the font size. Word's
            // "multiple" multiplies font line metrics instead, thickening
            // mixed CJK/Latin lines and creating avoidable page overflow.
            Some(Value::Number(m)) if m.is_finite() && m > 0.0 => {
                Some(LineSpacing::AtLeast(twips(m.clamp(0.5, 6.0) * text.size)))
            }
            Some(Value::Length(l)) => l
                .resolve(&context(text.size, text.size))
                .filter(|n| n.is_finite() && *n > 0.0)
                .map(|n| LineSpacing::AtLeast(twips(n))),
            _ => None,
        };
        Self {
            level: heading_level(tag),
            align,
            margins,
            indent: length(css, "text-indent", text.size, width).map(signed_twips),
            line,
            fill: text.fill,
            border: if matches!(tag, "td" | "th") {
                None
            } else {
                border(css, text.size, false).map(|b| ParagraphBorder {
                    top: b.top,
                    right: b.right,
                    bottom: b.bottom,
                    left: b.left,
                    between: None,
                })
            },
            page_before: matches!(
                keyword(css, "break-before").or_else(|| keyword(css, "page-break-before")),
                Some("page" | "always")
            ),
            page_after: matches!(
                keyword(css, "break-after").or_else(|| keyword(css, "page-break-after")),
                Some("page" | "always")
            ),
            keep: matches!(
                keyword(css, "break-inside").or_else(|| keyword(css, "page-break-inside")),
                Some("avoid" | "avoid-page")
            ),
        }
    }

    pub(super) fn apply_alignment(&mut self, css: &ComputedStyles<'_>, attrs: &[(String, String)]) {
        if css.get("text-align").is_some_and(|entry| !entry.inherited) {
            return;
        }
        self.align = match attr(attrs, "align") {
            Some(value) if value.eq_ignore_ascii_case("left") => Some(ParagraphAlignment::Left),
            Some(value) if value.eq_ignore_ascii_case("center") => Some(ParagraphAlignment::Center),
            Some(value) if value.eq_ignore_ascii_case("right") => Some(ParagraphAlignment::Right),
            Some(value) if value.eq_ignore_ascii_case("justify") => {
                Some(ParagraphAlignment::Justify)
            }
            _ => self.align.take(),
        };
    }

    pub(super) fn apply_list_spacing(&self, elements: &mut [Element]) {
        if let Some(Element::Paragraph(first)) = elements.first_mut() {
            first.space_before_twips = first.space_before_twips.or(self.margins[0].map(twips));
        }
        if let Some(Element::Paragraph(last)) = elements.last_mut() {
            last.space_after_twips = last.space_after_twips.or(self.margins[2].map(twips));
        }
    }

    pub(super) fn paragraph(&self, content: Vec<InlineContent>) -> Element {
        let paragraph = Paragraph {
            content,
            alignment: self.align.clone(),
            indent_left_twips: self.margins[3].map(signed_twips),
            indent_right_twips: self.margins[1].map(signed_twips),
            first_line_indent_twips: self.indent,
            space_before_twips: self.margins[0].map(twips),
            space_after_twips: self.margins[2].map(twips),
            line_spacing: self.line.clone(),
            background_color: self.fill,
            border: self.border.clone(),
            keep_together: self.keep,
            ..Default::default()
        };
        if let Some(level) = self.level {
            Element::Heading(Heading {
                level,
                content: paragraph.content,
                alignment: paragraph.alignment,
                indent_left_twips: paragraph.indent_left_twips,
                indent_right_twips: paragraph.indent_right_twips,
                first_line_indent_twips: paragraph.first_line_indent_twips,
                space_before_twips: paragraph.space_before_twips,
                space_after_twips: paragraph.space_after_twips,
                line_spacing: paragraph.line_spacing,
                background_color: paragraph.background_color,
                border: paragraph.border,
                keep_together: true,
                keep_with_next: true,
                ..Default::default()
            })
        } else {
            Element::Paragraph(paragraph)
        }
    }
}
