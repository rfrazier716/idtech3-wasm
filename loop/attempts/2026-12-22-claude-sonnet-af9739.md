# Attempt 2026-12-22-claude-sonnet-af9739

- Branch: `attempt/2026-12-22-claude-sonnet-af9739`
- Baseline: `a2c52a0576d9`
- Agent: claude-sonnet (exit 0)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Session: `84559c76-ec3e-4f46-916b-c6a603f86a44`
- Agent time: 188s
- Tokens: in 36, cache read 973,524, cache write 64,837, out 14,154
- Cost, imputed API-equivalent, not billed (subscription plans): $0.4983 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-22T19:26:02+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 6.037% static LOC proxy (ours 27279 + shim 5274 vs legacy 506645 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Fog fade: how much of a vertex color fog takes (R_FogFactor, RB_CalcModulateColorsByFog) answered by rust/render, with check

Behavior: Rendering: fog density applied to the colors of a stage

Top-cost items (huffman, COM_ParseExt, VM interpreter) are already Rust; what remains is GL plumbing entangled with the cutover. Fog fade is the next small pure step beside the merged fog vectors and fog coordinates seams: a table lookup per vertex, narrow boundary (st, table, colors), low validation risk. Cost is small (only fogged transparent stages and flares).

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** Fogged surfaces and flares fade to the same colors as before, byte for byte; nothing else changes.

**Which C structures were not carried over, and what replaced them?** The per-vertex loop over a C float texCoords array with in-place unsigned char multiplies and the R_FogFactor call chain are not carried over; render::Density (the table as a slice, at(s,t) and fade over whole color/st slices) replaces them, with the table passed in from tr.fogTable.

**Which quirks were kept, and which test covers each?** Alpha untouched, single-precision scale with truncation, 1/512 in double, table index clamp and eighths scaling; all covered by harness/checks/fog-fade (faults 5-7 and the byte comparison over edge values).

**Which C files left the product build?** None as a file; the C loop stays compiled but bypassed on Wasm (IDT3_C_FOGFADE) until the renderer cutover.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 16.6 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 19.8 |
| corpus | pass | 0 | 195.4 |
| checks | pass | 0 | 139.1 |
