# Attempt 2026-12-23-claude-opus-d62c7a

- Branch: `attempt/2026-12-23-claude-opus-d62c7a`
- Baseline: `84cdfb27f7b3`
- Agent: claude-opus (exit 0)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `945629ff-c90b-4cd8-b5f3-67f3df955d12`
- Agent time: 560s
- Tokens: in 94, cache read 3,879,950, cache write 100,280, out 28,645
- Cost, imputed API-equivalent, not billed (subscription plans): $2.1515 (reported by CLI)
- Outcome: eval_failed
- Finished: 2026-12-23T02:08:11+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 6.713% static LOC proxy (ours 29903 + shim 6609 vs legacy 507358 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Map checksum: the checksum a map is known by (Com_BlockChecksum, md4.c) answered by rust/vfs; md4.c leaves the product

Behavior: Collision and visibility (5.2) / pk3 lookup (5.1): the MD4-folded checksum CM_LoadMap reports for a map (sv_mapChecksum, client gamestate check); the last C caller of qcommon/md4.c

The top-cost functions (huffman, COM_ParseExt, VM_CallInterpreted, R_AddWorldSurface) already go through Rust; what is left is the entangled renderer backend (GL state, cutover only) or CL_CgameSystemCalls (client host 7.2, a wide seam). md4.c is a whole C file still linked only because cm_rust.c checksums the BSP on load; rust/vfs already has the same folded MD4 for pk3 checksums (words only). Extending it to byte lengths and pointing cm_rust.c at it retires a whole file with a one-pointer seam (bytes in, u32 out), near zero validation risk. Instruction cost: MD4 over the map file once per map load (a few MB), small against per-frame costs.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.05% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** The map checksum: CM_LoadMap returns it, the server publishes it as sv_mapChecksum and the client checks the gamestate's map against it. A wrong value would refuse or flag maps; values are equal to C on every map of the packs.

**Which C structures were not carried over, and what replaced them?** The struct mdfour with its static global pointer m, mdfour_begin/update/tail/result, copy64/copy4 and the 128-byte tail buffer are not carried over. rust/vfs/src/digest.rs is one function folding over a byte iterator with a 64-byte block and a u32 length; the word checksum used for pk3s is now the same function over the words' bytes.

**Which quirks were kept, and which test covers each?** An empty buffer mixes its only padding block twice (C calls mdfour_tail twice); the bit length is kept in 32 bits (totalN is uint32_t), the high length word always zero; the digest is folded by XOR of the four little-endian words. Covered by harness/checks/map-checksum (length 0 line, fault 3) and rust/vfs digest tests (empty digest constant). Intentional difference: a negative length counts as none, where C would memcpy a negative size; CM_LoadMap never passes one.

**Which C files left the product build?** engine/code/qcommon/md4.c (whole file) left the product build: removed from COMMON_SOURCES, listed in binder/retired.toml. Source stays as the reference (cm_load.c in the all-C build, and the checks).

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 22.9 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 23.7 |
| artifact-guardrails | pass | 0 | 0.5 |
| corpus | pass | 0 | 216.6 |
| checks | fail | 1 | 15.4 |
