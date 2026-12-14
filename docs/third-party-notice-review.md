# Third-party source notice review

## Scope and status (2026-11-04)

This is a reproducible technical evidence review, not legal advice or permission
to distribute. FileForge remains private with no project license. No owner
approval, unresolved source-review gate, or native-runtime gate was cleared.
Binary artifact publication remains disabled.

The initial archive-only review read all **109 registry archives** listed in
`licenses/cargo-inventory.json`. Each archive SHA-256 was checked against both
that inventory and the workspace Cargo.lock. No dependency code was executed,
no archives were extracted, and no upstream source was downloaded in that
initial pass. The later pinned-upstream follow-up is described separately below.
The original registry archives are the source of the initial additions below.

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

The initial review preserved **208 full files and 90 inline source ranges**,
up from 207 files and four ranges. The follow-up below raises this to 92 inline
ranges and adds one separately pinned original upstream license. Whole-archive and whole-source hashes pin each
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

## Pinned upstream follow-up (2026-11-04)

This follow-up preserves two more original archive excerpts and one complete
upstream license. It does not complete the common review, select a new package
license, establish actual-link coverage, or authorize distribution. All project
and native-runtime gates are unchanged. The package archive checksums still match
Cargo.lock and the inventory; the two upstream release source files were fetched
through the GitHub connector, verified against their returned Git blob SHA-1,
and compared byte-for-byte with the corresponding locked archive members.

### zmij 1.0.23

The archive's `.cargo_vcs_info.json` identifies Rust commit
[`7b7cc48b58028e8af7be87e94c0c1c8936f1a57c`](https://github.com/dtolnay/zmij/commit/7b7cc48b58028e8af7be87e94c0c1c8936f1a57c).
The added `src/lib.rs:9-15` excerpt retains its original attribution to Victor
Zverovich and the Schubfach/yy references. Its whole-source SHA-256 is
`0bdb8cd6a8835af08b5ca60956df283732f1b5aa940c750b1ec5dc78bf245b61`.

Rust [sync commit `798380b`](https://github.com/dtolnay/zmij/commit/798380b3972daf7872a65ee0d02b504446e13ed6)
explicitly identifies C++ upstream commit
`b32688a1849d1b8f092c1740c61a6b05ea4679ae`. GitHub's comparison confirms the
Rust sync is an ancestor of the release (9 commits ahead, 0 behind). This is
provenance evidence, not a claim that every byte of the Rust release is an
unchanged translation of that C++ revision or that all other credits are resolved.

The complete original [upstream LICENSE](https://github.com/vitaut/zmij/blob/b32688a1849d1b8f092c1740c61a6b05ea4679ae/LICENSE)
is retained in `licenses/upstream/zmij-1.0.23/LICENSE-MIT`: 1,073 bytes,
SHA-256 `a69b36adb8d116376bcd580772fa45f08fffecc17833cb9822532f4e4f5ec372`,
Git blob SHA-1 `0af4df9c3479f11ece4717a34021bc6263163d99`. It includes Victor
Zverovich's original copyright line, absent from the Rust crate's LICENSE-MIT.
The [C++ source header](https://github.com/vitaut/zmij/blob/b32688a1849d1b8f092c1740c61a6b05ea4679ae/zmij.cc#L1-L5)
offers MIT or alternatively Boost; this supplement retains the complete original
MIT text, does not relabel the Rust crate's declared MIT license, and does not
claim rights over FileForge. Full C++ source SHA-256 observed for comparison:
`68a62682b13b49eaf2a2df15157fea9ed5af9bf045e13902258786ecb1ca6c42`.
Additional algorithm/source attribution coverage remains part of the common review.

### zlib-rs 0.6.8

The archive identifies release commit
[`0254e07204884bfc902d6ebb68c8b703d0ea49cf`](https://github.com/trifectatechfoundation/zlib-rs/commit/0254e07204884bfc902d6ebb68c8b703d0ea49cf).
The added [src/crc32/acle.rs:13-19](https://github.com/trifectatechfoundation/zlib-rs/blob/0254e07204884bfc902d6ebb68c8b703d0ea49cf/zlib-rs/src/crc32/acle.rs#L13-L19)
excerpt preserves its stock-zlib ARMCRC32 origin. Whole-source SHA-256:
`39f76291407a81de27e666dd654538e6a2cdb69287e9a1231d893e8348cc693a`.
The introducing [commit `0556a3a`](https://github.com/trifectatechfoundation/zlib-rs/commit/0556a3a907b8a7079ae488dd1b5501d2bb3a77c3)
explicitly describes the stock-zlib port and is an ancestor of the release
(44 commits ahead, 0 behind). The port and commit do not identify an exact
stock-zlib revision.

For comparison, the official zlib 1.3.2 release predates that port. Its pinned
[crc32.c](https://github.com/madler/zlib/blob/da607da739fa6047df13e66a2af6b8bec7c2a498/crc32.c)
contains the same three-stream ARMCRC32 structure, constants 3990, 800 and
0xa10d3d0c, and modular combination sequence. Its header credits Mark Adler and
Kadatch/Jenkins; the [original LICENSE](https://github.com/madler/zlib/blob/da607da739fa6047df13e66a2af6b8bec7c2a498/LICENSE)
credits Jean-loup Gailly and Mark Adler. These observed similarities support
further comparison, but do not prove that 1.3.2 was the precise imported source.
No stock-zlib version or legal conclusion is substituted for that missing proof,
and no stock-zlib license supplement is silently added. The original zlib-rs
license remains intact. Trace the actual source revision and relevant notices
before treating this provenance item as closed.

### Supplement verification

The collector appends the original upstream license only when the matching
locked package is selected. Its package inventory entry pins the local file,
immutable source URL, SHA-256 and Git blob SHA-1. Collection is offline and
rejects missing/changed files, symlinks, traversal, non-UTF-8 text, oversized data,
unknown notice fields, URL dot segments and mutable source URLs. It preserves original bytes and
records the supplement with its package in `license-audit.json`; none of this
changes approval policy. This validates retained evidence, not legal sufficiency.

All 23 collector tests and 10 scanner tests passed normally and under `python -O`.
All twelve target/flavor metadata collections retained exactly the existing owner,
common-review and native-runtime blockers. Each preserved the original upstream
MIT bytes and both new source excerpts. Linux has 85 packages / 36 inline ranges;
macOS 85 / 76; Windows 84 / 31. Every combination has one upstream supplement.
These are offline metadata/notice checks on Linux, not new native builds.

## Source and feature review

The full build package notices now retain each distinct BSD license header
found at the start of the locked `moxcms`, `pic-scale` and `pxfm` Rust source
files. Identical headers are emitted once per package. This preserves the
source-specific dates alongside the three-clause text. The registry `libm`
package now also retains its separate Core-Math cube-root attribution.
Both `vello_common` versions preserve the source references to Tiny-Skia and
Kurbo. The Tiny-Skia license at the exact cited revision is independently
pinned and matches the notice in the locked `tiny-skia-path` archive. The
Kurbo package notices are retained. The copied Kurbo revision remains
unspecified by the Vello source comment.

The following markers record remaining provenance questions and feature checks:

- `cc/src/lib.rs:2811,5522`, `indexmap/src/lib.rs:258`, `indexmap/src/util.rs:78`,
  `once_cell/src/imp_std.rs:1,172`, and
  `tokio-util/src/io/write_all_vectored.rs:138` identify copied Rust/std code.
- `rustix` has several Rust/std-derived modules, including
  `src/backend/libc/io/syscalls.rs:194`, `src/fs/seek_from.rs`,
  `src/maybe_polyfill/no_std/`, `src/types.rs` and `src/weak.rs`. Its existing
  COPYRIGHT and license texts require comparison with that provenance; they
  must not be assumed missing merely because this scanner reports comments.
- `chrono` 0.4.45 declares the ZoneInfoDb-derived `tz_data` module only for
  Android, OHOS or tests with `clock`. The six GitLab release executables use
  none of those target or test conditions. Recheck this source if one is added.
- `quick-xml` 0.41.0 gates its imported W3C HTML entity table on `escape-html`.
  The locked full-feature workspace's `cargo tree --target all -e features
  -i quick-xml@0.41.0` has no `escape-html` edge. Recheck if a dependency
  enables it or the table moves outside that feature.
- `zlib-rs/src/crc32/acle.rs:13` now has its provenance excerpt retained; the
  exact stock-zlib source revision and notice comparison remain open, as above.
- `zmij` now preserves its original attribution and the pinned C++ upstream MIT
  license. Broader source/algorithm attribution coverage is not established by
  that narrow addition.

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

Eleven synthetic scanner tests cover nested notices, covered/uncovered inline
hits, non-UTF-8 and size skips, tampered archives, lock mismatches, changed or
missing notice/source files, invalid ranges, Unicode separator/byte-line consistency with the collector,
unsafe/duplicate tar members, and selecting among mirror caches by lock checksum.
Collector tests independently cover original-byte preservation and fail-closed
policy behavior. Rerun the collector for all six targets and the feature flavors
used for release after inventory changes. On 2026-12-01 all six full-flavor
collections verified the locked 244 or 246 package records, including 24 Git
records per target. Each report retained two blockers, for common source review
and native-runtime review. Owner authorization for the reviewed six-platform
FileForge distribution is recorded in the [release scope](license-packaging.md#owner-binary-distribution-scope).
The current registry scan verified the 240 inventory entries from registry
archives. It found zero unlisted named notices and 8,396 text marker candidates;
this count includes tests, documentation and references without new obligations.
Seven pinned Git sources are outside that scan and have a separate recorded
notice inventory.

Before the pinned-upstream follow-up, verified in this environment on 2026-11-04
with Rust 1.98.1: all twelve collector
runs returned exit 1 and exactly those three expected blockers, with no checksum
or missing-notice errors. Each Linux bundle contained 85 packages / 34 inline
ranges, each macOS bundle 85 / 74, and each Windows bundle 84 / 29. All 548 emitted
inline excerpts across the twelve outputs were compared byte-for-byte with the
pinned archive source slices. These are offline metadata/notice checks on Linux,
not native-platform runtime validation or a new CI build.

## Additional zlib CRC lineage evidence

The [focused zlib-rs CRC review](zlib-rs-crc-provenance.md) traces the upstream
three-stream ARM implementation to a concrete 2019 stock-zlib commit and retains
its original notice excerpts as review evidence. The exact stock-zlib revision
chosen by the Rust port author is still unknown. These evidence files are not
added to a release notice bundle and do not clear any distribution gate.
