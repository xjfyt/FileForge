# Optional native WebP encoder candidate

Build: `cargo build -p fileforge-cli --profile release-small --features native-webp`.
The feature implies `image-processing`. Default / image-processing-only builds remain pure Rust for WebP and do not acquire libwebp. No existing default encoding changes.

Example: `fileforge --root ./images --json image transcode input.png --format png --to webp --webp-mode lossy --webp-quality 80 --webp-effort 4 --output-root ./images --output candidate.webp`.
Use `--webp-mode lossless` for exact decoded RGB(A) samples. Omit all WebP options for the original image-webp encoder. Explicit native requests fail rather than fall back when the feature is absent.

## Semantics

- `--webp-quality 0..100` defaults to 75. Lossy mode uses a visual-quality target, including chroma conversion; even 100 remains lossy. Lossless mode uses it as compression-search effort, never permission to change samples.
- `--webp-effort 0..6` defaults to 4 and maps to libwebp method. Higher values cost computation and may improve compression; neither runtime nor a smaller output is guaranteed.
- Native lossless sets exact=1 and near_lossless=100. Every output is re-decoded through the existing bounded pure-Rust admission/decode path and compared pixel by pixel including transparent RGB. All-opaque alpha may be omitted by native libwebp, so comparison treats RGB as alpha=255.
- Native lossy sets alpha_quality=100 and verifies alpha equality and dimensions. RGB, including hidden RGB, is not exact. There is no background compositing. No color-management or perceptual-quality guarantee. Lossy and lossless results are not interchangeable.
- Existing JPEG `--quality`, `--sampling`, and `--background` remain JPEG-only. WebP flags require WebP output; missing feature, out-of-range values and incompatible options fail before encoding/publication.
- Static metadata-free input admission is unchanged: animation, ICC, EXIF, XMP, unknown chunks and unsupported container semantics remain rejected, not stripped. This is not sanitization.
- Publication still uses the existing same-directory temporary output / atomic no-replace path. Receipts retain SHA-256, signed bytes_saved, source_lossy/output lossy, actual backend and all native parameters. Larger output is permitted and reported, not called optimization.
- Existing byte/dimension/pixel budgets remain. The native encoder allocates its own output before the size check. There is no hard memory/CPU/time limit; this feature does not provide an isolation boundary.

## Dependency and portability costs

This uses webp 0.3.1 (MIT/Apache-2.0), the same wrapper family as rimage 0.14.0, pinned in Cargo.toml. Cargo.lock resolves libwebp-sys 0.9.6 (vendored libwebp C code), cc, glob and jobserver. The vendored configure.ac identifies 1.3.1 while HuffmanTables changes are present; do not infer full security-patch status solely from that version string. No dependency security audit is claimed. Application decoding continues to use image-webp, not the native decoder.

The sys crate compiles vendored C and sharpyuv using cc, with target-specific SIMD configuration; no system libwebp installation was required here. `image-processing` already compiles libdeflate C through oxipng → libdeflater → libdeflate-sys; native-webp adds this separate libwebp/sharpyuv C build rather than introducing the first C requirement. Both need a target-compatible C compiler/archiver and linker/SDK. Windows needs a compatible MSVC or GNU setup, macOS needs its SDK/toolchain, and cross-compilation needs target C tools in addition to Rust targets. See [native image build troubleshooting](png-optimization.md#图片构建的原生依赖与排查); oxipng has no current pure-Rust feature replacement. Only Linux x86_64 was built/tested here. A native crash/OOM cannot be converted into a normal Rust error by this API. Wrapper code has native allocations and internal unwraps; this is a candidate, not a hardened native sandbox.

Reference: https://raw.githubusercontent.com/vlad-salone/rimage/main/Cargo.toml (parent investigation identified rimage 0.14.0 and webp 0.3). Reusing the backend does not imply matching rimage defaults or output bytes.

## Prior candidate measurements (Linux x86_64 only)

The measurements below were captured before rebasing onto e9b3d9b (progressive/12MP JPEG). They are historical evidence, not the rebased executable sizes or new performance measurements. The rebase preserves JPEG admission/resource rules, 12MP JPEG-to-PNG support, and, at that revision, the independent 4MP WebP output limit. The subsequent [large WebP increment](large-webp.md) expands this with separate admission and explicit effort restrictions.

Same stripped `release-small` binary, same PNG inputs, native quality 75/lossless or 80/lossy and method 4. Three CLI processes per row, wall-time median includes decode/encode/redecode/atomic file publication. Generated deterministic ordinary images, not a representative photo corpus:

| Sample | Pure Rust lossless bytes / ms | Native lossless bytes / ms | Native lossy bytes / ms |
|---|---:|---:|---:|
| 256² RGBA gradient | 84,390 / 6.659 | 1,130 / 48.608 | 44,218 / 17.269 |
| 512² RGB flat grid | 348 / 8.019 | 118 / 14.428 | 2,440 / 22.669 |
| 256² RGB deterministic texture | 196,702 / 6.586 | 196,688 / 43.971 | 45,566 / 28.590 |

Native lossless can compress much better, but costs time. Native lossy can be larger than lossless (first two rows). No universal size/quality or throughput claims follow from this small test.

Pillow 13.0.0 / its bundled libwebp 1.6.0 decoded all outputs; all lossless pixels, including hidden RGB, matched, and all modes preserved alpha. FileForge accepted Pillow-generated ordinary lossy and lossless WebP for all three samples. Lossy RGB differed, as expected.

Same code, same release-small profile: image-processing-only executable 4,398,000 bytes; native-webp executable 4,890,856 bytes (+492,856, about 11.2%). These are stripped executable sizes, not distribution ZIP sizes; no release package or license-review gate was run. Release packaging must update notice inventory/review for new dependencies rather than reuse an old approval. Existing shared filesystem rejected atomic publication as unsupported; benchmark files were placed in the ordinary `/tmp` test directory supported by the existing publisher, with no fallback modification.
