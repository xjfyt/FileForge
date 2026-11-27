use mermaid_rs_renderer::{compute_layout, parse_mermaid_strict, render_svg, RenderOptions};

const MAX_SOURCE: usize = 8192;
const MAX_LINES: usize = 128;

pub(super) fn render(source: &str) -> Option<String> {
    let source = source.trim();
    if source.len() > MAX_SOURCE || source.lines().count() > MAX_LINES || source.contains("%%{") {
        return None;
    }
    let header = source
        .lines()
        .map(str::trim_start)
        .find(|line| !line.is_empty() && !line.starts_with("%%"))?
        .split(|c: char| c.is_ascii_whitespace() || c == ';')
        .next()?;
    if !matches!(header, "flowchart" | "graph" | "sequenceDiagram") {
        return None;
    }
    // Bound layout as well as the source, including one-line chains.
    let diagram = std::panic::catch_unwind(|| parse_mermaid_strict(source))
        .ok()?
        .ok()?;
    if diagram.graph.nodes.is_empty()
        || diagram.graph.nodes.len() > 64
        || diagram.graph.edges.len() > 128
    {
        return None;
    }
    std::panic::catch_unwind(|| {
        let opts = RenderOptions::mermaid_default();
        let layout = compute_layout(&diagram.graph, &opts.theme, &opts.layout);
        render_svg(&layout, &opts.theme, &opts.layout)
    })
    .ok()
}
