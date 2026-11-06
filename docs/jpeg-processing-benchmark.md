# JPEG candidate: measured ordinary-image baseline

Measured locally on Linux x86_64 using rustc 1.99.1 (58cf8f9c3, LLVM 23.1.1), `--profile release-small --features image-processing --locked --offline`. Both binaries were newly built with the same toolchain/profile and empty RUSTFLAGS/CARGO_ENCODED_RUSTFLAGS. Shared dependency build cache does not replace building each source tree. No LTO/target-cpu override. Timing is one machine/run and not a performance promise.

## Executable size

- Current PNG-only 03fce88 source copied into an independent baseline: **3,534,240 bytes**.
- JPEG candidate rebased on that source, preserving PNG optimize: **3,956,200 bytes**.
- Increment: **421,960 bytes (11.94%)**, including JPEG CLI/core and three new optional codec crates.
- Both capabilities were checked: PNG optimize present in both; JPEG available only in the candidate.
- SHA-256 baseline: `bd2636ce10a4a6110908561f4ceabd9a8b2dbb411fd020a543ee0972803661b1`.
- SHA-256 candidate: `1d4c4f648c8e8618bb060b645a96a72280c0c603678ce3e6d27445cc045b9690`.

## Synthetic RGB results

768×512 deterministic gradient, chart and textured RGB; Pillow-generated metadata-free PNG inputs. PSNR is RGB sample-space against the PNG source using Pillow as an independent JPEG decoder. Three-run median wall time includes CLI startup, encoding, output re-decode and no-replace publication. This is not a camera corpus, perceptual evaluation, or mozjpeg comparison.

| Image | PNG bytes | Quality | Sampling | JPEG bytes | PSNR dB | Median ms |
|---|---:|---:|---|---:|---:|---:|
| gradient | 6371 | 60 | s444 | 17013 | 44.89 | 16.55 |
| gradient | 6371 | 60 | s420 | 13183 | 44.364 | 13.37 |
| gradient | 6371 | 85 | s444 | 25029 | 49.777 | 16.77 |
| gradient | 6371 | 85 | s420 | 16981 | 49.174 | 15.7 |
| gradient | 6371 | 95 | s444 | 45178 | 51.362 | 17.81 |
| gradient | 6371 | 95 | s420 | 32015 | 50.763 | 12.39 |
| chart | 4238 | 60 | s444 | 20102 | 42.147 | 14.83 |
| chart | 4238 | 60 | s420 | 14357 | 34.837 | 10.5 |
| chart | 4238 | 85 | s444 | 24505 | 49.893 | 17.76 |
| chart | 4238 | 85 | s420 | 17646 | 35.598 | 12.69 |
| chart | 4238 | 95 | s444 | 29388 | 55.981 | 15.49 |
| chart | 4238 | 95 | s420 | 21782 | 35.835 | 10.69 |
| texture | 777629 | 60 | s444 | 60829 | 29.177 | 22.79 |
| texture | 777629 | 60 | s420 | 53580 | 29.143 | 16.92 |
| texture | 777629 | 85 | s444 | 134729 | 33.1 | 23.39 |
| texture | 777629 | 85 | s420 | 123149 | 33.054 | 20.84 |
| texture | 777629 | 95 | s444 | 228828 | 41.763 | 27.47 |
| texture | 777629 | 95 | s420 | 208891 | 41.496 | 23.24 |

Do not automatically convert diagrams to JPEG to reduce size: the 4,238-byte chart PNG grew to 24,505 bytes at q85/4:4:4 or 17,646 bytes at q85/4:2:0, while chroma subsampling reduced the chart PSNR from 49.893 to 35.598 dB. The textured PNG decreased from 777,629 to 123,149 bytes at q85/4:2:0 (84.16% fewer bytes, lossy). These are content-specific results.

At the time of these historical baseline measurements, the script read three ordinary Pillow baseline JPEGs and refused EXIF orientation=6 and ICC-tagged inputs. This is no longer the current EXIF contract: the camera first batch accepts supported EXIF orientations 1–8 and applies them on transcode, while ICC inputs still return `unsupported_jpeg_processing`/exit 3. The script now checks those updated expectations. These historical size/quality measurements were not rerun for the EXIF change; see [current EXIF contract and camera checks](jpeg-processing.md#camera-compatibility-first-batch).

## Historical checks run after rebasing (before EXIF support)

- 5 JPEG core tests and 10 PNG core tests passed.
- 7 image CLI/discovery tests passed with the feature, including existing PNG optimize contracts and no-replace output.
- 2 discovery tests passed without the feature.
- `cargo clippy --workspace --all-targets --features image-processing --locked --offline -- -D warnings` passed.
- `cargo fmt --all --check` and Python benchmark script compile passed.
- Both release-small binaries built successfully. No full workspace test run (unrelated abnormal ZIP/PDF tests deliberately not executed), cross-platform runtime, fuzzing, release-package/license audit or real-camera compatibility certification is claimed.

Reproduce measurements with `python3 scripts/benchmark_jpeg_candidate.py /path/to/candidate/fileforge`. Pillow is development-only; FileForge runtime has no Python dependency.
