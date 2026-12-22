# Attempt 2026-12-22-claude-sonnet-8ab7e9

- Branch: `attempt/2026-12-22-claude-sonnet-8ab7e9`
- Baseline: `92e93528f5d6`
- Agent: claude-sonnet (exit 0)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Session: `296b89a4-33bb-4cf8-be7b-6bdb83953a48`
- Agent time: 305s
- Tokens: in 82, cache read 2,843,794, cache write 84,468, out 21,631
- Cost, imputed API-equivalent, not billed (subscription plans): $0.8387 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-22T15:26:07+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 5.506% static LOC proxy (ours 24834 + shim 4665 vs legacy 506303 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Entity placement: R_RotateForEntity answered by rust/render, with check

Behavior: 6.10 Renderer front end: where a model entity sits in the view (model matrix, viewer in model space)

The big costs left (COM_ParseExt in ParseShader, back end stage iterators, CgameSystemCalls) sit in the unlinked renderer cutover or the client host; the linked renderer pieces named in the cost list (world surfaces, marks, culling) are already Rust. R_RotateForEntity runs per entity per view in the front end and per entity in the back end, is pure math on plain floats with a narrow boundary (origin, axes, flag, view matrix in; three matrices/vectors out), and is exactly checkable against C bit for bit. Small slice, small gain.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.05% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** Where each model entity (players, items, doors) sits in the view: model-to-eye matrix, and viewer position in model space for fog/specular. Pictures are unchanged: 55 of 55 renderer scenes match goldens, smoke and timedemo pass.

**Which C structures were not carried over, and what replaced them?** None carried over as structures: the 16-float glMatrix scratch layout, the delta vector and axisLength scalar are replaced by render::Entity/Seat values; C keeps orientationr_t and the sprite case. Not a function-by-function port of the matrix helper: R_RotateForViewer still uses C myGlMultMatrix (render::multiply exists for it).

**Which quirks were kept, and which test covers each?** Rounding order of the 4-term matrix sums and sqrt-based axis scale (only axis[0] length, zero length gives 0) kept bit for bit; covered by harness/checks/entity-placement (200,000 cases, NaN/inf, zero axis, 0 differences, stub and 10 faults caught).

**Which C files left the product build?** None whole; R_RotateForEntity's body is compiled out of the wasm product (IDT3_C_PLACEMENT keeps it as reference). Nothing listed in retired.toml.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 15.1 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 19.5 |
| corpus | pass | 0 | 195.5 |
| checks | pass | 0 | 71.7 |
