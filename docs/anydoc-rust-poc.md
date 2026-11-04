# AnyDoc Rust adapter: bounded Milestone B experiment

Executed 2026-11-04 on Linux x86_64, Rust 1.99.1. **No extraction command or engine was added to FileForge.** This establishes a reproducible narrow API experiment, not production containment or format compatibility.

<a id="reproduce-and-inspect"></a>

## 一、Reproduce and inspect

The [isolated experiment](../experiments/anydoc-rust/README.md) includes source, a standard-library synthetic fixture generator, smoke runner, separate `Cargo.lock` and a license-expression inventory. It is not a root workspace member. No binary, large fixture, compiler cache or external corpus is checked in.

`anydoc = "=0.2.4"` came from the official crates.io registry. Archive SHA-256: `cf0d78e4cfe3654eb3ea04422ec5a94352000ee56e97902125e68e51f7527062`. The fresh dependency graph resolves **pdf-inspector 1.25.2**, not the minimum 1.14.2 in AnyDoc's manifest; this must not be conflated with the earlier Python-wheel dependency tree. The committed lockfile records all exact versions/checksums. AnyDoc and pdf-inspector declare Rust 1.88; only 1.99.1 was exercised here.

<a id="exact-checks-and-results"></a>

## 二、Exact checks and results

All nine runtime checks passed using the repository's generated minimal fixtures:

1. `network_denied`: a child creating an Internet socket receives EPERM.
2. `enforced_rlimits`: child reads back the expected hard/soft address-space, CPU, file-size, descriptor and core-dump limits.
3. `fixtures/sample.docx`: extraction exits 0 and contains `MARKER_DOCX_731` (42 UTF-8 output bytes).
4. `fixtures/sample.pdf`: extraction exits 0 and contains `MARKER_PDF_731` (32 output bytes).
5. `edge/broken.docx`: exits 1 with `malformed`, no output.
6. `edge/scan.pdf`: exits 1 with `needsOcr`, no output or hosted OCR fallback.
7. `input_limit`: 8 MiB + 1 input byte rejected before parsing, no output.
8. `unsupported_format`: PPTX request rejected by this deliberately narrow adapter.
9. `output_limit_after_parse`: 4,837-byte compressed DOCX expands beyond 4 MiB of Markdown and is rejected, no output. This checks output publication, **not** peak parser allocation.

Two Rust unit tests also passed (oversize input and malformed DOCX), plus `cargo fmt --check` and strict Clippy. The earlier isolated run used richer sibling fixtures and also passed nine checks; its DOCX/output sizes differ. Neither run is a performance benchmark, full quality suite or hostile-input certification.

<a id="actual-boundaries-and-missing-guarantees"></a>

## 三、Actual boundaries and missing guarantees

The adapter uses `anydoc::to_markdown_bytes`, not `to_markdown(path)`, and accepts only explicit DOCX/PDF selections. Stdin reads are capped at 8 MiB + 1; accepted input is at most 8 MiB, returned Markdown at most 4 MiB. Upstream's path helper calls `std::fs::read` and would bypass FileForge's descriptor-based path policy if used directly.

AnyDoc contains fixed safeguards: 128 MiB per decompressed ZIP entry, 512 MiB total read, 100,000 entries, XML depth 256 / 2,000,000 nodes per part, plus spreadsheet expansion and asset caps. These are useful but not a configurable whole-process budget. Its public API returns a complete String and exposes no deadline/cancellation argument; PDF uses a separate parser. An input cap, output length check or timed thread alone does not bound parser memory/time. This does not mean that the PDF dependency has no individual limits.

Source verification on 2026-11-04 confirmed that locked pdf-inspector 1.25.2 sets `MAX_STREAM_DECOMPRESSED_BYTES = 8 * 1024 * 1024` in `src/lib.rs:4370–4389` and passes it to lopdf 0.45.0 loader options for object/xref streams; selected CMap/font-inspection paths also use this bound. Page-content extraction separately passes a 64 MiB budget to lopdf and caps operations at 1,000,000 (`src/extractor/content_decode.rs:13–20`). The byte budget is not an exact returned-buffer ceiling: lopdf `src/document.rs:631–662` appends a newline after each accepted stream outside the budget check. Predictor intermediate allocations are not directly constrained by that byte value. These are local operation limits, not an aggregate document/worker allocation budget or proof that every decompression path is bounded. In particular, embedded-font `font_file_data` still calls the unlimited `decompressed_content()` API (`src/extractor/fonts.rs:2437–2447`); page-content limit failures can return an empty successful page result. The archive checksums match the experimental lockfile, and the inspected cached source bytes match those archives. See [the exact paths, predictor-allocation risks and failure-contract analysis](decisions/ADR-0004-pdf-extraction.md). This was source review, not a new malicious-input or resource-exhaustion test.

The Linux runner applies before exec:

- 1 GiB virtual address space, 10 seconds CPU, 8 MiB per output file, 32 descriptors, zero core dumps (hard and soft limits).
- 20-second parent timeout; output/error streams go to temporary files rather than unbounded capture pipes.
- seccomp EPERM rules for socket/socketpair/connect/sendto/sendmsg/sendmmsg/io_uring_setup, with inherited descriptors closed. Filter/limit setup fails closed.

The socket and configured-limit checks are tested. Exhaustion of every OS limit and the wall-time kill path are **not** independently stress-tested. This is **not a general sandbox**: filesystem isolation and descendant-process containment are absent, and no Windows/macOS equivalent is implemented. Use only generated fixtures. Production integration still requires platform worker containment, process-tree timeout/cancellation, path-safe input transfer, bounded output publication, structured warnings/errors and adversarial/fuzz regression tests.

The locked pdf-inspector node enables only `default`, whose feature list is empty. OCR, model download, Python, vision and render-pdfium are not enabled. Runtime network denial is separate from this source/feature evidence; no document was uploaded.

<a id="license-and-release-gates"></a>

## 四、License and release gates

The [license inventory](../experiments/anydoc-rust/licenses.json) records 138 third-party registry packages across the metadata target graphs; no declaration was missing. It is an engineering inventory, **not** a finished redistribution audit or legal opinion. `r-efi` offers MIT OR Apache-2.0 OR LGPL-2.1-or-later, so LGPL is not its sole option. Unicode, BSD and Zlib materials need their applicable notices too.

AnyDoc and pdf-inspector declare MIT, but pdf-inspector also embeds Adobe bcmaps under a separate three-clause BSD-style notice. The [full Adobe notice](../experiments/anydoc-rust/ADOBE-BCMAPS-LICENSE) is retained. A future binary release must collect full license texts/attribution for all dependencies and embedded assets; do not label everything MIT. Full source-license reconciliation, vulnerability scanning and clean cross-platform builds remain outstanding.

Versioned sources: [AnyDoc API](https://docs.rs/crate/anydoc/0.2.4/source/src/lib.rs), [fixed limits](https://docs.rs/crate/anydoc/0.2.4/source/src/package/limits.rs), [PDF route](https://docs.rs/crate/anydoc/0.2.4/source/src/formats/pdf.rs), [pdf-inspector manifest](https://docs.rs/crate/pdf-inspector/1.25.2/source/Cargo.toml), [Adobe notice](https://docs.rs/crate/pdf-inspector/1.25.2/source/external/bcmaps/LICENSE).
