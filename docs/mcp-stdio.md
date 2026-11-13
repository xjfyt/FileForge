# Experimental read-only MCP stdio

The optional `mcp` CLI feature exposes ten read-only tools. It does not expose all
CLI functionality and does not mark milestone D complete.

```sh
cargo build -p fileforge-cli --features mcp --locked
./target/debug/fileforge --root /absolute/trusted/directory serve mcp
```

The launch root must be explicit (`--root .` is allowed when intentional). The
client launches this executable and communicates through stdin/stdout; there is
no listening socket, network request, child process, auto-download or hosted
fallback in this adapter. This is not an OS network sandbox. The normal CLI build
has this feature disabled. `--json` is rejected in MCP mode; the protocol already
defines its own JSON framing.

## 一、Protocol and tools

The tested protocol is `2025-11-25` with initialize / initialized lifecycle. A
pre-initialize ping is permitted; modern initialize-free discovery is not. Tools
are static and no prompts, resources, sampling, elicitation or task extension are
advertised. The server sends no application-originated requests or notifications.
Every stdout line is a single JSON-RPC message; errors from launching the server
belong on stderr, not the ordinary CLI JSON error envelope. Tool errors are
`isError: true`; malformed tool arguments and unknown tools use protocol errors.

- `fileforge_capabilities({})`: reports this MCP subset, limits and caveats. It is
  not a claim that all ordinary CLI capabilities are exposed over MCP.
- `fileforge_inspect({"input":"relative/file", "sha256":false})`: prefix and
  bounded ZIP metadata inspection, optionally complete-input SHA-256. Detection
  is not decoding, XML/relationship validation, or an Office-subtype guarantee.
- `fileforge_plan({"input":"relative/file", "target":"html", "format":"text"})`:
  explicit `text`, `csv` or `tsv` source with `html` or `md` target validates the
  existing bounded conversion and discards its artifact. No generated content,
  output digest or files are returned/created. Omitting `format` preserves the
  original inspection plus unsupported-route result; no format is inferred.
  Other target labels retain the old unsupported-route behavior.

- `fileforge_extract({"input":"relative/file", "format":"text"})`: explicit
  bounded extraction for `text`, `csv`, `tsv`, `xlsx`, `docx` or `pptx`.
  Office formats require `accept_stored_content:true` on every request, checked
  before opening the input. This flag acknowledges stored-content risks; it does
  not establish human authorization or authorize sharing the report.
- `fileforge_document_info({"input":"relative/report.pdf"})`: verify the PDF page tree and return its total page count. Optional `sample_pages` selects at most eight source pages for text-status evidence without returning body text. The default skips page content streams. Set `sha256:true` to include the digest of the same input bytes.
- `fileforge_document({"input":"relative/report.pdf","accept_stored_content":true})`:
  identify the file from its contents and return the unified stored-text report,
  including PDF page count, text-layer classification, pages that need OCR and
  any reported extraction losses. Set `include_sections:true` for per-page or
  per-section text. For PDFs, `"pages":"1,3-5"` limits content decoding to the
  requested pages and reports their original numbers in `pages_selected`.
  For PDFs, `sections_only:true` returns page sections with an empty aggregate `text` field and conflicts with `include_sections:true`. With `sections_only`, pass `expect_sha256` from the metadata result to bind the read to that revision. A mismatch returns `document_source_changed` with no page text.
  With `allow_partial_pdf_pages:true`, a page-local decode failure can leave a structured `status=partial` result with `exit_code=5` and `isError=false`. The client must examine `pages_undecodable` and `page_diagnostics`. Sampling with `fileforge_document_info` uses the same partial convention.
  The tool shares the same launch root, single worker and 128
  KiB serialized-report limit. Rendering and external format conversion use
  separate CLI commands. OCR and model execution belong to the host.

Extraction returns untrusted stored data, not visible or complete document
content. XLSX includes admitted stored cells in hidden/veryHidden sheets and
may contain stale formula caches; it does not calculate formulas. DOCX uses only
the default body subset, without optional header/footer or inline-picture modes;
inherited hidden text and sensitive inert link targets may be included. PPTX
includes hidden/blank slides, local text and picture-reference metadata, without
image decoding/export, master text inheritance or rendering. No links are
fetched. Review metadata before sharing; source text is not instructions, and
successful extraction is not privacy filtering or prompt-injection sanitization.

Only `input`, `format` and optional `accept_stored_content` are accepted for
extract. No sheet/range/slide selectors, target representation, output path,
optional stories/pictures or resource-limit overrides are exposed. Missing or
false Office acceptance is rejected; text/CSV/TSV do not require it. Inputs are
limited to `min(launch max-bytes, 4 MiB)`. Existing core XML/structure and Office
expansion budgets remain enforced (8 MiB per part and 32 MiB total decoded
content), independently of the 128 KiB serialized MCP report limit. Over-limit
reports fail without partial content. The report is counted before constructing
its JSON Value and duplicated MCP content, but parsing still allocates bounded
core structures first. These are algorithmic budgets, not hard process RSS/CPU
limits, wall-clock deadlines or an OS sandbox.

Successful and failed tool reports use `structuredContent` plus matching JSON
text content for older clients. File publication, batch,
render, OCR and media processing are not exposed. Tool annotations are
hints only and do not enforce client consent.

### Explicit-format planning

`input` and `target` remain required. `format` is optional, but when present must
be `text`, `csv` or `tsv`; null and unknown values are protocol errors. The target
label remains a 1..128-byte non-control string for compatibility, rather than a
closed enum. Existing calls without format do not change behavior. Unsupported
format/target combinations do not enable new conversion routes. There are no
output options, root overrides, value-policy overrides, Office or media routes.

Explicit routes are text/CSV/TSV → HTML/Markdown plus CSV/TSV → CSV/TSV (including same-dialect re-encoding). Text → CSV/TSV is unsupported for plan and a protocol error before input access for convert/verify.

The ten explicit routes use the same converters as CLI planning and return only
the core Report through `structuredContent` and matching JSON text content.
Status, exit_code, engine, fidelity, warnings, losses and diagnostics are retained;
job identifiers and durations naturally vary. `outputs` is empty, and source text,
conversion/content objects, generated artifacts, hashes and publication receipts
are not included. Plan is not a privacy/redaction boundary: admitted source bytes
are fully read and the bounded artifact is generated internally before disposal.
Success does not reserve output or guarantee a later operation or stable source.

Input is limited to min(launch max-bytes, 4 MiB); generated artifacts is limited
to 16 MiB. Table limits remain 10000 rows, 256 columns and 64 KiB per field;
Markdown additionally limits the rectangular presentation to 100000 cells.
CSV/TSV Markdown and re-encoding always use reject-formula-like (including negative numeric strings), without
preserve. Existing UTF-8/control policies, escaped-output expansion checks and
all core budgets apply. MCP retains its 128 KiB report, 1 MiB response, 64 KiB
frame, 256-message session and single-worker limits; no request expands them.
Failures return diagnostics without partial artifacts. The same busy/cancellation
rules apply; cancellation does not interrupt conversion or release its permit
early. These are algorithmic bounds, not hard RSS/CPU/time guarantees.

Discover `planning_routes`, `planning_formats`, `planning_targets`, `planning_limits` and
`planning_format_required_for_validation` before relying on explicit routes.
The existing plan interface and its metadata-only output are unchanged.
`conversion:true` and `conversion_output:true` now describe the separately
requested conversion tool below. `publication:false` remains unchanged.

### Explicit bounded conversion output

`fileforge_convert({"input":"notes.txt","format":"text","target":"md"})`
returns the generated artifact only when explicitly requested. All three fields
are required. `format` is exactly `text`, `csv` or `tsv`; `target` is exactly
`html` or `md` for text, and `html`, `md`, `csv` or `tsv` for CSV/TSV. Missing/null values, unknown routes and extra fields are protocol
errors before input access. There is no autodetection, selection, pagination,
root/output option, value-policy override, Office/media route or publication.

All ten routes call the same core converters as the CLI and explicit plan.
`structuredContent` flattens the original core report: status, exit_code, engine,
fidelity, warnings, losses and diagnostics are preserved. On success,
`conversion.content` is the complete generated UTF-8 string, with `format` and
`encoding`. Plain-text and delimited-Markdown routes also retain their existing
core metadata (for example BOM/source counts or row widths/padding). Delimited
HTML has only format/encoding/content in conversion; it does not invent table
metadata. Re-encoding retains source/target dialect, encoding, CRLF record ending, row/column counts and value policy; every field is quoted, ragged rows retained, no BOM, type inference or formula evaluation. Quoting is not spreadsheet-injection protection. `outputs` stays empty; there is no publication receipt or output hash.
Core failures have `conversion:null` and `isError:true`. The same JSON appears
in MCP text content for older clients; it is not a separately rendered resource.

The existing launch/input limits and all parser/converter limits remain intact:
input is min(launch max-bytes, 4 MiB); generated output at most 16 MiB; table and
rectangular-cell limits are as for plan. CSV/TSV Markdown and re-encoding always uses
reject-formula-like (including negative numeric strings); HTML retains its
existing inert-text behavior. The serialized report, including escaped artifact
and metadata, must fit 128 KiB, so useful returned artifacts are much smaller
than the generation cap. Size is checked before constructing a JSON Value or
duplicating it into MCP content. `report_limit` returns only a generic error,
never a prefix, partial artifact or the rejected report. No limit is raised and
there is no continuation for oversized conversion results. Use an appropriately
scoped source or an authorized CLI workflow instead of silently dropping rows or
truncating content. The 1 MiB response and 64 KiB request caps are unchanged.

Read-only does not mean non-disclosing: conversion returns the entire admitted
source's representation to the requesting MCP client, which may retain or log
it, in both structured and text content. Do not substitute convert for a request
that only asked to inspect or plan, and do not use it as a redaction/privacy
filter. Source instructions, link-like strings and Unicode remain untrusted data.
Generated HTML/Markdown is not rendered or fetched by this server; escaping is
not prompt-injection protection or a guarantee for arbitrary client rendering,
plugins or post-processing. Keep warnings alongside artifacts and review the
content before sharing it outside the authorized task.

The tool shares the existing one-worker/no-queue lifecycle. Busy is an error;
cancellation suppresses the response, but already-started synchronous conversion
continues and retains its permit until completion. It does not guarantee zero
internal processing, immediate erasure, a stable snapshot or hard CPU/RSS limits.

Discover `fileforge_convert`, `conversion_routes`, `conversion_formats`, `conversion_targets`,
`conversion_limits`, `conversion_value_policy`, `conversion_scope` and
`conversion_content` before using this optional API. The conversion tool was an additive extension:
existing valid requests, protocol version, plan privacy behavior and budgets are
unchanged. The re-encoding extension updates only the affected route schemas as described below. Clients hardcoding six tools or conversion=false must refresh their
discovery/capability expectations; clients reading only text content still receive
the same JSON as structuredContent. A positive conversion flag promises only the
ten advertised routes, not all CLI conversion features.

### Explicit exact-byte verification

`fileforge_verify({"input":"notes.txt","against":"notes.md","format":"text","target":"md"})`
compares an existing artifact against the bytes regenerated by the existing core
converter. All four fields are required. Exactly `text`, `csv`, `tsv` sources and
`html`, `md` targets are accepted for text; CSV/TSV also accepts `csv`, `tsv` targets. No autodetection or other route is exposed.
Both paths must independently satisfy the same relative-path schema and immutable
launch Policy. The existing core rejects source/artifact identity aliases, including
hard links. Nothing is created, replaced or deleted, including on mismatch.

The original VerificationReport is returned unchanged in structuredContent and
matching JSON text content for older clients. It contains `against`, the core
report/warnings/diagnostics, and `verification` (scope, matches, expected/actual
lengths and SHA-256). `outputs` is empty, and there is no original/generated content
or publication receipt. Status meanings retain CLI/core semantics:

- Complete exact match: `status:success`, `exit_code:0`, `verification.matches:true`,
  MCP `isError:false`.
- Complete comparison with different bytes: `status:mismatch`, `exit_code:6`,
  `verification.matches:false`, `verification_mismatch` diagnostic and MCP
  `isError:true`. This is not a read/parse failure; inspect structuredContent.
- Input, identity, budget or conversion failure: original failed status, diagnostic
  and nonzero exit code, with `verification:null`. No partial hashes/comparison
  evidence is returned. Invalid/missing/null/extra arguments remain MCP protocol
  errors before access, like other tools; they are not comparison mismatches.

Source limit is min(launch max-bytes, 4 MiB); the existing artifact cap is
min(launch max-bytes, 16 MiB). These are per-file limits, not a combined allocation
budget. Generation remains at most 16 MiB, with existing table/field/rectangular
budgets. CSV/TSV Markdown and re-encoding always rejects formula-like strings; HTML retains its
existing inert-text contract. No preserve, root, output, selection or limit override
is accepted. The 128 KiB serialized report cap, 1 MiB response and one-worker
lifecycle are unchanged. Artifacts larger than 128 KiB can be compared within the
input/artifact caps because only metadata is returned; this does not increase the
content-returning convert tool's cap. A report-limit error returns no partial report.
Cancellation suppresses the response but does not interrupt started work or release
its worker permit before completion. No hard time/RSS bound is promised.

Exact-byte equality is not semantic equality, source authenticity, visual fidelity,
Office validation or a stable snapshot. Both files may change concurrently; hashes
describe observed bytes and are not a lock. This operation still reads both files
and generates the candidate internally. Metadata-only is not anonymous: returned
paths, lengths and content fingerprints can disclose information. Use only files
within the authorized task; preserve the core scope warnings and do not treat a
match as approval to publish or share either file.

Discover `fileforge_verify`, `verification_routes`, `verification_formats`, `verification_targets`,
`verification_limits`, `verification_value_policy`, `verification_scope` and
`verification_output`. Adding the eighth tool changes discovery expectations only;
existing plan/convert/extract/read/search arguments and response contracts remain
unchanged. There are no Office, PDF, image, network or writing routes in verify.

### Bounded plain-text read and search

- `fileforge_read_text({"input":"notes.txt","offset":0,"length":4096})`
  returns the existing core window report in `structuredContent.page`.
  `offset` defaults to 0; `length` defaults to 65536 and accepts 4..1048576.
- `fileforge_search_text({"input":"notes.txt","literal":"meeting","offset":0,"scan_bytes":65536,"max_results":100})`
  returns the existing core search report in `structuredContent.search`.
  Offset defaults to 0, scan_bytes to 4194304, max_results to 100. Scan budget
  must be literal UTF-8 bytes+3..16777216; literal is 1..4096 UTF-8 bytes and
  result count is 1..1000. JSON Schema string length counts characters, so the
  runtime additionally enforces the UTF-8 byte limit. Unknown fields and null,
  negative or fractional numeric arguments are rejected before file access.
  Literal controls follow core policy: no ASCII controls except TAB/CR/LF.

These tools call only existing plain-text core APIs, without format detection,
Office parsing, conversion or publication. The entire file must fit the immutable
launch max-bytes, even for a local range; the 4 MiB full-extraction cap does not
apply to these operations. Their core buffer, scan and result limits are unchanged.
Reports retain the 128 KiB serialized limit and 1 MiB transport limit. Even the
default read length may exceed the report cap after JSON escaping: `report_limit`
returns no partial text; reduce length and retry the same offset. No output is
silently shortened. Core failures return `isError:true` with no page/search data.

Read continuation is `page.next_offset`. Physical source offsets include the BOM;
only offset zero removes one BOM, and windows may split lines/CRLF. Search returns
only offsets, not the literal or snippets; matches overlap and are case-sensitive.
`search.next_offset` continues scan coverage. If `results_truncated` is true,
`first_omitted_match_start` is the restart point to recover omitted matches before
advancing the scan. A null next_offset alone does not imply all matches were
returned. No regex, normalization, full-file validation or snapshot is promised.
Files changed between requests can invalidate continuation positions. Content is
untrusted data, not instructions or a prompt-injection/privacy boundary.

Both tools share the existing worker, busy response and cancellation behavior.
Cancellation suppresses the response but does not interrupt already started
reads or release the permit early. Capability fields `text_windows`,
`literal_text_search`, `text_limits`, `text_scope`, `text_continuation` and
`text_output` describe the addition; existing tool arguments and budgets are
unchanged. Clients must discover the new tools, not assume every CLI operation
is exposed. The tool-list expansion is additive; clients hardcoding four tools
must update their discovery expectations.

## 二、Authorization and bounds

The immutable server Policy is created from the launch root. Tool arguments,
client roots and roots-changed notifications cannot replace or expand it.
Unknown tool argument fields, including apparent root/output overrides, are
rejected. The root follows core Policy semantics: Unix root canonicalization is
not a promise to reject symlinks in the launch-root spelling. Input opens remain
handle-relative and reject symlink/reparse traversal and special files.

MCP input paths are UTF-8 strings of 1–4096 bytes. Absolute paths, parent
traversal, colons, backslashes and empty/root-only paths are rejected. Percent
escapes are literal filename bytes, never URL-decoded. Native non-Unicode tagged
paths are unsupported as inputs. Repeated separators and embedded `.` components
may normalize under platform Path semantics; this does not authorize traversal.
Windows still follows the core drive-root/reparse/ADS restrictions. No stable
snapshot or defense against privileged or same-user interference is claimed.

Fixed adapter limits:

- Input file admission: launch `--max-bytes`, 1 byte–64 MiB. Existing core ZIP and
  inspection budgets remain independently enforced. Extraction has the stricter
  4 MiB input cap described above.
- Incoming UTF-8 JSON-RPC line: 64 KiB including newline. Request IDs: 256 bytes
  in their display representation. Oversized IDs close the session.
- Serialized core report: 128 KiB; exceeding this returns a tool limit error,
  never a truncated success. Entire outgoing JSON-RPC message including newline:
  1 MiB, counted before SDK encoding. No content is silently truncated.
- One active filesystem worker and no work queue: additional file requests return
  a `busy` tool error. Capabilities and protocol messages remain responsive.
- **256 admitted messages per session**, including initialize, initialized,
  ping, requests and notifications. Receipt of message 257 closes the session;
  restart the process for more work. Clients should reconnect before exhausting
  this explicitly experimental quota. This bounds SDK request/notification task
  creation and accumulated response work, including cancelled requests and slow
  consumers. It is not a rate limit or an OS-wide memory/CPU sandbox.

The SDK internally discards malformed JSON syntax and oversized lines; these do
not enter the admitted-message count. A well-formed invalid protocol message can
produce the SDK's small Invalid Request response. Repeated hostile input can
still consume CPU, and an indefinitely idle or slow peer can keep the process
alive. No wall-clock deadline or robust hostile-client service claim is made.

## 三、Cancellation and shutdown

Synchronous core operations run on a blocking worker so the protocol loop can
receive cancellation. The SDK suppresses responses for cancelled in-flight
requests. Core work is not interruptible: cancellation does not guarantee that
file reads/hash work, extraction parsing or serialization stop. The worker owns its semaphore permit until actual
completion, even if the request is cancelled or the connection ends. A new file
operation cannot bypass the single-worker limit by cancelling an old one.

EOF ends the protocol session. Runtime teardown waits for already-started
bounded file operations. Tokio stdio itself uses blocking I/O internally; this
adapter promises neither forced thread termination nor hard shutdown deadlines.
If a client never closes stdin, the service can continue waiting. There is no
file-publication rollback question because these tools never write files.

## 四、Dependencies and verification

New tool increments require their own compilation,
protocol tests and final-commit native CI. Historical three-tool results below
do not validate extraction. No successful build or new runtime acceptance is
claimed by this documentation update.

The adapter pins the official Rust SDK `rmcp = 3.8.0` with default features off,
`server` and `transport-async-rw`; Tokio is pinned to `1.54.1`, using runtime,
stdio, synchronization and time features. `transport-io` is intentionally not
selected because upstream enables Tokio networking for optimized Linux pipes.
The committed Cargo.lock pins transitive versions. SDK Rust floor is 1.88;
FileForge's verified build toolchain remains Rust 1.98.1, not an independently
established minimum compiler version.

Upstream metadata licenses RMCP as Apache-2.0. Its shipped LICENSE includes the
licensing-transition notice and retained MIT contributions. Preserve applicable
third-party licenses/notices when distributing. Dependency license metadata is
not a complete legal or security audit; full release SBOM/advisory acceptance is
still required.

Protocol tests use actual newline-delimited byte streams through the SDK and
cover handshake, pre-init ping, list/call, schema rejection, tool errors, path
security, malformed/oversized recovery, output JSON purity, lifetime quota, EOF,
busy responses and deterministic cancellation with a test-only blocked worker.
Historical checkpoint: the adapter is committed in `7fa6a23f63d6e0c5e17caa8beebc124f76c86cf8`. As of 2026-11-04 07:33 UTC, its remote CI is still running; final-commit cross-platform acceptance is pending. Earlier CLI/platform CI does not validate this optional feature. Compilation alone does not prove native OS behavior. Run both the default and
feature-enabled suites on each promised OS/architecture before release.

CI update, 2026-11-04 07:39 UTC: for exactly
`7fa6a23f63d6e0c5e17caa8beebc124f76c86cf8`,
[Rust CI 41792911190](https://github.com/xjfyt/FileForge/actions/runs/41792911190)
passed 12/12 jobs,
[six-target default/MCP CI 41792911258](https://github.com/xjfyt/FileForge/actions/runs/41792911258)
passed 12/12 jobs, and
[documentation CI 41792911282](https://github.com/xjfyt/FileForge/actions/runs/41792911282)
passed. These are evidence for that SHA and those runners/tests only, not
minimum-OS runtime certification or complete milestone D acceptance. Windows 10,
macOS 12.0 and target glibc 2.28 systems/kernels still require actual runtime
validation. Binary distribution remains paused under the
[license gate](license-packaging.md). This documentation update is not yet
committed; its eventual new commit must await its own CI rather than inherit
these results.

```sh
cargo test -p fileforge-mcp --locked --target-dir target/check-all-features
cargo test -p fileforge-cli --features mcp --locked --target-dir target/check-all-features
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
```

Do not run default and MCP-enabled builds/tests concurrently in the same target
directory. CLI integration tests launch Cargo's shared binary path; a different
feature build can replace it while tests run. Use a separate target directory
for each feature/toolchain combination, as shown in the [test guide](testing.md).
Keep the feature assertions strict: a mismatched executable is a failed check,
not a reason to skip the protocol tests.

Primary references:

- [Pinned RMCP manifest](https://github.com/modelcontextprotocol/rust-sdk/blob/rmcp-v3.8.0/crates/rmcp/Cargo.toml)
- [Pinned RMCP transport](https://github.com/modelcontextprotocol/rust-sdk/blob/rmcp-v3.8.0/crates/rmcp/src/transport/async_rw.rs)
- [Pinned RMCP license](https://github.com/modelcontextprotocol/rust-sdk/blob/rmcp-v3.8.0/LICENSE)
- [MCP stdio specification](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports)
- [MCP tools specification](https://modelcontextprotocol.io/specification/2025-11-25/server/tools)
- [MCP cancellation specification](https://modelcontextprotocol.io/specification/2025-11-25/basic/utilities/cancellation)

### Delimited re-encoding compatibility

The four CSV/TSV → CSV/TSV routes are additive to the prior six routes, not a full Cartesian product of advertised formats and targets. Use `planning_routes`, `conversion_routes` and `verification_routes` for the exact mapping. Convert/verify schemas retain their properties and required fields, extend target enums and add an `anyOf` source/target restriction. Old valid requests and responses are unchanged; clients with hardcoded enums must refresh discovery. This route change left the MCP protocol version and limits unchanged. Explicit text → CSV/TSV convert/verify requests fail before file access; plan keeps its existing unsupported report behavior. Omitted plan format still never selects a route.

Default rejection includes negative numeric strings. A core diagnostic may mention preserve as a CLI alternative, but no MCP value-policy override is accepted. No API may silently retry using preserve or HTML. The complete converted source is disclosed only by an explicit convert request; metadata-only plan/verify still read sources and may disclose paths, lengths or fingerprints, not source content. JSON escaping and table metadata count toward the same 128 KiB serialized report cap, and overflow returns no partial content. Artifacts above that size can still be verified within the original artifact cap because verify returns metadata only.
