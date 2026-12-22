# Attempt 2026-12-22-rescue-2026-12-22-claude-opus-2b9c2b-age

- Branch: `attempt/2026-12-22-rescue-2026-12-22-claude-opus-2b9c2b-age`
- Baseline: `94c5301f4ef2`
- Agent: claude-opus (exit 0)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Session: `a9174104-0d3c-4acd-8bb1-f813e6bb979b`
- Agent time: 567s
- Tokens: in 78, cache read 2,743,565, cache write 87,848, out 24,667
- Cost, imputed API-equivalent, not billed (subscription plans): $1.7451 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-22T19:43:55+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 6.067% static LOC proxy (ours 27414 + shim 5308 vs legacy 506659 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Sprite entities: the quad a sprite entity becomes for the viewer (RB_SurfaceSprite: facing, turned, mirrored, tinted) answered by rust/render, with check

Behavior: Rendering: sprite entities (RT_SPRITE) facing the viewer

Rescue of 2026-12-22-claude-opus-2b9c2b: its agent died with no task, no commits and empty logs, so there was nothing to finish; picked fresh on current main. The top-cost items (huffman, COM_ParseExt, the VM interpreter) are already Rust; what remains of the hot list is GL plumbing tied to the renderer cutover. The backend surface builders are being taken one narrow seam at a time (quad stamp, polygon fans, meshes, grids, beams, fog). RB_SurfaceSprite is the next small pure one beside the merged quad stamp: inputs are view axes, mirror flag, entity origin/radius/rotation/color; output is one quad. Cost is small (one call per sprite entity), validation risk low (bit-exact native check), boundary clean (C keeps VAO switch, overflow flush and batching through the existing stamp seam).

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** Sprite entities (explosion puffs, smoke, flashes, rotated sprites, sprites seen in mirrors) draw exactly as before, bit for bit; nothing else changes.

**Which C structures were not carried over, and what replaced them?** RB_SurfaceSprite's reads of the global backEnd (viewParms axes, isMirror, currentEntity) and its in-place VectorScale/VectorMA on stack vec3_t left/up are not carried over; render::Billboard (centre, radius, rotation, tint) is a value handed to the existing render::Viewer (the same viewer type autosprite uses) and Viewer::billboard returns a render::Quad, which C then stamps through the existing quad seam. The trig is injected as a closure, so the crate stays no_std and the product uses the platform's musl sin/cos as C did.

**Which quirks were kept, and which test covers each?** Unturned sprites skip trig (rotation == 0, -0 included); radians rounded to single precision before sin/cos, sine and cosine rounded to float; mirror subtracts left from zero (a zero stays +0); color is byte times the float reciprocal of 255, not a division. All covered by harness/checks/sprite-entity (faults 1-6 and the bit comparison).

**Which C files left the product build?** None as a file; RB_SurfaceSprite's C body stays compiled but bypassed on Wasm (IDT3_C_BATCH restores it) until the renderer cutover.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 17.2 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 20.4 |
| artifact-guardrails | pass | 0 | 0.5 |
| corpus | pass | 0 | 196.7 |
| checks | pass | 0 | 136.3 |
