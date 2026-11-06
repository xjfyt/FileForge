# Read-only plain-text planning

`fileforge --root ./inputs --json plan notes.bin --format text --to html`

Use `--to md` for Markdown. An explicit `--format text` is required; neither
extensions nor prefix detection select this route. Other targets for explicit plain-text planning remain unsupported. CLI also
supports explicit CSV/TSV → HTML/Markdown and CSV/TSV → CSV/TSV; see
[delimited Markdown planning](plan-delimited-markdown.md) and
[delimited re-encoding planning](delimited-conversion.md#cli-只读重编码规划).
MCP planning supports the same ten explicit routes; text → CSV/TSV remains unsupported. See the [MCP contract](mcp-stdio.md#delimited-re-encoding-compatibility).

Planning calls the same bounded plain-text converter as `convert`, validates
its generated artifact, then discards it. JSON includes only the existing report
metadata, warnings and diagnostics, not the source text, generated artifact,
conversion object or output digest. `outputs` remains empty. Text-mode output is
only a planning summary. No output destination is opened, no file is created or
changed, and the command does not accept output-publication options.

Existing UTF-8, control-character and budget rules apply: complete valid UTF-8;
at most one initial BOM removed; ASCII controls except TAB/CR/LF rejected;
source limited to 4 MiB and the caller's `--max-bytes`; generated output limited
to 16 MiB. HTML escaping can exceed the output limit even when the source fits.
HTML/Markdown representation warnings, including untrusted Unicode and Markdown
framing, are retained. Planning is not a privacy or redaction boundary: the full
admitted input is read, but its content is not emitted in the plan.

Success validates only the observed source bytes and route. It is not a stable
snapshot, permission grant, reservation, or guarantee of later conversion or
file publication. Atomic-output and input-root policies are unchanged.

The `plan_text` integration tests run through the existing cross-platform
`cargo test --workspace --locked` CI job; no workflow expansion is required.
Native platform execution is still necessary before claiming platform passes.
