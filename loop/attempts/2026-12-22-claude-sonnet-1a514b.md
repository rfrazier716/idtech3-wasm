# Attempt 2026-12-22-claude-sonnet-1a514b

- Branch: `attempt/2026-12-22-claude-sonnet-1a514b`
- Baseline: `bf6902b59e5f`
- Agent: claude-sonnet (exit 0)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Session: `8997d1ee-dc0d-4e9d-9e17-f9d6c39e7a9c`
- Agent time: 175s
- Tokens: in 34, cache read 911,029, cache write 61,177, out 12,398
- Cost, imputed API-equivalent, not billed (subscription plans): $0.4599 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-22T16:03:10+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 5.6% static LOC proxy (ours 25244 + shim 4795 vs legacy 506376 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: View matrix: R_RotateForViewer modelview matrix answered by rust/render, with check

Behavior: Rendering: the camera's world-to-eye (modelview) matrix of a view

Huffman, COM_ParseExt and VM_CallInterpreted are already out of the product; remaining top costs are GL/host-entangled (CL_CgameSystemCalls, RB_StageIteratorGeneric). R_RotateForViewer runs for every view (world, mirror, shadow, cubemap), is pure (origin and axes in, 16 floats out) and completes the view-setup family next to frustum, projection and R_RotateForEntity. Small, low risk, and every renderer scene observes it.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.02% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** Nothing changes for a player: the same matrix to the bit, so the same pictures (renderer-scenes 55 of 55, view-matrix 200k cameras).

**Which C structures were not carried over, and what replaced them?** The C viewerMatrix local filled entry by entry with a separate multiply by the static s_flipMatrix is replaced by a Camera value in rust/render whose world_to_eye builds the rows and flips them in one step; C keeps only resetting tr.or and copying it to the view's world orientation.

**Which quirks were kept, and which test covers each?** Position entries summed in the order -o0*a + -o1*b + -o2*c (rounding depends on it); NaN and infinity pass through; tr.or's other fields stay zero except viewOrigin and identity axes. All covered by harness/checks/view-matrix (odd values in 6k of 200k cameras, 8 faults).

**Which C files left the product build?** No whole file. The R_RotateForViewer matrix part in tr_main.c is compiled out of the product (IDT3_C_VIEWPOINT keeps it as the reference); no retired.toml entry.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 16.8 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 20.4 |
| corpus | pass | 0 | 214.9 |
| checks | pass | 0 | 86.7 |
