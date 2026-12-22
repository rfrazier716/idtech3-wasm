# Attempt 2026-12-22-claude-sonnet-753f7e

- Branch: `attempt/2026-12-22-claude-sonnet-753f7e`
- Baseline: `f9a21b2ec4fd`
- Agent: claude-sonnet (exit 0)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Session: `01299423-c496-4762-b5a2-bce07b5720cc`
- Agent time: 297s
- Tokens: in 44, cache read 1,370,807, cache write 68,695, out 14,233
- Cost, imputed API-equivalent, not billed (subscription plans): $0.5543 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-22T22:15:27+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 6.377% static LOC proxy (ours 28847 + shim 5678 vs legacy 506841 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Portal carry: the viewer's stance through a portal or mirror (R_MirrorPoint/R_MirrorVector in R_MirrorViewBySurface) answered by rust/render, with portal-carry check

Behavior: Rendering: view setup, portal and mirror views

Hot legacy functions (huffman increment, COM_ParseExt, VM interpreter, cgame syscalls) sit in behaviors whose seams are not ready or are already Rust-covered. The next clean boundary in the view-setup family, after portal orientations, is the stance transfer: 36 floats in, 16 out. Low complexity; executed cost negligible.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** A portal or mirror view's eye, axes and portal plane are bit for bit the same; nothing else changes.

**Which C structures were not carried over, and what replaced them?** Per-call R_MirrorPoint/R_MirrorVector with separate VectorMA/VectorSubtract sequences were not carried over; render::carried does the carry as one fold over the surface axes, applied to the eye offset and each axis, and returns eye, axes and plane as a value.

**Which quirks were kept, and which test covers each?** Kept, covered by harness/checks/portal-carry: single precision accumulation from +0 (so -0 results match), plane normal as 0 - axis, mirrors (surface equals camera), NaN/inf propagation, nothing else in the view written.

**Which C files left the product build?** No whole file. The R_MirrorPoint/R_MirrorVector calls in R_MirrorViewBySurface are compiled out on Wasm (IDT3_C_MIRROR restores them).

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 54.8 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 26.5 |
| artifact-guardrails | pass | 0 | 0.5 |
| corpus | pass | 0 | 220.8 |
| checks | pass | 0 | 179.8 |
