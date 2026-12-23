# Attempt 2026-12-23-rescue-2026-12-23-claude-sonnet-b8e827-g

- Branch: `attempt/2026-12-23-rescue-2026-12-23-claude-sonnet-b8e827-g`
- Baseline: `adaf21525bd3`
- Agent: claude-sonnet (exit 0)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Session: `7fdb86cf-95c3-421f-8833-d1d139cdb9fd`
- Agent time: 114s
- Tokens: in 18, cache read 327,468, cache write 30,416, out 2,531
- Cost, imputed API-equivalent, not billed (subscription plans): $0.1798 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-23T01:54:08+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 6.704% static LOC proxy (ours 29860 + shim 6595 vs legacy 507354 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Half-size floats: FloatToHalf/HalfToFloat answered by rust/render (rescue: declare unlinked seams)

Behavior: Renderer: extra math helpers (tr_extramath.c)

Rescue of b8e827: only failure was artifact guardrail, seams dead-stripped because the C functions have no callers. Declared unlinked_until in seams.toml. No instruction share.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** Nothing today; no product caller. Future HDR paths get bit-identical results.

**Which C structures were not carried over, and what replaced them?** f32_u/f16_u bit-field unions replaced by shifts and masks on u32/u16 in rust/render half.rs.

**Which quirks were kept, and which test covers each?** Unrounded fraction, exponent clamp, half zero gives tiny nonzero float; all covered by harness/checks/half-float with faults.

**Which C files left the product build?** None leave the link; C bodies compiled out of product under IDT3_RUST_HALF, kept as reference.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 54.8 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 26.3 |
| artifact-guardrails | pass | 0 | 0.5 |
| corpus | pass | 0 | 226.5 |
| checks | pass | 0 | 218.7 |
