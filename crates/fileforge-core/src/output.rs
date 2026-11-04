//! Experimental, handle-relative atomic no-replace output publication.
//!
//! Used by opt-in CLI conversion file output. See `docs/atomic-output.md` for
//! the threat model, supported filesystem requirements, and durability limits.
use std::fmt;
use std::io::{self, Write};
use std::path::Path;

/// A pinned directory capability. Outputs are single leaf names in this exact
/// directory, even if its original pathname is subsequently replaced.
#[derive(Debug)]
pub struct OutputRoot {
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    directory: std::fs::File,
}

/// Publication errors distinguish failures before publication from failures
/// after the final name was created. Never blindly retry the latter.
#[derive(Debug)]
pub enum PublishError {
    NotPublished(io::Error),
    PublishedNotDurable(io::Error),
    /// Publication may have happened. Reconcile before retrying; never remove it.
    PublicationUnknown(io::Error),
}
impl fmt::Display for PublishError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PublicationUnknown(error) => {
                write!(f, "output publication outcome unknown: {error}")
            }
            Self::NotPublished(error) => write!(f, "output not published: {error}"),
            Self::PublishedNotDurable(error) => {
                write!(
                    f,
                    "output published, directory durability unconfirmed: {error}"
                )
            }
        }
    }
}
impl std::error::Error for PublishError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::NotPublished(error)
            | Self::PublishedNotDurable(error)
            | Self::PublicationUnknown(error) => Some(error),
        }
    }
}

impl OutputRoot {
    /// Open an existing directory without following any symlink component.
    /// Parent (`..`) components are rejected. No directories are created.
    /// Unsupported operating systems fail closed.
    pub fn open(path: &Path) -> io::Result<Self> {
        #[cfg(target_os = "linux")]
        {
            linux::open_root(path).map(|directory| Self { directory })
        }
        #[cfg(target_os = "macos")]
        {
            macos::open_root(path).map(|directory| Self { directory })
        }
        #[cfg(windows)]
        {
            windows::open_root(path).map(|directory| Self { directory })
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
        {
            let _ = path;
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "atomic output publication is implemented only for Linux, macOS and Windows",
            ))
        }
    }

    /// Write privately, flush and fsync the data, then atomically create `name`
    /// without replacing any existing entry (including a dangling symlink).
    /// Linux finally fsyncs the directory. macOS/Windows report PublishedNotDurable
    /// after linking because directory durability is not confirmed. The callback
    /// cannot access the staging handle. Callback errors/panics close staging.
    /// macOS uses a private named subdirectory in an owner-controlled APFS root.
    /// Linux staging is unnamed; Windows staging is exclusively held and deleted
    /// on close. An unknown publication outcome must be reconciled, not retried.
    ///
    /// Only a single normal leaf name is accepted; subdirectories, separators,
    /// NUL, `.` and `..` are rejected. Linux files have mode 0600, subject to umask;
    /// Windows files inherit the trusted output directory's ACL.
    pub fn publish<F>(&self, name: &Path, write: F) -> Result<(), PublishError>
    where
        F: FnOnce(&mut dyn Write) -> io::Result<()>,
    {
        #[cfg(target_os = "linux")]
        {
            linux::publish(&self.directory, name, write)
        }
        #[cfg(target_os = "macos")]
        {
            macos::publish(&self.directory, name, write)
        }
        #[cfg(windows)]
        {
            windows::publish(&self.directory, name, write)
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
        {
            let _ = (name, write);
            Err(PublishError::NotPublished(io::Error::new(
                io::ErrorKind::Unsupported,
                "atomic output publication is implemented only for Linux, macOS and Windows",
            )))
        }
    }
}

#[cfg(windows)]
mod windows;

#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::ffi::{CStr, CString};
    use std::fs::File;
    use std::os::fd::{AsRawFd, FromRawFd, RawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Component;

    fn invalid(message: &'static str) -> io::Error {
        io::Error::new(io::ErrorKind::InvalidInput, message)
    }
    fn open_at(parent: RawFd, name: &CStr, flags: i32, mode: libc::mode_t) -> io::Result<File> {
        // SAFETY: name is NUL-terminated; parent is a live fd or AT_FDCWD.
        // Ownership of a successful fresh fd is transferred exactly once.
        let fd = unsafe { libc::openat(parent, name.as_ptr(), flags, mode) };
        if fd < 0 {
            Err(io::Error::last_os_error())
        } else {
            // SAFETY: successful openat returned a new owned descriptor.
            Ok(unsafe { File::from_raw_fd(fd) })
        }
    }
    pub(super) fn open_root(path: &Path) -> io::Result<File> {
        if path.as_os_str().is_empty() {
            return Err(invalid("output root must not be empty"));
        }
        let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
        let base = if path.is_absolute() { c"/" } else { c"." };
        let mut directory = open_at(libc::AT_FDCWD, base, flags, 0)?;
        for component in path.components() {
            match component {
                Component::RootDir | Component::CurDir => {}
                Component::Normal(name) => {
                    let name = CString::new(name.as_bytes()).map_err(|_| invalid("NUL in root"))?;
                    directory = open_at(directory.as_raw_fd(), &name, flags, 0)?;
                }
                _ => return Err(invalid("parent traversal is not allowed in output root")),
            }
        }
        // Restrict to known in-kernel local filesystem implementations. Network
        // RPC and userspace filesystem failures can have ambiguous outcomes.
        let mut status = std::mem::MaybeUninit::<libc::statfs>::uninit();
        // SAFETY: directory is live and status points to writable statfs storage.
        if unsafe { libc::fstatfs(directory.as_raw_fd(), status.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: successful fstatfs initialized status.
        let kind = unsafe { status.assume_init() }.f_type;
        if !matches!(kind as u32, 0xef53 | 0x58465342 | 0x9123683e | 0x01021994) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "output requires Linux ext-family, XFS, Btrfs, or tmpfs",
            ));
        }
        Ok(directory)
    }
    pub(super) fn publish<F>(directory: &File, name: &Path, write: F) -> Result<(), PublishError>
    where
        F: FnOnce(&mut dyn Write) -> io::Result<()>,
    {
        publish_with_ops(directory, name, write, File::sync_all, link, File::sync_all)
    }
    fn publish_with_ops<F, S, L, D>(
        directory: &File,
        name: &Path,
        write: F,
        sync_file: S,
        create_link: L,
        sync_dir: D,
    ) -> Result<(), PublishError>
    where
        F: FnOnce(&mut dyn Write) -> io::Result<()>,
        S: FnOnce(&File) -> io::Result<()>,
        L: FnOnce(&File, &File, &CStr) -> io::Result<()>,
        D: FnOnce(&File) -> io::Result<()>,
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
        // O_TMPFILE without O_EXCL permits later linking. No visible temporary
        // pathname exists for another process to replace, link, or race.
        let mut staging = open_at(
            directory.as_raw_fd(),
            c".",
            libc::O_TMPFILE | libc::O_RDWR | libc::O_CLOEXEC,
            0o600,
        )
        .map_err(NotPublished)?;
        write(&mut staging).map_err(NotPublished)?;
        staging.flush().map_err(NotPublished)?;
        sync_file(&staging).map_err(NotPublished)?;
        create_link(&staging, directory, &name).map_err(NotPublished)?;
        // Do not remove the destination on error: another actor may already
        // have replaced it. Explicitly report the post-publication state.
        sync_dir(directory).map_err(PublishedNotDurable)
    }
    fn link(staging: &File, directory: &File, name: &CStr) -> io::Result<()> {
        link_with_primary(staging, directory, name, link_empty_path)
    }
    fn link_with_primary<F>(
        staging: &File,
        directory: &File,
        name: &CStr,
        primary: F,
    ) -> io::Result<()>
    where
        F: FnOnce(&File, &File, &CStr) -> io::Result<()>,
    {
        match primary(staging, directory, name) {
            Ok(()) => Ok(()),
            // Linux rejects AT_EMPTY_PATH before linking when the capability is
            // absent. Only these definite no-link failures permit another route.
            Err(error) if matches!(error.raw_os_error(), Some(libc::ENOENT | libc::EPERM)) => {
                let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
                let proc_root = open_at(libc::AT_FDCWD, c"/proc", flags, 0)?;
                let source = ProcFdSource::open(&proc_root, staging)?;
                source.link_into(directory, name)
            }
            Err(error) => Err(error),
        }
    }
    fn link_empty_path(staging: &File, directory: &File, name: &CStr) -> io::Result<()> {
        // SAFETY: both fds remain owned/live; strings are NUL-terminated. The
        // source is the held unnamed inode, not an attacker-replaceable name.
        // linkat creates the destination atomically and never overwrites it.
        let result = unsafe {
            libc::linkat(
                staging.as_raw_fd(),
                c"".as_ptr(),
                directory.as_raw_fd(),
                name.as_ptr(),
                libc::AT_EMPTY_PATH,
            )
        };
        if result != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn require_procfs(directory: &File) -> io::Result<()> {
        let mut status = std::mem::MaybeUninit::<libc::statfs>::uninit();
        // SAFETY: the descriptor is live; status is writable statfs storage.
        if unsafe { libc::fstatfs(directory.as_raw_fd(), status.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: successful fstatfs initialized status.
        if unsafe { status.assume_init() }.f_type as u32 != 0x9fa0 {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "output fallback requires a verified procfs directory",
            ));
        }
        Ok(())
    }

    /// A current-process procfs fd directory and verified live inode reference.
    /// No user-supplied paths or readlink-produced filesystem targets are used.
    struct ProcFdSource<'a> {
        directory: File,
        number: CString,
        // Keep both the source descriptor number and identity proof live through
        // linkat. Procfs fd entries cannot be renamed/replaced by filesystem peers.
        _staging: &'a File,
        _verified_source: File,
    }
    impl<'a> ProcFdSource<'a> {
        fn open(proc_root: &File, staging: &'a File) -> io::Result<Self> {
            require_procfs(proc_root)?;
            let mut target = [0u8; 64];
            // SAFETY: proc_root is live; self is NUL-terminated and target is
            // writable for the given length. readlinkat does not append NUL.
            let size = unsafe {
                libc::readlinkat(
                    proc_root.as_raw_fd(),
                    c"self".as_ptr(),
                    target.as_mut_ptr().cast(),
                    target.len(),
                )
            };
            if size < 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: getpid has no preconditions and does not mutate memory.
            let pid = unsafe { libc::getpid() };
            let pid =
                checked_self_pid(&target[..size as usize], size as usize == target.len(), pid)?;
            let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
            let process = open_at(proc_root.as_raw_fd(), &pid, flags, 0)?;
            require_procfs(&process)?;
            let directory = open_at(process.as_raw_fd(), c"fd", flags, 0)?;
            require_procfs(&directory)?;
            let number =
                CString::new(staging.as_raw_fd().to_string()).expect("decimal fd has no NUL");
            let verified_source = verify_source(&directory, &number, staging)?;
            Ok(Self {
                directory,
                number,
                _staging: staging,
                _verified_source: verified_source,
            })
        }
        fn link_into(&self, directory: &File, name: &CStr) -> io::Result<()> {
            // SAFETY: all descriptors remain live/owned, names are NUL-terminated.
            // Following the kernel's numeric procfd entry resolves the held inode,
            // not its former path. The destination remains handle-relative and
            // linkat still fails on every preexisting destination entry.
            if unsafe {
                libc::linkat(
                    self.directory.as_raw_fd(),
                    self.number.as_ptr(),
                    directory.as_raw_fd(),
                    name.as_ptr(),
                    libc::AT_SYMLINK_FOLLOW,
                )
            } != 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }
    }
    fn checked_self_pid(target: &[u8], truncated: bool, pid: libc::pid_t) -> io::Result<CString> {
        let expected = pid.to_string();
        if truncated || target != expected.as_bytes() {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "procfs self does not identify this process in its PID namespace",
            ));
        }
        Ok(CString::new(expected).expect("decimal PID has no NUL"))
    }
    fn verify_source(directory: &File, number: &CStr, staging: &File) -> io::Result<File> {
        use std::os::unix::fs::MetadataExt;
        // This is the one intentional magic-link traversal: its parent is a
        // verified pinned current-process procfd directory, never caller input.
        let source = open_at(
            directory.as_raw_fd(),
            number,
            libc::O_PATH | libc::O_CLOEXEC,
            0,
        )?;
        let expected = staging.metadata()?;
        let actual = source.metadata()?;
        if !expected.is_file()
            || expected.nlink() != 0
            || !actual.is_file()
            || actual.dev() != expected.dev()
            || actual.ino() != expected.ino()
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "procfd source does not match the held unnamed staging inode",
            ));
        }
        Ok(source)
    }

    #[cfg(test)]
    mod fault_tests {
        use super::*;
        fn force_procfd(staging: &File, directory: &File, name: &CStr) -> io::Result<()> {
            link_with_primary(staging, directory, name, |_, _, _| {
                Err(io::Error::from_raw_os_error(libc::ENOENT))
            })
        }
        #[test]
        fn procfd_fallback_publishes_complete_inode_without_overwrite() {
            let dir = tempfile::tempdir().unwrap();
            let root = open_root(dir.path()).unwrap();
            publish_with_ops(
                &root,
                Path::new("result"),
                |w| w.write_all(b"complete"),
                File::sync_all,
                force_procfd,
                File::sync_all,
            )
            .unwrap();
            assert_eq!(
                std::fs::read(dir.path().join("result")).unwrap(),
                b"complete"
            );
            for name in ["result", "symlink"] {
                if name == "symlink" {
                    std::os::unix::fs::symlink("absent", dir.path().join(name)).unwrap();
                }
                let result = publish_with_ops(
                    &root,
                    Path::new(name),
                    |w| w.write_all(b"other"),
                    File::sync_all,
                    force_procfd,
                    File::sync_all,
                );
                assert!(
                    matches!(result, Err(PublishError::NotPublished(e)) if e.kind() == io::ErrorKind::AlreadyExists)
                );
            }
            assert_eq!(
                std::fs::read(dir.path().join("result")).unwrap(),
                b"complete"
            );
            assert!(!dir.path().join("absent").exists());
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
        }
        #[test]
        fn procfd_fallback_rejects_fake_procfs_and_mismatched_descriptor() {
            let dir = tempfile::tempdir().unwrap();
            let root = open_root(dir.path()).unwrap();
            let staging = open_at(
                root.as_raw_fd(),
                c".",
                libc::O_TMPFILE | libc::O_RDWR | libc::O_CLOEXEC,
                0o600,
            )
            .unwrap();
            assert!(
                matches!(ProcFdSource::open(&root, &staging), Err(e) if e.kind() == io::ErrorKind::Unsupported)
            );
            let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
            let proc_root = open_at(libc::AT_FDCWD, c"/proc", flags, 0).unwrap();
            let source = ProcFdSource::open(&proc_root, &staging).unwrap();
            let other = open_at(
                root.as_raw_fd(),
                c".",
                libc::O_TMPFILE | libc::O_RDWR | libc::O_CLOEXEC,
                0o600,
            )
            .unwrap();
            let other_number = CString::new(other.as_raw_fd().to_string()).unwrap();
            assert!(
                matches!(verify_source(&source.directory, &other_number, &staging), Err(e) if e.kind() == io::ErrorKind::InvalidData)
            );
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        }
        #[test]
        fn procfd_self_identity_requires_exact_complete_pid() {
            for (target, truncated) in [
                (b"".as_slice(), false),
                (b"124", false),
                (b"0123", false),
                (b"../123", false),
                (b"123/other", false),
                (b"123", true),
            ] {
                assert!(checked_self_pid(target, truncated, 123).is_err());
            }
            assert_eq!(
                checked_self_pid(b"123", false, 123).unwrap().as_bytes(),
                b"123"
            );
        }
        #[test]
        fn capability_eperm_uses_verified_procfd_fallback() {
            let dir = tempfile::tempdir().unwrap();
            let root = open_root(dir.path()).unwrap();
            let staging = open_at(
                root.as_raw_fd(),
                c".",
                libc::O_TMPFILE | libc::O_RDWR | libc::O_CLOEXEC,
                0o600,
            )
            .unwrap();
            staging.sync_all().unwrap();
            link_with_primary(&staging, &root, c"result", |_, _, _| {
                Err(io::Error::from_raw_os_error(libc::EPERM))
            })
            .unwrap();
            root.sync_all().unwrap();
            assert_eq!(std::fs::read(dir.path().join("result")).unwrap(), b"");
        }
        #[test]
        fn unexpected_primary_link_errors_never_fall_back() {
            let dir = tempfile::tempdir().unwrap();
            let root = open_root(dir.path()).unwrap();
            for errno in [
                libc::EIO,
                libc::EINTR,
                libc::EEXIST,
                libc::EINVAL,
                libc::EOPNOTSUPP,
            ] {
                let staging = open_at(
                    root.as_raw_fd(),
                    c".",
                    libc::O_TMPFILE | libc::O_RDWR | libc::O_CLOEXEC,
                    0o600,
                )
                .unwrap();
                let result = link_with_primary(&staging, &root, c"result", |_, _, _| {
                    Err(io::Error::from_raw_os_error(errno))
                });
                assert_eq!(result.unwrap_err().raw_os_error(), Some(errno));
                assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
            }
        }
        #[test]
        fn injected_sync_and_link_errors_have_correct_publication_state() {
            for stage in 0..3 {
                let dir = tempfile::tempdir().unwrap();
                let root = open_root(dir.path()).unwrap();
                let result = publish_with_ops(
                    &root,
                    Path::new("result"),
                    |w| w.write_all(b"complete"),
                    |f| {
                        if stage == 0 {
                            Err(io::Error::other("file fsync failed"))
                        } else {
                            f.sync_all()
                        }
                    },
                    |s, d, n| {
                        if stage == 1 {
                            Err(io::Error::other("link failed"))
                        } else {
                            let _ = (s, d, n);
                            // Simulate a completed publication, independent of kernel
                            // AT_EMPTY_PATH availability, to exercise state handling.
                            std::fs::write(dir.path().join("result"), b"complete")
                        }
                    },
                    |d| {
                        if stage == 2 {
                            Err(io::Error::other("directory fsync failed"))
                        } else {
                            d.sync_all()
                        }
                    },
                );
                if stage == 2 {
                    assert!(matches!(result, Err(PublishError::PublishedNotDurable(_))));
                    assert_eq!(
                        std::fs::read(dir.path().join("result")).unwrap(),
                        b"complete"
                    );
                } else {
                    assert!(matches!(result, Err(PublishError::NotPublished(_))));
                    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
                }
            }
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::sync::{Arc, Barrier};

    // Success-dependent tests explicitly recognize unsupported native backends.
    // CI on a supported host must set FILEFORGE_REQUIRE_ATOMIC_OUTPUT=1.
    fn publication_supported(root: &OutputRoot, path: &Path) -> bool {
        match root.publish(Path::new(".support-probe"), |_| Ok(())) {
            Ok(()) => {
                fs::remove_file(path.join(".support-probe")).unwrap();
                true
            }
            Err(PublishError::NotPublished(e))
                if matches!(
                    e.raw_os_error(),
                    Some(libc::EPERM | libc::ENOENT | libc::EOPNOTSUPP | libc::EINVAL)
                ) =>
            {
                assert_eq!(fs::read_dir(path).unwrap().count(), 0);
                assert_ne!(
                    std::env::var("FILEFORGE_REQUIRE_ATOMIC_OUTPUT").as_deref(),
                    Ok("1"),
                    "required native atomic output support unavailable: {e}"
                );
                eprintln!("SKIP native publication success assertions: {e}; fail-closed/no-residue assertion passed");
                false
            }
            other => panic!("unexpected native output capability result: {other:?}"),
        }
    }

    #[test]
    fn publishes_complete_private_file_without_staging_names() {
        let dir = tempfile::tempdir().unwrap();
        let root = OutputRoot::open(dir.path()).unwrap();
        if !publication_supported(&root, dir.path()) {
            return;
        }
        root.publish(Path::new("result"), |output| {
            output.write_all(b"hello")?;
            assert_eq!(fs::read_dir(dir.path())?.count(), 0);
            output.write_all(b" world")
        })
        .unwrap();
        assert_eq!(fs::read(dir.path().join("result")).unwrap(), b"hello world");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        assert_eq!(
            fs::metadata(dir.path().join("result"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }

    #[test]
    fn never_replaces_files_directories_or_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let root = OutputRoot::open(dir.path()).unwrap();
        if !publication_supported(&root, dir.path()) {
            return;
        }
        fs::write(dir.path().join("file"), b"old").unwrap();
        fs::create_dir(dir.path().join("directory")).unwrap();
        symlink("missing", dir.path().join("link")).unwrap();
        for name in ["file", "directory", "link"] {
            assert!(
                matches!(root.publish(Path::new(name), |w| w.write_all(b"new")), Err(PublishError::NotPublished(e)) if e.kind() == io::ErrorKind::AlreadyExists)
            );
        }
        assert_eq!(fs::read(dir.path().join("file")).unwrap(), b"old");
        assert_eq!(
            fs::read_link(dir.path().join("link")).unwrap(),
            Path::new("missing")
        );
        assert!(!dir.path().join("missing").exists());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 3);
    }

    #[test]
    fn rejects_paths_and_symlink_roots() {
        let dir = tempfile::tempdir().unwrap();
        let root = OutputRoot::open(dir.path()).unwrap();
        for name in [
            "", ".", "..", "a/b", "a/../b", "/tmp/out", "a\\b", "a\0b", "a/",
        ] {
            assert!(root
                .publish(Path::new(name), |_| panic!("invalid name invoked callback"))
                .is_err());
        }
        fs::create_dir(dir.path().join("real")).unwrap();
        symlink("real", dir.path().join("link")).unwrap();
        assert!(OutputRoot::open(&dir.path().join("link")).is_err());
        assert!(OutputRoot::open(&dir.path().join("link/child")).is_err());
        assert!(OutputRoot::open(&dir.path().join("real/..")).is_err());
    }

    #[test]
    fn callback_failure_or_panic_leaves_no_output() {
        let dir = tempfile::tempdir().unwrap();
        let root = OutputRoot::open(dir.path()).unwrap();
        assert!(matches!(
            root.publish(Path::new("failed"), |w| {
                w.write_all(b"partial")?;
                Err(io::Error::other("injected writer failure"))
            }),
            Err(PublishError::NotPublished(_))
        ));
        assert!(std::panic::catch_unwind(
            || root.publish(Path::new("panic"), |_| panic!("injected"))
        )
        .is_err());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn pinned_root_survives_replacement_even_during_write() {
        let parent = tempfile::tempdir().unwrap();
        let path = parent.path().join("root");
        let moved = parent.path().join("moved");
        fs::create_dir(&path).unwrap();
        let root = OutputRoot::open(&path).unwrap();
        if !publication_supported(&root, &path) {
            return;
        }
        root.publish(Path::new("result"), |w| {
            fs::rename(&path, &moved)?;
            fs::create_dir(&path)?;
            w.write_all(b"correct directory")
        })
        .unwrap();
        assert_eq!(
            fs::read(moved.join("result")).unwrap(),
            b"correct directory"
        );
        assert!(!path.join("result").exists());
    }

    #[test]
    fn concurrent_publishers_have_exactly_one_winner() {
        let dir = tempfile::tempdir().unwrap();
        let root = Arc::new(OutputRoot::open(dir.path()).unwrap());
        if !publication_supported(&root, dir.path()) {
            return;
        }
        let barrier = Arc::new(Barrier::new(12));
        let workers: Vec<_> = (0..12u8)
            .map(|n| {
                let root = root.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    root.publish(Path::new("winner"), |w| {
                        w.write_all(&[n; 4096])?;
                        barrier.wait();
                        Ok(())
                    })
                })
            })
            .collect();
        let mut wins = 0;
        for worker in workers {
            match worker.join().unwrap() {
                Ok(()) => wins += 1,
                Err(PublishError::NotPublished(e)) if e.kind() == io::ErrorKind::AlreadyExists => {}
                other => panic!("unexpected publication result: {other:?}"),
            }
        }
        assert_eq!(wins, 1);
        let data = fs::read(dir.path().join("winner")).unwrap();
        assert_eq!(data.len(), 4096);
        assert!(data.iter().all(|b| *b == data[0]));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}

#[cfg(all(test, not(any(target_os = "linux", target_os = "macos", windows))))]
mod unsupported_tests {
    use super::*;
    #[test]
    fn fails_closed() {
        assert_eq!(
            OutputRoot::open(Path::new(".")).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
    }
}
