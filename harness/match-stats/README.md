# Match stats (botlib campaign M4)

Statistical evaluation layer over match-runner records, loaded
through the match-viewer store (SQLite) and queried in SQL.
Numpy cluster bootstrap by match; no other dependencies.

Design: 8-bot FFA roster skills [2,3,4,5,3,4,2,5]; equal-skill
seat pairs (0,6) (1,4) (2,5) (3,7) each randomly seed one seat
rust, one C, so both sides field identical skill multisets and
bot identity balances across matches. The null is all-C with
pseudo-rust labels on the same randomization. The broken-bot
negative test degrades rust-side skills by 2. CTF is 4 bots
(2v2, skills 3+4 per team), one rust per team, randomized.

Primary endpoint: rust frag share, 95% cluster-bootstrap CI
inside 47-53%. Death share same band. Secondary distributions
(accuracy, stalls, pickups, first frag, occupancy heat) grouped
by map/difficulty/backend, judged against null bands, never
pooled across maps or roster compositions.

```sh
cargo build --release --manifest-path harness/match-runner/Cargo.toml
python3 harness/match-stats/eval.py all --jobs 4
# records + report: harness/out/m4/ (plan.json, report.json, eval.db)
python3 -m unittest discover harness/match-stats/tests
```

Runs are resumable: existing records are cached and skipped.
This layer never flips a default; the flip verdict is Ryan's.
Evidence: `docs/botlib-m4-evaluation.md`.
