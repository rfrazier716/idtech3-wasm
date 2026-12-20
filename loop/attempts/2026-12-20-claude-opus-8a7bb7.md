# Attempt 2026-12-20-claude-opus-8a7bb7

- Branch: `attempt/2026-12-20-claude-opus-8a7bb7`
- Baseline: `e33f2ed4bef6`
- Agent: claude-opus (exit 124)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Agent time: 1800s
- Tokens: tokens unknown
- Cost, imputed API-equivalent, not billed (subscription plans): cost unknown
- Outcome: merged
- Finished: 2026-12-20T07:48:48+00:00

Progress (ours vs legacy C): 51.308% legacy execution eliminated vs fixed baseline (ours share 36.286%, perf ratio 0.7642); 0.894% static LOC proxy (ours 3467 + shim 1062 vs legacy 502320 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Phase 5.1: pk3 lookup and reads in Rust

Behavior: 2. Filesystem / pk3 virtual FS, lookup semantics and packed reads (files.c, unzip.c, ioapi.c), substitution order #3

Earliest unsubstituted behavior in the order. Cheap: measured from call counts on the current main profile build, all filesystem, unzip and inflate code is 0.39% of legacy executed instructions. The expensive entries left are not ready: COM_ParseExt (24.9%) sits inside renderer shader scripts (#6) and script parsing (#9), CL_CgameSystemCalls (7%) is the client host (#8), R_AddWorldSurface and the rest are the renderer, which may only start once vfs is in. So this is the enabling slice for the renderer, collision and sound work. Low risk: deterministic lookups without timing, and the OpenArena packs are a large corpus. Clean boundary: callers use only FS_* functions and file handles; searchpath_t, pack_t and unzFile never leave files.c.

Oracle for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.24% legacy eliminated. Actual measured: 51.308 (error +51.068 pts)

## Review questions

**What can a player, guest, or peer observe?** NOT ANSWERED

**Which C structures were not carried over, and what replaced them?** NOT ANSWERED

**Which quirks were kept, and which test covers each?** NOT ANSWERED

**Which C files left the product build?** NOT ANSWERED

A slice without a real answer to the second question goes back.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| forbidden-paths | pass | 0 | 0.1 |
| gate-integrity | pass | 0 | 0.1 |
| check-no-assets | pass | 0 | 0.8 |
| build | pass | 0 | 35.7 |
| smoke | pass | 0 | 20.7 |
| seeded-compare | pass | 0 | 90.2 |
| reference-compare | pass | 0 | 46.6 |
| oracles | pass | 0 | 812.1 |
| measure-progress | pass | 0 | 213.9 |
