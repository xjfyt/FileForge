# Low-memory Lanczos candidate

## Recommendation
Adopt the lazy linear-light source view candidate after normal platform CI. There is substantial measured RSS reduction with byte-identical PNG outputs in this sample. No budget, image admission, filter, color handling, or alpha policy changes. No new dependency. Do not claim a universal speed-up: the small upsample case is effectively unchanged.

Source: independent copy of supplied FileForge-current. The parent now identifies current main as 24262d5; the earlier f549262 attribution is superseded and must not be used as the current baseline. The source snapshot has no .git, so this worker cannot independently resolve its commit. The baseline image_processing.rs is byte-identical to the supplied current source (SHA256 1d3fecefb8ca86635748a57dd938eaf84d5f4e16b0e77ee82a213c33d840744c).
Candidate: /workspace/shared/FileForge-resize-memory
Implementation patch: resize-memory.patch (relative paths; one production module with cfg(test) reference/tests).
Original directory untouched. No push, no independent Codex task, no ZIP/PDF or publication-package audit.

## Method
The original materializes 16 bytes per source pixel as linear premultiplied RGBA32F, releases source bytes, then calls image 0.25.8's vertical + horizontal Lanczos3 resampling. Candidate implements GenericImageView over original RGB8/RGBA8 and generates the identical f32 source values on demand. A 256-entry LUT stores results of the unchanged linear(u8) function, not an approximate transfer. Multiplication by alpha remains f32 with identical operation order. The original image resampler, weights, boundary handling, accumulation order, output clamps, unpremultiplication, sRGB encoding, and zero-alpha rule are unchanged. Identity returns before conversion, preserving hidden RGB.

Source memory changes from full 16-byte float pixels to 3/4-byte input pixels plus a 1KiB stack LUT; the library's intermediate width × target-height RGBA32F image and output float image remain. This is not a hard memory bound. The original source-float Vec::try_reserve_exact allocation and its recoverable budget-error path are removed, so allocation-failure behavior is not identical. Remaining image-library scratch/output allocations can still fail outside a fallible reservation path. Decoder logic and admission budgets were not edited; no general claim of identical OOM behavior is made.

Alternatives assessed from architecture, not benchmarked:
- fast_image_resize: not in cached dependencies. A switch introduces a different resampling/precision path, dependency and potentially SIMD code size. Its integer sRGB default is not an acceptable replacement for this contract. Float linear/premultiplied input still needs conversion or a separate memory strategy. No empirical performance/quality claim is made for it.
- Custom separable convolution or row tiling can further avoid the intermediate float image, but duplicates kernel/boundary math, creates additional rounding/order risks, and needs a broader test matrix. The existing lazy view removes the largest allocation while retaining the exact current kernel. Defer further complexity until this lower-risk candidate's platform results justify it.

## Verification
The recorded verification used release, --locked --offline, image-processing only. The numerical benchmark and binary sizes below compare the two retained historical executables, not a fresh Rust 1.98/1.98.1 rebuild of both versions. Build commands record the intended matching profile/features; current toolchain metadata does not establish compiler provenance for previously retained binaries. Source-test and later independent-review results must not be conflated with a newly rebuilt performance baseline.
- New tests: 48 RGB/RGBA source/target/pattern combinations compare every output byte with materialized reference, exactly, no tolerance. Narrow 1×N/N×1, identity, odd dimensions, high reduction, upsample, random noise, high contrast, all alpha extremes and hidden RGB.
- Exhaustive 65,536 sample/alpha pairs: LUT view is exact versus original formula.
- Existing 3 ordinary_resize tests, ordinary_cross_format_resize_pipeline, ordinary_webp_resize_alpha_and_no_upscale, ordinary_large_source_resizes_before_target_budget passed.
- cargo fmt --all -- --check passed.
- cargo clippy --release --locked --offline -p fileforge-core --features image-processing --lib -- -D warnings passed.
- No full workspace or cross-platform CI run; no claim those passed.

## Benchmark
Historical executable comparison on Linux x86_64, 3 alternating baseline/candidate repetitions per case. These timings and sizes are not measurements of a fresh 1.98/1.98.1 dual rebuild. Wall times include core safe input read, decode, resize, PNG encode and hash; exclude successful CLI publishing. Separate child process RSS via existing wait4 helper. Inputs have real-use dimensions but are deterministic synthetic textures/ramps, not camera photographs. RGBA inputs include hidden RGB with zero and low alpha. Full data: results.json. All six output hashes (3×2) in each case are identical.

| Input and fit | baseline median ms | candidate median ms | baseline max KiB RSS | candidate max KiB RSS |
|---|---:|---:|---:|---:|
| JPEG RGB 4096×3072 → 1280×960 | 988.03 | 469.93 | 281248 | 121748 |
| PNG RGBA 2048² → 512² | 247.92 | 136.12 | 88320 | 39052 |
| PNG RGB 1920×1080 → 640×360 | 113.20 | 66.79 | 49020 | 22624 |
| PNG RGBA 256² → 512² | 32.87 | 32.99 | 9432 | 8640 |
| WebP RGBA 4096×3072 → 1280×960 | 1119.23 | 545.10 | 279384 | 131956 |

The 12MP JPEG RSS reduction is 56.7%, WebP reduction 52.8%. Downsample wall medians improve in this sample; the upsample does not.

Retained historical CLI binary sizes, recorded as ordinary release image-processing (not native-webp, not release-small); not a fresh 1.98/1.98.1 build-size comparison:
- baseline: 6,260,712 bytes
- candidate: 6,277,024 bytes
- difference: +16,312 bytes (+0.261%).
Copies stripped with the same GNU strip --strip-all:
- baseline: 5,035,432 bytes
- candidate: 5,046,680 bytes
- difference: +11,248 bytes (+0.223%).
These are Linux binaries, not Windows distributions or full release-package sizes.

## Limitations and reproducibility
The original CLI attempt under /workspace/shared returned output_unsupported, with no output created. The performance table therefore uses a test-only core example that prints existing output hash/size/dimensions and does not publish files. This was a filesystem-specific result, not a claim that the CLI publishing path is unvalidated everywhere.

Subsequent independent review verified one ordinary PNG CLI case under /tmp/fileforge-resize-review: RGB 1920×1080 → 640×360. Baseline and candidate outputs are byte-for-byte identical: 1,683 bytes, SHA256 d6ffffcc73a603cad7394b217f5ed52115cc1cfcafa6f16aaee7091dbf46ffc5. The reviewer reports linux_atomic_no_replace publication and successful file/directory sync for this case. This worker inspected both output files and the baseline JSON, which confirms published=true, overwrite=false and both sync flags. The candidate JSON was not retained in that directory; its publication-status observation is attributed to the independent reviewer. This verifies a successful no-replace publication backend, not a repeated-destination rejection test, filesystem crash durability, all formats, or a CLI performance benchmark. No publishing policy was changed. Copies of retained evidence and a scope manifest are in cli-review/.

The independent core-repeat.json is retained separately in cli-review/ and is not substituted into the original three-run table.

Core harness: candidate/crates/fileforge-core/examples/resize_memory_bench.rs, identical harness in baseline.
Build each source tree with its OWN target directory:
CARGO_HOME=/workspace/shared/cargo RUSTUP_HOME=/workspace/shared/rustup PATH=/workspace/shared/cargo/bin:$PATH cargo build --manifest-path <tree>/Cargo.toml --release --locked --offline -p fileforge-core --features image-processing --example resize_memory_bench

Run python3 /workspace/shared/resize-memory-evidence/compare.py. It uses the two independent checkout paths, Pillow fixtures and cc for RSS helper. CLI baseline/candidate are in this directory for size inspection.
Important: do not reuse a Cargo target directory across copied snapshots with preserved timestamps. An initial reuse produced identical cached binaries; that run was discarded before any reported measurements. Final baseline was rebuilt in an independent target and binaries have distinct hashes.

## Historical binary identities
- Baseline CLI SHA256: a021f1d97cc60e490ca5953c4dcd8e470a35d27f835f278cc6993be5f1f51706
- Candidate CLI SHA256: 9bf0ad9cfa4268968623aac577572941dea25cb344569a14fbc03621e26ef63e
A future clean dual rebuild should record compiler version and binary hashes before rerunning timing and size measurements.
