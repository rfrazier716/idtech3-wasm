# Attempt 2026-12-22-claude-sonnet-9df4dc

- Branch: `attempt/2026-12-22-claude-sonnet-9df4dc`
- Baseline: `1d15fc498850`
- Agent: claude-sonnet (exit 0)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Session: `2d207005-65a6-40e7-a7c6-708b73626ce5`
- Agent time: 330s
- Tokens: in 54, cache read 1,885,089, cache write 90,970, out 29,946
- Cost, imputed API-equivalent, not billed (subscription plans): $0.8520 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-22T21:37:52+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 6.336% static LOC proxy (ours 28700 + shim 5581 vs legacy 506791 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Portal views: R_GetPortalOrientations (portal entity choice, mirror test, camera stance incl. spin/sway) answered by rust/render, with portal-view check

Behavior: Rendering: the view through a portal surface or mirror: which portal entity it belongs to, whether it is a mirror, where the camera stands

The listed top costs (huffman, COM_ParseExt, VM interpreter) are already out of the product; remaining cost sits in GL-state-bound stage iterators. Portals are a narrow pure boundary (two planes and a list of portal entities in, two stances and a visibility origin out) next to the already-moved view setup, but the seeded demo never draws a portal, so a bit-for-bit native check against the real C carries the validation. Cost is tiny per frame; this is correctness-risk driven.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.01% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** A player sees portals (teleporter windows) and mirrors exactly as before: same camera stance, including spinning and swaying portal cameras, bit for bit. Nothing changes in the demo, which draws none.

**Which C structures were not carried over, and what replaced them?** The C loop over tr.refdef.entities reading refEntity_t fields, and the stack of 3x3 matrices of RotatePointAroundVector for the camera turn, are not carried over: C gathers the portal entities into a compact beacon array, and Rust answers with a Through value (surface stance, camera stance, visibility origin, mirror flag); rotation is a direct turn of one axis.

**Which quirks were kept, and which test covers each?** Mirror is told by exact float equality of origin and far origin; the first entity within 64 units of the surface plane wins; surface axes come from PerpendicularVector of a unit normal; sway uses sin(time*0.003f) in float then double; the double-precision radians rounded to float before sin/cos; signed zeros kept via zero-minus negation. All compared bit for bit by harness/checks/portal-view.

**Which C files left the product build?** None: R_GetPortalOrientations stays linked (it gathers entities and calls Rust); its body past the hook is dead in the wasm build. No C file leaves the product.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 22.2 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 21.5 |
| artifact-guardrails | pass | 0 | 0.5 |
| corpus | pass | 0 | 198.6 |
| checks | pass | 0 | 169.5 |
