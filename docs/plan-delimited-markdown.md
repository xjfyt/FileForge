# Read-only CSV/TSV Markdown planning

`fileforge --root ./inputs --json plan table.bin --format csv --to md`

`plan` now validates the existing explicit CSV/TSV → Markdown route, in addition
to CSV/TSV → HTML. Use `--format tsv` for tab-separated input. File extensions do
not select a dialect. Explicit [plain-text HTML/Markdown planning](plan-plain-text.md)
is also available. Spreadsheet, archive, PDF and other planning routes are not
added by these changes.

Markdown planning calls the same bounded converter as `convert --format csv|tsv
--to md` with its default reject-formula-like policy. It validates the entire
input and generated Markdown budget, then discards the generated content. The
report includes status, diagnostics, warnings and fidelity, but no source cells,
converted Markdown, conversion metadata, output digest or files. `outputs` stays
empty. The original input is unchanged. No output destination is opened.

The default policy rejects formula-like strings, including negative numeric
text. `plan` does not accept `--value-policy preserve`; success is evidence only
for the default route, not every possible conversion option. An existing input
can change after planning, so a successful plan is not a reservation, snapshot,
or guarantee that a later conversion or file publication will succeed.

Existing limits remain: input at most 4 MiB (also bounded by `--max-bytes`),
10,000 rows, 256 columns, 64 KiB per field, 100,000 rectangular output cells and
16 MiB Markdown. Ragged rows are padded; warnings retain this lossy-presentation
qualification. Source strings remain untrusted, not prompt-injection sanitized.
Planning reads the whole admitted source, so it is not a privacy/redaction
boundary. It does not check destination filesystem compatibility or alter the
atomic-output policy. Conversion and planning share failures and exit codes for
parsing, default value policy and these budgets.
