# Attempt 2026-12-22-rescue-2026-12-22-rescue-2026-12-22-clau-claude-opus-f3bfed

- Branch: `attempt/2026-12-22-rescue-2026-12-22-rescue-2026-12-22-clau-claude-opus-f3bfed`
- Baseline: `24b3348bf87d`
- Agent: claude-opus (exit 0)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `41278bb3-510f-444f-94ac-c8d10237d6c1`
- Agent time: 306s
- Tokens: in 38, cache read 933,785, cache write 51,263, out 11,148
- Cost, imputed API-equivalent, not billed (subscription plans): $0.8200 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-23T00:10:34+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 6.605% static LOC proxy (ours 29453 + shim 6424 vs legacy 507273 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Overbright colour: how bright stored light is made (R_ColorShiftLightingBytes/Floats) answered by rust/render (second rescue; fixes light-grid gate failure)

Behavior: Renderer: lightmap, light grid and vertex colour brightness at map load

Finishes an already built slice instead of starting a new one. The previous rescue failed only because harness/checks/light-grid includes tr_bsp.c in its all-C and stub modules without the Rust library, so the overbright seam was unresolved there; world-visibility and door-visibility have the same exposure. The seam is now opt-in (IDT3_RUST_OVERBRIGHT set on tr_bsp.c by renderer_gl2.cmake, as IDT3_RUST_FRUSTUM is on tr_main.c), so every stand-alone driver keeps the C reference by default and the IDT3_C_MARKS special case is gone. Map-load-only code: tiny executed-instruction share, low validation risk, clean value-in/value-out boundary.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.01% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** Lightmaps, light grid and vertex colours look the same on screen; brightness steps -2..3 are identical to C bit for bit (overbright check).

**Which C structures were not carried over, and what replaced them?** The C per-channel int arithmetic with its clamp branches (and the float twin) is replaced by render::Overbright, a small value type holding the shift with bytes() and floats() methods; C only passes r_mapOverBrightBits - tr.overbrightBits.

**Which quirks were kept, and which test covers each?** Clamp by scaling all channels by the largest one, negative shift handling, in-place use (in == out), alpha passed through unchanged: all covered by harness/checks/overbright (faults.c seeds each).

**Which C files left the product build?** None: tr_bsp.c stays linked; only the two colour-shift bodies are compiled out of the product (kept without IDT3_RUST_OVERBRIGHT as the reference).

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 36.9 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 22.6 |
| artifact-guardrails | pass | 0 | 32.5 |
| corpus | pass | 0 | 203.6 |
| checks | pass | 0 | 160.7 |
