# Experimental extraction supervisor

Separate unpublished workspace, not registered in the FileForge CLI or core. Only use original synthetic fixtures. `Mode::Strict` **always returns `SandboxUnavailable`** before spawning; no Linux sandbox backend has passed the ADR-0002 gates. macOS and Windows experimental execution explicitly returns `UnsupportedPlatform` pending native implementation and validation.

This is a Linux lifecycle/IPC prototype, **not OS isolation**. It does not establish a filesystem/network sandbox, hard parser memory limit, global machine memory budget, descriptor allowlist, descendant containment, parent-death cleanup, or output transaction. No user document should be processed with it. Environment scrubbing is not a substitute for these controls. Only the direct child is killed/reaped; a hostile descendant can escape, survive, or hold pipes open. EOF waits remain deadline-bound, but kernel spawn/reap I/O can delay return. Strict must remain unavailable until a real launcher proves all required capabilities.

The library spawns its own current executable at a single fixed worker argument, without a shell, PATH search, or caller-provided executable/path. A host must dispatch that argument to a worker before its normal entry path. The included worker binary is worker-only, not a conversion command; `mock-host` hosts deliberately adversarial synthetic protocol scenarios for tests. No external tool is launched by the supervisor. Ambient inheritable descriptors are **not** proven closed. Invocation from arbitrary host binaries is unsupported.

Protocol: exactly one 9-byte header (`FFE1`, one type/status byte, big-endian u32 length), payload, then EOF. Request types 1/2 mean DOCX/PDF. Responses: 0 UTF-8 Markdown, 1 malformed, 2 needs OCR, 3 output limit. Error responses require empty payload. Input limit is 8 MiB, Markdown 4 MiB, stderr 16 KiB. Request frames reject trailing bytes. Parent checks exit success, framing, UTF-8, lengths and trailing output before returning a result; no partial result or file is published. AnyDoc allocations happen before its output-size check, so peak parser memory remains unbounded here.

Nonblocking pipes concurrently write input and drain bounded stdout/stderr without detached threads. Cancellation and deadlines are checked every tick, including on an endlessly writing worker or blocked stdin. Failure terminates and waits for the directly owned child before releasing admission; cleanup failures are distinct. Cancellation observed before result validation wins. A supervisor admits 1–4 tasks; clones share the limit and excess work fails `Busy` rather than creating an unbounded queue. Separate instances do not share a limit. Deadline begins at run/admission, excludes caller snapshot acquisition and publication, and is not an absolute wall-clock guarantee over kernel operations.

Run from the repository root (this separate workspace is not covered by root workspace checks):

```sh
cargo fmt --manifest-path experiments/extraction-supervisor/Cargo.toml --check
cargo clippy --manifest-path experiments/extraction-supervisor/Cargo.toml --locked --all-targets -- -D warnings
cargo test --manifest-path experiments/extraction-supervisor/Cargo.toml --locked
```

The dedicated `extraction-supervisor-linux` job in [Rust CI](../../.github/workflows/ci.yml) runs these checks on `ubuntu-latest` with a 15-minute job timeout. It uses the committed original PDF fixture and does not require Python or fixture generation at runtime. This job validates Linux experimental lifecycle/protocol behavior only, not a strict sandbox, production extraction support, or Windows/macOS compatibility. A configured job is not evidence of a successful remote run.

Tests cover strict fail-closed, malformed/oversized requests, malformed/truncated/non-UTF8/extra responses, success, crash, stdout/stderr flood, blocked input, deadline, cancellation, environment removal, direct-child reaping and permit reuse/concurrency. They do not validate the missing security boundaries above. The production release gates in ADR-0002 remain open.

The integration runner has an independent five-second watchdog with bounded nonblocking output capture and process-group kill/reap for the test host. A deliberately stuck host verifies that watchdog. This test-only group cleanup is not a production containment guarantee. The real worker implementation is also exercised through the supervisor using the original generated `sample.pdf` fixture (`MARKER_PDF_731`) and malformed DOCX bytes; the PDF comes from `../anydoc-rust/create_fixtures.py`. `Error::Cleanup` explicitly means termination/reaping could not be confirmed; the drop guard is best effort and does not prove cleanup succeeded.
