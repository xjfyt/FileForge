//! Directory-level XLSX and PPTX facts, without extracting worksheet or slide bodies.
use crate::{
    container,
    ooxml_compat::{OmissionLog, OoxmlCompatibility, MAX_COMPAT_INPUT_BYTES},
    pptx, xlsx, Diagnostic, Error, Format, Policy, Report,
};
use serde::Serialize;
use std::{
    io::{Read, Seek, SeekFrom},
    path::Path,
    time::Instant,
};

pub const MAX_REPORT_BYTES: usize = 128 * 1024;
pub const MAX_METADATA_PART_BYTES: usize = xlsx::MAX_PART_BYTES;
pub const MAX_METADATA_DECODED_BYTES: usize = xlsx::MAX_DECODED_BYTES;
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

#[derive(Clone, Copy, Debug)]
pub enum Source {
    Pptx,
    Xlsx,
}

impl Source {
    fn family(self) -> Format {
        match self {
            Self::Pptx => Format::OoxmlPresentation,
            Self::Xlsx => Format::OoxmlSpreadsheet,
        }
    }

    fn main(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Pptx => (
                "ppt/presentation.xml",
                "ppt/_rels/presentation.xml.rels",
                "ppt",
            ),
            Self::Xlsx => ("xl/workbook.xml", "xl/_rels/workbook.xml.rels", "xl"),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Slide {
    pub index: usize,
    pub id: u32,
    pub hidden: bool,
}

#[derive(Debug, Serialize)]
pub struct Sheet {
    pub index: usize,
    pub id: u32,
    pub name: String,
    pub visibility: String,
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum Entries {
    Presentation { slides: Vec<Slide> },
    Workbook { sheets: Vec<Sheet> },
}

#[derive(Debug, Serialize)]
pub struct Inventory {
    pub format: &'static str,
    pub unit_kind: &'static str,
    pub unit_count: usize,
    #[serde(flatten)]
    pub entries: Entries,
    /// Present only for an explicit XLSX defined-name inventory request.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub defined_names: Option<Vec<xlsx::DefinedName>>,
    pub coverage: &'static str,
    pub checked_payloads: usize,
    pub decoded_payload_bytes: usize,
    pub source_bytes_read: u64,
}

#[derive(Debug, Serialize)]
pub struct InventoryReport {
    #[serde(flatten)]
    pub report: Report,
    pub office_inventory: Option<Inventory>,
}

fn invalid(message: &str) -> Error {
    Error {
        code: "invalid_office_inventory",
        message: message.into(),
        exit_code: 2,
    }
}

fn unsupported(message: &str) -> Error {
    Error {
        code: "unsupported_office_inventory",
        message: message.into(),
        exit_code: 3,
    }
}

fn budget() -> Error {
    Error::security("Office inventory exceeded a metadata, report or source byte budget")
}

struct Counted<R> {
    inner: R,
    bytes_read: u64,
}

impl<R: Read> Read for Counted<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let count = self.inner.read(buf)?;
        self.bytes_read = self.bytes_read.saturating_add(count as u64);
        Ok(count)
    }
}

impl<R: Seek> Seek for Counted<R> {
    fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(position)
    }
}

struct Package<R> {
    zip: zip::ZipArchive<Counted<R>>,
    decoded: usize,
    checked: usize,
}

impl<R: Read + Seek> Package<R> {
    fn payload(&mut self, name: &str) -> Result<Vec<u8>, Error> {
        let zip_error = |_| invalid("Missing or malformed inventory ZIP entry");
        let index = self
            .zip
            .index_for_name(name)
            .ok_or_else(|| invalid("Missing inventory ZIP entry"))?;
        let mut entry = self.zip.by_index_raw(index).map_err(zip_error)?;
        let limit = MAX_METADATA_PART_BYTES.min(MAX_METADATA_DECODED_BYTES - self.decoded);
        if entry.size() > limit as u64 || entry.compressed_size() > MAX_METADATA_PART_BYTES as u64 {
            return Err(budget());
        }
        let mut raw = Vec::new();
        let packed_bytes = entry.compressed_size();
        (&mut entry)
            .take(packed_bytes + 1)
            .read_to_end(&mut raw)
            .map_err(Error::io)?;
        if raw.len() as u64 != packed_bytes {
            return Err(invalid("Truncated inventory ZIP entry"));
        }
        let decoded = match entry.compression() {
            zip::CompressionMethod::Stored => raw,
            zip::CompressionMethod::Deflated => xlsx::inflate(&raw, limit)?,
            _ => return Err(invalid("Unsupported compression in inventory ZIP entry")),
        };
        if decoded.len() as u64 != entry.size() || crc32fast::hash(&decoded) != entry.crc32() {
            return Err(invalid("Inventory ZIP entry length or CRC mismatch"));
        }
        self.checked += 1;
        self.decoded += decoded.len();
        Ok(decoded)
    }

    fn xml(&mut self, name: &str) -> Result<xlsx::Node, Error> {
        xlsx::xml(&self.payload(name)?)
    }

    fn relations(
        &mut self,
        name: &str,
        base: &str,
        compat: OoxmlCompatibility,
        log: &mut OmissionLog,
    ) -> Result<std::collections::BTreeMap<String, xlsx::Relation>, Error> {
        let xml = self.xml(name)?;
        xlsx::relationships_with_targets(
            &xml,
            base,
            |target| self.zip.index_for_name(target).is_some(),
            compat,
            log,
        )
    }
}

fn inspect_reader<R: Read + Seek>(
    input: R,
    size: u64,
    source: Source,
    include_defined_names: bool,
    compat: OoxmlCompatibility,
    log: &mut OmissionLog,
    report: &mut Report,
) -> Result<Inventory, Error> {
    let mut input = Counted {
        inner: input,
        bytes_read: 0,
    };
    let mut magic = [0u8; 4];
    if size < magic.len() as u64 {
        return Err(unsupported(
            "Input does not begin with a ZIP local file header",
        ));
    }
    input.read_exact(&mut magic).map_err(Error::io)?;
    report.input.bytes_probed = magic.len();
    if !magic.starts_with(b"PK\x03\x04") {
        return Err(unsupported(
            "Input does not begin with a ZIP local file header",
        ));
    }
    let detected = container::inspect(&mut input, size, &mut report.input.bytes_probed)?;
    report.input.detected_format = Some(detected);
    report.input.evidence = Some("zip_directory_and_local_headers");
    if detected != source.family() {
        return Err(unsupported(
            "Input is not the requested OOXML package family",
        ));
    }
    let zip = zip::ZipArchive::new(input).map_err(|_| invalid("Malformed OOXML ZIP directory"))?;
    if zip.offset() != 0 {
        return Err(invalid(
            "Inventory ZIP directory does not start at the admitted package offset",
        ));
    }
    if zip.file_names().any(|name| {
        name.rsplit('/')
            .next()
            .is_some_and(|part| part.eq_ignore_ascii_case("vbaproject.bin"))
    }) {
        return Err(unsupported("Macro-enabled packages are unsupported"));
    }
    let mut package = Package {
        zip,
        decoded: 0,
        checked: 0,
    };
    let types = xlsx::content_types(&package.xml("[Content_Types].xml")?)?;
    let roots = package.relations("_rels/.rels", "", compat, log)?;
    let main_kind = format!("{REL}/officeDocument");
    let mut office = roots.values().filter(|entry| entry.kind == main_kind);
    let (main, rels, base) = source.main();
    if office.next().map(|entry| entry.target.as_str()) != Some(main) || office.next().is_some() {
        return Err(invalid(
            "Missing, ambiguous or unsupported main Office relationship",
        ));
    }
    let expected_type = match source {
        Source::Pptx => pptx::MAIN_TYPE,
        Source::Xlsx => xlsx::BOOK_TYPE,
    };
    if types.get(main).map(String::as_str) != Some(expected_type) {
        return Err(unsupported(
            "Only Transitional, non-macro PPTX and XLSX are supported",
        ));
    }
    let root = package.xml(main)?;
    let relations = package.relations(rels, base, compat, log)?;
    let (format, unit_kind, unit_count, entries) = match source {
        Source::Pptx => {
            let slide_kind = format!("{REL}/slide");
            let ordered = pptx::slide_entries(&root, &types, |id| {
                relations
                    .get(id)
                    .filter(|entry| entry.kind == slide_kind)
                    .map(|entry| entry.target.as_str())
                    .ok_or_else(|| invalid("Missing or incorrect slide relationship"))
            })?;
            let mut slides = Vec::with_capacity(ordered.len());
            for (i, (id, target)) in ordered.into_iter().enumerate() {
                let data = package.payload(target)?;
                let hidden = pptx::slide_hidden(&xlsx::xml_root(&data)?)?;
                slides.push(Slide {
                    index: i + 1,
                    id,
                    hidden,
                });
            }
            (
                "pptx",
                "slide",
                slides.len(),
                Entries::Presentation { slides },
            )
        }
        Source::Xlsx => {
            let sheets: Vec<_> = xlsx::sheet_entries(&root, &types, &relations)?
                .into_iter()
                .enumerate()
                .map(|(i, entry)| Sheet {
                    index: i + 1,
                    id: entry.id,
                    name: entry.name,
                    visibility: entry.visibility.into(),
                })
                .collect();
            ("xlsx", "sheet", sheets.len(), Entries::Workbook { sheets })
        }
    };
    let defined_names = include_defined_names
        .then(|| xlsx::defined_names(&root, unit_count))
        .transpose()?;
    Ok(Inventory {
        format,
        unit_kind,
        unit_count,
        entries,
        defined_names,
        coverage: "directory_and_selected_payloads",
        checked_payloads: package.checked,
        decoded_payload_bytes: package.decoded,
        source_bytes_read: package.zip.into_inner().bytes_read,
    })
}

/// Inventory an admitted input using one handle and bounded, selective package reads.
pub fn inspect(policy: &Policy, path: &Path, source: Source) -> InventoryReport {
    inspect_impl(policy, path, source, false)
}

/// Inventory XLSX sheets and explicitly return stored defined-name metadata.
pub fn inspect_xlsx_with_defined_names(policy: &Policy, path: &Path) -> InventoryReport {
    inspect_impl(policy, path, Source::Xlsx, true)
}

fn inspect_impl(
    policy: &Policy,
    path: &Path,
    source: Source,
    include_defined_names: bool,
) -> InventoryReport {
    let start = Instant::now();
    let mut report = Report::new(path);
    report.engine = "fileforge-office-inventory";
    let compat = policy.ooxml_options().compatibility;
    let mut log = OmissionLog::default();
    let result = (|| {
        let file = policy.open(path)?;
        let size = file.metadata().map_err(Error::io)?.len();
        report.input.size_bytes = Some(size);
        if size > policy.max_bytes.min(MAX_COMPAT_INPUT_BYTES) {
            return Err(budget());
        }
        let value = inspect_reader(
            file,
            size,
            source,
            include_defined_names,
            compat,
            &mut log,
            &mut report,
        )?;
        Ok(value)
    })();
    let office_inventory = match result {
        Ok(value) => {
            report.fidelity = if include_defined_names {
                "stored_office_directory_and_defined_names"
            } else {
                "stored_office_directory_only"
            };
            report.input.evidence = Some("office_directory_and_selected_zip_payloads");
            report.notices.push(Diagnostic {
                code: "office_inventory_scope".into(),
                message: "Inventory checks the package directory and selected part payloads. Worksheet cells, slide descendants and unrelated payloads or relationships are not validated; inventory success does not establish that extraction or rendering will succeed.".into(),
            });
            Some(value)
        }
        Err(error) => {
            report.status = "failed";
            report.exit_code = error.exit_code;
            report.diagnostics.push(Diagnostic {
                code: error.code.into(),
                message: error.message,
            });
            None
        }
    };
    xlsx::apply_compatibility_losses(&mut report, log, compat);
    report.duration_ms = start.elapsed().as_millis();
    InventoryReport {
        report,
        office_inventory,
    }
}
