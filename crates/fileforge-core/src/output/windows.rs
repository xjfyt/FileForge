//! Local NTFS, held-handle no-replace hard-link publication.
//!
//! Staging has a name but denies all sharing and is deleted on close. Neither
//! publication nor cleanup ever reopens that name. Unlike Unix, Windows has no
//! documented unprivileged directory-fsync contract, so a completed publication
//! is reported as PublishedNotDurable, never as durable success.
use super::*;
use std::fs::File;
use std::mem::{offset_of, size_of};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::ptr::{null, null_mut};
use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows_sys::Wdk::Storage::FileSystem::{
    FileFsDeviceInformation, FileLinkInformation, NtCreateFile, NtQueryVolumeInformationFile,
    NtSetInformationFile, FILE_CREATE, FILE_DELETE_ON_CLOSE, FILE_LINK_INFORMATION,
    FILE_NON_DIRECTORY_FILE, FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT,
};
use windows_sys::Win32::Foundation::{RtlNtStatusToDosError, OBJ_CASE_INSENSITIVE, UNICODE_STRING};
use windows_sys::Win32::Storage::FileSystem::{
    GetVolumeInformationByHandleW, DELETE, FILE_ATTRIBUTE_TEMPORARY, FILE_GENERIC_READ,
    FILE_GENERIC_WRITE,
};
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

fn status_error(status: i32) -> io::Error {
    // SAFETY: conversion accepts any NTSTATUS value.
    io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(status) } as i32)
}
fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

pub(super) fn open_root(path: &Path) -> io::Result<File> {
    if path.as_os_str().is_empty() {
        return Err(invalid("output root must not be empty"));
    }
    let (_, directory) = crate::windows::open_root(path).map_err(|error| {
        if error.code == "security_rejected" {
            invalid(error.message)
        } else {
            io::Error::other(error.message)
        }
    })?;
    require_local_ntfs(&directory)?;
    directory.try_clone()
}

fn require_local_ntfs(directory: &File) -> io::Result<()> {
    // FILE_FS_DEVICE_INFORMATION has two ULONG fields. Keep its native C layout
    // without importing the much larger WDK SystemServices feature surface.
    #[repr(C)]
    #[derive(Default)]
    struct DeviceInformation {
        device_type: u32,
        characteristics: u32,
    }
    let mut device = DeviceInformation::default();
    let mut io_status = IO_STATUS_BLOCK::default();
    // SAFETY: live synchronous handle and writable correctly sized buffer.
    let status = unsafe {
        NtQueryVolumeInformationFile(
            directory.as_raw_handle(),
            &mut io_status,
            (&mut device as *mut DeviceInformation).cast(),
            size_of::<DeviceInformation>() as u32,
            FileFsDeviceInformation,
        )
    };
    if status != 0 {
        return Err(status_error(status));
    }
    // FILE_DEVICE_DISK / FILE_DEVICE_DISK_FILE_SYSTEM; FILE_REMOTE_DEVICE and
    // FILE_REMOTE_DEVICE_VSMB. Drive letters and FILE_TYPE_DISK alone do NOT
    // establish locality, including mapped network drives.
    if !matches!(device.device_type, 7 | 8) || device.characteristics & (0x10 | 0x80000) != 0 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "output requires local NTFS",
        ));
    }
    let mut filesystem = [0_u16; 32];
    // SAFETY: live handle; unused output pointers are explicitly nullable.
    if unsafe {
        GetVolumeInformationByHandleW(
            directory.as_raw_handle(),
            null_mut(),
            0,
            null_mut(),
            null_mut(),
            null_mut(),
            filesystem.as_mut_ptr(),
            filesystem.len() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    if filesystem[..5] != [b'N' as u16, b'T' as u16, b'F' as u16, b'S' as u16, 0] {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "output requires local NTFS",
        ));
    }
    Ok(())
}

fn staging_file(directory: &File) -> io::Result<File> {
    // UUID collisions fail closed; there is no reopen-existing fallback.
    let name = format!(".fileforge-{}.tmp", uuid::Uuid::new_v4());
    let mut units: Vec<u16> = name.encode_utf16().collect();
    let mut name = UNICODE_STRING {
        Length: (units.len() * 2) as u16,
        MaximumLength: (units.len() * 2) as u16,
        Buffer: units.as_mut_ptr(),
    };
    let attributes = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: directory.as_raw_handle(),
        ObjectName: &mut name,
        Attributes: OBJ_CASE_INSENSITIVE,
        SecurityDescriptor: null_mut(),
        SecurityQualityOfService: null_mut(),
    };
    let mut io_status = IO_STATUS_BLOCK::default();
    let mut handle = null_mut();
    // SAFETY: synchronous call with live pointers, one generated leaf, and held
    // directory handle. FILE_CREATE cannot open an attacker-created entry.
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            FILE_GENERIC_READ | FILE_GENERIC_WRITE | DELETE,
            &attributes,
            &mut io_status,
            null(),
            FILE_ATTRIBUTE_TEMPORARY,
            0,
            FILE_CREATE,
            FILE_NON_DIRECTORY_FILE
                | FILE_OPEN_REPARSE_POINT
                | FILE_SYNCHRONOUS_IO_NONALERT
                | FILE_DELETE_ON_CLOSE,
            null(),
            0,
        )
    };
    if status != 0 {
        return Err(status_error(status));
    }
    // SAFETY: NtCreateFile returned a fresh owned synchronous handle.
    Ok(unsafe { File::from_raw_handle(handle) })
}

fn link(directory: &File, source: &File, name: &[u16]) -> Result<(), PublishError> {
    let bytes = (offset_of!(FILE_LINK_INFORMATION, FileName) + name.len() * 2)
        .max(size_of::<FILE_LINK_INFORMATION>());
    // usize allocation supplies alignment for FILE_LINK_INFORMATION. It also
    // provides enough room for the flexible UTF-16 array, without truncation.
    let mut storage = vec![0_usize; bytes.div_ceil(size_of::<usize>())];
    let info = storage.as_mut_ptr().cast::<FILE_LINK_INFORMATION>();
    // SAFETY: aligned, zero-initialized, sufficiently sized allocation. FALSE
    // ReplaceIfExists is retained; target is exactly one validated native leaf.
    unsafe {
        (*info).RootDirectory = directory.as_raw_handle();
        (*info).FileNameLength = (name.len() * 2) as u32;
        std::ptr::copy_nonoverlapping(name.as_ptr(), (*info).FileName.as_mut_ptr(), name.len());
    }
    let mut io_status = IO_STATUS_BLOCK::default();
    // SAFETY: live source handle and initialized variable-length information.
    let status = unsafe {
        NtSetInformationFile(
            source.as_raw_handle(),
            &mut io_status,
            info.cast(),
            bytes as u32,
            FileLinkInformation,
        )
    };
    classify_link_status(status)
}

fn classify_link_status(status: i32) -> Result<(), PublishError> {
    match status as u32 {
        0 => Ok(()),
        // Explicit rejection statuses, not arbitrary transport/storage failures.
        // Keep this conservative: any unrecognized result must be reconciled.
        0xc0000035 | 0xc0000022 | 0xc000000d | 0xc0000033 | 0xc00000bb | 0xc0000004
        | 0xc00000ba | 0xc0000265 => Err(PublishError::NotPublished(status_error(status))),
        _ => Err(PublishError::PublicationUnknown(status_error(status))),
    }
}

pub(super) fn publish<F>(directory: &File, name: &Path, write: F) -> Result<(), PublishError>
where
    F: FnOnce(&mut dyn Write) -> io::Result<()>,
{
    use PublishError::{NotPublished, PublishedNotDurable};
    let units = crate::windows::name_units(name.as_os_str())
        .map_err(|error| NotPublished(invalid(error.message)))?;
    let mut staging = staging_file(directory).map_err(NotPublished)?;
    // Unwinding or returning here closes the only staging handle, deleting its
    // original link. Exclusive sharing prevents source replacement and reads.
    write(&mut staging).map_err(NotPublished)?;
    staging.flush().map_err(NotPublished)?;
    staging.sync_all().map_err(NotPublished)?;
    link(directory, &staging, &units)?;
    // DELETE_ON_CLOSE removes the opened staging link, NOT the newly made link.
    drop(staging);
    Err(PublishedNotDurable(io::Error::new(
        io::ErrorKind::Unsupported,
        "complete output published on NTFS; Windows directory durability is unconfirmed",
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::windows::ffi::OsStringExt;
    use std::sync::{Arc, Barrier};

    fn published(result: Result<(), PublishError>) {
        assert!(
            matches!(result, Err(PublishError::PublishedNotDurable(_))),
            "{result:?}"
        );
    }
    fn junction(link: &Path, target: &Path) {
        let output = std::process::Command::new("cmd.exe")
            .args(["/D", "/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "junction fixture failed: {output:?}"
        );
    }

    #[test]
    fn unknown_statuses_never_claim_no_publication() {
        for status in [0x103_u32, 0x40000000, 0xc0000185, 0xc0000001] {
            assert!(matches!(
                classify_link_status(status as i32),
                Err(PublishError::PublicationUnknown(_))
            ));
        }
        assert!(classify_link_status(0).is_ok());
        assert!(matches!(classify_link_status(0xc0000035_u32 as i32),
            Err(PublishError::NotPublished(error)) if error.kind() == io::ErrorKind::AlreadyExists));
    }

    #[test]
    fn complete_link_survives_delete_on_close_and_staging_is_exclusive() {
        let dir = tempfile::tempdir().unwrap();
        let root = OutputRoot::open(dir.path()).unwrap();
        published(root.publish(Path::new("complete"), |writer| {
            writer.write_all(b"complete output")?;
            assert!(!dir.path().join("complete").exists());
            let entries: Vec<_> = fs::read_dir(dir.path())?.collect::<Result<_, _>>()?;
            assert_eq!(entries.len(), 1);
            let staging = entries[0].path();
            assert!(fs::read(&staging).is_err());
            assert!(fs::write(&staging, b"substitution").is_err());
            assert!(fs::remove_file(&staging).is_err());
            assert!(fs::rename(&staging, dir.path().join("stolen")).is_err());
            Ok(())
        }));
        assert_eq!(
            fs::read(dir.path().join("complete")).unwrap(),
            b"complete output"
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn single_character_leaf_has_valid_native_buffer_size() {
        let dir = tempfile::tempdir().unwrap();
        let root = OutputRoot::open(dir.path()).unwrap();
        published(root.publish(Path::new("x"), |w| w.write_all(b"x")));
        assert_eq!(fs::read(dir.path().join("x")).unwrap(), b"x");
    }

    #[test]
    fn errors_and_panics_delete_staging_without_publication() {
        let dir = tempfile::tempdir().unwrap();
        let root = OutputRoot::open(dir.path()).unwrap();
        let result = root.publish(Path::new("error"), |writer| {
            writer.write_all(b"partial")?;
            Err(io::Error::other("callback failed"))
        });
        assert!(matches!(result, Err(PublishError::NotPublished(_))));
        let result = std::panic::catch_unwind(|| {
            root.publish(Path::new("panic"), |writer| {
                writer.write_all(b"partial")?;
                panic!("callback panicked")
            })
        });
        assert!(result.is_err());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn refuses_file_directory_and_junction_collisions() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("file"), b"sentinel").unwrap();
        fs::hard_link(dir.path().join("file"), dir.path().join("hardlink")).unwrap();
        fs::create_dir(dir.path().join("directory")).unwrap();
        junction(&dir.path().join("junction"), outside.path());
        let root = OutputRoot::open(dir.path()).unwrap();
        for name in ["file", "hardlink", "directory", "junction"] {
            assert!(
                matches!(
                    root.publish(Path::new(name), |w| w.write_all(b"bad")),
                    Err(PublishError::NotPublished(_))
                ),
                "{name}"
            );
        }
        assert_eq!(fs::read(dir.path().join("file")).unwrap(), b"sentinel");
        assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 4);
        fs::remove_dir(dir.path().join("junction")).unwrap();
    }

    #[test]
    fn root_and_ancestor_junctions_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::create_dir(outside.path().join("nested")).unwrap();
        junction(&dir.path().join("junction"), outside.path());
        assert!(OutputRoot::open(&dir.path().join("junction")).is_err());
        assert!(OutputRoot::open(&dir.path().join("junction/nested")).is_err());
        assert!(OutputRoot::open(&dir.path().join("..")).is_err());
        assert!(OutputRoot::open(Path::new(r"\\server\share")).is_err());
        fs::remove_dir(dir.path().join("junction")).unwrap();
    }

    #[test]
    fn refuses_aliases_streams_and_nested_names_before_writing() {
        let dir = tempfile::tempdir().unwrap();
        let root = OutputRoot::open(dir.path()).unwrap();
        for name in [
            "", ".", "..", "a/b", r"a\b", "NUL", "COM1.txt", "x:stream", "x.", "x ", "x\0y",
            r"C:\out",
        ] {
            assert!(
                matches!(root.publish(Path::new(name), |_| panic!("must not write")),
                Err(PublishError::NotPublished(error)) if error.kind() == io::ErrorKind::InvalidInput),
                "{name:?}"
            );
        }
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn pinned_root_survives_path_replacement_and_preserves_utf16() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("root");
        let old = dir.path().join("old");
        fs::create_dir(&path).unwrap();
        let root = OutputRoot::open(&path).unwrap();
        fs::rename(&path, &old).unwrap();
        fs::create_dir(&path).unwrap();
        let name = std::ffi::OsString::from_wide(&[b'o' as u16, 0xd800]);
        published(root.publish(Path::new(&name), |w| w.write_all(b"pinned")));
        assert_eq!(fs::read(old.join(&name)).unwrap(), b"pinned");
        assert_eq!(fs::read_dir(&path).unwrap().count(), 0);
    }

    #[test]
    fn concurrent_publishers_have_one_complete_winner() {
        let dir = tempfile::tempdir().unwrap();
        let root = Arc::new(OutputRoot::open(dir.path()).unwrap());
        let barrier = Arc::new(Barrier::new(8));
        let workers: Vec<_> = (0_u8..8)
            .map(|byte| {
                let root = root.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    root.publish(Path::new("winner"), |w| {
                        w.write_all(&[byte; 4096])?;
                        barrier.wait();
                        Ok(())
                    })
                })
            })
            .collect();
        let mut wins = 0;
        for worker in workers {
            match worker.join().unwrap() {
                Err(PublishError::PublishedNotDurable(_)) => wins += 1,
                Err(PublishError::NotPublished(error))
                    if error.kind() == io::ErrorKind::AlreadyExists => {}
                other => panic!("unexpected result: {other:?}"),
            }
        }
        assert_eq!(wins, 1);
        let data = fs::read(dir.path().join("winner")).unwrap();
        assert_eq!(data.len(), 4096);
        assert!(data.iter().all(|byte| *byte == data[0]));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
