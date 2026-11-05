# zlib-rs AArch64 CRC provenance evidence

## Scope and conclusion

Technical source review, 2026-11-04. The stock-zlib origin of the three-stream
ARM CRC implementation is established as a source family, and a specific
historical implementation and its original license notices are pinned below.
**The exact stock-zlib revision selected by the zlib-rs port author is not
established.** Source similarity must not be converted into a version claim.
This is not legal advice or distribution approval. No project, source-review,
native-runtime or binary-publication gate changes.

The retained files under `docs/evidence/zlib-crc/` are review evidence only.
They are not added to `licenses/cargo-inventory.json`, `THIRD-PARTY-NOTICES.txt`
or a binary package. Retaining a notice is not a finding that it is necessary,
sufficient, or the applicable notice for every linked object.

## Downstream chain

The checksum-verified zlib-rs 0.6.8 archive identifies release commit
[`0254e072`](https://github.com/trifectatechfoundation/zlib-rs/commit/0254e07204884bfc902d6ebb68c8b703d0ea49cf).
Its `src/crc32/acle.rs` explicitly identifies stock zlib's ARMCRC32 path.
The GitHub source at that release matches the locked archive member byte-for-byte
(SHA-256 `39f76291407a81de27e666dd654538e6a2cdb69287e9a1231d893e8348cc693a`).

[PR #513](https://github.com/trifectatechfoundation/zlib-rs/pull/513) was merged
on 2026-06-08 as
[`0556a3a`](https://github.com/trifectatechfoundation/zlib-rs/commit/0556a3a907b8a7079ae488dd1b5501d2bb3a77c3),
an ancestor of the release. The PR title and diff identify the stock-zlib port.
The inspected PR body, merged discussion timeline and commit message do not name
a stock-zlib SHA or release. The timeline contains a coverage-bot report and an
empty approval review, neither of which supplies that missing source identity.
The PR's comparison with Apple zlib performance is not evidence that this code
was imported from Apple's implementation.

## Historical upstream implementation and notices

Mark Adler's [2019-02-18 UTC commit](https://github.com/madler/zlib/commit/52fc78baf216dac4e76c5eb3bd940f68e87086da)
adds the ARM CRC path with constants 3990, 800 and 0xa10d3d0c, three independent
CRC streams and the modular-combination sequence seen in the later Rust port.
This establishes a specific earlier upstream implementation, not the particular
checkout used by the Rust author in 2026.

At that exact commit:

- [crc32.c](https://github.com/madler/zlib/blob/52fc78baf216dac4e76c5eb3bd940f68e87086da/crc32.c#L1-L8)
  identifies Mark Adler's copyright, refers to zlib.h for terms, and credits
  Kadatch and Jenkins for the interleaved method. The original opening comment
  is retained [unchanged](evidence/zlib-crc/zlib-2019-crc-header.txt).
- [zlib.h](https://github.com/madler/zlib/blob/52fc78baf216dac4e76c5eb3bd940f68e87086da/zlib.h#L1-L29)
  contains the original Jean-loup Gailly and Mark Adler copyright, disclaimer,
  permission and three restrictions. Its complete opening comment is retained
  [unchanged](evidence/zlib-crc/zlib-2019-header-notice.txt). In summary, its terms
  address misrepresenting origin, marking altered source versions, and retaining
  the notice in source distributions. This summary is not a legal determination
  of how those terms apply to FileForge's planned distribution.
- Original years and the historical version string are preserved as written.
  They are not rewritten to 2026 or represented as the version embedded in
  FileForge. The zlib-rs crate's own license remains separate and unchanged.

## Why the selected revision remains unknown

The retained [main-loop excerpt](evidence/zlib-crc/zlib-2019-main-loop.txt) from
that 2019 commit is **byte-identical** to the corresponding loop in the official
[zlib 1.3.2 source](https://github.com/madler/zlib/blob/da607da739fa6047df13e66a2af6b8bec7c2a498/crc32.c).
The match is 629 bytes, SHA-256
`d24f51ac07252891ea872bd39cef95099274cfa18bffb8572623d74a0b0994f1`.
Consequently, matching this loop does not distinguish these two revisions, much
less prove which intervening revision the port author selected. This is a local
comparison of the identified loop only, not proof that the complete C files or
C/Rust implementations are equivalent.

The [evidence ledger](evidence/zlib-crc/provenance.json) pins the whole-source
SHA-256 and Git blob SHA-1, exact one-based inclusive excerpt ranges, excerpt
SHA-256, package/archive identity and the comparison source. The imported-revision
field deliberately remains null and its established flag remains false.

## Reproduction and next evidence

Fetch only the immutable source URLs in the ledger, decode their original bytes,
verify the Git blob SHA-1 and SHA-256, and compare the recorded source ranges with
the retained files. Git blob hashing includes the `blob LENGTH` prefix and its
NUL delimiter. No upstream code needs to be compiled or executed. Also compare
the recorded main loop with the pinned 1.3.2 file; a successful match must leave
the exact-imported-revision field unresolved.

Remaining evidence would be a maintainer statement identifying the port source,
a pinned link in historical author material, or another independently verifiable
source trail. Contacting maintainers would require separate authorization and
has not been attempted. Even that identification would not establish complete
zlib-rs attribution coverage, actual linked-object coverage or permission to
publish FileForge. Other zlib-rs modules and compiler/native runtimes remain
outside this focused review.
