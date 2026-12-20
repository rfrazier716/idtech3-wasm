# Attempt 2026-12-20-claude-opus-5edfe0

- Branch: `attempt/2026-12-20-claude-opus-5edfe0`
- Baseline: `7467b53ab082`
- Agent: claude-opus (exit 0)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `48b3ff51-4d39-40bd-bf77-326d32d0f1dd`
- Agent time: 727s
- Tokens: in 2,336, cache read 1,972,913, cache write 181,827, out 44,229
- Cost, imputed API-equivalent, not billed (subscription plans): $2.7431 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-20T14:13:25+00:00

Progress (ours vs legacy C): 79.218% legacy execution eliminated vs fixed baseline (ours share 59.287%, perf ratio 0.5105); 2.893% static LOC proxy (ours 12023 + shim 3000 vs legacy 504250 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Phase 6.4: model tags and bounds in Rust

Behavior: 8. Renderer, queries that return values to guests: LerpTag and ModelBounds (tr_model.c), substitution order #6

The renderer is the earliest unsubstituted behavior, and most of what is left in it draws and waits for the single cutover. LerpTag and ModelBounds return numbers to guests, touch no GL state, and fix-plan 6 asks for them to be checked numerically. Boundary: a model file in, a tag name and two frames in, a placement out. The cost is small (well under 0.1% of legacy execution); the pick is for boundary, low risk, and because the unlinked model renderer needs the MD3/MDR reader. The expensive entries left are drawing code, or CL_CgameSystemCalls, whose weight is the size of its switch and not work done.

Oracle for paths the seeded demo does not exercise: harness/oracles/model-tags: tr_model.c against Rust, on the models of the pack and on generated MD3 and MDR files loaded by the renderer's own RE_RegisterModel; exact comparison, do-nothing stub and faults

Predicted progress delta: 0.05% legacy eliminated. Actual measured: 79.218 (error +79.168 pts)

## Review questions

**What can a player, guest, or peer observe?** Guests (cgame, ui): where a weapon, head or torso is attached to a model in any mix of two frames (CG_R_LERPTAG, and the ui's), and the size of a model (CG_R_MODELBOUNDS). Players see it as models that fit together. Same numbers as C. New: a warning on the console for a model whose frames or tags lie outside its file, which C read out of bounds; and slightly more free memory in CG_MEMORY_REMAINING.

**Which C structures were not carried over, and what replaced them?** mdvTag_t and mdvTagName_t arrays on the hunk, and the search through mdrHeader_t bones per query, were not carried over. Rig replaces both: names, places of all tags per frame, and bounds, the same for MD3 and MDR, so the lookup no longer knows the format. The files are read by formats::model, a checked view that borrows the file. Rigs are an append-only vector, freed when the renderer starts again. model_t, mdvModel_t and the MDR bones remain in C for drawing.

**Which quirks were kept, and which test covers each?** Frames behind the end are the last one; names are exact, in the case of the file, and the first of two counts; for MD3 the names of the first frame count; a fraction outside 0 to 1 extrapolates; axes are normalized after mixing and a zero axis stays zero; an unknown tag gives the identity and 0; bounds are those of the first frame only; tags come from the best level of detail. All in harness/oracles/model-tags, most also in rust/render/tests/rig.rs.

**Which C files left the product build?** No whole file: R_LerpTag, R_ModelBounds, R_GetTag and R_GetAnimTag of tr_model.c, and the part of R_LoadMD3 that copies tags. The rest of tr_model.c loads surfaces for drawing. The first two are in binder/retired.toml.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| forbidden-paths | pass | 0 | 0.0 |
| gate-integrity | pass | 0 | 0.1 |
| check-no-assets | pass | 0 | 0.7 |
| build | pass | 0 | 32.4 |
| smoke | pass | 0 | 14.0 |
| seeded-compare | pass | 0 | 72.4 |
| reference-compare | pass | 0 | 36.9 |
| oracles | pass | 0 | 918.6 |
| measure-progress | pass | 0 | 81.7 |
