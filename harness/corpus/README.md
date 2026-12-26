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
those sessions cannot run on it; their goldens were recorded
once from main HEAD at `corpus_version = 2` and locked, then
re-recorded whole-corpus at `corpus_version = 3` (2026-12-24,
Ryan approved) because S7's v2 golden was the pre-expansion
55-scene set against the stale pack while the current pack
carries 1478 files and 56 scenes (`golden_source` in
`corpus.toml` is `main-v3`, `main_recorded_commit` in the
lock; the label is load-bearing in loop/corpus.py
record_source, which rejects unknown sources). Candidates are judged against that fixed point, not moving
main. True t0 for S2-S8 needs an operator decision: backport the
taps onto the reference commit, or move the reference pin.

| Session | Scenario | Golden |
|---|---|---|
| S1 `demo` | menu boot, seeded demo088-test1 | ledger + screenshots (state tolerance, sound exact, pictures perceptual) |
| S2 `ffa` | bot-match (aggressor) + qvm-traps `game` | `golden.json` milestones; trap/export count summary (counts exact, transcript bytes not compared) + report |
| S3 `ffa-shouse` | bot-match-maps `shouse` only | `golden-shouse.json` milestones |
| S4 `ctf` | ctf-match (ps37ctf2) | `golden-ctf.json` milestones |
| S5 `lifecycle` | server-lifecycle, both scenarios | `golden-lifecycle.json`, `golden-tick30.json` |
| S6 `netsched` | network-schedule | summary of validate() stats + counts (counts exact, floats within 1e-3 abs+rel) |
| S7 `scenes` | renderer-scenes | `golden.json` reduced pictures, perceptual |
| S8 `synthvm` | qvm-opcodes + virtual-clock | summary counts + hashes of the deterministic outputs |

S2-S8 are thin drivers on the checks under `harness/checks/`: the
scenario code, coverage assertions and comparison rules stay there.
A check takes `--golden-dir DIR`: with `--write-golden` it writes its
golden (payload or summary) into DIR, otherwise it compares against
DIR instead of its own committed golden. Without the flag a check
behaves exactly as before, which is how the sweep runs its
`sweep_commands` (negative tests, determinism re-runs, variants like
bot-match-maps `aggressor-4242`).

A check retired into the corpus says so in its `check.json`:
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

## Running it by hand: tools/corpus.py

`./tools/corpus.py` is the developer-facing front door; the gate
runs the same `session.py` against the same locked goldens, so a
gate corpus failure reproduces locally one session at a time:

```bash
./tools/corpus.py list              # S1-S8: channels, replaces, golden source/files, budget
./tools/corpus.py verify            # cached goldens match goldens.lock? (read-only, lists missing)
./tools/corpus.py run S1            # one session vs its golden (dist/ by default)
./tools/corpus.py run --all         # every session, 2 at a time, longest first
```

`run` takes a session name or S-id, `--dist`, `--out` (default
`harness/out/corpus`, session subdir cleaned per run, log next to
it), `--slots` (default 2, as the gate) and `--fail-fast`. It
refuses a dist whose harness pack is not the pack `goldens.lock`
pins, ensures goldens through the loop if the cache does not match
the lock, and exits nonzero if any session fails. On failure it
names the channel and first divergence: the demo ledger artifact is
diffed here (first differing event frame/field, plus the first
screenshot over the perceptual limits), summary artifacts left in
`--out` (e.g. the qvm-traps summary) are diffed by key path, and
otherwise the check's own first-difference line is surfaced
(`semantic_difference` / `summary_difference` path, first differing
scene, summary key path parsed from the output). If none of that
exists it says so and shows the FAIL lines instead of inventing a
diff. Channel names for path diffs are inferred from the step and
path; the path itself is always printed.

`verify` never re-records. `verify --ensure` delegates to
`python3 -m loop corpus verify` (`ensure_goldens`): t0 sessions
re-record from the reference and must reproduce the lock, main-recorded
sessions cannot be restored that way (restore the cache, or move
the golden deliberately).

Moving the golden goes through the wrapper too, and only
whole-corpus: `./tools/corpus.py record --all
--i-know-this-moves-the-golden --reason "..."`. Without both the
flag and a non-empty reason it refuses and touches nothing;
per-session record is refused outright because `goldens.lock` locks
the whole corpus at one `corpus_version`, so moving one session
inside it would mix recording dates/sources under one version. The
wrapper never bumps `corpus_version` for you: bump it first if
`corpus.toml` changed, build main (S2-S8 record from `dist/`, S1
from the reference), record, verify main passes the new corpus,
then commit `corpus.toml` + `goldens.lock` together with the reason
in the commit message.
