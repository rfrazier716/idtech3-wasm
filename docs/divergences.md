# Divergence ledger

Every place where the Rust engine knowingly behaves differently from the
C reference (the all-C Wasm build), or where a difference is on the table
and not yet decided. This is prose for people. It does not drive any
check. `docs/coverage.md` says what is checked; this file says what we
chose not to match, and why.

Rules for this file:

- An entry exists only if someone decided it, or a decision is requested
  and the entry says so. Unrecorded differences are bugs, not entries.
- "Quirks are behavior" (AGENTS.md): when Rust copies a C oddity, that is
  not a divergence. Those are listed at the end so nobody reopens them by
  accident.
- Line numbers are from the tree at this commit. If they drift, search
  for the function named beside them.
- A decision stays reversible unless it says otherwise. Each entry names
  what turning it over would cost.

Status words: **accepted** (decided, in the product), **applied**
(decided and the reference was changed to agree), **open** (a decision is
requested and a default is in force), **planned** (decided; the code lands
in a named slice).

| ID | Title | Status | Observed by |
|---|---|---|---|
| [DV-01](#dv-01-portal-far-the-out-of-range-portal-is-drawn-once) | `portal-far`: an out-of-range portal is drawn once | applied | `renderer-scenes` |
| [DV-02](#dv-02-an-unreadable-ban-line-is-listed-as-the-empty-string) | An unreadable ban line is spelled as `""` | planned (M2.4a) | none |
| [DV-03](#dv-03-anaglyph-stereo-is-missing-after-the-flip) | Anaglyph stereo missing | open | none |
| [DV-04](#dv-04-debug-overlays-are-missing-after-the-flip) | Debug overlays missing | open | none |
| [DV-05](#dv-05-sprite-and-beam-lighting-reads-stale-slot-state-not-the-grid) | Sprite lighting follows C's stale slot, not the light grid | open (default: keep C) | `renderer-scenes` |
| [DV-06](#dv-06-the-renderer-post-chain-is-not-ported) | Post chain (HDR, SSAO, shadow maps, cubemaps) not ported | accepted | `renderer-scenes` |
| [DV-07](#dv-07-op_cvfi-rounds-like-the-wasm-build-not-desktop-x86) | `OP_CVFI` rounds, as the Wasm build does | accepted | `qvm-opcodes`, `qvm-runtime` |
| [DV-08](#dv-08-one-millisecond-clock-read-per-connectionless-packet) | One clock read per connectionless packet | accepted | none |

Known check failures that are not divergences are in
[Known failures](#known-failures-that-are-not-divergences).

---

## DV-01 `portal-far`: the out-of-range portal is drawn once

**C behavior.** When a portal surface lies beyond `portalRange` (700
units), no portal sub-view is rendered. The C renderer still draws the
portal quad twice. `SurfIsOffscreen` fills the shared `tess` buffer to
test the quad against the clip planes, then returns without emptying it.
The next `RB_DrawSurfs` sees `tess.numIndexes != 0` and flushes that stale
quad with the previous frame's matrices, before the depth clear. The
normal pass then blends the quad again on top. The result is an exact
double alpha-blend of the portal material (`255·v·(2-v)`; for example
138, 206, 160 become 201, 246, 220 at x = 300, 315, 330 on row 240).

**Rust behavior.** The quad is drawn once. The Rust renderer has no shared
`tess` buffer for the offscreen test to leave dirty.

**Why accepted.** The double draw is an upstream ioquake3 bug. Nothing in
play depends on it, and reproducing it would mean emulating a dangling
buffer and stale matrices for the sake of one scene. All other portal
scenes (`portal-near`, `portal-turned`, `portal-spinning`) have 0 pixels
off by more than 16.

**Decision.** Option 1 of the "Decision … `SurfIsOffscreen`" item in
`docs/render-cutover-progress.md` (line 120, M2 notes), applied under
"portal-far (decision applied, with proof)" (line 300). Mentioned as a
known failure in `docs/server-campaign-plan.md:90` and `:1221` (D7).

**What was done to the reference.** `SurfIsOffscreen` in
`engine/code/renderergl2/tr_main.c:1480` is now a wrapper around
`SurfIsOffscreenFilling` (line 1377) that empties `tess` after the check,
so the C build draws once too. Marked `idtech3-wasm:`. The Rust product
and the corrected C build match at full size on 55 of 55 scenes, and
`harness/checks/renderer-scenes/golden.json` has the corrected
`portal-far` line.

**Rust source.** `rust/render/src/portal.rs:117` (`look_through`, the
portal decision), `rust/render/src/scene3d.rs` (the draw of portal
surfaces).

**C source.** `engine/code/renderergl2/tr_main.c:1377` and `:1480`
(`SurfIsOffscreenFilling`, `SurfIsOffscreen`), `:1541` (the caller in
`R_MirrorViewBySurface`); `engine/code/renderergl2/tr_backend.c:901` (the
`if ( tess.numIndexes ) RB_EndSurface();` that flushes the leftover quad).

**Observed by.** `harness/checks/renderer-scenes` (scene `portal-far`,
`scenes.py:222`, `golden.json:32`).
The corpus S7 scenes still compare against the cached golden recorded
from the uncorrected C renderer, so S7 fails on `portal-far` only, until
the operator bumps the corpus and re-records from the corrected build or
the Rust product. Recording from the frozen original brings the bug back.

**If overturned.** To restore the double draw, Rust would have to carry a
"leftover portal quad" state across the frame boundary and draw it with
the previous frame's matrices, for the single case where a portal is
rejected as offscreen. The `golden.json` line and the C correction in
`tr_main.c` would both be reverted. The corpus S7 golden would then be
right as it stands.

---

## DV-02 An unreadable ban line is listed as the empty string

**C behavior.** `serverBans` is a zeroed global. `SV_RehashBans_f`
(`sv_ccmds.c:1054`) keeps a slot even when its line's address does not
read, and `NET_StringToAdr` sets that slot's address to `NA_BAD`
(`net_chan.c:568`). The slot keeps its old exception flag and subnet
(zero if never written), and the count includes it. This happens for
every unreadable line, not only a slot nobody wrote. `NET_AdrToString`
(`net_ip.c:463`) assigns its `static char s[]` only for loopback, bot,
IPv4 and IPv6. For `NA_BAD` it returns whatever the last call anywhere in
the process left there. So `listbans` (`sv_ccmds.c:1557`), the saved file
(`SV_WriteBans`, `:1111`) and `bandel <num>` ("Deleting ban …") print the
text of whichever address was formatted last, which also changes from one
loop iteration to the next in `listbans`.

**Rust behavior.** `Lobby` keeps the slot as `Family::Other`, counted,
never matching a connect (as in C), with its kept exception flag and
subnet. It spells the slot as the empty string in `listbans`, the saved
file and `bandel`. An empty address written to the file (`0  32`) reads
back as unreadable again, so a save and rehash keeps the slot.

**Why accepted.** The C text is process state, not a property of the ban
list. Carrying it would mean mirroring a `NET_AdrToString` global across
every caller of that function, which the plan forbids (section 2.6) and
which E7 rules out because Rust never formats an address. The empty
string is also what C prints when nothing has been formatted since
process start, so it is the one value that is sometimes exactly right.

**Decision.** Plan M2.4 **D1** (`docs/server-campaign-plan.md:771`,
amendment at `:43`), decided in "Escalation E-M2.4 decided"
(`docs/server-campaign-progress.md:1020`, D1 at `:1027`). The escalation that raised it
is at `docs/server-campaign-progress.md:937` (the first proposal was
narrower, and the decision widened it to every unreadable line). Recorded
in `docs/coverage.md:55`. Companion decision D2 (`rehashbans` has no
running check) is not a divergence; see below.

**Rust source.** `rust/server/src/lobby.rs:855` (`Bans`), `:895`
(`read_bans`, whose comment at `:885` states the rule; the body is
scaffold until M2.4a), `:2427` (the ignored test
`an_unreadable_rehash_line_keeps_the_slot_and_spells_it_empty`),
`rust/server/src/bans.rs:57` (`Family::Other` never matches).

**C source.** `engine/code/server/sv_ccmds.c:1054` (`SV_RehashBans_f`),
`:1111` (`SV_WriteBans`), `:1557` (`SV_ListBans_f`);
`engine/code/qcommon/net_ip.c:463` (`NET_AdrToString`);
`engine/code/qcommon/net_chan.c:566` (`NA_BAD` on a failed
`NET_StringToAdr`).

**Observed by.** None, by design. The ban checks (`ban-list`, `ban-file`,
`ban-listing`) stub `NET_AdrToString` to return `""` for `NA_BAD`
(`harness/checks/ban-file/driver.c:100`,
`harness/checks/ban-list/driver.c:86`), so the C and Rust sides agree
there. A check cannot observe the divergence without reading the process
state it is about. The Rust side lands in M2.4a, so until then this is a
decision with a scaffold test, not shipped behavior.

**If overturned.** `BanFacts` would need a `last_text: &[u8]` carrying the
buffer, and every `NET_AdrToString` call in the product would have to feed
it. That reverses the rule that Rust never formats an address (E7), and
the check stubs would have to mimic the buffer too. The frontier rejected
this as a workaround for uninitialised state. A cheaper reversal is to
spell the slot as a fixed word instead of `""`; that is one constant, but
it would change the saved file's meaning.

---

## DV-03 Anaglyph stereo is missing after the flip

**C behavior.** With `r_anaglyphMode` set, the backend draws each eye
with a color mask (`R_SetColorMode`, `tr_cmds.c:503`, driven by
`RE_SetColorMask`), producing red/cyan and similar stereo pictures.

**Rust behavior.** Not implemented. The `Gpu` trait has a `color_mask`
call (`rust/render/src/gpu.rs:189`, real in `binder/src/gl.rs:423`, a
no-op in the mock at `gpu.rs:388`), but nothing issues it for stereo, and
there is no `r_anaglyphMode` handling. The cvar does not exist in the
product after the flip.

**Why accepted (proposed).** It is reachable only through an archived
cvar a player sets deliberately, and the corpus never sets it. It is
deferred, not dropped: a port is planned.

**Decision.** Requested, not yet made. The recommendation is to accept
the gap at the flip and port later (`docs/render-cutover-progress.md:246`
and item 3 at `:385`, milestone 4 decision record). Until decided, this
entry is open and the default is "missing".

**Rust source.** `rust/render/src/gpu.rs:189` (the call a port would use).

**C source.** `engine/code/renderergl2/tr_cmds.c:436` to `:526` (mode
switching and the per-eye color mask); `tr_init.c:1389` (the cvar).

**Observed by.** None. The corpus and `renderer-scenes` never set the cvar.

**If overturned.** If it must ship at the flip, port the stereo-frame
command path and the per-eye color masks, and add a scene to
`renderer-scenes` with a new golden (the C baseline can produce it).

---

## DV-04 Debug overlays are missing after the flip

**C behavior.** Cheat-protected cvars `r_showtris`, `r_shownormals`,
`r_showImages`, `r_speeds`, `r_measureOverdraw` and `r_debugSurface` draw
triangle outlines, normals, a texture sheet, per-frame counters, an
overdraw measure and a picked-surface dump.

**Rust behavior.** None of them is implemented. The cvars are not
registered, so a player or script gets an unknown-cvar result.

**Why accepted (proposed).** They need `cheats` or an archive cvar set on
purpose, are unobserved by every gate, and are not needed for play.
Deferred, not dropped.

**Decision.** Requested, same item as DV-03
(`docs/render-cutover-progress.md:246` and `:385`). Recommended: accept
for now, port later (milestone 4 follow-up).

**Rust source.** None yet.

**C source.** `engine/code/renderergl2/tr_shade.c:1855` (`r_showtris`),
`tr_backend.c:1250` (`RB_ShowImages`), `tr_backend.c:691` and `:707`
(`r_speeds`), `tr_main.c:1949` (`r_debugSurface`), cvars at
`tr_init.c:189`, `:191`, `:71`, `:85`, `:217`.

**Observed by.** None.

**If overturned.** Port the overlays individually. They are small draw
paths on top of the existing batches. Each would want a scene in
`renderer-scenes`.

---

## DV-05 Sprite and beam lighting reads stale slot state, not the grid

This one is a **kept quirk**, not a divergence from C. It is listed
because the alternative would be one, and the choice is open.

**C behavior.** `R_AddEntitySurface` (`tr_main.c:1779`) never lights
sprites, beams, lightning or rails (`RT_SPRITE`, `RT_BEAM`, `RT_LIGHTNING`,
`RT_RAIL_*` skip `R_SetupEntityLighting`). `RE_AddRefEntityToScene`
(`tr_scene.c:209`) does not reset `ambientLight`. A material with
`rgbGen lightingDiffuse` on a sprite (for example `railExplosion`)
therefore shows whatever the last *lit* entity left in the same
`backEndData->entities[i]` slot, possibly from an earlier scene.

**Rust behavior.** Same. `Renderer::slot_lighting` keeps the lighting per
entity slot across frames and scenes, and unlit entities read it.

**Why kept.** It makes `explosions` match the C baseline. Quirks are
behavior.

**Decision.** Kept by default; the choice to change it is requested in
`docs/render-cutover-progress.md:391` (item 5, "Sprite lighting quirk
kept"). The alternative is to light sprites from the light grid.

**Rust source.** `rust/render/src/renderer.rs:275` (`slot_lighting`),
`rust/render/src/scene3d.rs:619` (the write after lit entities) and `:761`
(the read for unlit ones).

**C source.** `engine/code/renderergl2/tr_main.c:1779` to `:1860`
(`R_AddEntitySurface`), `engine/code/renderergl2/tr_scene.c:209`,
`tr_shade.c:1330` (the backend read of `ambientLight`).

**Observed by.** `renderer-scenes` scene `explosions`.

**If overturned.** Lighting sprites from the grid changes `explosions`
visibly (the picture stops depending on what rendered before it). It
would be a new, deliberate divergence: the stale-slot state could be
deleted, the `explosions` golden re-recorded, and the C baseline would
no longer match that scene. It would also make the picture independent
of render history, which the stale slot is not.

---

## DV-06 The renderer post-chain is not ported

**C behavior.** `renderergl2` has an HDR render target with tone map and
auto exposure, bloom and sun rays, SSAO, depth prepass, sun and
projected shadow maps, cubemaps and MSAA resolve. On the WebGL2 reference
all of it is gated on `glRefConfig.framebufferObject`, which is false:
`GLimp_InitExtraExtensions` (`tr_extensions.c`) jumps to `done` for
`qglesMajorVersion >= 3` before probing `GL_ARB_framebuffer_object`.
None of it ever ran in the reference build.

**Rust behavior.** Not implemented, and draws straight to the back
buffer, as the C reference does.

**Why accepted.** Parity: the reference never runs the chain, so adding
it would make every Rust picture differ from the C build. This is a
divergence from a *desktop* build of renderergl2, not from the reference.

**Decision.** "Decision (reversible)" in the Milestone 4 record,
`docs/render-cutover-progress.md:211` to `:246`, and item 4 at `:389`.

**Rust source.** None, by design. The `Gpu` trait has no framebuffer
calls (`rust/render/src/gpu.rs`).

**C source.** `tr_fbo.c`, `tr_backend.c:1549` (`RB_PostProcess` returns
early), `:1156`, `:920`; `tr_scene.c:492`; `tr_shade.c:1766`;
`tr_bsp.c:3031`; `tr_backend.c:1769`.

**Observed by.** `renderer-scenes` (the 55 scenes match the C baseline
without it).

**If overturned.** A new feature built on the Rust renderer, with its own
golden pictures. WebGL2 supports framebuffer objects and
`EXT_color_buffer_float`, and adding calls to the `Gpu` trait is
additive. It would not be part of the cutover and would not match the C
baseline.

---

## DV-07 `OP_CVFI` rounds like the Wasm build, not desktop x86

**C behavior (reference).** Float-to-int conversion uses `Q_ftol`, which
is `lrintf` in the Wasm build (`q_shared.h:466`): ties to even,
saturating, `NaN` becomes 0. Desktop x86 builds define it as `qftolsse`
(`q_shared.h:448`) and truncate.

**Rust behavior.** Matches the Wasm build: `Opcode::CvFI` rounds ties to
even (`rust/qvm/src/activation.rs:274`).

**Why accepted.** The reference is the Wasm build, not desktop Quake 3,
and there is no legacy interop to preserve.

**Decision.** `docs/qvm-opcodes.md:12` (section 1, "Accepted Divergence
from Desktop x86 Quake 3"), `docs/behavior-tree.md:283`,
`docs/fix-plan.md:20` and `:229`. Do not change the C reference.

**Rust source.** `rust/qvm/src/activation.rs:274` (the opcode),
`:284` (the tie-to-even helper), `rust/qvm/tests/guest_calls.rs:198`.

**C source.** `engine/code/qcommon/vm_interpreted.c:933`,
`engine/code/qcommon/q_shared.h:448` and `:466`.

**Observed by.** `harness/checks/qvm-opcodes`, `harness/checks/qvm-runtime`.
They compare Rust against the Wasm C interpreter, so they confirm the
agreement, not the divergence from desktop.

**If overturned.** Switching to truncation would change every QVM module
that converts a float at a tie or fractional value, and both the C
reference and the checks would have to change with it. No existing QVM
module is known to depend on desktop truncation.

---

## DV-08 One millisecond-clock read per connectionless packet

**C behavior.** `Sys_Milliseconds()` is read up to three times while one
connectionless packet is handled: the flood lookup, the flood charge, and
the outbound or rcon bucket. Challenges read `svs.time`.
(`engine/code/server/sv_main.c:452` and `:534` are two of the reads.)

**Rust behavior.** The caller reads `Sys_Milliseconds()` once per packet
and passes `Clock { ms, server_time }` (`rust/server/src/lobby.rs:83`).
The product call is at `engine/code/server/sv_main.c:1085`.

**Why accepted.** It is visible only if the millisecond clock ticks
inside one packet's handling. C does not pin that either, and the
harness's frame-stepped clock never produces it.

**Decision.** Plan E9 (`docs/server-campaign-plan.md:416`), noted at
`docs/server-campaign-progress.md:197`. The plan said to record it in
`docs/coverage.md` under the connectionless row when M2.3 landed; the
row does not carry it yet, and this entry is that record.

**Rust source.** `rust/server/src/lobby.rs:83` (`Clock`) and the
`clock: Clock` parameter of each entry point (for example `:248`).

**C source.** `engine/code/server/sv_main.c:452`, `:534`, `:1085`.

**Observed by.** None. No harness clock can distinguish it.

**If overturned.** `Clock.ms` would become a callback or a small array
of reads, and `idt3_rs_sv_lobby_packet` would need the host to answer
each. A real-time flood limiter might see a difference only under a
packet that straddles a millisecond tick.

---

## Known failures that are not divergences

These fail or are open in the gate but are not Rust-versus-C behavior
choices.

- **S7 `portal-far`.** Cached-golden mismatch; see DV-01.
- **S8 `virtual-clock` wall-clock subcheck.** Fails on this host for
  every build, C included, so it says nothing about Rust. The check's
  timing assumption needs a look
  (`docs/server-campaign-plan.md:92`,
  `docs/render-cutover-progress.md:396`, check:
  `harness/checks/virtual-clock/`).
- **S4/S5 "match did not finish" at a load average above about 15.**
  Host contention; rerun at load below 8
  (`docs/server-campaign-plan.md:93`-`94`).

## Differences that look like divergences but are not

Recorded so they are not reopened.

- **Route complaints on a matched seat (E2) and `squeezed` past the
  datagram (E5).** C and Rust agree
  (`docs/server-campaign-plan.md:349` and `:376`,
  `docs/server-campaign-progress.md:190` and `:193`).
- **`rehashbans` has no running check (M2.4 D2).** `SV_RehashBans_f`
  never reads `com_sv_running`, so the Rust `Rehash` must work when the
  server is not running. C is the spec, so this is a copy
  (`docs/server-campaign-plan.md:796`).
- **`ipAuthorize` from an `NA_BAD` sender while the authorize address is
  unresolved.** An unreachable nit: sockets never deliver `NA_BAD`
  (`docs/server-campaign-progress.md:658`, `rust/server/src/lobby.rs:558`).
- **`orders.rs` making `atoi` `pub(crate)`.** A code-structure deviation
  accepted in review, not a behavior one
  (`docs/server-campaign-progress.md:627`).
- **Fog color quantized to bytes, not floats** (`fog-inside`). A fix to
  match C, not a divergence
  (`docs/render-cutover-progress.md:173`).
