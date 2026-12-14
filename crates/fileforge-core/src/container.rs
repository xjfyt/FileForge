//! Conservative ZIP metadata inspection and bounded Office type admission.
use crate::{Error, Format};
use std::collections::HashSet;
use std::io::{Cursor, Read, Seek, SeekFrom};

const MAX_DIRECTORY: u64 = 1024 * 1024;
const MAX_ENTRIES: usize = 4096;
const MAX_READ: usize = 4 * 1024 * 1024;
const MAX_EXPANDED: u64 = 256 * 1024 * 1024;
pub(crate) const MAX_ENTRY_COMPRESSION_RATIO: u64 = 1000;

/// Identify an admitted OOXML or OpenDocument package for external rendering.
/// Checks ZIP metadata and type declarations without parsing the document body.
pub fn standard_office_package(data: &[u8]) -> Result<Option<&'static str>, Error> {
    let family = inspect(&mut Cursor::new(data), data.len() as u64, &mut 0)?;
    let (format, main_part, main_type) = match family {
        Format::OoxmlWord => ("docx", "word/document.xml", crate::docx::DOC_TYPE),
        Format::OoxmlSpreadsheet => ("xlsx", "xl/workbook.xml", crate::xlsx::BOOK_TYPE),
        Format::OoxmlPresentation => ("pptx", "ppt/presentation.xml", crate::pptx::MAIN_TYPE),
        Format::Odf => return odf_package(data),
        _ => return Ok(None),
    };
    let mut archive = zip::ZipArchive::new(Cursor::new(data)).map_err(|_| invalid_manifest())?;
    if archive
        .file_names()
        .any(|name| name.to_ascii_lowercase().ends_with("vbaproject.bin"))
    {
        return Ok(None);
    }
    let manifest = read_declaration(&mut archive, "[Content_Types].xml", 1024 * 1024)?;
    let node = crate::xlsx::xml(&manifest).map_err(|_| invalid_manifest())?;
    let types = match crate::xlsx::content_types(&node) {
        Ok(types) => types,
        Err(err) if err.exit_code == 3 => return Ok(None),
        Err(_) => return Err(invalid_manifest()),
    };
    Ok((types.get(main_part).map(String::as_str) == Some(main_type)).then_some(format))
}

fn invalid_manifest() -> Error {
    Error {
        code: "invalid_office_manifest",
        message: "Expected a valid Office type declaration within its byte limit".into(),
        exit_code: 2,
    }
}

pub(crate) fn read_declaration(
    archive: &mut zip::ZipArchive<Cursor<&[u8]>>,
    name: &str,
    limit: u64,
) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    archive
        .by_name(name)
        .map_err(|_| invalid_manifest())?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid_manifest())?;
    if bytes.len() as u64 > limit {
        return Err(invalid_manifest());
    }
    Ok(bytes)
}

fn odf_package(data: &[u8]) -> Result<Option<&'static str>, Error> {
    const NS: &str = "urn:oasis:names:tc:opendocument:xmlns:manifest:1.0";
    let mut archive = zip::ZipArchive::new(Cursor::new(data)).map_err(|_| invalid_manifest())?;
    let mimetype = read_declaration(&mut archive, "mimetype", 128)?;
    let format = match mimetype.as_slice() {
        b"application/vnd.oasis.opendocument.text" => "odt",
        b"application/vnd.oasis.opendocument.spreadsheet" => "ods",
        b"application/vnd.oasis.opendocument.presentation" => "odp",
        _ => return Ok(None),
    };
    let manifest = read_declaration(&mut archive, "META-INF/manifest.xml", 1024 * 1024)?;
    let node = crate::xlsx::xml(&manifest).map_err(|_| invalid_manifest())?;
    if !node.is(NS, "manifest") {
        return Err(invalid_manifest());
    }
    let mut root_type = None;
    for entry in &node.children {
        if entry
            .children
            .iter()
            .any(|node| node.is(NS, "encryption-data"))
        {
            return Err(Error {
                code: "encrypted_document",
                message: "Encrypted OpenDocument packages cannot be rendered".into(),
                exit_code: 3,
            });
        }
        if entry.is(NS, "file-entry")
            && entry
                .attrs
                .get(&(NS.into(), "full-path".into()))
                .map(String::as_str)
                == Some("/")
        {
            if root_type.is_some() {
                return Err(invalid_manifest());
            }
            root_type = Some(
                entry
                    .attrs
                    .get(&(NS.into(), "media-type".into()))
                    .ok_or_else(invalid_manifest)?,
            );
        }
    }
    if root_type.map(|value| value.as_bytes()) != Some(mimetype.as_slice()) {
        return Err(invalid_manifest());
    }
    if archive.file_names().any(|name| {
        name.split('/')
            .any(|part| part.eq_ignore_ascii_case("Basic") || part.eq_ignore_ascii_case("Scripts"))
    }) {
        return Ok(None);
    }
    Ok(Some(format))
}

fn rejected() -> Error {
    Error::security(
        "ZIP metadata is malformed, ambiguous, unsupported, or exceeds inspection limits",
    )
}
fn u16_at(b: &[u8], p: usize) -> u16 {
    u16::from_le_bytes([b[p], b[p + 1]])
}
fn u32_at(b: &[u8], p: usize) -> u32 {
    u32::from_le_bytes([b[p], b[p + 1], b[p + 2], b[p + 3]])
}
fn read_at<R: Read + Seek>(
    reader: &mut R,
    size: u64,
    offset: u64,
    length: usize,
    read: &mut usize,
) -> Result<Vec<u8>, Error> {
    if offset
        .checked_add(length as u64)
        .is_none_or(|end| end > size)
        || read
            .checked_add(length)
            .is_none_or(|total| total > MAX_READ)
    {
        return Err(rejected());
    }
    reader.seek(SeekFrom::Start(offset)).map_err(Error::io)?;
    let mut bytes = vec![0; length];
    reader.read_exact(&mut bytes).map_err(Error::io)?;
    *read += length;
    Ok(bytes)
}

fn check_extra(mut extra: &[u8]) -> Result<(), Error> {
    while !extra.is_empty() {
        // ZIP64, extended language encoding and Unicode-name extras can
        // change the size/addressing or filename interpretation. Never accept a second entry identity.
        if extra.len() < 4 || matches!(u16_at(extra, 0), 1 | 0x0008 | 0x554e | 0x7075) {
            return Err(rejected());
        }
        let length = u16_at(extra, 2) as usize;
        extra = extra.get(4 + length..).ok_or_else(rejected)?;
    }
    Ok(())
}

pub(crate) fn inspect<R: Read + Seek>(
    reader: &mut R,
    size: u64,
    read: &mut usize,
) -> Result<Format, Error> {
    let tail_len = size.min(65535 + 22) as usize;
    let tail = read_at(reader, size, size - tail_len as u64, tail_len, read)?;
    let candidates: Vec<_> = (0..tail.len().saturating_sub(21))
        .filter(|&p| {
            tail[p..].starts_with(b"PK\x05\x06")
                && p + 22 + u16_at(&tail, p + 20) as usize == tail.len()
        })
        .collect();
    if candidates.len() != 1 {
        return Err(rejected());
    }
    let p = candidates[0];
    let end_offset = size - tail_len as u64 + p as u64;
    let e = &tail[p..];
    let count = u16_at(e, 10) as usize;
    let directory_size = u32_at(e, 12) as u64;
    let directory_offset = u32_at(e, 16) as u64;
    if u16_at(e, 4) != 0
        || u16_at(e, 6) != 0
        || u16_at(e, 8) as usize != count
        || count > MAX_ENTRIES
        || directory_size > MAX_DIRECTORY
        || directory_offset + directory_size != end_offset
        || (count == 0 && (directory_size != 0 || directory_offset != 0))
    {
        return Err(rejected());
    }
    let directory = read_at(
        reader,
        size,
        directory_offset,
        directory_size as usize,
        read,
    )?;
    let mut cursor = 0;
    let mut names = HashSet::new();
    let mut ranges = Vec::new();
    let mut expanded = 0u64;
    for _ in 0..count {
        let header = directory.get(cursor..cursor + 46).ok_or_else(rejected)?;
        if !header.starts_with(b"PK\x01\x02") {
            return Err(rejected());
        }
        let flags = u16_at(header, 8);
        let method = u16_at(header, 10);
        let compressed = u32_at(header, 20) as u64;
        let uncompressed = u32_at(header, 24) as u64;
        let name_len = u16_at(header, 28) as usize;
        let extra_len = u16_at(header, 30) as usize;
        let comment_len = u16_at(header, 32) as usize;
        let offset = u32_at(header, 42) as u64;
        expanded += uncompressed;
        // Permit UTF-8 names, deflate options and standard data descriptors.
        // Encryption, split archives and ZIP64 still fail closed.
        if flags & !0x080e != 0
            || !matches!(method, 0 | 8)
            || (method == 0 && (flags & 6 != 0 || compressed != uncompressed))
            || u16_at(header, 34) != 0
            || [compressed, uncompressed, offset].contains(&(u32::MAX as u64))
            || expanded > MAX_EXPANDED
            || uncompressed > compressed.saturating_mul(MAX_ENTRY_COMPRESSION_RATIO)
            || name_len == 0
        {
            return Err(rejected());
        }
        let name = directory
            .get(cursor + 46..cursor + 46 + name_len)
            .ok_or_else(rejected)?;
        let name_text = std::str::from_utf8(name).map_err(|_| rejected())?;
        if name_text.starts_with('/')
            || name_text.contains(['\\', ':', '\0'])
            || name_text.split('/').any(|part| part == "." || part == "..")
            || !names.insert(name_text.to_owned())
        {
            return Err(rejected());
        }
        check_extra(
            directory
                .get(cursor + 46 + name_len..cursor + 46 + name_len + extra_len)
                .ok_or_else(rejected)?,
        )?;
        cursor += 46 + name_len + extra_len + comment_len;
        if cursor > directory.len() {
            return Err(rejected());
        }
        let local = read_at(reader, size, offset, 30, read)?;
        if !local.starts_with(b"PK\x03\x04")
            || u16_at(&local, 6) != flags
            || u16_at(&local, 8) != method
            || u16_at(&local, 26) as usize != name_len
        {
            return Err(rejected());
        }
        let descriptor = flags & 8 != 0;
        if descriptor {
            // Streaming writers leave these zero; a writer may also populate
            // a matching field. Conflicting nonzero values are never accepted.
            for (local_pos, central_pos) in [(14, 16), (18, 20), (22, 24)] {
                let value = u32_at(&local, local_pos);
                if value != 0 && value != u32_at(header, central_pos) {
                    return Err(rejected());
                }
            }
        } else if local[14..26] != header[16..28] {
            return Err(rejected());
        }
        let local_name = read_at(reader, size, offset + 30, name_len, read)?;
        let local_extra = read_at(
            reader,
            size,
            offset + 30 + name_len as u64,
            u16_at(&local, 28) as usize,
            read,
        )?;
        check_extra(&local_extra)?;
        let end = offset + 30 + name_len as u64 + u16_at(&local, 28) as u64 + compressed;
        if local_name != name || end > directory_offset {
            return Err(rejected());
        }
        let expected: [u8; 12] = header[16..28].try_into().map_err(|_| rejected())?;
        ranges.push((offset, end, descriptor.then_some(expected)));
    }
    if cursor != directory.len() {
        return Err(rejected());
    }
    ranges.sort_unstable_by_key(|record| record.0);
    // The next local record (or central directory) fixes the descriptor's
    // exact length. Never scan payload bytes or guess from a CRC that happens
    // to equal the optional descriptor signature.
    let mut previous = 0;
    for (index, (start, payload_end, expected)) in ranges.iter().enumerate() {
        if *start != previous {
            return Err(rejected());
        }
        let boundary = ranges.get(index + 1).map_or(directory_offset, |r| r.0);
        let gap = boundary.checked_sub(*payload_end).ok_or_else(rejected)?;
        if let Some(expected) = expected {
            if !matches!(gap, 12 | 16) {
                return Err(rejected());
            }
            let descriptor = read_at(reader, size, *payload_end, gap as usize, read)?;
            let fields = if gap == 16 {
                if !descriptor.starts_with(b"PK\x07\x08") {
                    return Err(rejected());
                }
                &descriptor[4..]
            } else {
                &descriptor[..]
            };
            if fields != expected {
                return Err(rejected());
            }
        } else if gap != 0 {
            return Err(rejected());
        }
        previous = boundary;
    }
    if previous != directory_offset {
        return Err(rejected());
    }
    // OpenDocument and EPUB packages are ZIP containers too, and both declare
    // themselves with well-known entry names, so they are settled before the
    // OOXML families are considered.
    if names.contains("META-INF/container.xml") {
        return Ok(Format::Epub);
    }
    if names.contains("mimetype") && names.contains("content.xml") {
        return Ok(Format::Odf);
    }
    let families = [
        ("word/document.xml", Format::OoxmlWord),
        ("xl/workbook.xml", Format::OoxmlSpreadsheet),
        ("ppt/presentation.xml", Format::OoxmlPresentation),
    ];
    let found: Vec<_> = families
        .iter()
        .filter(|(name, _)| names.contains(*name))
        .collect();
    if found.len() > 1 {
        return Err(rejected());
    }
    if names.contains("[Content_Types].xml") && names.contains("_rels/.rels") {
        if let Some((_, format)) = found.first() {
            return Ok(*format);
        }
    }
    Ok(Format::Zip)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn put16(b: &mut [u8], p: usize, n: u16) {
        b[p..p + 2].copy_from_slice(&n.to_le_bytes());
    }
    fn put32(b: &mut [u8], p: usize, n: u32) {
        b[p..p + 4].copy_from_slice(&n.to_le_bytes());
    }
    // Metadata-only fixtures deliberately do not assert payload validity.
    fn archive(names: &[&str]) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut directory = Vec::new();
        for name in names {
            let offset = bytes.len();
            let mut local = vec![0u8; 30];
            local[..4].copy_from_slice(b"PK\x03\x04");
            put16(&mut local, 26, name.len() as u16);
            bytes.extend(local);
            bytes.extend(name.as_bytes());
            let mut central = vec![0u8; 46];
            central[..4].copy_from_slice(b"PK\x01\x02");
            put16(&mut central, 28, name.len() as u16);
            put32(&mut central, 42, offset as u32);
            directory.extend(central);
            directory.extend(name.as_bytes());
        }
        let mut end = vec![0; 22];
        end[..4].copy_from_slice(b"PK\x05\x06");
        put16(&mut end, 8, names.len() as u16);
        put16(&mut end, 10, names.len() as u16);
        put32(&mut end, 12, directory.len() as u32);
        put32(&mut end, 16, bytes.len() as u32);
        bytes.extend(directory);
        bytes.extend(end);
        bytes
    }
    fn probe(bytes: Vec<u8>) -> Result<Format, Error> {
        let len = bytes.len() as u64;
        inspect(&mut Cursor::new(bytes), len, &mut 0)
    }
    fn directory_offset(bytes: &[u8]) -> usize {
        u32_at(bytes, bytes.len() - 6) as usize
    }
    #[test]
    fn generic_and_empty_zip() {
        assert_eq!(probe(archive(&[])).unwrap(), Format::Zip);
        assert_eq!(probe(archive(&["example.docx"])).unwrap(), Format::Zip);
        assert_eq!(probe(archive(&["word/document.xml"])).unwrap(), Format::Zip);
    }

    #[test]
    fn rendering_admission_checks_declared_type_beyond_family_detection() {
        let valid = include_bytes!("../tests/fixtures/python-docx-inline-pictures.docx");
        assert_eq!(standard_office_package(valid).unwrap(), Some("docx"));
        let macro_enabled = crate::testzip::package(&[
            ("[Content_Types].xml", br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/word/document.xml" ContentType="application/vnd.ms-word.document.macroEnabled.main+xml"/></Types>"#),
            ("_rels/.rels", b""),
            ("word/document.xml", b""),
        ]);
        assert_eq!(probe(macro_enabled.clone()).unwrap(), Format::OoxmlWord);
        assert_eq!(standard_office_package(&macro_enabled).unwrap(), None);
        let empty_manifest = archive(&["[Content_Types].xml", "_rels/.rels", "word/document.xml"]);
        assert_eq!(
            standard_office_package(&empty_manifest).unwrap_err().code,
            "invalid_office_manifest"
        );
        let valid_xlsx = include_bytes!("../../fileforge-mcp/tests/fixtures/ordinary.xlsx");
        assert_eq!(standard_office_package(valid_xlsx).unwrap(), Some("xlsx"));
    }

    #[test]
    fn rendering_admits_declared_odf_and_rejects_encryption() {
        let mimetype = "application/vnd.oasis.opendocument.spreadsheet";
        let archive = |mimetype: &str, encryption: &str| {
            let manifest = format!(
                r#"<manifest xmlns="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" xmlns:m="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0">
                <file-entry m:full-path="/" m:media-type="{mimetype}"/>
                <file-entry m:full-path="content.xml" m:media-type="text/xml">{encryption}</file-entry>
                </manifest>"#
            );
            crate::testzip::package(&[
                (
                    "mimetype",
                    b"application/vnd.oasis.opendocument.spreadsheet",
                ),
                ("content.xml", b"body is parsed by the renderer"),
                ("META-INF/manifest.xml", manifest.as_bytes()),
            ])
        };
        assert_eq!(
            standard_office_package(&archive(mimetype, "")).unwrap(),
            Some("ods")
        );
        assert_eq!(
            standard_office_package(&archive(mimetype, "<encryption-data/>"))
                .unwrap_err()
                .code,
            "encrypted_document"
        );
        assert_eq!(
            standard_office_package(&archive("text/plain", ""))
                .unwrap_err()
                .code,
            "invalid_office_manifest"
        );
    }
    #[test]
    fn open_document_and_epub_packages_are_recognized() {
        assert_eq!(
            probe(archive(&[
                "mimetype",
                "content.xml",
                "META-INF/manifest.xml",
                "styles.xml"
            ]))
            .unwrap(),
            Format::Odf
        );
        assert_eq!(
            probe(archive(&[
                "mimetype",
                "META-INF/container.xml",
                "OEBPS/content.opf"
            ]))
            .unwrap(),
            Format::Epub
        );
    }

    #[test]
    fn office_families_need_package_markers_not_filename() {
        for (part, expected) in [
            ("word/document.xml", Format::OoxmlWord),
            ("xl/workbook.xml", Format::OoxmlSpreadsheet),
            ("ppt/presentation.xml", Format::OoxmlPresentation),
        ] {
            assert_eq!(
                probe(archive(&["[Content_Types].xml", "_rels/.rels", part])).unwrap(),
                expected
            );
        }
    }
    #[test]
    fn rejects_ambiguous_and_duplicate_entries() {
        for names in [
            vec!["word/document.xml", "xl/workbook.xml"],
            vec!["same", "same"],
        ] {
            assert_eq!(probe(archive(&names)).unwrap_err().exit_code, 4);
        }
    }
    #[test]
    fn rejects_inconsistent_local_names_and_sizes() {
        let mut bytes = archive(&["hello"]);
        bytes[30] = b'x';
        assert!(probe(bytes).is_err());
        let mut bytes = archive(&["hello"]);
        bytes[18] = 1;
        assert!(probe(bytes).is_err());
    }
    #[test]
    fn rejects_encryption_inconsistent_flags_zip64_and_split_archives() {
        for flag in [1, 8, 64] {
            let mut bytes = archive(&["hello"]);
            let d = directory_offset(&bytes);
            put16(&mut bytes, d + 8, flag);
            assert!(probe(bytes).is_err());
        }
        let mut bytes = archive(&["hello"]);
        let d = directory_offset(&bytes);
        put32(&mut bytes, d + 24, u32::MAX);
        assert!(probe(bytes).is_err());
        let mut bytes = archive(&["hello"]);
        let p = bytes.len() - 18;
        put16(&mut bytes, p, 1);
        assert!(probe(bytes).is_err());
        for id in [1u16, 0x0008, 0x554e, 0x7075] {
            let mut extra = id.to_le_bytes().to_vec();
            extra.extend([0, 0]);
            assert!(check_extra(&extra).is_err());
        }
        assert!(check_extra(&[2, 0, 9, 0]).is_err());
    }
    #[test]
    fn rejects_unicode_path_overrides_in_either_header() {
        let name = b"hello";
        // Info-ZIP Unicode Path version 1, with the correct CRC-32 of the
        // original name. This is a valid override, not a malformed extra.
        let mut crc = !0u32;
        for byte in name {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb88320 & (0u32.wrapping_sub(crc & 1)));
            }
        }
        for replacement in ["../evil", "word/document.xml", "hello"] {
            for local in [true, false] {
                let mut extra = vec![0x75, 0x70];
                extra.extend(((5 + replacement.len()) as u16).to_le_bytes());
                extra.push(1);
                extra.extend((!crc).to_le_bytes());
                extra.extend(replacement.as_bytes());
                let mut bytes = archive(&["hello"]);
                let d = directory_offset(&bytes);
                let old_directory_size = u32_at(&bytes, bytes.len() - 10);
                let insertion = if local {
                    30 + name.len()
                } else {
                    d + 46 + name.len()
                };
                let length_field = if local { 28 } else { d + 30 };
                put16(&mut bytes, length_field, extra.len() as u16);
                bytes.splice(insertion..insertion, extra.iter().copied());
                let end = bytes.len() - 22;
                if local {
                    put32(&mut bytes, end + 16, (d + extra.len()) as u32);
                } else {
                    put32(
                        &mut bytes,
                        end + 12,
                        old_directory_size + extra.len() as u32,
                    );
                }
                assert!(
                    probe(bytes).is_err(),
                    "accepted local={local} override={replacement}"
                );
            }
        }
    }
    #[test]
    fn rejects_declared_bombs_entry_and_directory_budgets() {
        let mut bytes = archive(&["hello"]);
        let d = directory_offset(&bytes);
        put16(&mut bytes, d + 10, 8);
        put32(&mut bytes, d + 20, 1);
        put32(&mut bytes, d + 24, 1_000_000);
        assert!(probe(bytes).is_err());
        let mut bytes = archive(&[]);
        put16(&mut bytes, 8, 4097);
        put16(&mut bytes, 10, 4097);
        assert!(probe(bytes).is_err());
        let mut bytes = archive(&[]);
        put32(&mut bytes, 12, MAX_DIRECTORY as u32 + 1);
        assert!(probe(bytes).is_err());
    }
    #[test]
    fn rejects_unsafe_names_and_truncation() {
        for name in ["../a", "/a", "a\\b", "C:a", "a/./b", "a\0b"] {
            assert!(probe(archive(&[name])).is_err());
        }
        let bytes = archive(&["hello"]);
        for len in 0..bytes.len() {
            assert!(probe(bytes[..len].to_vec()).is_err());
        }
    }
    #[test]
    fn actual_io_budget_includes_prefix_and_large_local_extras() {
        struct CountingReader {
            inner: Cursor<Vec<u8>>,
            actual: usize,
        }
        impl Read for CountingReader {
            fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
                let count = self.inner.read(out)?;
                self.actual += count;
                Ok(count)
            }
        }
        impl Seek for CountingReader {
            fn seek(&mut self, from: SeekFrom) -> std::io::Result<u64> {
                self.inner.seek(from)
            }
        }
        for count in [30, 80] {
            let mut bytes = Vec::new();
            let mut directory = Vec::new();
            for index in 0..count {
                let name = format!("entry-{index}");
                let single = archive(&[&name]);
                let d = directory_offset(&single);
                let mut local = single[..d].to_vec();
                put16(&mut local, 28, 65535);
                let mut central = single[d..single.len() - 22].to_vec();
                put32(&mut central, 42, bytes.len() as u32);
                bytes.extend(local);
                let mut extra = vec![0; 65535];
                put16(&mut extra, 0, 2);
                put16(&mut extra, 2, 65531);
                bytes.extend(extra);
                directory.extend(central);
            }
            let mut end = archive(&[]);
            put16(&mut end, 8, count);
            put16(&mut end, 10, count);
            put32(&mut end, 12, directory.len() as u32);
            put32(&mut end, 16, bytes.len() as u32);
            bytes.extend(directory);
            bytes.extend(end);
            let size = bytes.len() as u64;
            let mut reader = CountingReader {
                inner: Cursor::new(bytes),
                actual: 0,
            };
            let mut prefix = [0; 8192];
            reader.read_exact(&mut prefix).unwrap();
            let mut reported = prefix.len();
            let outcome = inspect(&mut reader, size, &mut reported);
            assert_eq!(outcome.is_ok(), count == 30);
            assert_eq!(reader.actual, reported);
            assert!(reader.actual <= MAX_READ);
            if count == 80 {
                assert!(reader.actual > MAX_READ - 65535);
                assert_eq!(outcome.unwrap_err().exit_code, 4);
            }
        }
    }
    // Payload validity is separate: arbitrary CRC values deliberately exercise
    // the descriptor signature collision without needing a CRC preimage.
    fn descriptor_archive(entries: &[(Option<bool>, u32)], populated: bool) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut directory = Vec::new();
        for (i, (signed, crc)) in entries.iter().enumerate() {
            let name = format!("n{i}");
            let offset = bytes.len();
            let payload = b"PK\x07\x08";
            let mut local = vec![0u8; 30];
            local[..4].copy_from_slice(b"PK\x03\x04");
            put16(&mut local, 6, if signed.is_some() { 8 } else { 0 });
            put16(&mut local, 26, name.len() as u16);
            if populated || signed.is_none() {
                put32(&mut local, 14, *crc);
                put32(&mut local, 18, payload.len() as u32);
                put32(&mut local, 22, payload.len() as u32);
            }
            bytes.extend(local);
            bytes.extend(name.as_bytes());
            bytes.extend(payload);
            if let Some(signed) = signed {
                if *signed {
                    bytes.extend(b"PK\x07\x08");
                }
                bytes.extend(crc.to_le_bytes());
                bytes.extend((payload.len() as u32).to_le_bytes());
                bytes.extend((payload.len() as u32).to_le_bytes());
            }
            let mut central = vec![0u8; 46];
            central[..4].copy_from_slice(b"PK\x01\x02");
            put16(&mut central, 8, if signed.is_some() { 8 } else { 0 });
            put32(&mut central, 16, *crc);
            put32(&mut central, 20, payload.len() as u32);
            put32(&mut central, 24, payload.len() as u32);
            put16(&mut central, 28, name.len() as u16);
            put32(&mut central, 42, offset as u32);
            directory.extend(central);
            directory.extend(name.as_bytes());
        }
        let mut end = archive(&[]);
        put16(&mut end, 8, entries.len() as u16);
        put16(&mut end, 10, entries.len() as u16);
        put32(&mut end, 12, directory.len() as u32);
        put32(&mut end, 16, bytes.len() as u32);
        bytes.extend(directory);
        bytes.extend(end);
        bytes
    }
    #[test]
    fn standard_descriptors_signed_unsigned_and_crc_signature_collision() {
        for populated in [false, true] {
            for signed in [false, true] {
                for crc in [0, 42, 0x08074b50] {
                    assert_eq!(
                        probe(descriptor_archive(&[(Some(signed), crc)], populated)).unwrap(),
                        Format::Zip
                    );
                }
            }
        }
        let bytes = descriptor_archive(
            &[(Some(false), 0x08074b50), (None, 1), (Some(true), 2)],
            false,
        );
        assert_eq!(probe(bytes).unwrap(), Format::Zip);
    }
    #[test]
    fn descriptor_fields_and_conflicting_local_values_fail_closed() {
        for signed in [false, true] {
            let bytes = descriptor_archive(&[(Some(signed), 42)], false);
            let descriptor = 36;
            for field in [0, 4, 8] {
                let mut bad = bytes.clone();
                bad[descriptor + usize::from(signed) * 4 + field] ^= 1;
                assert!(probe(bad).is_err());
            }
            for field in [14, 18, 22] {
                let mut bad = bytes.clone();
                put32(&mut bad, field, 999);
                assert!(probe(bad).is_err());
            }
            if signed {
                let mut bad = bytes.clone();
                bad[descriptor] ^= 1;
                assert!(probe(bad).is_err());
            }
        }
    }
    #[test]
    fn descriptor_truncation_gaps_zip64_and_overlap_are_rejected() {
        for signed in [false, true] {
            let original = descriptor_archive(&[(Some(signed), 42)], false);
            let d = directory_offset(&original);
            for remove in 1..=12 {
                let mut bad = original.clone();
                bad.drain(d - remove..d);
                let end = bad.len() - 22;
                put32(&mut bad, end + 16, (d - remove) as u32);
                assert!(probe(bad).is_err());
            }
            for extra in [1, 4, 8] {
                let mut bad = original.clone();
                bad.splice(d..d, vec![0; extra]);
                let end = bad.len() - 22;
                put32(&mut bad, end + 16, (d + extra) as u32);
                assert!(probe(bad).is_err());
            }
        }
        let mut bad = descriptor_archive(&[(Some(true), 42), (None, 0)], false);
        let d = directory_offset(&bad);
        put32(&mut bad, d + 48 + 42, 32);
        assert!(probe(bad).is_err());
        let mut bad = descriptor_archive(&[(Some(true), 42)], false);
        let d = directory_offset(&bad);
        put32(&mut bad, d + 20, u32::MAX);
        assert!(probe(bad).is_err());
        let mut bad = descriptor_archive(&[(Some(true), 42)], false);
        let d = directory_offset(&bad);
        put16(&mut bad, 6, 0);
        put16(&mut bad, d + 8, 0);
        put32(&mut bad, 14, 42);
        put32(&mut bad, 18, 4);
        put32(&mut bad, 22, 4);
        assert!(probe(bad).is_err());
    }
    #[test]
    fn descriptor_read_bytes_are_accounted_and_central_order_is_irrelevant() {
        let mut bytes = descriptor_archive(&[(Some(true), 42), (Some(false), 0x08074b50)], false);
        let d = directory_offset(&bytes);
        let first = bytes[d..d + 48].to_vec();
        let second = bytes[d + 48..d + 96].to_vec();
        bytes[d..d + 48].copy_from_slice(&second);
        bytes[d + 48..d + 96].copy_from_slice(&first);
        let size = bytes.len() as u64;
        let mut read = 0;
        assert!(inspect(&mut Cursor::new(bytes), size, &mut read).is_ok());
        assert_eq!(read, size as usize + 96 + 2 * 32 + 28);
    }
    #[test]
    fn official_zip_stream_writer_descriptors_are_accepted() {
        use std::io::Write;
        let mut writer = zip::ZipWriter::new_stream(Vec::new());
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for name in ["[Content_Types].xml", "_rels/.rels", "xl/workbook.xml"] {
            writer.start_file(name, options).unwrap();
            writer.write_all(b"streamed payload").unwrap();
        }
        let bytes = writer.finish().unwrap().into_inner();
        assert_eq!(u16_at(&bytes, 6) & 8, 8);
        assert_eq!(probe(bytes).unwrap(), Format::OoxmlSpreadsheet);
    }
    #[test]
    fn maximum_comment_is_bounded_and_supported() {
        let mut bytes = archive(&["hello"]);
        let p = bytes.len() - 2;
        put16(&mut bytes, p, 65535);
        bytes.resize(bytes.len() + 65535, b'x');
        let len = bytes.len() as u64;
        let mut read = 0;
        assert_eq!(
            inspect(&mut Cursor::new(bytes), len, &mut read).unwrap(),
            Format::Zip
        );
        assert!(read < 70_000);
    }
    #[cfg(any(unix, windows))]
    #[test]
    fn inspect_uses_content_even_with_misleading_extension() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = archive(&["[Content_Types].xml", "_rels/.rels", "word/document.xml"]);
        std::fs::write(dir.path().join("image.png"), bytes).unwrap();
        let policy = crate::Policy::new(dir.path(), 100_000).unwrap();
        let report = crate::inspect(&policy, std::path::Path::new("image.png"));
        assert_eq!(report.exit_code, 0);
        assert_eq!(report.input.detected_format, Some(Format::OoxmlWord));
        assert_eq!(
            report.input.evidence,
            Some("zip_directory_and_local_headers")
        );
        assert_eq!(report.warnings[0].code, "payloads_not_validated");
    }
}
