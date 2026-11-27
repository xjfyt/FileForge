//! Read-only exact-byte checks against deterministic table conversion output.
//! This is reproducibility evidence, not semantic equivalence or Office validation.
use crate::{
    delimited, delimited_markdown, delimited_table, docx_html, html, plain_text, pptx, pptx_html,
    pptx_markdown, xlsx, xlsx_html, xlsx_markdown, xlsx_table, Diagnostic, Error, Policy, Report,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    time::Instant,
};

pub const MAX_ARTIFACT_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug)]
pub enum Route {
    DelimitedXlsx {
        format: delimited::Delimiter,
    },
    PlainText {
        target: plain_text::Target,
    },
    XlsxAllMarkdown {
        range: Option<String>,
        value_policy: xlsx_markdown::ValuePolicy,
    },
    XlsxAllHtml {
        range: Option<String>,
    },
    DocxHtml,
    DocxHtmlPictures,
    DocxHtmlMergedCells,
    PptxMarkdown {
        selection: pptx::Selection,
    },
    PptxHtml {
        selection: pptx::Selection,
    },
    DelimitedMarkdown {
        format: delimited::Delimiter,
        value_policy: delimited_markdown::ValuePolicy,
    },
    DelimitedHtml {
        format: delimited::Delimiter,
    },
    Delimited {
        format: delimited::Delimiter,
        target: delimited::Delimiter,
        value_policy: delimited_table::ValuePolicy,
    },
    Xlsx {
        selection: xlsx::Selection,
        target: xlsx_table::Target,
        value_policy: xlsx_table::ValuePolicy,
    },
}
#[derive(Debug, Serialize)]
pub struct Verification {
    pub scope: &'static str,
    pub matches: bool,
    pub expected_bytes: u64,
    pub actual_bytes: u64,
    pub expected_sha256: String,
    pub actual_sha256: String,
}
#[derive(Debug, Serialize)]
pub struct VerificationReport {
    #[serde(flatten)]
    pub report: Report,
    #[serde(serialize_with = "crate::serialize_path")]
    pub against: PathBuf,
    /// None on any read, policy or conversion error; no partial evidence escapes.
    pub verification: Option<Verification>,
}
fn fail(report: &mut Report, error: Error) {
    report.status = "failed";
    report.exit_code = error.exit_code;
    report.diagnostics.push(Diagnostic {
        code: error.code.into(),
        message: error.message,
    });
}
fn same_file(a: &File, b: &File) -> Result<bool, Error> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let a = a.metadata().map_err(Error::io)?;
        let b = b.metadata().map_err(Error::io)?;
        Ok(a.dev() == b.dev() && a.ino() == b.ino())
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        };
        fn identity(file: &File) -> Result<(u32, u32, u32), Error> {
            let mut info = BY_HANDLE_FILE_INFORMATION::default();
            // SAFETY: file owns a live handle, and info has the required layout.
            if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
                return Err(Error::io(std::io::Error::last_os_error()));
            }
            Ok((
                info.dwVolumeSerialNumber,
                info.nFileIndexHigh,
                info.nFileIndexLow,
            ))
        }
        Ok(identity(a)? == identity(b)?)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (a, b);
        Err(Error::security(
            "file identity checks are unsupported on this platform",
        ))
    }
}
/// Constant-memory actual-artifact comparison. Consume through EOF even after
/// mismatches, so hashes cover all observed bytes and oversized tails fail.
fn compare(reader: &mut impl Read, expected: &[u8], limit: u64) -> Result<Verification, Error> {
    let mut buffer = [0u8; 64 * 1024];
    let mut hash = Sha256::new();
    let mut count = 0u64;
    let mut matches = true;
    loop {
        let remaining = limit - count;
        let request = if remaining == 0 {
            1
        } else {
            remaining.min(buffer.len() as u64) as usize
        };
        let n = match reader.read(&mut buffer[..request]) {
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => {
                return Err(Error {
                    code: "verification_read_failed",
                    message: "Could not completely read the comparison artifact.".into(),
                    exit_code: 1,
                })
            }
        };
        if n == 0 {
            break;
        }
        if n as u64 > remaining {
            return Err(Error::security(
                "comparison artifact exceeds actual read byte budget",
            ));
        }
        // The public caller caps limit at 16 MiB, so this conversion is bounded.
        let start = count as usize;
        matches &= expected.get(start..start + n) == Some(&buffer[..n]);
        hash.update(&buffer[..n]);
        count += n as u64;
    }
    matches &= count == expected.len() as u64;
    Ok(Verification {
        scope: "exact_generated_bytes",
        matches,
        expected_bytes: expected.len() as u64,
        actual_bytes: count,
        expected_sha256: crate::sha256_bytes(expected),
        actual_sha256: crate::hash::sha256_hex(&hash.finalize()),
    })
}
/// Regenerate with the explicit route, then compare every actual byte and EOF.
/// Both inputs must be distinct regular files beneath the same Policy root.
/// The source is parsed from the same handle used for the identity check.
/// Neither file is written or locked; evidence is about observed reads only.
pub fn verify(policy: &Policy, source: &Path, against: &Path, route: &Route) -> VerificationReport {
    let start = Instant::now();
    let mut report = Report::new(source);
    let mut verification = None;
    let result = (|| {
        let source_file = policy.open(source)?;
        let mut actual = policy.open(against)?;
        if same_file(&source_file, &actual)? {
            return Err(Error::security(
                "source and comparison artifact must be distinct files",
            ));
        }
        let limit = policy.max_bytes.min(MAX_ARTIFACT_BYTES);
        if actual.metadata().map_err(Error::io)?.len() > limit {
            return Err(Error::security(
                "comparison artifact exceeds input byte budget",
            ));
        }
        let (converted_report, expected) = if let Route::DelimitedXlsx { format } = route {
            let r = crate::delimited_xlsx::convert_opened(policy, source, *format, Ok(source_file));
            (r.report, r.bytes)
        } else {
            let (text_report, text) = match route {
                Route::DelimitedXlsx { .. } => unreachable!("handled binary route"),
                Route::PlainText { target } => {
                    let r = plain_text::convert_opened(policy, source, *target, Ok(source_file));
                    (r.report, r.conversion.map(|c| c.content))
                }
                Route::XlsxAllMarkdown {
                    range,
                    value_policy,
                } => {
                    let r = xlsx_markdown::convert_opened(
                        policy,
                        source,
                        range.clone(),
                        *value_policy,
                        Ok(source_file),
                    );
                    (r.report, r.conversion.map(|c| c.content))
                }
                Route::XlsxAllHtml { range } => {
                    let r =
                        xlsx_html::convert_opened(policy, source, range.clone(), Ok(source_file));
                    (r.report, r.conversion.map(|c| c.content))
                }
                Route::PptxMarkdown { selection } => {
                    pptx_markdown::convert_opened(policy, source, selection, Ok(source_file))
                }
                Route::PptxHtml { selection } => {
                    pptx_html::convert_opened(policy, source, selection, Ok(source_file))
                }
                Route::DocxHtml => docx_html::convert_opened(policy, source, Ok(source_file)),
                Route::DocxHtmlPictures => docx_html::convert_opened_options(
                    policy,
                    source,
                    docx_html::BodyMode::PictureMarkers,
                    Ok(source_file),
                ),
                Route::DocxHtmlMergedCells => docx_html::convert_opened_options(
                    policy,
                    source,
                    docx_html::BodyMode::MergedCells,
                    Ok(source_file),
                ),
                Route::DelimitedMarkdown {
                    format,
                    value_policy,
                } => {
                    let r = delimited_markdown::convert_opened(
                        policy,
                        source,
                        *format,
                        *value_policy,
                        Ok(source_file),
                    );
                    (r.report, r.conversion.map(|c| c.content))
                }
                Route::DelimitedHtml { format } => {
                    html::convert_opened(policy, source, *format, Ok(source_file))
                }
                Route::Delimited {
                    format,
                    target,
                    value_policy,
                } => {
                    let r = delimited_table::convert_opened(
                        policy,
                        source,
                        *format,
                        *target,
                        *value_policy,
                        Ok(source_file),
                    );
                    (r.report, r.conversion.map(|c| c.content))
                }
                Route::Xlsx {
                    selection,
                    target,
                    value_policy,
                } => {
                    let r = xlsx_table::convert_opened(
                        policy,
                        source,
                        selection,
                        *target,
                        *value_policy,
                        Ok(source_file),
                    );
                    (r.report, r.conversion.map(|c| c.content))
                }
            };
            (text_report, text.map(String::into_bytes))
        };
        report = converted_report;
        if let Some(expected) = expected {
            let evidence = compare(&mut actual, &expected, limit)?;
            if !evidence.matches {
                report.status = "mismatch";
                report.exit_code = 6;
                report.diagnostics.push(Diagnostic {
                    code: "verification_mismatch".into(),
                    message: "Artifact bytes differ from the regenerated conversion output.".into(),
                });
            }
            verification = Some(evidence);
        }
        Ok(())
    })();
    if let Err(error) = result {
        fail(&mut report, error);
    }
    report.engine = if matches!(route, Route::XlsxAllMarkdown { .. }) {
        "fileforge-xlsx-workbook-markdown-verification"
    } else if matches!(route, Route::XlsxAllHtml { .. }) {
        "fileforge-xlsx-workbook-html-verification"
    } else if matches!(
        route,
        Route::DocxHtml | Route::DocxHtmlPictures | Route::DocxHtmlMergedCells
    ) {
        "fileforge-docx-html-verification"
    } else if matches!(route, Route::PptxMarkdown { .. }) {
        "fileforge-pptx-markdown-verification"
    } else if matches!(route, Route::PptxHtml { .. }) {
        "fileforge-pptx-html-verification"
    } else {
        "fileforge-table-verification"
    };
    report.fidelity = "exact_generated_bytes";
    report.notices.push(Diagnostic { code: "verification_scope".into(), message: "Exact bytes regenerated by this FileForge version and explicit options only. Not semantic equivalence, source authenticity, visual fidelity or Office compatibility. Files are not locked or atomically snapshotted; concurrent changes can make observed bytes inconsistent. SHA-256 describes observed bytes; equality is checked directly, not inferred from hashes.".into() });
    report.duration_ms = start.elapsed().as_millis();
    VerificationReport {
        report,
        against: against.to_owned(),
        verification,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{self, Cursor};
    #[test]
    fn comparison_requires_all_bytes_and_eof() {
        for (actual, expected, matches) in [
            (b"abc".as_slice(), b"abc".as_slice(), true),
            (b"ab", b"abc", false),
            (b"abcd", b"abc", false),
            (b"abd", b"abc", false),
            (b"", b"", true),
        ] {
            let r = compare(&mut Cursor::new(actual), expected, 10).unwrap();
            assert_eq!(r.matches, matches);
            assert_eq!(r.actual_sha256, crate::sha256_bytes(actual));
        }
    }
    #[test]
    fn exact_limit_and_overflow_are_bounded() {
        let bytes = vec![b'x'; 65537];
        let mut reader = Cursor::new(&bytes);
        assert!(compare(&mut reader, &bytes, 65537).unwrap().matches);
        let mut reader = Cursor::new(&bytes);
        assert_eq!(
            compare(&mut reader, b"different", 65536)
                .unwrap_err()
                .exit_code,
            4
        );
        assert_eq!(reader.position(), 65537);
    }
    #[test]
    fn failure_after_matching_prefix_does_not_produce_evidence() {
        struct Fails(bool);
        impl Read for Fails {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                if self.0 {
                    return Err(io::Error::other("injected"));
                }
                self.0 = true;
                out[0] = b'a';
                Ok(1)
            }
        }
        assert_eq!(
            compare(&mut Fails(false), b"a", 10).unwrap_err().code,
            "verification_read_failed"
        );
    }
    #[cfg(any(unix, windows))]
    #[test]
    fn converts_without_writes_and_rejects_aliases() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("source"), b"a,b\n").unwrap();
        let policy = Policy::new(dir.path(), 4096).unwrap();
        let source = Path::new("source");
        let route = Route::DelimitedHtml {
            format: delimited::Delimiter::Csv,
        };
        let expected = html::convert(&policy, source, delimited::Delimiter::Csv)
            .1
            .unwrap();
        std::fs::write(dir.path().join("artifact"), &expected).unwrap();
        let r = verify(&policy, source, Path::new("artifact"), &route);
        assert_eq!(r.report.exit_code, 0);
        assert!(r.verification.unwrap().matches);
        assert!(r.report.outputs.is_empty());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("artifact")).unwrap(),
            expected
        );
        std::fs::hard_link(dir.path().join("source"), dir.path().join("alias")).unwrap();
        for artifact in ["source", "alias", "../artifact"] {
            let r = verify(&policy, source, Path::new(artifact), &route);
            assert_eq!(r.report.exit_code, 4);
            assert!(r.verification.is_none());
        }
        std::fs::write(dir.path().join("artifact"), b"mismatch").unwrap();
        assert_eq!(
            verify(&policy, source, Path::new("artifact"), &route)
                .report
                .exit_code,
            6
        );
    }
    #[test]
    fn short_reads_interruptions_and_boundary_mismatch() {
        struct ShortReads<'a> {
            bytes: &'a [u8],
            interrupt: bool,
        }
        impl Read for ShortReads<'_> {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                self.interrupt = !self.interrupt;
                if self.interrupt {
                    return Err(io::Error::from(io::ErrorKind::Interrupted));
                }
                let n = self.bytes.len().min(out.len()).min(7);
                out[..n].copy_from_slice(&self.bytes[..n]);
                self.bytes = &self.bytes[n..];
                Ok(n)
            }
        }
        let expected = vec![b'x'; 65538];
        let mut reader = ShortReads {
            bytes: &expected,
            interrupt: false,
        };
        assert!(compare(&mut reader, &expected, 65538).unwrap().matches);
        for index in [65535, 65536, 65537] {
            let mut actual = expected.clone();
            actual[index] = b'y';
            let r = compare(&mut Cursor::new(&actual), &expected, 65538).unwrap();
            assert!(!r.matches);
            assert_eq!(r.actual_sha256, crate::sha256_bytes(&actual));
        }
    }
    #[cfg(unix)]
    #[test]
    fn opened_source_is_not_reopened_after_name_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        std::fs::write(&source, b"original").unwrap();
        let policy = Policy::new(dir.path(), 4096).unwrap();
        let opened = policy.open(Path::new("source")).unwrap();
        std::fs::rename(&source, dir.path().join("old")).unwrap();
        std::fs::write(&source, b"replacement").unwrap();
        let (report, content) = html::convert_opened(
            &policy,
            Path::new("source"),
            delimited::Delimiter::Csv,
            Ok(opened),
        );
        assert_eq!(report.exit_code, 0);
        assert!(content.unwrap().contains("<td>original</td>"));
    }
    #[cfg(any(unix, windows))]
    #[test]
    fn file_growth_after_metadata_check_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("growing");
        std::fs::write(&path, b"a").unwrap();
        let policy = Policy::new(dir.path(), 1).unwrap();
        let mut reader = policy.open(Path::new("growing")).unwrap();
        assert_eq!(reader.metadata().unwrap().len(), 1);
        use std::io::Write;
        let mut writer = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        writer.write_all(b"b").unwrap();
        writer.flush().unwrap();
        assert_eq!(compare(&mut reader, b"a", 1).unwrap_err().exit_code, 4);
    }
    #[cfg(any(unix, windows))]
    #[test]
    fn malformed_source_and_oversized_artifact_have_no_evidence() {
        let dir = tempfile::tempdir().unwrap();
        let policy = Policy::new(dir.path(), 10).unwrap();
        std::fs::write(dir.path().join("source"), b"\"unclosed").unwrap();
        std::fs::write(dir.path().join("artifact"), b"anything").unwrap();
        let route = Route::DelimitedHtml {
            format: delimited::Delimiter::Csv,
        };
        let r = verify(&policy, Path::new("source"), Path::new("artifact"), &route);
        assert_ne!(r.report.exit_code, 0);
        assert!(r.verification.is_none());
        std::fs::write(dir.path().join("artifact"), b"elevenbytes").unwrap();
        let r = verify(&policy, Path::new("source"), Path::new("artifact"), &route);
        assert_eq!(r.report.exit_code, 4);
        assert!(r.verification.is_none());
    }
}
