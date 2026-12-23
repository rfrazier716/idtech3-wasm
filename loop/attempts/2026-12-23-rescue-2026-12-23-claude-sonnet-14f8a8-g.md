# Attempt 2026-12-23-rescue-2026-12-23-claude-sonnet-14f8a8-g

- Branch: `attempt/2026-12-23-rescue-2026-12-23-claude-sonnet-14f8a8-g`
- Baseline: `c878a726cdfa`
- Agent: claude-opus (exit 0)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `72ec984f-462e-44b2-948c-d5058cebebda`
- Agent time: 320s
- Tokens: in 34, cache read 881,357, cache write 56,046, out 8,118
- Cost, imputed API-equivalent, not billed (subscription plans): $0.7871 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-23T00:44:49+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 6.631% static LOC proxy (ours 29527 + shim 6503 vs legacy 507303 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Ball tests: do two spheres touch, and the sphere around two (SpheresIntersect, BoundingSphereOfSpheres) answered by rust/render, with sphere-tests check (rescue; fixes world-visibility gate failure)

Behavior: Renderer: culling helpers (tr_extramath.c), per-surface dlight/shadow reach tests and player-shadow grouping

Finishes an already built slice instead of starting a new one. 14f8a8 failed only because the merged world-visibility check compiles tr_extramath.c into its all-C reference without the Rust library; the __wasm__ && !IDT3_C_SPHERES switch made it call the unresolved idt3_rs_spheres_touch on a view with a dynamic light, and c.js aborted. The seam is now opt-in (IDT3_RUST_SPHERES set on tr_extramath.c by renderer_gl2.cmake, as IDT3_RUST_OVERBRIGHT/FRUSTUM are), so the ~14 stand-alone checks that include tr_extramath.c keep the C reference. SpheresIntersect runs per dlit/shadowed surface inside R_AddWorldSurface; value-in/value-out, no C struct reached: clean boundary, low validation risk, small cost share.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.02% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** Which surfaces a dynamic light or shadow reaches and how player shadows are joined: identical to C for every case (sphere-tests compares 100,000, floats as bits); world-visibility, door-visibility and the corpus unchanged.

**Which C structures were not carried over, and what replaced them?** The two free functions on loose vec3_t/float arguments are replaced by render::Ball (a place and reach value) with touches/around; C keeps the callers and passes places and reaches, Rust never sees pshadow_t or surface cullinfo.

**Which quirks were kept, and which test covers each?** Touching counts (<=); negative reach squares like positive; holding ball reach is half the distance plus the LARGER reach (not the smallest ball); larger chosen by > so a NaN reach loses; NaN place or reach touches nothing. All covered by harness/checks/sphere-tests (faults.c seeds each class).

**Which C files left the product build?** None leaves the link: tr_extramath.c stays; only the SpheresIntersect and BoundingSphereOfSpheres bodies are compiled out of the product (kept without IDT3_RUST_SPHERES as the reference).

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 25.2 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 22.3 |
| artifact-guardrails | pass | 0 | 0.5 |
| corpus | pass | 0 | 203.1 |
| checks | pass | 0 | 165.2 |
