# PNG metadata compatibility candidate

PNG info/reencode/optimize/rotate/crop/resize now accept static non-interlaced 8-bit RGB/RGBA with sRGB, gAMA, cHRM, pHYs and tEXt. Existing full CRC, ordering, singleton, metadata (1 MiB), chunk-count (4096), image-byte (8 MiB), dimension (4096) and pixel (4 Mi) checks remain. Unknown chunks, iCCP, eXIf, compressed/international text, APNG, palette, grayscale, 16-bit, interlacing and tRNS remain rejected. This is deliberately partial compatibility, not a general PNG validator.

## Color and alpha

Color tags are retained byte-for-byte, not silently discarded. No ICC conversion or promise of appearance equality across viewers is made. When sRGB coexists with gAMA/cHRM, admission requires the PNG canonical companion values (gamma 45455; white 31270/32900, red 64000/33000, green 30000/60000, blue 15000/6000). Conflicting declarations are rejected rather than relying on viewer-specific priority. This validates consistency of declarations, not a complete color-management guarantee. Actual Lanczos resampling requires sRGB or untagged input under the existing assumed-sRGB contract. gAMA/cHRM without sRGB is rejected for actual Lanczos resizing, even gamma 45455 is a power-law description rather than the piecewise sRGB curve. Such images can use nearest, no-op resize or non-resampling operations. Alpha behavior is unchanged: exact selected/transformed samples for nearest/rotation/crop, linear-light premultiplied alpha for Lanczos; hidden RGB remains unless filtering zeros output alpha.

## Privacy and resolution

Text is retained, including possible author/location/private strings. No cleanup mode is introduced; sanitized remains false. Pixel content and hidden RGB can contain private data. EXIF is rejected, so orientation is not ignored or silently removed. Density is retained, quarter-turn rotation swaps x/y density and recalculates its CRC. Crop/resize preserve pixels per unit, so physical extent changes. Unit-zero pHYs aspect density follows the same axis policy. No physical-size preservation claim is made.

Ancillary chunks from after IDAT may move before IDAT during reencoding, retaining their bytes and relative metadata order. Outputs receive full structural admission, metadata comparison and full pixel decode comparison. Optimize retains all metadata, preserves its no-growth fallback, and checks metadata even for discarded candidates. PNG-to-JPEG/WebP conversion retains the old strict admission rather than silently losing color/privacy fields.

## Validation

16 targeted PNG core tests, 6 PNG CLI tests and 1 discovery test passed. Format and clippy with warnings denied passed. Pillow 13.0.0 generated ordinary RGBA 1024x1024 with sRGB, author/comment text (including after IDAT), and unequal 72/144 DPI. Verified reencode/optimize pixel equality, rotation pixel equality and swapped DPI, output reentry, no-overwrite, metadata retention, gamma-only nearest success/Lanczos refusal, and ordinary Pillow ICC/EXIF refusal.

Linux single-run release-small measurements are evidence, not performance guarantees. Input 38,194 bytes: reencode 27,001 bytes, 58.2 ms/12,456 KiB RSS; optimize effort 0 38,194 bytes, 87.6 ms/17,768 KiB; rotate 31,662 bytes, 76.7 ms/12,312 KiB; Lanczos to 256 square 11,717 bytes, 40.4 ms/13,264 KiB. No hard process-resource limit. Final executable: 5,067,040 bytes; no same-build baseline delta claimed. No added dependencies. /workspace/shared does not support existing atomic publication; CLI publication tests used /tmp, without fallback changes.

This independent candidate has not been applied to the original checkout or pushed. No abnormal ZIP/PDF tests, publication-package review or cross-platform release validation were run. Existing historical subset docs predate this candidate; this file and capability text describe the extension.

Follow-up: human-readable info and all processing warnings explicitly disclose that tEXt is retained and may contain private information. Canonical combined sRGB/gAMA/cHRM and tEXt/DPI Pillow input passed info, reencode, rotation, crop and Lanczos resize, including text/tag retention and warning checks. Core tests also cover conflicting companion-tag refusal.
