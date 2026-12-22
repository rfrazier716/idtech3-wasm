# Attempt 2026-12-22-claude-sonnet-fd2784

- Branch: `attempt/2026-12-22-claude-sonnet-fd2784`
- Baseline: `6b109fcc4864`
- Agent: claude-sonnet (exit 0)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Session: `f3fd3f0e-65ee-47fa-8e4c-4e600b44e2d5`
- Agent time: 249s
- Tokens: in 48, cache read 1,521,340, cache write 77,930, out 22,931
- Cost, imputed API-equivalent, not billed (subscription plans): $0.6933 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-22T15:02:42+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 5.43% static LOC proxy (ours 24515 + shim 4554 vs legacy 506258 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Vertex deform: deformVertexes wave, bulge and move answered by rust/render, with check

Behavior: Renderer 6.x: per-vertex deformation of a surface by wave, bulge and move

The top-cost entries are retired (huffman, COM_ParseExt scan, QVM) or are the client host and stage iterators, too entangled for one session. RB_CalcDeformVertexes/Bulge/Move are small pure array transforms the wave-glow check left in C ('per-vertex deform waves still index the table in C'); boundary is one call with the batch arrays, validation is bit-exact against the C text. Small cost share, low risk.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.05% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** Where vertices of wavy, bulging and moving surfaces (water, flags, banners) are drawn each frame; nothing changes for a player, the check shows Rust equals C bit for bit.

**Which C structures were not carried over, and what replaced them?** No deformStage_t or tess struct crosses: Rust takes a Deform value (wave, spread / bulge / move vector), a Clock and the batch as slices of positions, packed normals and picture coordinates; the WAVEVALUE macro index arithmetic is replaced by Wave::raw and a bulge table index.

**Which quirks were kept, and which test covers each?** Frequency zero gives one wave value to every vertex; per-vertex phase is position sum times spread; bulge index is a float constant times a double truncated and wrapped; fourth position float untouched; packed normal -32768 and 32767 (all in vertex-deform). Normals deform, autosprite and text stay C.

**Which C files left the product build?** None leaves the product as a symbol: the three functions stay in tr_shade_calc.c as thin shims asking Rust (C bodies kept below the IDT3_RUST_DEFORM return as reference), so nothing is added to retired.toml.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 14.5 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 18.8 |
| corpus | pass | 0 | 193.4 |
| checks | pass | 0 | 72.0 |
