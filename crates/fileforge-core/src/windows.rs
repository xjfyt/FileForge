//! Windows capability-style opens. Only drive-letter root syntax is supported.
//!
//! Every untrusted name is a single component opened relative to a live handle.
//! FILE_OPEN_REPARSE_POINT protects only the final component, so never replace
//! this walk with one multi-component NtCreateFile or a checked pathname reopen.
//! Pinned objects may be renamed; this does not promise immutable content or
//! exclude hard links. The drive namespace is the trusted bootstrap boundary.
//! Drive letters can map to network filesystems; FILE_TYPE_DISK does not prove
//! locality. Network-backed filesystem behavior has not been validated.
use super::{ConfinedOpenError, Error};
use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::{Component, Path, PathBuf, Prefix};
use std::ptr::{null, null_mut};
use std::sync::Arc;
use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows_sys::Wdk::Storage::FileSystem::{
    NtCreateFile, FILE_OPEN, FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT,
};
use windows_sys::Win32::Foundation::{RtlNtStatusToDosError, OBJ_CASE_INSENSITIVE, UNICODE_STRING};
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

pub(crate) fn name_units(name: &OsStr) -> Result<Vec<u16>, Error> {
    let units: Vec<u16> = name.encode_wide().collect();
    // Colon rejects alternate data streams. Reject ambiguous Win32 spellings
    // even though NT-relative opens do not apply ordinary DOS normalization.
    if units.is_empty()
        || units
            .iter()
            .any(|c| matches!(*c, 0..=31 | 58 | 47 | 92 | 60 | 62 | 34 | 124 | 63 | 42))
        || matches!(units.last(), Some(32 | 46))
        || units.len() > (u16::MAX as usize / 2)
    {
        return Err(Error::security(
            "invalid or ambiguous Windows path component",
        ));
    }
    let stem: Vec<u16> = units.iter().copied().take_while(|c| *c != 46).collect();
    let stem = String::from_utf16_lossy(&stem).to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|suffix| {
            matches!(
                suffix,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    }) {
        return Err(Error::security("Windows device names are forbidden"));
    }
    Ok(units)
}

fn check_handle(file: &File, directory: bool) -> Result<(), Error> {
    let mut info = FILE_ATTRIBUTE_TAG_INFO::default();
    // SAFETY: file owns a live handle; info has the required type and size.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileAttributeTagInfo,
            (&mut info as *mut FILE_ATTRIBUTE_TAG_INFO).cast(),
            std::mem::size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    };
    if ok == 0 {
        return Err(Error::io(io::Error::last_os_error()));
    }
    if info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(Error::security("Windows reparse points are forbidden"));
    }
    if (info.FileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0) != directory {
        return Err(Error::security(if directory {
            "intermediate path component must be a directory"
        } else {
            "only regular files are accepted"
        }));
    }
    // SAFETY: file owns a live handle. Unknown/non-disk types fail closed.
    if unsafe { GetFileType(file.as_raw_handle()) } != FILE_TYPE_DISK {
        return Err(Error::security("only disk filesystem objects are accepted"));
    }
    Ok(())
}

fn open_component(parent: &File, name: &OsStr, directory: bool) -> Result<File, ConfinedOpenError> {
    let mut units = name_units(name)?;
    let byte_len = (units.len() * 2) as u16;
    let mut name = UNICODE_STRING {
        Length: byte_len,
        MaximumLength: byte_len,
        Buffer: units.as_mut_ptr(),
    };
    let attributes = OBJECT_ATTRIBUTES {
        Length: std::mem::size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: parent.as_raw_handle(),
        ObjectName: &mut name,
        Attributes: OBJ_CASE_INSENSITIVE,
        SecurityDescriptor: null_mut(),
        SecurityQualityOfService: null_mut(),
    };
    let mut io_status = IO_STATUS_BLOCK::default();
    let mut handle = null_mut();
    // SYNCHRONIZE is included in FILE_GENERIC_READ. Read/list access works for
    // files/directories respectively. No create, truncate, delete or write access.
    // SAFETY: all pointers remain live through the synchronous call; the name
    // contains exactly one validated component and parent owns a directory.
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            FILE_GENERIC_READ,
            &attributes,
            &mut io_status,
            null(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_OPEN,
            FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
            null(),
            0,
        )
    };
    if status < 0 {
        // SAFETY: status is the NTSTATUS returned by NtCreateFile.
        let code = unsafe { RtlNtStatusToDosError(status) };
        return Err(ConfinedOpenError::from_open(io::Error::from_raw_os_error(
            code as i32,
        )));
    }
    // SAFETY: successful NtCreateFile returns a fresh owned file handle.
    let file = unsafe { File::from_raw_handle(handle) };
    check_handle(&file, directory)?;
    Ok(file)
}

pub(super) fn open_root(root: &Path) -> Result<(PathBuf, Arc<File>), Error> {
    // Joining rather than canonicalizing retains '..' for explicit rejection
    // and does not follow untrusted junctions before the secure handle walk.
    let absolute = if root.is_absolute() {
        root.to_owned()
    } else {
        if root.has_root() || matches!(root.components().next(), Some(Component::Prefix(_))) {
            return Err(Error::security(
                "drive-relative and rooted Windows paths are forbidden",
            ));
        }
        std::env::current_dir().map_err(Error::io)?.join(root)
    };
    let mut components = absolute.components();
    let drive = match components.next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) if drive.is_ascii_alphabetic() => {
                drive
            }
            _ => {
                return Err(Error::security(
                    "only Windows drive-letter roots are supported",
                ))
            }
        },
        _ => {
            return Err(Error::security(
                "root must be an absolute drive-letter path",
            ))
        }
    };
    if components.next() != Some(Component::RootDir) {
        return Err(Error::security("root must include a drive root"));
    }
    let anchor = PathBuf::from(format!(r"\\?\{}:\", drive as char));
    let mut current = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(anchor)
        .map_err(Error::io)?;
    check_handle(&current, true)?;
    for component in components {
        match component {
            Component::Normal(name) => {
                current =
                    open_component(&current, name, true).map_err(ConfinedOpenError::into_error)?;
            }
            Component::CurDir => (),
            _ => return Err(Error::security("parent traversal in root is forbidden")),
        }
    }
    Ok((absolute, Arc::new(current)))
}

pub(super) fn open_confined(root: &File, relative: &Path) -> Result<File, ConfinedOpenError> {
    open_confined_with(root, relative, |_| {})
}

fn open_confined_with(
    root: &File,
    relative: &Path,
    mut after_component: impl FnMut(usize),
) -> Result<File, ConfinedOpenError> {
    let parts: Vec<_> = relative.components().collect();
    if parts.is_empty() {
        return Err(Error::security("input must name a regular file").into());
    }
    let mut current = root.try_clone().map_err(Error::io)?;
    for (index, part) in parts.iter().enumerate() {
        let Component::Normal(name) = part else {
            return Err(Error::security("only relative normal components are accepted").into());
        };
        current = open_component(&current, name, index + 1 < parts.len())?;
        after_component(index);
    }
    Ok(current)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{inspect, Format, Policy};
    use std::fs;
    use std::io::Read;
    use std::os::windows::ffi::OsStringExt;

    fn junction(link: &Path, target: &Path) {
        // Test paths are generated under an owned tempfile directory. Junctions
        // do not require the symlink privilege or Developer Mode.
        let output = std::process::Command::new("cmd.exe")
            .args(["/D", "/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(output.status.success(), "mklink /J failed: {output:?}");
    }

    #[test]
    fn rejects_windows_aliases_and_streams() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("file"), b"ok").unwrap();
        let policy = Policy::new(dir.path(), 1024).unwrap();
        for name in [
            "file:stream",
            "file::$DATA",
            "NUL",
            "NUL.txt",
            "COM1",
            "COM¹.txt",
            "file.",
            "file ",
            "bad\0name",
            "..\\file",
            "C:file",
            "\\file",
            "\\\\.\\NUL",
            "\\\\?\\GLOBALROOT\\Device\\Null",
        ] {
            assert_eq!(inspect(&policy, Path::new(name)).exit_code, 4, "{name:?}");
        }
        assert!(Policy::new(Path::new(r"\\server\share"), 1024).is_err());
        assert!(Policy::new(&dir.path().join(".."), 1024).is_err());
    }

    #[test]
    fn absolute_inputs_require_the_same_lexical_root_spelling() {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("MiXeDRoot");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("file"), b"ok").unwrap();
        let policy = Policy::new(&root, 1024).unwrap();
        assert_eq!(inspect(&policy, &root.join("file")).exit_code, 0);
        assert_eq!(inspect(&policy, Path::new("file")).exit_code, 0);
        let spelling = root.to_str().unwrap();
        let alternate = if let Some(normal) = spelling.strip_prefix(r"\\?\") {
            PathBuf::from(normal)
        } else {
            PathBuf::from(format!(r"\\?\{spelling}"))
        };
        assert_eq!(inspect(&policy, &alternate.join("file")).exit_code, 4);
        // No naive lowercasing: Windows directories can opt into case sensitivity.
        let alternate_case = parent.path().join("mixedroot/file");
        assert_eq!(inspect(&policy, &alternate_case).exit_code, 4);
    }

    #[test]
    fn junctions_and_root_ancestor_junctions_are_rejected() {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("root");
        let outside = parent.path().join("outside");
        fs::create_dir(&root).unwrap();
        fs::create_dir_all(outside.join("nested")).unwrap();
        fs::write(outside.join("nested/file"), b"GIF89a").unwrap();
        junction(&root.join("escape"), &outside);
        let policy = Policy::new(&root, 1024).unwrap();
        for name in ["escape", "escape/nested/file", "."] {
            assert_eq!(inspect(&policy, Path::new(name)).exit_code, 4);
        }
        assert!(Policy::new(&root.join("escape"), 1024).is_err());
        assert!(Policy::new(&root.join("escape/nested"), 1024).is_err());
        // Remove the junction explicitly; never recursively clean its target.
        fs::remove_dir(root.join("escape")).unwrap();
    }

    #[test]
    fn intermediate_replacement_does_not_redirect_open_handle() {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("root");
        let outside = parent.path().join("outside");
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::create_dir(&outside).unwrap();
        fs::write(root.join("sub/file"), b"approved").unwrap();
        fs::write(outside.join("file"), b"outside sentinel").unwrap();
        let policy = Policy::new(&root, 1024).unwrap();
        let mut file = open_confined_with(&policy.root_handle, Path::new("sub/file"), |i| {
            if i == 0 {
                fs::rename(root.join("sub"), root.join("old")).unwrap();
                junction(&root.join("sub"), &outside);
            }
        })
        .unwrap();
        let mut contents = String::new();
        file.read_to_string(&mut contents).unwrap();
        assert_eq!(contents, "approved");
        assert_eq!(inspect(&policy, Path::new("sub/file")).exit_code, 4);
        fs::remove_dir(root.join("sub")).unwrap();
    }

    #[test]
    fn root_handle_survives_path_replacement() {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("root");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("file"), b"%PDF-1.7").unwrap();
        let policy = Policy::new(&root, 1024).unwrap();
        fs::rename(&root, parent.path().join("old")).unwrap();
        fs::create_dir(&root).unwrap();
        fs::write(root.join("file"), b"GIF89a").unwrap();
        assert_eq!(
            inspect(&policy, Path::new("file")).input.detected_format,
            Some(Format::Pdf)
        );
    }

    #[test]
    fn leaf_and_directory_symlinks_are_rejected_when_privilege_available() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("file"), b"ok").unwrap();
        if let Err(error) = std::os::windows::fs::symlink_file("file", dir.path().join("link")) {
            // Windows may disable unprivileged symlinks. Junction tests above
            // remain mandatory and are never silently skipped.
            if error.raw_os_error() == Some(1314) {
                eprintln!("SKIPPED symlink fixture: Windows symlink privilege is unavailable");
                return;
            }
            panic!("symlink fixture failed: {error}");
        }
        std::os::windows::fs::symlink_dir(".", dir.path().join("linked_dir")).unwrap();
        let policy = Policy::new(dir.path(), 1024).unwrap();
        for name in ["link", "linked_dir/file"] {
            assert_eq!(inspect(&policy, Path::new(name)).exit_code, 4);
        }
    }

    #[test]
    fn non_unicode_utf16_filename_is_inspectable() {
        let dir = tempfile::tempdir().unwrap();
        let name = std::ffi::OsString::from_wide(&[b'f' as u16, 0xd800]);
        fs::write(dir.path().join(&name), b"%PDF-1.7").unwrap();
        let policy = Policy::new(dir.path(), 1024).unwrap();
        assert_eq!(
            inspect(&policy, Path::new(&name)).input.detected_format,
            Some(Format::Pdf)
        );
    }
}
