# Attempt 2026-12-22-claude-sonnet-4f6c07

- Branch: `attempt/2026-12-22-claude-sonnet-4f6c07`
- Baseline: `bf6b8befab72`
- Agent: claude-sonnet (exit 0)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Session: `3172b6c6-0f21-4f6f-b7b3-1d04408ec8bd`
- Agent time: 547s
- Tokens: in 68, cache read 3,162,003, cache write 115,655, out 33,158
- Cost, imputed API-equivalent, not billed (subscription plans): $1.1105 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-22T04:02:44+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 4.963% static LOC proxy (ours 22895 + shim 3524 vs legacy 505879 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Door and platform surface culling in rust/render (R_AddWorldSurface / R_AddBrushModelSurfaces leave the product)

Behavior: Renderer (behavior 8): world visibility, remainder of fix-plan 6.9 - brush models

tr_world.c:R_AddWorldSurface is 2.15% of legacy executed instructions. After 6.9 the only callers are doors and platforms, which tr_world_rust.c said were still culled in C. Same seam (planes, boxes and bits in, surface numbers out), so it is the narrow enabling step; the top entries (huffman, COM_ParseExt, VM) sit behind phases not ready.

Oracle for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 1.5% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** Which doors and platforms are drawn, and their dynamic-light flag, per view. Nothing should change for a player.

**Which C structures were not carried over, and what replaced them?** R_CullSurface, R_DlightSurface, R_PshadowSurface, R_AddWorldSurface and the loop of R_AddBrushModelSurfaces (per-surface calls into globals and cvars) are replaced by one call to Map::select_door: a placement value (origin, axes, local eye) and a list of surface numbers in, a list of drawn surfaces with light bits out. The 5 cull types and per-light loops became shared Surface/Reach logic already used by the world walk.

**Which quirks were kept, and which test covers each?** Doors ask one light bit only (needDlights as bit 0) and never player shadows, but write pshadowBits 0 into the surface; local eye for the face test, world-space box/ball tests after the door transform; stamping before culling. Covered by door-visibility.

**Which C files left the product build?** tr_world.c R_CullSurface/R_DlightSurface/R_PshadowSurface/R_AddWorldSurface/R_AddBrushModelSurfaces are now only built under IDT3_C_WORLD (the reference); tr_world_rust.c defines R_AddBrushModelSurfaces.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 23.8 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 60.9 |
| corpus | pass | 0 | 736.1 |
| oracles | pass | 0 | 641.9 |
