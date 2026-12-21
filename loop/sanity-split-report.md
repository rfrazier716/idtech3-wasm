# Sanity/gate split: report

Implemented per `loop/sanity-split-brief.md`. Loop not restarted, caulk
untouched.

## What changed

- `tools/sanity.py` (new, executable): runs all checks, prints every failure
  with rule and fix hint, exit 1/0, per-check timing table. Flags: `--quick`,
  `--baseline SHA`, `--root DIR`, `--only`, `--skip`. Checks: forbidden-paths,
  check-no-assets, rust-guardrails (includes the oracle README teeth rule),
  cargo-fmt, cargo-check, cargo-clippy, cargo-test, python-syntax,
  oracle-specs. It sources `~/.cargo/bin`; no emsdk. Missing rustfmt/clippy
  is reported as a failure with the install hint, not a crash.
- Gate (`loop/evaluate.py`): new first step `sanity` (trusted
  `tools/sanity.py --root <candidate> --baseline <sha>`, config
  `evaluation.sanity`, default true). The steps forbidden-paths,
  check-no-assets, rust-guardrails are gone from the gate, as is the
  `evaluation.guardrails` flag. `--skip-guardrails` became `--skip-sanity`.
  `gate-integrity` stays in the gate.
- Admission rejection plumbing: a failed `sanity` step makes
  `admission_rejected(evaluations)` true. The pipeline then sets
  `failure_class = admission_rejected`, the attempt summary outcome is
  `admission_rejected` (the DB state is still `eval_failed`, so the state
  machine is untouched), and the rescue job's hint carries the sanity
  failure list (new `DB.evaluation_output`). Later steps are recorded as
  skipped: no build, corpus or oracles. `run-once` returns outcome
  `admission_rejected` too. Behavior verdicts are unchanged.
- `tools/sanity.py` is a protected gate file (`loop/gate.py`
  `PROTECTED_FILES`).
- `loop/prompt.md` "Verify yourself, then commit" requires `./tools/sanity.py`
  to be clean before committing. README (tools section + layout), AGENTS.md
  command table and `loop/README.md` step list updated.
- `binder/rust-toolchain.toml` gains `components = ["rustfmt", "clippy"]`.
  The pinned 1.100.1 toolchain had neither installed; sanity needs both
  (installed here with `rustup component add`).

## Deviations from the brief, decide or object

1. **fmt and clippy are ratcheted, not tree-wide.** Main fails both today
   (7 clippy errors in `idt3-render`, rustfmt diffs in several files). The brief
   says do not mass-reformat, and a tree-wide rule would reject every
   candidate. Sanity runs `cargo fmt --check` / `cargo clippy -D warnings`
   over the workspace and fails only on findings in files the change touches
   (vs HEAD, or vs `--baseline`). Existing lint debt stays unfixed; whoever
   touches a file owns its lint. A compile failure with no per-file finding
   still fails.
2. **Regress replays skip the two lint checks** (`evaluation.sanity_skip`,
   set in `loop/regress.py`). The recorded real "pass" entry
   `2026-12-21-claude-opus-c31248` merged with fmt and clippy findings
   in the files it changed, because those rules did not exist. Replaying it
   under them flips a recorded verdict (first run: pass -> fail at sanity).
   All other sanity rules replay.
3. **`cargo check` is in sanity** (as decided in the brief); the engine C build
   via emcc stays in the gate as the eval prerequisite. Compile errors in
   Rust are now caught at admission; C and wasm link errors still cost a
   build.
4. Cargo in the gate uses a shared target dir
   (`~/.cache/idtech3-wasm/sanity-target`) so a fresh worktree is not a cold
   build. Concurrent gates serialize on cargo's lock.
5. The consecutive-failure budget (`limits.FAILED`) still counts an
   admission rejection as a failure: it ends in `kept_branch`. If you want
   rejections free, exclude `failure_class = admission_rejected` there. I did
   not, since an agent that commits a dirty tree is a failure to follow the
   prompt.
6. `loop/evaluate.py` keeps `forbidden_paths()` and its constants (unused by
   the gate; `tools/sanity.py` holds the duplicate, as required). Remove once
   nothing imports them.

## Verification

| # | What | Result |
|---|---|---|
| 1 | `./tools/sanity.py` on main | clean, 10.7 s warm (first run with cold target dir about 26 s). fmt/clippy pass only because of the ratchet (no changes touched). |
| 2 | JPEG branch `attempt/2026-12-21-claude-opus-5d9382`, `--baseline 369c7cc` (merge-base with main) | **FAIL, 15 problems, 33.5 s** full, **3.8 s** with `--quick`. Caught: the `image-jpeg: README.md does not document the negative test` (guardrails "oracles have teeth", plus `oracle-specs: image-jpeg: README.md missing`), and fmt and clippy findings in 6 changed jpeg files. cargo check and test passed. **Not caught, by design:** the fixture-coverage issue; that is eval-class. |
| 3 | `gate-regress` | see below |
| 4 | `python3 -m unittest discover loop/tests` | 131 tests OK. `tools/tests`: 90 OK (6 skipped, as before) incl. new `test_sanity.py` (failure aggregation, baseline mode, `--quick`, crashing check). New loop tests: admission rejection (failure_class, hint carries failure list, only sanity ran, later steps skipped), clean candidate, bad Python, `sanity: false`. |

### gate-regress

Entries replayed with the new gate (HEAD) and compared to the recorded
verdicts. "Old min" is the recorded replay wall time before the split.

| Entry | Expected | Got | Stopped at | New | Old |
|---|---|---|---|---|---|
| 2026-12-21-claude-opus-c31248 (real merged work) | pass | **pass** | none: sanity 16.5 s, gate-integrity, build 24.8 s, corpus 51.9 s, oracles 758.8 s | 14.1 min | 40.4 min |
| 2026-12-21-claude-opus-5d9382 (JPEG) | fail | fail | sanity (22.9 s: README teeth, oracle-specs, fmt, clippy) | 0.4 min | 43.2 min |
| mutant-compile-error | fail | fail | sanity (cargo check; 3.3 s) | 0.1 min | n/a |
| mutant-nop-sound-mixer | fail | fail | sanity (cargo test; 4.7 s) | 0.1 min | n/a |
| 2026-12-21-neon-xhigh-7813bc | noop | noop | admission | 0.0 min | 40.7 min |

Verdicts unchanged. The two mutants and the JPEG branch now fail at
admission instead of build/oracles, as intended. Not replayed: the
other 3 real passes, the 4 other noops, `mutant-snapshot-delta-off-by-one`,
`mutant-dropped-bot-goal` (behavior mutants: they should pass sanity and die
in the oracles as before, but that was not re-run, so unverified). The old
minutes are not like-for-like (the earlier recorded runs predate the
parallel check slots and the corpus).

Two replay attempts of the passing entry failed first for reasons of my
shell, not the gate: the oracle binder builds need `emar` (emsdk sourced) on
PATH. The recorded verdict above is from the run with emsdk and cargo on PATH.
First attempt also showed the lint flip described in deviation 2.

JPEG replay note: the "fail" is a sanity-class failure (README teeth). The
fixture-coverage defect that is the real eval-class problem there is not
caught by sanity, and was not what stopped the replay.

## Classification

Tiers: **S** sanity (agent runs it, seconds), **E-ledger** eval:
scenario run tracing the ledger vs t0 goldens, **E-dev** eval-deviation
(checks that cannot be a scenario ledger today).

### Gate stages

| Stage | Class | Note |
|---|---|---|
| forbidden-paths | S | moved into sanity |
| check-no-assets | S | moved into sanity |
| rust-guardrails (incl. README teeth rule) | S | moved into sanity |
| fmt / check / clippy / test (new) | S | |
| python syntax, oracle-spec presence (new) | S | |
| gate-integrity | gate | trust boundary: the candidate cannot self-certify, so it is not in the agent's command. |
| build (emcc) | gate prerequisite | compile errors are sanity-class in principle; Rust ones now are (cargo check). C/link errors still need the engine build. Deviation noted. |
| corpus S1 (menu boot + seeded demo vs t0 golden) | E-ledger | |
| oracles | see table | |
| sweep (negative tests, determinism re-runs) | sweep | stays in the sweep lane |
| measure-progress | informational | main lane, never gates |
| legacy smoke / seeded-compare / reference-compare | legacy | off while `corpus` is on |

### The 23 oracle checks

| Oracle | Class | Why |
|---|---|---|
| bot-match | E-ledger | live match, ledger per tick |
| bot-match-maps | E-ledger | same machinery, 2 more matches |
| ctf-match | E-ledger | live team match |
| network-schedule | E-ledger | live match under a seeded impairment hook |
| server-lifecycle | E-ledger | live match, lifecycle transitions |
| renderer-scenes | E-ledger | screenshots vs golden pictures |
| qvm-traps | E-ledger | transcript recorder plus multi-QVM scenario (trap table is static data, S-like, but the record scenarios are ledger) |
| collision | E-dev, gap + behavior | gap: real-map queries are not traced by any corpus scenario; behavior: generated synthetic maps and error strings are unreachable by a played game |
| image-files | E-dev, behavior | damaged and generated files, missing-file probes; corpus only loads pictures that the pack has (also gap for those) |
| image-pvr | E-dev, behavior | packs contain no PVR files; README says the gate alone says nothing about it |
| impact-marks | E-dev, gap | marks come from a live shooting match; a scenario with fire and screenshots would cover real maps. Arbitrary polygons are a lesser behavior part. **Corrected grouping:** mostly gap, not behavior |
| light-grid | E-dev, gap | lighting is visible in screenshots and in model lighting; renderer scene pictures cover it once folded in |
| material-scripts | E-dev, gap + behavior | linked slice; refused/torture scripts are behavior, pack lookups are gap |
| material-parse | E-dev, gap (unlinked) | Rust side is a native program, not in the product: nothing in the product to scenario-test. Moves into scenarios when the renderer cuts over |
| material-catalog | E-dev, gap (unlinked) | same, unlinked renderer slice 2 |
| model-tags | E-dev, gap | tag lerp and bounds are used by every playing cgame, but no ledger traces them. Correction to the brief: gap, not behavior |
| pk3-files | E-dev, behavior | corrupt/damaged archives, handle semantics, fault injection on real files; boot loads (corpus S1) cover the happy path (gap) |
| qvm-opcodes | E-dev, behavior | synthetic QVMs: edge operands (NaN, INT_MIN/-1, shifts) no shipped QVM executes |
| qvm-runtime | E-dev, behavior | synthetic guests, faults, 400 random programs, UB cases |
| snapshot-codec | E-dev, gap + behavior | gap: demo decode and re-encode is what corpus S1 already plays; behavior: generated values and fuzz |
| sound | E-dev, gap + behavior | gap: ledger taps sound events but not mixer output; behavior: synthetic WAVs |
| view-pvs | E-dev, gap | `inPVS` answers are in every live scene; no ledger traces them |
| virtual-clock | E-dev, behavior | synthetic probe QVMs, injected 180 ms wall-clock stall |

Where I corrected your grouping: impact-marks and model-tags are gap rather
than behavior; collision, material-scripts, sound and snapshot-codec are a
mix; material-parse and material-catalog are "unlinked", a third reason,
not a harness gap in the corpus.

Flagged deviations, call per item:

- **gap, fold into the corpus:** impact-marks, light-grid, model-tags,
  view-pvs, the real-map half of collision, the demo half of snapshot-codec,
  the pack-sound half of sound. Fix: more scenarios (S2+: live match with fire,
  model-heavy scenes) with the ledger tracing the answers.
- **gap, unlinked:** material-parse, material-catalog. Becomes a scenario
  at the renderer cutover.
- **behavior, stays differential:** qvm-opcodes, qvm-runtime, virtual-clock,
  image-pvr, the fault half of pk3-files and image-files, generated half of
  collision, snapshot-codec, sound.

## What remains

- Corpus S2-S8: fold the "gap" differentials into ledger scenarios; keep the
  behavior ones as a named differential tier, and rename the oracle dir/concept
  so "oracle" does not mean both (scenario evals vs differential checks).
- Lint debt: 7 clippy errors in `idt3-render` and several fmt diffs on main;
  one cleanup commit and then switch the ratchet to tree-wide.
- Move `forbidden_paths()` out of `loop/evaluate.py`.
- A CI job running `./tools/sanity.py` (the workflow runs the pieces separately today).
