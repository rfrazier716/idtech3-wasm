# Attempt 2026-12-22-claude-sonnet-b70c5b

- Branch: `attempt/2026-12-22-claude-sonnet-b70c5b`
- Baseline: `326c5a7fda9e`
- Agent: claude-sonnet (exit 0)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Session: `7b948b87-99e9-421e-ac91-6070a56360fd`
- Agent time: 389s
- Tokens: in 46, cache read 1,250,939, cache write 58,986, out 13,064
- Cost, imputed API-equivalent, not billed (subscription plans): $0.4918 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-22T09:51:22+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 5.163% static LOC proxy (ours 23364 + shim 4184 vs legacy 506054 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Draw surface order (R_RadixSort) answered by rust/render through the binder, with oracle

Behavior: Renderer (behavior 8): draw-surface sort order (tr_main.c R_Radix/R_RadixSort)

The big hot entries (huffman, COM_ParseExt, VM) are already retired; CL_CgameSystemCalls is client host 7.2 and drawing is behind the cutover. R_RadixSort is a pure keyed stable ordering with a clean boundary (array of 12-byte records in, same array ordered out), runs every frame, and has a precise oracle against the C source. Gain on the seeded demo is small: tens of thousands of instructions per frame at most.

Oracle for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.1% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** The order surfaces are drawn in each view, which decides layering of blended surfaces; identical to C (equal keys keep insertion order).

**Which C structures were not carried over, and what replaced them?** The static MAX_DRAWSURFS scratch table and the four byte-bucket passes (count/index tables) are not in the product; replaced by a stable sort on the packed key in render::draw_order, in place over the caller's records.

**Which quirks were kept, and which test covers each?** Stability for equal sort keys (blended-surface layering) and full 32-bit key order, covered by harness/oracles/draw-order against the C text cut from tr_main.c, incl. heavy duplicates and 0 to 5000 surfaces; 6 faults caught. Review trigger on in-place &mut [T] is inherent: the caller owns the array.

**Which C files left the product build?** No whole file; R_Radix/R_RadixSort bodies leave the Wasm product (kept under IDT3_C_ORDER as reference).

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 21.2 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 44.8 |
| corpus | pass | 0 | 676.9 |
| oracles | pass | 0 | 820.7 |
