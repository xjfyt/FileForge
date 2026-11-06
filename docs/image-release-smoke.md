# Native image release-profile smoke

The image-feature workflow's six `native-webp-mcp` jobs build the normal release
profile, check version/capability flags, then run `scripts/smoke_image_release.py`
against that exact executable. The other feature jobs and existing test-count
guards are unchanged. This check creates only temporary ordinary images: no
archive, binary upload, release, distribution approval or gate changes.

The smoke uses the repository's 2×3 RGBA PNG fixture and Python 3.12 installed by
the existing setup-python step. It needs no Pillow or other Python packages.
It performs six successful file conversions plus one expected no-replace refusal:

- PNG → default pure-Rust lossless WebP → PNG.
- PNG → explicitly selected native lossless WebP → PNG.
- PNG → JPEG with explicit quality/sampling/white background → PNG.
- Repeating the first WebP output must return failed status with exactly one
  `output_exists` diagnostic, `not_published` and zero published bytes, without
  modifying the existing file.

Both lossless round trips preserve exact RGBA samples, including hidden RGB at
zero alpha. A small standard-library PNG reader handles only non-interlaced
RGB/RGBA8, all five PNG row filters, and the bounded tiny images used here. It is
not a general PNG parser or an input-validation/security test. The JPEG path
checks real output, dimensions, lossy-source and alpha-compositing receipts;
it does not claim JPEG sample equality or perceptual quality.

Every successful publication checks the real file's length and SHA-256 against
both receipt and conversion metadata. Linux must return exit 0 with `published`
and completed file/directory sync. Windows/macOS must return exit 1 with
`published_not_durable`, completed file sync, unconfirmed directory durability
and only its expected publication diagnostic. An arbitrary exit 1, unknown
outcome or unsupported filesystem cannot pass.

Temporary roots use the host's default temp directory, resolved to a canonical
path (including macOS `/var` aliases). The root must already meet the product's
supported-filesystem and permissions contract. A refusal fails the check; no
fallback, skip or safety-policy adjustment is made. Temp outputs are cleaned up.
No minimum-OS, crash recovery, disk persistence, hostile-input coverage or hard
resource-bound guarantee follows from this smoke. Other-platform results require
actual native CI execution; unit tests with simulated receipts are not that proof.

For a local build, run `python scripts/smoke_image_release.py --binary /path/to/fileforge` with a full-image binary on a supported native environment.
The workflow runs `test_smoke_image_release.py` before building, in addition to
the existing capability-check tests.
