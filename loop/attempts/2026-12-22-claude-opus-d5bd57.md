# Attempt 2026-12-22-claude-opus-d5bd57

- Branch: `attempt/2026-12-22-claude-opus-d5bd57`
- Baseline: `d9dda248db8f`
- Agent: claude-opus (exit 0)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `780ac30c-93c5-4c49-90ec-2493b6d8cd0b`
- Agent time: 445s
- Tokens: in 68, cache read 2,556,001, cache write 90,841, out 23,376
- Cost, imputed API-equivalent, not billed (subscription plans): $1.7057 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-22T08:49:19+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 5.139% static LOC proxy (ours 23283 + shim 4128 vs legacy 506014 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: MDR and IQM model culling (R_MDRCullModel, R_CullIQM) answered by rust/render's one model cull, with oracle

Behavior: Renderer (behavior 8, fix-plan 6.10 follow-up): entity culling of skeletal models between two frames, linked now

Finishes 6.10: after R_CullModel moved, the MDR and IQM model culls (ball-then-box and box-of-two-frames) still combine the answers in C. They are the same behavior as the MD3 cull with another frame layout, so one Rust decision (Frustum::model_staged) now answers all three formats; no new Rust, C only hands over frames. Executed-instruction gain on the seeded demo is ~0 (the packs have no MDR or IQM models; R_AddEntitySurface is 0.56% and none of it is MDR/IQM). The heavy entries in the list (huffman, COM_ParseExt, VM) are already retired; the next heavy ones (RB_StageIteratorGeneric, GLSL uniforms, CL_CgameSystemCalls) are drawing behind the cutover or client host 7.2, too big for one session, and the material-waves slice holds rust/render/src/lib.rs. Low validation risk: narrow boundary (planes, pose, two frames in; cull and deciding test out), but the demo never reaches it, so it needs its own oracle.

Oracle for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** Which MDR and IQM models (skeletal models; none in the OpenArena packs, but mods and user content can ship them) are drawn or skipped by view culling, and the r_speeds sphere/box counters. Nothing changes on screen; the seeded demo is identical.

**Which C structures were not carried over, and what replaced them?** The two copies of the MD3 cull switch (R_MDRCullModel's nested ball switch with its 'Ummm... we pretend we have an md3' duplicate, and R_CullIQM's min/max loop plus box switch) are gone from the product. Each now only reads its file layout (MDR frames strided by bone count; IQM's flat 6-float boxes) into an mdvFrame_t and asks R_CullFrames, the one model cull that already answers MD3 through Frustum::model_staged. IQM is expressed as a scaled model (box only) instead of a third code path. No new Rust.

**Which quirks were kept, and which test covers each?** MDR scaled models skip the balls; same frame asks one ball; two balls that agree on clip fall through to the box and bump the sphere-clip counter; IQM counts its answers as md3 box counters; IQM without boxes is Clip with a box-clip count (kept in C); r_nocull gives Clip. All covered by harness/oracles/skeletal-culling (answers + 12 tr.pc counters, faults 1-11).

**Which C files left the product build?** None leave the build: R_MDRCullModel and R_CullIQM keep their names as thin C frame readers; the C bodies stay under IDT3_C_CULL as the oracle reference, so nothing is added to binder/retired.toml.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 17.2 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 59.5 |
| corpus | pass | 0 | 542.6 |
| oracles | pass | 0 | 641.2 |
