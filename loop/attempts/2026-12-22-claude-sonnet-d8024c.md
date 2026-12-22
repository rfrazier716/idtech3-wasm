# Attempt 2026-12-22-claude-sonnet-d8024c

- Branch: `attempt/2026-12-22-claude-sonnet-d8024c`
- Baseline: `9f3b40518d7b`
- Agent: claude-sonnet (exit 0)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Session: `dff25ba8-f252-4ec1-8f72-75319e61db2e`
- Agent time: 421s
- Tokens: in 38, cache read 1,081,564, cache write 60,575, out 13,762
- Cost, imputed API-equivalent, not billed (subscription plans): $0.4882 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-22T11:30:13+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 5.27% static LOC proxy (ours 23851 + shim 4306 vs legacy 506134 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Waveform glow (EvalWaveForm, alpha and color waves) answered by rust/render through the binder, with oracle

Behavior: Renderer (behavior 8 / fix-plan Phase 6): the value of a material wave (rgbGen wave, alphaGen wave, tcMod stretch's divisor) from the function table, shader clock, and overbright factor (tr_shade_calc.c)

The top-cost entries are retired or client-host/cutover work (CL_CgameSystemCalls is 7.2; RB_StageIteratorGeneric is the cutover). Waves are evaluated per stage per frame in RB_IterateStagesGeneric, a pure function of (4 floats, table, clock, light) with a narrow boundary, extending the texture-motion seam already merged. Small cost; exact oracle is cheap.

Oracle for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.005% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** How strongly pulsing/glowing material stages (rgbGen wave, alphaGen wave) are lit over time; identical to C so pictures do not change.

**Which C structures were not carried over, and what replaced them?** The two clamp blocks and the WAVEVALUE macro index arithmetic are replaced by Wave::at plus one unit() clamp; the C passes the four contiguous floats of waveForm_t as an array rather than Rust reading tr or tess globals.

**Which quirks were kept, and which test covers each?** NaN passes the 0..1 clamp; table index truncates toward zero and wraps for negative clocks; phase+time*freq in double, base+table*amp in float; color scales by identityLight before the clamp (alpha does not). All covered by harness/oracles/wave-glow (bit-for-bit).

**Which C files left the product build?** No whole file. The bodies of EvalWaveForm, EvalWaveFormClamped and the table branch of RB_CalcWaveColorSingle leave the Wasm product (kept under IDT3_C_WAVE as reference); nothing added to retired.toml.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 21.7 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 74.6 |
| corpus | pass | 0 | 706.5 |
| oracles | pass | 0 | 677.9 |
