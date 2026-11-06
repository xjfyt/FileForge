# Optional lossy image byte targets

`image transcode` accepts an optional `--target-bytes N` for JPEG or explicitly selected native lossy WebP. Without it, existing CLI/API behavior and JSON are unchanged. Complete encoded bytes, including headers and output metadata, count toward N. There is no implied KB/MB unit.

```sh
fileforge --root ./images --json image transcode photo.png --format png --to jpeg \
  --quality 95 --sampling s444 --target-bytes 200000 --min-quality 40 \
  --output-root ./results --output small.jpg

# Requires a native-webp build. Lossy WebP preserves decoded alpha, not hidden RGB.
fileforge --root ./images --json image transcode photo.png --format png --to webp \
  --webp-mode lossy --webp-quality 95 --webp-effort 4 \
  --target-bytes 100000 --min-quality 40 --max-attempts 8 --soft-timeout-ms 5000 \
  --output-root ./results --output small.webp
```

Input/output directories must already exist and satisfy the ordinary safe input/output policies. Publication never overwrites an existing file. There is no stdout binary output, original replacement, or best-effort oversize publication.

## Search contract

- `--min-quality` is required with the byte target. JPEG quality range is 1..100; native lossy WebP 0..100. The upper bound is existing `--quality` or `--webp-quality` (WebP retains its usual default 75). Minimum cannot exceed maximum. These are encoder parameters, not a minimum visual-quality guarantee; 100 is still lossy.
- `--max-attempts` is 1..8, default 8. Distinct evenly spaced integer qualities are tested in descending order. With at least two candidates both endpoints are included; with one candidate only the upper bound is tested. If the interval has fewer qualities, each is tested at most once.
- Stop at the first fitting sample, which is the highest quality **among those tested**. File size need not be monotonic in quality. Untested qualities may produce a better or smaller result; no global optimum or perceptual optimum is promised.
- Dimensions after existing EXIF orientation, JPEG sampling, WebP effort, background, and format stay fixed. No implicit resize/alpha flattening or format fallback. Target mode rejects `--max-width`, `--max-height`, `--resize-algorithm`, and `--png-common`. Explicit RGBA→JPEG still requires `--background`; omitting it never silently removes alpha.
- A failed target returns a nonzero status, `target_size_not_reached` or `target_size_soft_timeout`, and no output file. This means no tested candidate met the target, not that the target is impossible. `conversion.target_size` reports attempted qualities/sizes, smallest tested bytes, reason and elapsed time. Existing source/codec errors remain errors and do not generate a fallback.

## Soft budget, memory and metadata

`--soft-timeout-ms` is 1..60000 (default 5000). This is **elapsed wall time, not CPU time or a hard timeout**. The timer covers source reading and repeated decoding, encoding and verification. It is checked before each attempt. An ongoing call cannot be interrupted and may exceed the allowance. A valid fitting candidate completed during that overrun is returned with `soft_budget_exceeded=true`; after an overrun no next candidate is started. There is no promise of a maximum single-call runtime, total CPU use, or process RSS. Hard isolation requires a separately supported external job supervisor.

The source is read once. Each trial re-decodes it; this deliberately reuses tested transcode semantics rather than introducing a new prepared-pixel lifecycle. At most one encoded candidate is retained. Input/resource admission and output byte caps are unchanged. Native WebP still checks its output cap after native allocation and copies native output to Rust memory; that cap is not a memory limit.

Target mode retains the **existing transcode metadata policy**, not metadata preservation: JPEG EXIF orientation is applied; EXIF/comments are removed; supported RGB ICC is converted/replaced as documented by transcode. Strict PNG metadata refusals remain; PNG common conversion cannot be enabled in this slice. Existing JSON warnings/losses still disclose color conversion and explicit alpha compositing. Native lossy WebP verifies decoded alpha exactly, though an all-opaque alpha channel may be omitted. Lossy RGB and hidden RGB can change. Do not use this as privacy sanitization or a metadata archival workflow.

## Rust API

`image_target_size::transcode_to_size(policy, path, jpeg_processing::Options, image_target_size::Options)` returns `Result<Outcome, Error>`. `Outcome.output: Option<jpeg_processing::Processed>` is `None` for a completed search without a fitting candidate; `Outcome.search` explains why. Callers must not publish a fallback on `None`. No file is written by the core API. Existing `Options`, `Metadata`, and transcode functions are unchanged.
