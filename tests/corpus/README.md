# Original synthetic black-box regression corpus

All payloads are authored in `corpus.py`. No downloaded documents, templates,
logos, fonts, personal data, Office installation, network, or third-party Python
packages are required. Generated content and test code follow the repository's
license terms. These are intentionally minimal OOXML packages, not claims of
Word/Excel producer interoperability or legally reviewed third-party samples.

## Run from a fresh checkout

Requires Python 3.9+ and the repository's Rust toolchain. From the repository root:

```sh
cargo build --workspace --locked
python3 -O -m unittest discover -s tests/corpus -p 'test_*.py'
python3 -O tests/corpus/corpus.py --binary target/debug/fileforge --report corpus-report.json
```

On Windows use `python` and `target/debug/fileforge.exe`; the runner uses `pathlib`,
argument arrays (no shell), UTF-8 JSON, and temporary directories. Run the same
commands on native Linux, macOS, and Windows. A Linux pass does not establish
Windows path safety or macOS compatibility. The `regression-corpus` job in
`.github/workflows/ci.yml` runs this matrix with stable Rust, Python 3.12, a
15-minute job deadline, three-minute test-step deadlines, and 15-second process
deadlines. Per-platform JSON reports are uploaded when present. Configuration
is not evidence that remote CI passed; verify the jobs on the final commit.
Do not commit generated reports or fixtures. `--report` intentionally writes the
requested report path, replacing an existing report if supplied.

To inspect or reuse the complete corpus and machine-readable expectation manifest:

```sh
python3 tests/corpus/corpus.py --generate /tmp/fileforge-original-corpus
```

The destination must be empty or absent. It is never implicitly cleaned or
reused. The manifest contains IDs, input SHA-256/size, CLI arguments, expected
exit codes, exact structured markers, forbidden output markers, and no-partial-
payload requirements. Expectations are handwritten rather than copied from a
successful run. ZIP timestamps, platform attributes, and ordering are fixed.
Stored ZIPs and text are byte reproducible; compressed bytes may vary across
zlib versions, but remain deterministic in the same toolchain and preserve the
same semantic expectations. Hashes in each manifest identify the actual bytes.

## Coverage and oracle

41 cases currently exercise:

- CSV/TSV: Unicode/BOM, empty/BOM-only and blank lines, CRLF and quoted CRLF,
  doubled quotes, ragged rows, trailing cells, explicit dialect, literal formulas
  and controls; malformed quotes, bare CR, NUL, invalid UTF-8, inclusive 64 KiB
  field limit, excessive fields/rows, and explicit input budget.
- DOCX: stored/deflated ZIP, Unicode, escaped XML, paragraph/tab/break/table text,
  safe Markdown, inert external hyperlinks and UTF-8 byte offsets; unsupported
  drawings, missing relationships, malformed XML, and external-entity DTD refusal.
- XLSX: stored/deflated ZIP, sparse maximum coordinates, Unicode rich inline/shared
  strings, empty strings, booleans/errors, literal numeric spelling, missing and
  present formula caches, shared/array metadata, selected outside-anchor context,
  hidden sheets, merge metadata preserving stored values, custom number-format
  declarations, exact sheet selection and validation of unselected sheets;
  malformed numbers/missing anchors and unsupported data-table formulas.
- Hostile containers: traversal/absolute entry names, payload CRC mismatch,
  truncated ZIP, and a tiny deflated input declaring an oversized XML member.
  The last generates only about 8 MiB of spaces, not an unbounded ZIP bomb.

Current behavior distinguishes malformed input (2), unsupported features (3),
and security/budget rejection (4). DTD rejection is deliberately **unsupported**,
not a claimed network exploit detection. No links are opened by the harness.
The runner checks one complete UTF-8 JSON report, exit status, empty stderr,
no partial payload on failure, exact authored markers, and unchanged input/cwd
file and directory snapshots after each invocation. It runs the binary from a
fresh temporary directory; no checked-in fixtures or local data are prerequisites.
Each subprocess has a 15-second default deadline (`--timeout` changes this).
Output is captured for validation, not streamed into a separately enforced memory
budget; use only the trusted FileForge binary, not arbitrary hostile executables.
It does not prove absence of writes outside the temporary tree or network I/O.

Run reports identify OS/Python, the SHA-256 of the exact tested executable, and
manifest digest. A binary hash is not proof that an executable matches a source
commit: build and run after final integration, recording the commit externally.
The harness's own tests include deterministic generation, overwrite refusal,
wrong-exit/JSON/value/type/stderr negative controls, partial-payload rejection,
filesystem-mutation rejection even with malformed output, and simulated timeout. Production checks use explicit exceptions and remain
active under `python -O`.

This complements Rust unit/integration tests; it is not fuzzing, a complete
budget-boundary suite, full OOXML validation, a rendering/visual-quality oracle,
a performance benchmark, or conversion testing. Conversion is not implemented.

## Private corpus comparison with Pandoc

`pandoc_compat.py` uses Python 3.11+, a pinned Pandoc executable, an explicit
FileForge executable with built-in document conversion, and an operator-supplied folder.
With `pdf-render-native` or `pptx-render-native`, it also checks one rasterized
page per PDF or PPTX. It starts no Office application. Each invocation runs in
a private temporary directory and the Pandoc oracle uses `--sandbox`.

```sh
python -B -X utf8 tests/corpus/pandoc_compat.py --corpus <directory> --fileforge <worker> --pandoc <oracle> --report <new-local-json-file>
```

Select `--baseline-only` to run the oracle and the existing read/render controls
with an older FileForge. `--baseline-fileforge` compares those controls on the
same samples against a second worker with the same native render features.
The report records executable identity hashes, randomized
case IDs, source integrity, output-package validity, receipt/manifest and digests,
then compares Pandoc AST, normalized text, selected structure counts, and Word
media counts. The report omits source names, raw documents, and converter stderr.
The harness requires the selected binary to advertise every native conversion
route exercised by the supplied corpus. `assessment.exact_ast_parity` records
whether all valid oracle outputs had an exact candidate AST match. It is null
for baseline-only or read/render-only runs. Text/AST differences and converter
rejections are observations for review. Source mutation, verification failures
in a conversion or control, and rejected jobs that publish an output directory
cause a nonzero harness exit. The raster controls validate PNG headers and
publication. Visual quality and source-asset behavior need separate fixture or
manual checks. Keep results outside version control.
