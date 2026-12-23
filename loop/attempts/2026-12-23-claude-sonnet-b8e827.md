# Attempt 2026-12-23-claude-sonnet-b8e827

- Branch: `attempt/2026-12-23-claude-sonnet-b8e827`
- Baseline: `adaf21525bd3`
- Agent: claude-sonnet (exit 0)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Session: `45114461-0a70-47f6-8d9a-f89104e6a672`
- Agent time: 281s
- Tokens: in 38, cache read 977,254, cache write 54,175, out 11,275
- Cost, imputed API-equivalent, not billed (subscription plans): $0.4273 (reported by CLI)
- Outcome: eval_failed
- Finished: 2026-12-23T01:43:25+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 6.704% static LOC proxy (ours 29860 + shim 6595 vs legacy 507354 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Half-size floats: FloatToHalf and HalfToFloat (tr_extramath.c) answered by rust/render, with half-float check

Behavior: Renderer: extra math helpers (tr_extramath.c), the last value functions of the file still in C

The top-cost functions (huffman, COM_ParseExt, VM_CallInterpreted, R_AddWorldSurface) already route through Rust seams; the rest is the entangled renderer cutover or CL_CgameSystemCalls. Smallest clean enabling slice left: the two bit-relabelling half-float converters, value-in/value-out, finishing tr_extramath.c. They have no callers in the product yet (declared in tr_extramath.h for HDR paths), so the instruction share is nil; validation risk is low.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** Nothing a player sees today: no product code calls the converters yet; when HDR paths do, they get bit-identical answers to C.

**Which C structures were not carried over, and what replaced them?** The f32_u/f16_u bit-field unions (layout depends on compiler bit-field ordering) are replaced by shifts and masks on u32/u16 in render::to_half/from_half; C keeps only the thin forwarding functions.

**Which quirks were kept, and which test covers each?** Fraction cut not rounded; exponent shifted by 112 and clamped 0..31 so tiny and zero give zero, big/inf/NaN give exponent 31 with cut fraction; half zero returns a tiny non-zero float; sign kept. All compared as bits by harness/checks/half-float, with faults for each.

**Which C files left the product build?** None leave the link: FloatToHalf/HalfToFloat keep their names in tr_extramath.c, forwarding to Rust; the C bodies are compiled out of the product (kept under the absence of IDT3_RUST_HALF as the reference).

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 65.3 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 25.7 |
| artifact-guardrails | fail | 1 | 0.5 |
| corpus | skipped | None | 0.0 |
| checks | skipped | None | 0.0 |
