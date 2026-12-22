# Attempt 2026-12-22-claude-sonnet-b5e9c9

- Branch: `attempt/2026-12-22-claude-sonnet-b5e9c9`
- Baseline: `b4992104bfeb`
- Agent: claude-sonnet (exit 0)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Session: `b41c22a9-910f-47d7-8212-4cf26344662b`
- Agent time: 207s
- Tokens: in 36, cache read 977,176, cache write 60,769, out 12,800
- Cost, imputed API-equivalent, not billed (subscription plans): $0.4689 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-22T22:02:23+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 6.36% static LOC proxy (ours 28798 + shim 5628 vs legacy 506822 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Box view: matrix and side planes of a view through a box (R_SetupProjectionOrtho) answered by rust/render, with box-view check

Behavior: Rendering: view setup, box-shaped (sun shadow) views

Hot legacy functions (huffman increment, COM_ParseExt, VM interpreter, cgame syscalls) sit in entangled behaviors whose seams are not ready or are already Rust-covered; the next clean boundary in the view-setup family is R_SetupProjectionOrtho (frustum, projection, view matrix, portal, far clip are Rust). Low complexity: 9+3+6 floats in, 16+20 floats out; only runs for sun shadow views so executed-instruction cost is negligible.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** A shadow view's projection matrix and five frustum planes are the same bit for bit; nothing else changes (the corpus never draws sun shadows).

**Which C structures were not carried over, and what replaced them?** The per-plane VectorScale/VectorMA/DotProduct sequence over dest->frustum[] and the separately written matrix cells were not carried over; render::through_box derives the matrix from the box and each side from one (axis, sign, offset) rule and returns them as a value. C keeps plane type and signbits.

**Which quirks were kept, and which test covers each?** Kept, covered by harness/checks/box-view: single-precision arithmetic; inverted boxes (division by zero gives infinities); NaN/inf inputs propagate; no near plane; flag set; sixth frustum plane untouched.

**Which C files left the product build?** No whole file. The R_SetupProjectionOrtho body in tr_main.c is compiled out on Wasm (IDT3_C_ORTHO restores it).

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 22.9 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 21.2 |
| artifact-guardrails | pass | 0 | 0.5 |
| corpus | pass | 0 | 200.7 |
| checks | pass | 0 | 153.5 |
