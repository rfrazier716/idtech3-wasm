# Attempt 2026-12-22-rescue-2026-12-22-claude-sonnet-c2be4c-g

- Branch: `attempt/2026-12-22-rescue-2026-12-22-claude-sonnet-c2be4c-g`
- Baseline: `15ae7961065e`
- Agent: claude-opus (exit 0)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `c90b6c80-5b61-44d3-927c-8f3eb71900a4`
- Agent time: 175s
- Tokens: in 32, cache read 673,472, cache write 38,066, out 6,560
- Cost, imputed API-equivalent, not billed (subscription plans): $0.5706 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-22T21:52:13+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 6.346% static LOC proxy (ours 28741 + shim 5600 vs legacy 506801 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Far clip: how far a view's depth reaches (R_SetFarClip) answered by rust/render, with far-clip check (rescue of 2026-12-22-claude-sonnet-c2be4c)

Behavior: Rendering: view setup, far depth limit of a world view

Rescue: the prior attempt failed only artifact-guardrails because LLVM folded its sqrt((double)float) extern into an undeclared sqrtf import. Same slice, now calling sqrtf explicitly (bit-identical: a float's root taken in double and rounded back is sqrtf) and declaring it as a rust-to-c seam. Next small enabling step in the view-setup family (frustum, projection, view matrix, portal already Rust); R_SetFarClip runs once per view over 8 corners, so the cost is tiny next to the hot list (mostly entangled with the cgame syscall/huffman seams); low complexity, clean boundary: 9 floats in, 1 float out.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.01% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** A world view's far depth limit (and so the projection depth rows and frustum far plane) is the same bit for bit; nothing else changes.

**Which C structures were not carried over, and what replaced them?** The 8-iteration corner loop with branchy per-axis selection of visBounds[0/1] into a temporary vec3 was not carried over; render::far_clip precomputes per-axis squared reach to either end of the box and picks the best of the 8 sums by corner index bits, with the platform's single-precision root passed in.

**Which quirks were kept, and which test covers each?** Kept, covered by harness/checks/far-clip: single-precision sums; root in double rounded to single (= sqrtf); NaN corner distances never count as farthest (zero if none); swapped box corners; the no-world view stays 2048 in C (the early return before the Rust call).

**Which C files left the product build?** No whole file. The R_SetFarClip body in tr_main.c is compiled out on Wasm (IDT3_C_FARCLIP restores it).

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 20.4 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 21.1 |
| artifact-guardrails | pass | 0 | 0.5 |
| corpus | pass | 0 | 201.0 |
| checks | pass | 0 | 154.4 |
