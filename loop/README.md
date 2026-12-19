# Eval iteration loop

Deterministic scaffolding around a nondeterministic agent. One
iteration: branch off main, fire a model, let it pick and attempt
the next best task, commit whatever exists, then **independently**
evaluate with the harness. Merge to main only if the gate passes;
otherwise the branch is kept with its history and the loop returns
to a clean main, ready to spawn the next instance.

The agent's own claim of success never counts. The gate is the
contract (see `docs/harness.md`).

## Commands

```bash
python3 -m loop init                      # DB + dirs (idempotent)
python3 -m loop run-once --agent dry-run  # prove the loop, no model
python3 -m loop run-once --agent agy      # Antigravity/Neon headless
python3 -m loop run-once --agent claude   # Claude Code, Opus
python3 -m loop run-once --agent claude --task "QVM interpreter slice"
python3 -m loop status
python3 -m loop history [--attempt <id>]
python3 -m loop evaluate                  # gate current branch vs main
python3 -m unittest discover loop/tests -v
```

`run-once` flags: `--no-push`, `--skip-build`, `--skip-smoke`,
`--skip-seeded`, `--samples N`. Defaults in `loop/config.json`
(agent commands, timeouts, demo/seed/samples, merge push). Custom
agent: set `agents.custom.command` in config; `{prompt}`,
`{prompt_file}`, `{home}` placeholders are substituted.

## State machine

```mermaid
stateDiagram-v2
    [*] --> created
    created --> branched
    created --> aborted: dirty tree / not on main
    branched --> agent_running
    agent_running --> agent_done: exit 0
    agent_running --> agent_failed: nonzero / timeout
    agent_done --> committing
    agent_failed --> committing: partial work is history
    committing --> evaluating: independent gate
    evaluating --> eval_passed
    evaluating --> eval_failed
    eval_passed --> merging: substantive change
    eval_passed --> noop: gate passed, nothing to merge
    eval_failed --> kept_branch
    merging --> merged
    merging --> kept_branch: merge conflict
    merged --> [*]
    kept_branch --> [*]
    noop --> [*]
    aborted --> [*]
```

Transitions are validated in `loop/state.py` and persisted (attempt
row + event log) before the next phase runs. Every exit path returns
to a clean main; a lock file (`loop/.lock`) prevents concurrent runs.

## The gate (loop/evaluate.py)

In order, stop at first failure, every step recorded in the DB:

1. **forbidden-paths** — diff vs baseline: no assets/archives/demos/
   DBs, nothing under `dist/`, `harness/out/`, `.venv/`, `build/`,
   no images outside `docs/images/`, nothing over 1MB outside
   `engine/`.
2. **check-no-assets** — the repo's own guard.
3. **build** — `tools/build.sh` (emsdk sourced if present).
4. **smoke** — `harness/smoke.py` menu boot.
5. **seeded-compare** — `harness/playback.py compare`, baseline dist
   vs candidate dist, same demo+seed. Before branching, the loop
   snapshots main's engine artifacts (`ioquake3.html/js/wasm/config`
   + symlink to the harness pack) into gitignored
   `loop/.baseline-dist/`; the pack is identical content for both
   sides, the engine binary is what differs. If `dist/` has no build
   yet, the loop builds main first.

Merge additionally requires a **substantive change** (diff vs
baseline excluding the loop's own summary). A dry-run/no-op attempt
passes the gate and correctly merges nothing.

## Records: DB local, summary committed

- `loop/loop.db` (SQLite, gitignored): `runs`, `attempts`, `tasks`,
  `evaluations`, `events`. Machine-readable history; a future
  localhost monitor reads this. Not deployed, ever, by design.
- `loop/logs/` (gitignored): agent prompt/log, seeded-compare output.
- `loop/attempts/<attempt-id>.md` (**committed on the attempt
  branch**): task, behavior, rationale, gate results, outcome.
  Merges to main with successful work; stays on kept branches for
  failures. This is also how the next agent learns what was tried:
  the prompt tells it to read recent summaries.

Branch naming: `attempt/<YYYY-MM-DD>-<slug>` (slug from `--task`,
else `<agent>-<shortid>`). Attempt id = the part after `attempt/`.

## Agent contract (loop/prompt.md)

Read AGENTS.md + behavior tree (+ architecture proposal when one
exists), pick ONE next best task sized to a single behavior slice,
write `loop/attempts/task.json` (uncommitted; loop reads/removes
it), do the work under the steering rules, run harness checks
itself, commit on the branch. Never merge/push/switch branches;
the loop owns that. If it cannot finish, it commits partial work
and says so; the gate still runs.

Agent timeout 1800s, per-eval-step timeout 900s (config). Python
stdlib only; no new dependencies.
