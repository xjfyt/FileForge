# Optional baseline JPEG / EXIF candidate

Build with `cargo build -p fileforge-cli --features image-processing --locked`.
Default builds do not link these codecs. This is a narrow static JPEG subset, **not general camera JPEG support**.

```sh
fileforge --root ./inputs --json image info photo.jpg --format jpeg
fileforge --root ./inputs --json image transcode photo.jpg --format jpeg --to jpeg --quality 85 --sampling s420 --output-root ./outputs --output smaller.jpg
fileforge --root ./inputs --json image transcode graphic.png --format png --to jpeg --quality 95 --sampling s444 --background ffffff --output-root ./outputs --output graphic.jpg
fileforge --root ./inputs --json image transcode photo.jpg --format jpeg --to png --output-root ./outputs --output decoded.png
```

Input/output formats are explicit, never inferred from extensions. JPEG targets require both `--quality 1..100` and `--sampling s444|s420`. Output extension must be `.jpg`/`.jpeg` or `.png` matching the target. Binary output uses the existing atomic no-replace publisher, never stdout. `info` has no output file. JPEG recompression is `transcode --to jpeg`; existing `reencode`, `optimize`, `rotate` and `crop` remain PNG-only and reject `--format jpeg`.

## Admission, interpretation and loss

- JPEG: 8-bit baseline Huffman, single frame/single scan, grayscale or YCbCr, JFIF or explicit EXIF sRGB, no restarts; maximum 4096 per side, 4,194,304 pixels, 8 MiB input and encoded output. The Policy `--max-bytes` also applies. Strict decoder mode follows existing bounded marker/table admission. Neither means arbitrary JPEG safety, hard process-memory limit, timeout or OS isolation.
- At most one plain JFIF APP0 with no thumbnail; component identifiers 0/1 for grayscale, 0/1/2 or 1/2/3 for YCbCr. Source samples decode to RGB8. JFIF establishes grayscale/YCbCr interpretation, **not an ICC-managed display color space**. No claim of sRGB colorimetric equivalence.
- EXIF TIFF IFD0 orientation 1–8 is applied once before encoding, including mirror/transpose cases. The EXIF sub-IFD ColorSpace, when present, must be sRGB (1); other declarations are refused. Without JFIF, explicit EXIF sRGB is required. Both TIFF byte orders are supported. `info` reports encoded-source width/height and JFIF density together in source coordinates. Existing `exif_orientation` remains a descriptive string; new `exif_orientation_value` reports numeric 1–8 (1 also means absent). Transcode dimensions and density describe oriented output.
- **Default metadata policy:** JPEG transcode removes the entire EXIF segment (including GPS, device/author fields, thumbnails and EXIF resolution) and comments after applying orientation. These fields are not preserved, including non-private EXIF fields. This is disclosed loss, not a claim that pixels or output are sanitized. `info` is read-only and does not strip source metadata. ICC profiles (even sRGB), Adobe APP14, XMP, duplicate EXIF and unknown APP metadata remain explicit errors. No ICC color-management implementation is claimed, and profiles are never discarded to obtain acceptance.
- Progressive, multi-scan, CMYK/YCCK, restart-coded and untagged non-JFIF JPEGs remain unsupported. 12MP inputs remain over the 4,194,304-pixel limit. This first batch improves the bounded baseline subset, not general phone JPEG compatibility.
- JFIF version/density/aspect are retained on JPEG→JPEG; X/Y density swap for orientations 5–8. JPEG→PNG refuses physical density or non-square aspect because the current PNG subset cannot retain these. Unitless square-pixel JFIF may become PNG without physical-density metadata. Non-JFIF EXIF-sRGB input produces unitless 1:1 JFIF output.
- PNG admission remains metadata-free, non-interlaced RGB/RGBA 8-bit (IHDR/IDAT/IEND only). This rejects PNG ICC, EXIF, sRGB, gamma and other ancillary metadata; it does not silently remove it.
- RGBA→JPEG requires `--background RRGGBB`, including when every alpha is 255. Integer compositing is `round((sample*alpha + background*(255-alpha))/255)` **in stored sample space**, not linear-light blending. Alpha and RGB hidden behind it are intentionally discarded and reported. RGB/JPEG sources reject an unused background argument. PNG output rejects all JPEG-only arguments.
- JPEG output is always lossy, including quality 100 and JPEG→JPEG at the same nominal quality. 4:2:0 reduces chroma resolution; 4:4:4 retains it but remains lossy. Quality is a backend control, not a perceptual score or source-quality estimate. Output can be larger; `bytes_saved` can be negative. This is not an optimizer promising no larger output.
- Every output is decoded before publication. JPEG verification establishes decodability/dimensions only, **not source-pixel equality or perceptual quality**. PNG output is compared byte-for-byte with the decoded source sample buffer. JPEG→PNG does not restore losses already in the JPEG. Nothing is a privacy scrubber; pixels can contain private information.

## Implementation and size tradeoff

Pinned optional pure-Rust `jpeg-encoder 0.7.1`, `zune-jpeg 0.5.15` and `zune-core 0.5.1`; JPEG decoder SIMD features disabled for this first portable candidate. PNG processing still uses the existing image/oxipng routes. New JPEG dependencies add no native build dependency. JPEG encoding uses baseline interleaving and standard Huffman tables: enabling this encoder's optimized Huffman mode emits separate component scans, outside the current single-scan admission contract, so it is deliberately disabled.

This does not embed rimage or mozjpeg, and makes no equivalent-quality/size claim. A mozjpeg optional backend and broader metadata-aware implementation should be measured against this baseline later; licensing is not the reason for this scope. No new release-package or license audit is claimed here.

## Verification

Focused ordinary image unit/CLI tests cover quality settings, subsampling, RGB/gray/RGBA, explicit transparent background, density retention, metadata rejection, JPEG→PNG sample comparison, limit enforcement, structured losses, no-replace publication and preservation of existing PNG operations. The reproducible development-only `scripts/benchmark_jpeg_candidate.py` requires Pillow and an already built binary. It generates ordinary 768×512 gradient/chart/textured RGB inputs and reports output bytes, PSNR using an independent Pillow decoder, and three-run median wall time including CLI startup, decode verification and publication. It also reads ordinary Pillow-created JPEGs, accepts valid EXIF orientation=6, and rejects ICC-tagged JPEGs. These synthetic tests are not a real-camera corpus, visual review, cross-platform validation or adversarial parser audit.

Measured results and exact build conditions: [JPEG candidate benchmark](jpeg-processing-benchmark.md).

## Camera compatibility first batch

`scripts/check_camera_jpeg.py target/debug/fileforge` generates ordinary Pillow EXIF/JFIF and non-JFIF+sRGB samples, independently checks all eight oriented PNG outputs against Pillow transforms of the untagged decoded baseline, confirms EXIF author data is absent from JPEG output, and measures per-process Linux peak RSS using a fresh lightweight launcher. Focused Rust tests additionally compare every pixel against explicit coordinate mappings for both TIFF byte orders. This is a synthetic fixture check, not a real-phone corpus or an adversarial EXIF audit. No exceptional ZIP/PDF or denied package audit is run.

Progressive requires a bounded multi-scan marker/table admission path (the current validator deliberately permits only one baseline scan), scan/coefficient budgets and independent ordinary decoder comparisons. 12MP requires measuring decoder, orientation and simultaneous output-verification buffers, then an explicit resource model; merely raising `MAX_PIXELS` is not this change. ICC requires real profile validation and color transformation, not profile deletion. These remain separate work.

### Measured local result (2026-11-06 UTC)

Rust debug build, Linux, Pillow 13.0.0; one run per case. Raw measurements: `experiments/camera-jpeg-first-batch.json`. The 2048×2048 orientation-6 baseline image (135,301 input bytes), re-encoded quality 85 / 4:2:0 and decoded for verification, used **34,304 KiB peak RSS** and **2,850.3 ms** wall time including the measurement launcher. This is a single smooth synthetic image, not an upper memory bound or representative phone timing. The valid 4000×3000 source (329,811 bytes) returned existing budget exit 4 before pixel decode (8,672 KiB lifecycle RSS, 40.1 ms); it was **not successfully processed**. The lightweight launcher gives a roughly 10 MiB measurement floor for small cases.

Final checks: nine focused core JPEG tests, one existing JPEG CLI integration test, Clippy (`fileforge-core` and `fileforge-cli`, image-processing feature, warnings denied), and the 22 ordinary Pillow CLI cases all passed. Other format suites, native platforms, release-package audit and adversarial parser corpus were not run as part of this batch.

### Rebase verification against resize baseline

Rebased onto the supplied `d8c257d` workspace snapshot without changing PNG resize/optimize, MCP sources, dependency manifests or lockfile. `cargo fmt --all --check`, nine JPEG core tests, thirteen PNG core tests (including all three resize tests and optimize), eight JPEG/PNG CLI/discovery tests, and workspace/all-target Clippy with both `image-processing,mcp` features passed. The combined image-processing + MCP build and all 22 ordinary camera CLI cases also passed; capabilities still advertise resize, oxipng and enabled read-only MCP. This is focused verification, not the full workspace runtime suite or a release audit.
