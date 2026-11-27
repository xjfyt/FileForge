# Binary notice collection and distribution gate

FileForge currently remains a private project, is not being released as open
source, and has no project license selected or granted. The previous
`MIT OR Apache-2.0` workspace declaration has been removed; every project crate
uses `publish = false` directly or through workspace inheritance. No project
license text is being added. GitHub reported `xjfyt/FileForge` as `PRIVATE` on
2026-11-04; repository visibility is a service setting and must be rechecked
before sharing rather than inferred from this document.

Third-party dependencies retain their own licenses and original notices. Private
repository visibility does not remove those obligations or authorize binary
distribution. Build/test success is likewise not distribution approval.

## Current status

Binary archive publication is **blocked pending review**. Compiling and testing
remain useful and can run before this gate. Do not call the generated notice
bundle complete or distribution-ready, and do not use a “CI only” label to bypass
the gate. Artifact access is still access to a copy of a binary.

`licenses/distribution-review.json` records the outstanding decisions:

- The project mode is `private-no-project-license`. Binary distribution requires
  separate, recorded owner approval; the committed approval is currently false.
  This is not an outstanding request to choose an open-source license. Do not
  invent a license, copyright owner, or permission from the repository name or
  its private status.
- Source-embedded notices and other bundled code need a complete review. Named
  license files alone are not proof of coverage. The inventory preserves 208 full archive notice files, 92 source-inline ranges and one pinned upstream license,
  including the original queue/regex licenses and source attributions. The
  [source notice review](third-party-notice-review.md) records verified additions,
  reproducible scanning and outstanding provenance/coverage limits. These
  additions do not complete the review or clear its blocker.
- Each target needs a native-runtime review, including the statically linked
  Windows CRT and compiler/runtime components. Copying Rust's notice report
  does not prove coverage of everything a native linker includes.

These are review limits, not a claim that a dependency violates its license.
No MiWork-specific licensing rule has been established. MiWork's platform
baseline is separate from this notice-coverage work.

## Reproducible collector

Use Python 3.11+ in the build environment containing the fetched Cargo registry
and the Rust toolchain used to build the binary:

```sh
python scripts/package_licenses.py \
  --target x86_64-unknown-linux-gnu --flavor default --output dist/licenses
```

The output directory must not already exist. A nonzero status prohibits publishing
an archive; inspect `dist/licenses/license-audit.json` for blockers. GitLab validates
a temporary ZIP in the packaging job and retains only reports while review is blocked.
A setup failure may occur before a report is written and also prohibits upload.
There is deliberately no `--ignore-errors`, `--force`, or implicit approval mode.

The collector:

1. Runs `cargo metadata --locked --offline --filter-platform TARGET`, selecting
   `fileforge-cli/mcp` for the MCP flavor. The GitLab full flavor uses the same
   explicit desktop feature list as its build (`native-webp`, `mcp`, and
   `pdf-render-native`). It collects the target-filtered
   workspace graph conservatively, including build/test dependencies. Thus the
   default notice bundle also contains MCP notices; this is intentional
   over-inclusion, not a claim that every listed crate is linked into the CLI.
2. Matches every resolved registry dependency against the committed inventory,
   declared license, source, version and lockfile checksum. Unknown packages,
   absent texts and changed metadata fail closed.
3. Hash-verifies the original `.crate` archive against Cargo.lock and copies
   reviewed notice bytes from that archive without extracting or executing code.
   It also verifies each notice's separately pinned SHA-256. Inline notices use
   pinned whole-source hashes plus explicitly reviewed line ranges.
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
   are from the selected toolchain, not regenerated license approximations.
6. Verifies that workspace crates carry no project license declaration and
   remain non-publishable. It checks the private-project policy and a separate
   recorded distribution approval, then applies all unresolved third-party and
   target-runtime review gates. It does not create or copy a project license.
   It records that policy, the graph, Cargo.lock hash, toolchain and status in JSON.

All copied bytes are deterministic for the same lockfile, target, feature flavor,
source archives, policy and toolchain. Archive timestamps/reproducible executable
builds are outside this script's scope. Include the **whole output directory**,
including Rust HTML/text files, in any later authorized archive. ZIP packaging
must recurse; copying only top-level files loses Rust's notices.

## Inventory evidence and maintenance

The initial inventory covers 109 registry archives, all SHA-256 verified against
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

## Tests

```sh
python scripts/test_package_licenses.py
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
