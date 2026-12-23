# Attempt 2026-12-23-rescue-2026-12-23-claude-opus-d62c7a-gat

- Branch: `attempt/2026-12-23-rescue-2026-12-23-claude-opus-d62c7a-gat`
- Baseline: `84cdfb27f7b3`
- Agent: claude-sonnet (exit 0)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Session: `c8e1e7bb-f749-4e84-852e-c0756c81e8a1`
- Agent time: 112s
- Tokens: in 20, cache read 384,150, cache write 34,533, out 3,512
- Cost, imputed API-equivalent, not billed (subscription plans): $0.2117 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-23T02:14:58+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 6.713% static LOC proxy (ours 29903 + shim 6609 vs legacy 507358 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Map checksum: Com_BlockChecksum (md4.c) answered by rust/vfs; md4.c leaves the product (rescue: fix check command)

Behavior: Collision and visibility (5.2) / pk3 lookup (5.1): MD4-folded map checksum reported by CM_LoadMap

Rescue of d62c7a: its work was green except the new map-checksum check, whose command lacked --dist {dist} and failed when the gate dist had no maps. Check now gets --dist and treats no maps as synthetic-only. Retires whole md4.c with a one-pointer seam; low cost, near zero validation risk.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.05% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** The map checksum CM_LoadMap returns, published as sv_mapChecksum and checked by the client against the gamestate map; equal to C on all 72 maps of the packs.

**Which C structures were not carried over, and what replaced them?** struct mdfour with static global pointer, mdfour_begin/update/tail/result, copy64/copy4 and the 128-byte tail buffer are gone; replaced by one function in rust/vfs/src/digest.rs folding over a byte iterator with a 64-byte block and u32 length, shared with the pk3 word checksum.

**Which quirks were kept, and which test covers each?** Empty buffer mixes its padding block twice; bit length kept in 32 bits; digest folded by XOR of four LE words. Covered by map-checksum check (length 0, fault 3) and vfs digest tests. Negative length counts as none (CM_LoadMap never passes one).

**Which C files left the product build?** engine/code/qcommon/md4.c left the product build (COMMON_SOURCES, binder/retired.toml); source stays as reference.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 36.1 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 20.9 |
| artifact-guardrails | pass | 0 | 0.5 |
| corpus | pass | 0 | 216.7 |
| checks | pass | 0 | 18.2 |
