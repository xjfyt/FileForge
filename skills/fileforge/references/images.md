# Bounded image workflows

## Discover the actual build

```sh
fileforge --json capabilities
fileforge image --help
fileforge image transcode --help
```

Check `png_processing.available`, `jpeg_processing.available`, `webp_processing.available`, and `webp_processing.native_webp_available`. For JPEG ICC conversion also inspect `jpeg_processing.color_management` and `jpeg_processing.icc`; older image-enabled binaries can still refuse every ICC profile. Command help, MIME type, filename extension or a detected file prefix alone does not prove availability or successful decoding. In an authorized source-build workflow:

```sh
# PNG optimizer already requires target C compiler/archiver via oxipng/libdeflate:
cargo build -p fileforge-cli --features image-processing --locked
# Optional native WebP adds libwebp/sharpyuv C code; implies image-processing:
cargo build -p fileforge-cli --features native-webp --locked
```

`image-processing` is not a C-free build: oxipng depends on libdeflater/libdeflate-sys, which compiles bundled libdeflate C. The default WebP codec is pure Rust, but that statement applies only to the WebP backend. `native-webp` adds a separate libwebp/sharpyuv C build. Use matching target C compiler/archiver and linker/SDK: MSVC Build Tools plus Windows SDK for MSVC targets, Xcode command-line tools/SDK on macOS, and the appropriate C toolchain on Linux. Installing a Rust cross target alone is insufficient.

For compiler/archiver, missing-header/SDK or wrong-architecture failures, identify the failing `libdeflate-sys` or `libwebp-sys` build step, check the target tools and any `CC`/`AR` overrides, and inspect verbose Cargo output locally. Do not switch dependencies/features or drop optimization to bypass the failure. See [native image build troubleshooting](../../../docs/png-optimization.md#图片构建的原生依赖与排查). oxipng's `freestanding`/`system-libdeflate`/`zopfli` features are not pure-Rust replacements for the current complete optimizer.

Use `target/debug/fileforge` for those builds. Default builds enable neither feature; missing features fail rather than fall back. Do not install tools or expand permissions merely to bypass refusal. Native WebP adds libwebp C dependencies, not hard process isolation or proven cross-platform support.

Use explicit formats, relative input paths under an authorized `--root`, an existing trusted output directory on a supported filesystem, and a fresh single-leaf output name with the target extension. Never overwrite the source. Capture JSON stdout and stderr separately. Inspect diagnostics, losses and the publication receipt even on failure; unknown publication or interrupted stdout requires read-only reconciliation before any retry. See [publication rules](limits-and-output.md#publication-and-retries). Binary image output is file-only, never raw stdout or inline JSON.

## Pixel measurement

Check `image_measurement.available` and `source_formats` before using `pixel-diff`, `dominant-colors` or `measure-crop` with explicit `--format png|jpeg|webp|bmp|gif`. GIF is measured on its logical canvas using the first frame only. An uncovered or transparent pixel is composited to white. The GIF source receipt identifies the single-frame selection. The three measurement commands share bounded admission, and publish heatmaps and measured crops only as PNG. BMP/GIF admission applies to measurement; the `image transcode` and `image info` format lists retain their own contracts. See [pixel measurement](../../../docs/image-measurement.md).

## Choose image settings by scenario

Start with the requested goal: exact samples, smaller bytes, a required format/size, or an explicitly acceptable visual loss. Confirm format compatibility, transparency and metadata requirements before comparing candidates. A request to make a file smaller is not permission to flatten alpha, discard metadata, resize/crop, or introduce unspecified loss. Keep candidates separate and always encode from the same original input, not from an already degraded candidate.

### Charts, text and transparent graphics

Compare lossless options first. If PNG must remain PNG or its supported metadata must be retained, use `image optimize`; it has a no-growth contract. If WebP is permitted and native encoding is available, compare explicit native lossless WebP as another candidate. Lossy WebP/JPEG can be larger than lossless output on flat-color artwork while also adding error; do not infer the best route from the format name.

The following transcode examples require strict metadata-free RGB/RGBA8 PNG input; `transparent.png` is RGBA. An input accepted by PNG optimize is not necessarily accepted by transcode. Check native capability/help before running native examples, and read [common PNG opt-in](#explicit-common-png-input-for-jpegwebp) before considering any deliberately destructive metadata policy.

```sh
fileforge --root ./inputs --json image optimize chart.png --format png --effort 2 --output-root ./outputs --output chart-optimized.png
fileforge --root ./inputs --json image transcode chart.png --format png --to webp --webp-mode lossless --webp-quality 75 --webp-effort 4 --output-root ./outputs --output chart-lossless.webp
fileforge --root ./inputs --json image transcode transparent.png --format png --to webp --webp-mode lossless --webp-quality 75 --webp-effort 4 --output-root ./outputs --output alpha-lossless.webp
```

Geometry preserves retained samples; lossless encoding preserves the samples presented to its encoder, not necessarily the original file's metadata or pre-ICC/pre-resize appearance. Preserve alpha and hidden RGB when required. Native lossy WebP preserves alpha but can change RGB, including hidden RGB. JPEG cannot retain alpha: only use it for RGBA when flattening is explicitly wanted, with an explicit background. Do not silently add `--background` or `--png-common` after a refusal. None of these routes is a privacy scrubber.

### Photos when visual loss is explicitly allowed

Compare a few settings on the actual input. These are comparison examples, not universal presets; all preserve the oriented dimensions and use the same original `photo.jpg`. JPEG still requires explicit quality and sampling. Inspect retained detail, colored boundaries and the output size before selecting a result.

```sh
fileforge --root ./inputs --json image transcode photo.jpg --format jpeg --to jpeg --quality 85 --sampling s420 --output-root ./outputs --output photo-q85-s420.jpg
fileforge --root ./inputs --json image transcode photo.jpg --format jpeg --to jpeg --quality 85 --sampling s444 --output-root ./outputs --output photo-q85-s444.jpg
fileforge --root ./inputs --json image transcode photo.jpg --format jpeg --to webp --webp-mode lossy --webp-quality 80 --webp-effort 4 --output-root ./outputs --output photo-webp-q80-e4.webp
fileforge --root ./inputs --json image transcode photo.jpg --format jpeg --to webp --webp-mode lossy --webp-quality 80 --webp-effort 2 --output-root ./outputs --output photo-webp-q80-e2.webp
```

JPEG `s420` reduces chroma resolution; `s444` retains it. Raising JPEG quality does not undo chroma downsampling, and quality 100 remains lossy. JPEG and WebP quality numbers are different controls, not comparable perceptual scores. Reencoding an already lossy source cannot restore its original detail. Supported JPEG ICC conversion/orientation and EXIF/comment removal still apply; JPEG-derived PNG/WebP remain untagged sRGB. Check those losses before selecting or sharing a result, even when its target encoder is lossless.

### Effort, defaults and result checks

Do not change global defaults based on synthetic measurements; choose explicit per-job settings only within the user’s allowed quality/format tradeoffs. Default transcode WebP is pure-Rust lossless; native mode must be explicit. Native WebP quality controls visual loss in lossy mode but compression search in lossless mode. Effort controls computation/search tradeoffs, not a guaranteed quality level or size reduction. Higher effort may cost much more time for little saving; very low effort may inflate a lossless file. Compare one parameter at a time when diagnosing these tradeoffs, and do not automatically choose effort 6 or quality 95/100. Native WebP targets above 4,194,304 pixels require effort ≤4; [existing bounds](#exact-route-budgets-and-scope) and source policies still apply.

Check publication state first: computed conversion details do not prove that a file was published. Read final dimensions, input/output bytes and growth/reduction from the human image summary or the route's structured metadata, plus all losses/warnings and the publication receipt. Transcode final dimensions are `conversion.image.width`/`height`; PNG-only operations use `conversion.image.output_width`/`output_height`. Geometry's own output dimensions are before any subsequent resize. A negative `bytes_saved` or explicit growth message is a real tradeoff to report, not a reason to switch silently to lossy encoding. Do not promise a smaller file from lossless encoding; only PNG optimize has the stated no-growth guarantee.

When quality matters, inspect the actual candidates at useful scale and, for transparent content, over both light and dark backgrounds. Pixel equality is meaningful for exact-sample paths. Optional PSNR/MAE comparisons require aligned dimensions/color interpretation and an explicit alpha-compositing policy; global averages can hide sparse edge/text damage and are not perceptual guarantees. Synthetic examples can suggest which candidates to try, but cannot establish universal speed, file-size savings, preferred quality or defaults. Preserve the no-overwrite and uncertain-publication rules above throughout comparisons.

## PNG transforms

PNG info/reencode/optimize/rotate/crop/resize accept static, non-interlaced 1/2/4/8-bit grayscale/indexed or 8-bit gray-alpha/RGB/RGBA (tRNS only for legal grayscale/RGB/indexed combinations, not gray-alpha/RGBA) with a bounded ancillary subset: sRGB, gAMA, cHRM, pHYs and tEXt. They retain these fields rather than silently stripping them. 16-bit, interlacing, animation, ICC (iCCP), EXIF (eXIf), compressed/international text (zTXt/iTXt) and unknown chunks remain refused. By default, image transcode PNG→PNG/JPEG/WebP requires strict metadata-free 8-bit RGB/RGBA input (no grayscale/indexed/gray-alpha or tRNS), including when transcode resize bounds are supplied; This includes PNG→PNG via image transcode; use image reencode for metadata-preserving PNG reencoding. Acceptance by PNG-only info/transforms does not imply transcode acceptance.

Read the actual binary's capabilities/help and [PNG metadata contract](../../../docs/png-metadata-compatibility.md), since older image builds can still refuse these fields. Color tags are preserved byte-for-byte, without ICC conversion or a promise of identical appearance across viewers. With sRGB present, gAMA/cHRM companions must match canonical sRGB values; conflicting declarations fail. A dimension-changing Lanczos3 resize requires sRGB or untagged assumed-sRGB input. gAMA/cHRM-only input, even gamma 45455, is refused for actual Lanczos3 resampling; nearest, no-op resize and non-resampling operations remain available. Do not silently change algorithms to bypass that refusal.

Retained tEXt may include author/location/private strings: warn before sharing, and do not call any operation a privacy scrubber. Pixels and hidden RGB may also be private. pHYs density is retained; 90/270-degree rotation swaps X/Y density, while crop/resize preserve density and therefore change physical extent. Metadata after IDAT may move before IDAT during reencoding while retaining its bytes and relative metadata order. Existing 1 MiB metadata, 4096-chunk, 8 MiB input/output, 4096-side and 4,194,304-pixel limits remain. Optimize retains metadata and its no-growth fallback.

```sh
fileforge --root ./inputs --json image info graphic.png --format png
fileforge --root ./inputs --json image reencode graphic.png --format png --output-root ./outputs --output reencoded.png
fileforge --root ./inputs --json image optimize graphic.png --format png --effort 2 --output-root ./outputs --output optimized.png
fileforge --root ./inputs --json image resize graphic.png --format png --max-width 1280 --max-height 720 --output-root ./outputs --output resized.png
fileforge --root ./inputs --json image rotate graphic.png --format png --degrees 90 --output-root ./outputs --output rotated.png
fileforge --root ./inputs --json image crop graphic.png --format png --x 0 --y 0 --width 16 --height 16 --output-root ./outputs --output cropped.png
```

The crop rectangle must fit the actual input. Rotation is clockwise 90/180/270 degrees. Reencode/rotate/crop preserve the selected expanded RGB/RGBA8 samples including hidden RGB; crop discards outside pixels. Only optimize promises output no larger than input, using original bytes if no saving is found; effort is 0..6, not image quality. Other output can grow.

Resize fits inside both required positive bounds, defaults to no upscaling and Lanczos3; choose `--allow-upscale` or `--algorithm nearest` explicitly. Changed-size Lanczos3 uses explicit sRGB or assumes sRGB for untagged input, uses linear-light premultiplied alpha and can clear hidden RGB where alpha quantizes to zero. Nearest copies selected expanded RGB/RGBA8 samples. No-op resize preserves every expanded sample but reencodes bytes. Resampling is lossy, not a privacy cleanup, color-profile validation or visual-quality guarantee. These transforms do not accept JPEG/WebP, even if a shared help enum lists those formats.

Non-optimizing PNG operations expand grayscale/palette/transparency to RGB/RGBA8 before any transform; low-depth gray maps exactly to full range (1-bit 0/255, 2-bit multiples of 85, 4-bit multiples of 17). Expansion preserves decoded color/alpha, including palette RGB behind zero alpha, but changes representation and loses unused palette entries/order. Subsequent crop/resampling still has its stated losses. Even a no-op resize reencodes the expanded representation and may grow. `info` distinguishes source type/depth/stored channels from decoded channels.

Optimize is different: it preserves native packed samples (including duplicate palette index identity), IHDR depth/type, PLTE and tRNS bytes, and supported metadata. Changes to IHDR depth/type or PLTE/tRNS bytes, including trimming trailing opaque tRNS values, cause the candidate to be discarded in favor of original bytes; no saving also returns original bytes. Metadata, decoded-pixel or native packed-sample mismatches instead fail with an error, not silent fallback. Thus lossless optimization and no-growth do not mean every input gets smaller. Truecolor suggested PLTE, 16-bit and other unsupported combinations remain refused. `image transcode` defaults to stricter metadata-free RGB/RGBA8 admission for every target; the explicit PNG→JPEG/WebP exception is described below.

## Explicit common PNG input for JPEG/WebP

Default `image transcode` still requires metadata-free RGB/RGBA8 PNG. Use `--png-common` only when the requested conversion permits the disclosed representation/metadata losses below; do not add it silently to get past a refusal. Check `png_processing.available` and the relevant `jpeg_processing.available`/`webp_processing.available`, plus the actual `image transcode --help` for `--png-common`. There is currently no dedicated capabilities field for this option; image availability alone does not prove an older binary supports it. Native WebP separately requires `webp_processing.native_webp_available`.

```sh
fileforge --root ./inputs --json image transcode indexed.png --format png --to webp --png-common --output-root ./outputs --output indexed.webp
# Alpha after expansion requires an explicit JPEG background:
fileforge --root ./inputs --json image transcode transparent.png --format png --to jpeg --png-common --quality 85 --sampling s444 --background ffffff --output-root ./outputs --output flattened-common.jpg
```

This option is only for explicit PNG→JPEG/WebP, not PNG→PNG or JPEG/WebP sources. It admits the bounded static non-interlaced 1/2/4/8-bit grayscale/indexed and 8-bit gray-alpha/RGB/RGBA subset, with tRNS only in legal grayscale/RGB/indexed combinations. Expansion changes packed representation and loses original palette indices/order/unused entries; decoded RGB/alpha are preserved before subsequent resize/compositing/encoding. Default lossless WebP preserves those post-transform samples including remaining hidden RGB. JPEG and native lossy WebP have their usual encoding losses.

Color must be explicit sRGB with canonical gAMA/cHRM companions when present, or untagged assumed sRGB. gAMA/cHRM-only input is refused, even gamma 45455 and even with nearest/no-op resize. This differs from PNG-only transforms. ICC, EXIF, unknown chunks, APNG, interlacing and 16-bit remain refused; this is not a new ICC conversion path.

The opt-in removes tEXt and pHYs: original text is not copied into reports, but metadata removal does not sanitize pixels/hidden RGB. Print dimensions and non-square-pixel display aspect are lost. sRGB/companion declarations and original rendering-intent hints are replaced: tagged PNG→JPEG embeds canonical sRGB ICC, while WebP is untagged and consumers must interpret it as sRGB. Untagged source color remains an assumption. Read `png_common`, `output_color_space`, warnings and losses such as `png_text_removed`, `png_density_removed`, `png_color_declaration_replaced` and `png_sample_representation_expanded`; report the applicable losses to the user. To retain supported PNG metadata and sample representation, use PNG-only operations as appropriate, especially optimize for representation preservation.

Existing explicit JPEG quality/sampling/background rules, optional resize, native WebP settings, 4MP PNG source budget, 8 MiB byte caps, no-overwrite publication and unknown-outcome handling remain unchanged. MCP gains no image tool. See [the common PNG contract](../../../docs/png-common-transcode.md).

## JPEG processing

```sh
fileforge --root ./inputs --json image info photo.jpg --format jpeg
fileforge --root ./inputs --json image transcode photo.jpg --format jpeg --to jpeg --quality 85 --sampling s420 --output-root ./outputs --output recompressed.jpg
fileforge --root ./inputs --json image transcode photo.jpg --format jpeg --to png --output-root ./outputs --output decoded.png
# RGBA PNG input; omit background for RGB input:
fileforge --root ./inputs --json image transcode graphic.png --format png --to jpeg --quality 95 --sampling s444 --background ffffff --output-root ./outputs --output flattened.jpg
```

JPEG targets require explicit quality 1..100 and sampling s444/s420. Every JPEG output is lossy, even quality 100; repeated encoding adds loss and can increase size. RGBA→JPEG requires `--background RRGGBB` even for fully opaque alpha; RGB inputs reject background. Compositing uses stored samples, not linear light, and discards alpha/hidden RGB. PNG targets reject JPEG-only quality/sampling/background.

JPEG input is bounded 8-bit baseline single-scan or progressive grayscale/YCbCr with JFIF, explicit EXIF sRGB or a supported RGB ICC profile, at most 16 scans. Not arbitrary phone/camera JPEG: CMYK, restart-coded images, complex ICC profiles, Adobe APP14/unknown APP metadata and unsupported scan patterns are refused. Transcode applies EXIF orientation 1–8 once, then drops the entire EXIF segment (including GPS, author/device fields and thumbnails) and comments. `info` is read-only and does not clean the source. Pixels may still contain private data. JFIF density/aspect is preserved on JPEG→JPEG; nontrivial density/aspect that PNG/WebP cannot retain is refused, not discarded.

JPEG output readback checks dimensions/decodability, not source-pixel equality or perceptual quality. Without resize bounds, JPEG→PNG preserves post-color-conversion, oriented decoded samples, not necessarily the original source samples or information lost in earlier JPEG compression.

### Bounded JPEG ICC to sRGB

No new conversion flag is required: supported ICC JPEGs use the same `image info` and `image transcode` commands above. Inspect the actual binary's capabilities first. Only v2/v4 RGB→XYZ matrix/TRC display/input profiles are supported, including admitted sRGB, Display P3 and Adobe RGB profiles. RGB ICC requires a three-component encoded YCbCr JPEG; grayscale profiles and RGB-tagged grayscale are refused. LUT/device-link/CMYK/Lab, unknown color tags and other complex profiles remain unsupported. Limits include 16 ICC chunks, 256 KiB profile, 32 tags and 4096 entries per TRC; this is not arbitrary-profile compatibility or complete ICC semantic/security validation.

The supported profile takes precedence over EXIF sRGB. EXIF ColorSpace Uncalibrated (65535) is accepted only with a supported ICC; other unsupported declarations still fail. Transcode uses relative-colorimetric conversion to sRGB, without black-point compensation, before orientation/encoding. Out-of-gamut colors clip and 8-bit rounding can change samples. Untagged input is only assumed sRGB, not proven sRGB. `info` remains read-only; it does not rewrite the source.

After ICC conversion, JPEG output embeds a new canonical sRGB ICC profile, not the original private profile. JPEG-derived PNG/WebP output remains untagged sRGB under the transcode output policy: downstream consumers must interpret it as sRGB. If explicit color tags are required, use JPEG or a full color-managed editor. This does not add PNG/WebP input ICC support; those profiles are still refused, not discarded.

Read `icc_converted_to_srgb`, `output_color_space` and the color-conversion loss diagnostic. `lossy` describes encoding only: PNG or lossless WebP may report false even though gamut clipping/rounding changed samples. Their lossless readback preserves post-conversion samples (and post-resampling samples when resize is requested). Original ICC, EXIF/private fields and comments are removed as specified, but private pixels can remain; neither conversion nor metadata removal is sanitization.

## WebP and optional native encoding

```sh
fileforge --root ./inputs --json image info picture.webp --format webp
fileforge --root ./inputs --json image transcode graphic.png --format png --to webp --output-root ./outputs --output portable.webp
fileforge --root ./inputs --json image transcode photo.jpg --format jpeg --to webp --output-root ./outputs --output photo.webp
fileforge --root ./inputs --json image transcode picture.webp --format webp --to webp --output-root ./outputs --output recoded.webp
fileforge --root ./inputs --json image transcode picture.webp --format webp --to png --output-root ./outputs --output decoded-webp.png
# RGB WebP input; add an explicit background only for RGBA:
fileforge --root ./inputs --json image transcode picture.webp --format webp --to jpeg --quality 85 --sampling s444 --output-root ./outputs --output from-webp.jpg
# Requires native-webp; omit all three WebP options for the pure Rust default:
fileforge --root ./inputs --json image transcode photo.jpg --format jpeg --to webp --webp-mode lossy --webp-quality 80 --webp-effort 4 --output-root ./outputs --output native-lossy.webp
fileforge --root ./inputs --json image transcode graphic.png --format png --to webp --webp-mode lossless --webp-quality 75 --webp-effort 4 --output-root ./outputs --output native-lossless.webp
```

WebP inputs may be static lossy or lossless. Animation, ICC, EXIF, XMP and unknown chunks are rejected; no first-frame shortcut or silent metadata removal. JPEG sources retain the bounded ICC→sRGB conversion and EXIF orientation/removal policies above; this does not admit ICC-tagged WebP input.

Without WebP options the encoder is pure Rust lossless, including in a native-enabled build. Explicit native mode selects lossless or lossy; quality 0..100 defaults to 75 and effort 0..6 defaults to 4. In lossless mode quality controls compression search, not permission to lose samples. Native lossy quality 100 is still lossy. WebP options require WebP output; JPEG-only quality/sampling/background are rejected for WebP output. Do not silently change mode, quality or effort to make a refused conversion pass.

Lossless readback compares post-conversion/resampling RGB/alpha, including hidden RGB remaining after the selected transform; native may omit redundant opaque alpha. Native lossy checks dimensions and alpha, not RGB equality, and does not composite onto a background. Reports distinguish source loss, new encoding loss, backend/parameters and signed bytes saved. Lossless conversion cannot restore preexisting JPEG/WebP loss, and no WebP mode guarantees smaller output.

## Resize while transcoding JPEG, WebP or PNG

First check `image_transcode_resize.available` in the actual binary's capabilities and its `image transcode --help`; older image-enabled binaries may not support this route. It uses `--resize-algorithm`, unlike PNG-only `image resize --algorithm`. Both positive bounds are required, and an algorithm without bounds is rejected.

```sh
fileforge --root ./inputs --json image transcode photo.jpg --format jpeg --to webp --max-width 1280 --max-height 1280 --output-root ./outputs --output photo-small.webp
fileforge --root ./inputs --json image transcode photo.jpg --format jpeg --to jpeg --max-width 1280 --max-height 720 --quality 85 --sampling s420 --output-root ./outputs --output photo-small.jpg
fileforge --root ./inputs --json image transcode picture.webp --format webp --to png --max-width 640 --max-height 640 --resize-algorithm nearest --output-root ./outputs --output webp-small.png
# RGBA WebP input: JPEG still requires an explicit background, even if alpha is opaque.
fileforge --root ./inputs --json image transcode transparent.webp --format webp --to jpeg --max-width 640 --max-height 640 --background ffffff --quality 85 --sampling s444 --output-root ./outputs --output webp-flattened.jpg
```

Order is source admission/full decode → supported JPEG ICC→sRGB → JPEG EXIF orientation → optional crop/rotate/flip (see below) → fit/resample → explicit JPEG alpha compositing if needed → target encoding/readback. Bounds apply to the axes after orientation and any requested geometry. Fit preserves aspect approximately with integer floor and minimum one pixel; it never crops, pads or enlarges. There is no transcode `--allow-upscale`. Omitting both bounds preserves the existing non-resizing transcode route. Existing JPEG quality/sampling/background and feature-gated native WebP options still apply; resizing supplies no implicit quality setting.

Default Lanczos3 filters in linear light with premultiplied assumed-sRGB alpha. It can change RGB and alpha, and zero hidden RGB when output alpha rounds to zero. Explicit nearest uses pixel-center selection, can alias and discards unselected samples; do not silently substitute it to hide memory cost. A no-op fit preserves samples only at the resampling stage: ICC conversion, JPEG encoding or lossy WebP encoding can still change them. Check `resize.applied`, policy text and `resize_resampled_pixels` losses alongside ICC/compositing/source/encoder losses. Encoding `lossy=false` never makes changed-size resampling lossless. Lossless output readback compares the post-conversion/resampling samples, not the original image.

With resize bounds present, the actual output must be ≤4,194,304 pixels and ≤4096 per side, including a no-op fit. A larger requested box does not grant 12MP output. Source admission stays PNG≤4MP, JPEG/WebP≤12,582,912 pixels, sides≤4096, encoded input/output≤8 MiB and the input policy budget. Shrinking cannot rescue an inadmissible source. WebP encode work limits apply to the resized target. Without bounds the existing format-specific transcode limits below remain unchanged.

Full source decoding is still performed. A dimension-changing Lanczos3 resize additionally needs floating-point filter buffers; nearest and no-op fits do not need those buffers. The current lazy linear-light source view avoids materializing a full RGBA32F source (formerly 192 MiB for 12MP); intermediate and output float buffers remain. A separate historical Linux x86_64 core-harness comparison of retained release/image-processing executables measured a synthetic 4096×3072 JPEG→1280×960 PNG at 121,748 KiB peak RSS (about 119 MiB), versus 281,248 KiB (about 275 MiB) for its baseline. Those maxima cover three alternating repetitions and exclude successful CLI publication. The older approximately 276 MiB CLI result used a different measurement scope and is not the current memory requirement or a directly interchangeable baseline. These are not fresh builds of the current commit, measurements of this invocation, camera-photo quality tests or memory ceilings. See [the measurement scope](../../../experiments/resize-memory.md). Source-admission estimates are not full-pipeline hard limits. Budget concurrency accordingly; no hard RSS/time isolation is provided.

ICC/metadata rules above are unchanged: supported JPEG ICC is converted, complex ICC and WebP input tags remain refused; default image transcode PNG admission still refuses ancillary metadata; only the explicit --png-common PNG→JPEG/WebP policy above permits its stated removal. JPEG-derived PNG/WebP outputs remain untagged sRGB. Existing no-overwrite receipts, unknown-outcome reconciliation and read-only MCP scope also remain unchanged. See [the cross-format resize contract](../../../docs/transcode-resize.md).

## Crop, rotate and flip while transcoding

Check `image_transcode_geometry.available` in `fileforge --json capabilities`, then confirm `--crop`, `--rotate` and `--flip` in the actual `image transcode --help`. Feature presence in an older image build is not sufficient. Use this route for PNG/JPEG/WebP sources and targets; continue to use PNG-only `image crop`/`image rotate --degrees` when their retained-PNG-metadata contract is required. The interfaces are different and are not interchangeable fallbacks.

Choose a zero-based crop rectangle in the visually oriented input: `x,y,width,height`, with positive width/height and the whole rectangle inside the image. JPEG `image info` reports stored dimensions and EXIF orientation; for orientations 5–8 swap stored width/height when planning visual coordinates. Do not guess a crop that changes the user's intended content; establish the desired region from their request or an authorized preview first. These examples assume the selected inputs have visual dimensions at least 300×200; adapt the rectangle to the actual input and intended composition.

```sh
# Visual crop, clockwise quarter-turn, left/right mirror, then fit to a smaller box.
fileforge --root ./inputs --json image transcode photo.jpg --format jpeg --to webp --crop 20,10,240,160 --rotate 90 --flip horizontal --max-width 120 --max-height 180 --output-root ./outputs --output edited.webp
# Mirror a transparent WebP without flattening it; no JPEG options apply.
fileforge --root ./inputs --json image transcode transparent.webp --format webp --to png --flip vertical --output-root ./outputs --output mirrored.png
# Here graphic.png is RGBA; JPEG requires this explicit background.
# For RGB input omit --background: a redundant background is rejected.
fileforge --root ./inputs --json image transcode graphic.png --format png --to jpeg --crop 20,10,240,160 --rotate 270 --background ffffff --quality 85 --sampling s444 --output-root ./outputs --output cropped.jpg
```

Apply this fixed order regardless of flag order: source admission/full decode → supported ICC→sRGB → EXIF orientation → crop → clockwise rotation → flip → optional fit/resample → explicit JPEG alpha compositing → encoding/readback. `--rotate` accepts only 90, 180 or 270; omit it for no rotation. Horizontal flip mirrors left/right on the **post-rotation** axes; vertical flip mirrors top/bottom. This is not an arbitrary-angle editor or a configurable operation-order list. A requested different order needs a deliberate plan, not reordered command flags or silent extra lossy JPEG generations.

Keep every geometry intermediate within 4,194,304 pixels and 4096 per side, including full-frame crop/no-op. A larger admitted JPEG/WebP may first be cropped into this cap; rotating/flipping that larger frame followed by a small resize still fails. Full source admission and decoding remain necessary, and encoded input/output stay ≤8 MiB plus the input Policy budget. Do not infer low memory from a small crop or a hard memory/time bound. Geometry conflicts with `--target-bytes`; do not silently drop geometry or the byte limit after a refusal.

Inspect `conversion.image.geometry`, including oriented input dimensions and `discarded_pixels`. Its `output_width`/`output_height` are the dimensions after geometry but before optional resize; read `conversion.image.width`/`height` for final encoded dimensions. Also inspect the `image_geometry_order` warning and `crop_discarded_pixels` loss. Geometry preserves retained decoded samples, alpha and hidden RGB; it does not erase the losses of prior ICC conversion or subsequent resize/compositing/lossy encoding. JPEG density axes swap on quarter-turns. A full-frame crop is a geometry no-op, not byte-identical encoding. JPEG is reencoded lossily even at quality 100; this is not coefficient-domain lossless JPEG rotation. Output can grow. Native lossy WebP changes RGB while preserving alpha; lossless WebP/PNG preserve the samples delivered to their encoder.

Preserve existing metadata/admission rules: default transcode PNG remains strict metadata-free RGB/RGBA8; only explicit `--png-common` PNG→JPEG/WebP permits its documented removal. WebP tags remain refused; JPEG EXIF/comments are removed and supported ICC is converted as documented. Never silently flatten alpha, add metadata-removal opt-ins or call the output sanitized. Pixels and retained hidden RGB can still be private. Use an existing trusted output directory and a fresh leaf filename; inspect the publication receipt and reconcile uncertain outcomes read-only before retrying. MCP remains read-only and exposes no image-transform tool.

## Target a JPEG or native lossy WebP byte size

Check `jpeg_processing.available` or `webp_processing.available` and, for WebP, `webp_processing.native_webp_available`. Then check the actual `image transcode --help` for `--target-bytes`, `--min-quality`, `--max-attempts` and `--soft-timeout-ms`. There is currently no dedicated target-size capabilities field; an image-enabled older binary is not sufficient evidence of this feature.

```sh
# RGB, metadata-free PNG input. RGBA requires an explicit --background for JPEG.
fileforge --root ./inputs --json image transcode photo.png --format png --to jpeg --quality 95 --sampling s444 --target-bytes 200000 --min-quality 40 --output-root ./outputs --output target.jpg
# Explicit native lossy WebP only; not default pure-Rust or native lossless WebP.
fileforge --root ./inputs --json image transcode photo.png --format png --to webp --webp-mode lossy --webp-quality 95 --webp-effort 4 --target-bytes 100000 --min-quality 40 --max-attempts 8 --soft-timeout-ms 5000 --output-root ./outputs --output target.webp
```

Targets are complete encoded file bytes, including headers and metadata, not implied KB/MB. `--min-quality` is mandatory: JPEG 1..100, native lossy WebP 0..100, no greater than the ceiling (`--quality` or `--webp-quality`; WebP ceiling defaults to 75). This lower bound is an encoder control, not a minimum perceptual-quality guarantee. Quality 100 is still lossy.

`--max-attempts` is 1..8, default 8. The sampling plan contains distinct evenly spaced integer qualities in descending order, including both endpoints when the plan has at least two candidates; a one-attempt plan contains only the ceiling. Execution stops on the first fit or a soft-budget stop, so the minimum quality may never be tested. The first fit is the highest quality **among tested candidates**, not a global/perceptual optimum. Size need not be monotonic in quality. Failure proves only that no attempted candidate fit, not that the requested size is impossible.

Dimensions after existing EXIF orientation, format, JPEG sampling, WebP effort and explicit background stay fixed. No resize, implicit alpha flattening or format fallback occurs. This first target mode rejects resize bounds, `--resize-algorithm`, `--crop`, `--rotate`, `--flip` and `--png-common`; it does not broaden PNG admission. JPEG RGBA still requires background. Existing supported JPEG ICC conversion/EXIF removal and strict PNG metadata policy remain; lossless-alpha verification in native lossy WebP does not preserve RGB or hidden RGB. Target size is not privacy sanitization or metadata archiving.

Read `conversion.target_size` for attempted qualities/sizes, smallest tested bytes, selected result, reason and elapsed time, alongside normal losses and publication receipts. No fit returns nonzero with `target_size_not_reached` or `target_size_soft_timeout` and publishes nothing; do not save an oversized fallback, lower the requested quality floor or change dimensions silently. Source/codec errors remain errors. Successful selection still uses ordinary no-overwrite publication; an uncertain receipt or interrupted report requires read-only reconciliation before another write.

`--soft-timeout-ms` is 1..60000, default 5000, and measures elapsed wall time across source read and repeated decode/encode/readback, not CPU time. It is checked before each attempt and cannot interrupt a running codec call. A fit completed after the budget can still succeed with `soft_budget_exceeded=true`; no next attempt starts after the overrun. There is no hard time/RSS guarantee. Source bytes are read once, but every trial re-decodes; at most one encoded candidate is retained. Existing 8 MiB and format/resource caps still apply, and native allocation can precede output-size checks. See [the target-size contract](../../../docs/image-target-size.md). MCP remains unchanged and read-only.

## Exact route budgets and scope

- All routes: 4096 maximum per side, 8 MiB compressed input and encoded output; input also obeys `--max-bytes`. Raising that option does not raise codec caps.
- PNG inputs/transforms: 4,194,304 pixels. image transcode PNG→PNG/JPEG/WebP still uses that PNG input cap.
- JPEG inputs and JPEG→PNG/WebP: 12,582,912 pixels. A larger generated PNG may subsequently be refused by PNG info/transforms; output success does not imply all downstream routes accept it.
- WebP info, WebP→WebP and WebP→JPEG: 12,582,912 pixels. WebP→PNG remains 4,194,304 pixels.
- Native WebP above 4,194,304 pixels: effort at most 4. Separate encode-work and estimated-working-memory admission apply; there is one encoder call and one verification decode, without automatic retries/fallback.

JPEG scan/coefficient estimates and WebP memory/work estimates are not allocator enforcement, a hard RSS bound, timeout or OS sandbox. A detailed image can exceed the 8 MiB encoded-output cap even when dimensions fit. Do not claim successful 12MP admission guarantees every 12MP conversion.

The ordinary `verify` command verifies supported document/table routes, not arbitrary image transformations. Image readback claims are only the operation-specific checks above. Office `extract-image` exports original bytes after structural checks and never automatically decodes or previews them. Neither route sanitizes private pixels or untrusted instructions.

MCP is separately feature-gated and read-only: `fileforge_capabilities`, `fileforge_inspect`, `fileforge_plan`, `fileforge_extract`. It exposes no image info/transcode/transform or publication tools. Enabling native/image features does not extend its tool set. See [MCP usage](examples.md#optional-experimental-mcp-server).

Source-checkout contracts: [PNG resize](../../../docs/png-resize.md), [JPEG](../../../docs/jpeg-processing.md), [native WebP](../../../docs/native-webp.md), [large WebP](../../../docs/large-webp.md). Historical benchmark figures are not quality, size, memory or platform guarantees.


### Actual JPEG metadata removal in reports

For successful JPEG-source transcodes, inspect `losses` for `jpeg_exif_removed`
and `jpeg_comments_removed`. These are emitted only when the admitted JPEG really
contains the corresponding EXIF container or COM segments, not for every JPEG.
An identity-orientation EXIF container still counts as removed. Metadata includes
`conversion.image.jpeg_metadata_removed` only when such removal occurred, with
`exif_removed` and `comment_segments_removed`; it contains no original fields or
comment text. A comment-only JPEG does not claim EXIF removal. Supported source
orientation is still applied before conversion; all encoding/privacy behavior,
existing warnings, ICC loss reporting and report limits remain unchanged.
A failed conversion does not claim these removals. Publication failure is separate:
a successful in-memory conversion's losses do not certify a file was published.
Always inspect the publication receipt. Neither the metadata loss list nor the
absence of these codes proves privacy sanitization or lossless source restoration.
