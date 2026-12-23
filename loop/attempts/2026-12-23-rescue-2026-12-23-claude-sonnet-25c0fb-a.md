# Attempt 2026-12-23-rescue-2026-12-23-claude-sonnet-25c0fb-a

- Branch: `attempt/2026-12-23-rescue-2026-12-23-claude-sonnet-25c0fb-a`
- Baseline: `73f514b4a8d3`
- Agent: claude-opus (exit 0)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `fba4bde6-ce34-460d-8c43-698cd5f8d1ac`
- Agent time: 151s
- Tokens: in 18, cache read 333,954, cache write 30,562, out 3,377
- Cost, imputed API-equivalent, not billed (subscription plans): $0.3789 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-23T12:00:31+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 8.596% static LOC proxy (ours 38164 + shim 9750 vs legacy 509487 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Name patterns: which cvar, command and file names a wildcard means (Com_Filter, Com_FilterPath) answered by rust/vfs (rescue of 2026-12-23-claude-sonnet-25c0fb)

Behavior: 8.1 console: cvarlist/cmdlist wildcards; 5.1 directory listing filters

Rescue: the prior attempt was rejected at admission only for cargo fmt import ordering in rust/vfs/src/lib.rs. Work restored onto current main, formatted, re-verified. Original rationale: top-cost items (huffman, COM_ParseExt, VM interpreter) are already retired or not finishable in one session; rust/vfs already owns the same wildcard language for fdir/completion, so C's second copy (Com_StringContains/Com_Filter/Com_FilterPath) becomes one Rust matcher behind one seam. Narrow, pure boundary; low validation risk; near-zero seeded-demo instruction cost.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** An operator typing cvarlist, cvar_modified, cmdlist with a pattern, or a host directory listing with a filter sees the same names matched, case-insensitively, with the same quirks as before.

**Which C structures were not carried over, and what replaced them?** Com_StringContains' substring scan, Com_Filter's 1024-byte token copy buffer and Com_FilterPath's two 64-byte copy buffers are gone. One matcher in rust/vfs reads names as they are and paths with separators folded and cut at 63 bytes, selected by a reading choice instead of two C functions with a copy step.

**Which quirks were kept, and which test covers each?** Kept: a pattern matches from the start only; a literal after * is matched at its first occurrence only; [[ introduces a literal [; ranges compare as signed chars; names do not fold backslash/colon but paths do and are cut at 63 bytes. Covered by harness/checks/pattern-match and rust/vfs unit tests. Not kept: reading past the end of an unclosed set (undefined in C) and the casesensitive flag, which every caller passes as qfalse.

**Which C files left the product build?** No whole file. Com_StringContains, Com_Filter and Com_FilterPath bodies in common.c are compiled out (IDT3_C_PATTERN reference only); Com_Filter/Com_FilterPath remain as thin forwarding shims to the seam.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 87.8 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 25.5 |
| artifact-guardrails | pass | 0 | 0.5 |
| corpus | pass | 0 | 227.5 |
| checks | pass | 0 | 17.5 |
