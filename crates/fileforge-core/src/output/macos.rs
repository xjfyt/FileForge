//! Experimental local APFS publication. Named staging requires an owner-controlled
//! root: no group/other write bits and no extended ACL. Same-UID/privileged actors
//! and permission changes by trusted code during publication are out of scope.
//! A successful link is atomic, but directory/crash durability is NOT claimed.
use super::*;
use std::ffi::{CStr, CString};
use std::fs::File;
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
use std::path::Component;

const DIRECTORY_FLAGS: i32 =
    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;

// Darwin's ACL API is not exposed by libc. Signatures/constants are from Apple's
// Libc/include/sys/acl.h; opaque allocations are only handled by that API.
unsafe extern "C" {
    fn acl_get_fd_np(fd: libc::c_int, kind: libc::c_int) -> *mut libc::c_void;
    fn acl_valid(acl: *mut libc::c_void) -> libc::c_int;
    fn acl_get_entry(
        acl: *mut libc::c_void,
        entry_id: libc::c_int,
        entry: *mut *mut libc::c_void,
    ) -> libc::c_int;
    fn acl_free(acl: *mut libc::c_void) -> libc::c_int;
    #[cfg(test)]
    fn acl_init(count: libc::c_int) -> *mut libc::c_void;
    #[cfg(test)]
    fn acl_set_fd(fd: libc::c_int, acl: *mut libc::c_void) -> libc::c_int;
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}
fn unsupported(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message)
}
fn open_at(parent: RawFd, name: &CStr, flags: i32, mode: libc::mode_t) -> io::Result<File> {
    // SAFETY: live descriptor/AT_FDCWD, terminated string, owned new descriptor.
    let fd = unsafe { libc::openat(parent, name.as_ptr(), flags, mode as libc::c_uint) };
    if fd < 0 {
        Err(io::Error::last_os_error())
    } else {
        // SAFETY: successful openat returned a fresh owned descriptor.
        Ok(unsafe { File::from_raw_fd(fd) })
    }
}
fn require_no_acl(file: &File) -> io::Result<()> {
    // SAFETY: live fd; 0x100 is Darwin ACL_TYPE_EXTENDED.
    let acl = unsafe { acl_get_fd_np(file.as_raw_fd(), 0x100) };
    if acl.is_null() {
        let error = io::Error::last_os_error();
        // Darwin Libc acl_get_fd_np uses fstatx_np on this already-open local
        // APFS descriptor, then filesec_get_property(FILESEC_ACL). ENOENT is
        // that property's documented absence sentinel, not a pathname lookup.
        // An absent ACL and a valid empty ACL are both allowed; every other
        // retrieval error is refused. No path is reopened or ACL modified.
        return if error.raw_os_error() == Some(libc::ENOENT) {
            Ok(())
        } else {
            Err(error)
        };
    }
    // SAFETY: acl is the valid allocated object returned by the system API.
    let result = unsafe {
        if acl_valid(acl) != 0 {
            Err(io::Error::last_os_error())
        } else {
            let mut entry = std::ptr::null_mut();
            let rc = acl_get_entry(acl, 0, &mut entry); // ACL_FIRST_ENTRY
            let error = io::Error::last_os_error();
            // Unlike Linux, Darwin returns 0 for an entry and -1/EINVAL for
            // an empty valid ACL. Any other result must fail closed.
            if rc == -1 && error.raw_os_error() == Some(libc::EINVAL) {
                Ok(())
            } else if rc == 0 {
                Err(unsupported(
                    "macOS output requires a root without extended ACL entries",
                ))
            } else {
                Err(error)
            }
        }
    };
    // SAFETY: release the allocation exactly once, after its final use.
    unsafe { acl_free(acl) };
    result
}
fn require_owner_control(file: &File) -> io::Result<()> {
    let metadata = file.metadata()?;
    // SAFETY: geteuid has no memory preconditions.
    if metadata.uid() != unsafe { libc::geteuid() } || metadata.mode() & 0o022 != 0 {
        return Err(unsupported(
            "macOS output requires an effective-user-owned root without group/other write permission",
        ));
    }
    require_no_acl(file)
}
fn require_local_apfs(file: &File) -> io::Result<()> {
    let mut status = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: live fd and correctly sized writable storage.
    if unsafe { libc::fstatfs(file.as_raw_fd(), status.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: successful fstatfs initializes the structure.
    let status = unsafe { status.assume_init() };
    let kind: Vec<u8> = status.f_fstypename.iter().map(|c| *c as u8).collect();
    if !supported_mount(status.f_flags, &kind) {
        return Err(unsupported("macOS output requires local APFS"));
    }
    Ok(())
}
fn supported_mount(flags: u32, kind: &[u8]) -> bool {
    flags & libc::MNT_LOCAL as u32 != 0
        && flags & libc::MNT_IGNORE_OWNERSHIP as u32 == 0
        && kind.starts_with(b"apfs\0")
}
pub(super) fn open_root(path: &Path) -> io::Result<File> {
    if path.as_os_str().is_empty() {
        return Err(invalid("output root must not be empty"));
    }
    let base = if path.is_absolute() { c"/" } else { c"." };
    let mut directory = open_at(libc::AT_FDCWD, base, DIRECTORY_FLAGS, 0)?;
    for component in path.components() {
        match component {
            Component::RootDir | Component::CurDir => {}
            Component::Normal(name) => {
                let name = CString::new(name.as_bytes()).map_err(|_| invalid("NUL in root"))?;
                directory = open_at(directory.as_raw_fd(), &name, DIRECTORY_FLAGS, 0)?;
            }
            _ => return Err(invalid("parent traversal is not allowed in output root")),
        }
    }
    require_local_apfs(&directory)?;
    require_owner_control(&directory)?;
    Ok(directory)
}

struct Staging<'a> {
    root: &'a File,
    name: CString,
    directory: File,
}
impl<'a> Staging<'a> {
    fn create(root: &'a File) -> io::Result<Self> {
        let name = CString::new(format!(".fileforge-{}", uuid::Uuid::new_v4())).unwrap();
        // SAFETY: root and name remain live. mkdirat never replaces an entry.
        if unsafe { libc::mkdirat(root.as_raw_fd(), name.as_ptr(), 0o700) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // Root ownership/no-write/no-ACL checks rule out substitution by other
        // users between mkdirat/openat. Same-UID actors are explicitly excluded.
        // If opening fails, leave the name alone rather than unlink by guess.
        let directory = open_at(root.as_raw_fd(), &name, DIRECTORY_FLAGS, 0)?;
        let staging = Self {
            root,
            name,
            directory,
        };
        require_owner_control(&staging.directory)?;
        if staging.directory.metadata()?.mode() & 0o077 != 0 {
            return Err(unsupported("macOS staging directory is not private"));
        }
        Ok(staging)
    }
}
impl Drop for Staging<'_> {
    fn drop(&mut self) {
        // No recursive deletion and no pathname traversal. Under the documented
        // owner-control invariant, only this operation can modify this directory.
        // Best effort: termination or filesystem errors may leave named residue.
        // SAFETY: pinned staging fd and fixed leaf; unlink does not follow links.
        unsafe { libc::unlinkat(self.directory.as_raw_fd(), c"payload".as_ptr(), 0) };
        let mut status = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: valid fd/name/buffer; no-follow prevents symlink substitution.
        let rc = unsafe {
            libc::fstatat(
                self.root.as_raw_fd(),
                self.name.as_ptr(),
                status.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if rc != 0 {
            return;
        }
        // SAFETY: successful fstatat initialized status.
        let status = unsafe { status.assume_init() };
        let Ok(held) = self.directory.metadata() else {
            return;
        };
        if status.st_dev as u64 != held.dev() || status.st_ino != held.ino() {
            return;
        }
        // This comparison is defense in depth, NOT a race-proof unlink-by-fd.
        // Owner control is required throughout; no guarantee against same-UID
        // rename races is made. AT_REMOVEDIR never recursively removes contents.
        // SAFETY: pinned root and known leaf, as above.
        unsafe {
            libc::unlinkat(
                self.root.as_raw_fd(),
                self.name.as_ptr(),
                libc::AT_REMOVEDIR,
            )
        };
    }
}

pub(super) fn publish<F>(root: &File, name: &Path, write: F) -> Result<(), PublishError>
where
    F: FnOnce(&mut dyn Write) -> io::Result<()>,
{
    publish_with_ops(root, name, write, File::sync_all, link)
}
fn publish_with_ops<F, S, L>(
    root: &File,
    name: &Path,
    write: F,
    sync: S,
    publish_link: L,
) -> Result<(), PublishError>
where
    F: FnOnce(&mut dyn Write) -> io::Result<()>,
    S: FnOnce(&File) -> io::Result<()>,
    L: FnOnce(&File, &File, &CStr) -> io::Result<()>,
{
    use PublishError::{NotPublished, PublishedNotDurable};
    let bytes = name.as_os_str().as_bytes();
    if bytes.is_empty()
        || bytes == b"."
        || bytes == b".."
        || bytes.contains(&b'/')
        || bytes.contains(&b'\\')
    {
        return Err(NotPublished(invalid("output must be a single leaf name")));
    }
    let name = CString::new(bytes).map_err(|_| NotPublished(invalid("NUL in output name")))?;
    require_owner_control(root).map_err(NotPublished)?;
    let staging = Staging::create(root).map_err(NotPublished)?;
    let mut payload = open_at(
        staging.directory.as_raw_fd(),
        c"payload",
        libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_RDWR,
        0o600,
    )
    .map_err(NotPublished)?;
    write(&mut payload).map_err(NotPublished)?;
    payload.flush().map_err(NotPublished)?;
    sync(&payload).map_err(NotPublished)?;
    require_owner_control(root).map_err(NotPublished)?;
    publish_link(&staging.directory, root, &name).map_err(classify_link_error)?;
    // Do not remove the final name, even on cleanup or later errors. fsync on
    // the file does not establish directory or hardware-cache durability here.
    Err(PublishedNotDurable(unsupported(
        "macOS output linked; directory/crash durability is not verified",
    )))
}
fn link(source: &File, root: &File, name: &CStr) -> io::Result<()> {
    // SAFETY: held descriptors and terminated strings. Source is within private
    // staging; linkat is atomic no-replace, not a check-then-rename operation.
    if unsafe {
        libc::linkat(
            source.as_raw_fd(),
            c"payload".as_ptr(),
            root.as_raw_fd(),
            name.as_ptr(),
            0,
        )
    } != 0
    {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
fn classify_link_error(error: io::Error) -> PublishError {
    match error.raw_os_error() {
        Some(
            libc::EEXIST
            | libc::EACCES
            | libc::EPERM
            | libc::ENOSPC
            | libc::EDQUOT
            | libc::EMLINK
            | libc::ENAMETOOLONG
            | libc::EROFS
            | libc::EOPNOTSUPP
            | libc::EXDEV
            | libc::ENOENT
            | libc::ENOTDIR
            | libc::ELOOP
            | libc::EINVAL,
        ) => PublishError::NotPublished(error),
        _ => PublishError::PublicationUnknown(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::sync::{Arc, Barrier};

    // macOS /var and /tmp are symlinks. Canonicalize only the test fixture path;
    // production root opening intentionally rejects symlink components.
    fn fixture() -> (tempfile::TempDir, std::path::PathBuf, OutputRoot) {
        let temp = tempfile::tempdir().unwrap();
        let path = fs::canonicalize(temp.path()).unwrap();
        let root = OutputRoot::open(&path).unwrap();
        (temp, path, root)
    }
    fn assert_published(result: Result<(), PublishError>) {
        assert!(
            matches!(result, Err(PublishError::PublishedNotDurable(_))),
            "{result:?}"
        );
    }
    #[test]
    fn rejects_remote_unknown_and_ownership_ignoring_mounts() {
        let local = libc::MNT_LOCAL as u32;
        assert!(supported_mount(local, b"apfs\0"));
        assert!(!supported_mount(0, b"apfs\0"));
        assert!(!supported_mount(local, b"hfs\0"));
        assert!(!supported_mount(local, b"apfsx\0"));
        assert!(!supported_mount(
            local | libc::MNT_IGNORE_OWNERSHIP as u32,
            b"apfs\0"
        ));
    }
    #[test]
    fn publishes_complete_private_file_and_cleans_staging() {
        let (_temp, path, root) = fixture();
        assert_published(root.publish(Path::new("result"), |w| {
            w.write_all(b"complete")?;
            assert!(!path.join("result").exists());
            let entries: Vec<_> = fs::read_dir(&path)?.collect::<io::Result<_>>()?;
            assert_eq!(entries.len(), 1);
            let staging = entries[0].path();
            assert_eq!(fs::metadata(&staging)?.mode() & 0o777, 0o700);
            assert_eq!(fs::metadata(staging.join("payload"))?.mode() & 0o777, 0o600);
            Ok(())
        }));
        assert_eq!(fs::read(path.join("result")).unwrap(), b"complete");
        assert_eq!(
            fs::metadata(path.join("result")).unwrap().mode() & 0o777,
            0o600
        );
        assert_eq!(fs::read_dir(path).unwrap().count(), 1);
    }
    #[test]
    fn collisions_never_replace_any_existing_entry() {
        let (_temp, path, root) = fixture();
        fs::write(path.join("file"), b"old").unwrap();
        fs::hard_link(path.join("file"), path.join("hardlink")).unwrap();
        fs::create_dir(path.join("directory")).unwrap();
        symlink("missing", path.join("symlink")).unwrap();
        for name in ["file", "hardlink", "directory", "symlink"] {
            assert!(
                matches!(root.publish(Path::new(name), |w| w.write_all(b"new")), Err(PublishError::NotPublished(e)) if e.kind() == io::ErrorKind::AlreadyExists)
            );
        }
        assert_eq!(fs::read(path.join("file")).unwrap(), b"old");
        assert_eq!(
            fs::read_link(path.join("symlink")).unwrap(),
            Path::new("missing")
        );
        assert_eq!(fs::read_dir(path).unwrap().count(), 4);
    }
    #[test]
    fn callback_error_and_unwind_clean_up_without_final_name() {
        let (_temp, path, root) = fixture();
        assert!(matches!(
            root.publish(Path::new("failure"), |w| {
                w.write_all(b"partial")?;
                Err(io::Error::other("callback"))
            }),
            Err(PublishError::NotPublished(_))
        ));
        assert!(std::panic::catch_unwind(
            || root.publish(Path::new("panic"), |_| panic!("injected"))
        )
        .is_err());
        assert_eq!(fs::read_dir(path).unwrap().count(), 0);
    }
    #[test]
    fn rejects_invalid_names_symlink_roots_and_writable_roots() {
        let (_temp, path, root) = fixture();
        for name in ["", ".", "..", "a/b", "a\\b", "a\0b", "a/"] {
            assert!(matches!(
                root.publish(Path::new(name), |_| panic!("invalid callback")),
                Err(PublishError::NotPublished(_))
            ));
        }
        symlink("missing", path.join("link")).unwrap();
        assert!(OutputRoot::open(&path.join("link")).is_err());
        symlink(&path, path.join("self-link")).unwrap();
        assert!(OutputRoot::open(&path.join("self-link/child")).is_err());
        assert!(OutputRoot::open(&path.join("..")).is_err());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o770)).unwrap();
        assert_eq!(
            OutputRoot::open(&path).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
        assert!(matches!(
            root.publish(Path::new("blocked"), |_| panic!("unsafe callback")),
            Err(PublishError::NotPublished(_))
        ));
    }
    #[test]
    fn root_path_replacement_does_not_redirect_publication() {
        let (_temp, parent, _) = fixture();
        let path = parent.join("root");
        let moved = parent.join("moved");
        fs::create_dir(&path).unwrap();
        let root = OutputRoot::open(&path).unwrap();
        assert_published(root.publish(Path::new("result"), |w| {
            fs::rename(&path, &moved)?;
            fs::create_dir(&path)?;
            w.write_all(b"pinned")
        }));
        assert_eq!(fs::read(moved.join("result")).unwrap(), b"pinned");
        assert_eq!(fs::read_dir(&path).unwrap().count(), 0);
        assert_eq!(fs::read_dir(&moved).unwrap().count(), 1);
    }
    #[test]
    fn cleanup_does_not_remove_replaced_staging_directory() {
        let (_temp, path, root) = fixture();
        assert!(matches!(
            root.publish(Path::new("failure"), |_| {
                let staging = fs::read_dir(&path)?.next().unwrap()?.path();
                fs::rename(&staging, path.join("moved"))?;
                fs::create_dir(&staging)?;
                Err(io::Error::other(
                    "injected namespace substitution by trusted same-UID code",
                ))
            }),
            Err(PublishError::NotPublished(_))
        ));
        // The pinned original is emptied; the replacement is not removed.
        assert_eq!(fs::read_dir(path.join("moved")).unwrap().count(), 0);
        assert_eq!(fs::read_dir(&path).unwrap().count(), 2);
    }
    #[test]
    fn concurrent_publishers_have_one_complete_winner() {
        let (_temp, path, root) = fixture();
        let root = Arc::new(root);
        let barrier = Arc::new(Barrier::new(8));
        let workers: Vec<_> = (0..8u8)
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
        let mut winners = 0;
        for worker in workers {
            match worker.join().unwrap() {
                Err(PublishError::PublishedNotDurable(_)) => winners += 1,
                Err(PublishError::NotPublished(e)) if e.kind() == io::ErrorKind::AlreadyExists => {}
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(winners, 1);
        let bytes = fs::read(path.join("winner")).unwrap();
        assert_eq!(bytes.len(), 4096);
        assert!(bytes.iter().all(|b| *b == bytes[0]));
        assert_eq!(fs::read_dir(path).unwrap().count(), 1);
    }
    #[test]
    fn injected_sync_and_link_outcomes_are_truthful() {
        for stage in 0..4 {
            let (_temp, path, root) = fixture();
            let result = publish_with_ops(
                &root.directory,
                Path::new("result"),
                |w| w.write_all(b"complete"),
                |file| {
                    if stage == 0 {
                        Err(io::Error::other("sync"))
                    } else {
                        file.sync_all()
                    }
                },
                |source, root, name| match stage {
                    1 => Err(io::Error::from_raw_os_error(libc::EEXIST)),
                    2 => {
                        link(source, root, name)?;
                        Err(io::Error::from_raw_os_error(libc::EIO))
                    }
                    _ => link(source, root, name),
                },
            );
            match stage {
                0 | 1 => {
                    assert!(matches!(result, Err(PublishError::NotPublished(_))));
                    assert!(!path.join("result").exists());
                }
                2 => {
                    assert!(matches!(result, Err(PublishError::PublicationUnknown(_))));
                    assert_eq!(fs::read(path.join("result")).unwrap(), b"complete");
                }
                _ => assert_published(result),
            }
            assert_eq!(
                fs::read_dir(path).unwrap().count(),
                if stage < 2 { 0 } else { 1 }
            );
        }
    }
    #[test]
    fn absent_and_allocated_empty_acls_are_accepted() {
        let (_temp, path, root) = fixture();
        let status = std::process::Command::new("/bin/chmod")
            .arg("-N")
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        require_no_acl(&root.directory).unwrap();
        // SAFETY: system ACL allocation, live fd, allocation freed exactly once.
        unsafe {
            let acl = acl_init(0);
            assert!(!acl.is_null());
            let result = acl_set_fd(root.directory.as_raw_fd(), acl);
            acl_free(acl);
            assert_eq!(result, 0);
        }
        require_no_acl(&root.directory).unwrap();
        assert_published(root.publish(Path::new("result"), |w| w.write_all(b"empty ACL")));
    }
    #[test]
    fn rejects_extended_acl_even_when_mode_is_private() {
        let (_temp, path, _) = fixture();
        let status = std::process::Command::new("/bin/chmod")
            .arg("+a")
            .arg("everyone allow readattr")
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success(), "native ACL fixture setup must succeed");
        assert_eq!(
            OutputRoot::open(&path).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
    }
    #[test]
    fn native_non_utf8_leaf_is_lossless() {
        let (_temp, path, root) = fixture();
        let name = Path::new(std::ffi::OsStr::from_bytes(b"native-\xff"));
        // APFS may reject non-UTF-8 names. A rejection is not a lossy substitute.
        match root.publish(name, |w| w.write_all(b"bytes")) {
            Err(PublishError::PublishedNotDurable(_)) => {
                assert_eq!(fs::read(path.join(name)).unwrap(), b"bytes")
            }
            Err(PublishError::NotPublished(_) | PublishError::PublicationUnknown(_)) => {
                assert_eq!(fs::read_dir(path).unwrap().count(), 0)
            }
            other => panic!("{other:?}"),
        }
    }
}
