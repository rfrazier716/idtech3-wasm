# Attempt 2026-12-20-corpus-expansion-2-renderer-scenes-oracl

- Branch: `attempt/2026-12-20-corpus-expansion-2-renderer-scenes-oracl`
- Baseline: `70f5341a5db8`
- Agent: claude-opus (exit 0)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `dcebca89-ff30-4044-b3a9-4b4943619fb7`
- Agent time: 1449s
- Tokens: in 4,360, cache read 6,733,212, cache write 306,880, out 80,080
- Cost, imputed API-equivalent, not billed (subscription plans): $5.4207 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-20T17:29:25+00:00

Progress (ours vs legacy C): 78.187% legacy execution eliminated vs fixed baseline (ours share 58.107%, perf ratio 0.5207); 3.023% static LOC proxy (ours 12655 + shim 3084 vs legacy 504935 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Corpus expansion 2: renderer scenes oracle

Behavior: Everything the renderer draws through refexport_t, as fixed-camera pictures; no behavior substituted

Enabling harness work ordered by Ryan 2026-12-20. Phase 6 ends in one renderer cutover, and ten demo pictures of one map cannot judge it: fog, portals, mirrors, deforms and terrain were UNKNOWN, and the demo pictures turn out to contain no player bodies. Renderer functions are in the cost list (R_AddWorldSurface 2.15%, RB_StageIteratorGeneric 1.31%, RB_SurfaceVertsAndIndexes 0.81%, R_RecursiveWorldNode 0.59%), but replacing them before their output is observed would be unverifiable. Boundary is clean: scene files are replayed as refexport_t calls, the seam of the cutover, by one new C file and one call in CL_CGameRendering, inert unless harness_scene is set.

Oracle for paths the seeded demo does not exercise: harness/oracles/renderer-scenes: 55 scenes drawn twice, compared with golden pictures of the C renderer, 18 injected faults; 1:40 here

Predicted progress delta: 0.0% legacy eliminated. Actual measured: 78.187 (error +78.187 pts)

## Review questions

**What can a player, guest, or peer observe?** Nothing changes in normal play: the cvar harness_scene does not exist there, and the cgame draws as before (seeded demo against main: 0 ledger differences, 10 of 10 pictures identical; bot-match golden unchanged). The gate now observes pictures of 20 cameras in both pack maps and of a generated map: fog, mirror, portals, deformVertexes, terrain, sky, 24 material stages, models, effects, marks, lights.

**Which C structures were not carried over, and what replaced them?** None. This attempt replaces no C and adds no Rust; it adds a harness file (cl_harness.c) and one call.

**Which quirks were kept, and which test covers each?** No quirk changed; these were found and are now pinned by scenes. (1) WebGL cannot read depth, so the C build sets r_flares back to 0 and flares never appear (flares). (2) RT_BEAM shows nothing; cause not established (beam). (3) With neither definition nor picture, a polygon gets a white grid, a custom material is ignored, a skin makes the model invisible (no-material). The harness pack lacks the player's skin, so demo pictures show floating weapons without bodies. (4) Commands run twice per frame, so `wait 2` is one frame. Determinism: 55 of 55 pictures bit-identical between two browser runs on this machine; another machine or driver was not tried.

**Which C files left the product build?** None.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| forbidden-paths | pass | 0 | 0.0 |
| gate-integrity | pass | 0 | 0.1 |
| check-no-assets | pass | 0 | 0.9 |
| build | pass | 0 | 33.8 |
| smoke | pass | 0 | 12.8 |
| seeded-compare | pass | 0 | 74.6 |
| reference-compare | pass | 0 | 37.2 |
| oracles | pass | 0 | 1425.8 |
| measure-progress | pass | 0 | 200.1 |
