# Pipelined loop design

Operator-approved 2026-12-20. Serial loop wall time is gate-dominated
(55-65%; checks avg 18.2 min, max 43.9, trending up) while agent time
(avg ~19 min Opus) is API-bound. Pipelining overlaps the next agent
with the current gate. It does not parallelize the gate: 1.5 cores,
gate is CPU-bound, one eval lane.

## Lanes

One orchestrator process (`python3 -m loop pipeline`), three lanes,
state in the existing SQLite DB (WAL, busy_timeout, one connection
per lane):

- **Agent lane** (1 at a time): creates attempt branch off current
  `main`, checks it out in its own git worktree
  (`loop/.worktrees/agent-<attempt-id>`), seeds `.venv` symlink and
  the harness pack, runs the agent there. On exit: collect
  `task.json`, commit whatever exists, register the slice claim,
  transition `committing -> eval_queued`, remove the worktree
  (work is committed on the branch), immediately start the next
  speculative attempt if depth allows.
- **Eval lane** (1 at a time, FIFO by attempt creation): persistent
  worktree `loop/.worktrees/eval`, detached HEAD at the attempt
  commit (a branch cannot be checked out in two worktrees).
  `prepare_manual` builds/pins the baseline snapshot for the
  attempt's `baseline_sha` (cached by stamp), then the unchanged
  `evaluate()` gate judges candidate vs baseline. Gate code,
  tolerances, checks, pins: identical to serial. No weakening.
- **Merge/finalize lane** (serialized, creation order): only the
  oldest non-terminal attempt may finalize, so merges land in the
  order attempts were created and a later pass never jumps an
  earlier attempt still in eval. Re-adds a worktree on the attempt
  branch to commit the summary, then merges to `main` in the main
  tree (which pipeline owns and keeps clean on `main`), pushes.
  Eval failures finalize as `kept_branch` here too and spawn a
  rescue attempt into the agent lane (chain cap 3, then the slice
  stops; failure-budget limits still apply at launch).

## Speculation depth

Cap 2 non-terminal attempts total (e.g. one evaluating + one agent
running). The agent lane idles rather than speculating deeper:
deeper speculation mostly manufactures rebase/re-eval work and
claim collisions on 1.5 cores.

Operator correction, 2026-12-22: depth is 1 (single lane), and the
agent lane reuses one golden worktree (`loop/.worktrees/agent`)
instead of a fresh worktree per attempt. Before spawn it is
strictly reset to the attempt branch (checkout -f, reset --hard,
git clean -fd) and verified clean at that HEAD; after the attempt
it is reset clean to the baseline. Clean without -x preserves
gitignored seeds/caches (dist pack, .venv, build/, target/), so
builds are progressive across attempts; `CARGO_TARGET_DIR`
(~/.cache/idtech3-wasm/cargo-target) is shared by agent, eval and
sanity subprocesses, and binder/build.sh honors it. The eval tree
gets the same strict reset per candidate, so untracked leftovers
cannot leak between evaluations. Reset is scoped to the lane
worktree: operator tree, loop DB and logs are never cleaned.
Eval/main-lane/sweep keep persistent worktrees because they
overlap the agent; merge keeps a per-merge worktree. The gate's
trusted checkout is retained: reset+verify proves the tree was
clean at spawn, not that the candidate's diff did not edit gate
code; gate code/tolerances still come from the baseline commit's
git objects and protected-paths still rejects gate edits. Agent
awareness of previous attempts is fine; no double-blind concern.

## Slice claims

Self-pick means the slice is known only when the agent finishes.
Two mechanisms, honest about that:

1. The prompt lists in-flight claims (title/behavior/paths of
   attempts not yet terminal) and instructs the agent to pick a
   different slice.
2. On agent exit the claim is registered (`claims` table,
   `task_key` normalized as in limits, plus changed paths). If it
   collides with an earlier in-flight claim (same task_key or
   overlapping changed paths), the later attempt is discarded
   before eval (`kept_branch`, outcome `claim_conflict`) instead
   of burning a gate slot. Claims release at terminal state.

## Main moved under a passed attempt

Attempt B was based on main@X; attempt A merged first, main is now
Y. At B's merge turn, compare changed paths A-side (`X..Y`) with
B-side (`X..B`):

- **Disjoint, and neither side touched a shared registry**
  (`binder/seams.toml`, `binder/retired.toml`, `Cargo.lock`,
  `binder/Cargo.lock`, `rust/Cargo.toml`, `docs/fix-plan.md`,
  `docs/coverage.md`): merge directly. The gate judged B against X;
  the merged tree X+A+B was not gated as a whole. This is the one
  semantic weakening vs serial, bounded to file-disjoint changes
  with registries excluded. It is also what serial merge-conflict
  handling already implicitly accepted for operator commits
  landing mid-attempt.
- **Overlap or registry touched**: rebase B onto Y in the merge
  worktree. Clean rebase: `baseline_sha := Y`, evaluations cleared,
  `eval_passed -> eval_queued`, re-eval FIFO against the new main
  (full gate, no shortcuts). Rebase conflict: abort, discard as
  `kept_branch` / `merge_conflict`, rescue may re-pick the slice
  on current main.

## Recovery

DB state is the queue. On orchestrator start, non-terminal attempts
requeue by state: `agent_running` with commits/dirty work in its
worktree -> commit + eval queue; without work -> `aborted` + rescue
re-pick. `committing` -> finish commit, eval queue. `evaluating`
-> `eval_queued` (gate restarts; partial evaluation rows cleared).
`eval_passed`/`merging` -> merge lane (merge re-derives from git,
already-merged is detected). VM replacement still kills the
orchestrator; watchdog relaunches it, recovery above resumes.
Heartbeat: `loop/logs/pipeline-heartbeat.json` every 30 s with lane
states; watchdog checks its mtime plus DB state.

Serial `run-once`/`resume` remain for operator use; they refuse to
start while the pipeline lock is live, and pipeline refuses while
the serial lock is live.

## CPU contention

Agent lane is API-bound; its occasional self-builds contend with
the gate on 1.5 cores and slow both. Accepted: overlap still wins
because most agent wall time is model latency. Check
parallelism/sharding/caching is a separate queued discussion, not
part of this change.
