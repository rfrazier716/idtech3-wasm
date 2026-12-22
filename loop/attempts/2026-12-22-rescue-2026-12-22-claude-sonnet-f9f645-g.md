# Attempt 2026-12-22-rescue-2026-12-22-claude-sonnet-f9f645-g

- Branch: `attempt/2026-12-22-rescue-2026-12-22-claude-sonnet-f9f645-g`
- Baseline: `910f74a81fec`
- Agent: claude-opus (exit 0)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `2586b22d-4293-42b9-96c0-b19b4baa4835`
- Agent time: 190s
- Tokens: in 42, cache read 1,059,300, cache write 50,814, out 8,703
- Cost, imputed API-equivalent, not billed (subscription plans): $0.7926 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-22T15:44:27+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 5.557% static LOC proxy (ours 25085 + shim 4709 vs legacy 506321 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Rescue: Text tokenizer: COM_ParseExt answered by rust/formats, with check (product-only define)

Behavior: Text parsing: one-token reader behind shader/menu scripts, map entities, cvar and command text

COM_ParseExt is 24.91% of legacy executed instructions (12.7M calls), the largest remaining linked cost; narrow pure boundary (text+position in, token+position+line counters out), quirks exactly checkable. Prior attempt f9f645 passed corpus but broke the impact-marks check (and would break ~20 other checks) because it gated on __wasm__, so every emcc check build of q_shared.c without the Rust library called an undefined idt3_rs_parse_token. Rescue gates on IDT3_RUST_PARSE, set only for the product in shared_sources.cmake (same pattern as IDT3_RUST_BOXSIDE).

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 20.0% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** Nothing changes for a player: shader scripts, menus, map entity strings and console text split into the same tokens, with the same line numbers in warnings. Map smoke passes; impact-marks and material-scripts checks (which compile the C reference q_shared.c) pass again with 0 differences.

**Which C structures were not carried over, and what replaced them?** The pointer-walking loop with the SkipWhitespace helper and in-place com_lines mutation is replaced by a Text trait (reads up to the NUL, never strlen of the whole file) and a Lines value returned to the caller; one scan matching on the byte pair, comments and whitespace in one loop. C keeps only the com_token buffer and counters as statics.

**Which quirks were kept, and which test covers each?** Bytes from 0x80 are word characters (unsigned wasm char); tokens cut at 1023 bytes with the rest skipped; a quote cut off by the NUL returns a position one past it; no-break mode returns an empty token with tokenline 0; lines count in /* */ comments and quoted strings. All covered by harness/checks/token-parse (3 seeds, ~420k calls, 0 differences, 6 faults + stub caught).

**Which C files left the product build?** No whole file; the COM_ParseExt body and SkipWhitespace are compiled out of the product (IDT3_RUST_PARSE, set only in engine/cmake/shared_sources.cmake). The C stays as the reference for check builds, which no longer break.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 9.0 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 26.3 |
| corpus | pass | 0 | 194.3 |
| checks | pass | 0 | 113.4 |
