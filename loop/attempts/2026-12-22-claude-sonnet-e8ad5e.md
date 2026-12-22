# Attempt 2026-12-22-claude-sonnet-e8ad5e

- Branch: `attempt/2026-12-22-claude-sonnet-e8ad5e`
- Baseline: `dde601cd4022`
- Agent: claude-sonnet (exit 0)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Session: `092e80fe-dc29-40ed-990e-2446334e9da2`
- Agent time: 290s
- Tokens: in 50, cache read 1,507,458, cache write 72,363, out 21,377
- Cost, imputed API-equivalent, not billed (subscription plans): $0.6541 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-22T15:54:33+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 5.589% static LOC proxy (ours 25212 + shim 4766 vs legacy 506365 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: View projection: R_SetupProjection and R_SetupProjectionZ matrix math answered by rust/render, with check

Behavior: Rendering: the perspective matrix of a view (lens sides, stereo shift, depth rows, tilted near plane of portal views)

Huffman, COM_ParseExt and VM_CallInterpreted (the top costs) are already out of the product. The renderer slices remain; the projection matrix is run for every view (world, mirrors, shadow/cubemap passes), a narrow pure boundary (lens numbers and portal plane in, 8+4 matrix floats out) that completes the view-setup family next to R_SetupFrustum. Small: tan and cvars stay in C, so no libm import.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.1% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** Nothing changes for a player: same matrices to the bit, so the same pictures (renderer-scenes 55 of 55, aggressor smoke). Mirrors and portals keep the oblique near plane.

**Which C structures were not carried over, and what replaced them?** The C function bodies that wrote entries one by one into dest->projectionMatrix with local min/max/width/height temporaries and the vec4 macros (VectorScale4, DotProduct4, SGN) are replaced by two Rust steps over a matrix plus a Reach lens value and an optional PortalPlane value; the C keeps only cvar reads and the double-precision tan.

**Which quirks were kept, and which test covers each?** Trig runs in double then rounds to float (C side, unchanged); SGN is 0 for +-0 and -1 for NaN; entries a step does not write keep their old contents; depth step reads the sides' entries for portals. All covered by harness/checks/view-projection (200k views, 11 faults + stub caught). Review trigger flags the two &mut matrix parameters: deliberate, because partial writes into the caller's matrix are the observable behavior.

**Which C files left the product build?** No whole file. R_SetupProjection and R_SetupProjectionZ in tr_main.c are compiled out of the product (IDT3_RUST_PROJECTION, set in renderer_gl2.cmake) and kept as the reference for check builds; the symbols still exist in tr_projection_rust.c so no retired.toml entry.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 15.0 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 32.6 |
| corpus | pass | 0 | 193.9 |
| checks | pass | 0 | 71.1 |
