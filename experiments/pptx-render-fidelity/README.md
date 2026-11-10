# PPTX render fidelity regression experiment

The evaluator checks synthetic fixtures and output from a renderer selected
and run by the caller. See the Windows DeckCraft run below for a separate
engine evaluation.

## 一、What is now testable

The evaluator checks actual PDF output against explicit source expectations and a
hash-pinned comparison PDF. It checks page count, page sizes, required stored text,
and pixel differences after independently rasterizing both PDFs at 96 DPI.
Single-page PNG candidates are also compared at the same fixed pixel density;
their text/glyph completeness remains manual, without OCR. PNG transparency
(including palette/RGB/grayscale tRNS) is decoded through RGBA and composited
once onto white before comparison, matching the opaque PDF raster background. It never rescales or
registers a candidate image to hide wrong slide geometry or displaced objects.

The committed original synthetic corpus covers:

- `fixtures/inherited_layout.pptx`: inherited title/body placement, 4:3 dimensions,
  English and Chinese. Its prior LibreOffice comparison and known-bad
  libreoffice-pure output are committed with hashes/provenance.
- `fixtures/additional/mixed_cjk.pptx`: mixed simplified/traditional Chinese,
  English, punctuation and line breaks, requesting Noto Sans CJK SC.
- `fixtures/additional/image_crop.pptx`: a red/green/blue source image cropped to
  the green middle third, placed in a fixed rectangle.
- `fixtures/additional/table_layout.pptx`: a 3×3 table with Chinese, numbers and
  unique corner/end markers, for cell layout and clipping checks.
- `fixtures/additional/animation_first_frame.pptx`: an original minimal on-click
  entrance timing candidate. Intended pre-click view omits the green box.
  **Actual PowerPoint playback validity and its first-frame capture are still
  unverified.** Checking that the XML has timing nodes is not playback validation.

The additional four cases have `reference: null` and `not_captured`. Their
baselines are not synthesized, inferred from a renderer's own output, or falsely
labeled as PowerPoint reference images. The generator creates inputs only.

## 二、Reference provenance and result meaning

The manifest is **trusted evaluator configuration**, not untrusted evidence. It
controls expected values, paths, hashes, provenance labels and animation-state
assertions. Its hashes only verify consistency with that manifest; they cannot
authenticate the truth of arbitrary claimed reference provenance or first-frame
verification. Review the manifest and its source/capture evidence before use.

`manifest.json` binds source SHA-256 to the reference PDF SHA-256. `provenance.json`
records original artifact sizes/hashes and prior POC evidence. The comparison
PDF's actual producer is **LibreOfficeDev 26.8.0.0.alpha0 (X86_64)** and Creator is
Impress. The generating binary commit was not recorded for that older baseline;
fonts were ambient. This is a comparison baseline, not a stable engine release
qualification, pinned-font baseline or proof of PowerPoint fidelity.

The known-bad PDF is unchanged prior output from `libreoffice-pure 0.5.8` with
`lo_core 0.5.5` / `lo_impress 0.5.3`. The evaluator rejects it for wrong geometry,
missing Chinese/body text and visual regression. The positive control compares
the baseline to itself: this verifies the evaluator, **not a newly successful
renderer**. See [prior POC](../../docs/poc-results.md).

Results:

- `regression_pass` / exit 0: checked expectations and comparison thresholds pass.
  `fidelity_certified` is always false; listed manual checks remain required.
- `fail` / exit 1: at least one automated mismatch. No averaging away page-count,
  dimension or required-text failures.
- `incomplete` / exit 2: no suitable reference or an unverified property, including
  PNG text completeness and animation first-frame playback.
- `evaluation_error` / exit 3: unusable fixture, identity/hash or experiment input.

Pixel thresholds (mean absolute RGB fraction ≤0.02 and changed-pixel fraction
≤0.05, with a channel change >32/255) are explicit heuristic regression gates,
not perceptual accuracy certificates. Small missing glyphs or details can escape
whole-page metrics; manual CJK glyph, crop, table and alignment checks must not be
waived. Text extraction can retain Unicode despite visually missing glyphs or an
invisible text layer. A text match alone never establishes rendering fidelity.

`--source-sha256` is an operator assertion binding the candidate to the intended
fixture, not cryptographic proof that the renderer actually consumed it. The
reference source hash and output hash are verified against the local artifacts.
Adding a future reference requires recording application/build, export or capture
method, font bundle, date, source hash and output hash. Do not overwrite a
reference to make a regression green. PowerPoint references need explicit real
application provenance; do not call a LibreOffice export a PowerPoint golden.

## 三、Run without executing a renderer

Already installed test dependencies in the execution used here: Python 3.12,
python-pptx 1.0.2, PyMuPDF 1.26.6, Pillow 13.0.0. These are experiment dependencies,
not new Rust/product runtime dependencies. No installer is embedded. PyMuPDF has
AGPL/commercial licensing; using it in test tooling does not silently authorize
bundling it in FileForge. Review distribution obligations separately.

From the repository root:

```sh
python3 -m unittest discover -s experiments/pptx-render-fidelity -v
python3 experiments/pptx-render-fidelity/generate_fixtures.py
```

The generator writes a new corpus and hash manifest under ignored `generated/`.
PPTX ZIP timestamps can change hashes across generation; a newly generated source
requires a newly captured matching reference, not reuse of an old hash binding.
The committed additional corpus remains directly usable without regeneration.

Positive control using the committed baseline:

```sh
ROOT=experiments/pptx-render-fidelity
SOURCE_SHA=$(python3 -c 'import json; print(json.load(open("experiments/pptx-render-fidelity/manifest.json"))["cases"][0]["source_sha256"])')
python3 "$ROOT/evaluate.py" --manifest "$ROOT/manifest.json" \
  --case inherited_layout --candidate "$ROOT/references/inherited_layout.libreoffice.pdf" \
  --source-sha256 "$SOURCE_SHA" --trusted-original-synthetic-only
```

Replace the candidate with `references/inherited_layout.known_bad.pdf` to exercise
an actual prior bad-render rejection. For a trusted synthetic single-page PNG
rendered at **96 DPI**, add `--candidate-format png`. Multi-page PNG sets and
non-96-DPI normalization are intentionally not implemented.

For the four additional cases, use `fixtures/additional/manifest.json` and the
matching case/source hash after a rendering run. Until an independent reference
is captured, even correct structural/text checks return incomplete.

## 四、Animation first frame is a separate requirement

A slide's normal PDF print/export is not a capture of its initial slideshow
animation state. Entrance effects may leave objects visible in static export even
when absent before the first click. The experiment therefore requires an
independently verified `before_first_click_verified` reference state for an
animation first-frame claim; a `static_export` reference leaves it incomplete.
The current animation fixture also needs an actual PowerPoint open/playback check.
Do not mark it passed just because an engine ignores timing without an error.
A real future backend must expose the state policy and reject unsupported
first-frame evaluation rather than silently exporting the fully composed slide.

## 五、Safety and remaining backend blockers

Only run the PDF/image observer on these small **original trusted synthetic**
artifacts. The explicit CLI flag is an acknowledgment, not a sandbox. PyMuPDF/Pillow
parse in-process; file/page/pixel limits do not bound all internal parser work.
There are **no hard CPU, wall-clock or peak-memory limits** on the in-process
PyMuPDF observer. Never process untrusted PDFs or expose this as a service.
The evaluator runs only on synthetic artifacts. Observed caps are 16 MiB per file,
4 MiB source PPTX, 1 MiB manifest, 16 PDF pages, 16 million pixels per page and
32 million pixels total per document, and 1 MiB UTF-8 extracted text per page.
Candidate and reference images may coexist. Boundary tests lower observer limits
against the tiny trusted baseline; the aggregate test wraps its real decoded page
twice to test cumulative accounting. They exercise exact-limit/one-over failures
and do not create resource-exhaustion PDFs or prove parser containment. Exceeding
an observation budget raises an evaluation error, never a successful regression.
The experiment is not an exposed arbitrary-document validation service. Artifact
path resolution/stat/open checks are not race-safe handle confinement: no defense
against hostile concurrent path/file mutation is claimed. Keep manifests, source
fixtures and reference/candidate files in a trusted, quiescent evaluation directory.

The practical future route remains explicit opt-in **PPTX → PDF through a trusted
LibreOffice backend, then PDF → PNG through an independently accepted rasterizer**.
That does not establish animation first-frame support. Official PDF export options
can control image compression/downsampling; choose and record them, rather than
mistaking defaults for lossless quality. Native stable-version tests, fonts and
real authorized compatibility corpus remain required.

Before production: complete OS filesystem/network isolation, macro/link policy,
aggregate memory/process/disk limits, bounded logs, deadline/cancellation and
whole-process-tree cleanup; strict remains unavailable on the current environment
without accessible cgroup-v2 delegation and a verified launcher. Also require
trusted explicit executable/version, exact Impress input filter, output validation
and atomic no-overwrite publication. No silent install/fallback or claim that
headless/profile separation is a sandbox. See
[render ADR](../../docs/decisions/ADR-0003-pptx-rendering.md) and
[existing sandbox experiment](../linux-sandbox/README.md).

## 六、DeckCraft on Windows, 2026-11-10

This run used the signed x64 CLI from the official [DeckCraft v0.17.0 release](https://github.com/storytold/deckcraft/releases/tag/v0.17.0)
at `fc51f46c83067da0f0425204fb8a2e5270e114be`. The portable ZIP was verified against
the release's `SHA256SUMS.txt` and extracted to a temporary directory. The ZIP
SHA-256 was `53f1fd1bd669c9f3fc6ecb704a749b679325b5ea27f7e86e7a51bafe9ff768d3`.
The CLI reported `0.17.0`, had a valid Windows Authenticode signature and SHA-256
`ac01133a31e0e619f0b079b8b6b995757ba8ce68d7080e35011cb3c63a4b6f52`.
The run used the machine's installed fonts. User files stayed in the local
sample directory and conversion outputs stayed in the temporary directory.

```powershell
deckcraft-cli render input.pptx --all --scale 1.3333333333333333 output-folder
deckcraft-cli convert input.pptx output.pdf
```

- Five synthetic PPTX inputs each exported one 720 × 540 pt PDF page and one
  960 × 720 PNG at 96 DPI. The inherited-layout PDF passed the automated checks
  against the existing LibreOffice baseline with mean RGB difference `0.01122`
  and changed-pixel fraction `0.01695`. The PNG passed the pixel thresholds and
  stayed `incomplete` under the evaluator's manual text check. Inspection showed
  the inherited title and body, readable Chinese with different glyph styling
  from the reference, the green-only image crop and the expected 3 × 3 table.
  The static animation export displayed the green shape. First-click playback
  still lacks an independent reference.
- Four local real PPTX inputs exported 12, 10, 8 and 20 pages to both PNG and
  PDF. All 50 pages matched the presentation's `sldIdLst` counts. One deck used
  generated slide part names such as `slide1_expanded1.xml`, so counting only
  `slideN.xml` would miss pages. PNG geometry was 1280 × 720 for all four decks.
  The old binary `.ppt` sample was rejected by both DeckCraft commands.
- In a separate two-slide synthetic check, the slide list was reordered and
  one slide marked hidden. `render --all` emitted two PNGs. `convert` emitted
  a PDF with one page containing the visible slide. FileForge's LibreOffice
  backend exported both slides in presentation order with `ExportHiddenSlides`
  enabled. DeckCraft's single-slide `--slide` argument takes a zero-based index,
  while its filenames from `--all` start at `slide-01.png`. FileForge reports
  page numbers from the exported PDF.

The LibreOffice comparison is limited to the synthetic inherited-layout
reference for the automated regression gate. For the real samples, FileForge
also ran both `render --backend deckcraft` and `render --backend libreoffice`
with Poppler and a 1280 px longest edge. DeckCraft produced 50 PNGs for the
four PPTX inputs. LibreOffice produced those 50 pages and 20 more for the binary
PPT. Visual spot checks showed the same
template title masking and slide-edge clipping in both engines on the
affected pages. The engines differed in Chinese and Latin spacing, small
shadow effects and some gradients. In the two decks with a 959.976 × 540 pt
slide, Poppler emitted 1280 × 721 images for both backends, while DeckCraft's
direct PNG export rounded to 1280 × 720. These comparisons use LibreOffice
25.8.7.2. Microsoft PowerPoint fidelity remains unverified.

## 七、Primary technical references

- [Microsoft slide-size semantics](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.presentation.slidesize?view=openxml-3.0.1)
- [Microsoft PresentationML set behavior](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.presentation.setbehavior?view=openxml-2.20.0)
- [LibreOffice CLI and forced input filters](https://help.libreoffice.org/latest/en-US/text/shared/guide/start_parameters.html)
- [LibreOffice PDF compression/downsampling/export parameters](https://help.libreoffice.org/latest/en-US/text/shared/guide/pdf_params.html)
- [PyMuPDF licensing](https://pymupdf.readthedocs.io/en/latest/about.html#license-and-copyright)
