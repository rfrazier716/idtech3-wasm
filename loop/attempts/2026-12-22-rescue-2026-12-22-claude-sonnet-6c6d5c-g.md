# Attempt 2026-12-22-rescue-2026-12-22-claude-sonnet-6c6d5c-g

- Branch: `attempt/2026-12-22-rescue-2026-12-22-claude-sonnet-6c6d5c-g`
- Baseline: `8a65e063b88b`
- Agent: claude-opus (exit 0)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `3c6f46b3-5840-49a0-905a-fb48012484bf`
- Agent time: 1580s
- Tokens: in 72, cache read 1,815,652, cache write 50,276, out 11,040
- Cost, imputed API-equivalent, not billed (subscription plans): $0.9864 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-22T12:16:35+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 5.296% static LOC proxy (ours 23948 + shim 4355 vs legacy 506155 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Triangle surface frames (R_CalcTexDirs, R_CalcTangentSpace) answered by rust/render through the binder, with oracle

Behavior: Renderer (behavior 8 / fix-plan Phase 6): the tangent frame of model triangles and vertices, computed at model load (tr_main.c)

Rescue of 2026-12-22-claude-sonnet-6c6d5c, which never ran the gate: the loop discarded it as a claim conflict with the texture-motion attempt (shared binder/seams.toml), which then merged. The work is reapplied onto current main with the seams.toml conflict resolved, and the docs/fix-plan.md edit dropped so the diff does not overlap the wave-glow claim. The slice is unchanged. The top hot entries (huffman, COM_ParseExt, VM) are retired; CL_CgameSystemCalls is client host 7.2; the rest are drawing code behind the cutover, or tr_shade_calc.c, which the wave-glow attempt holds. This slice is pure, narrow and load-time (positions and picture points in, a frame out), outside every claimed file, and bit-exact checkable against the C text. Its executed cost on the seeded demo is tiny (MD3 load only). After the wave-glow attempt merged (8a65e06), this branch was rebased onto it, with the seams.toml conflict resolved again.

Oracle for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** How MD3 models (players, items) are lit: their vertex tangents decide how normal-mapped shading falls on them. The result matches C bit for bit, so pictures do not change.

**Which C structures were not carried over, and what replaced them?** srfVert_t, the vec2_t/vec3_t out-parameters and the in-place VectorNormalize/VectorMA macros are not carried over. Rust takes arrays of corners and picture points and returns a VertexFrame value (tangent, bitangent, handedness); the two scale-by-area loops become one closure over the three axes.

**Which quirks were kept, and which test covers each?** A triangle with no picture area gives zero directions (no_area unit test and oracle cases). A tangent whose squared length underflows to zero is left as it is, not zeroed ('normalized' in tangent.rs; oracle 'no tangent' cases). Handedness is -1 only when strictly below zero, so NaN gives 1 (oracle 'not a number' cases). The bitangent may be null (oracle 'no bitangent'). All are covered by harness/oracles/tangent-frame plus the rust/render tangent tests.

**Which C files left the product build?** No whole file. The C bodies of R_CalcTexDirs and R_CalcTangentSpace leave the Wasm product but stay in the source under IDT3_C_TANGENT as the reference. The names remain as thin shims, so nothing goes into binder/retired.toml. R_CalcTangentVectors (world and patch surfaces) is still C.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 15.3 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 34.0 |
| corpus | pass | 0 | 566.0 |
| oracles | pass | 0 | 487.9 |
