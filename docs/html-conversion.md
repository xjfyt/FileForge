# CSV/TSV → standalone HTML

This is a narrow conversion route, not a browser renderer or a general document converter.

```sh
fileforge --root ./inputs convert table.csv --format csv --to html
fileforge --root ./inputs --json convert table.tsv --format tsv --to html
fileforge --root ./inputs --json plan table.csv --format csv --to html
```

- Both `--format csv|tsv` and `--to html` are required for `convert`. Extension and prefix detection do not choose a dialect. Paired `--output-root DIR --output LEAF` opt into [experimental Linux / Windows local-NTFS / macOS owner-controlled local-APFS no-replace file publication](atomic-output.md). There is no overwrite option.
- Without output-file flags, normal mode writes one complete standalone UTF-8 HTML document to stdout; processing failures write diagnostics to stderr and leave stdout empty. `--json` writes one bounded JSON report with an `html` string on success or null on conversion failure, never mixed HTML/JSON. CLI/Policy setup errors may use the generic error envelope without `html`.
- All parsing and rendering finish before stdout is touched. A broken pipe or other stdout I/O failure can still leave partial bytes in the receiving process; output streams cannot be rolled back. Without explicit output-file flags, FileForge does not open output files. Shell redirection is the caller's responsibility and can overwrite/truncate files before FileForge runs, including accidentally destroying the input.
- `plan --format csv|tsv --to html` runs the same complete parser and HTML budget checks, discards the artifact, and returns a report with empty `outputs`. It is a validation result for that read, not a reservation or stable file snapshot. Without an explicit dialect, planning remains unsupported. Other targets remain unsupported.

<a id="output-sha-256"></a>

## 一、Output SHA-256

Successful stdout JSON conversion adds top-level `output_sha256`, hashing the exact
UTF-8 bytes of the decoded `html` string, not the JSON envelope or its final newline.
Raw stdout remains unchanged; `Output SHA-256: <hex>` is sent to stderr only after
writing and flushing the complete HTML. A raw content write failure sends no digest
acknowledgment. Experimental file mode uses `publication.sha256` only when complete
content was published, including `published_not_durable`; failed pre-publication
operations have none. A failed completion-report delivery after publication does
not roll back the file. Planning does not claim a published artifact digest.

This is an artifact identifier, not source authentication, a stable input snapshot,
HTML safety certification or a durability guarantee. Compare decoded content bytes,
not a rendered browser view. See [full semantics](architecture.md#四转换产物-sha-256).

<a id="input-and-output-contract"></a>

## 二、Input and output contract

The existing confined Policy file handle is used without reopening the path. Only regular files under the root are allowed; symlinks/reparse points, traversal and other existing Policy restrictions remain enforced. Unix and Windows implementations are shared with extraction; other platforms fail closed. Concurrent file changes are not prevented.

CSV/TSV follows the existing strict UTF-8 extraction dialect: optional leading BOM removed, quoted fields and doubled quotes supported, LF/CRLF record ends, bare CR outside quotes rejected, NUL and malformed quoting rejected. Decoded cells remain strings, including the first row. Empty input produces an empty table. Ragged rows and empty cells remain as stored; there is no padding, type inference or header inference.

The HTML contains only a static document, static CSP, a static whitespace-preserving style and table rows/cells. Data is escaped for HTML text (`&`, `<`, `>`, quotes and apostrophes); formulas, URLs, markup and scripts remain inert cell text. No links, scripts, resources, network access, formula execution or spreadsheet calculation are introduced. CR uses `&#13;` to avoid HTML source newline normalization. C0 controls other than LF/tab use numeric references. C1 Unicode controls remain raw UTF-8 because HTML numeric references remap some of them. Consequently stdout is an HTML artifact, not a terminal-sanitized view; use a suitable viewer or trusted consumer rather than displaying untrusted output bytes directly in a terminal. JSON wrapping also preserves these Unicode controls and is not terminal sanitization. Bidi/Unicode display effects are not normalized or sanitized.

`fidelity: decoded_cell_strings` means decoded string values and row boundaries are preserved as HTML cell text, not that the original CSV quoting, BOM, delimiter/record encoding, source bytes or exact visual appearance round-trip. Browsers control visual layout and may present control characters differently. `white-space: pre-wrap` retains spaces and line breaks; trailing spaces can have browser-dependent visual treatment. No header semantics are inferred.

<a id="hard-limits"></a>

## 三、Hard limits

- Input: min(`--max-bytes`, 4 MiB), with an extra bounded byte read to detect growth.
- Rows: 10,000; columns per row: 256; decoded field: 64 KiB UTF-8.
- Complete HTML: 16 MiB including all markup, escaping and final newline.
- Complete CLI JSON: 32 MiB including JSON escaping, report and final newline.

Budget failures are exit 4 and return no HTML artifact. Invalid delimited syntax is exit 2; invalid UTF-8 is exit 3. Unknown CLI formats/targets are argument errors. This route adds no dependency. Optional experimental Linux / Windows local-NTFS / macOS owner-controlled local-APFS file mode writes the bounded HTML and returns metadata instead of an `html` copy; see [atomic output](atomic-output.md).
