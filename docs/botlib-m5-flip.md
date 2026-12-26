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

Corpus S2-S6 are bot-dependent and break by design when the
product bots become Rust. Under Ryan's exception the corpus
re-records at the flip with a version bump. Recording was
attempted (v4, whole corpus, twice-recorded): demo, ffa, and
ffa-shouse recorded; ctf recording failed its coverage
assertions, so no lock was written and corpus.toml stays at
v3 in this PR. The failure is behavioral, not golden drift:
in the product CTF match (oa_ctf2, seed 1337, 3000 ticks)
Rust bots carried the red flag once and the blue flag never,
with no capture, where the C golden has six red carries and
captures. Mixed-lib runner CTF showed balanced flag pickups;
its earlier zero-captures-in-20-matches reading was a viewer
bug (pers[15] read for PERS_CAPTURES, which is pers[14]),
and re-analysis of the M4 records finds captures do occur
(1 in the first 4 mixed oa_ctf2 matches), though the capture
endpoint stays sparse and hazard-dominated on oa_ctf2. The
product roster/seed configuration is where Rust falls short
of the check's coverage bar. This is the named blocker for
the goldens re-record: either the CTF behavior gap closes,
or the check's coverage assertions are revisited as an
operator decision. Nothing was loosened. The corpus CTF map
is switching to ps37ctf2.

## What remains

- C deletion and seam retirement: deferred by verdict, not
  forgotten. The 28 botlib C files, the adapter, and the
  dispatch fan-out all stay until a later deletion verdict.
- Forced AAS reachability derivation remains unported (M2
  decision, named divergence).
- The two M4 asymmetries above.
