# Experimental atomic output publication

`fileforge_core::output::OutputRoot` is a reusable **experimental Linux / Windows local-NTFS / macOS local-APFS library primitive**,
used by opt-in `convert --output-root DIR --output LEAF`. It is not a conversion
engine. Existing stdout conversion remains the default; `plan` still creates no output.
Other operating systems return `Unsupported`; there is no unsafe fallback. The macOS APFS-specific and macOS workspace/corpus jobs passed at `4cf17fc` in [4cf17fc CI](https://github.com/xjfyt/FileForge/actions/runs/41780372093); the complete Rust CI run succeeded, as did the [documentation integrity run](https://github.com/xjfyt/FileForge/actions/runs/41780372159). These results do not validate subsequent uncommitted capability/test changes. Compilation alone is not runtime validation.
Native local-NTFS core and CLI publication tests passed for commit `c31e4d1` in
[CI run 41779028928](https://github.com/xjfyt/FileForge/actions/runs/41779028928). This validates that tested runner, not every
Windows version or NTFS configuration. The backend remains experimental;
directory durability remains unconfirmed.

<a id="linux-contract-and-mechanism"></a>

## 一、Linux contract and mechanism

- Open an existing root directory component-by-component using directory handles,
  `O_DIRECTORY`, `O_NOFOLLOW` and `O_CLOEXEC`. Reject `..` and NUL. Do not canonicalize
  and then reopen a pathname. Symlink roots and symlink ancestors are rejected.
- Retain the opened directory handle as the authority. Renaming/replacing its
  original path does not redirect future writes. Only a single relative leaf name
  is accepted; no child directories, absolute paths, slash, backslash, NUL, `.` or
  `..`. Native non-UTF-8 Linux names remain lossless.
- Stage inside that directory using `O_TMPFILE` and mode `0600` (subject to umask).
  There is no temporary directory entry that another process can swap. The caller
  receives only a borrowed `Write` interface, not the descriptor or a path.
- On callback success, flush the writer and `fsync` the inode. Publish the held
  inode with `linkat(AT_EMPTY_PATH)`, or the verified procfd route described below
  when the capability check rejects that flag. The atomic link operation fails if **any**
  destination entry already exists, including directories and dangling symlinks.
  There is no overwrite flag and no check-then-rename race.
- After linking, `fsync` the root directory. Callback errors or unwinding panics
  before linking drop the unnamed inode; no named partial output is left behind.

<a id="linux-required-platform-support-and-fail-closed-behavior"></a>

## 二、Linux required platform support and fail-closed behavior

The root must report the filesystem magic of Linux ext-family, XFS, Btrfs or tmpfs.
Network filesystems, FUSE, overlayfs and unknown filesystems are deliberately rejected;
filesystem operations with ambiguous remote completion cannot support this API's
pre-publication error contract. This allowlist is necessary but not sufficient:
the kernel, filesystem and security policy must also support `O_TMPFILE`, a secure
inode-linking route, and file/directory `fsync`. Unsupported operations return errors;
there is no named temporary-file, copy or overwriting rename fallback.

The CLI keeps `output_unsupported` (exit 3) and `not_published` for these
refusals. On Linux its message names the supported filesystem families and
explicitly notes that overlayfs, FUSE and network filesystems are unsupported.
Choose an existing output directory on ext-family, XFS or Btrfs for persistent
output. tmpfs can be used for temporary tests but is not persistent storage.
The message is guidance, not a diagnosis that every refusal is caused by
overlayfs: an allowed filesystem can still lack required kernel operations.
Other operating systems retain their existing platform-neutral diagnostic.
This advice does not add a fallback or relax the filesystem allowlist.

The primary route is `linkat(AT_EMPTY_PATH)`. Linux 6.8 checks
`CAP_DAC_READ_SEARCH` for this flag
([kernel implementation](https://github.com/torvalds/linux/blob/v6.8/fs/namei.c#L4379-L4381));
unprivileged attempts can fail with `ENOENT`/`EPERM`. Only these definite no-link
errors enable the following procfd route. Other errors, including `EIO`, `EINTR`,
`EEXIST`, `EINVAL` and `EOPNOTSUPP`, never cause a second publication attempt. No
privilege escalation is used, and successful publication is never retried.

The fallback opens `/proc` with directory/no-follow/close-on-exec flags and checks
`PROC_SUPER_MAGIC`. A bounded `readlinkat` of its kernel `self` entry must return
exactly the current numeric PID, with no truncation. It then opens that numeric PID
and `fd` directories relative to pinned handles, with no-follow flags and procfs
checks at each step. Namespace mismatches, absent procfs and ordinary lookalike
directories fail closed. Only the final kernel-generated numeric descriptor entry
is intentionally followed: an `O_PATH` handle must identify the same regular,
still-unnamed inode (device and inode number) as the owned staging file.

All handles remain live while `linkat(pinned_proc_fd_dir, numeric_fd, output_root,
leaf, AT_SYMLINK_FOLLOW)` publishes the inode. No `/proc` pathname is resolved again
at publication, no readlink target is treated as an ordinary source filename, and
no mutable temporary filename is introduced. Genuine current-process procfd entries
cannot be replaced by other filesystem writers. Privileged mount manipulation,
hostile code closing/reusing descriptors inside this process, and hostile same-UID
procfd/ptrace peers remain outside the threat model. The destination retains atomic
no-replace semantics. See the documented procfd alternative in
[link(2)](https://man7.org/linux/man-pages/man2/link.2.html).

Native tests forcibly exercise both capability-error fallback branches even when
`AT_EMPTY_PATH` works locally. They check complete output, existing-file/dangling-link
collisions, non-procfs roots, wrong/truncated PID identity, mismatched source inodes,
and refusal to retry other primary errors. Mandatory Linux CI remains strict; these
tests do not establish support until the corresponding target CI run succeeds.

<a id="windows-local-ntfs-mechanism-and-verified-ci-scope"></a>

## 三、Windows local-NTFS mechanism and verified CI scope

Windows opens the existing drive-letter root component-by-component using held
handles, rejects UNC/reparse roots and ancestors, and validates local disk device
characteristics plus the NTFS filesystem name. Mapped remote drives and other
filesystems are refused; a drive letter alone is not evidence of locality.
Destination names are single native UTF-16 leaves, with the existing Windows
ADS/device-name/trailing-dot-or-space and ambiguous-path restrictions.

Unlike Linux O_TMPFILE, staging **has a visible random name** in the trusted root:
`.fileforge-<uuid>.tmp`. It is created exclusively with sharing disabled and
delete-on-close. Publication and cleanup use the held file/directory handles,
never reopen the staging pathname. Returning a callback error or unwinding closes
the staging handle; no named final partial artifact is intentionally published.
This is not an unnamed-staging guarantee or isolation from privileged/same-process
actors. Windows files inherit the trusted directory ACL; there is no Unix 0600
privacy promise or ACL-hardening step. Choose the root and its ACL accordingly.

After content write, flush and file synchronization, FileLinkInformation creates a
no-replace link from the held file to the requested leaf. Closing the staging
handle removes the staging link, retaining the final link. A recognized collision
or explicit rejection returns NotPublished. An unrecognized publication status
returns PublicationUnknown rather than assuming that linking failed.

**Every confirmed Windows link returns PublishedNotDurable**, even when all
implemented steps succeeded: directory durability is not verified. Consequently
the CLI returns exit 1/status failed with published=true, bytes/digest and an
unconfirmed-durability receipt. This is not a reason to retry or delete the file.
Do not present the Windows path as fully durable success. No elevation, alternate
filesystem, copy or overwrite fallback is attempted.

The Windows native job, including local-NTFS core and CLI tests, passed at
`c31e4d1` in [run 41779028928](https://github.com/xjfyt/FileForge/actions/runs/41779028928). Coverage includes link lifetime,
delete-on-close cleanup, collisions, exclusive sharing, reparse refusal and
failure-state behavior. This does not establish power-loss durability, network
filesystem support, arbitrary NTFS configurations or future-commit results.

<a id="macos-local-apfs-mechanism-and-native-verification-scope"></a>

## 四、macOS local-APFS mechanism and native verification scope

The root must be an existing, effective-user-owned directory on **local APFS with
ownership enforcement enabled**. Remote filesystems, other filesystem types and
mounts ignoring ownership are refused. Directory components are opened with
`O_NOFOLLOW` and held descriptors; symlink roots and ancestors are rejected.
Common macOS `/tmp` and `/var` spellings may traverse symlinks and be refused;
select a trusted physical path, without weakening the no-follow checks.
The final root must have no group/world write bits and no extended ACL entries.
Absent or valid empty ACLs are accepted; unknown ACL retrieval failures are not.
The backend does not change ownership, permissions or ACLs to make a root qualify.

Staging is **named**, not Linux-style unnamed staging: an exclusive random
`.fileforge-<uuid>` directory is created with mode 0700, containing an exclusive
`payload` file with mode 0600 (subject to umask). Its directory is checked for
owner control and privacy. Root owner/mode/ACL checks are repeated before staging
and before linking. Trusted code must maintain those constraints throughout the
operation; checks do not protect against same-UID or privileged adversaries,
hostile in-process code, or concurrent permission changes by trusted code.

After writing, flushing and synchronizing the payload, descriptor-relative
`linkat` creates the final name without replacement from the private staging
directory. This still names the source payload within that directory; the owner
control requirement is part of the security contract. A known explicit rejection
returns NotPublished; an ambiguous result returns PublicationUnknown. **Every
confirmed link returns PublishedNotDurable**, because directory/crash durability
is not verified. CLI exit 1 does not mean the complete file was not published.

Cleanup on normal return, callback error or unwinding is best effort: remove the
payload, then the empty staging directory after checking its identity. It is not
recursive cleanup, an unlink-by-handle guarantee, or protection from same-UID
rename races. Abrupt termination, an opening failure or cleanup I/O errors can
leave private named residue, even after final publication. Do not blindly delete
staging or retry an unknown publication. There is no overwrite/copy fallback,
permission repair, elevation or crash-recovery service.

<a id="error-and-durability-semantics"></a>

## 五、Error and durability semantics

`PublishError::NotPublished` means this operation did not create the final name;
another writer may still own that name. `PublishedNotDurable` means linking succeeded
but directory sync failed or was not verified (the Windows and macOS backends): the complete output was published, and must **not** be
blindly retried or removed. Removal would race with other writers. `PublicationUnknown` means a final link may exist but its outcome could not be
established. Reconcile the requested destination; do not retry or delete based on
that result. The API never claims rollback after publication. There is no multi-file transaction.

Success means the required sync syscalls succeeded, not proof against broken
hardware, hostile filesystem implementations or catastrophic storage failures.
Tmpfs is volatile and does not survive reboot. Abrupt process termination after
linking but before a returned result can leave a complete output with an unknown
durability/result state; callers must reconcile that state rather than assume failure.

<a id="security-and-scope-limits"></a>

## 六、Security and scope limits

The root must be provisioned and selected by trusted code. During opening, the
handles pin the directories actually opened; this does not prove that a concurrent
actor did not substitute a different ordinary directory before it was opened.
A directory's object identity, not its continued membership under an original
pathname, defines confinement. Administrators, mount manipulation, malicious
kernel/filesystem implementations, hostile code inside the process, and hostile
same-UID peers able to inspect or open this process’s descriptors through procfs
are outside the threat model. Unnamed staging is not isolation from a principal
with procfd/ptrace access. Other writers can remove/rename/modify an already-published file;
this API cannot protect data from a principal with those filesystem permissions.

No nested output paths, permission preservation, executable output, overwrite,
backup, cancellation, byte quota, timeout or decoder sandbox is provided. Callers
must bound their output production and must not treat this primitive as extraction
containment. Windows local-NTFS has the scoped native evidence cited above; macOS local-APFS has passed the APFS-specific and macOS workspace/corpus jobs for `4cf17fc`, with the complete Rust CI run successful for that commit. Other platforms remain unsupported.

<a id="artifact-sha-256-receipts"></a>

## 七、Artifact SHA-256 receipts

Successful conversion file receipts include `publication.sha256`, a lowercase
SHA-256 digest of the exact prepared UTF-8 artifact bytes passed to publication.
It covers the HTML/CSV/TSV content, including its own final newline or CRLF, not the
source file, JSON framing, metadata, warning text or destination path. The same
content has the same digest in stdout JSON/raw/file modes. No reopen-by-path hash
is used; this is not a claim that the file remains unchanged after publication.

The digest appears only for `published` and `published_not_durable`, including the
human-readable file receipt. The latter still exits 1: a digest identifies the
complete published bytes but does not confirm directory durability. Conversion,
metadata-budget, collision, unsupported-backend and other pre-publication failures
have no digest. PublicationUnknown also omits the digest: prepared bytes do not
prove what was published. A file-content write/flush/sync failure before linking likewise has
none. A completion-report write failure **after** publication does not undo the
file or change the publication outcome; reconcile the destination before retrying.

The digest is not authentication, a source snapshot, content validation, safety
certification or persistence proof. See [conversion hash semantics](architecture.md#四转换产物-sha-256)
for stdout JSON and raw delivery details.

<a id="verification"></a>

## 八、Verification

Native Linux tests cover complete publication and absence of staging names, 0600
permissions, existing-file/directory/symlink collisions, invalid target names,
symlink root rejection, callback failure and panic cleanup, root pathname replacement
during writing, concurrent publishers (exactly one winner), and injected file-sync,
link and post-publication directory-sync failures. Windows native core/CLI tests passed for the cited c31e4d1 run. macOS APFS source tests cover private staging, cleanup, collisions, held-root replacement, concurrent publishers, ACL/mode and mount restrictions, non-UTF-8 names and injected outcomes; the APFS-specific and macOS workspace/corpus jobs passed in [4cf17fc CI](https://github.com/xjfyt/FileForge/actions/runs/41780372093). This evidence covers only that commit and runner; the complete Rust CI run succeeded. Later changes require their own validation. Other unsupported platforms test refusal.
These tests do not simulate power loss or validate every allowlisted filesystem.

Reference: [open(2), O_TMPFILE](https://man7.org/linux/man-pages/man2/open.2.html),
[linkat(2)](https://man7.org/linux/man-pages/man2/link.2.html),
[fsync(2)](https://man7.org/linux/man-pages/man2/fsync.2.html).

On a declared supported Linux host, the required acceptance command is:

```sh
FILEFORGE_REQUIRE_ATOMIC_OUTPUT=1 cargo test -p fileforge-core --locked output:: -- --nocapture
```

The flag makes missing native publication support a test failure. Without it,
success-dependent tests print an explicit `SKIP` only for known unsupported syscall
errors and still verify `NotPublished` with no named residue. Such a run is **not**
full publication validation. The injected error-state test simulates the completed
link to exercise post-publication failure handling independently of kernel support.
The separate `atomic-output-linux` CI job runs this required command; an
unsupported runner deliberately fails that gate. At least one CI environment
must pass it without skips before claiming CI acceptance. Current local evidence is Linux 6.18/x86_64 on tmpfs with
seven tests passing and no skips. [Run 41779028928](https://github.com/xjfyt/FileForge/actions/runs/41779028928) at c31e4d1
passed all jobs, including the required Linux and Windows publication jobs; later
commits still require their own CI evidence.

<a id="opt-in-cli-file-output"></a>

## 九、Opt-in CLI file output

```sh
# Existing trusted root required; Windows: local NTFS; macOS: owner-controlled local APFS.
fileforge --root ./inputs --json convert table.csv --format csv --to html --output-root ./outputs --output table.html
fileforge --root ./inputs --json convert book.xlsx --format xlsx --sheet-index 1 --to csv --output-root ./outputs --output table.csv
```

Both output flags are required together and accepted only by `convert`. The feature
covers the existing CSV/TSV→HTML and selected XLSX→CSV/TSV/HTML routes, not arbitrary
format pairs. The input root and output root are separate, explicitly selected
capabilities. Choose a trusted existing output directory; do not grant access to an
untrusted tree. Neither missing directories nor nested leaf paths are created.
Existing destinations, including the input itself, hardlinks, directories and
symlinks, are never replaced. Windows local-NTFS publication has passed the cited native CI run;
macOS local-APFS publication has passed the scoped native jobs cited above, but remains experimental. Stdout conversion remains
available. Runtime availability is not implied by compilation or capabilities
discovery: the actual root/kernel/backend must work. CLI capability advertising lists Linux, Windows and macOS implementations with
platform-specific filesystem and durability constraints. macOS is listed as
`local_apfs_ownership_enforced`, with effective-user ownership, no group/other
write permission, no extended ACL entries and no symlink components required.
Its named private staging and best-effort cleanup are explicit limitations. Runtime support is not probed by discovery. Windows remains local NTFS only; macOS requires ownership-enforcing local APFS and an owner-controlled root. Both return published_not_durable on confirmed publication.

The complete content must pass conversion and its original raw-output budget before
publication. The adapter then serializes and bounds **all possible metadata-only
completion reports** before opening the output directory. File mode's 32 MiB JSON
budget covers metadata, not a duplicate copy of converted content. A malformed,
unsupported or over-budget conversion never reaches the publisher. No stdout file
content is mixed with the completion report.

File-mode JSON retains the base report, warnings and conversion metadata (XLSX sheet,
range, dimensions and value policy). It has no `html` or `conversion.content` field.
It adds `publication` with `experimental`, `state`, `published`, `bytes_published`,
file/directory sync results, no-overwrite policy and durability caveat. `outputs`
contains the requested joined native path only when publication happened. That path
is a logical request, not proof of the directory's current pathname if another
actor renamed it. Native non-Unicode output identities use the existing tagged
path encoding. `duration_ms` remains the conversion duration, not fsync elapsed time.

- `not_published`: no new destination was created by this operation; `outputs=[]`.
  Failed conversions retain their original exit code. Publication collisions/I/O
  failures exit 1, invalid output paths exit 2, unsupported backend/platform exits 3.
- `published`: exit 0, complete content linked, file/directory sync completed.
  Tmpfs remains volatile; sync success is not a blanket persistence guarantee.
- `published_not_durable`: exit 1 and top-level `status=failed`, **but the output was
  published**. The output path remains in `outputs`; directory durability is
  unconfirmed. This is the normal confirmed Windows and macOS publication result. Inspect
  the destination, do not blindly retry or remove it.
- `publication_unknown`: exit 1/status failed; `published`, `bytes_published` and
  sync-completion fields are null, `durability=unknown`, `outputs=[]` and no sha256.
  `requested_destination` retains the requested native path for reconciliation.
  Empty outputs here does not mean no file exists. Do not retry or delete it.

Receipts identify `backend=linux_atomic_no_replace` or
`windows_ntfs_atomic_no_replace` or `macos_apfs_atomic_no_replace`. For `not_published`, sync-completion flags are null because the adapter does not know
which pre-publication step failed. Parser/argument/input-policy initialization errors
may use the generic error envelope without `publication`; publication was not
attempted in those cases. Human-readable file mode emits a metadata summary and
warnings/diagnostics instead of the content. A completion-report write failure after
publication exits 1 and explicitly tells stderr that the output **was published**;
it does not remove the file. If even stderr cannot be delivered or the process dies,
callers must reconcile the destination rather than assume no publication.

CLI tests cover CSV/TSV-route HTML output, XLSX CSV/TSV/HTML with metadata and warnings,
collisions (including input/hardlink), symlinks, malformed input, missing formula
caches, native non-Unicode names, paired flags, unsupported OS refusal, injected
publication states/budgets, and completion delivery failure via `/dev/full`.
The mandatory Linux CI job includes these successful native publication cases;
unsupported hosts cannot silently satisfy that gate.
