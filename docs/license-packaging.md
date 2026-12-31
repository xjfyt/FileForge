# Binary notice collection and distribution gate

FileForge's own source is licensed under the [MIT License](../LICENSE). The
workspace crates inherit that license and keep `publish = false`.

Third-party dependencies and embedded assets retain their own licenses and
original notices. GitHub's build can run without a distribution approval. A tag
can publish binaries after the collector clears the applicable reviews. The
historical GitLab deferrals below do not apply to GitHub releases.

FileForge's native document conversion links [Weavon source](https://github.com/weavon/weavon/tree/a75dcb810c87777066983946a435a89c170ea650) with an MIT or Apache-2.0 workspace license. Its source includes [upstream notices](https://github.com/weavon/weavon/blob/a75dcb810c87777066983946a435a89c170ea650/THIRD_PARTY_NOTICES.md) for imported code and embedded data. The standard FileForge build pins Rust 1.99.0 and the selected Weavon graph is included in the original-notice collector. Exact resolved source and runtime notices inform the pending redistribution review of embedded code, assets and native components. The shared `flate2` pin moves to 1.1.11, with its crate checksum updated and the existing reviewed notices verified byte-for-byte.

## Current status

Pending review normally blocks binary archive publication. The protected initial
release has the limited owner deferral below. The generated notice bundle records
the verification and outstanding reviews. Compiling and testing can run before
the distribution gate.

`licenses/distribution-review.json` records the outstanding decisions:

- The current project mode is `mit-source`. The historical GitLab approvals
  below cover the recorded binary versions and targets.
- Source-embedded notices and other bundled code need a complete review. Named
  license files alone are not proof of coverage. The December 1 inventory
  records 463 archive notice references, 447 Git notice references, 183 source
  excerpts and nine references to pinned upstream notices. Multiple packages
  can refer to the same original notice. The
  [source notice review](third-party-notice-review.md) records verified additions,
  reproducible scanning and outstanding provenance/coverage limits. These
  additions do not complete the review or clear its blocker.
- Each target needs a native-runtime review, including the statically linked
  Windows CRT and compiler/runtime components. Copying Rust's notice report
  does not prove coverage of everything a native linker includes.

These are review limits, not a claim that a dependency violates its license.
No MiWork-specific licensing rule has been established. MiWork's platform
baseline is separate from this notice-coverage work.

### Owner binary distribution scope

On 2026-12-01 the project owner requested a six-platform FileForge build and
Nexora publication after correcting build and license issues. This records
permission for the resulting FileForge CLI runtime assets for Windows, macOS
and Linux, each on x64 and ARM64. The FileForge project's protected GitLab
package workflow is the build and staging channel for those assets. The owner
subsequently confirmed publication to Nexora on its own schedule, with the
MiWork core release deferred. The separate source and native runtime reviews
record third-party attribution and toolchain redistribution requirements.
The FileForge source repository and workspace crates remain private.

### Initial release review deferral

On 2026-12-01 the owner instructed us to proceed with the initial Nexora release
and take up remaining third-party notice issues separately. This defers the two
recorded source and native runtime review entries for the six existing targets
on the protected `v0.0.1` tag at its recorded source revision, normalized Cargo.lock
digest and Rust compiler commit. The generated audit includes the exact deferred
entries and this decision. Archive contents include the verified notices, and a
missing or changed notice remains a packaging error. The current FileForge build
uses a new locked graph and compiler, and its review entries remain pending.

### FileForge 0.0.2 review deferral

On 2026-12-07 the owner authorized publication of FileForge 0.0.2 for Windows,
macOS and Linux on x64 and ARM64 after build and verification. The authorization
defers the recorded review of embedded source and data, native runtimes and
Rust 1.99.0 attribution for this release only. The outstanding items remain in
the audit. Build, signing, notice integrity, package verification and installed
runtime checks continue to apply.

The policy binds this decision to the protected stable tag, the approved source
revision, the normalized lockfile digest and the exact compiler revision.
The tagged commit must be the immediate child of the approved revision and may
change only the distribution review record. Candidate tags and later increases
of the version cannot use this decision.

The Nexora host workflow and full GitLab runtime builds ship only the
executable inside the existing archive directory. Conversion and MCP commands run from the executable. Windows uses a
statically linked MSVC runtime, macOS targets 12.0, and Linux targets glibc 2.28.
The CI runtime mode identifies where the executable was actually exercised.

### Embedded runtime notices

The full build also enables `runtime-notices`. CI collects the target-specific
materials before compiling the executable. Only the CI audit JSON stays out of
the notice stream. The stream includes the IJG acknowledgment, project license,
third-party notices, Rust copyright report, referenced licenses and supplemental
materials with their paths and original bytes. Cargo receives the staged stream
as `FILEFORGE_NOTICES`. The build script compresses it with Brotli, decodes it
and checks byte equality before linking and signing. Local builds without that
input expose no notice option, including builds using `--all-features`.

Use `fileforge --licenses` by itself to print the embedded stream. CI checks
the exact stdout digest on runnable targets and records `notices_sha256` and
`notices_readback` in `build.json`. Compile-only targets record false and still
require a target-machine check. ZIP and 7z packaging verify the single member
and executable digest. The separate standard GitHub CLI/MCP workflow retains
its own layout. The review exceptions for earlier commits remain scoped to
those commits.

## Reproducible collector

Use Python 3.11+ in the build environment containing the fetched Cargo registry
and the Rust toolchain used to build the binary:

```sh
python scripts/package_licenses.py \
  --target x86_64-unknown-linux-gnu --flavor default --output dist/licenses
```

The output directory must not already exist. A nonzero status prohibits publishing
an archive; inspect `dist/licenses/license-audit.json` for blockers. GitLab validates
a temporary distribution archive in the packaging job and retains only reports while review is blocked.
The protection status and exact release tag come from GitLab CI.
A setup failure may occur before a report is written and also prohibits upload.
There is deliberately no `--ignore-errors`, `--force`, or implicit approval mode.

The collector:

1. Runs `cargo metadata --locked --offline --filter-platform TARGET`, selecting
   `fileforge-cli/mcp` for the MCP flavor. GitLab and GitHub host builds use the
   same explicit full feature list as the collector (`native-webp`, `mcp`,
   `pptx-render-native`, `word-render-native`, and `runtime-notices`). Both Office
   features enable native PDF rendering. Native document
   conversion is compiled into the CLI and its dependencies are included by the
   locked graph. The audit records the selected features and collects the target-filtered
   workspace graph conservatively, including build/test dependencies. Thus the
   default notice bundle also contains MCP notices; this is intentional
   over-inclusion, not a claim that every listed crate is linked into the CLI.
2. Matches every resolved dependency on its name, version and complete Cargo
   source. Separate Git revisions of the same crate remain separate records.
   Unknown packages, absent texts and changed metadata fail closed.
3. Hash-verifies the original `.crate` archive against Cargo.lock and copies
   reviewed notice bytes from that archive without extracting or executing code.
   It also verifies each notice's separately pinned SHA-256. Inline notices use
   pinned whole-source hashes plus explicitly reviewed line ranges.
   For Git dependencies, it reads regular blobs from the immutable locked commit
   through Git with replacement objects disabled, and checks their SHA-256. The
   working tree is not read for these notices.
4. Writes `THIRD-PARTY-NOTICES.txt`, retaining original license text, copyright
   lines, package/version, provenance and archive checksum. It preserves both
   Apache/MIT texts when supplied, the Unicode notice, nested spin license, and
   rmcp's complete Apache/MIT transition statement. It does not shorten rmcp's
   license to the Cargo `Apache-2.0` label. Separately retained original upstream
   notices are appended only for their matching locked package, after local path,
   immutable source URL, SHA-256, Git blob SHA-1, encoding and size checks. The
   pinned upstream text supplements rather than replaces the crate's own license;
   it does not create a FileForge license or clear a review gate.
5. Copies the installed Rust toolchain's `COPYRIGHT-library.html` and referenced
   `licenses/` directory, recording their hashes and `rustc -vV`. These inputs
   are from the selected toolchain. The collector also verifies the original
   `compiler_builtins` and `libm` notices in `licenses/rust-runtime-inventory.json`
   against the selected Rust commit, Git blob IDs and SHA-256, then copies them
   to `rust/upstream/`. Update those pins together with the CI toolchain.
6. Verifies that workspace crates carry no project license declaration and
   remain non-publishable. It checks the private-project policy and a separate
   recorded distribution approval, then applies all unresolved third-party and
   target-runtime review gates. It does not create or copy a project license.
   It records that policy, the graph, Cargo.lock hash, toolchain and status in JSON.

All copied bytes are deterministic for the same lockfile, target, feature flavor,
source archives, policy and toolchain. Archive timestamps/reproducible executable
builds are outside this script's scope. Include the **whole output directory**,
including Rust HTML/text files, in any later authorized archive. Packaging
must recurse; copying only top-level files loses Rust's notices.

## Inventory evidence and maintenance

On 2026-12-01 the inventory was extended for the full six-target dependency
graph, including the independently pinned DeckCraft, Craft Libraries, Krilla
and egui font sources. Registry entries use the locked crate checksum. Git entries
record the exact commit and retain the upstream license, attribution and bundled
notice texts found at that revision. For the older `alloc-stdlib`, `zune-core`
and `zune-jpeg` registry packages, notices missing from the archives were recovered
from their own `.cargo_vcs_info.json` revisions and checked against the original
Git blob IDs. The two Zune packages share identical upstream notice files while
retaining distinct provenance. The registry scanner explicitly lists Git sources
outside its scope and picks an archive that matches Cargo.lock when two mirrors
cache the same package. Run the full collector for the combined graph.

The locked upstream font records now include the Ubuntu, Hack, egui-icons and
emoji-icon-font texts alongside the existing OFL notice. The libwebp records
include the upstream patent grant as well as the copyright and license.
The embedded notice stream carries the executable distribution acknowledgment from
`jpeg-encoder`'s IJG license. The collector also retains the full original
IJG license in the third-party notices.
The GitLab full build excludes the optional external `CRAFT_FONTS_DIR` checkout
from release compilation. FileForge's ordinary use of already installed system
fonts for rendering is independent of that build input.

Named notice collection and byte verification establish provenance. The embedded
source and asset audit and the native runtime distribution decisions remain
separate entries in `licenses/distribution-review.json`.

The [JPEG encoder](../crates/fileforge-core/src/jpeg_processing.rs) embeds
[srgb.icc](../crates/fileforge-core/src/srgb.icc). Its 588 bytes match the
[Pillow ImageCms fixture](../crates/fileforge-core/tests/fixtures/pillow-srgb.icc)
described in the [fixture notes](../crates/fileforge-core/tests/fixtures/README.md).
Both files have SHA-256
`950f5f28411f2133c93b87293400092b11758bf538ced362addccf79630045a2`.
The [ICC experiment](../experiments/jpeg-icc-review.json) records the test
executable's digest separately. Record any replacement profile's origin and
digest alongside its [conversion contract](jpeg-processing.md).

The initial inventory covered 109 registry archives, all SHA-256 verified against
the workspace Cargo.lock. Target-filtered checks for both flavors resolved 85
third-party packages on Linux/macOS and 84 on Windows. These are metadata checks
on a Linux host, not native compilation or native runtime licensing validation.
The unfiltered lock also includes r-efi, whose original AUTHORS file contains
license statements, the MIT text and copyright notices; that complete file is
now inventoried. It is not resolved for any of the six configured target graphs.
Future inclusion still requires review under the unchanged distribution gates.

For each dependency update, obtain the official locked registry archive through
Cargo, verify its lockfile checksum, inspect the manifest and source/bundled
assets for notices, and update `licenses/cargo-inventory.json` only after reviewing
the exact original bytes. Preserve complete texts rather than substituting a
standard license template for a package's own copyright grant. A filename search
is a starting point, not a completeness audit. Recheck all six targets and both
flavors, including inline license ranges.

The `experiments/anydoc-rust` dependency graph and Adobe bcmap assets are **not**
part of the current CLI workspace dependency graph or packaged binary assets.
Their Adobe notice must be retained if those assets are later included; this
collector does not approve adding them to an archive. Any extra packaged assets
require a separate reviewed inventory and license decision first.

Only clear a distribution-review blocker after recording the evidence for its
resolution here (or in a linked review document), not merely to make CI green.
Do not clear the project-distribution approval merely because the owner chose
private status or no project license. Record any later explicit distribution
permission and its scope before changing the approval policy or enabling binary
archives. Native runtime decisions are target-specific; approval on Linux is
not Windows/macOS approval. No current policy grants permission to publish the
repository or Cargo packages.

## Offline host inventory comparison

With Python 3.11+, the pinned toolchain and the dependencies already cached,
run `python -B scripts/check_license_inventory.py` from the repository root.
The command runs locked, offline Cargo metadata for each of the six full host
targets. It writes JSON to stdout. Each missing package lists its targets,
name, version and complete Cargo source. Keep separate records for distinct
Git revisions even when the name and version match. An entry with no notice
references also counts as missing. Entries unused across these six graphs may
still serve other configurations.

Exit 1 reports gaps. Exit 2 means the comparison could not finish, for example
when an offline source is unavailable. Exit 0 covers inventory presence only.
The graphs include build and test dependencies. Use the collector for original
notice verification and the separate distribution review for release decisions.

## Tests

```sh
python scripts/test_package_licenses.py
python -B scripts/test_check_license_inventory.py
```

The offline synthetic tests cover original-byte preservation and rejection of
pending review, archive/notice tampering, unknown dependencies, missing owner
approval/evidence, unexpected project license declarations, enabled project
crate publishing, old policy schemas, missing Rust notices, missing target
review and stale output. Supplemental-notice tests cover original bytes,
unchanged policy gates, missing/changed files, invalid paths/source refs (including URL dot segments), unknown
fields, invalid encoding, size and symlinks. Real metadata checks
also run separately against all twelve target/flavor combinations. Expected
failure while the review policy is unresolved is a successful safety test, not
a completed distribution review.


### FileForge 0.0.5 host validation

The full profile now includes WordCraft and its locked Craft Libs revision.
The reviewed source inventory lacks entries for these sources. Collect the
resolved graph per target and review the exact source notices, bundled assets,
toolchain and platform runtimes before distribution. No previous review deferral
covers 0.0.5. The historical 0.0.4 evidence uses its original feature list.

Manual `validate` runs collect without a release scope. They may compile and
exercise the host with pending reviews and compare the embedded notice stream
against the collected bytes. A successful readback only verifies those bytes.
Validation never stages or uploads archives. The explicit `package` path still
stops before compilation if the audit reports any blockers.

### FileForge 0.0.3 GitHub host runtime

On 2026-12-15 the owner requested unsigned GitHub builds of the host runtime
and delivery through Nexora after being informed of the open attribution
reviews and the visibility of Actions artifacts. For this build the pending
embedded source, bundled data and native runtime reviews are carried forward
as explicit deferrals. Their status remains open in the audit. This scope is
limited to the six full-feature 0.0.3 host archives and excludes the standard
CLI and MCP Release workflow.

The [host runtime workflow](../.github/workflows/host-runtime.yml) ran manually
on main. The scope key was `github-runtime-v0.0.3`. The policy commit may only
change the review record on top of its named source commit. Compiler, lockfile,
platform, original notices and binary baseline checks still apply. The 0.0.3 archives
contained the license audit. Verify the Actions commit, run ID and package
digest against build.json before selecting assets for Nexora.

### FileForge 0.0.4 GitHub host runtime

On 2026-12-23 the owner authorized publishing the host update after
verification without waiting for the outstanding reviews. This deferral
covers the six unsigned full-feature 0.0.4 archives built by the manual
[host runtime workflow](../.github/workflows/host-runtime.yml) on GitHub
and distributed through Nexora. Actions artifacts may be publicly accessible.
The standard CLI and MCP Release workflow is outside this scope.

The scope key is `github-runtime-v0.0.4`. A separate policy-only commit binds
the exact source commit, lockfile digest, Rust compiler commit and targets.
The audit keeps the embedded source and bundled data review, Weavon and Rust
1.99.0 attribution review, and native runtime review open. Original notices,
binary baseline checks and installed capability checks remain required.

Each archive contains one executable. Compare its digest and the archive
digest with `build.json`, check the source commit and workflow run, and
verify the bundled notices through `fileforge --licenses` before selecting
the package for Nexora. Retain `license-audit.json` with the build evidence.

#### Offline evidence for run 51283354239

The six saved Nexora archives and their single executables matched the
GitHub artifacts and recorded SHA-256 values. The source parent was
`567631e2b75051de8178322de4f07cd51793a525`. Its sole change in the build
commit was the distribution review record. Within each OS, both architectures
had identical package inventories, Rust file lists and recorded notice hashes.

| OS | Packages per target | Source excerpts | Direct dependencies x64 / ARM64 | Notice SHA-256 prefix |
| --- | ---: | ---: | ---: | --- |
| macOS | 288 | 183 | 3 / 3 | `bc4918ee70a4` |
| Linux | 287 | 143 | 6 / 5 | `c6c346d21b15` |
| Windows | 285 | 139 | 4 / 4 | `0a64866abbdc` |

Reproduce with Python 3.11+, 7z on PATH and both Git commits locally.
The evidence directory holds six `fileforge-runtime-<platform>.zip` Actions
artifacts, the Nexora copies under `assets/` and a saved `verified.json`
array with `os`, `arch`, `format`, `file`, `size_bytes`, `sha256`,
`exe_rel_path` and `worker` (executable SHA-256) per copy.

```sh
python -B scripts/verify_host_evidence.py /path/to/evidence --run 51283354239 --commit 05c2e7daa95c1cf70eb993407544e76480c1c6ca
```

This check assumes trusted receipts and Git history. It reads the CI
`--licenses` results without executing the binaries or fetching sources.
Each audit still carries all three deferred entries.

1. **Embedded source and data.** Reported package rows matched the pinned
   inventory and lockfile. Nine upstream references resolved to six local
   notice files. Independently scan the actual source trees and non-Cargo
   assets for omissions, including code copied into other files.
2. **Weavon and Rust.** Each audit lists 36 Weavon packages at the revision
   linked above, 13 Rust files including `COPYRIGHT-library.html` and two
   pinned Rust supplemental notices. Trace the embedded Weavon datasets and
   included Rust library components to their original attributions.
3. **Native components.** No direct import was marked unknown. Linux reported
   glibc 2.28 and macOS reported a 12.0 deployment target. Windows link
   summaries identify libcmt and libvcruntime 14.44.35207 on x64 and
   14.52.37025 on ARM64, both with libucrt 10.0.26100.0. Retain original
   linker maps and compare selected objects against toolchain provenance
   and notices. Static and transitive coverage remains open.
