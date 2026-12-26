# Botlib M4 mixed-lib statistical evaluation

Plan approved by Ryan 2026-12-25. Whole milestone, one PR.
This is the evidence package for the flip verdict, which is
Ryan's; nothing here flips a default. `IDT3_RUST_BOTLIB` stays
default off.

![Viewer with mixed aggressor and CTF sweeps loaded](images/match-stats-m4-viewer.png)

## Instrument

`harness/match-stats/eval.py` plans, runs, and analyzes.
Records load through the match-viewer store into SQLite; all
aggregates are SQL slices; intervals are numpy cluster
bootstrap by match (4000 resamples), because frags inside one
match are not independent.

Assignment is pair-matched randomized: the 8-bot roster skills
are [2,3,4,5,3,4,2,5], equal-skill seat pairs (0,6) (1,4)
(2,5) (3,7), and each match randomly seeds one seat of each
pair rust, the other C. Both sides field identical skill
multisets every match, and bot identity balances across
matches. This matters: a fixed alternating assignment fields
skills 3/5/4/5 against 2/4/3/2 and reads as a large false
rust advantage. CTF is 4 bots, 2v2, skills 3+4 per team, one
rust per team, randomized. FFA matches are 2400 ticks, CTF
4800.

Primary endpoint, per the approved plan: rust frag share with
95% CI inside 47-53%, death share in the same band, per map,
never pooled across maps or roster compositions.

## Null calibration and sizing

All-C matches with pseudo-rust labels on the same
randomization read 50/50, as they must:

| sweep | matches | frag share | 95% CI | design effect |
|---|---|---|---|---|
| null aggressor | 24 | 0.495 | [0.466, 0.524] | 1.77 |
| null oa_shouse | 16 | 0.496 | [0.468, 0.523] | 0.93 |

Design effect is bootstrap variance over binomial variance at
the same event count. At aggressor's 1.77 and 85 frags per
match, a CI half-width of 0.03 needs about 1067 effective
frags, 1868 raw, 22 matches. The mixed sweeps exceed that;
aggressor ran longer for the reason below.

## Broken-bot negative test

Rust-side skills degraded by 2, 12 aggressor matches: frag
share 0.259, CI [0.230, 0.288], death share 0.585. The
instrument detects incompetence decisively; a merely mediocre
port could not hide inside these intervals.

## Mixed-lib results

| sweep | matches | frags | frag share | 95% CI | death share | 95% CI |
|---|---|---|---|---|---|---|
| mixed aggressor | 80 | 6728 | 0.506 | [0.489, 0.524] | 0.515 | [0.508, 0.521] |
| mixed oa_shouse | 32 | 2367 | 0.495 | [0.473, 0.517] | 0.506 | [0.495, 0.517] |

Both maps meet the primary criterion: frag and death CIs
inside 47-53%. Aggressor needed the extension: at 32 matches
frag share was 0.517 CI [0.490, 0.545], inconclusive against
the 53% edge, and at 64 it was 0.511 [0.490, 0.532]. The
point estimate settled at 0.506 with 80 matches. Rust bots
die slightly more often on aggressor (0.515, CI excluding
0.5) while fragging at parity, a small aggression-shaped
asymmetry worth naming, inside the approved band.

## CTF

20 matches, oa_ctf2, 4 bots: frag share 0.500 (CI
[0.439, 0.568], 352 frags; CTF frags are not the endpoint),
flag pickup share 0.494 [0.437, 0.557] over 180 pickups,
flag drop share 0.500 over 176, median carry 137 ticks both
sides (mean 134.9 rust, 131.6 C), pickup share 0.471.
Captures: the earlier zero-in-20-matches reading was a
viewer bug, not a result: the match viewer read pers[15]
for PERS_CAPTURES, which is pers[14] (bg_public.h
persEnum_t; 15 is past the enum). Re-analysis of the M4
records finds captures do occur (1 in the first 4 mixed
oa_ctf2 matches). The capture endpoint is still sparse and
hazard-dominated on oa_ctf2 (trigger-hurt accounts for
54-71 of ~70 deaths per 4-bot match), so pickups, carry,
and drops remain the primary endpoints on this map. Flag
return has no actor in host observation, so no return
share is claimed.

## Secondary distributions

Grouped by map/difficulty/backend in the report JSON
(`harness/out/m4/report.json` when run). Headlines: accuracy
(hits per fire) tracks C within noise at every difficulty on
both maps (e.g. aggressor diff 5: 0.767 both; diff 4: 0.641
rust, 0.644 C). Stalls per bot-match are comparable (aggressor
0.76-1.00 rust vs 0.79-1.20 C). Pickups per bot-match slightly
lower for rust on aggressor, slightly higher on oa_shouse.
Median first-frag tick comparable. Occupancy heat total
variation rust-vs-C: aggressor 0.019 against a null of 0.018,
indistinguishable; oa_shouse 0.104 against a null of 0.058,
elevated, meaning rust bots distribute over oa_shouse
somewhat differently while fragging at parity. That is the
one secondary signal outside its null band and is flagged
for the flip discussion rather than explained away.

## How to run

```sh
cargo build --release --manifest-path harness/match-runner/Cargo.toml
python3 harness/match-stats/eval.py all --jobs 4
python3 -m unittest discover harness/match-stats/tests
```

Resumable; records, plan, report, and SQLite cache land in
`harness/out/m4/`. Viewer: load
`harness/out/m4/mixed-aggressor` and
`harness/out/m4/ctf-oa_ctf2` directories in the match viewer.

## Verdict (2026-12-25)

Ryan: flip default-on, re-record goldens, keep the C for
comparison. See docs/botlib-m5-flip.md.

## Verdict requested (superseded)

Evidence supports equivalence within the approved band on
both FFA maps and CTF objective play, with two named
asymmetries: aggressor death share 0.515, oa_shouse heat TV
0.104 vs null 0.058. Flip default-on, corpus S2-S6 re-record
exception, and C deletion sequencing are Ryan's verdict.
