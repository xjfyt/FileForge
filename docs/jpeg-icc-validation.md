# Bounded JPEG ICC validation

Implemented against the supplied main c2b9a92 snapshot in an independent copy. No push, Codex subtask creation, exceptional ZIP/PDF run, release package or license audit was performed. Dependencies were available locally and built offline under normal workspace permissions.

## Scope and color contract

- moxcms 0.7.11, already locked, now directly optional under image-processing. RGB/XYZ matrix/TRC input/display ICC v2/v4 only; 256 KiB, 16 APP2 chunks, 32 tags, 4096 curve entries. Unsupported color paths reject explicitly.
- Convert before orientation/encoding to sRGB with relative colorimetric intent, no BPC, floating-point preference, gamut clipping and 8-bit rounding. One row of scratch (≤12 KiB), not a full-image conversion buffer.
- ICC-converted JPEG embeds canonical sRGB ICC and re-enters successfully. PNG/WebP remain untagged to preserve strict metadata-free re-entry; consumers must assume sRGB. Original profiles/EXIF are not preserved. No complete-fidelity or sanitization claim.
- EXIF Uncalibrated is accepted only alongside supported ICC. Orientation 1–8, privacy removal, baseline/progressive limits, 12MP JPEG→JPEG/PNG/WebP, 4MP PNG input/operations, native WebP options, no-replace publication retained.

## Checks

- Real Rust release compilation, image-processing feature.
- 18 focused JPEG core tests; 13 PNG core tests; 2 pure-Rust WebP core tests passed.
- 13 focused CLI/discovery tests across JPEG/PNG/WebP passed.
- Core + CLI all-target image-processing Clippy with warnings denied passed; workspace/all-target Clippy with native-webp + MCP also passed.
- Ordinary camera script: 22 cases; progressive script: 50 cases passed. Existing sRGB refusal expectations updated to acceptance.
- Independent Pillow/lcms2 2.19 comparison: 216 ordinary color patches per sRGB, generated Display P3, and system Adobe RGB profile. Max absolute channel error was 1/255 for all three profiles, both isolating CMS from decode and with independent Pillow end-to-end decode. Mean CMS errors were 0.00309 / 0.02932 / 0.01080 respectively. Tagged JPEG re-entry and existing-output refusal verified.

## Measurements

Linux release/image-processing only, a single run per route in a shared execution environment (other builds may affect timings). 4000×3000 synthetic P3 source with EXIF orientation 6 and Uncalibrated declaration. Output dimensions are 3000×4000. These are observations, not resource maxima or representative real-camera performance.

- jpeg: 557.2 ms, peak RSS 75116 KiB, output 1048277 bytes.
- png: 525.8 ms, peak RSS 75972 KiB, output 357661 bytes.
- webp: 425.6 ms, peak RSS 122376 KiB, output 155038 bytes.

Release binary: 6,242,480 bytes versus 5,470,328 baseline (+772,152, 14.1%). Both image-processing only, same toolchain/profile; not stripped release-small builds.

Raw records: experiments/jpeg-icc-release.json, jpeg-icc-camera.json, jpeg-icc-progressive.json. The first contains the final binary hash; earlier ordinary camera/progressive runs preceded a reporting-string/discovery-only adjustment.

## Limits

No real-phone corpus, cross-platform validation, visual/perceptual guarantee, general ICC/LUT/CMYK support, hard memory/timeout enforcement or adversarial parser audit. Tag allowlisting intentionally rejects profiles with extra unsupported tags. Ordinary wide-gamut colors outside sRGB can change visibly due to gamut clipping. Metadata-free PNG/WebP outputs are unsuitable for consumers that do not assume sRGB; choose tagged JPEG or a full color-managed editor for those workflows. Existing lossy field means encoding loss only; the separate ICC loss diagnostic discloses conversion loss even for PNG/lossless WebP.

## Independent-review corrections

Added source-model validation before decode: a supported RGB ICC must accompany three encoded YCbCr components, never a one-component grayscale JPEG expanded to RGB. Untagged grayscale remains accepted. A legal grayscale ICC remains outside this RGB-only increment. Added a core regression and eight ordinary CLI cases covering untagged gray, legal Gray ICC, and baseline/progressive gray carrying an incompatible RGB ICC for JPEG/PNG/WebP. Refused cases publish nothing.

The independent Pillow end-to-end max error is now asserted ≤2/255, matching the CMS-isolated gate. Final review rerun passed all 27 script cases and 19 JPEG core tests; all three RGB profiles still measured max error 1/255 on both comparisons. Workspace/all-target Clippy with native-webp + MCP and warnings denied passed. Raw final rerun and binary hash: experiments/jpeg-icc-review.json.

ICC structural/header/tag checks and bounded moxcms parsing do not establish complete semantic validity or certify safety; matrices, curves and adaptation declarations are not proven physically meaningful or mutually consistent. No adversarial audit is claimed.
