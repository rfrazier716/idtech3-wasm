# Cbot campaign plan

Approved 2026-12-24. Cbot is a client-side bot used as a test
instrument. It connects and behaves like a player, receives ordinary
snapshots, decides locally from client-visible state only, and emits
usercmds through the normal client input path at `CL_CreateCmd`. The
engine stamps `serverTime`. The point is to stress client, server,
and network traffic in both directions with traffic a human could
have produced, and later to measure server disagreement through
prediction correction.

Cbot is not a player replacement and not botlib dragged client-side.
It must not extend or change the QVM trap contract, read cgame guest
memory, use server-only state or out-of-PVS entity truth, run its own
divergent movement simulation for lookahead (that would contaminate
the correction metric), inject after prediction at packet-write time,
or primarily inject synthetic key and mouse events. The injection
point is the usercmd that lands in `cl.cmds[]`, so packet encoding,
server intake, and cgame prediction all see the same intent.

Conditions: cbot may be a runtime addition; it must be possible to
carve it out or remove it later; runtime additions are explicitly
defined below; it lands as its own PR/example for review. Sensory
scope determines dependency shape. Because cbot is player-scoped, it
goes through runtime like a client: cbot defines a narrow `World`
trait with sweep and visibility queries, runtime provides an adapter
over `collision::Space`, and the adapter is passed per call as a
capability. No fourth system-to-system dependency edge is approved.
In particular, there is no `cbot -> collision` edge.

## Runtime additions (complete list)

1. `rust/runtime/src/cbot_host.rs`, sibling to `server_host`, owning
   the cbot instance, seeded RNG configuration, lifecycle state, map
   identity, and diagnostics.
2. A runtime adapter implementing cbot's `World` trait over
   `collision::Space`, caller-owned `collision::Scratch`, collision
   rules, and the snapshot solid entities supplied for that frame.
   Sweep composition mirrors cgame `CG_Trace`: world first, then
   snapshot solids, skipping triggers and the caller's own entity.
   Visibility is collision PVS.
3. A per-frame call from the client input path that builds the
   client-visible frame view, calls `decide`, and stamps intent into
   the normal usercmd path. The engine still stamps `serverTime`.
4. Default-off controls `cl_cbot`, `cl_cbot_seed`, `cl_cbot_debug`,
   and `harness_cbot_fault`, read by name and not pre-registered, so
   guest cvar handles and corpus goldens do not shift in default-off
   runs. `+set cl_cbot 1` creates the cvar for cbot runs.
5. Guardrails entries allowing `cbot` to depend only on `abi` and
   `formats`, and allowing `runtime` to name `cbot`.

Anything outside this list plus the enumerated transition machinery
is a design smell to flag, not quietly add.

## Transition machinery (enumerated)

- New crate `rust/cbot` (`no_std`, `forbid(unsafe_code)`).
- Binder module `binder/src/cbot.rs`; one field in the binder
  console `Engine` holding `runtime::CbotHost`, so there is no Rust
  global.
- C shim `engine/code/client/cl_cbot.c` and `cl_cbot.h`. The shim
  passes the existing console-engine pointer and existing
  collision-world pointer to the binder; the binder marshals copied
  facts; runtime builds the frame view and adapter. Entity
  trajectories are evaluated at snapshot time in the runtime host,
  keeping sensory scope auditable.
- One call-site branch in `CL_CreateCmd`, plus explicit weapon
  stamping after `CL_FinishMove` (which otherwise copies the cgame
  weapon value a frame late).
- One binder crossing in slice 1: `idt3_rs_cbot_decide`, listed in
  `binder/seams.toml` with
  `removed_by = "7.2 Client host and network channel"`. Pointers are
  valid only during the call; shared layouts carry size and offset
  assertions on both sides.
- Slice 3 later adds `idt3_rs_cbot_load_map` for AAS bytes, same
  `removed_by`. Slice 2 adds one structured correction print in
  `engine/code/cgame/cg_predict.c` (`cg_showmiss 2`), used only by an
  instrumented vendored cgame QVM built for measurement runs; the
  check identity-patches the built QVM's game-version string
  (`baseq3-1` to `baseoa-1`) before injection. Both are on the
  removability deletion list.
- Workspace, runtime dependency, guardrails, CMake source-list,
  seam-ledger, generated rewrite-stats, and documentation entries
  naming cbot.
- Harness check under `harness/checks/cbot-match/`.

Seed: `cl_cbot_seed` nonzero wins; otherwise derive from
`harness_seed` with a cbot-specific constant. Reset on seed, map,
server ID, or enable change. No wall clock, engine RNG, or
hash-iteration order in decisions.

## Slices

### Slice 1a: scaffold and injection (inert)

The `cbot` crate scaffold (`FrameView`, `PlayerView`, `EntityView`,
`ConfigView`, `Intent`, `SweepRequest`/`SweepHit`, `World` trait,
`Cbot::new`/`reset`/`load_map`/`decide`), the runtime host and
adapter, the binder crossing, the C shim and call site, docs, and
the `cbot-match` check. Behavior is inert: an active living player
holds current view angles with zero movement, zero buttons, and the
current weapon; a dead player returns a respawn attack intent;
inactive, spectator, intermission, frozen, demo, or invalid snapshot
returns no intent. The adapter compiles and is unit-tested even
though inert cbot does not call `World` yet.

Acceptance: cargo tests for cbot and runtime, guardrails source
check, rewrite-stats regeneration, product build, `cbot-match` and
its negative test (`harness_cbot_fault inject` bypasses intent and
must fail for scripted movement reaching the server), default-off
evidence from bot-match/corpus, wasm size delta reported.

### Slice 1b: steering, goals, combat (done)

Steering with wall sliding, stuck detection, jump/back-off recovery;
visible item and enemy goals; roam headings; target selection, aim
lag and seeded error, fire discipline, strafing; weapon switching
when the current weapon is empty or wrong for the range. The check
expands to varied angles/axes/buttons, distance traveled, places
visited, shots fired while an enemy is visible, weapon switch,
snapshot acknowledgement, determinism. Negative faults `still`,
`blind`, and injection bypass each fail for their own named reason.

After 1b, a removability dry-run in a throwaway worktree: deleting
the enumerated cbot files and lines must leave a tree that builds,
passes Rust tests and guardrails, and passes the relevant
bot-match/corpus subset. Extra deletion needs are scope-changing
defects.

### Slice 2: correction measurement (done)

Stock cgame only prints `Prediction miss` above a threshold, so its
prints are censored and carry no denominator. Measurement uses
print-scraping with an instrumented vendored cgame QVM, not a harness
trap and not native movement prediction. First build the unmodified
vendored cgame QVM and compare stock versus vendored in a cbot match;
if the vendored guest is incompatible or materially changes the
match, stop and escalate. Then add a `cg_showmiss 2` structured
print emitting every correction comparison. The old-server baseline
comes from `08637a6`, the last pre-M3.13 commit with the C server and
the G4 determinism fix, with slice 1 and 2 commits cherry-picked and
`IDT3_RUST_SERVER=0`. Both arms run the same map, bots, seeds,
instrumented cgame, and impairment schedule. Report denominator,
median, p90, p99, and rates above fixed thresholds, split by
impairment and context. The check asserts instrument validity, not
old/new agreement within an invented tolerance; material divergence
is a finding for a flip verdict.

Slice 2b result (2026-12-24): baseline branch
`cbot-baseline-c-server` from `08637a6` with slices 1a/1b/2a
cherry-picked, built `IDT3_RUST_SERVER=0` (CMake cache OFF, C
`sv_main.c`/`sv_client.c` compiled), versus campaign tip Rust
server. Same aggressor match, seed 1337, 1200 ticks, clean and
impaired legs. No material divergence: clean distributions are
identical at every reported statistic (median 0, p90 0, p99
0.0162, max 924.34, rates above 0.1/1/8/32 units
0.58%/0.50%/0.41%/0.33% on both arms), impaired p99 and max are
identical (19.00, 953.43) with rates within denominator noise,
and behavior metrics (distance, ammunition, weapon switches) are
identical on both arms in both legs. Full table in
`harness/checks/cbot-match/README.md`.

### Slice 3: AAS-graph-lite navigation (done)

A five-lump `.aas` parser (planes, areas, area settings,
reachabilities, nodes), point-to-area lookup, Dijkstra routing over
reachabilities filtered by travel type, travel-type steering,
entity-lump goals and item memory. AAS checksum mismatch is a
warning, not a hard gate; missing or unreadable AAS falls back to
slice 1 steering. Parser tests use synthetic fixtures, no game
assets. Live acceptance: the AAS run visits at least 1.5 times as
many distinct AAS areas as the withheld-AAS fallback at the same seed
and ticks, reaches routed goals, and still passes slice 1 traffic
assertions; the `no-nav` fault fails the area-coverage assertion
specifically. Final removability dry-run from the campaign tip.

Slice 3 result (2026-12-24): `rust/cbot/src/nav.rs` parses the five
lumps with the version 5 header unscramble (`AAS_DData`), every
offset/count/reference bounds-checked; hostile or truncated files
fall back to steering. The shim offers `maps/<map>.aas` through
`idt3_rs_cbot_load_map` on map/server change or re-enable; the
entity lump comes from `collision::Space::entity_bytes` inside
Rust. Routing costs walk distance across areas, not the file's
near-constant travel time. Goal scoring is coverage-first (unvisited
areas on the path) with unowned weapons at full utility and nominal
respawn memory. Measured: aggressor 2400 ticks, AAS 119 areas and
3 arrivals versus no-nav 91 areas (1.31x; aggressor is small and
steering already tours it), slice 1 traffic assertions pass in both
legs; oa_shouse 1200 ticks, AAS 151 areas versus no-nav 92 (1.64x),
passing the 1.5x assertion. Travel types
observed on aggressor: walk, jump, walk-off-ledge. Product wasm
2,898,547 bytes against the 2,900,000 budget: headroom is nearly
gone and the next slice must watch it.

N-client transport, lockstep, headless clients, and rate-limit
coverage remain 7.2 work. Botlib remains untouched.

## Interlace with 7.2

Interlace is decided by whether cbot or 7.2 finishes first, with the
keep/remove call made after seeing the PR. If cbot finishes first, it
lands as its own PR/example, 7.2 rebases or merges over it, and when
7.2 moves client frame order and state into Rust it deletes the
binder crossing and C call site; `rust/cbot` and
`runtime::cbot_host` survive with minimal change, and frame-view
construction moves into the Rust client host. If 7.2 finishes first,
cbot rebases over the new client host, the binder crossing may become
unnecessary before cbot lands, and any seam added only for the old C
client is deleted during rebase rather than carried forward. Keeping
`rust/cbot` pure and the C/binder surface minimal is the interlace
strategy. Likely conflict surfaces: `cl_input.c`, client CMake
sources, workspace/runtime manifests, guardrails, binder manifest,
lockfile, module list and console, `seams.toml`, generated stats,
architecture/coverage docs, harness check registration.
