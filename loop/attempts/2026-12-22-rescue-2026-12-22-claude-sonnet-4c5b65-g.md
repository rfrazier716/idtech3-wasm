# Attempt 2026-12-22-rescue-2026-12-22-claude-sonnet-4c5b65-g

- Branch: `attempt/2026-12-22-rescue-2026-12-22-claude-sonnet-4c5b65-g`
- Baseline: `b1e155292678`
- Agent: claude-opus (exit 0)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `c8478c32-c53a-4a0b-9e27-fc7c63ea3f99`
- Agent time: 1075s
- Tokens: in 66, cache read 2,178,150, cache write 79,316, out 16,776
- Cost, imputed API-equivalent, not billed (subscription plans): $1.4059 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-22T14:10:30+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 5.326% static LOC proxy (ours 24075 + shim 4400 vs legacy 506184 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: View frustum planes (R_SetupFrustum) answered by rust/render through the binder, with check (rescue of 4c5b65)

Behavior: Renderer 6.x: camera view pyramid planes used for culling in every view pass

Rescue: 4c5b65 passed corpus and its own check but broke the merged world-visibility and door-visibility checks, whose all-C builds compile tr_main.c without the Rust library (missing idt3_rs_view_planes). The Rust path is now opt-in for the product (tr_frustum_rust.c + IDT3_RUST_FRUSTUM on tr_main.c in renderer_gl2.cmake), so every other compile of tr_main.c keeps the C reference. Cost is tiny (a few calls per frame) but the slice is pure math, outside claimed files except a shared one-word typo fix in tr_main.c, and bit-exact checkable. Hot entries above are retired, claimed (COM_ParseExt) or behind the renderer cutover.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** Which things are drawn or skipped for each camera view (world, mirrors, shadow and cubemap passes): the planes decide what the view culls. They match C bit for bit, so pictures do not change (seeded playback: 0 pixel differences).

**Which C structures were not carried over, and what replaced them?** The in-place writes into viewParms_t/cplane_t through VectorScale/VectorMA macros and the shared ofsorigin/oppleg/adjleg/length temporaries are not carried over. Rust takes origin, axes and a lens Opening and returns plain ViewPlane values (normal, dist, signbits) plus an optional far plane; one slope helper replaces the repeated length/oppleg/adjleg blocks. tr_frustum_rust.c only copies the planes into the view and sets the far flag.

**Which quirks were kept, and which test covers each?** A symmetric unshifted lens uses its own formulas, which differ in the last bit from the general ones (view-frustum check: symmetric vs off center vs stereo cases). The far plane normal is the forward axis negated, keeping -0 (exact-axes cases). NaN/inf inputs propagate as in C (odd cases). An unused fifth plane slot stays untouched without a far limit (compared memcmp).

**Which C files left the product build?** No whole file. R_SetupFrustum's body no longer links into the Wasm product: renderer_gl2.cmake compiles tr_main.c with IDT3_RUST_FRUSTUM and adds tr_frustum_rust.c; every other compile of tr_main.c (world/door visibility checks) keeps the C as the reference.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 10.9 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 14.6 |
| corpus | pass | 0 | 204.8 |
| checks | pass | 0 | 44.0 |
