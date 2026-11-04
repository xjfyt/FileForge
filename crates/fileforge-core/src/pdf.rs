//! Constant-work PDF header evidence, not a PDF parser or validator.
//! Never follows references, decompresses streams, or inspects active content.
use serde::Serialize;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HeaderStatus {
    RecognizedVersion,
    UnrecognizedVersion,
    Malformed,
    Incomplete,
}

#[derive(Debug, Serialize)]
pub struct HeaderEvidence {
    pub status: HeaderStatus,
    /// Header declaration only, not the effective document version. The catalog
    /// may override it; the catalog is never read by this probe.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub declared_version: Option<String>,
}

/// Examine at most nine bytes of an existing prefix. Non-PDF signatures return
/// None. Recognizes only `%PDF-d.d` immediately followed by CR or LF at offset 0.
/// An incomplete result means the supplied prefix ended before a decision,
/// not that the whole document has been validated or proven truncated.
pub fn header_evidence(prefix: &[u8]) -> Option<HeaderEvidence> {
    if !prefix.starts_with(b"%PDF-") {
        return None;
    }
    let mut result = HeaderEvidence {
        status: HeaderStatus::Incomplete,
        declared_version: None,
    };
    for index in 5..9 {
        let Some(byte) = prefix.get(index) else {
            return Some(result);
        };
        let valid = match index {
            5 | 7 => byte.is_ascii_digit(),
            6 => *byte == b'.',
            8 => matches!(byte, b'\r' | b'\n'),
            _ => unreachable!(),
        };
        if !valid {
            result.status = HeaderStatus::Malformed;
            return Some(result);
        }
    }
    result.status =
        if (prefix[5] == b'1' && prefix[7] <= b'7') || (prefix[5] == b'2' && prefix[7] == b'0') {
            HeaderStatus::RecognizedVersion
        } else {
            HeaderStatus::UnrecognizedVersion
        };
    // Three verified ASCII bytes; no lossy decoding of untrusted strings.
    result.declared_version = Some(format!("{}.{}", prefix[5] as char, prefix[7] as char));
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_must_match_at_offset_zero() {
        for prefix in [
            b"".as_slice(),
            b"%",
            b"%PDF",
            b"%pdf-1.7\n",
            b" %PDF-1.7\n",
            b"\xef\xbb\xbf%PDF-1.7\n",
        ] {
            assert!(header_evidence(prefix).is_none());
        }
    }

    #[test]
    fn all_recognized_versions_and_line_endings() {
        for version in [
            "1.0", "1.1", "1.2", "1.3", "1.4", "1.5", "1.6", "1.7", "2.0",
        ] {
            for ending in ["\n", "\r", "\r\n"] {
                let bytes = format!("%PDF-{version}{ending}");
                let header = header_evidence(bytes.as_bytes()).unwrap();
                assert_eq!(header.status, HeaderStatus::RecognizedVersion);
                assert_eq!(header.declared_version.as_deref(), Some(version));
            }
        }
    }

    #[test]
    fn incomplete_and_malformed_prefixes_are_distinct() {
        for len in 5..9 {
            let header = header_evidence(&b"%PDF-1.7\n"[..len]).unwrap();
            assert_eq!(header.status, HeaderStatus::Incomplete);
            assert!(header.declared_version.is_none());
        }
        for prefix in [
            b"%PDF-x".as_slice(),
            b"%PDF-1x",
            b"%PDF-1.a",
            b"%PDF-1.7 ",
            b"%PDF-1.70\n",
            b"%PDF-1.7\0",
            b"%PDF-1.7\x0c",
        ] {
            let header = header_evidence(prefix).unwrap();
            assert_eq!(header.status, HeaderStatus::Malformed);
            assert!(header.declared_version.is_none());
        }
    }

    #[test]
    fn unrecognized_versions_are_not_support_claims() {
        for version in ["0.0", "1.8", "1.9", "2.1", "9.9"] {
            let header = header_evidence(format!("%PDF-{version}\n").as_bytes()).unwrap();
            assert_eq!(header.status, HeaderStatus::UnrecognizedVersion);
            assert_eq!(header.declared_version.as_deref(), Some(version));
        }
    }

    #[test]
    fn all_byte_values_are_bounded_and_suffix_is_not_parsed() {
        for index in 5..9 {
            for byte in 0..=255 {
                let mut prefix = *b"%PDF-1.7\n";
                prefix[index] = byte;
                let header = header_evidence(&prefix).unwrap();
                let valid = match index {
                    5 | 7 => byte.is_ascii_digit(),
                    6 => byte == b'.',
                    _ => matches!(byte, b'\r' | b'\n'),
                };
                assert_eq!(header.status == HeaderStatus::Malformed, !valid);
            }
        }
        let mut forged = b"%PDF-1.7\n".to_vec();
        forged.extend_from_slice(b"not a document\0/JavaScript /Encrypt /Count 1000000000");
        assert_eq!(
            header_evidence(&forged).unwrap().status,
            HeaderStatus::RecognizedVersion
        );
    }
}
