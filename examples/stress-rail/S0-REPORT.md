# S0 report: spec, map skeleton, ceiling spikes

Executed 2026-12-26 in `~/workspace/idtech3-stress` on branch
`stress-rail-campaign` (base 73b4319). Commands below are literal;
outputs are summarized with the numbers that matter. Nothing here
was ticked without running.

## Deliverables

- `spec.md` — mechanical contract for both implementations.
- `spec.json` + `tools/gen_spec.py` — shared constants, generating
  `generated/spec_constants.h` and `generated/spec_constants.rs`.
- `map/make-map.py` driving caulk-mcp, `map/stressrail.map`,
  `map/stressrail.caulk.json`.
- `entities.json`, `README.md`, this report.
- BSP is build output under `build/` (gitignored), never committed.

Generator verification, run:

```
$ python3 tools/gen_spec.py
wrote .../generated/spec_constants.h and .../generated/spec_constants.rs (37 constants)
$ python3 tools/gen_spec.py --check
check ok
$ python3 tools/gen_spec.py --self-test
self-test ok: committed files match spec.json; mutated copies rejected by --check logic
```

The self-test is the negative test: it mutates
`STRESS_MOVERS_DEFAULT` 64 -> 65 in temp copies of both generated
files and proves the check logic rejects both, and that the
committed files pass.

## Spike a: caulk authorship and map2bsp at scale

Caulk route works at stress-map scale, fast. `python3
map/make-map.py` against `~/workspace/caulk/target/debug/caulk-mcp`:

```
caulk check: passed=False errors=5 warnings=0
  finding: T0_UNKNOWN_ENTITY info_stress_zone (x5, one per zone marker)
wrote map/stressrail.map (61409 bytes)
wrote map/stressrail.caulk.json (466040 bytes)
caulk: 104 add_box brushes, 122 tool calls, 0.34s wall
```

The 5 check errors are exactly the expected pack seam:
`info_stress_zone` is this game's classname, not declared in
caulk's OpenArena pack, same as `func_pushcube` in push-cube. No
other findings. No fallback to a deterministic script was needed
or used; the map is caulk-authored.

Compile with push-cube's compiler, unmodified, no copy or extension
needed:

```
$ python3 ../push-cube/tools/map2bsp.py map/stressrail.map build/stressrail.bsp
map/stressrail.map -> build/stressrail.bsp (336020 bytes)
  model *0: mins=[-528.0, -400.0, -16.0] maxs=[4624.0, 400.0, 400.0] surfaces=624 brushes=104
  brushes=104 surfaces=624 shaders=[4 textures] lightgrid=[81, 13, 4]
$ python3 ../push-cube/tools/map2bsp.py --check build/stressrail.bsp
  entities: 1143 (lump bytes)  planes: 216  nodes: 1  leafs: 1
  leafbrushes: 104  brushes: 104  surfaces: 624  vis_clusters: 1
  structural check: OK
```

17 entities in the map: worldspawn, 10 lights, 5 zone markers,
1 spawn. One leaf, one vis cluster, as designed.

Scale headroom, spike only (synthetic 2000-box map generated in
/tmp, not committed): map2bsp compiled 2000 brushes / 12000
surfaces to a 3,935,204-byte BSP in 4.8 s wall. The compiler is
not the constraint at our scale. The real cost of brush count is
runtime: one leaf means every trace tests every world brush, so
the map stays at 104 brushes and trace load comes from entity
counts, which are cvars. That tradeoff is now in spec.md.

## Spike b: snapshot cap behavior

Source evidence, product path is the Rust server:

- `MAX_SNAPSHOT_ENTITIES` is 256: `engine/code/qcommon/qcommon.h:129`,
  mirrored `rust/server/src/frame.rs:92`.
- Candidates are built in entity number order, linked entities
  only, `SVF_NOCLIENT` flagged hidden:
  `rust/server/src/frame.rs` candidate loop (from line ~500).
- Selection (`rust/server/src/sight.rs`, `Picker::pick` /
  `Walk::look_from`): hidden and audience-filtered entities never
  go; broadcast always goes; others go when an area they touch is
  joined to the eye's area and a cluster is in the eye's PVS. In
  our one-leaf, one-cluster map every linked non-hidden entity
  qualifies. Picks are taken in traversal (entity number) order;
  past the limit, picks are silently dropped: `if picked.len() <
  self.limit { picked.push(...) }`, with the entity still marked
  seen. The module doc at `sight.rs:1-18` states the same rules.
  The C reference (`engine/code/server/sv_snapshot.c:364`,
  `SV_AddEntToSnapshot`) has the identical silent-discard rule.
- The viewer's own entity is never picked (it rides playerState).

Implication, now normative in spec.md: with all zones linked, the
default counts total 513 snapshot candidates and everything past
the 256 lowest entity numbers silently vanishes, including most
of the stress room. So zones are gated: only the active zone is
linked. Zone 4 budget: 240 visible default, clamped at 248, plus
player (not counted) plus at most 7 temp entities = 255 worst
case under the cap. Allocation order is spec'd because it decides
truncation winners when cvars ramp counts past the cap, and the
cgame checkpoint hash exists to catch truncation the game cannot
see. Counts remain meaningful; no scope defect, but the plan's
original "all zones live at once" reading would have been broken,
and the spec now says so explicitly.

## Spike c: asset names

Checked by listing pk3 contents (zip namelist) in a fetched
OpenArena set at `~/workspace/idtech3-wasm/dist/baseoa/` (this
worktree has no `dist/` yet). Every name spec.md plans to use
exists in the full fetched set; most do not exist in the minimal
harness pack:

| Asset | Full OA | Harness pack |
|---|---|---|
| textures/base_wall/concrete.jpg | yes | no |
| textures/base_wall/concrete_dark.jpg | yes | no |
| textures/base_floor/concrete.jpg | yes | no |
| textures/base_trim/xred1_2.jpg | yes | no |
| models/players/sarge/lower.md3 | yes | yes |
| models/ammo/grenade1.md3 | yes | no |
| models/ammo/rocket/rocket.md3 | yes | no |
| sound/weapons/grenade/hgrenb1a.wav | yes | no |
| sound/weapons/grenade/grenlf1a.wav | yes | no |
| sound/weapons/rocket/rocklf1a.wav | yes | no |
| sound/weapons/rocket/rocklx1a.wav | yes | no |
| sound/weapons/machinegun/machgf1b.wav | yes | no |
| gfx/misc/flare.jpg | yes | yes |
| sprites/le/smoke1.tga | yes | yes |

Note the rocket model is `models/ammo/rocket/rocket.md3`; the
guessed `models/weapons2/rocketl/rocketl.md3` is the launcher, and
`models/ammo/rocketam.md3` does not exist (it is
`models/powerups/ammo/rocketam.md3`). Push-cube already ships
textures the harness pack lacks, so missing names degrade to
fallback shaders rather than failing, but a stress example whose
models and sounds silently fall back would measure the wrong
thing. Flagged for S1: run with full fetched assets, or extend
`tools/make-harness-pack.py` (outside this campaign's diff scope).
No name in spec.md is unverified against full OpenArena.

## Spike d: guest ceilings and entity arena estimate

- Guest memory: `MEMORY_BYTES = 2 * 1024 * 1024`,
  `tools/wasm2qvm/build_guest.py:34`; shadow stack 64 KiB at
  line 35. No CLI flag to change either (hardcoded constants,
  used at lines 72 and 76).
- q3asm segment cap: `MAX_IMAGE 0x400000` (4 MiB),
  `engine/code/tools/asm/q3asm.c:138`, enforced at lines 507/520.
- Entity arena: push-cube's Rust game allocates 1024 `Gentity`
  records in a 768 KiB arena (about 540 bytes per record including
  the module-private tail). At spec defaults this game allocates
  1 + 64 + 128 + 48 + 32 + 240 + 384 + 64 = 961 entities, inside
  `ENTITYNUM_MAX_NORMAL` (1022) with the same 1024-record arena
  shape: roughly 553 KiB of the 2 MiB guest memory, leaving
  headroom for clients, configstrings, and heap. The C guest's
  static `g_entities[MAX_GENTITIES]` is the same order. Neither
  ceiling binds at default counts; the cvar ramps in S3/S4 exist
  to find where they do, and `stress_thinkers` is the knob that
  can push allocation into the cap first.
- Module size: no guest code exists yet, so no size claim. The
  known reference points are push-cube Rust qagame about 2.8x C
  and cgame about 1.6x C; S4 measures this game.

## Defects and flags for the arbiter

1. Zone gating is now a spec requirement, not an optimization
   (spike b). If the intent was all zones simulating at once for
   maximum load, that needs a different snapshot story and is a
   plan change.
2. Harness pack asset coverage (spike c): S1 must choose full
   assets vs extending the pack before parity screenshots mean
   anything.
3. Caulk check reports 5 `T0_UNKNOWN_ENTITY` errors for
   `info_stress_zone`. Expected pack seam, same as push-cube;
   `entities.json` is the manifest caulk would consume once that
   wiring exists. Not a failure, recorded so nobody re-litigates.
4. Not verified in S0: the map in-engine (no guest exists to load
   it with; BSP structural check only), any guest build, any
   frame cost. Those are S1/S4 by design.
