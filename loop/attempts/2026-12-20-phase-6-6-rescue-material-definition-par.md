# Attempt 2026-12-20-phase-6-6-rescue-material-definition-par

- Branch: `attempt/2026-12-20-phase-6-6-rescue-material-definition-par`
- Baseline: `7a5ce797962a`
- Agent: claude-opus (exit 0)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `9528c8fc-ebd3-4dda-9699-6be20932b3c2`
- Agent time: 1688s
- Tokens: in 3,275, cache read 4,830,240, cache write 279,580, out 108,901
- Cost, imputed API-equivalent, not billed (subscription plans): $5.3938 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-20T19:28:52+00:00

Progress (ours vs legacy C): 78.187% legacy execution eliminated vs fixed baseline (ours share 58.081%, perf ratio 0.5203); 3.346% static LOC proxy (ours 14394 + shim 3084 vs legacy 504935 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Phase 6.6 rescue: material definition parser with its oracle, docs, and the zero_alloc test that failed at random

Behavior: Renderer, materials: what a shader definition means (unlinked renderer slice 1)

First slice of the renderer in the order of fix-plan phase 6; the previous attempt merged under this title had only token helpers. Parsing runs at load time and is not a hot path (COM_ParseExt's 24.91% was name lookup, already replaced in 6.1), so the reason is order, not cost: 2D, world and models all need materials as data. The boundary is clean: text and settings in, a value out. Only the renderer may be built unlinked, so nothing is eliminated yet and the prediction is 0.

Oracle for paths the seeded demo does not exercise: harness/oracles/material-parse: ParseShader and FinishShader of the unchanged tr_shader.c against rust/render, on every definition of the packs, 2,079 generated forms and 30,000 random definitions with mistakes; a do-nothing parser and 69 faults have to be caught. Needed because the parser is not linked, so the gate's demo and scenes cannot see it at all.

Predicted progress delta: 0.0% legacy eliminated. Actual measured: 78.187 (error +78.187 pts)

## Review questions

**What can a player, guest, or peer observe?** Nothing changes in the product: the parser is not linked. What it has to get right for the cutover: how every material looks (stages, blending, motion, deforms, sky, fog), its draw order, its surface and content flags, which definitions fall back to the default material, which one ends the session, and the console messages. Pictures are requests, not loaded. The zero_alloc failure was in the test, not in the mixer: a counting artifact, not an allocation of the mixer. Reproduced with the unmodified test binary: 4 of 2000 runs alone, 45 of 1000 pinned to one CPU, 96 of 2000 with 8 at once, always 2 to 4 allocations. A diagnostic build that also counted per thread: in all 113 failures out of 3000 runs the test's thread had 0, the others 2 or 4, of 48, 96, 148 and 608 bytes, which come from libtest's main thread when it starts to wait for the test. The audio crate is no_std and starts no threads. Fix: count the test's own thread; assert that the setup was counted; the assertion of 0 is unchanged. After: 0 failures in 2000 pinned and 3000 parallel runs, and one Box::new per tick put into the loop is still reported (20 allocations). collision and render had the same flaw and the same fix (0 of 3000 each).

**Which C structures were not carried over, and what replaced them?** Not carried over: the globals `shader`, `stages[8]` and `texMods[8][4]` that the parser writes into, and the direct writes to `tr.sun*`, `tr.toneMinAvgMaxLevel` and the sky tables. Instead Definition::read returns an owned value: Material, WorldChanges, requests, notes, outcome. shaderStage_t with its 7 texture bundles is Stage with one list of pictures and one of motions; stateBits is two optional factors, an optional alpha test and two flags; texModInfo_t, deformStage_t and the cgen/agen/tcgen enums with loose fields beside them (constantColor, rgbWave, tcGenVectors) are enums that carry their values, so a wave without wave data cannot be expressed. image_t pointers fetched while parsing are numbered requests; a missing one is an input of a second reading, not a callback. qboolean returns plus printing are Result with three kinds of trouble (skip, refuse, abort), turned into messages in one place. infoParms lost its unused clearSolid. Fixed arrays are vectors; their C limits (8 stages, 4 motions, 3 deforms, 8 pictures) are kept as rules because packs and messages show them.

**Which quirks were kept, and which test covers each?** All are compared by material-parse; tests in rust/render/tests/material.rs: short q3gl2_tonemap line swallows the next (a_short_line_takes_the_next_with_it); missing words keep the values of an earlier line (words_that_are_missing_leave_the_values_of_the_line_before); bad tcMod and deformVertexes still take a slot (motions_and_deforms_with_a_mistake_take_up_a_place); fifth tcMod ends the session (a_fifth_motion_ends_the_session); tcMod is tokenized twice, so quotes there do not hold words together (texture_motions_are_read_twice); refused material keeps what was read, and its sun (an_unusable_material_keeps_what_was_read); GL_ONE GL_ZERO is opaque, a stage without picture still decides about sorting (blending_decides_about_depth_color_and_order); missing picture also removes the one before (what_is_missing_is_found_by_reading_twice); constant colors wrap above 255 but stop at 0, as the C Wasm build converts (bytes_start_over_but_do_not_go_below_zero); sky names cut at 63 (names_of_sky_pictures_are_cut_off); atof's hex, inf and nan (rust/formats/tests/script.rs). Changed on purpose: a bad tcMod does nothing, where C shows what an earlier material left in the static slot.

**Which C files left the product build?** None yet. tr_shader.c still parses in the product until the renderer cutover.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| forbidden-paths | pass | 0 | 0.0 |
| gate-integrity | pass | 0 | 0.1 |
| check-no-assets | pass | 0 | 1.4 |
| build | pass | 0 | 38.6 |
| smoke | pass | 0 | 16.4 |
| seeded-compare | pass | 0 | 91.3 |
| reference-compare | pass | 0 | 46.7 |
| oracles | pass | 0 | 1846.9 |
| measure-progress | pass | 0 | 119.6 |
