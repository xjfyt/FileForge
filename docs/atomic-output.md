# Experimental atomic output publication

`fileforge_core::output::OutputRoot` is a reusable **Linux-only library primitive**,
used by opt-in `convert --output-root DIR --output LEAF`. It is not a conversion
engine. Existing stdout conversion remains the default; `plan` still creates no output. Windows,
macOS and other operating systems return `Unsupported`; there is no unsafe fallback.

## Contract and mechanism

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
  inode with `linkat(AT_EMPTY_PATH)`. The atomic link operation fails if **any**
  destination entry already exists, including directories and dangling symlinks.
  There is no overwrite flag and no check-then-rename race.
- After linking, `fsync` the root directory. Callback errors or unwinding panics
  before linking drop the unnamed inode; no named partial output is left behind.

## Required platform support and fail-closed behavior

The root must report the filesystem magic of Linux ext-family, XFS, Btrfs or tmpfs.
Network filesystems, FUSE, overlayfs and unknown filesystems are deliberately rejected;
filesystem operations with ambiguous remote completion cannot support this API's
pre-publication error contract. This allowlist is necessary but not sufficient:
the kernel, filesystem and security policy must also support `O_TMPFILE`, linking
its inode with `AT_EMPTY_PATH`, and file/directory `fsync`. Unsupported operations
return errors; there is no named-temp, procfs, copy or overwriting rename fallback.

The Linux `linkat` documentation describes `CAP_DAC_READ_SEARCH` requirements for
`AT_EMPTY_PATH`. The current native test environment permits linking an owned
`O_TMPFILE` inode without effective capabilities, but this is **not a portability
guarantee** for all Linux kernels/security policies. Linux 6.8 unconditionally checks this capability for `AT_EMPTY_PATH`
([kernel implementation](https://github.com/torvalds/linux/blob/v6.8/fs/namei.c#L4379-L4381));
unprivileged publication therefore fails there. Other environments may return
`EPERM`/`ENOENT` at publication. Do not add privileges to work around failure. CI must
exercise this behavior on its actual kernel; broader support remains unverified.

## Error and durability semantics

`PublishError::NotPublished` means this operation did not create the final name;
another writer may still own that name. `PublishedNotDurable` means linking succeeded
but directory sync failed: the complete output was published, and must **not** be
blindly retried or removed. Removal would race with other writers. The API never
claims rollback after publication. There is no multi-file transaction.

Success means the required sync syscalls succeeded, not proof against broken
hardware, hostile filesystem implementations or catastrophic storage failures.
Tmpfs is volatile and does not survive reboot. Abrupt process termination after
linking but before a returned result can leave a complete output with an unknown
durability/result state; callers must reconcile that state rather than assume failure.

## Security and scope limits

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
containment. Windows reparse-safe handle-relative no-replace publication needs a
separately reviewed implementation and native tests before it can be enabled.

## Artifact SHA-256 receipts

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
have no digest. A file-content write/flush/sync failure before linking likewise has
none. A completion-report write failure **after** publication does not undo the
file or change the publication outcome; reconcile the destination before retrying.

The digest is not authentication, a source snapshot, content validation, safety
certification or persistence proof. See [conversion hash semantics](architecture.md#转换产物-sha-256)
for stdout JSON and raw delivery details.

## Verification

Native Linux tests cover complete publication and absence of staging names, 0600
permissions, existing-file/directory/symlink collisions, invalid target names,
symlink root rejection, callback failure and panic cleanup, root pathname replacement
during writing, concurrent publishers (exactly one winner), and injected file-sync,
link and post-publication directory-sync failures. Non-Linux builds test refusal.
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
seven tests passing and no skips; no remote supported-kernel CI run has been verified.

## Opt-in CLI file output

```sh
# The trusted output directory must already exist on a supported Linux backend.
fileforge --root ./inputs --json convert table.csv --format csv --to html --output-root ./outputs --output table.html
fileforge --root ./inputs --json convert book.xlsx --format xlsx --sheet-index 1 --to csv --output-root ./outputs --output table.csv
```

Both output flags are required together and accepted only by `convert`. The feature
covers the existing CSV/TSV→HTML and selected XLSX→CSV/TSV/HTML routes, not arbitrary
format pairs. The input root and output root are separate, explicitly selected
capabilities. Choose a trusted existing output directory; do not grant access to an
untrusted tree. Neither missing directories nor nested leaf paths are created.
Existing destinations, including the input itself, hardlinks, directories and
symlinks, are never replaced. Windows/macOS refuse file publication; their existing
stdout conversion remains available. Runtime availability is not implied by Linux
compilation or capabilities discovery: the actual root/kernel/backend must work.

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
  unconfirmed. Inspect the destination, do not blindly retry or remove it.

For `not_published`, sync-completion flags are null because the adapter does not know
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
