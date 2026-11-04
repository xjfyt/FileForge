# Third-party source notice review

## Scope and status (2026-11-04)

This is a reproducible technical evidence review, not legal advice or permission
to distribute. FileForge remains private with no project license. No owner
approval, unresolved source-review gate, or native-runtime gate was cleared.
Binary artifact publication remains disabled.

The review read all **109 registry archives** listed in
`licenses/cargo-inventory.json`. Each archive SHA-256 was checked against both
that inventory and the workspace Cargo.lock. No dependency code was executed,
no archives were extracted, and no upstream source was downloaded for this
review. The original registry archives are the source of all additions below.

The scanner visited **5,920 regular files**, decoded **5,902 UTF-8 files**, and
explicitly skipped **18 non-UTF-8 files**. None exceeded the 8 MiB per-text limit.
It found 576 keyword hits outside already collected full license files; 234 hits
fall within the 90 inventoried inline ranges. Hits are candidates, not distinct
obligations. Many remaining hits are false positives (for example Windows API
constants containing `COPYRIGHT` and ordinary programming uses of `derived`).
All source files were searched, but not every line was manually reviewed.

After the additions, no unlisted standard-named LICENSE/LICENCE, NOTICE, COPYING,
COPYRIGHT or AUTHORS files were found, including in subdirectories. Filename and
keyword searches cannot establish notice completeness. The scan intentionally
covers test/build dependencies, optional features, non-native targets and source
files beyond the code actually linked into a binary.

## Original evidence added

The inventory now preserves **208 full files and 90 inline source ranges**,
up from 207 files and four ranges. Whole-archive and whole-source hashes pin each
inline excerpt; ranges are inclusive and one-based. The collector copies source
comments verbatim, including original spelling, links and copyright holders.
It does not substitute standard templates, infer a new grant, or select a license.
The inventory is the exact package-version/path/hash/range ledger.

- `r-efi 6.0.0`: added the complete original `AUTHORS`. Despite its name, it
  contains the MIT grant/disclaimer, Apache and LGPL licensing statements,
  copyright holders and contributor list. The previous description of this
  package as having no usable standalone notice was incomplete. It is still
  absent from the six configured target graphs; adding the original text does
  not approve future inclusion or determine which license to use.
- `uuid 1.29.0`: `src/rng.rs:212-245` preserves the complete vendored getrandom
  MIT block, its rust-random/Rust copyright holders and pinned source link.
  This block belongs to the optional wasm JavaScript backend, not the six native
  build targets. Six additional source headers preserve Rust/Uuid attribution.
- `clap_builder 4.6.7`: `src/parser/matches/arg_matches.rs:1615-1618` preserves
  vec-map's pinned provenance, MIT statement and Rust copyright attribution.
  Its top-level source header and `clap 4.6.7`'s header preserve Kevin Knapp and
  clap-rs contributor attribution alongside the already collected license texts.
- `clap_derive 4.6.7`: eight source headers preserve Guillaume Pinot, Kevin Knapp
  and Ana Hobden attribution; seven also identify the exact Structopt source
  commit and its stated licensing.
- `find-msvc-tools 0.1.15`: five headers preserve the winapi-rs and Rust Project
  notices. `com.rs`, `setup_config.rs` and `winapi.rs` identify winapi-rs authors.
- Rust/Servo and other original source headers: bitflags (1), bumpalo (7),
  chrono (3), core-foundation-sys (40), errno (4), flate2 (1), log (2),
  num-traits (1), shlex (2) and tempfile (2). Counts are source ranges, not
  claims that all those modules occur in the native binary. The tempfile set
  includes a test source; several errno modules target other operating systems.

The four earlier ranges remain unchanged: chrono's John Nagle attribution,
futures-channel's Dmitry Vyukov queue license, schemars' embedded regex utility
MIT notice and serde_json's Alexander Huszagh attribution. Existing nested spin,
Unicode, LLVM-exception and rmcp transition texts remain intact.

## Outstanding evidence work

The following concrete provenance markers need further tracing and comparison
with existing notices. Listing them is not a finding of infringement or a claim
that the current package-level notices fail legally:

- `cc/src/lib.rs:2811,5522`, `indexmap/src/lib.rs:258`, `indexmap/src/util.rs:78`,
  `once_cell/src/imp_std.rs:1,172`, and
  `tokio-util/src/io/write_all_vectored.rs:138` identify copied Rust/std code.
- `rustix` has several Rust/std-derived modules, including
  `src/backend/libc/io/syscalls.rs:194`, `src/fs/seek_from.rs`,
  `src/maybe_polyfill/no_std/`, `src/types.rs` and `src/weak.rs`. Its existing
  COPYRIGHT and license texts require comparison with that provenance; they
  must not be assumed missing merely because this scanner reports comments.
- `chrono/src/offset/local/tz_data.rs:3` identifies an Android ZoneInfoDb source.
- `quick-xml/src/escape.rs:883` identifies an imported W3C character-reference
  table; provenance and any required notices need source-specific verification.
- `zlib-rs/src/crc32/acle.rs:13` identifies a port of stock zlib ARM CRC32 code.
- `zmij/README.md:11` and `src/lib.rs:11` identify a line-by-line port of Victor
  Zverovich's C++ implementation. An upstream attribution comparison is pending.

The 18 undecoded files are flate2's three gzip example/test fixtures; sha2's
12 `tests/data/*.blb` or `*.bin` fixtures; unicode-ident's two `tests/fst/*.fst`
files; and zlib-rs's `src/deflate/test-data/paper-100k.pdf`. Their embedded content
and provenance were not assessed. They were not added to a binary package.
Future packaged assets, unmarked copied code, generated tables, feature-selected
code, build tools and actually linked runtime components still require review.
Rust toolchain notices and native CRT/system library decisions remain a separate
unresolved target-specific review. The anydoc-rust experiment graph and Adobe
bcmap assets are outside this workspace inventory.

## Reproduction and negative controls

With Python 3.11+ and the matching fetched registry cache, run:

```sh
python scripts/scan_license_notices.py --registry-cache "$CARGO_HOME/registry/cache" > notice-candidates.json
python scripts/test_scan_license_notices.py
python -O scripts/test_scan_license_notices.py
python scripts/test_package_licenses.py
```

The scan is offline and does not extract members or execute package code. It
rejects archive/lock/inventory mismatches, unsafe/duplicate paths, missing
inventoried source files, changed notice/source hashes and invalid inline ranges.
Inventoried notice/source entries also fail closed if non-regular, oversized or
non-UTF-8; these properties only cause a recorded skip for unlisted candidates.
Skipped non-text, oversized or non-regular entries are visible in JSON. Output
contains only archive-relative source paths, not cache/home paths. It always
labels itself `candidate_scan_only` and `distribution_approval: false`; a zero
exit code means the scan completed, not that distribution is allowed.

Ten synthetic scanner tests cover nested notices, covered/uncovered inline
hits, non-UTF-8 and size skips, tampered archives, lock mismatches, changed or
missing notice/source files, invalid ranges, Unicode separator/byte-line consistency with the collector,
and unsafe/duplicate tar members.
Collector tests independently cover original-byte preservation and fail-closed
policy behavior. Rerun the collector for all six targets and both flavors after
inventory changes. Its current expected result is a nonzero exit, with owner
approval, common source review and native-runtime review still blocking every
combination. Do not convert these expected blockers into a successful release.

Verified in this environment on 2026-11-04 with Rust 1.98.1: all twelve collector
runs returned exit 1 and exactly those three expected blockers, with no checksum
or missing-notice errors. Each Linux bundle contained 85 packages / 34 inline
ranges, each macOS bundle 85 / 74, and each Windows bundle 84 / 29. All 548 emitted
inline excerpts across the twelve outputs were compared byte-for-byte with the
pinned archive source slices. These are offline metadata/notice checks on Linux,
not native-platform runtime validation or a new CI build.
