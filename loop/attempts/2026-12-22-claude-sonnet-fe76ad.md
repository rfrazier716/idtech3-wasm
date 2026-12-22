# Attempt 2026-12-22-claude-sonnet-fe76ad

- Branch: `attempt/2026-12-22-claude-sonnet-fe76ad`
- Baseline: `22731eccc9b1`
- Agent: claude-sonnet (exit 0)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Session: `743749be-fa90-497e-bf70-5e2916d1c63d`
- Agent time: 241s
- Tokens: in 46, cache read 1,225,437, cache write 61,399, out 12,949
- Cost, imputed API-equivalent, not billed (subscription plans): $0.4977 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-22T22:56:32+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 6.442% static LOC proxy (ours 29083 + shim 5818 vs legacy 506877 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Cube faces: the six look directions of light cube maps and probes (CubeFaceAxes)

Behavior: Renderer: cube map side orientation answered by rust/render

Top-cost functions (huffman, COM_ParseExt, VM interpreter) are already answered by Rust or sit in entangled behaviors; CL_CgameSystemCalls is client host, no ready seam. This is a narrow renderer slice with a clean seam (9 floats) removing two duplicated C tables. Tiny share of baseline instructions; the seeded demo does not render cube maps.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** Which way each of the six faces of a dynamic-light cube map or reflection probe is rendered; a guest sees correct light/probe orientation.

**Which C structures were not carried over, and what replaced them?** Two duplicated 6-case switch tables (dlight cube maps and probe sides) are replaced by one function render::cube_face returning an optional [forward,right,up]; C keeps only the call.

**Which quirks were kept, and which test covers each?** Out-of-range side leaves the axes untouched (C switch fall-through); covered by cube-face with a marker-filled axes for sides -8..15.

**Which C files left the product build?** None; the C table stays in tr_main.c under IDT3_C_CUBEFACE as the reference.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 59.5 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 24.6 |
| artifact-guardrails | pass | 0 | 0.5 |
| corpus | pass | 0 | 211.3 |
| checks | pass | 0 | 179.2 |
