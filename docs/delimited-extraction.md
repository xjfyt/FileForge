# Bounded CSV/TSV extraction

`fileforge --root <directory> --json extract <input> --format csv|tsv [--encoding ...] [--delimiter ...]`

This is read-only table extraction, not conversion or archive extraction. The
format option is required: extensions and delimiters are not guessed. A supplied
CSV dialect treats tabs as data, and TSV treats commas as data. Thus selecting
the wrong dialect may produce one column rather than an error. `inspect`,
`plan`, and `batch` retain their existing behavior.

<a id="grammar-and-values"></a>

## 一、Grammar and values

- UTF-8 is the default. Select `utf-16le`, `utf-16be`, `gbk` or `gb18030`
  explicitly when needed. An initial matching Unicode BOM is consumed.
  Malformed byte sequences return `unsupported_encoding` (exit 3), and
  decoded NUL returns `invalid_delimited_text`.
- The default delimiter is comma for CSV or tab for TSV. Select `comma`,
  `semicolon`, `tab` or `pipe` with `--delimiter`. Quotes must start a field;
  quoted delimiters and newlines are preserved and doubled quotes decode to one
  quote. Nothing except delimiter, record ending or EOF may follow a closing
  quote. Unterminated or misplaced quotes fail (exit 2).
- Record endings are LF or CRLF. Bare CR outside quoted fields is rejected.
  Newlines inside quoted fields retain their decoded characters.
- Every cell is a string, including the first row. Whitespace, leading zeros,
  formula-like text and other valid UTF-8 controls are preserved, not executed.
  No headers, numbers, dates or formulas are inferred.
- Ragged row lengths are preserved. `column_count` is the maximum row width.
  Empty input (including BOM-only input) has zero rows and columns. A blank
  line is one empty cell. A trailing record ending adds no extra row. A trailing
  delimiter adds an empty cell.

<a id="budgets-and-security"></a>

## 二、Budgets and security

The core uses the existing Policy handle, requiring a confined regular file
without symlink/reparse traversal. Maximum input is the smaller of `--max-bytes`
and 4 MiB. Both metadata and actual bytes are checked. Reads are bounded to that
limit plus one byte to detect growth or excess; `input.bytes_probed` counts
actual bytes consumed. No snapshot or concurrent-content-change guarantee is
provided.

Hard limits are 8 MiB decoded text, 10,000 rows, 256 cells per row and
65,536 decoded UTF-8 bytes per cell.
Limits are inclusive. Any over-limit or malformed input discards the complete
table; no silent truncation or partial result is emitted. Limits are not raised
by increasing `--max-bytes`. Decoding is local and in-process.

The CLI also rejects a serialized JSON report exceeding 16 MiB including its
final newline, before writing any table to stdout. Serialization allocation is
bounded by the hard input/cell/row limits. Budget rejection exits 4. Other I/O
errors exit 1. Core callers receive a bounded table and are responsible for
applying an appropriate output serialization budget themselves.

<a id="output"></a>

## 三、Output

JSON output adds `table` to the usual report fields. It contains `format`,
`encoding`, `row_count`, `column_count` and `rows` (array of string arrays).
Explicit separator overrides and non-default encodings also report the actual
`delimiter`. Input parsing/security failures have `table: null`. A CLI serialization
budget error uses the existing general error envelope without a table field.
`outputs` remains empty; no files are written. Existing schema/report fields
are unchanged for default extraction. The explicit encoding and delimiter
options apply to CLI extraction. Existing conversion and MCP routes use their
original UTF-8 dialect.

Text output has a summary followed by one JSON-escaped array per record, so
terminal control bytes in data are escaped. Use `--json` for automation. A
stdout I/O failure may still interrupt output and is reported on stderr as
usual; all-or-error validation does not promise atomic writes to stdout.

Tests cover quoting, multiline Unicode, BOM, ragged/empty rows, dialect choice,
malformed syntax and encoding, row/column/field limits, input budget, traversal,
Unix symlinks/FIFO rejection, no output-file changes, safe text output, and
serialized JSON budget rejection. Native Windows behavior remains subject to
Windows CI verification.
