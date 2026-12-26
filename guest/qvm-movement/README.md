# qvm-movement: shared bg-shaped movement

One movement core compiled into both a game guest (authoritative)
and a cgame guest (prediction), with world queries injected through
the `World` trait because the trap families differ. This is the
upstream `bg_*` arrangement: `pmove_t` carries `trace` and
`pointcontents` callbacks for exactly this reason. Adapters wire
the trait to each family:

- `game_adapter::GameWorld`: `trap_Trace` / `trap_PointContents` /
  `trap_SnapVector` from the generated game bindings. Straight
  forwarding; the engine traces entities.
- `cgame_adapter::CgameWorld`: `trap_CM_BoxTrace` on the world
  model plus `trap_CM_TransformedBoxTrace` per solid entity from a
  caller-built clip list, composing nearest-hit, startsolid, and
  entity number the way `CG_Trace` / `CG_ClipMoveToEntities` /
  `CG_PointContents` do in cg_predict.c. Note the CM argument
  order is (start, end, mins, maxs); game is (start, mins, maxs,
  end).

Consumers: `guest/pushcube-game` (game side, with the cube-push
slide hook) and `guest/movement-cgame-fixture` (cgame side test
fixture). The C push-cube cgame still predicts naively with no
collision; wiring a Rust cgame guest to this crate is what closes
that gap, and the fixture proves the wiring shape.

## Scope ledger

In scope, extracted from pushcube-game without behavior change
(the toy movement, itself a port of the C example):

- `pmove`: msec cap 100, split into steps of at most about 20
  msec, `command_time` advance. Time chopping lives only here;
  both sides chopping differently is what breaks prediction.
- `update_view_angles`: command angles plus delta angles.
- Ground friction (horizontal, before acceleration), wish
  direction from yaw only, accelerate with ground/air factors,
  jump replacing the gravity step, gravity with -1000 fall clamp.
- Slide move: up to four trace-and-clip iterations, plain
  projection (overbounce 1.0), ground re-check one unit down
  after the move, `slide_hit` hook for game policy (cube push).
- Shared layouts: `PlayerState` (468), `UserCmd` (24), `Trace`
  (56), with size/offset assertions.
- `point_contents` and `snap_vector` wired in both adapters.
  The core does not call them yet; they are in the trait so water
  level and snapping land without changing adapter shapes.

Excluded, against the upstream files this is shaped like
(`bg_pmove.c` 2068 lines, `bg_slidemove.c` 336, `bg_misc.c`
1610). None of this is in the toy, so none of it is here:

- pm_types other than normal: dead, spectator, freeze, noclip,
  grapple, fly, water/swim moves and water level/jump.
- Step-up slide (`PM_StepSlideMove`), duck/crouch and viewheight
  changes, clipping-plane accumulation and crease handling,
  gravity half-step integration in slide.
- `PM_CmdScale`, duck scale, knockback timers and air-accelerate
  caps, `PMF_JUMP_HELD` re-jump suppression (holding jump
  bunny-hops here), landing crash, footsteps and events, weapon
  timers and animation state, movement direction.
- `bg_misc.c` entirely: item pickup/touch, trajectory evaluation,
  predictable events, jump pads, playerState-to-entityState.
- Capsule traces, despite both trap families offering them.

Toy simplifications preserved verbatim, flagged so nobody mistakes
them for upstream behavior:

- Friction has no `pm_stopspeed` floor and no low-speed snap.
- Wish speed caps after normalize instead of axis scaling, so
  diagonal input is full speed.
- Speed and gravity come from `MoveConfig`, not `ps.speed` /
  `ps.gravity` (the toy sets the ps fields at spawn and ignores
  them). Per-player variation is config per call for now.
- Starting solid in a slide teleports to the move end.
- Ground state derives after the move; upstream categorizes
  before it.
- No origin/velocity snapping (`trap_SnapVector` unused by the
  core), where upstream PmoveSingle snaps both. Snapshot
  quantization therefore still differs from upstream prediction.

Known prediction divergence by design: the `slide_hit` push hook
is game policy. A cgame predicting into a cube clips; the game
shoves the cube and advances further. The parity test pins both
halves: core parity bit-exact without the hook, divergence with
it. Closing it needs the cgame to predict cube motion, which is
game rules, not movement core.

## Parity and trig numbers

`cargo test` in this crate (host, stub trap families over one
AABB world: push-cube room, cube entity, platform):

- 1106 usercmds across 7 sequences (forward into cube,
  strafe/turn at mixed rates, jump/air control, corner slide,
  platform fall, cube top, msec edges) through game and cgame
  adapters: origin, velocity, viewangles, ground entity, and
  command time bit-identical after every command, max ulp
  difference 0. Point contents and snap vector agree on probes.
- Trig, measured, not decided: over all 65536 usercmd yaws, the
  runtime polynomial vs the `bg_lib` sintable (parsed from
  engine/code/game/bg_lib.c in the test) diverges by max
  0.001534 in both sin and cos, mean 0.000485 in sin, exact in
  only 35 of 65536 sin values. Against true sine the polynomial
  max error is 1.569e-4 and the table max error is 1.534e-3, so
  most of the divergence is table quantization, but the
  polynomial is also not the 2e-6 / about-1-ulp the runtime docs
  claim; it is a 7th-degree Taylor polynomial and 1.6e-4 is its
  remainder at pi/2. End to end, swapping only the trig source
  over a 221-command mixed sequence diverges origin by at most
  0.451 units and reconverges at walls. A C guest predicting a
  Rust guest (or the reverse) carries that divergence; two Rust
  guests sharing this crate carry none. Whether to match the
  table, improve the polynomial, or keep it is an open campaign
  decision; the `Trig` trait exists to measure, not to switch.

## Defects and open items

- Sin/cos polynomials are copied from `qvm-runtime` so this
  crate has zero dependencies and host tests link without guest
  trap symbols (sqrt is declared directly and stubbed in tests).
  The copy will drift if the runtime math changes; a math-only
  split of the runtime would remove it.
- The runtime documentation claim for polynomial accuracy
  (about 2e-6, about 1 ulp) is wrong by two orders of magnitude;
  measured 1.569e-4. Not fixed here because changing the
  polynomial changes guest behavior and probe checksums, and it
  is part of the open trig decision.
- Adapter trap function pointers use this crate's `Trace` where
  the generated bindings carry opaque aliases; guests cast once
  per trap at the wiring site. Generated shared types would
  remove the casts.
