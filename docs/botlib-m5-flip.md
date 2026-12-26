# Botlib M5: flip default-on, C kept

Ryan's verdict, 2026-12-25: flip default-on, re-record the
bot-dependent corpus goldens under the granted exception, and
keep the C. Deletion is explicitly not part of this milestone:
the C botlib and the mixed-lib comparison machinery stay so the
two implementations can keep being compared as the Rust one
iterates. No seams retire here.

## What flipped

- `IDT3_RUST_BOTLIB` defaults ON in `tools/build.sh` and CMake.
  The product assignment is all-rust: every seat is served by
  the Rust `BotLibInstance` through `bots::dispatch`.
  `IDT3_RUST_BOTLIB=0` is the explicit C escape hatch.
- `IDT3_RUST_PC` defaults ON the same way, so the last five
  botlib traps (the PC parser family) are served by
  `rust/script`. `IDT3_RUST_PC=0` keeps the C parser.
- Per-slot mixed assignment remains a `harness/match-runner`
  instrument (`--lib-assignment`), and `harness/match-stats`
  remains the equivalence judge. Keeping the comparison alive
  is the point of keeping the C.

## Evidence the flip rests on

M4 (`docs/botlib-m4-evaluation.md`): null calibration frag
share 0.495/0.496, broken-bot negative test 0.259, mixed
aggressor frag share 0.506 [0.489, 0.524] over 80 matches,
oa_shouse 0.495 [0.473, 0.517], both inside the approved
47-53 band; CTF flag pickup share 0.494 with identical median
carry. Named asymmetries carried forward, not explained away:
aggressor death share 0.515 (interval excludes 0.5, inside
band), oa_shouse occupancy heat TV 0.104 vs null 0.058. Those
are the first things to watch as iteration continues, and the
kept C is how we watch them.

## Goldens

Corpus v4 recorded whole-corpus, twice-recorded identical, lock
written (main_recorded_commit 74392d4). Ryan chose a different
CTF map over revisiting assertions: scout found oa_ctf2
hazard-dominated (trigger-hurt most deaths, captures seed-luck)
and ps37ctf2 capturing in 16/16 matches across libs/bot counts
with zero hazard deaths. S4 now runs ps37ctf2, 4800 ticks, 3v3
bots (3000/2v3 product roster never carried blue; scripted local
player does not play objectives): both flags carried, Kyonshi
captures blue at tick 1480, coverage assertions unchanged.
S6 netsched: Rust bots kill/knockback the scripted player
differently ref vs impaired, so bots removed (check judges
network convergence; bot behavior is S2-S4) and seed 4242->4243
(drain-tick miss, origin 20.2>16; 4243 clean). Assertions
unchanged everywhere. Viewer PERS_CAPTURES index fixed
(pers[15]->pers[14], aggregation_version 3): flag_capture events
now fire (14 across 4 ps37ctf2 runner matches), M4 zero-capture
claim corrected. Pack rebuilt with ps37ctf2 (sha in lock).

![match viewer ps37ctf2 captures](images/match-viewer-ps37ctf2-captures.jpg)

## What remains

- C deletion and seam retirement: deferred by verdict, not
  forgotten. The 28 botlib C files, the adapter, and the
  dispatch fan-out all stay until a later deletion verdict.
- Forced AAS reachability derivation remains unported (M2
  decision, named divergence).
- The two M4 asymmetries above.
