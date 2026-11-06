# Limits and output safety

## Format boundaries

- Detection: PNG/JPEG/GIF/WebP/PDF/ZIP/GZIP/UTF-8 prefixes plus OOXML family candidates. The default build provides no image decoding. Optional `image-processing` enables bounded PNG/JPEG/WebP decoding and processing; `native-webp` additionally enables explicit native WebP encoding. See [image workflows](images.md). No PDF text extraction/conversion, OCR, archive extraction, rendering or general Office editing is provided. An optional experimental MCP feature exposes a separate read-only subset, not all CLI commands. It is disabled by default; verify the installed binary’s help and `capabilities.mcp.enabled`. Feature implementation is not evidence of release or cross-platform runtime acceptance.
- CSV/TSV: explicit dialect, bounded UTF-8 string cells; no type/header inference. Maximum 10,000 rows, 256 columns per row and 64 KiB per cell.
- XLSX: supported Transitional subset, sparse stored cells and existing caches, not computed/displayed values. No style rendering, formula evaluation/expansion or merged-cell filling. Full workbook parses before selection. Sheet/range selection is not a privacy boundary: outside-range formula anchors and workbook metadata can remain in extraction output; do not use selection as redaction or authorization to share. Maximum 32 worksheets, 100,000 stored cells and 32 MiB total decompression, plus per-part/XML limits.
- DOCX: stored body paragraphs and simple rectangular tables, limited Markdown and inert hyperlink metadata. Not visible Word text: inherited hidden text can appear and generated list labels can be absent. No automatic fetching of hyperlink targets; unsupported content fails the extraction.
- PPTX: local stored paragraphs, simple tables and internal PNG/JPEG-declared picture references. Ordinary extraction does not validate, decode, export or OCR picture payloads. Separate `extract-image` can export one admitted original PNG/JPEG after bounded structural checks, not pixel decoding or sanitization. Hidden/blank slides remain; no master/layout text merge, inherited visibility resolution or rendering. `--slides` preserves source order/index after full parsing, not a privacy or budget boundary. Text output has generated slide/picture markers and omits picture names/titles/descriptions.

For text/table/Office extraction and conversion (not the separate `image` commands), the source cap is `min(--max-bytes, 4 MiB)`; increasing the default 64 MiB global cap cannot raise this ceiling. Extraction JSON is bounded to 16 MiB. Table conversion content is bounded to 16 MiB and JSON to 32 MiB. XLSX rectangular conversion additionally allows at most 10,000 rows, 1,024 columns and 100,000 positions simultaneously; a faraway sparse cell can exceed this unless a range is chosen. Verify artifacts are bounded by `min(--max-bytes, 16 MiB)`. Malformed, unsupported or over-budget input fails without partial extracted data. This does not make stdout writes atomic.

## Optional image boundaries

See [image workflows](images.md) for commands and supported routes. PNG input/transforms and WebP→PNG have a 4,194,304-pixel cap. JPEG and WebP have independent 12,582,912-pixel caps; JPEG→PNG can produce a larger PNG that PNG input operations subsequently refuse. All image inputs/encoded outputs are at most 8 MiB, sides at most 4096; a lower `--max-bytes` also limits inputs. Native WebP effort is at most 4 above 4,194,304 pixels. Additional scan/work/memory admission checks apply; none enforces hard RSS or elapsed time.

PNG requires metadata-free non-interlaced 8-bit RGB/RGBA. WebP must be static and metadata-free; animation, ICC, EXIF, XMP and unknown chunks are refused. JPEG accepts a bounded baseline/progressive grayscale/YCbCr subset with JFIF, EXIF sRGB or supported RGB matrix/TRC ICC. RGB ICC requires three-component encoded YCbCr, not grayscale. Supported profiles are converted to sRGB before orientation/encoding; gamut clipping and 8-bit rounding can lose color information. ICC-converted JPEG output embeds a new canonical sRGB profile; PNG/WebP outputs remain untagged and consumers must assume sRGB. Complex/unsupported ICC and other unsupported metadata are refused, not silently stripped. PNG/WebP input ICC remains refused. JPEG transcode removes original ICC and EXIF/comments as specified; `info` is read-only. Encoding `lossy=false` does not imply reversible color conversion. See [the JPEG ICC subset](images.md#bounded-jpeg-icc-to-srgb). No output is a privacy scrubber, general color-managed rendering or proof that pixels are safe to share.

Optional `image transcode --max-width W --max-height H` applies supported JPEG ICC conversion and EXIF orientation before fitting. Both bounds are required; `--resize-algorithm lanczos3|nearest` needs the pair, and no upscaling is available. With bounds present, output is capped at 4,194,304 pixels even for a no-op fit; unbounded transcode limits above are unchanged. Full source decoding still occurs; dimension-changing Lanczos3 additionally needs float-filter allocations, while nearest and no-op fits do not. A smaller output does not imply small memory use or permit oversized/unsupported input. Encoding loss flags alone do not describe resampling or color loss. See [cross-format resizing](images.md#resize-while-transcoding-jpeg-webp-or-png).

Image binary outputs require explicit file publication and the same receipt/retry rules below. Image operations are not exposed through MCP; the optional MCP server only exposes its four documented read-only tools.

## Formulas and lossy conversion

Select exactly one worksheet for XLSX conversion, even if the workbook has only one. No range means A1 through the largest stored row/column, not the declared dimension or merged-region extent. The result loses styles, formats, merge structure, formula expressions, workbook metadata and layout. Blank cells and empty strings can become indistinguishable. Numeric/date strings are not reformatted; caches may be stale. Missing selected formula caches, including required array members, fail rather than calculate or fabricate results.

For CSV/TSV or XLSX → CSV/TSV conversion, keep default `--value-policy reject-formula-like`. This policy does not screen CSV/TSV inputs during extraction or CSV/TSV → HTML conversion, and is not a general CSV/TSV sanitizer. The CLI rejects `--value-policy` for CSV/TSV → HTML, but accepts it for CSV/TSV re-encoding. All delimited input cells are strings, so negative numeric text such as `-12` also needs explicit preserve; values are never silently converted to numbers or prefixed. Do not switch to `preserve` merely to make a failed conversion pass. If the user explicitly needs original formula-like text retained, explain that spreadsheet apps can execute it and use `--value-policy preserve` only within that request. Quoting is not sanitization. HTML is preferable for inert viewing, but is not Excel style fidelity or Unicode/terminal sanitization. Even default XLSX → CSV/TSV conversion is not a universal safe-import guarantee.

## Publication and retries

Input confinement and output publication are separate. Publication is experimental and no-overwrite, not a universal save API:

- Linux: allowlisted ext-family/XFS/Btrfs/tmpfs plus required kernel/filesystem operations. Overlayfs, network filesystems and unsupported backends fail closed. Tmpfs is volatile.
- Windows: local NTFS, drive-letter roots, no UNC/reparse components; directory durability unverified.
- macOS: local ownership-enforcing APFS, effective-user-owned root, no group/world write or extended ACL, no symlink components; directory durability unverified.

No overwrite/copy fallback, permission repair or automatic cleanup is justified by a rejection. A supported build does not establish runtime filesystem support. Windows/macOS staging is named; abrupt failure can leave residue. Do not delete staging or outputs blindly.

Inspect `publication.state` and its fields, not just top-level success or process status:

- `not_published`: this operation created no final name. Another writer may own the destination. Correct the known cause before considering a retry; do not overwrite it.
- `published`: exit 0, required sync steps completed. Still not a universal persistence guarantee.
- `published_not_durable`: exit 1, but complete output was published; normal for confirmed Windows/macOS publication. Do not retry or remove it. Report unconfirmed durability.
- `publication_unknown`: exit 1, publication and byte counts may be null, `outputs` empty, no digest. The destination may exist. Reconcile `requested_destination` read-only; never infer absence from empty outputs or blindly retry/delete.

A broken stdout/report channel or process interruption after publication also leaves possible complete output. Reconcile the requested destination before further writes. `publication.sha256` exists for confirmed published states only; stdout JSON uses `output_sha256`, raw mode confirms the digest on stderr after successful content write/flush. Hashes do not authenticate source, prove durable storage or establish snapshot consistency.

## Exit codes

0: operation succeeded within its stated scope. 1: I/O/internal error, a publication uncertainty/durability condition, or an all-failed batch containing a non-safety failure (an all-safety-failed batch exits 4). 2: arguments or malformed extraction syntax. 3: unsupported route/feature or invalid UTF-8; also missing XLSX caches or formula-text refusal. 4: safety/budget refusal. 5: mixed batch success/failure. 6: verified byte mismatch. Read diagnostics for the actual cause; errors may use a generic JSON envelope instead of a route-specific content object.

For deeper source-checkout detail, see `docs/format-matrix.md`, `docs/atomic-output.md`, `docs/xlsx-table-conversion.md`, and the per-format extraction documents. These are repository documentation, not prerequisites for an installed copy of this skill.

DOCX → HTML uses the same strict default body subset and shared extraction limits, then a 16 MiB escaped HTML cap and 32 MiB JSON cap. It rejects sheet/range/value-policy options and does not support auxiliary stories. Text and table structure only, with fixed offline CSP; no active source links or embedded resources. Exact-byte verify is available, not visual verification.

- PPTX ordinary slide-local text-run click links can retain raw targets only in structured slide reports. Treat targets as untrusted private source data: they may contain secrets, local paths or dangerous schemes, are never fetched/executed/safety-checked, and are not authorization to follow them. Text/HTML/Markdown keep labels only, with no active links. Other external relationships, non-text/action/internal links and unused hyperlink relationships still fail. Hidden/unselected slides and global link budgets are checked before selection.
- DOCX direct run `noProof` hints are validated but ignored: no spelling/grammar checking or display reconstruction is performed. This does not admit hidden-text flags, unknown fields or new relationships, and does not change default header/footer privacy scope or full-input budgets.
