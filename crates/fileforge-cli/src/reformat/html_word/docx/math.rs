use std::fmt::Write;

use pdf_oxide::html_css::html::{parse_document, Dom, NodeId, NodeKind};
use quick_xml::escape::escape;

use super::style::attr;

const MAX_TEX: usize = 4096;
const MAX_EQUATIONS: usize = 256;
const MAX_EQUATION_XML: usize = 128 * 1024;
const MATH_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";

pub(super) struct Equation {
    pub block: bool,
    pub fallback: String,
    xml: Option<String>,
}

#[derive(Default)]
pub(super) struct Equations {
    marker: String,
    xml: Vec<String>,
}

impl Equations {
    pub fn is_empty(&self) -> bool {
        self.xml.is_empty()
    }

    pub fn register(&mut self, equation: &Equation) -> Option<String> {
        let xml = equation.xml.as_ref()?;
        if self.xml.len() == MAX_EQUATIONS {
            return None;
        }
        if self.marker.is_empty() {
            self.marker = format!("FCMATH{}_", fileforge_core::new_job_id().replace('-', ""));
        }
        let mark = format!("{}{}", self.marker, self.xml.len());
        self.xml.push(if equation.block {
            format!(r#"<m:oMathPara xmlns:m="{MATH_NS}"><m:oMath>{xml}</m:oMath></m:oMathPara>"#)
        } else {
            format!(r#"<m:oMath xmlns:m="{MATH_NS}">{xml}</m:oMath>"#)
        });
        Some(mark)
    }

    pub fn inject(&self, source: &str) -> Option<String> {
        let mut output = String::with_capacity(source.len());
        // Each marker was written as its own plain text run by Office Oxide.
        // Replace that complete run, keeping adjacent text and formatting.
        for fragment in source.split_inclusive("</w:r>") {
            let mark = fragment.rsplit_once("<w:r>").and_then(|(prefix, run)| {
                let (_, contents) = run.rsplit_once("<w:t>")?;
                let marker = contents.strip_suffix("</w:t></w:r>")?;
                marker
                    .strip_prefix(&self.marker)
                    .map(|index| (prefix, index))
            });
            if let Some((prefix, index)) = mark {
                output.push_str(prefix);
                output.push_str(self.xml.get(index.parse::<usize>().ok()?)?);
            } else {
                output.push_str(fragment);
            }
        }
        (!output.contains(&self.marker)).then_some(output)
    }
}

pub(super) fn find_math(dom: &Dom, id: NodeId) -> Option<NodeId> {
    if matches!(&dom.node(id).kind, NodeKind::Element {tag, ..} if tag == "math") {
        return Some(id);
    }
    dom.node(id)
        .children
        .iter()
        .find_map(|&child| find_math(dom, child))
}

pub(super) fn from_mathml(dom: &Dom, id: NodeId) -> Equation {
    let block = matches!(&dom.node(id).kind, NodeKind::Element {attrs, ..} if attr(attrs, "display") == Some("block"));
    let mut xml = String::new();
    let omml = render(dom, id, &mut xml, 0)
        .filter(|_| !xml.is_empty())
        .map(|_| xml);
    Equation {
        block,
        fallback: annotation(dom, id)
            .filter(|source| !source.is_empty())
            .unwrap_or_else(|| text(dom, id)),
        xml: omml,
    }
}

pub(super) fn from_tex(tex: &str) -> Equation {
    let plain = || Equation {
        block: true,
        fallback: tex.to_owned(),
        xml: None,
    };
    if tex.len() > MAX_TEX
        || tex.bytes().filter(|&b| b == b'{').count() > 128
        || tex.split('\\').skip(1).any(|command| {
            let name = command.trim_start_matches(|c: char| !c.is_ascii_alphabetic());
            let name = name.split(|c: char| !c.is_ascii_alphabetic()).next();
            matches!(
                name,
                Some(
                    "def"
                        | "gdef"
                        | "xdef"
                        | "edef"
                        | "let"
                        | "futurelet"
                        | "newcommand"
                        | "renewcommand"
                        | "providecommand"
                        | "newenvironment"
                        | "renewenvironment"
                        | "csname"
                        | "input"
                        | "include"
                )
            )
        })
    {
        return plain();
    }
    let storage = pulldown_latex::Storage::new();
    let mut markup = String::new();
    if pulldown_latex::push_mathml(
        &mut markup,
        pulldown_latex::Parser::new(tex, &storage),
        pulldown_latex::RenderConfig::default(),
    )
    .is_err()
        || markup.len() > MAX_EQUATION_XML
    {
        return plain();
    }
    let dom = parse_document(&markup);
    let Some(root) = find_math(&dom, Dom::ROOT) else {
        return plain();
    };
    Equation {
        block: true,
        fallback: tex.to_owned(),
        xml: from_mathml(&dom, root).xml,
    }
}

fn annotation(dom: &Dom, id: NodeId) -> Option<String> {
    if matches!(&dom.node(id).kind, NodeKind::Element { tag, attrs }
        if tag == "annotation" && attr(attrs, "encoding")
            .is_some_and(|encoding| encoding.eq_ignore_ascii_case("application/x-tex")))
    {
        return Some(
            dom.node(id)
                .children
                .iter()
                .map(|&c| text(dom, c))
                .collect(),
        );
    }
    dom.node(id)
        .children
        .iter()
        .find_map(|&c| annotation(dom, c))
}

fn text(dom: &Dom, id: NodeId) -> String {
    let mut content = String::new();
    append_text(dom, id, &mut content);
    content
}

fn append_text(dom: &Dom, id: NodeId, content: &mut String) {
    match &dom.node(id).kind {
        NodeKind::Text(text) => content.push_str(text),
        NodeKind::Element { tag, .. }
            if matches!(tag.as_str(), "annotation" | "annotation-xml") => {}
        _ => {
            for &child in &dom.node(id).children {
                append_text(dom, child, content);
            }
        }
    }
}

fn run(output: &mut String, text: &str, normal: bool) {
    if text.is_empty() {
        return;
    }
    // HTML input can contain literal characters which are invalid XML.
    let cleaned = text.replace(
        |c: char| {
            (c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
                || matches!(c, '\u{fffe}' | '\u{ffff}')
        },
        "",
    );
    output.push_str("<m:r>");
    if normal {
        output.push_str("<m:rPr><m:nor/></m:rPr>");
    }
    let _ = write!(
        output,
        r#"<m:t xml:space="preserve">{}</m:t></m:r>"#,
        escape(cleaned)
    );
}

fn render(dom: &Dom, id: NodeId, output: &mut String, depth: usize) -> Option<()> {
    if depth > 64 || output.len() > MAX_EQUATION_XML {
        return None;
    }
    let NodeKind::Element { tag, attrs } = &dom.node(id).kind else {
        if let NodeKind::Text(text) = &dom.node(id).kind {
            if !text.trim().is_empty() {
                run(output, text, false);
            }
        }
        return Some(());
    };
    let children = &dom.node(id).children;
    let group = |out: &mut String, name: &str, node| {
        write!(out, "<m:{name}>").ok()?;
        render(dom, node, out, depth + 1)?;
        write!(out, "</m:{name}>").ok()
    };
    match tag.as_str() {
        "annotation" | "annotation-xml" | "mphantom" => {}
        "mrow" if let Some((matrix, open, close)) = matrix_delimiters(dom, children) => {
            start_delimiter(output, &open, "", &close)?;
            group(output, "e", matrix)?;
            output.push_str("</m:d>");
        }
        "math" | "semantics" | "mrow" | "mstyle" | "mpadded" => {
            for &child in children {
                render(dom, child, output, depth + 1)?;
            }
        }
        "mi" | "mn" | "mo" | "mtext" | "ms" => {
            let normal = matches!(tag.as_str(), "mtext" | "ms")
                || attr(attrs, "mathvariant") == Some("normal");
            run(output, &text(dom, id), normal);
        }
        "mspace" => run(output, "\u{2009}", true),
        kind => {
            let args: Vec<_> = children
                .iter()
                .copied()
                .filter(|&child| matches!(dom.node(child).kind, NodeKind::Element { .. }))
                .collect();
            let node = |index: usize| args.get(index).copied();
            match kind {
                "mfrac" => {
                    output.push_str("<m:f>");
                    if attr(attrs, "linethickness")
                        .is_some_and(|v| matches!(v, "0" | "0px" | "0pt"))
                    {
                        output.push_str(r#"<m:fPr><m:type m:val="noBar"/></m:fPr>"#);
                    }
                    group(output, "num", node(0)?)?;
                    group(output, "den", node(1)?)?;
                    output.push_str("</m:f>");
                }
                "msqrt" | "mroot" => {
                    output.push_str("<m:rad>");
                    if kind == "msqrt" {
                        output
                            .push_str(r#"<m:radPr><m:degHide m:val="1"/></m:radPr><m:deg/><m:e>"#);
                        for &child in children {
                            render(dom, child, output, depth + 1)?;
                        }
                        output.push_str("</m:e>");
                    } else {
                        group(output, "deg", node(1)?)?;
                        group(output, "e", node(0)?)?;
                    }
                    output.push_str("</m:rad>");
                }
                "msub" | "msup" | "msubsup" | "munder" | "mover" | "munderover" => {
                    let (structure, second) = match kind {
                        "msub" => ("sSub", "sub"),
                        "msup" => ("sSup", "sup"),
                        "msubsup" => ("sSubSup", "sub"),
                        "munder" => ("limLow", "lim"),
                        "mover" | "munderover" => ("limUpp", "lim"),
                        _ => unreachable!(),
                    };
                    write!(output, "<m:{structure}>").ok()?;
                    if kind == "munderover" {
                        output.push_str("<m:e><m:limLow>");
                        group(output, "e", node(0)?)?;
                        group(output, "lim", node(1)?)?;
                        output.push_str("</m:limLow></m:e>");
                        group(output, "lim", node(2)?)?;
                    } else {
                        group(output, "e", node(0)?)?;
                        group(output, second, node(1)?)?;
                        if kind == "msubsup" {
                            group(output, "sup", node(2)?)?;
                        }
                    }
                    write!(output, "</m:{structure}>").ok()?;
                }
                "mfenced" => {
                    let open = attr(attrs, "open").unwrap_or("(");
                    let close = attr(attrs, "close").unwrap_or(")");
                    let sep = attr(attrs, "separators").unwrap_or(",");
                    start_delimiter(output, open, sep, close)?;
                    for child in args {
                        group(output, "e", child)?;
                    }
                    output.push_str("</m:d>");
                }
                "mtable" | "mtr" | "mtd" => {
                    let structure = match kind {
                        "mtable" => "m",
                        "mtr" => "mr",
                        _ => "e",
                    };
                    write!(output, "<m:{structure}>").ok()?;
                    for &child in children {
                        render(dom, child, output, depth + 1)?;
                    }
                    write!(output, "</m:{structure}>").ok()?;
                }
                _ => return None,
            }
        }
    }
    (output.len() <= MAX_EQUATION_XML).then_some(())
}

fn matrix_delimiters(dom: &Dom, children: &[NodeId]) -> Option<(NodeId, String, String)> {
    // KaTeX uses explicit operator siblings around matrices and cases.
    // Emit a single Office delimiter so the glyphs grow with every row.
    let mut nodes = children.iter().copied().filter(
        |&id| !matches!(&dom.node(id).kind, NodeKind::Text(text) if text.trim().is_empty()),
    );
    let open = nodes.next()?;
    let matrix = nodes.next()?;
    if !matches!(&dom.node(matrix).kind, NodeKind::Element { tag, .. } if tag == "mtable") {
        return None;
    }
    let operator = |id| {
        matches!(&dom.node(id).kind, NodeKind::Element { tag, .. } if tag == "mo")
            .then(|| text(dom, id))
    };
    let open = operator(open)?;
    let close = match nodes.next() {
        Some(id) => operator(id)?,
        None => String::new(),
    };
    (nodes.next().is_none()
        && matches!(
            (open.as_str(), close.as_str()),
            ("(", ")") | ("[", "]") | ("{", "}" | "") | ("|", "|") | ("‖", "‖")
        ))
    .then_some((matrix, open, close))
}

fn start_delimiter(output: &mut String, open: &str, separator: &str, close: &str) -> Option<()> {
    write!(
        output,
        r#"<m:d><m:dPr><m:begChr m:val="{}"/><m:sepChr m:val="{}"/><m:endChr m:val="{}"/><m:grow m:val="1"/></m:dPr>"#,
        escape(open),
        escape(separator),
        escape(close)
    )
    .ok()
}
