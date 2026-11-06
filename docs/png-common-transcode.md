# Explicit common PNG cross-format input

`image transcode input.png --format png --to webp --png-common --output-root OUT --output result.webp`

Default admission is unchanged. Opt-in `--png-common` is only for PNG → JPEG/WebP. It accepts the existing bounded static non-interlaced PNG subset: grayscale/indexed 1/2/4/8-bit and gray-alpha/RGB/RGBA8, including tRNS. Palette/gray samples expand to RGB/RGBA8. Original indices, palette order, unused entries and packed representation are not retained; expanded decoded samples are unchanged before resize/compositing/lossy encoding. Transparent hidden RGB is preserved by the lossless WebP path.

Color must be explicitly sRGB (with canonical gAMA/cHRM companions, if present) or untagged (assumed sRGB). gAMA alone, even 45455, is NOT the piecewise sRGB curve. gAMA/cHRM-only, ICC, EXIF, unknown chunks, APNG, interlace and 16-bit remain rejected. This is not a general CMS extension.

This option explicitly removes tEXt and pHYs. JSON losses report their removal, but never copy private text. Print dimensions and non-square pixel display aspect are lost. Use PNG-only reencode to retain this metadata instead. PNG sRGB/companion declarations and the original rendering-intent hint are replaced: JPEG embeds the existing canonical sRGB ICC profile for tagged inputs; WebP is untagged and consumers must interpret samples as sRGB. Untagged source remains assumed rather than verified sRGB. No claim of sanitization.

JPEG still requires `--quality` and `--sampling`; alpha requires explicit `--background RRGGBB` (stored-sample-space blending). Resize and JPEG/lossy WebP still alter samples and report their own losses. All existing source, output, resize and encoder budgets remain unchanged, as do no-replace publishing and source-format requirements. No new dependencies or altered default options.

## Verification

- `cargo test -p fileforge-core --features image-processing --lib jpeg_processing --offline`
- `cargo build -p fileforge-cli --features image-processing --offline`
- `python scripts/check_common_png.py target/debug/fileforge`

The ordinary Pillow fixtures cover RGB, RGBA, L, LA, indexed+tRNS and packed monochrome; metadata removal; lossless WebP RGBA equality including hidden RGB; JPEG canonical ICC decoding through Pillow/LittleCMS; default refusals; gamma-only/chroma-only/conflicting/ICC/16-bit refusals; and the unchanged 4MP source budget even when resizing down. These are interoperability and regression checks, not proof of universal decoder/CMS compatibility, security fuzzing, perceptual quality, or hard memory bounds.

Optional native verification (also compile the MCP-enabled CLI):

- `cargo build -p fileforge-cli --features native-webp,mcp --offline`
- `cargo test -p fileforge-core --features native-webp --lib jpeg_processing --offline`
- `cargo test -p fileforge-cli --features native-webp,mcp --test webp_processing --test transcode_resize --test jpeg_processing --offline`
- `python scripts/check_common_png.py target/debug/fileforge --native`

Native samples cover RGBA and indexed+tRNS with both lossless and lossy WebP, explicit quality 83/effort 2, backend and lossy receipts, exact alpha, exact hidden RGB for lossless, omission of private text and ICC/EXIF/XMP, and no-replace publication. Lossy RGB (including hidden RGB) is allowed to change, not promised exact. This verifies MCP-feature compilation, not MCP transport behavior.
