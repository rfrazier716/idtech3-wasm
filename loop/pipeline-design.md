# Pipeline loop design

Operator-approved 2026-12-20 as a pipelined loop; single-lane
primary-tree layout since 2026-12-22 (see Speculation depth).
The gate is CPU-bound and corpus-dominated; one eval lane.

## Lanes

One orchestrator process (`python3 -m loop pipeline`), lanes as
threads, state in the existing SQLite DB (WAL, busy_timeout, one
connection per lane):

- **Agent lane** (1 at a time): creates the attempt branch off
  current `main`, checks it out in the primary tree (strict reset,
  verified clean), runs the agent there. On exit: collect
  `task.json`, commit whatever exists, register the slice claim,
  transition `committing -> eval_queued`, reset the primary tree
  clean to `main`.
- **Eval lane** (FIFO by attempt creation): checks the attempt
  branch back out in the primary tree (strict reset to the branch
  head) and runs the unchanged `evaluate()` gate, candidate vs
  baseline. Gate code, tolerances, checks, pins come from the
  baseline commit's git objects (`loop/.gate/trusted` export), not
  the candidate tree. No weakening.
- **Merge/finalize lane** (serialized, creation order): only the
  oldest non-terminal attempt may finalize. Checks the attempt
  branch out in the primary tree, commits the summary, merges to
  `main` in the same tree, pushes, leaves the tree clean on
  `main`. Eval failures finalize as `kept_branch` here too and
  spawn a rescue attempt (chain cap 3, then the slice stops;
  failure-budget limits still apply at launch).
- **Main lane**: sweeps and progress measurement on a pinned main
  commit in `loop/.worktrees/main` (detached), the one second
  tree, because they overlap the agent in the primary tree.

Agent, eval and merge phases serialize on one primary-tree lock;
at depth 1 they never need the tree simultaneously anyway.

## Speculation depth

Depth is 1 (single lane). History: depth 2 speculation with
per-attempt agent worktrees (2026-12-20), then one golden agent
worktree (2026-12-22 morning). Both are retired (operator
direction, 2026-12-22): the agent works on branches in the
primary tree, and a worktree is used only where a pinned main
must coexist (sweep/main lane, and the operator's gate-regress
replay tree). The golden-worktree layout stalled the merge lane
twice in one day when crash recovery left the attempt branch
checked out in the agent worktree and merge-worktree creation
error-looped; with the branch in the primary tree that failure
class does not exist, and recovery additionally detaches the
branch from any legacy lane worktree before checkout. A config
depth above 1 is clamped to 1 with a printed notice.

Strict reset is checkout -f, reset --hard, `git clean -fd`,
verified clean at the target HEAD. Clean without -x preserves
gitignored runtime state (loop DB/logs, `.gate`, `.worktrees`,
dist pack, `.venv`, build caches), so builds are progressive
across attempts; `CARGO_TARGET_DIR`
(~/.cache/idtech3-wasm/cargo-target) is shared by all lanes, and
binder/build.sh honors it. The pipeline owns the primary tree:
with no non-terminal attempt it refuses to start on a dirty or
non-main tree; with one, recovery owns the tree (below).
`touch loop/.pipeline-pause` drains the loop (in-flight work
finishes, nothing new launches).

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

Main moved while an attempt was in flight (operator commit, or a
legacy pipelined attempt). At the merge turn, compare changed
paths main-side (`X..Y`) with attempt-side (`X..B`):

- **Disjoint, and neither side touched a shared registry**
  (`binder/seams.toml`, `binder/retired.toml`, `Cargo.lock`,
  `binder/Cargo.lock`, `rust/Cargo.toml`, `docs/fix-plan.md`,
  `docs/coverage.md`): merge directly. The gate judged B against X;
  the merged tree X+A+B was not gated as a whole. This is the one
  semantic weakening vs serial, bounded to file-disjoint changes
  with registries excluded. It is also what serial merge-conflict
  handling already implicitly accepted for operator commits
  landing mid-attempt.
- **Overlap or registry touched**: rebase B onto Y in the
  primary tree. Clean rebase: `baseline_sha := Y`, evaluations cleared,
  `eval_passed -> eval_queued`, re-eval FIFO against the new main
  (full gate, no shortcuts). Rebase conflict: abort, discard as
  `kept_branch` / `merge_conflict`, rescue may re-pick the slice
  on current main.

## Recovery

DB state is the queue. On orchestrator start, non-terminal attempts
requeue by state: `agent_running` with commits or dirty work in
the primary tree (or a legacy agent worktree) -> commit it onto
the attempt branch, eval queue; without work -> `aborted` +
rescue re-pick, primary tree reset clean to `main`. Dirty work
that cannot be put on the branch is preserved under
`refs/loop-recovery/<attempt-id>`, never wiped. `committing` ->
finish commit, eval queue. `evaluating` -> `eval_queued` (gate
restarts; partial evaluation rows cleared). `eval_passed`/
`eval_failed`/`merging` -> merge lane, which aborts any partial
merge/rebase, strictly resets the primary tree to the attempt
branch, and re-derives the outcome from git (already-merged is
detected). A branch still checked out in a legacy lane worktree
is detached there first, so checkout cannot stall. Legacy lane
worktrees (agent/eval/merge-*/sweep/main-lane) are removed at
startup once recovery has secured their work, clean trees only.
VM replacement still kills the orchestrator; watchdog relaunches
it, recovery above resumes.
Heartbeat: `loop/logs/pipeline-heartbeat.json` every 30 s with lane
states; watchdog checks its mtime plus DB state.

Serial `run-once`/`resume` remain for operator use; they refuse to
start while the pipeline lock is live, and pipeline refuses while
the serial lock is live.

## CPU contention

Single-lane on 8 vCPU: agent, gate and merge are sequential in
the primary tree; only the sweep/main lane (nice'd, pinned main
tree) overlaps the agent. Eval wall time is corpus-dominated;
check selection is by crate dependency graph (see
loop/gate-redesign-plan.md).
