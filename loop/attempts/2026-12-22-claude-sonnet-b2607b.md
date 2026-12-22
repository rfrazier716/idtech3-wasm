# Attempt 2026-12-22-claude-sonnet-b2607b

- Branch: `attempt/2026-12-22-claude-sonnet-b2607b`
- Baseline: `339c7a6f5ea0`
- Agent: claude-sonnet (exit 0)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Session: `37f7b12e-c2c5-448c-afa4-4726585c12e5`
- Agent time: 509s
- Tokens: in 32, cache read 799,534, cache write 52,544, out 8,353
- Cost, imputed API-equivalent, not billed (subscription plans): $0.3737 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-22T09:18:44+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 5.144% static LOC proxy (ours 23283 + shim 4161 vs legacy 506044 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Noise field (R_NoiseInit/R_NoiseGet4f) linked: answered by rust/render through the binder

Behavior: Renderer (behavior 8): vertex deform noise and glow noise, tr_noise.c

Hot legacy entries (huffman, COM_ParseExt, VM) are already retired; CL_CgameSystemCalls is client host 7.2 and drawing is behind the cutover. The noise field already had Rust and a bit-exact oracle but was unlinked; wiring it is the narrowest finishing step (3 seam functions). Demo executes none of it, so cost moved is ~0.

Oracle for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** The wobble of noise deformVertexes and noise-driven rgbGen glow; identical values to C.

**Which C structures were not carried over, and what replaced them?** s_noise_table/s_noise_perm static arrays and the INDEX/VAL macro chain are gone from the product; replaced by an opaque render::Noise owned by Rust, filled from the 512 raw rand() draws.

**Which quirks were kept, and which test covers each?** rand()/RAND_MAX in f32, double scaling of table, byte truncation of perm, floor on doubles, f32 LERP order; all covered bit-exact by noise-field. Draw order kept (table then perm per entry) so harness_seed pinning holds.

**Which C files left the product build?** No whole file; the bodies in tr_noise.c leave the Wasm product (kept under IDT3_C_NOISE and native oracle build as reference).

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 14.6 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 54.7 |
| corpus | pass | 0 | 543.8 |
| oracles | pass | 0 | 638.9 |
