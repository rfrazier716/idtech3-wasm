# Botlib M3 decision layer and mixed-lib dispatch

Plan approved by Ryan 2026-12-25. Whole milestone, one PR. This
milestone makes the Rust botlib a live alternative implementation:
the decision layer (goal, move AI, chat, genetic selection) sits
behind a facade instance, and a dispatch layer routes each bot
slot to C or Rust inside one match. That is the instrument the
campaign's statistical evaluation needs: mixed-lib matches with
each slot seeded C or Rust, frags and deaths split between the
two implementations.

## What landed

- Decision layer modules in `rust/bots`: `goal`, `move_ai`,
  `chat`, `genetic`, and a per-instance `rng` (splitmix64). No
  globals; two instances in one process share nothing.
- `instance::BotLibInstance`: one struct owning AAS, router
  state, goal, move, chat, EA, character, and weapon state plus
  its own RNG. The facade mirrors the botlib export surface the
  trap dispatch needs. Host services (trace, PVS, BSP entity
  data, model bounds, client commands, file loading) come in per
  call through the `BotHost` trait; the instance holds no host
  reference.
- `dispatch::BotDispatch`: per-slot C/Rust routing, world-global
  fan-out, and handle mapping, shared by the match runner and
  the binder. The guest never sees an implementation handle;
  every chat, goal, move, weapon, and character handle is issued
  by dispatch and mapped to its owner.
- Runner `--lib-assignment` rust slots, served through dispatch.
  The summary gains a `dispatch` object with served-trap counts
  per side in mixed runs only.
- Product build flag `IDT3_RUST_BOTLIB`, default off, following
  the `IDT3_RUST_PC` pattern across `tools/build.sh`, CMake, the
  binder `rust-botlib` feature, and two feature-gated seams for
  file bytes.

## Dispatch design

Trap coverage is classified once in `dispatch::trap_coverage`.
Of the 137 BOTLIB traps, 3 are host-answered and never reach
dispatch, and 5 are the PC script parser family (204, 578-581),
which keeps its own `IDT3_RUST_PC` flip and routes to C in both
modes. That is the exact coverage gap: 5 of the 134 traps that
reach botlib. The other 129 are served here: 44 world-global,
84 per-slot, and 1 character load. An uncovered trap or a bad
handle is an error the caller surfaces, never a silent fallback
to C.

World-global traps (setup, shutdown, libvars, start frame, load
map, update entity, AAS world queries, level items, shared
lookups) fan out to both implementations. When any rust slot
exists, the Rust answer and guest writes stand, so C answers
cannot mask Rust defects for rust bots. A consequence is that C
bots in the same match also see Rust world answers; the guest is
shared, so there is no per-slot world view to give them. With
an all-C assignment, dispatch is pure C passthrough plus
lifecycle fan-out for state only, and setup or load-map errors
from the Rust side do not surface. Flag-on/all-C behavior is
flag-off behavior.

Per-slot traps route by owner. EA traps carry the client number
directly. Chat, goal, move, and weapon traps route by the
dispatch-issued handle. Character load is the one trap with no
client argument, and the guest setup sequence is synchronous:
character load, then goal allocation naming the client, then
the remaining allocations. So character loads fan out to both
implementations, characteristic reads before binding answer
from the Rust copy (both parse the same file), and the pending
character binds to the slot the goal allocation names. Later
allocations in the same setup sequence attribute to that
client. An allocation outside a setup sequence attributes to C;
the guest only allocates inside setup. Cross-lib goal
interbreeding has no meaning and fails loudly instead of
guessing.

The harness spoil-goal fault routes by goal handle owner: C
goals go to the C adapter, Rust goals get the same pop and push
replicated in the instance. A C botlib exit has no slot in the
dispatch answer shape, so both adapters hold it and merge it
into the answer the guest sees; it is never dropped.

## Product flag

`IDT3_RUST_BOTLIB=1` builds the binder with the Rust instance
and dispatch in `CEngine`. The product assignment is empty
(all-C) until a config source exists, so the flag changes no
behavior yet; per-slot rust assignment is proven in the runner.
The instance RNG seed in the product is the instance default
for the same reason. Both wait on the assignment config, which
is also where a server seed would enter.

## Named divergences and gaps

- PC parser traps (5) stay C in both modes until the
  `IDT3_RUST_PC` flip. The script crate they will flip to is
  already the parser the Rust instance reads botfiles with.
- Forced reachability and cluster derivation are not ported
  (M2 decision); precompiled `.aas` data is trusted.
- The `Test` trap answers 0. Debug polygons are a host concern
  and are not modeled in the instance.
- Entity area and BSP-leaf links are not maintained in the
  instance; entity info answers come from the update-entity
  projection, as the facade documents.
- `aas_alternative_route_goals` clones the AAS world per call.
  It runs once per CTF setup, so the cost is bounded, but it is
  the known cleanup if CTF setup ever profiles hot.
- World answers in mixed mode come from Rust for every bot,
  including C slots, as described above.
- Product assignment and seed have no config source yet.

## Evidence

All runs use the harness pack (aggressor, oa_shouse), seed
1337, 8 bots, skills 2/3/4/5 repeating.

Flag-off equivalence: the all-C runner on this branch and the
runner built at the branch base (4b10191, the M2 merge) produce
identical summaries at 2400 ticks on aggressor, including
`record_hash 52ad952136999b19`, guest hash, scores, and path
units. All-C runs construct no dispatch, so this holds by
construction and the run confirms it.

Mixed-lib smoke, aggressor, 2400 ticks,
`c,rust,c,rust,c,rust,c,rust`: completes in 25.0s wall against
20.1s all-C on the same host. Rust slots score 9, 30, 10, 16;
C slots score 3, 12, 10, 4. Dispatch counts:
`rust_served 118720`, `c_served 114213`,
`world_fanout 1571909`, `pc_served 0`, `character_loads 8`.
The rust slots are served by the Rust instance, not by a
fallback; an uncovered trap would have ended the match.

All-rust, aggressor, 2400 ticks: completes, scores sum 94,
`rust_served 235871`, `c_served 0`. World fan-out still calls
C for world state until the flip; no per-slot trap reaches C.

Mixed on oa_shouse, 1200 ticks, assignment reversed
(`rust,c,...`): completes, `rust_served 55609`,
`c_served 58486`. Mixed `--self-check` at 240 ticks reproduces
`record_hash 04068a82b518629a` across both runs, so mixed
matches are deterministic under the seed.

Tests: bots crate 138, script crate 17, match-runner 9, Rust
workspace 816, all passing. Clippy clean for bots and script.
`tools/sanity.py --quick` clean, including guardrails and
rewrite-stats. Binder builds verified flag-off and flag-on
(wasm32-unknown-emscripten release; the flag-on library is
3.08 MB against 2.51 MB flag-off, after merging current main), and the full product build
with `IDT3_RUST_BOTLIB=1` links.

The first mixed match exposed three defects, each fixed with a
regression test in this PR: the next-console-message trap
returns the message handle rather than a boolean, the
camp-spot iterator ends at 0 rather than -1, and script
evaluation must remove the ternary condition value on `?` as C
does. The last one is in the shared PC parser: the OA penguin
item weights define FLW as 0.0 and expand through FP/PS
macros, and the shifted operands divided by zero, so the bot
never joined. It also fixes the same files on the rust-pc
flip path.

## How to run

Mixed match in the runner:

    cd harness/match-runner
    cargo build --release
    ./target/release/match-runner --map aggressor --seed 1337 \
        --ticks 2400 --bots 8 \
        --lib-assignment c,rust,c,rust,c,rust,c,rust \
        --pack ../../dist/baseoa/harness.pk3

Product build with the flag (all-C assignment, behavior
unchanged):

    IDT3_RUST_BOTLIB=1 tools/build.sh

## Acceptance

Mixed-lib matches complete with rust slots provably served by
the Rust instance; all-C hashes unchanged; coverage gap named
with counts; sanity, guardrails, and cargo tests clean. The
statistical evaluation itself (random per-slot assignment over
many matches, frag and death splits with confidence intervals)
is the next milestone and runs on this instrument.
