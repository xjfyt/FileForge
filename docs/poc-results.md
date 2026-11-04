# Conversion POC results

Date: 2026-11-04. These are executed synthetic-fixture smoke tests, not a compatibility certification or production benchmark. No candidate was accepted merely because its README advertised a route.

<a id="tested-versions-and-provenance"></a>

## 一、Tested versions and provenance

| Candidate | Executed version | Source |
|---|---|---|
| AnyDoc | firecrawl-anydoc 0.2.4 Python wheel | [Official repository](https://github.com/firecrawl/anydoc), PyPI |
| Office Oxide | office-oxide 0.1.16 Python wheel | [Official crate](https://docs.rs/crate/office_oxide/0.1.16), PyPI |
| libreoffice-rs | libreoffice-pure 0.5.8 CLI | [Official repository](https://github.com/clark-labs-inc/libreoffice-rs), crates.io, installed with `--locked` |
| officekit | officekit-cli 0.1.1 | [Official repository](https://github.com/tixena/officekit), crates.io; build status below |

The libreoffice-pure lockfile resolved `lo_core` 0.5.5 and `lo_impress` 0.5.3. Toolchain: Rust 1.99.1, Linux x86_64. Registry releases, not arbitrary Git HEAD, were tested.

<a id="fixtures-and-validation"></a>

## 二、Fixtures and validation

Four locally generated inputs contain unique markers:

- DOCX: heading, English and `中文测试`, a 2×2 table.
- PPTX: default title/content layout, title and two body lines including CJK; 4:3 source size. Its shape positions are inherited from its slide layout, a normal PPTX feature.
- XLSX: two numeric rows, an uncached `SUM(B2:B3)` formula (expected 49).
- PDF: one text page.

Installed real LibreOffice converted the OOXML fixtures to genuine binary OLE DOC/PPT/XLS files. `file` confirmed Composite Document File V2, so legacy tests are not renamed ZIPs. Real LibreOffice also rendered the same PPTX correctly, including CJK and inherited positions; this rules out a broken fixture or simply absent system CJK fonts for the observed candidate rendering failure.

Checks included output existence, process exit, decoded PNG dimensions/nonblank pixels, independently parsed PDF page count and text markers, inspection of generated Markdown/CSV/HTML, and visual inspection of rendered images. Markdown escapes were normalized before marker comparison. All timings were single runs with mixed startup conditions and are deliberately not promoted as comparative benchmarks.

<a id="extraction-results"></a>

## 三、Extraction results

| Input → Markdown | AnyDoc 0.2.4 | Office Oxide 0.1.16 |
|---|---|---|
| DOCX | Marker, CJK and table retained | Marker, CJK and table retained |
| PPTX | Marker and both body lines retained | Marker and both body lines retained |
| XLSX | Text and numeric values retained; uncached formula result blank | Same; includes sheet heading |
| Text PDF | Marker retained | Explicit unsupported-format error |
| DOC | Marker, CJK and table retained | Marker, CJK and table retained |
| PPT | Marker and CJK retained | Marker and CJK retained |
| XLS | Marker retained; recalculated cached total 49 | Same |

Additional negative tests:

- Image-only PDF: AnyDoc returns `NeedsOcrError: page 1 of 1 needs OCR`; Office Oxide rejects PDF.
- Corrupt DOCX ZIP: AnyDoc returns `MalformedError`; Office Oxide reports invalid ZIP.
- Hosted OCR was not enabled. No fixture was uploaded to an OCR service.

Conclusion: both are credible local extraction candidates on this very small corpus. AnyDoc supplies the tested PDF text route; neither uncached XLSX result should be presented as a recalculated value.

<a id="libreoffice-pure-058-results"></a>

## 四、libreoffice-pure 0.5.8 results

| Route | Actual result | Acceptance caveat |
|---|---|---|
| DOCX → PDF | Parseable one-page PDF; marker/CJK/table text retained | Not full fidelity: heading/body/table styling changes; requires corpus comparison |
| DOCX → PNG | Decodable nonblank 1240×1754 PNG | **Visual failure:** uppercase bitmap text and CJK boxes |
| PPTX → PDF | Parseable one-page PDF with marker | **Visual/content failure:** title/body overlap at top-left; second body paragraph absent; 4:3 becomes 16:9 |
| PPTX → PNG | Decodable nonblank 1654×930 PNG | **Visual failure:** overlapping inherited geometry, uppercase bitmap text, CJK boxes, wrong aspect ratio |
| XLSX → CSV | Marker/values written | **Formula failure:** total becomes literal `SUM(B2:B3)`, not 49 |
| XLSX → HTML | Table and marker retained; total 49 | Basic content pass only, not spreadsheet print/layout fidelity |
| XLSX → PDF | Parseable PDF; marker and total 49 | Simplified textual sheet output, not a demonstrated print-layout replacement |
| PDF → PNG | Exit 1: writer format not supported: png | Unsupported tested CLI route |
| PDF → MD | Escaped marker retained | Basic text extraction pass |
| DOC → MD | Marker/CJK retained | Table flattened to tab-separated text |
| PPT → MD | Exit 1: impress import format ppt | Unsupported |
| XLS → MD | Exit 1: calc import format xls | Unsupported |

The raster failures are also source-backed: published `lo_core-0.5.5/src/raster.rs` around lines 277 and 543 draws hard-coded 5×7 glyphs, uppercases ASCII lowercase characters, and uses a boxed fallback for unhandled characters. Installing fonts does not fix that raster implementation. PDF and direct PNG follow materially different rendering behavior.

**Decision:** do not use libreoffice-pure as FileForge's default fidelity renderer based on its artifact-success rate or upstream speed claims. The failed tiny PPTX and CJK PNG tests already prevent that conclusion. XLSX export needs an explicit formula-value policy.

<a id="officekit-build-and-scope"></a>

## 五、officekit build and scope

The default release build of officekit-cli 0.1.1 failed with rustc `signal: 9, SIGKILL` while compiling `officekit-markup-core`. Memory pressure is a plausible explanation, not a confirmed diagnostic. No successful CLI execution is claimed for that build.

Published-source inspection: CLI formats are Binary, Docx, Markdown, Pptx and Xlsx. There are no PDF/PNG/CSV/HTML output variants. Markdown output explicitly accepts Word only and rejects Excel/PowerPoint as not yet available. The binary feature is officekit's own serialized model, not legacy DOC/PPT/XLS support.

A single bounded lower-memory retry uses `--no-default-features --debug -j 1`, with debug symbols disabled and a 180-second wall-clock limit. Its terminal result is appended below.

<a id="candidates-not-executed"></a>

## 六、Candidates not executed

Storytold app/release builds and RainLib/OfficeCli-rust release binaries were not run. Repository-software execution requires a separate specific approval in this environment; source/read-only assessment is not an executed conversion POC. Published Storytold components may enable later approved library integration experiments, but were not integrated here.

Package-name caution: crates.io `wordcraft` 0.1.2 is unrelated text analytics, and `officecli` 0.1.2 points to Boos4721/officecli-rs, not RainLib/OfficeCli-rust. Neither was substituted as evidence for the requested project.

<a id="reproduction-outline"></a>

## 七、Reproduction outline

Install isolated, pinned packages:

```sh
python -m pip install --target ./poc-python --only-binary=:all: firecrawl-anydoc==0.2.4 office-oxide==0.1.16
cargo install libreoffice-pure --version 0.5.8 --locked --root ./poc-bin
```

Generate the four fixture shapes above with python-docx, python-pptx, openpyxl and PyMuPDF. Do not add cached formula results to the initial XLSX. Make legacy inputs with installed real LibreOffice's `--headless --convert-to doc|ppt|xls` on matching OOXML input, into a separate directory.

Call each binding's `to_markdown(path)` without OCR flags. For the CLI:

```sh
libreoffice-pure convert --to pdf sample.docx docx.pdf
libreoffice-pure docx-to-pngs sample.docx docx-pages
libreoffice-pure convert --to pdf sample.pptx pptx.pdf
libreoffice-pure pptx-to-pngs sample.pptx pptx-pages
libreoffice-pure convert --to csv sample.xlsx sheet.csv
libreoffice-pure convert --to html sample.xlsx sheet.html
libreoffice-pure convert --to pdf sample.xlsx sheet.pdf
libreoffice-pure convert --to png sample.pdf pdf-pages
libreoffice-pure convert --to md sample.pdf text.md
libreoffice-pure convert --to md sample.doc legacy-doc.md
libreoffice-pure convert --to md sample.ppt legacy-ppt.md
libreoffice-pure convert --to md sample.xls legacy-xls.md
```

Independently parse output PDFs, decode PNGs and inspect images, compare extracted text with fixture content, and compare spreadsheet formula cells with 49. A zero exit or valid PNG/PDF alone is insufficient.

<a id="evidence-retained"></a>

## 八、Evidence retained

The evaluation workspace retains generator scripts, command logs, raw JSON results, synthetic inputs, outputs, and real-LibreOffice baseline render. These are separate from the FileForge source tree; no downloaded corpus or large compiler cache is included in this repository. Reported fixture facts and failures above are portable and do not rely on access to that workspace.

<a id="officekit-retry-terminal-result"></a>

### 1、Officekit retry terminal result

The single lower-memory retry reached its 180-second limit and exited 124 while compiling dependencies. It did not produce an `officekit` executable. This is an environment/time-bound build result, **not** evidence of an Officekit conversion failure or an intrinsic inability to compile. No CLI route was executed; the scope findings remain source-inspection findings only. No further retry was made.

<a id="rust-adapter-follow-up-isolated-milestone-b-proof"></a>

## 九、Rust adapter follow-up: isolated Milestone B proof

A separate, locked AnyDoc 0.2.4 Rust POC now exercises DOCX/PDF byte-based extraction under Linux resource limits and network-denying seccomp. All nine runtime checks and two unit tests passed. Reproducible source and original fixture generation are included, but **the AnyDoc adapter is not integrated into FileForge's main CLI**. See [exact checks, dependency/license evidence and remaining security gates](anydoc-rust-poc.md), including pdf-inspector 1.25.2 and its separately licensed Adobe bcmaps.


<a id="main-cli-scope-update-bounded-delimited-text"></a>

## 十、Main CLI scope update: bounded delimited text

FileForge now separately exposes `extract <input> --format csv|tsv` for bounded, strict UTF-8 table extraction. This built-in parser has no new external engine dependencies and returns string cells in the report without writing files. It is not the AnyDoc adapter, does not enable Office/PDF extraction or conversion, and does not implement the proposed isolated worker. See [the exact dialect, limits and report contract](delimited-extraction.md). The candidate POC observations above remain scoped to their tested versions and synthetic fixtures.
