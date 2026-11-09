//! Automatic exclusion of transient and Office owner-lock files.
//!
//! FileForge never scans directories on its own: `batch` takes explicit paths and
//! single-file commands take one explicit input. Even so, real corpora routinely
//! contain Office/WPS/LibreOffice owner locks (`~$report.docx`), WPS display locks
//! (`.~报告.docx`), editor swap files and partially downloaded files. Those are
//! not documents, and feeding them to a bounded OOXML parser produces a misleading
//! `security_rejected` result that pollutes a batch report.
//!
//! The name rules mirror the sidecar conventions used by MiWork's
//! `is_office_lock_sidecar` and knowledge-base ignore lists: **match the final
//! path component only**. This is pure classification - it never opens, reads,
//! moves or deletes a file. Callers decide whether to skip or to report.
//!
//! Exclusion is always visible. `batch` reports every skipped input in its
//! `skipped` array, and a single explicit input gets a dedicated diagnostic.

use std::path::Path;

/// Office owner-lock prefixes (Word/Excel/PowerPoint, WPS, LibreOffice).
pub const LOCK_PREFIXES: &[&str] = &["~$", ".~$", ".~lock.", "~wrl"];

/// Extensions that turn a `.~`-prefixed file into a WPS/Word display lock.
pub const LOCK_EXTENSIONS: &[&str] = &[
    ".doc", ".docx", ".docm", ".dot", ".dotx", ".xls", ".xlsx", ".xlsm", ".xlt", ".xltx", ".ppt",
    ".pptx", ".pptm", ".pot", ".potx", ".rtf", ".odt", ".ods", ".odp",
];

/// Generic temporary / interrupted-transfer / editor-swap suffixes.
pub const TEMP_SUFFIXES: &[&str] = &[
    ".tmp",
    ".temp",
    ".crdownload",
    ".part",
    ".partial",
    ".download",
    ".icloud",
    ".swp",
    ".swo",
    ".swn",
    ".asd",
    ".wbk",
    ".xlk",
    ".bak~",
];

/// OS / file-manager metadata files that are never document inputs.
pub const SYSTEM_NAMES: &[&str] = &[
    ".ds_store",
    "thumbs.db",
    "ehthumbs.db",
    "desktop.ini",
    ".spotlight-v100",
    ".trashes",
];

/// Reason codes surfaced in `batch.skipped` and single-file diagnostics.
pub const REASON_OFFICE_LOCK: &str = "office_lock_sidecar";
pub const REASON_ATOMIC_STAGING: &str = "fileforge_atomic_staging";
pub const REASON_TEMP_SUFFIX: &str = "temporary_file";
pub const REASON_SYSTEM_METADATA: &str = "system_metadata_file";

/// Classify a path as a transient file, returning a stable reason code.
///
/// Matching uses `to_string_lossy` on the final component so non-UTF-8 names are
/// still classified; a name that cannot be represented is never silently treated
/// as a document sidecar. Comparison is ASCII case-insensitive.
pub fn transient_reason(path: &Path) -> Option<&'static str> {
    let name = path.file_name()?.to_string_lossy();
    if name.is_empty() {
        return None;
    }
    let lower = name.to_ascii_lowercase();

    if LOCK_PREFIXES.iter().any(|p| lower.starts_with(p)) {
        return Some(REASON_OFFICE_LOCK);
    }
    // WPS / some Word displays: `.~沙丘_….docx`.
    if lower.starts_with(".~") && LOCK_EXTENSIONS.iter().any(|e| lower.ends_with(e)) {
        return Some(REASON_OFFICE_LOCK);
    }
    // FileForge's own experimental atomic no-replace publication staging name.
    if lower.starts_with(".fileforge-") && lower.ends_with(".tmp") {
        return Some(REASON_ATOMIC_STAGING);
    }
    if SYSTEM_NAMES.contains(&lower.as_str()) {
        return Some(REASON_SYSTEM_METADATA);
    }
    if TEMP_SUFFIXES.iter().any(|s| lower.ends_with(s)) {
        return Some(REASON_TEMP_SUFFIX);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn office_locks_are_classified_by_prefix() {
        for name in [
            "~$公司宣传介绍.docx",
            "~$report.xlsx",
            ".~$deck.pptx",
            ".~lock.report.docx#",
            "~wrl0001.tmp",
            ".~会议纪要.docx",
            ".~中文.xls",
        ] {
            assert_eq!(
                transient_reason(Path::new(name)),
                Some(REASON_OFFICE_LOCK),
                "{name}"
            );
        }
    }

    #[test]
    fn ordinary_documents_are_never_excluded() {
        for name in [
            "公司宣传介绍.docx",
            "报告.xlsx",
            "deck.pptx",
            "$budget.xlsx",
            "~notes.md",
            ".gitignore",
            "archive.zip",
            "readme.tmp.txt",
        ] {
            assert_eq!(transient_reason(Path::new(name)), None, "{name}");
        }
    }

    #[test]
    fn temp_and_system_files_are_classified() {
        assert_eq!(
            transient_reason(Path::new("a/b/download.crdownload")),
            Some(REASON_TEMP_SUFFIX)
        );
        assert_eq!(
            transient_reason(Path::new("a/b/report.xlsx.swp")),
            Some(REASON_TEMP_SUFFIX)
        );
        assert_eq!(
            transient_reason(Path::new(".fileforge-uuid.tmp")),
            Some(REASON_ATOMIC_STAGING)
        );
        assert_eq!(
            transient_reason(Path::new("a/Thumbs.db")),
            Some(REASON_SYSTEM_METADATA)
        );
    }

    #[test]
    fn matching_is_case_insensitive_and_leaf_only() {
        assert_eq!(
            transient_reason(Path::new("~$LOCK.DOCX")),
            Some(REASON_OFFICE_LOCK)
        );
        assert_eq!(transient_reason(Path::new("dir.tmp/plain.docx")), None);
    }
}
