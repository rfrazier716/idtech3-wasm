# Fixed corpus (S1-S8)

The evaluation gate's fixed sessions, listed in `corpus.toml` and
driven by `session.py`. Every candidate runs each session once
(2 at a time, longest first) against a **locked golden**: recorded
once per `corpus_version`, cached in
`loop/.gate-cache/corpus/v<N>/`, sha256 of every golden file pinned
in `goldens.lock`, never re-recorded per attempt. The sweep runs
the whole corpus twice (determinism).

Golden source, honestly: S1 is a true t0 golden, recorded from the
frozen all-C reference (`loop/reference.json`, 2026-12-19). The
S2-S8 harness taps were added after that reference was frozen, so
those sessions cannot run on it; their v2 goldens were recorded
once from main HEAD at `corpus_version = 2` and locked
(`golden_source` in `corpus.toml`, `main_recorded_commit` in the
lock). Candidates are judged against that fixed point, not moving
main. True t0 for S2-S8 needs an operator decision: backport the
taps onto the reference commit, or move the reference pin.

| Session | Scenario | Golden |
|---|---|---|
| S1 `demo` | menu boot, seeded demo088-test1 | ledger + screenshots (state tolerance, sound exact, pictures perceptual) |
| S2 `ffa` | bot-match (aggressor) + qvm-traps `game` | `golden.json` milestones; trap/export count summary (counts exact, transcript bytes not compared) + report |
| S3 `ffa-shouse` | bot-match-maps `shouse` only | `golden-shouse.json` milestones |
| S4 `ctf` | ctf-match (oa_ctf2) | `golden-ctf.json` milestones |
| S5 `lifecycle` | server-lifecycle, both scenarios | `golden-lifecycle.json`, `golden-tick30.json` |
| S6 `netsched` | network-schedule | summary of validate() stats + counts (counts exact, floats within 1e-3 abs+rel) |
| S7 `scenes` | renderer-scenes | `golden.json` reduced pictures, perceptual |
| S8 `synthvm` | qvm-opcodes + virtual-clock | summary counts + hashes of the deterministic outputs |

S2-S8 are thin drivers on the checks under `harness/oracles/`: the
scenario code, coverage assertions and comparison rules stay there.
A check takes `--golden-dir DIR`: with `--write-golden` it writes its
golden (payload or summary) into DIR, otherwise it compares against
DIR instead of its own committed golden. Without the flag a check
behaves exactly as before, which is how the sweep runs its
`sweep_commands` (negative tests, determinism re-runs, variants like
bot-match-maps `aggressor-4242`).

A check retired into the corpus says so in its `oracle.json`:
`"corpus_session": "<name>", "commands": []`, keeping its
`sweep_commands`. The gate then skips it per attempt (the corpus step
judges it) and the sweep still runs its negative tests. qvm-traps is
partly retired: `game` is in S2, `test_table`/`ui`/`cgame` still run
per attempt until cgame/ui fold into S1.

Changing the corpus is an operator decision: bump `corpus_version`
in `corpus.toml`, run `python3 -m loop corpus record` (records every
session twice from the reference and refuses a lock that does not
repeat), verify current main passes the new corpus, and commit
`corpus.toml` + `goldens.lock` together. Record mode leaves only
golden artifacts in the golden dir, so the lock fingerprints the
whole tree.
