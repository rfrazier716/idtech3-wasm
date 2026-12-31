# Validation harness

## Idea: event ledger

Q3 funnels everything through narrow streams: the sysEvent input
queue, usercmds, snapshots, and trap calls between engine and VM.
Demo files already record snapshot streams. The harness generalizes
this into an **event ledger**: record events at boundaries with
timestamps on the reference engine, replay into any implementation,
compare observable behavior.

Ledger contents:

- Input events (keys, mouse deltas, usercmds) with frame timestamps
- Network packets both directions (for isolated client/server tests)
- Trap call trace (arguments and returns) for VM-layer tests
- RNG seeds; wall-clock reads virtualized

Determinism enemies to pin: float operation ordering, timing
dependent paths, uninitialized reads, hash iteration order.

## What "matches" means

Not structural checksums. Byte-identical state would lock us into
legacy data models and make every internal improvement a test
failure. Equivalence is defined per layer, over meaning:

1. **VM execution: exact.** Same bytecode + same trap returns =>
   same trap calls, same order, same arguments (floats within
   epsilon). The ABI is the contract.
2. **Simulation state: semantic, with tolerance.** Project state
   into a canonical snapshot (entities by stable ID, position,
   velocity, health, team, weapon, score, game time). Discrete
   fields exact; continuous fields within tolerance. Storage layout
   is free: ECS, hashmap, anything.
3. **Rendering: perceptual.** Screenshot diffs with perceptual
   tolerance, not pixel equality. Catches missing geometry and
   broken shaders without locking in the fixed-function pipeline.
4. **Protocol: semantic.** Snapshot streams decoded to entity
   states and compared as in (2), so the wire format can fork
   later while observed behavior stays equivalent.

## Test layers

- **VM conformance**: small QVM programs per opcode/trap, outputs
  and trap traces compared across implementations.
- **Record/replay**: trap transcripts from the reference engine
  replayed into the subsystem under replacement.
- **Demo golden tests**: same demo, fixed-timestamp screenshots,
  perceptual diff. OpenArena assets/demos keep the corpus legal.
- **Map corpus**: maps covering shader features, patches, fog,
  sky, terrain; fixed cameras, diffed renders.
- **Netcode loopback**: two instances, scripted inputs, simulated
  latency/loss; assert state convergence.
- **Performance budget**: frame time with a bot match on
  Deck-class hardware; Wasm size budget.

## Fixed corpus and t0 goldens

The gate's demo comparison is session S1 of the fixed corpus
(`harness/corpus/corpus.toml`): a menu boot, then the seeded demo,
compared with a golden recorded **once** from the frozen all-C engine
(`loop/reference.json`), not with main. The golden's sha256 are in the
committed `harness/corpus/goldens.lock`; the files live in the gitignored
gate cache. `python3 -m loop corpus record` (operator) records every
session twice from the reference, refuses if the two differ, and writes
the lock. Sessions S2-S8 (bot match, CTF, lifecycle, network schedule, scenes,
synthetic VMs) fold the checks below into channels of a few boots.
Corpus scenarios are law: they run on every attempt, and no new
per-layer evals are added beside them. The raw lifecycle movement
matches locked v4 tick for tick:

![Raw lifecycle movement vs locked v4](images/raw-lifecycle-movement-sbs.jpg)

![Raw product after harness retirement](images/harness-retirement-sbs.jpg) A per-module differential
check is provisional, scoped to its module, and expires (below).

## Slice checks (deterministic checks)

The seeded demo exercises only part of the engine. A green comparison
says nothing about code it never reaches, or whose output it never
looks at:

[coverage.md](coverage.md) lists every behavior with the check that
exercises it, or `UNKNOWN`.

**Two numbers.** The progress metric ("percent eliminated") is measured on the
demo: the share of the legacy instructions *of that playback* that no longer
run in C. Corpus coverage is which behaviors any check observes. Report the
first always as "on the seeded demo", never as a share of the game, and never
treat code as dead because the demo does not run it.

| Path | Why the seeded demo misses it |
|---|---|
| Server and game QVM | Demo playback runs no server; snapshots are read from the file |
| Bots | No server, so botlib never thinks |
| Client prediction | The demo supplies player states; no usercmds are predicted |
| Sound implementation | Events are recorded at the cgame trap, before the mixer |

**The silent mixer.** Replace the sound mixer with a function that does
nothing, and the gate passes: the cgame still issues the same sound
traps, so the ledger matches exactly, while the player hears nothing.
Any slice whose output is tapped upstream of the code being replaced
has this problem.

So a behavior slice whose output the corpus cannot observe brings
its own provisional check for what the corpus does not exercise
(extending a corpus scenario is preferred when it can observe the
output):

- It observes the output of the replaced code, not its input. For
  sound that means mixed samples, not trap calls.
- Expected results come from the C implementation, recorded before it
  is removed.
- It is shown to fail on a stub that does nothing. By convention one
  command in `check.json` (in `"sweep_commands"`, see below) passes
  `--negative-test` to the check's script, which then injects a fault
  and fails unless it is caught, and the check's `README.md` describes
  it. `tools/check-rust-guardrails.py` requires this.
- It lives in `harness/checks/<slice>/`. No game assets.
- It has a `check.json` with its scope, lifecycle, and the commands
  the gate runs, in order, in the check's directory. All must exit 0:

  ```json
  {"crates": ["idt3-render"],
   "expires": "2027-06-30",
   "provisional_since": "<commit that introduced the check>",
   "commands": [["{python}", "check.py", "--dist", "{dist}", "--out", "{out}"]],
   "sweep_commands": [["{python}", "check.py", "--dist", "{dist}", "--out", "{out}",
                       "--negative-test"]]}
  ```

  `"crates"` roots the check in the crate(s) whose behavior it
  covers: after the merge, `"commands"` run only when a candidate
  diff mutates a crate a root transitively depends on (or the root
  itself), computed from the cargo dependency graph, so a
  shared-crate (formats, abi) diff selects every downstream
  check automatically and there are no hand-declared paths to
  drift. Shim C and
  build-script diffs select no differential checks; build, corpus
  and sanity judge those. There is no pseudo-crate or
  mutate-everything fallback for them. A check covering only C, with no crate to root
  it in, declares `"c_only": true` with `"paths"` (repo-relative
  prefixes matched at a `/` or `.` boundary) instead. The check
  itself changing always runs it. A check never runs on every
  attempt; the corpus does. Keep `"commands"` to
  what tests the candidate (no negative test, no second run for
  determinism: browser checks take `--single-run`).
  `"sweep_commands"` prove the check itself (negative test,
  determinism re-run, extra variants): the gate runs them in the
  attempt that adds the check, then they belong to the periodic
  sweep, which runs every check regardless of scope.
  `"expires"` is the date by which the check is retired into a corpus
  session or renewed by an operator; sanity fails an expired check,
  and a new check without `"crates"` (or `"c_only"` + `"paths"`)
  and `"expires"` is rejected at admission. `"provisional_since"` records its age.

  `{python}` is the harness Python, `{dist}` the candidate's build with
  the harness pack, `{out}` a scratch directory. The gate runs a copy of
  the check from the baseline commit, with the candidate's `engine/`,
  `web/` and `rust/` linked beside it, so paths relative to
  the check's own file reach the candidate's sources.

Name the check in the `check` field of `task.json`, or say why the
corpus is enough. The gate runs the corpus against every candidate,
the merged checks whose root crates the diff mutates (by reverse
dependency), and any check the candidate adds. A merged check is gate
code: an attempt cannot change it without `--allow-gate-changes`. The
gate checks that a check passes, not that it is a good one, so the
attempt still has to show that it fails on a stub.

## Running

Headless in CI. Native build for fast harness runs; Wasm build is
the product and gets its own smoke tests in a headless browser.

## Ledger playback stepping

Replay is stepped, not free-running. The harness controls playback
state frame by frame:

- **Step**: advance one input event / one engine frame at a time
  from the ledger. In the stock engine the primitive is the console
  command buffer (`+wait N` between injected commands, timedemo for
  demo streams); the Rust runtime exposes an explicit step API.
- **Sample**: every N frames (default 30) capture an in-engine
  screenshot plus a semantic state snapshot (layer 2 projection).
  Screenshots are heuristic perceptual checks, not per-frame truth;
  state snapshots carry the strict equivalence.
- **Compare**: screenshot diff with perceptual tolerance, state diff
  with per-field tolerance, both at the sample cadence. Divergence
  localizes to a 30-frame window, then bisect by stepping.

Implemented now: seeded deterministic playback (below), plus
`harness/smoke.py` menu/map/timedemo smoke with in-engine
screenshots read out of MEMFS.

## Manual stepping and the probe (debug build)

The debug page (`web/raw-debug.html`, installed as
`dist-debug/raw.html`) has a manual stepping mode for driven
sessions with real browser input. The product page has none of it.

- `raw.html?step=manual` boots through the pack gate, runs the first
  booted step, and then stops: a frame runs only when the driver
  calls `__rawHost.step(n)`. Frame k runs at a synthetic time of
  k * `step_ms` (default 16), and DOM input is stamped with that
  clock. Input the driver dispatches between steps lands in exactly
  the next frame, so a driven run repeats exactly whatever the
  machine speed.
- `__rawHost.probe()` (and the return value of `step`) is a
  read-only JSON view of composition state: steps run, heap bytes,
  packs mounted, the bytes their central directories hold
  (`pack_dir_bytes`) and the weight of the archives at rest
  (`pack_open_bytes`), `io` (the debug worker's tap on pack
  reads, downloads and archive bytes handed over as values),
  menu active, key catcher, the UI cursor as drawn
  (centre of the last stretch-pic with the UI's cursor shader, in
  canvas pixels), client session state, map, snapshot (valid,
  server time, number, entity count), the player (client number,
  pm_type, health, weapon and its ammo, origin, view angles), and from the page, pointer
  lock and canvas size. Probing changes nothing. Drivers wait on probe facts, never on wall time.
- `harness/smoke.py` exposes it to checks as
  `run_engine(..., drive=fn)`: `fn` gets a `ManualPage` with
  `step`, `step_until`, `press` (real keydown and keyup on the
  canvas), `exec`, and `probe`. `step_until` fails after a frame
  limit instead of waiting out a timeout. The qvm-traps `ui`
  scenario drives the menu this way.

## End-to-end scenarios

The older `harness/e2e/journey.py` runner stays beside this one
until its core journeys are ported; `AGENTS.md` covers both.

`idt3-e2e` (`harness/e2e/`) drives real browser input only. Gameplay
scenarios run on the debug build under manual stepping and are
judged by a demo recorded around them; golden pictures are compared
with ones recorded from the C reference build; journeys run the
product build in real time and judge only what is visible from
outside the page. How to run and write them: `AGENTS.md`,
"End-to-end tests".

## Seeded deterministic playback

`harness/playback.py` record/compare/compare-ledgers, and
`harness/smoke.py --seeded-playback` (same dist twice, self-check).
The demo is pluggable: a name in the loaded pack (default
`demo088-test1`, bundled OpenArena demo) or a path to a
`.dm_68`/`.dm_71` file injected into MEMFS at `baseoa/demos/`.
Record writes a ledger dir (`ledger.jsonl`, `screenshots/`,
`meta.json`); compare runs baseline vs candidate dists (main vs
branch) with the same demo+seed and diffs; compare-ledgers diffs
two recorded dirs/files. Exit 0 = equivalent, 1 = divergence.
Tournament/OpenArena published demos can be sourced later as
additional goldens; demo files are never committed to the repo,
and external demos need their map/assets in the loaded pack
(`--full` for the complete OA set).

What is pinned:

- **Frame stepping**: `timedemo 1` makes the client advance
  `cl.serverTime = base + frames*50` (deterministic time samples,
  `CL_SetCGameTime`); `fixedtime 50` makes every engine frame
  exactly 50ms of virtual time, so `cls.realtime`/`frametime`
  advance in lockstep instead of wall-clock.
- **RNG & virtual clock (`Sys_Milliseconds`)**: `+set harness_seed N`
  reseeds engine `rand()` after startup-variable parsing and again at
  first demo snapshot (`CL_FirstSnapshot`), and enables one virtual
  clock under `Sys_Milliseconds()` (also selectable directly via
  `+set harness_vclock <ms>` or legacy `+set harness_transcript_vclock <ms>`;
  off in normal play, which keeps the real `gettimeofday()` clock).
  The virtual clock ticks deterministically once per `Com_Frame` and
  serves `CG_MILLISECONDS`, `G_MILLISECONDS`, `UI_MILLISECONDS`,
  `Com_Milliseconds()` (including `GAME_INIT`'s `randomSeed`
  argument), botlib `Sys_MilliSeconds`, `Com_RealTime`, and
  `Com_RandomBytes`. Guests seeded from `trap_Milliseconds` or
  `GAME_INIT` therefore produce identical random streams across runs,
  including client-side effects. Marked `idtech3-wasm:` in
  `sys_unix.c`/`common.c`/`cl_cgame.c`/`be_interface.c`/`sdl_input.c`.
- **Sampling**: `+set harness_ledger 1` turns on in-engine
  sampling every 30 rendered demo frames: semantic state snapshot
  projected from the client snapshot (player origin/velocity/
  viewangles/health/armor/weapon/team/score; entities by stable
  number with origin/trajectory/weapon/model/event) plus an
  in-engine `screenshotJPEG`, both keyed by frame number.
- **Sound events**: tapped at the cgame trap layer
  (`CG_S_STARTSOUND`/`STARTLOCALSOUND`/`ADDLOOPINGSOUND`/
  `STARTBACKGROUNDTRACK`), filename resolved via the
  `CG_S_REGISTERSOUND` handle map, with frame/serverTime/entity/
  channel. No audio output needed; a muted/dummy context is fine.
- **Compare**: ledger semantic diff (discrete exact, floats
  1e-3), screenshot perceptual diff (mean|diff| <= 2,
  pixels differing by >16 <= 2%).

Verified 2026-12-19: two seeded runs of demo088-test1, seed 1337,
20 samples (600 frames): 4,228 ledger events each (20 state,
4,208 sound), 0 ledger differences, all 20 screenshot pairs
mean|diff| 0.000. Pluggable path verified with a renamed demo
file not in the pack; compare mode verified baseline=candidate.

Remaining nondeterminism (not yet pinned):

- Float ordering across compilers/architectures, hash iteration
  order, and uninitialized reads: same-build runs are identical;
  cross-build equivalence relies on the tolerance diff, by design.
- Live play: `harness/checks/bot-match/` pins a live match with bots and a
  scripted player, and records every usercmd. Replaying recorded usercmds
  into a server, and a schedule of late or lost packets, do not exist yet.

## Live bot match

`harness/checks/bot-match/` plays two minutes with server, bots and client and
writes the ledger in `engine/code/server/sv_harness.c` (`+set harness_match
<ticks>`, off in normal play). What is pinned and recorded, and what the four
injected faults show, is in its README. Hashes in that ledger are for finding
the first difference between runs, not a definition of equivalence: the golden
match it is compared with has only values, within tolerance.

## Renderer scenes

`harness/checks/renderer-scenes/` draws fixed scenes through `refexport_t`, the
interface at which the renderer will be replaced (`+set harness_scene <file>`,
read by `engine/code/client/cl_harness.c`, off in normal play). The scenes, and
a map with fog, portals, sky, deforms and terrain, are computed at run time.

## Content packs for tests

Tests load a minimal harness pack (~45MB: QVMs, maps + dependency
closure, menu/gfx, demo), built by `tools/make-harness-pack.py`
from fetched OpenArena assets into gitignored `dist/`. Assets are
never committed. The closure seeds are BSP strings, names embedded in
kept models/skins, and strings in the game modules and menu files,
because the cgame registers item/effect shaders and sounds by name;
seeding from the BSP alone left the health-bubble textures out, and
both renderers drew white discs that the goldens encoded as correct. Gameplay loading is OPFS cache with fetch-on-demand per
map/pack, not whole-set preload.
