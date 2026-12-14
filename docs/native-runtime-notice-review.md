# Native runtime evidence and notice review

## Status and evidence boundary

Technical review dated 2026-11-04. **No runtime, rendering engine, distribution,
or project-license approval is granted by this document.** FileForge stays
private, with no project license; binary publication and all existing distribution
review gates remain unchanged. This is not legal advice.

This review used original installed Rust files, official vendor documents and
read-only CI evidence. No third-party source was executed. It separates evidence
of build configuration, executable dependency checks and the provenance of
objects actually included by the linker. These are different kinds of evidence.

CI evidence below is from [run 41798099624](https://github.com/xjfyt/FileForge/actions/runs/41798099624),
retrieved 2026-11-04 08:28:42–08:29:02 UTC. Existing, previously downloaded
[7fa6a23 audit artifacts](https://github.com/xjfyt/FileForge/actions/runs/41792911258)
were used only for Rust notice hashes. Their older project-policy blockers are
historical and must not replace today's private/no-project-license policy.

## Six native target observations

All six default-flavor jobs in run 41798099624 completed the executable
architecture/baseline check successfully. This review did not obtain the CI
executables: the binary packaging/upload steps remained skipped. That historical run
uploaded only license-audit JSON, not raw dependency reports or linker maps.

- Windows x64: [job 126466924268](https://github.com/xjfyt/FileForge/actions/runs/41798099624/job/126466924268)
  used `windows-2022`, image `20261025.346.1`.
- Windows ARM64: [job 126466925449](https://github.com/xjfyt/FileForge/actions/runs/41798099624/job/126466925449)
  used `windows-11-vs2026-arm64`, image `20261101.203.1`. Do not assume that the
  x64 and ARM64 builds use the same Visual Studio generation or applicable
  component terms. Image names alone do not identify the exact linker selected.
- Linux x64: [job 126466924111](https://github.com/xjfyt/FileForge/actions/runs/41798099624/job/126466924111)
  used `ubuntu-22.04`; ARM64: [job 126466924507](https://github.com/xjfyt/FileForge/actions/runs/41798099624/job/126466924507)
  used `ubuntu-22.04-arm`. Actual compilation/test runs inside the corresponding
  architecture's manylinux_2_28 container. The mutable image tag is resolved and
  its digest written locally, but that run did not upload the report.
- macOS x64: [job 126466924431](https://github.com/xjfyt/FileForge/actions/runs/41798099624/job/126466924431)
  used `macos-15`, image `20260824.0482.1`; ARM64:
  [job 126466924309](https://github.com/xjfyt/FileForge/actions/runs/41798099624/job/126466924309)
  used `macos-15-arm64`, image `20261028.0489.1`. Exact selected Xcode/SDK/linker
  identities are not recorded in the current license audit.

The checks establish the following limited facts:

- Windows builds request `-C target-feature=+crt-static`. PE imports must exclude
  DLLs named vcruntime*, msvcp* and concrt*. Windows system UCRT imports are
  deliberately not forbidden by the MiWork compatibility contract. The parser
  checks ordinary imports, not a complete transitive/delay-load inventory. An
  absent DLL import does not identify every statically incorporated CRT object.
- Linux checks ELF machine, interpreter, GLIBC requirements at most 2.28 and a
  permitted DT_NEEDED set. The x64 loader is `/lib64/ld-linux-x86-64.so.2` and
  ARM64 loader `/lib/ld-linux-aarch64.so.1`. The allowed library set is not the
  actual list. Raw ELF reports exist during the job but are not retained.
- macOS checks Mach-O architecture and deployment target 12.0. It does not yet
  collect load-command library names, system frameworks, rpaths or a link map.
  Therefore this review cannot claim that all macOS dependencies are OS-provided.

A separately inspected local `target/release/fileforge` (SHA-256
`a5cd7ffe1463caf145b8b94d1ed8a9a9a9f145454869e0379502007b16ff6c9a`)
imports libgcc_s.so.1, libc.so.6 and ld-linux-x86-64.so.2, and requires GLIBC up to
2.34. It is **not a CI artifact or evidence of the CI baseline**; it illustrates
why the exact executable and build environment must be bound to each report.

## Rust standard library and compiler runtime

The installed Rust is 1.98.1, commit
`48a229ceaefd4985c50990b14116b6d856af0985`, LLVM 22.1.8. All twelve cached
7fa6a23 target/flavor audits contain identical hashes for `COPYRIGHT-library.html`
and the twelve files under `share/doc/rust/licenses/`; all thirteen hashes match
the installed local toolchain. The HTML SHA-256 is
`68129500b616d5838629e68f55ff3aed5e096dacf60ce9eb41bbe599a563afa6`.

The current collector already preserves that whole HTML report and the license
files, including Apache, MIT, Unicode, BSD, LLVM exception and GCC exception
texts. Keep them together. The HTML includes attribution such as Rust, Unicode
and Crossbeam contributors and a conservative dependency report across targets.
It is not an actual-link manifest: identical reports across six targets do not
mean identical incorporated runtime code. Merely finding a GPL, font or other
license text in the toolchain directory does not prove that component is linked.

A concrete coverage question remains for compiler-builtins:

- The installed target library directory contains `libcompiler_builtins-*.rlib`,
  but neither installed copyright HTML report names compiler_builtins,
  compiler-builtins or compiler-rt. This is a provenance/coverage gap to trace,
  not proof that every FileForge binary contains every builtins object.
- At the exact Rust commit, the official
  [compiler_builtins manifest](https://github.com/rust-lang/rust/blob/48a229ceaefd4985c50990b14116b6d856af0985/library/compiler-builtins/compiler-builtins/Cargo.toml)
  declares version 0.1.160 and
  `MIT AND Apache-2.0 WITH LLVM-exception AND (MIT OR Apache-2.0)`.
  It must not be reduced to the Rust top-level MIT-or-Apache label.
- Its original [LICENSE.txt](https://github.com/rust-lang/rust/blob/48a229ceaefd4985c50990b14116b6d856af0985/library/compiler-builtins/LICENSE.txt)
  is 15,078 bytes, SHA-256
  `ab6eec6caf0fa5775e411c7a8bc6a45c4ef2956b0980b157ab74fc5cd62a928b`.
  It identifies compiler-rt derivation and further credits. The linked
  [libm notice](https://github.com/rust-lang/rust/blob/48a229ceaefd4985c50990b14116b6d856af0985/library/compiler-builtins/libm/LICENSE.txt)
  also contains original math-library attribution. The packaging collector
  preserves both original texts. It matches the installed Rust commit against
  `licenses/rust-runtime-inventory.json` and verifies each Git blob ID and
  SHA-256 before copying. The supplement covers these documents and records their
  exact provenance. Linker evidence and component review are still tracked per
  target.
- The LLVM exception relaxes specified Apache redistribution conditions for
  qualifying embedded compiled portions. Its scope must be considered alongside
  MIT-derived portions and actual linked objects; neither “all notices waived”
  nor “every template is mandatory” follows from the manifest alone.

## Windows MSVC and UCRT evidence still needed

On 2026-12-01 a local Windows x64 diagnostic rebuild of the full FileForge
feature set with Rust 1.98.1 and static CRT emitted an MSVC link map. The map
identified contributed objects from `libcmt`, `libvcruntime`, `libucrt`,
`compiler_builtins` and libwebp. A second diagnostic link with `/VERBOSE:LIB`
identified the archives actually searched by the linker. It used Visual Studio
Community 2022 17.14.37906.3, MSVC 14.44.35207 and Windows SDK 10.0.26100.0.
The corresponding map SHA-256 was
`e49e838007c897da5b6330973ed004150632781625484651dc816d91d8654bcf`.

| Selected x64 archive | SHA-256 |
| --- | --- |
| `libcmt.lib` | `8fe40dd342b90b35d62b8f5d55b4e92df7785c122976618365cfe3b014cc857a` |
| `libvcruntime.lib` | `e4f8daf356d63592ff6d6f7ad90c8c9da4c1230273ad113a9a2b56afd6bfcb04` |
| `libucrt.lib` | `c3a20426b5142bfd0848468a3b95c47440759f0391ef2764e5020672811803cb` |

The evidence describes the local x64 build. The December GitLab receipts below
identify the runner's separate CRT builds. The applicable Microsoft distribution
terms still require review. See the [Microsoft redistribution guidance](https://learn.microsoft.com/en-us/cpp/windows/redistributing-visual-cpp-files).

GitLab Windows packaging now emits `msvc-link.json` for the exact link used
by the candidate. It verifies the three static CRT archives against contributing
objects in the map and matches the linker's `/LINKREPRO` archive copies by
SHA-256 to the installed target SDK and toolset. The report binds those versions
and hashes to the final executable hash and source commit. CI reads the map
line by line and rejects files larger than 128 MiB. The raw map, reproduction
files and local paths stay private. The report identifies those three inputs
and does not establish their distribution terms or overall runtime completeness.

Microsoft's [CRT library reference](https://learn.microsoft.com/en-us/cpp/c-runtime-library/crt-library-features?view=msvc-170)
separates static `libucrt.lib` from the `ucrt.lib` import library, and static
`libvcruntime.lib` from dynamic counterparts. UCRT ships with Windows 10 onward;
its SDK provenance is distinct from the MSVC toolset. Debug CRT variants are not
redistributable. These facts explain which files to identify, not which ones the
current binary actually incorporates.

The [VS2022 distributable list](https://learn.microsoft.com/en-us/visualstudio/releases/2022/redistribution)
and [VS2026 list](https://learn.microsoft.com/en-us/visualstudio/releases/2026/redistribution)
are version-specific and conditional on the applicable software terms. VS2026
also explicitly excludes prerelease/preview components. Obtain the exact
installed edition, toolset, SDK, relevant license/third-party-notice files and
selected library provenance for each architecture before a distribution decision.

The official [2026 Enterprise/Professional terms](https://visualstudio.microsoft.com/license-terms/vs2026-ga-pro-enterprise/)
include conditions concerning added functionality and downstream protective terms
for distributable code. The separate [2026 runtime EULA](https://visualstudio.microsoft.com/license-terms/vs2026-ga-visualcpp-v14-redist-runtime/)
and [2015–2022 runtime EULA](https://visualstudio.microsoft.com/license-terms/vs2022-cruntime/)
are not, by themselves, an established static-library distribution authorization.
Do not invent a Microsoft notice, adopt new user-facing terms, or claim that
copying an EULA alone resolves the gate. Match the actual installed component's
terms and third-party notices first; applicability remains unresolved.

## Linux and macOS boundaries

For Linux, distinguish dynamic system dependencies from copied runtime libraries
and startup/compiler objects actually incorporated into the executable. The
[glibc 2.28 license text](https://github.com/bminor/glibc/blob/glibc-2.28/COPYING.LIB)
and [GCC Runtime Library Exception](https://www.gnu.org/licenses/gcc-exception-3.1.en.html)
are separate sources; an exception applies to covered files and eligible use,
not every file merely called a runtime. Exact manylinux digest, RPM provenance,
compiler/startup-object identities and any bundled library decision remain to be
recorded. The Rust `libc` crate's license is not the system glibc license.

For macOS, distinguish references to installed system libraries/frameworks from
redistributing SDK or compiler runtime code. The official
[Xcode and Apple SDKs agreement](https://www.apple.com/legal/sla/docs/xcode.pdf)
is an applicable review source. The December GitLab receipts below identify the
SDK, compiler and observed direct libraries. No system frameworks or SDK files
should be added to a package merely to make it self-contained.

## December 1 GitLab runner evidence

The reports below bind the observed inputs to the candidate commit and binary
SHA-256. GitLab retains the reports for each job. Asset upload remains controlled
by the recorded distribution review.

| Target | Runner evidence |
| --- | --- |
| Linux x64 | GCC 14.2.1, manylinux image `sha256:946c5ca43533c9423561207da5b5da9bb6d2e6f588a777abd086a1c98849243b`. The executable requires at most GLIBC 2.28. Direct dependencies are the x64 loader, libc, libdl, libgcc_s, libm and libpthread. (GitLab job 3313) |
| Linux ARM64 | GCC 14.2.1, manylinux image `sha256:ffdc06028d10f2d1e1839ae25d702d886673a3d602ba7e0cf7768aa38d9b9980`. The executable requires at most GLIBC 2.28 and uses the ARM64 loader with libc, libdl, libgcc_s, libm and libpthread. It ran in the ARM64 container on the Linux x64 runner via QEMU. (GitLab job 3314) |
| macOS ARM64 | SDK 27.0 and Apple clang 21.0.0. The signed executable declares minimum macOS 12.0, with CoreFoundation, libSystem and libiconv as its direct dependencies and zero rpaths. (GitLab job 3335) |
| macOS x64 | Same SDK, compiler, deployment target, direct dependencies and rpath count, with the signed x64 executable exercised via Rosetta. (GitLab job 3336) |
| Windows x64 | Static CRT evidence identifies three archives from MSVC 14.51.36231 and Windows SDK 10.0.26100.0 for the signed candidate. (GitLab job 3355) |
| Windows ARM64 | The signed cross-built candidate identifies the same toolset and SDK versions, with separate ARM64 archive digests. Test executables compiled and target-device execution remains separate. (GitLab job 3358) |

| Archive | Windows x64 SHA-256 | Windows ARM64 SHA-256 |
| --- | --- | --- |
| `libcmt.lib` | `d4cc4c224455825dec1669f9ad6a9872a4f5b37ed1daae1fd0b9044d7650d908` | `66c641d9053909ad68c241b7fa000926390af37fe180cf430429edbeea195651` |
| `libvcruntime.lib` | `f0a898588ecb26fe4c7530b2495a6fe5e768856309a33391702a3cbcb72b0589` | `a96ec51978ad4a0d3631be3899dac61b750179c527d6960bdb9d63e9206eaaaa` |
| `libucrt.lib` | `c3a20426b5142bfd0848468a3b95c47440759f0391ef2764e5020672811803cb` | `bcff00cf6e36a244e6d368c05d70ae8f8c9b90414d60742813a9662f45fac722` |

Microsoft documents MSVC 14.51 with Visual Studio 2026, including build
`14.51.36231`. The runner evidence identifies the toolset generation. The
licensed edition and applicable distribution terms still require confirmation.
[Microsoft MSVC release notes](https://learn.microsoft.com/en-us/cpp/overview/what-s-new-for-msvc#whats-new-for-msvc-build-tools-version-1451)

Both current macOS reports identify the direct dependencies and contain no
unrecognized ones. The ZIP recipe packages the CLI, README and notice directory.
Mac and Linux startup and compiler object provenance still need review, even when
the dynamic dependencies are OS-provided. The reports do not establish that
every loaded dependency or required notice has been identified.

## Diagnostic-only implementation and remaining plan

Following the initial evidence review, the current worktree adds
`scripts/runtime_audit.py` and offline negative controls, plus explicit JSON-only
CI upload. A new exact-commit native run is still required. Historical run results
above do not validate this new implementation. Binary publication and license
gates remain unchanged. The implementation and remaining limits are:

1. Produce `runtime-audit.json` beside the current license audit. Bind it to
   repository commit, target, flavor, binary SHA-256 and size, Rust commit/version
   and available tool versions. Runner image and full selected Windows toolset
   identification are not implemented. Always report `distribution_allowed: false`
   and explicit missing-evidence fields; this report cannot clear another gate.
2. Re-read ELF versions/DT_NEEDED/interpreter using readelf inside the same
   container; parse ordinary PE imports and Mach-O load commands directly.
   Retain only allowlisted library names and the count of rpaths, never raw rpaths;
   label missing delay-load/transitive coverage rather than claiming completeness.
3. Record available compiler/linker/SDK versions using narrowly parsed output.
   Windows currently records only the PE linker-version bytes, not a verified
   installation identity; SDK and selected toolset remain explicitly unknown.
   Future work must identify actual Windows-selected release CRT libraries,
   not every library installed. A subsequent instrumented link trace/map is necessary for exact
   static-object provenance. Do not silently replace actual evidence with an
   installed-library inventory. Retain hashes and normalized SDK/MSVC-relative
   names, not raw absolute paths or complete command lines.
4. Linux diagnostics must come from inside the same resolved manylinux container;
   record its digest, compiler, linker and glibc version when available. Exact
   runtime package provenance is pending. macOS records Xcode, SDK and clang
   versions when available; selected linker identity is still unknown. Parse link maps only in a
   separate explicitly instrumented run if the current build did not generate
   one; mark any additional build as such, with its own binary hash.
5. Upload **only an explicit `runtime-audit.json` filename**, never `dist/**`,
   binaries, objects, rlibs, libraries, maps, raw logs or environment dumps.
   Allow only schema-defined primitive fields and bounded arrays of normalized
   names/versions/hashes. Reject traversal, absolute/private paths, unknown fields,
   unexpected file types and overlarge data before upload. Remove raw staging
   evidence from the upload path. A sanitizer failure should suppress diagnostic
   upload, not bypass tests or enable binary artifacts.
6. Keep the original build/tests and compatibility checks unchanged. Diagnostics
   can fail or remain incomplete while all distribution blockers still hold.

Implemented offline tests cover: synthetic ELF x64/ARM64, PE x64/ARM64 (including UCRT,
forbidden MSVC names and delay-import coverage flags), and Mach-O x64/ARM64
fixtures; target/architecture mismatch and invalid flavor/digest syntax;
truncated/unknown formats; absent SDK or
link trace; malicious/absolute paths; extra fields; UTF-8/size limits; and an
artifact whitelist check for the explicit diagnostic upload path. Symlink tests
are explicitly skipped where the host does not permit creating test symlinks.
Run the workflow YAML/context guard and verify an unsuccessful diagnostic cannot
activate the existing archive steps. Flavor is an explicitly supplied build label, not inferred from executable
contents; SHA-256 is computed from the observed bytes, not compared with an
independent expected release hash. The script rechecks SHA-256 after inspection and rejects an observed
mismatch; it does not lock the file or guarantee an atomic snapshot. Synthetic tests demonstrate parser behavior,
not real six-target license coverage. The later native run must supply that data.

The schema bounds apply to the final JSON and accepted input sizes. Tool output
is captured locally and rejected after capture if oversized; this is not a hard
streaming memory limit or a sandbox for hostile tools. Diagnostics inspect our
own build products and invoke installed read-only inspection tools, not the
product executable or third-party parser code. Raw tool text and errors are not
uploaded; optional unavailable versions remain `unknown`, while required Rust,
format and Linux dependency evidence failures reject the report and fail the job.
