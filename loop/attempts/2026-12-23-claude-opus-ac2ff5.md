# Attempt 2026-12-23-claude-opus-ac2ff5

- Branch: `attempt/2026-12-23-claude-opus-ac2ff5`
- Baseline: `39f90f4a7afd`
- Agent: claude-opus (exit 0)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `10c89252-2f6d-48fc-86b6-adcb49794255`
- Agent time: 445s
- Tokens: in 88, cache read 3,822,821, cache write 117,584, out 38,435
- Cost, imputed API-equivalent, not billed (subscription plans): $2.4743 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-23T02:37:00+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 6.835% static LOC proxy (ours 30458 + shim 6772 vs legacy 507464 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Snapshot selection: which entities each client's snapshot holds (SV_AddEntitiesVisibleFromPoint, sv_snapshot.c) answered by the new rust/server crate

Behavior: 7.1 Server host: snapshot selection (visibility); first slice of the server crate

Renderer slices outside the cutover are nearly exhausted and the top-cost functions (huffman, COM_ParseExt, VM loop, R_AddWorldSurface) already go through Rust. Order says the server host (#7) is next; snapshot selection is its narrowest piece: a pure query over linked-entity footprints, the PVS and area connectivity, all already answered by rust/collision (the planned server -> collision edge). Instruction cost is small (per client per snapshot loop over entities), validation risk moderate: corpus sessions S2-S5 (bot matches, CTF, lifecycle) observe entities and packets every tick.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.1% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** Which entities each client (player, spectator, bot) receives in its snapshots and its area mask (what doors hide); unchanged.

**Which C structures were not carried over, and what replaced them?** sv.snapshotCounter/svEntity_t.snapshotCounter (the double-add guard mutated into server state), snapshotEntityNumbers_t building by recursion with qsort and the int-wise areabits inversion are not carried over: server::Picker keeps a seen set and pick list it reuses, recursion is a walk over an Entity slice decoded once from svFlags (Audience, Footprint, Portal), sorting and inversion happen in Rust; the area-bits OR moved into collision::Space::mark_joined_areas shared with CM_WriteAreaBits.

**Which quirks were kept, and which test covers each?** Overflow clusters: searched from the last listed cluster, hidden only when the first lit one is lastCluster, sent when none lit (unit test unlisted_range_quirk); audience filters combine and a mask with client >= 32 is an ERR_DROP (audience_filters_combine); portal range inclusive, 0 = unlimited (portal_range_is_inclusive); broadcast entities never open their portal view; past MAX_SNAPSHOT_ENTITIES picks are dropped in traversal order but a dropped portal still merges its areas (code, not unit tested); client's own entity never sent; FIXING ENT->S.NUMBER kept in C.

**Which C files left the product build?** None as whole files: SV_AddEntitiesVisibleFromPoint, SV_AddEntToSnapshot and SV_QsortEntityNumbers in sv_snapshot.c are compiled only under IDT3_C_SNAPSHOT (static functions, so not listed in retired.toml symbol checks).

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 19.0 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 20.8 |
| artifact-guardrails | pass | 0 | 0.5 |
| corpus | pass | 0 | 199.3 |
| checks | pass | 0 | 5.9 |
