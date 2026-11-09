//! Small text helpers shared by the stored-text extractors.
//!
//! These are deliberately format-agnostic: byte-to-character mapping for the
//! Windows code page that legacy Office/RTF producers default to, and a line
//! normalizer that turns the many ways a producer can express a paragraph break
//! into the single `\n` the CLI emits.

/// Windows-1252 mapping for `byte`. Undefined code points fall back to the
/// matching C1/Unicode scalar, which is what every mainstream reader does.
pub(crate) fn cp1252(byte: u8) -> char {
    match byte {
        0x80 => '€',
        0x82 => '‚',
        0x83 => 'ƒ',
        0x84 => '„',
        0x85 => '…',
        0x86 => '†',
        0x87 => '‡',
        0x88 => 'ˆ',
        0x89 => '‰',
        0x8a => 'Š',
        0x8b => '‹',
        0x8c => 'Œ',
        0x8e => 'Ž',
        0x91 => '‘',
        0x92 => '’',
        0x93 => '“',
        0x94 => '”',
        0x95 => '•',
        0x96 => '–',
        0x97 => '—',
        0x98 => '˜',
        0x99 => '™',
        0x9a => 'š',
        0x9b => '›',
        0x9c => 'œ',
        0x9e => 'ž',
        0x9f => 'Ÿ',
        other => char::from_u32(u32::from(other)).unwrap_or('\u{fffd}'),
    }
}

/// Decode a run of single-byte escape characters.
///
/// Producers write either one code page byte per character or a whole UTF-8
/// sequence split across escapes, and the encoding is only declared in a
/// control word that is easy to get wrong. Valid UTF-8 is therefore preferred
/// and Windows-1252 is the fallback, which reads correctly for both styles.
pub(crate) fn decode_escaped_bytes(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => bytes.iter().map(|b| cp1252(*b)).collect(),
    }
}

/// Collapse a raw text flow into trimmed lines, keeping at most one blank line
/// between paragraphs and no trailing newline.
///
/// `keep_tabs` preserves leading tabs on a line, which is what a tab-delimited
/// row needs; prose drops them because a leading tab is an artefact of the
/// producer, not content.
pub(crate) fn normalize_lines(text: &str, keep_tabs: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank = 0usize;
    for line in text.split('\n') {
        let trimmed = if keep_tabs {
            line.trim_end()
        } else {
            line.trim()
        };
        if trimmed.is_empty() {
            blank += 1;
            if blank > 1 || out.is_empty() {
                continue;
            }
            out.push('\n');
            continue;
        }
        blank = 0;
        out.push_str(trimmed);
        out.push('\n');
    }
    while out.ends_with('\n') {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cp1252_specials_are_mapped() {
        assert_eq!(cp1252(0x80), '€');
        assert_eq!(cp1252(0x41), 'A');
        assert_eq!(cp1252(0xe9), 'é');
    }

    #[test]
    fn escaped_bytes_prefer_utf8_and_fall_back_to_cp1252() {
        assert_eq!(decode_escaped_bytes("中".as_bytes()), "中");
        assert_eq!(decode_escaped_bytes(&[0xe9]), "é");
    }

    #[test]
    fn normalization_keeps_one_blank_line() {
        assert_eq!(normalize_lines("a\n\n\n\nb\n", true), "a\n\nb");
        assert_eq!(normalize_lines("\n\na", true), "a");
    }
}
