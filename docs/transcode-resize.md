# Bounded cross-format resizing (first batch)

`image transcode` accepts the optional pair `--max-width N --max-height N`.
`--resize-algorithm lanczos3|nearest` requires the pair; Lanczos3 is the default.
Source and target remain explicit (`--format png|jpeg|webp --to png|jpeg|webp`).
Existing `image resize` remains PNG-only with its existing interface and behavior.
No resize flags means the old transcode path and reports remain unchanged.

Example (existing trusted output directory):

```sh
fileforge --root photos --json image transcode camera.jpg --format jpeg \
  --to webp --max-width 1280 --max-height 1280 \
  --output-root photos --output camera-small.webp
```

JPEG output still requires explicit quality and chroma sampling. RGBA-to-JPEG
still requires an explicit RGB background, including fully opaque RGBA inputs.
WebP native mode/quality/effort remain explicit and feature-gated. Resize never
adds an implicit JPEG/WebP quality setting and never changes the output publisher:
filename extension must match the target, and an existing destination is refused.

## Pipeline and truthfulness

1. Admit and decode the source under the existing format-specific rules.
2. For supported JPEG ICC profiles, convert bounded RGB matrix/TRC to sRGB.
3. Apply JPEG EXIF orientation once, then fit the displayed axes inside the box.
4. Resample, without crop, padding or enlargement. Integer floor/minimum one
   pixel can approximate rather than exactly preserve a small image's ratio.
5. Composite RGBA onto the explicit JPEG background in stored sample space, if
   required, then encode and validate the output with the existing backend.

Lanczos3 filters in linear-light, premultiplied assumed-sRGB alpha. It can change
samples and alpha; hidden RGB is zeroed when output alpha rounds to zero. Nearest
uses pixel-center selection, can alias, and discards unselected source pixels.
A no-op fit retains source pixels at the resampling stage, but subsequent JPEG or
lossy WebP encoding can still change them. Neither algorithm makes a changed-size
image lossless. JSON `lossy` and `output_encoding` describe the encoder, not the
whole transform. `resize.applied`, its policy text, and a separate
`resize_resampled_pixels` loss expose resampling. The report retains source-lossy,
ICC conversion, alpha-compositing and encoder loss information.

## First-batch limits

- Input budgets are unchanged: PNG at most 4,194,304 pixels; supported JPEG and
  WebP at most 12,582,912 pixels, at most 4096 per side, and at most 8 MiB encoded.
  JPEG scan/coefficient budgets and policy-level byte limits still apply.
- Resize output at most 4,194,304 pixels and 4096 per side, even when a larger
  no-op box was requested. This conservative batch does **not** promise 12MP
  resize output. Existing non-resizing transcode limits are unchanged.
- Output remains at most 8 MiB, with target-specific codec/work limits. A fit
  cannot rescue a source which violates admission. WebP encode admission applies
  to the resized target, not to dimensions that will be discarded.
- No `--allow-upscale` in transcode. Zero/incomplete bounds, algorithm without
  bounds, unsupported modes and mismatched codec options fail explicitly.
- Existing metadata refusals remain: animated/tagged WebP, PNG ancillary chunks on image transcode PNG→PNG/JPEG/WebP routes,
  complex ICC, unsupported JPEG color metadata, and physical density/aspect that
  the selected target subset cannot preserve are not silently discarded.
  Supported JPEG EXIF/comments are stripped with the existing explicit warning;
  converted PNG/WebP output is untagged sRGB, JPEG embeds destination sRGB ICC.
- Full source decoding is required. Changed-size Lanczos3 additionally allocates floating-point filter buffers; nearest and no-op fits do not need those buffers.
  Admission is not a hard process-memory or execution-time limit. Native WebP
  output bytes are checked after native allocation. Sizes can increase.
- No MCP tool is added; the existing read-only MCP protocol remains unchanged.

## Reproduction

Run the dedicated CLI `transcode_resize` integration test, existing PNG/JPEG/WebP
integration tests and filtered image core tests. `scripts/bench-transcode-resize.py`
uses ordinary deterministic Pillow-generated JPEG/WebP samples and the Linux/macOS
child-RSS helper. It records three repetitions per algorithm/target, wall-clock
duration, exact input/output bytes and child peak RSS in KiB. Each run checks the
artifact against the platform's publication receipt.
These synthetic cases are not a quality score or a bound on camera workloads.

## Historical pre-optimization release measurements

The table below predates the lazy linear-light source view. It does not describe current memory requirements. A later, separately scoped core-harness comparison measured about 119 MiB for its 12MP JPEG case, excluding successful CLI publication; see [measurement method and limitations](../experiments/resize-memory.md). The current path avoids the full-source RGBA32F allocation while retaining intermediate/output float buffers. Neither result is a hard memory limit or a fresh benchmark of the current commit.

Linux x86_64, release build with native-webp+mcp; binary 10441016 bytes.
Three runs per case; median wall milliseconds, maximum measured child RSS MiB.
WebP targets below use the default pure-Rust lossless encoder.

| Source | Algorithm | Target | Median ms | Peak MiB | Input bytes | Output bytes |
|---|---|---|---:|---:|---:|---:|
| jpeg-12mp | lanczos3 | png | 782.1 | 275.6 | 616838 | 1240597 |
| jpeg-12mp | lanczos3 | jpeg | 1127.8 | 275.7 | 616838 | 116986 |
| jpeg-12mp | lanczos3 | webp | 836.0 | 275.6 | 616838 | 1114120 |
| jpeg-12mp | nearest | png | 95.9 | 44.4 | 616838 | 1283066 |
| jpeg-12mp | nearest | jpeg | 88.6 | 44.3 | 616838 | 118615 |
| jpeg-12mp | nearest | webp | 102.1 | 44.3 | 616838 | 1063502 |
| webp-alpha-2mp | lanczos3 | png | 158.0 | 71.0 | 3862 | 322352 |
| webp-alpha-2mp | lanczos3 | jpeg | 172.3 | 70.9 | 3862 | 42380 |
| webp-alpha-2mp | lanczos3 | webp | 157.9 | 71.0 | 3862 | 157482 |
| webp-alpha-2mp | nearest | png | 28.6 | 15.3 | 3862 | 234764 |
| webp-alpha-2mp | nearest | jpeg | 34.1 | 15.3 | 3862 | 43446 |
| webp-alpha-2mp | nearest | webp | 27.6 | 15.3 | 3862 | 12512 |

12MP JPEG is 4096×3072 resized to 1280×960; alpha WebP is 1920×1080
resized to 1280×720. Synthetic data may compress unusually well and must not
be generalized to photos. Lanczos3 measured about 276 MiB here, above the JPEG
source-admission working estimate: that estimate is not a full resize pipeline
limit. No visual-fidelity or photographic-corpus claim is made. Full repetitions
are in `experiments/transcode-resize.json`.

The initial implementation retained source bytes throughout floating-point
filtering. Releasing those bytes after linear premultiplied conversion and
releasing the full float source immediately after filtering reduced observed
12MP Lanczos3 peak RSS from about 312 to 276 MiB, without changing filtering,
alpha or color math. At that historical stage, the 12MP float RGBA source alone needed 192 MiB;
`image` allocates its intermediate filter buffers too. The subsequent lazy source view removes that full-source float allocation. Further separable/tiled
changes would need dedicated pixel-equivalence and edge/alpha/color tests.
This batch does not substitute a lower-quality filter to hide the resource cost.
