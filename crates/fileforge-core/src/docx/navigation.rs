//! Stored DOCX outline and bounded body windows.
use super::{budget, invalid, mapped, parse_body, read_input, unique, Block, Relation, W};
use crate::{
    hash::sha256_bytes, ooxml_compat::OmissionLog, xlsx, Diagnostic, Error, Format, Policy, Report,
};
use serde::Serialize;
use std::{collections::BTreeMap, path::Path, time::Instant};
use xlsx::Node;

pub const DEFAULT_OUTLINE_ENTRIES: usize = 32;
pub const MAX_OUTLINE_ENTRIES: usize = 128;
pub const DEFAULT_WINDOW_BLOCKS: usize = 16;
pub const MAX_WINDOW_BLOCKS: usize = 64;
pub const DEFAULT_WINDOW_BYTES: usize = 16 * 1024;
pub const MAX_WINDOW_BYTES: usize = 64 * 1024;
const MAX_HEADING_CHARS: usize = 256;

#[derive(Clone, Copy, Debug)]
pub struct OutlineOptions<'a> {
    pub start_block: usize,
    pub max_entries: usize,
    pub expect_sha256: Option<&'a str>,
}

#[derive(Clone, Copy, Debug)]
pub struct WindowOptions<'a> {
    pub start_block: usize,
    pub max_blocks: usize,
    pub max_output_bytes: usize,
    pub expect_sha256: Option<&'a str>,
}

#[derive(Debug, Serialize)]
pub struct CachedPages {
    pub count: u32,
    pub basis: &'static str,
    pub freshness: &'static str,
}

#[derive(Debug, Serialize)]
pub struct Heading {
    pub block: usize,
    pub level: u8,
    pub text: String,
    pub text_truncated: bool,
}

#[derive(Debug, Serialize)]
pub struct DocumentOutline {
    pub format: &'static str,
    pub unit_kind: &'static str,
    pub block_count: usize,
    pub start_block: usize,
    pub next_block: Option<usize>,
    pub pagination: Option<CachedPages>,
    pub headings: Vec<Heading>,
}

#[derive(Debug, Serialize)]
pub struct IndexedBlock<T = Block> {
    pub block: usize,
    #[serde(flatten)]
    pub content: T,
}

#[derive(Debug, Serialize)]
pub struct DocumentBlocks {
    pub format: &'static str,
    pub unit_kind: &'static str,
    pub block_count: usize,
    pub start_block: usize,
    pub next_block: Option<usize>,
    pub block_payload_bytes: usize,
    pub blocks: Vec<IndexedBlock>,
}

#[derive(Debug, Serialize)]
pub struct OutlineReport {
    #[serde(flatten)]
    pub report: Report,
    pub document_outline: Option<DocumentOutline>,
}

#[derive(Debug, Serialize)]
pub struct BlocksReport {
    #[serde(flatten)]
    pub report: Report,
    pub document_blocks: Option<DocumentBlocks>,
}

struct Style {
    level: Option<u8>,
    base: Option<String>,
}

enum Mode {
    Outline { max_entries: usize },
    Window { max_blocks: usize, max_bytes: usize },
}

pub(super) struct Metadata {
    mode: Mode,
    start: usize,
    block_count: usize,
    block_payload_bytes: usize,
    next_block: Option<usize>,
    pagination: Option<CachedPages>,
    styles: BTreeMap<String, Style>,
    default_style: Option<String>,
    headings: Vec<Heading>,
}

impl Metadata {
    fn new(start: usize, mode: Mode) -> Self {
        Self {
            mode,
            start,
            block_count: 0,
            block_payload_bytes: 2, // Compact JSON array delimiters.
            next_block: None,
            pagination: None,
            styles: BTreeMap::new(),
            default_style: None,
            headings: Vec::new(),
        }
    }

    pub(super) fn read_declarations(
        &mut self,
        roots: &BTreeMap<String, Relation>,
        types: &BTreeMap<String, String>,
        parts: &BTreeMap<String, Vec<u8>>,
        styles: Option<&Node>,
    ) -> Result<(), Error> {
        if matches!(self.mode, Mode::Window { .. }) {
            return Ok(());
        }
        self.pagination = cached_pages(roots, types, parts);
        let Some(styles) = styles else {
            return Ok(());
        };
        for node in &styles.children {
            if !node.is(W, "style") || attr(node, "type") != Some("paragraph") {
                continue;
            }
            let Some(id) = attr(node, "styleId") else {
                continue;
            };
            if matches!(attr(node, "default"), Some("1" | "true" | "on"))
                && self.default_style.replace(id.into()).is_some()
            {
                return Err(invalid());
            }
            let style = Style {
                level: outline_level(unique(node, "pPr")?)?,
                base: unique(node, "basedOn")?
                    .and_then(|n| attr(n, "val"))
                    .map(str::to_owned),
            };
            if self.styles.insert(id.into(), style).is_some() {
                return Err(invalid());
            }
        }
        Ok(())
    }

    pub(super) fn record(
        &mut self,
        index: usize,
        node: &Node,
        block: &Block,
    ) -> Result<bool, Error> {
        self.block_count = index;
        if index < self.start || self.next_block.is_some() {
            return Ok(false);
        }
        let max_entries = match self.mode {
            Mode::Window {
                max_blocks,
                max_bytes,
            } => {
                if index - self.start < max_blocks {
                    let bytes = count_json(index, block)? + usize::from(index != self.start);
                    if self.block_payload_bytes + bytes <= max_bytes {
                        self.block_payload_bytes += bytes;
                        return Ok(true);
                    }
                }
                self.next_block = Some(index);
                return Ok(false);
            }
            Mode::Outline { max_entries } => max_entries,
        };
        let Block::Paragraph { text } = block else {
            return Ok(false);
        };
        let properties = unique(node, "pPr")?;
        let level = match outline_level(properties)? {
            Some(level) => Some(level),
            None => self.style_level(properties)?,
        };
        let Some(level) = level else {
            return Ok(false);
        };
        if level == 9 || text.trim().is_empty() {
            return Ok(false);
        }
        if self.headings.len() == max_entries {
            self.next_block = Some(index);
            return Ok(false);
        }
        let mut chars = text.chars();
        let excerpt = chars.by_ref().take(MAX_HEADING_CHARS).collect();
        self.headings.push(Heading {
            block: index,
            level: level + 1,
            text: excerpt,
            text_truncated: chars.next().is_some(),
        });
        Ok(false)
    }

    fn style_level(&self, properties: Option<&Node>) -> Result<Option<u8>, Error> {
        let mut id = properties
            .and_then(|node| node.children.iter().find(|n| n.is(W, "pStyle")))
            .and_then(|node| attr(node, "val"))
            .or(self.default_style.as_deref());
        // Bound reference traversal even for cyclic or unusually long chains.
        for _ in 0..32 {
            let Some(style) = id.and_then(|name| self.styles.get(name)) else {
                return Ok(None);
            };
            if let Some(level) = style.level {
                return Ok(Some(level));
            }
            id = style.base.as_deref();
        }
        if id.is_some() {
            Err(Error::security(
                "DOCX outline style chain exceeds the traversal budget",
            ))
        } else {
            Ok(None)
        }
    }
}

fn attr<'a>(node: &'a Node, name: &str) -> Option<&'a str> {
    node.attrs.get(&(W.into(), name.into())).map(String::as_str)
}

fn outline_level(properties: Option<&Node>) -> Result<Option<u8>, Error> {
    let Some(properties) = properties else {
        return Ok(None);
    };
    unique(properties, "outlineLvl")?
        .map(|node| {
            attr(node, "val")
                .and_then(|value| value.parse::<u8>().ok())
                .filter(|level| *level <= 9)
                .ok_or_else(invalid)
        })
        .transpose()
}

fn cached_pages(
    roots: &BTreeMap<String, Relation>,
    types: &BTreeMap<String, String>,
    parts: &BTreeMap<String, Vec<u8>>,
) -> Option<CachedPages> {
    const RELATION: &str =
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties";
    const CONTENT_TYPE: &str =
        "application/vnd.openxmlformats-officedocument.extended-properties+xml";
    const PROPS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/extended-properties";
    let mut relations = roots.values().filter(|r| r.kind == RELATION);
    let relation = relations.next()?;
    if relations.next().is_some()
        || relation.mode != "Internal"
        || types.get(&relation.target).map(String::as_str) != Some(CONTENT_TYPE)
    {
        return None;
    }
    let properties = xlsx::part_xml(parts, &relation.target).ok()?;
    if !properties.is(PROPS, "Properties") {
        return None;
    }
    let mut pages = properties
        .children
        .iter()
        .filter(|node| node.is(PROPS, "Pages"));
    let first = pages.next()?;
    if pages.next().is_some() || !first.children.is_empty() || !first.attrs.is_empty() {
        return None;
    }
    let count = first
        .text
        .trim_matches([' ', '\t', '\r', '\n'])
        .parse()
        .ok()
        .filter(|count| *count > 0)?;
    Some(CachedPages {
        count,
        basis: "cached_producer",
        freshness: "unknown",
    })
}

fn invalid_request(message: &str) -> Error {
    Error {
        code: "invalid_arguments",
        message: message.into(),
        exit_code: 2,
    }
}

fn navigate<T>(
    policy: &Policy,
    path: &Path,
    expected_sha256: Option<&str>,
    operation: impl FnOnce(&BTreeMap<String, Vec<u8>>, &mut OmissionLog) -> Result<T, Error>,
) -> (Report, Option<T>) {
    let start = Instant::now();
    let options = policy.ooxml_options();
    let mut report = Report::new(path);
    report.engine = "fileforge-docx-navigation";
    let mut log = OmissionLog::default();
    let result = (|| {
        if expected_sha256.is_some_and(|digest| {
            digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit())
        }) {
            return Err(invalid_request(
                "Expected SHA-256 must be 64 hexadecimal digits",
            ));
        }
        let bytes = read_input(policy.open(path)?, options.max_input_bytes, &mut report)?;
        let digest = sha256_bytes(&bytes);
        if expected_sha256.is_some_and(|expected| !expected.eq_ignore_ascii_case(&digest)) {
            return Err(Error {
                code: "document_source_changed",
                message: "DOCX bytes differ from the expected source revision".into(),
                exit_code: 2,
            });
        }
        let parts = xlsx::decode_parts_with_options(&bytes, &options, &mut log).map_err(mapped)?;
        report.input.sha256 = Some(digest);
        report.input.bytes_hashed = Some(bytes.len() as u64);
        operation(&parts, &mut log)
    })();
    let value = match result {
        Ok(value) => {
            report.input.detected_format = Some(Format::OoxmlWord);
            report.input.evidence = Some("bounded_transitional_docx_body_parse");
            report.fidelity = "stored_body_navigation";
            xlsx::apply_compatibility_losses(&mut report, log, options.compatibility);
            Some(value)
        }
        Err(error) => {
            report.status = "failed";
            report.exit_code = error.exit_code;
            report.diagnostics.push(Diagnostic {
                code: error.code.into(),
                message: error.message,
            });
            report.losses.extend(log.into_diagnostics());
            None
        }
    };
    report.duration_ms = start.elapsed().as_millis();
    (report, value)
}

pub fn outline(policy: &Policy, path: &Path, options: OutlineOptions<'_>) -> OutlineReport {
    let (report, document_outline) = navigate(policy, path, options.expect_sha256, |parts, log| {
        if options.start_block == 0 || !(1..=MAX_OUTLINE_ENTRIES).contains(&options.max_entries) {
            return Err(invalid_request("Invalid DOCX outline block or entry limit"));
        }
        let mut metadata = Metadata::new(
            options.start_block,
            Mode::Outline {
                max_entries: options.max_entries,
            },
        );
        parse_body(
            parts,
            false,
            false,
            None,
            false,
            policy.ooxml_options().compatibility,
            log,
            Some(&mut metadata),
            None,
        )?;
        if options.start_block > metadata.block_count.max(1) {
            return Err(invalid_request(
                "DOCX starting block is outside the document body",
            ));
        }
        Ok(DocumentOutline {
            format: "docx",
            unit_kind: "body_block",
            block_count: metadata.block_count,
            start_block: options.start_block,
            next_block: metadata.next_block,
            pagination: metadata.pagination,
            headings: metadata.headings,
        })
    });
    OutlineReport {
        report,
        document_outline,
    }
}

pub fn blocks(policy: &Policy, path: &Path, options: WindowOptions<'_>) -> BlocksReport {
    let (report, document_blocks) = navigate(policy, path, options.expect_sha256, |parts, log| {
        if options.start_block == 0
            || !(1..=MAX_WINDOW_BLOCKS).contains(&options.max_blocks)
            || !(2..=MAX_WINDOW_BYTES).contains(&options.max_output_bytes)
        {
            return Err(invalid_request(
                "Invalid DOCX block window or output byte limit",
            ));
        }
        let mut metadata = Metadata::new(
            options.start_block,
            Mode::Window {
                max_blocks: options.max_blocks,
                max_bytes: options.max_output_bytes,
            },
        );
        let document = parse_body(
            parts,
            false,
            false,
            None,
            false,
            policy.ooxml_options().compatibility,
            log,
            Some(&mut metadata),
            None,
        )?;
        if options.start_block > metadata.block_count.max(1) {
            return Err(invalid_request(
                "DOCX starting block is outside the document body",
            ));
        }
        if document.blocks.is_empty() && metadata.next_block.is_some() {
            return Err(Error::security(
                "First DOCX block exceeds the serialized output budget",
            ));
        }
        Ok(DocumentBlocks {
            format: "docx",
            unit_kind: "body_block",
            block_count: metadata.block_count,
            start_block: options.start_block,
            next_block: metadata.next_block,
            block_payload_bytes: metadata.block_payload_bytes,
            blocks: document
                .blocks
                .into_iter()
                .enumerate()
                .map(|(offset, content)| IndexedBlock {
                    block: options.start_block + offset,
                    content,
                })
                .collect(),
        })
    });
    BlocksReport {
        report,
        document_blocks,
    }
}

fn count_json(index: usize, block: &Block) -> Result<usize, Error> {
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    serde_json::to_writer(
        &mut count,
        &IndexedBlock {
            block: index,
            content: block,
        },
    )
    .map_err(|_| budget())?;
    Ok(count.0)
}
