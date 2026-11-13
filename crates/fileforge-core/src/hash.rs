//! Byte digests and optional full-input hash pass; never copies complete content.
use crate::Error;
use sha2::{Digest, Sha256};
use std::io::Read;

/// Hash exactly the borrowed bytes, without copying the content.
/// This identifies bytes, not their authenticity, validity or source snapshot.
pub fn sha256_bytes(bytes: &[u8]) -> String {
    sha256_hex(&Sha256::digest(bytes))
}

/// Validate the syntax of an expected source digest before reading input.
pub fn validate_expected_sha256(expected: &str) -> Result<(), Error> {
    if expected.len() == 64 && expected.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Ok(());
    }
    Err(Error {
        code: "invalid_arguments",
        message: "Expected SHA-256 must be 64 hexadecimal digits".into(),
        exit_code: 2,
    })
}

/// Compare the caller's revision with the digest of the bytes being processed.
pub fn check_expected_sha256(expected: &str, actual: &str) -> Result<(), Error> {
    validate_expected_sha256(expected)?;
    if expected.eq_ignore_ascii_case(actual) {
        return Ok(());
    }
    Err(Error {
        code: "document_source_changed",
        message: "Input bytes differ from the expected source revision".into(),
        exit_code: 2,
    })
}

/// Encode a SHA-256 digest with one allocation for the returned string.
pub(crate) fn sha256_hex(digest: &sha2::digest::Output<Sha256>) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = [0u8; 64];
    for (&byte, pair) in digest.iter().zip(encoded.as_chunks_mut::<2>().0) {
        pair[0] = HEX[usize::from(byte >> 4)];
        pair[1] = HEX[usize::from(byte & 0xf)];
    }
    String::from_utf8(encoded.to_vec()).expect("ASCII SHA-256 hex")
}

/// Read at most `max_bytes` plus one overflow sentinel, including on readers
/// whose contents grow after metadata was inspected. No partial digest escapes.
pub(crate) fn sha256_bounded(
    reader: &mut impl Read,
    max_bytes: u64,
) -> Result<(String, u64), Error> {
    let mut digest = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut count = 0u64;
    loop {
        let remaining = max_bytes - count;
        // Avoid max_bytes + 1 overflow, even for a u64::MAX budget.
        let length = remaining.min(buffer.len() as u64) as usize;
        let request = if length == 0 { 1 } else { length };
        let read = match reader.read(&mut buffer[..request]) {
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => {
                return Err(Error {
                    code: "hash_read_failed",
                    message: "Could not read input for SHA-256.".into(),
                    exit_code: 1,
                })
            }
        };
        if read == 0 {
            let hex = sha256_hex(&digest.finalize());
            return Ok((hex, count));
        }
        if read as u64 > remaining {
            return Err(Error::security("input exceeds max_bytes hash budget"));
        }
        digest.update(&buffer[..read]);
        count += read as u64;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{inspect, inspect_with_options, InspectOptions, Policy};
    use std::io::Cursor;
    use std::path::Path;

    #[test]
    fn fixed_hex_matches_reference_for_every_byte() {
        for start in (0..=255u16).step_by(32) {
            let mut digest = sha2::digest::Output::<Sha256>::default();
            for (offset, byte) in digest.iter_mut().enumerate() {
                *byte = (start + offset as u16) as u8;
            }
            let expected: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
            assert_eq!(sha256_hex(&digest), expected);
            assert_eq!(sha256_hex(&digest).len(), 64);
        }
    }

    #[test]
    fn bounded_hash_matches_bytes_at_read_boundaries() {
        for length in [0, 1, 65_535, 65_536, 65_537] {
            let bytes = vec![b'x'; length];
            assert_eq!(
                sha256_bounded(&mut Cursor::new(&bytes), length as u64).unwrap(),
                (sha256_bytes(&bytes), length as u64)
            );
            if length > 0 {
                let mut reader = Cursor::new(&bytes);
                assert!(sha256_bounded(&mut reader, (length - 1) as u64).is_err());
                assert_eq!(reader.position(), length as u64);
            }
        }
    }

    #[test]
    fn known_vectors_and_chunk_boundary() {
        for (bytes, expected) in [
            (
                b"".as_slice(),
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            ),
            (
                b"abc",
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            ),
        ] {
            let (actual, count) =
                sha256_bounded(&mut Cursor::new(bytes), bytes.len() as u64).unwrap();
            assert_eq!(actual, expected);
            assert_eq!(sha256_bytes(bytes), expected);
            assert_eq!(count, bytes.len() as u64);
        }
        let million = vec![b'a'; 1_000_000];
        assert_eq!(
            sha256_bounded(&mut Cursor::new(&million), 1_000_000).unwrap(),
            (
                "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0".into(),
                1_000_000
            )
        );
    }

    #[test]
    fn actual_reads_stop_after_one_overflow_byte() {
        // Reader deliberately has more data than any separately observed metadata.
        let mut source = Cursor::new(vec![b'x'; 200_000]);
        assert_eq!(
            sha256_bounded(&mut source, 65_536).unwrap_err().exit_code,
            4
        );
        assert_eq!(source.position(), 65_537);
        let mut empty_budget = Cursor::new(b"x");
        assert!(sha256_bounded(&mut empty_budget, 0).is_err());
        assert_eq!(empty_budget.position(), 1);
        assert_eq!(
            sha256_bounded(&mut Cursor::new(b"abc"), u64::MAX)
                .unwrap()
                .1,
            3
        );
    }

    #[test]
    fn read_failure_never_exposes_reader_message_or_partial_digest() {
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("secret source payload"))
            }
        }
        let error = sha256_bounded(&mut Broken, 1024).unwrap_err();
        assert_eq!(error.code, "hash_read_failed");
        assert!(!error.message.contains("secret"));
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn inspect_hash_is_opt_in_and_obeys_policy() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("file"), b"abc").unwrap();
        let policy = Policy::new(dir.path(), 3).unwrap();
        let plain = inspect(&policy, Path::new("file"));
        assert!(plain.input.sha256.is_none());
        assert!(plain.input.bytes_hashed.is_none());
        let report =
            inspect_with_options(&policy, Path::new("file"), InspectOptions { sha256: true });
        assert_eq!(report.exit_code, 0);
        assert_eq!(report.input.bytes_hashed, Some(3));
        assert_eq!(
            report.input.sha256.as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
        assert!(report.outputs.is_empty());
        assert!(report
            .warnings
            .iter()
            .any(|w| w.code == "hash_source_not_snapshot"));
        let short = Policy::new(dir.path(), 2).unwrap();
        let failed =
            inspect_with_options(&short, Path::new("file"), InspectOptions { sha256: true });
        assert_eq!(failed.exit_code, 4);
        assert!(failed.input.sha256.is_none());
        assert!(failed.input.bytes_hashed.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn hash_option_rejects_symlink_fifo_and_traversal() {
        use std::ffi::CString;
        use std::os::unix::{ffi::OsStrExt, fs::symlink};
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("file"), b"abc").unwrap();
        symlink("file", dir.path().join("link")).unwrap();
        let name = CString::new(dir.path().join("pipe").as_os_str().as_bytes()).unwrap();
        // SAFETY: name is a valid NUL-terminated path in our test directory.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let policy = Policy::new(dir.path(), 1024).unwrap();
        for path in ["link", "pipe", "../file"] {
            let report =
                inspect_with_options(&policy, Path::new(path), InspectOptions { sha256: true });
            assert_eq!(report.exit_code, 4);
            assert!(report.input.sha256.is_none());
        }
    }
}
