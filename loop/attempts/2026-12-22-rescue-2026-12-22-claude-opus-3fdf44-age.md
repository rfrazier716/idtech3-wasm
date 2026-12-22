# Attempt 2026-12-22-rescue-2026-12-22-claude-opus-3fdf44-age

- Branch: `attempt/2026-12-22-rescue-2026-12-22-claude-opus-3fdf44-age`
- Baseline: `d68df4149b0e`
- Agent: claude-opus (exit 0)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `bf1d1d57-ae71-4a17-a455-3e2cf02b8b94`
- Agent time: 745s
- Tokens: in 76, cache read 2,594,785, cache write 83,084, out 15,859
- Cost, imputed API-equivalent, not billed (subscription plans): $1.5011 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-22T06:17:57+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 4.998% static LOC proxy (ours 23089 + shim 3524 vs legacy 505879 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Record door and platform culling retirement (6.9 brush models): retired.toml entries and stale docs

Behavior: Renderer (behavior 8): world visibility, remainder of fix-plan 6.9 - brush models; bookkeeping so the linker-map guardrail verifies R_AddWorldSurface and its helpers are absent from the product

Rescue of 2026-12-22-claude-opus-3fdf44, which died with no output, no task.json and no commits, so there is nothing to finish and the slice is re-picked. The parallel claim (entity culling) holds rust/render/src/{cull,lib,world}.rs, so any new rust/render module would collide on lib.rs (the claim_conflict that sank two JPEG attempts). The hot legacy entries are retired or behind the 7.2 client host / renderer cutover. 4f6c07 moved door and platform culling (tr_world.c:R_AddWorldSurface, 2.15% of baseline legacy instructions) to rust/render but never listed it in binder/retired.toml, and fix-plan 6.9, coverage.md, AGENTS.md and the tr_world_rust.c header still say C culls brush models; the door-visibility oracle is documented nowhere outside its directory. Smallest honest finish: no behavior change, low risk, touches no claimed path. Zero executed-instruction change (the code already left the product).

Oracle for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** Nothing changes for a player, guest or peer: the only code touched is a comment in tr_world_rust.c. The change is in the record of which C left the build (retired.toml, seams.toml) and in docs.

**Which C structures were not carried over, and what replaced them?** None: this attempt replaces no C. Door and platform culling (R_AddWorldSurface with the inlined R_CullSurface/R_DlightSurface/R_PshadowSurface, per-surface calls reading globals and cvars) was replaced earlier by rust/render Map::select_door (attempt 4f6c07); this attempt only records that, so check-rust-guardrails artifact verifies it against the reference linker map.

**Which quirks were kept, and which test covers each?** None added. The door quirks (one light bit, never player shadows, local eye for the face test, stamping before culling) stay covered by harness/oracles/door-visibility, rerun here: 3 maps, 68,878 lines, 0 differences, 14,570 doors.

**Which C files left the product build?** No new C left the build. Recorded as retired and verified absent by check-rust-guardrails artifact against build/reference.map of 3dc8c9b: tr_world.c R_AddWorldSurface (oracle door-visibility). Removed two 6.9 entries that failed the same check (R_MarkLeaves, R_ClusterPVS: inlined in the reference, so no symbol to compare). They are still out of the product, and a comment says why they are not listed. Also declared the three idt3_rs_jpeg_* seams that the JPEG slice exported without listing them in seams.toml.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 14.6 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 31.3 |
| corpus | pass | 0 | 425.9 |
| oracles | pass | 0 | 477.3 |
