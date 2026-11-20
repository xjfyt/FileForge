//! Read transcripts explicitly named by a desktop WeChat export, without opening media.
use crate::{check_expected_sha256, container, sha256_bytes, validate_expected_sha256};
use crate::{Diagnostic, Error, Format, Policy, Report};
use serde::Serialize;
use std::{
    collections::HashMap,
    io::{Cursor, Read},
    path::Path,
    time::Instant,
};

pub const MAX_ARCHIVE_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_ENTRY_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_ENTRY_RATIO: u64 = 200;
pub const MAX_TRANSCRIPTS: usize = 32;
pub const MAX_TRANSCRIPT_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_DECODED_BYTES: usize = 12 * 1024 * 1024;
pub const MAX_MESSAGES: usize = 10_000;
pub const MAX_REPORT_BYTES: usize = 16 * 1024 * 1024;
const NAMES: [&str; 3] = ["聊天记录.txt", "chat history.txt", "chat_history.txt"];

#[derive(Serialize)]
pub struct Message {
    pub seq: usize,
    pub sender: String,
    pub raw_timestamp: String,
    pub timestamp: String,
    pub kind: &'static str,
    pub text: String,
}

#[derive(Serialize)]
pub struct Transcript {
    pub source_entry: String,
    pub encoding: &'static str,
    pub conversation_name: Option<String>,
    pub conversation_type: &'static str,
    pub unparsed_preamble_lines: usize,
    pub messages: Vec<Message>,
}

#[derive(Serialize)]
pub struct Export {
    pub transcripts: Vec<Transcript>,
    pub archive_entries: usize,
    pub transcript_bytes: usize,
    pub decoded_bytes: usize,
    pub message_count: usize,
}

#[derive(Serialize)]
pub struct ExportReport {
    #[serde(flatten)]
    pub report: Report,
    pub wechat_export: Option<Export>,
}

fn invalid_zip() -> Error {
    Error {
        code: "invalid_wechat_export_zip",
        message: "Cannot read the archive or verify the selected transcript bytes".into(),
        exit_code: 2,
    }
}

fn unsupported(code: &'static str, message: &'static str) -> Error {
    Error {
        code,
        message: message.into(),
        exit_code: 3,
    }
}

fn safe_component(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|suffix| {
                matches!(
                    suffix,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        });
    !reserved
        && !name.is_empty()
        && !name.ends_with(['.', ' '])
        && !name.chars().any(|ch| {
            ch.is_control() || matches!(ch, '<' | '>' | '"' | '|' | '?' | '*' | ':' | '\\')
        })
}

fn archive_entries(archive: &mut zip::ZipArchive<Cursor<&[u8]>>) -> Result<Vec<usize>, Error> {
    let mut names = HashMap::new();
    let mut selected = Vec::new();
    let mut transcript_bytes = 0usize;
    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index).map_err(|_| invalid_zip())?;
        let raw_name = std::str::from_utf8(entry.name_raw()).map_err(|_| invalid_zip())?;
        let is_dir = raw_name.ends_with('/');
        let name = raw_name.strip_suffix('/').unwrap_or(raw_name);
        let mode = entry.unix_mode().unwrap_or(0) & 0o170000;
        if !name.split('/').all(safe_component)
            || !matches!(
                (is_dir, mode),
                (_, 0) | (true, 0o040000) | (false, 0o100000)
            )
            || names.insert(name.to_lowercase(), is_dir).is_some()
        {
            return Err(Error::security(
                "Unsafe or ambiguous WeChat export ZIP entry name or type",
            ));
        }
        if entry.size() > MAX_ENTRY_BYTES
            || entry.size() > entry.compressed_size().saturating_mul(MAX_ENTRY_RATIO)
        {
            return Err(Error::security(
                "WeChat export ZIP entry exceeds its expansion budget",
            ));
        }
        let base = name.rsplit('/').next().unwrap_or_default();
        if !is_dir && NAMES.iter().any(|known| base.eq_ignore_ascii_case(known)) {
            transcript_bytes += entry.size() as usize;
            if selected.len() == MAX_TRANSCRIPTS || transcript_bytes > MAX_TRANSCRIPT_BYTES {
                return Err(Error::security(
                    "WeChat export exceeds transcript entry or byte budget",
                ));
            }
            selected.push(index);
        }
    }
    for name in names.keys() {
        for (start, _) in name.match_indices('/') {
            if names.get(&name[..start]) == Some(&false) {
                return Err(Error::security(
                    "WeChat export ZIP contains a file that is also a directory prefix",
                ));
            }
        }
    }
    if selected.is_empty() {
        return Err(unsupported(
            "wechat_transcript_not_found",
            "ZIP contains no supported desktop WeChat transcript basename",
        ));
    }
    Ok(selected)
}

fn timestamp(raw: &str) -> Option<String> {
    // Limit normalization work for every possible message boundary.
    if !(14..=27).contains(&raw.len()) {
        return None;
    }
    let (date, time) = raw.split_once(char::is_whitespace)?;
    let date = date
        .trim_end_matches('日')
        .replace(['年', '月', '.', '/'], "-");
    let (year, month_day) = date.split_once('-')?;
    let (month, day) = month_day.split_once('-')?;
    let (hour, minute_second) = time.trim().split_once(':')?;
    let (minute, second) = minute_second
        .split_once(':')
        .unwrap_or((minute_second, "00"));
    let number = |text: &str, limit| {
        (text.len() <= limit && text.bytes().all(|b| b.is_ascii_digit()))
            .then(|| text.parse::<u32>().ok())
            .flatten()
    };
    if year.len() != 4 {
        return None;
    }
    let (year, month, day) = (number(year, 4)?, number(month, 2)?, number(day, 2)?);
    let (hour, minute, second) = (number(hour, 2)?, number(minute, 2)?, number(second, 2)?);
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => return None,
    };
    (year > 0 && (1..=max_day).contains(&day) && hour < 24 && minute < 60 && second < 60)
        .then(|| format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}"))
}

fn inline_header(line: &str) -> Option<(&str, &str, String)> {
    let (prefix, _) = line.rsplit_once(char::is_whitespace)?;
    let (sender, _) = prefix.trim_end().rsplit_once(char::is_whitespace)?;
    let sender = sender.trim_end();
    let raw_timestamp = line[sender.len()..].trim_start();
    (!sender.is_empty()).then_some(())?;
    Some((sender, raw_timestamp, timestamp(raw_timestamp)?))
}

fn conversation_header(line: &str) -> Option<(&str, &'static str)> {
    let (kind, name) = line.split_once([':', '：'])?;
    match kind {
        "群聊" | "Group" => Some((name.trim(), "group")),
        "聊天" | "会话" | "Chat" | "chat" => Some((name.trim(), "unknown")),
        _ => None,
    }
}

fn finish_message(messages: &mut Vec<Message>, mut message: Message) {
    let start = message.text.len() - message.text.trim_start().len();
    message.text.truncate(message.text.trim_end().len());
    message.text.drain(..start.min(message.text.len()));
    let marker = message
        .text
        .strip_prefix('[')
        .and_then(|text| text.strip_suffix(']'));
    message.kind = match marker.map(str::to_ascii_lowercase).as_deref() {
        Some("图片" | "image") => "image",
        Some("视频" | "video") => "video",
        Some("文件" | "file") => "file",
        Some("链接" | "link") => "link",
        Some(_) => "unknown",
        None if message.text.is_empty() => "unknown",
        None => "text",
    };
    messages.push(message);
}

fn parse_transcript(
    text: &str,
    source_entry: String,
    encoding: &'static str,
    message_count: &mut usize,
) -> Result<Transcript, Error> {
    let mut transcript = Transcript {
        source_entry,
        encoding,
        conversation_name: None,
        conversation_type: "unknown",
        unparsed_preamble_lines: 0,
        messages: Vec::new(),
    };
    let mut lines = text.trim_start_matches('\u{feff}').lines().peekable();
    let mut current: Option<Message> = None;
    while let Some(raw) = lines.next() {
        let line = raw.trim();
        if current.is_none() {
            if let Some((name, kind)) = conversation_header(line) {
                transcript.conversation_name = Some(name.to_owned());
                transcript.conversation_type = kind;
                continue;
            }
        }
        let header = inline_header(line).or_else(|| {
            if line.is_empty() {
                return None;
            }
            let raw_timestamp = lines.peek().copied()?.trim();
            let normalized = timestamp(raw_timestamp)?;
            lines.next();
            Some((line, raw_timestamp, normalized))
        });
        if let Some((sender, raw_timestamp, timestamp)) = header {
            if let Some(previous) = current.take() {
                finish_message(&mut transcript.messages, previous);
            }
            *message_count += 1;
            if *message_count > MAX_MESSAGES {
                return Err(Error::security(
                    "WeChat export exceeds the parsed message count budget",
                ));
            }
            current = Some(Message {
                seq: transcript.messages.len() + 1,
                sender: sender.to_owned(),
                raw_timestamp: raw_timestamp.to_owned(),
                timestamp,
                kind: "unknown",
                text: String::new(),
            });
        } else if let Some(message) = &mut current {
            message.text.push_str(raw);
            message.text.push('\n');
        } else if !line.is_empty() {
            transcript.unparsed_preamble_lines += 1;
        }
    }
    if let Some(message) = current {
        finish_message(&mut transcript.messages, message);
    }
    if transcript.messages.is_empty() {
        return Err(unsupported(
            "wechat_transcript_no_messages",
            "A selected transcript has no recognized message headers",
        ));
    }
    Ok(transcript)
}

fn parse_archive(bytes: &[u8]) -> Result<Export, Error> {
    if !bytes.starts_with(b"PK\x03\x04") && !bytes.starts_with(b"PK\x05\x06") {
        return Err(invalid_zip());
    }
    let mut input = Cursor::new(bytes);
    if container::inspect(&mut input, bytes.len() as u64, &mut 0)? != Format::Zip {
        return Err(unsupported(
            "wechat_export_not_plain_zip",
            "The input declares a different package format",
        ));
    }
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| invalid_zip())?;
    let mut export = Export {
        transcripts: Vec::new(),
        archive_entries: archive.len(),
        transcript_bytes: 0,
        decoded_bytes: 0,
        message_count: 0,
    };
    for index in archive_entries(&mut archive)? {
        let mut entry = archive.by_index(index).map_err(|_| invalid_zip())?;
        let source_entry = std::str::from_utf8(entry.name_raw())
            .map_err(|_| invalid_zip())?
            .to_owned();
        let declared_size = entry.size();
        let expected_crc = entry.crc32();
        let mut data = Vec::new();
        (&mut entry)
            .take(declared_size + 1)
            .read_to_end(&mut data)
            .map_err(|_| invalid_zip())?;
        if data.len() as u64 != declared_size || crc32fast::hash(&data) != expected_crc {
            return Err(invalid_zip());
        }
        export.transcript_bytes += data.len();
        let (text, encoding) = match std::str::from_utf8(&data) {
            Ok(text) => (std::borrow::Cow::Borrowed(text), "utf-8"),
            Err(_) => (
                encoding_rs::GB18030
                    .decode_without_bom_handling_and_without_replacement(&data)
                    .ok_or_else(|| {
                        unsupported(
                            "wechat_transcript_encoding",
                            "Transcript is neither valid UTF-8 nor GB18030",
                        )
                    })?,
                "gb18030",
            ),
        };
        export.decoded_bytes += text.len();
        if export.decoded_bytes > MAX_DECODED_BYTES {
            return Err(Error::security(
                "WeChat export exceeds the decoded UTF-8 byte budget",
            ));
        }
        export.transcripts.push(parse_transcript(
            &text,
            source_entry,
            encoding,
            &mut export.message_count,
        )?);
    }
    Ok(export)
}

pub fn extract(policy: &Policy, path: &Path, expected_sha256: Option<&str>) -> ExportReport {
    let start = Instant::now();
    let mut report = Report::new(path);
    report.engine = "fileforge-wechat-export";
    let result = (|| {
        if let Some(expected) = expected_sha256 {
            validate_expected_sha256(expected)?;
        }
        let file = policy.open(path)?;
        let limit = policy.max_bytes.min(MAX_ARCHIVE_BYTES);
        if file.metadata().map_err(Error::io)?.len() > limit {
            return Err(Error::security(
                "WeChat export exceeds the archive byte budget",
            ));
        }
        let mut bytes = Vec::new();
        file.take(limit + 1)
            .read_to_end(&mut bytes)
            .map_err(Error::io)?;
        if bytes.len() as u64 > limit {
            return Err(Error::security(
                "WeChat export exceeds the archive byte budget",
            ));
        }
        let hash = sha256_bytes(&bytes);
        if let Some(expected) = expected_sha256 {
            check_expected_sha256(expected, &hash)?;
        }
        report.input.size_bytes = Some(bytes.len() as u64);
        report.input.bytes_hashed = report.input.size_bytes;
        report.input.sha256 = Some(hash);
        parse_archive(&bytes)
    })();
    let wechat_export = match result {
        Ok(export) => {
            report.input.detected_format = Some(Format::Zip);
            report.input.evidence = Some("recognized_wechat_transcript_entries");
            report.fidelity = "parsed_stored_transcript";
            if export
                .transcripts
                .iter()
                .any(|entry| entry.unparsed_preamble_lines > 0)
            {
                report.fidelity = "lossy_partial_content";
                report.losses.push(Diagnostic {
                    code: "wechat_transcript_unparsed_preamble".into(),
                    message: "Nonempty unrecognized lines before the first message were excluded; counts are reported by source entry".into(),
                });
            }
            Some(export)
        }
        Err(error) => {
            report.status = if error.exit_code == 3 {
                "unsupported"
            } else {
                "failed"
            };
            report.exit_code = error.exit_code;
            report.diagnostics.push(Diagnostic {
                code: error.code.into(),
                message: error.message,
            });
            None
        }
    };
    report.duration_ms = start.elapsed().as_millis();
    ExportReport {
        report,
        wechat_export,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const MESSAGE: &[u8] = "甲\n2024-02-29 10:00\n正文".as_bytes();

    fn zip(records: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, content) in records {
            writer
                .start_file(
                    name.to_owned(),
                    zip::write::SimpleFileOptions::default()
                        .compression_method(zip::CompressionMethod::Stored),
                )
                .unwrap();
            writer.write_all(content).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn parses_multiple_named_sources_and_skips_renamed_text_and_media() {
        let modern = "\u{feff}未识别导出说明\r\n群聊：示例组\r\n小 林\r\n2024年2月29日 09:30\r\n第一段\r\n\r\n第二段\r\n小 周 2024/2/29 09:31:02\r\n[图片]\r\n";
        let legacy = "Chat:另一个会话\n发送人 2026.11.20 10:34\n收到";
        let (gb, _, errors) = encoding_rs::GB18030.encode(legacy);
        assert!(!errors);
        let mut bytes = zip(&[
            ("Group-A/聊天记录.txt", modern.as_bytes()),
            ("Group-A/图片.png", b"opaque_media_marker"),
            ("Group-B/CHAT_HISTORY.TXT", &gb),
            ("Group-C/renamed.txt", MESSAGE),
        ]);
        // The archive's directory is still valid. Deliberately break the
        // unselected media CRC to verify no payload validation is implied.
        let position = bytes
            .windows(b"opaque_media_marker".len())
            .position(|slice| slice == b"opaque_media_marker")
            .unwrap();
        bytes[position] ^= 1;
        let parsed = parse_archive(&bytes).unwrap();
        assert_eq!(parsed.archive_entries, 4);
        assert_eq!(parsed.transcripts.len(), 2);
        assert_eq!(parsed.message_count, 3);
        let first = &parsed.transcripts[0];
        assert_eq!(first.source_entry, "Group-A/聊天记录.txt");
        assert_eq!(first.encoding, "utf-8");
        assert_eq!(first.conversation_name.as_deref(), Some("示例组"));
        assert_eq!(first.conversation_type, "group");
        assert_eq!(first.unparsed_preamble_lines, 1);
        assert_eq!(first.messages[0].sender, "小 林");
        assert_eq!(first.messages[0].timestamp, "2024-02-29T09:30:00");
        assert_eq!(first.messages[0].text, "第一段\n\n第二段");
        assert_eq!(first.messages[1].kind, "image");
        assert_eq!(first.messages[1].raw_timestamp, "2024/2/29 09:31:02");
        let second = &parsed.transcripts[1];
        assert_eq!(second.encoding, "gb18030");
        assert_eq!(second.messages[0].seq, 1);
        assert_eq!(second.messages[0].text, "收到");
    }

    #[test]
    fn archive_rejects_unsafe_late_entries_and_selected_corruption() {
        for bad_name in ["../outside.png", "media/COM1.png", "media/test.png:stream"] {
            let bytes = zip(&[("聊天记录.txt", MESSAGE), (bad_name, b"media")]);
            assert_eq!(parse_archive(&bytes).err().unwrap().exit_code, 4);
        }
        for bad_pair in [("A.png", "a.png"), ("a", "a/b.png")] {
            let bytes = zip(&[
                ("聊天记录.txt", MESSAGE),
                (bad_pair.0, b"a"),
                (bad_pair.1, b"b"),
            ]);
            assert_eq!(parse_archive(&bytes).err().unwrap().exit_code, 4);
        }
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        writer.start_file("聊天记录.txt", options).unwrap();
        writer.write_all(MESSAGE).unwrap();
        writer
            .add_symlink("symlink.png", "outside.png", options)
            .unwrap();
        let bytes = writer.finish().unwrap().into_inner();
        assert_eq!(parse_archive(&bytes).err().unwrap().exit_code, 4);

        let mut corrupt = zip(&[("聊天记录.txt", MESSAGE)]);
        let pos = corrupt
            .windows(MESSAGE.len())
            .position(|content| content == MESSAGE)
            .unwrap();
        corrupt[pos] ^= 1;
        assert_eq!(
            parse_archive(&corrupt).err().unwrap().code,
            "invalid_wechat_export_zip"
        );
    }

    #[test]
    fn distinct_diagnostics_for_missing_invalid_and_overbudget_transcripts() {
        assert_eq!(
            parse_archive(&zip(&[("renamed.txt", MESSAGE)]))
                .err()
                .unwrap()
                .code,
            "wechat_transcript_not_found"
        );
        assert_eq!(
            parse_archive(&zip(&[("聊天记录.txt", &[0x81])]))
                .err()
                .unwrap()
                .code,
            "wechat_transcript_encoding"
        );
        for invalid in ["甲\n2023-02-29 10:00\n正文", "甲\n2024-02-29 24:00\n正文"] {
            assert_eq!(
                parse_archive(&zip(&[("聊天记录.txt", invalid.as_bytes())]))
                    .err()
                    .unwrap()
                    .code,
                "wechat_transcript_no_messages"
            );
        }
        let oversized = vec![b'a'; MAX_TRANSCRIPT_BYTES + 1];
        assert_eq!(
            parse_archive(&zip(&[("聊天记录.txt", &oversized)]))
                .err()
                .unwrap()
                .exit_code,
            4
        );
        let too_many_messages = "甲 2024-02-29 10:00\n正文\n".repeat(MAX_MESSAGES + 1);
        assert_eq!(
            parse_archive(&zip(&[("聊天记录.txt", too_many_messages.as_bytes())]))
                .err()
                .unwrap()
                .exit_code,
            4
        );
    }

    #[test]
    fn binds_authorized_bytes_and_never_returns_partial_on_failure() {
        let dir = tempfile::tempdir().unwrap();
        let path = Path::new("chat.zip");
        let bytes = zip(&[("聊天记录.txt", MESSAGE)]);
        std::fs::write(dir.path().join(path), &bytes).unwrap();
        let root = dir.path().canonicalize().unwrap();
        let policy = Policy::new(&root, MAX_ARCHIVE_BYTES).unwrap();
        let hash = sha256_bytes(&bytes);
        let result = extract(&policy, path, Some(&hash));
        assert_eq!(
            result.report.exit_code, 0,
            "{:?}",
            result.report.diagnostics
        );
        assert_eq!(result.report.input.sha256.as_deref(), Some(hash.as_str()));
        let changed = extract(&policy, path, Some(&"1".repeat(64)));
        assert_eq!(
            changed.report.diagnostics[0].code,
            "document_source_changed"
        );
        assert!(changed.wechat_export.is_none());
        let small = Policy::new(&root, 8).unwrap();
        assert_eq!(extract(&small, path, None).report.exit_code, 4);
        assert!(extract(&policy, Path::new("../other.zip"), None)
            .wechat_export
            .is_none());
    }
}
