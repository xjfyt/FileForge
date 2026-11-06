# Optional baseline JFIF JPEG candidate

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

- JPEG: 8-bit baseline Huffman, single frame/single scan, grayscale or YCbCr JFIF, no restarts; maximum 4096 per side, 4,194,304 pixels, 8 MiB input and encoded output. The Policy `--max-bytes` also applies. Strict decoder mode follows existing bounded marker/table admission. Neither means arbitrary JPEG safety, hard process-memory limit, timeout or OS isolation.
- Exactly one plain JFIF APP0 with no thumbnail; component identifiers 0/1 for grayscale, 0/1/2 or 1/2/3 for YCbCr. Source samples decode to RGB8. JFIF establishes grayscale/YCbCr interpretation, **not an ICC-managed display color space**. No claim of sRGB colorimetric equivalence.
- **EXIF, including orientation, is rejected even when orientation is 1. ICC profiles, Adobe APP14, XMP, comments, thumbnails, duplicate/unknown APP metadata are rejected.** No metadata stripping opt-in. Ordinary phone/camera JPEGs commonly contain these fields, so many will be refused. Orientation is neither ignored nor guessed, and no profile is silently discarded. Progressive, multi-scan, CMYK/YCCK and untagged JPEGs also fail. An external unprofiled derivative must be prepared intentionally by the user if needed; this command does not do that automatically.
- JFIF version/density/aspect bytes are retained exactly on JPEG→JPEG. JPEG→PNG refuses physical density or non-square aspect because the current PNG subset cannot retain these. Unitless square-pixel JFIF may become PNG without physical-density metadata. Geometry is unchanged.
- PNG admission remains metadata-free, non-interlaced RGB/RGBA 8-bit (IHDR/IDAT/IEND only). This rejects PNG ICC, EXIF, sRGB, gamma and other ancillary metadata; it does not silently remove it.
- RGBA→JPEG requires `--background RRGGBB`, including when every alpha is 255. Integer compositing is `round((sample*alpha + background*(255-alpha))/255)` **in stored sample space**, not linear-light blending. Alpha and RGB hidden behind it are intentionally discarded and reported. RGB/JPEG sources reject an unused background argument. PNG output rejects all JPEG-only arguments.
- JPEG output is always lossy, including quality 100 and JPEG→JPEG at the same nominal quality. 4:2:0 reduces chroma resolution; 4:4:4 retains it but remains lossy. Quality is a backend control, not a perceptual score or source-quality estimate. Output can be larger; `bytes_saved` can be negative. This is not an optimizer promising no larger output.
- Every output is decoded before publication. JPEG verification establishes decodability/dimensions only, **not source-pixel equality or perceptual quality**. PNG output is compared byte-for-byte with the decoded source sample buffer. JPEG→PNG does not restore losses already in the JPEG. Nothing is a privacy scrubber; pixels can contain private information.

## Implementation and size tradeoff

Pinned optional pure-Rust `jpeg-encoder 0.7.1`, `zune-jpeg 0.5.15` and `zune-core 0.5.1`; JPEG decoder SIMD features disabled for this first portable candidate. PNG processing still uses the existing image/oxipng routes. New JPEG dependencies add no native build dependency. JPEG encoding uses baseline interleaving and standard Huffman tables: enabling this encoder's optimized Huffman mode emits separate component scans, outside the current single-scan admission contract, so it is deliberately disabled.

This does not embed rimage or mozjpeg, and makes no equivalent-quality/size claim. A mozjpeg optional backend and broader metadata-aware implementation should be measured against this baseline later; licensing is not the reason for this scope. No new release-package or license audit is claimed here.

## Verification

Focused ordinary image unit/CLI tests cover quality settings, subsampling, RGB/gray/RGBA, explicit transparent background, density retention, metadata rejection, JPEG→PNG sample comparison, limit enforcement, structured losses, no-replace publication and preservation of existing PNG operations. The reproducible development-only `scripts/benchmark_jpeg_candidate.py` requires Pillow and an already built binary. It generates ordinary 768×512 gradient/chart/textured RGB inputs and reports output bytes, PSNR using an independent Pillow decoder, and three-run median wall time including CLI startup, decode verification and publication. It also reads ordinary Pillow-created JPEGs and rejects valid EXIF orientation=6 and ICC-tagged JPEGs. These synthetic tests are not a real-camera corpus, visual review, cross-platform validation or adversarial parser audit.

Measured results and exact build conditions: [JPEG candidate benchmark](jpeg-processing-benchmark.md).
