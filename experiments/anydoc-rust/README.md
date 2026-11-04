# Isolated AnyDoc Rust POC

This is an unpublished experiment, **not a FileForge conversion engine**. It has a separate workspace/lockfile and is absent from the product dependency graph. Use only generated synthetic fixtures. See [results, security boundaries and licenses](../../docs/anydoc-rust-poc.md).

On Linux with Python 3, libseccomp.so.2 and a compatible Rust toolchain:

```sh
cd experiments/anydoc-rust
cargo build --locked
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo fmt --check
python3 create_fixtures.py
python3 run_smoke.py
```

Building fetches registry dependencies; the test runtime denies network sockets. The Python standard-library generator creates original minimal DOCX/PDF inputs, a malformed DOCX and an image-only PDF. No downloaded corpus, fonts, images or user documents are included. Generated fixtures/results and build products are ignored. The generator is intentionally minimal and does not reproduce the richer earlier Python-binding fixture suite.

The runner expects the standard local `target/debug` directory; unset `CARGO_TARGET_DIR` for these commands. Runtime assertions write `results.json`, returning nonzero if any check fails. Do not run the adapter directly on untrusted files; it does not itself install the runner's process limits or network filter.
