# Attempt 2026-12-23-rescue-2026-12-23-claude-opus-998fb8-gat

- Branch: `attempt/2026-12-23-rescue-2026-12-23-claude-opus-998fb8-gat`
- Baseline: `9105a5d1e153`
- Agent: claude-opus (exit 0)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `d091f4f0-6fee-4fc4-8690-23ce49c80835`
- Agent time: 446s
- Tokens: in 44, cache read 1,089,419, cache write 49,702, out 9,366
- Cost, imputed API-equivalent, not billed (subscription plans): $0.8030 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-23T01:37:09+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 6.695% static LOC proxy (ours 29822 + shim 6580 vs legacy 507338 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Curved patch grids: cutting a map patch into a grid on load and its vertex normals (R_SubdividePatchToGrid, MakeMeshNormals in tr_curve.c) answered by rust/render, with patch-grid check (rescue of 998fb8)

Behavior: Renderer: map load, curved surfaces (tr_curve.c subdivision and mesh normals)

Rescue: 998fb8's slice was complete and its own check passed; the gate failed only because impact-marks (and light-grid, world/door-visibility, which also compile tr_curve.c stand-alone) builds an all-C reference without the Rust library, and tr_curve.c switched to Rust on __wasm__, so its C reference crashed on oa_ctf2's curves. Fixed with the repo's established pattern (IDT3_RUST_OVERBRIGHT etc.): the product opts in with IDT3_RUST_CURVE in renderer_gl2.cmake; stand-alone drivers keep the C. tr_curve.c is value-in/value-out at map load with no GL state: clean boundary, low validation risk with a bit-for-bit differential check; executed-instruction cost is small (load time only).

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** The shape, picture coordinates, light-map coordinates, colours and shading normals of every curved surface (arches, pipes, bowls) on map load and after patch stitching; identical to C bit for bit (patch-grid check).

**Which C structures were not carried over, and what replaced them?** The fixed 65x65 srfVert_t ctrl array mutated in place (Transpose swap/copy loops, InvertCtrl, hand column shifting, static prev/next/mid temporaries, the neighbors[8][2] table with good[] flags) is replaced by render::PatchGrid: rows of GridVertex in Vecs, columns inserted with splice and dropped with remove, transposes built fresh, the flip as transpose plus row reverse, normals as an Option-per-direction fold. Only the error tables stay fixed [f32; 65] arrays because their index semantics are behavior. C keeps indexes, tangents and allocation.

**Which quirks were kept, and which test covers each?** Errors written at the measured position and never shifted on later insertions; the line after a dropped straight line is skipped; inserted points carry zero lightdir/normal/tangent; NaN squared distances count as meeting (wrap) and as long (normals); normal packing rounds away from zero; consecutive-complete counter compared to the current width. All covered by harness/checks/patch-grid (bit-for-bit; faults.c seeds 10 classes).

**Which C files left the product build?** No file leaves the link: tr_curve.c keeps R_SubdividePatchToGrid, R_GridInsertColumn/Row, indexes and tangents; the C bodies of Transpose, InvertCtrl, InvertErrorTable, PutPointsOnCurve, MakeMeshNormals and the subdivision loop are compiled out of the product (IDT3_RUST_CURVE set in renderer_gl2.cmake) and kept as the reference.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 46.2 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 29.3 |
| artifact-guardrails | pass | 0 | 0.5 |
| corpus | pass | 0 | 222.3 |
| checks | pass | 0 | 227.9 |
