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
python3 -m loop run-once --agent claude-opus
python3 -m loop pipeline --agents claude-opus,neon-xhigh,helium-xhigh
python3 -m loop run-once --agent neon-xhigh --task "QVM interpreter slice"
python3 -m loop run-once --agent agy --model gemini-4-carbon-high
python3 -m loop resume [--attempt <id>] [--no-push]  # recover crash
python3 -m loop status                    # + costs, limits, active blocks
python3 -m loop progress                  # ours-vs-legacy trend + chart
python3 -m loop history [--attempt <id>]
python3 -m loop evaluate                  # gate current branch vs main
python3 -m loop gate-regress [--only ID ...] [--gate-ref REF]  # replay past verdicts
python3 -m loop corpus record|verify      # operator: t0 goldens (harness/corpus/)
python3 -m unittest discover loop/tests -v
```

`run-once` flags: `--no-push`, `--skip-build`, `--skip-smoke`,
`--skip-seeded`, `--skip-checks`, `--skip-measure`, `--allow-gate-changes`,
`--samples N` (progress is only measured at the baseline's sample
count, 10), `--override-limits` (see "Limits"). `resume` accepts the same evaluation/push flags plus
`--attempt ID`, `--rerun-agent`, and `--abort`. Defaults in
`loop/config.json` (agents, prices, limits, timeouts,
demo/seed/samples, merge push).

## Pipeline mode

`pipeline` runs single-lane (`pipeline.depth` 1) with no agent
worktree: the attempt branch is checked out in the primary tree,
strictly reset and verified clean before spawn (gitignored
build/dist caches carry over, `CARGO_TARGET_DIR` is shared across
lanes), the agent works there, the eval lane gates that same
checkout, and the merge/finalize lane commits the summary and
merges to main there, serialized by one primary-tree lock. The
only second tree is `loop/.worktrees/main`, a pinned detached
main checkout for sweeps and progress measurement, which overlap
the agent. Gate code/tolerances come from the baseline commit's
git objects (`loop/.gate/trusted`), never the candidate tree.
Depth above 1 is clamped to 1: speculation needed per-attempt
agent worktrees, and that model is retired. Slice claims in the
DB and in the prompt, eval failure spawns a rescue job (in the
DB `jobs` table, so a restart cannot strand it), main-moved
overlap rebases and re-runs the full gate, disjoint main-moved
merges directly. `touch loop/.pipeline-pause` drains: in-flight
work finishes, nothing new launches; remove it to resume.
Design, semantics, and recovery: `loop/pipeline-design.md`.
Serial `run-once` and `pipeline` refuse to run while the other's
lock is live.

## Agents and models

Every agent gets the same prompt and the same gate. `agents` in
`loop/config.json` is the registry:

| `--agent` | Harness (CLI) | Model passed to the CLI | Effort |
|---|---|---|---|
| `claude-opus` (alias `claude`) | Claude Code | `opus` | CLI default |
| `neon-xhigh` (alias `agy`) | Antigravity | `gemini-4-neon-xhigh` | xhigh |
| `neon-high` | Antigravity | `gemini-4-neon-high` | high |
| `helium-xhigh` | Antigravity | `gemini-helium-xhigh` | xhigh |
| `helium-high` | Antigravity | `gemini-helium-high` | high |
| `dry-run` | none | none | |
| `custom` | your command | optional | |

- `harnesses` holds one command template per CLI. Placeholders:
  `{model}`, `{prompt}`, `{prompt_file}`, `{home}`.
- `--model NAME` replaces `{model}` for one run. The recorded effort
  then comes from the name's suffix (`-low` ... `-max`), else `default`.
  `agy models` lists the Antigravity names.
- To add an agent, add an entry with `harness`, `provider`, `model`, and
  `effort`. For `custom`, set `agents.custom.command`.
- Running the same task twice in a day appends `-<agent>-<id>` to the
  attempt id, so models can be compared on one task.

## Usage and cost

**All costs are imputed API-equivalent values, not money billed.** The
agents run on subscription plans.

Each attempt records harness, provider, model, effort, agent wall time,
tokens, cost, and the CLI's raw usage JSON in the DB. The summary and
`status`/`history` show them, with totals per model and for the project.
Attempts from before this was added have no values and are left out of
the totals.

| Cost source | Meaning |
|---|---|
| `provider` | The CLI reported it (Claude Code's `total_cost_usd`) |
| `estimated` | Tokens x `prices` in `loop/config.json` (Antigravity reports tokens but no cost) |
| `estimated-placeholder` | Same, but the price is a stand-in |

Prices in the config are standard-tier API list rates per 1M tokens,
verified 2026-12-19, each with its source in `loop/config.json`:
Gemini 4 Neon $3/$15 (cached input $0.15), Gemini Helium $1.50/$7.50
(cached $0.075), Claude Opus 5.5 $4/$20 (cache read $0.20, 5-minute
cache write $5). When a rate changes, update the entry's `source` and
`date`. Recorded costs are not recalculated, but the tokens are in the
DB.

Tokens are normalized: input excludes cached tokens, output includes
thinking. Antigravity does not document which of its counts overlap, so
`loop/usage.py` infers it from `total_tokens`. If usage is missing or
unreadable, the cost is "unknown" and the attempt continues. That
includes runs killed by the timeout, because the CLIs print usage only at
the end. Antigravity's own limit is therefore 29 minutes, just under the
loop's 30.

## Limits

`run-once` checks three limits before it starts an agent. If one blocks,
it prints the reason, exits nonzero, and creates no branch or attempt.
`status` shows the limits, today's spend, the headroom, and every active
block. The costs are the imputed values above, not money billed.

| `limits` in `loop/config.json` | Default | Blocks when | Until |
|---|---|---|---|
| `per_day_cost_usd` | 40 | today's recorded cost is at or over the cap | the next UTC day |
| `per_attempt_cost_usd` | 10 | an attempt's recorded cost was over the cap | an operator override |
| `max_consecutive_failures` | 3 | the assigned task failed this often since it last merged | the task merges |

A missing key or section means the default; `null` turns a limit off.
Unknown keys and invalid values are errors.

- **No limit stops a running agent.** The CLIs report cost only when they
  exit. If less than one per-attempt cap is left for the day, `run-once`
  warns but still launches, so a day can end over its cap.
- **Unknown costs count as 0**, for example after a timeout. `status` shows
  how many of today's attempts that affects.
- **Day**: an attempt counts on the UTC day it was created.
- **Failure**: an attempt that ended in `kept_branch` (gate failed, merge
  conflict, branch missing) or stopped in `eval_failed`. `noop` and
  `aborted` neither count nor reset. Only a merge resets.
- **Same task**: the full `--task` text matches, ignoring case, spacing,
  and punctuation. It is also compared with the title the agent recorded,
  because attempts from before limits existed have only that. Rewording
  the task starts a new count. Without `--task` the task is not known
  before launch, so the failure budget does not apply.
- **`--override-limits`** (operator only) ignores all limits for one run.
  It also clears earlier per-attempt breaches, but not one the run itself
  causes. What it bypassed is stored in `attempts.limits_override` and in
  the attempt summary. Breaches are in the summary, `status`, and
  `history`.
- **`resume` is never blocked**, even with `--rerun-agent`. Its cost is
  recorded and can block later launches.
- `dry-run` is exempt and is not counted. `evaluate` starts no agent.

## State machine

```mermaid
stateDiagram-v2
    [*] --> created
    created --> branched
    created --> aborted: dirty tree / not on main
    branched --> agent_running
    agent_running --> agent_done: exit 0
    agent_running --> agent_failed: nonzero / timeout
    agent_running --> aborted: resume --abort (no work)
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

## Crash recovery and resume

If the runner dies mid-iteration (e.g. runtime restart, host crash,
or `SIGKILL`), `python3 -m loop status` reports any non-terminal
attempt alongside lock/branch status and hints `python3 -m loop resume`
(live runs are shown as active; manual `loop evaluate` pre-checks are
not flagged as interrupted).

```bash
python3 -m loop resume                          # latest non-terminal attempt
python3 -m loop resume --attempt <id> --no-push # specific attempt, skip push
python3 -m loop resume --attempt <id> --rerun-agent  # only if no commits/work
python3 -m loop resume --attempt <id> --abort        # abort mid-agent with no work
```

- **Lock liveness**: `loop/.lock` stores the runner PID. `resume`
  checks PID liveness (rejecting zombie processes and handling missing,
  empty, negative, or garbage PIDs). A stale/corrupt lock is cleared;
  a live lock is **never** cleared. `run-once` refuses any existing
  lock and points to `resume` when the PID is dead.
- **State re-entry** (every transition validated by `loop/state.py`):
  - `created` / `branched`: aborts cleanly (`-> aborted`) by default so
    `resume` never launches a paid model unprompted; with
    `--rerun-agent`, creates or reuses the attempt branch idempotently
    and runs the agent. If commits or dirty work already exist on the
    branch, preserves them and proceeds to commit/evaluate instead.
  - `agent_running`: if commits or uncommitted work exist on the
    attempt branch, treats the run as `agent_failed` and proceeds to
    commit and evaluate (**never** re-runs the agent if a commit exists
    on the attempt branch, even with `--rerun-agent`). If no work
    exists, does not silently re-run from scratch: reports any captured
    session/conversation ID and the exact manual resume command, or
    lets the operator pass `--rerun-agent` or `--abort`.
  - `agent_done` / `agent_failed` / `committing`: commits any remaining
    dirty work idempotently (no empty duplicate commits) and proceeds
    to `evaluating`.
  - `evaluating`: rebuilds the baseline snapshot from `baseline_sha`
    git objects when `seeded_compare` is enabled (so post-crash
    tampering cannot stand), clears any partial `evaluations` rows for
    that attempt, re-runs the gate, and upserts the single `progress`
    row (no duplicates).
  - `eval_failed`: writes/commits the summary idempotently and
    transitions to `kept_branch`.
  - `eval_passed`: re-derives the merge-vs-noop decision from
    `substantive_files(baseline_sha)` in git, commits the summary
    idempotently, and proceeds to `merging` or `noop`.
  - `merging`: verifies actual git state before merging — aborts any
    leftover `MERGE_HEAD`, checks whether the attempt branch (or
    recorded `head_sha`) is already an ancestor of `main` (marking
    `merged` without double-merging), and otherwise performs the
    `--no-ff` merge cleanly.
  - Terminal (`merged`, `kept_branch`, `noop`, `aborted`): reports
    nothing to do and exits 0.
- **Agent session / conversation IDs**: `run-once` captures Claude
  Code's `session_id` and Antigravity's `conversation_id` from JSON
  output into `attempts.session_id` (added via idempotent migration
  preserving older rows); `resume` also harvests `*-agent.stdout.json`
  or `usage_json` if the runner died before writing the column. When an
  agent died mid-run with no work, `resume` prints the ID and exact
  command (`claude --resume <id>` or `agy --conversation <id>`).

## The gate (loop/evaluate.py)

Redesign: `loop/gate-redesign-plan.md`; what is implemented and the
measured replays: `loop/gate-redesign-report.md`. "Check" below means
a deterministic check (`harness/checks/<slice>/`, still called checks
in paths and step names).

**Admission** (before the gate): an attempt whose diff is empty (only
its own summary) is finalized as `noop` and never reaches the gate.
`failure_class` records `noop`, or `infra-auth` when the agent produced
nothing (zero output tokens, auth or quota error); the pipeline then
pauses that agent for `pipeline.auth_pause_s` (circuit breaker), and
no rescue is spawned.

Then, in order, stop at first failure, every step recorded in the DB:

1. **sanity** — the baseline's `tools/sanity.py --baseline <sha>` on
   the candidate tree (`evaluation.sanity`, default on): forbidden
   paths, asset guard, rust guardrails, fmt/check/clippy/test, Python
   syntax, check specs. Failing it is an **admission rejection**
   (`failure_class` `admission_rejected`, summary outcome
   `admission_rejected`): nothing below runs, and the pipeline queues a
   rescue job whose hint carries the failure list. Agents run the same
   command themselves before committing.
2. **gate-integrity** — the candidate did not edit the gate (below);
   stays in the gate because a candidate cannot self-certify.
3. **build** — `tools/build.sh` (emsdk sourced if present), in place,
   so incremental.
4. **corpus** — the fixed corpus (`harness/corpus/corpus.toml`,
   sessions S1-S8: demo, ffa, ffa-shouse, ctf, lifecycle, netsched,
   scenes, synthvm; see `harness/corpus/README.md`), each compared
   with its **t0 golden**: recorded once from the frozen all-C engine
   pinned in `loop/reference.json`, cached in gitignored
   `loop/.gate-cache/` (shared by the primary and pinned-main
   trees), sha256 pinned in
   the committed `harness/corpus/goldens.lock`.
   `evaluation.corpus_slots` (2) sessions at a time, longest first
   (last wall times in `loop/.gate-cache/corpus-times.json`), no new
   one after a failure. Main is never built or replayed for
   comparison, so drift cannot add up across merges. An empty cache
   is refilled from the reference and must reproduce the lock; a pack
   or reference that does not match the lock fails the step as
   infrastructure. Changing the corpus is an operator decision:
   bump `corpus_version`, `python3 -m loop corpus record`, commit
   the lock. Nothing re-records goldens from a Rust build.
5. **checks** — corpus scenarios (step 4) are law and run every
   attempt; a merged per-module check runs the `"commands"` of its
   `check.json` only when the candidate diff mutates a crate its
   declared root `"crates"` transitively depend on, or the check
   itself (selection by reverse dependency from the cargo graph;
   binder/shim/build-script diffs select none, build+corpus+sanity
   judge those; a `"c_only"` or legacy spec selects by its
   `"paths"`, a spec declaring neither always runs; no negative
   test, no determinism re-run), except a
   check retired into a corpus session (`"corpus_session"` set,
   `"commands": []`), which step 4 already judges. Scoped-out checks
   are listed in the step output. A check the candidate adds always
   runs `"commands"` and then `"sweep_commands"` (its negative
   test), once, cannot claim a corpus session, and must declare
   `"crates"` (or `"c_only"` + `"paths"`) and `"expires"` (sanity
   enforces both, plus
   `"provisional_since"`; an expired check fails sanity until it is
   retired into the corpus or renewed). `evaluation.check_slots` (2) checks at a time,
   longest first (last wall times in
   `loop/.gate-cache/check-times.json`), no new one after a failure.
   Full per-check logs: `loop/logs/checks-<attempt>/<check>.log`.
   `--skip-checks` turns the step off.

Legacy steps, used when `evaluation.corpus` is false (and by the loop's
own tests): **smoke**, **seeded-compare** (main's build, built before
every attempt into `loop/.baseline-dist/`, vs the candidate) and
**reference-compare** (the frozen reference recorded again every
attempt).

`sweep_commands` (negative tests, determinism re-runs, the bot-match
variants left out per attempt) run in the sweep lane, which runs
every check regardless of crate scoping,
(`python3 -m loop sweep`, also run by the pipeline when idle),
together with the corpus twice; `sweep.slots` sessions/checks at a
time. A check retired into the corpus keeps its `sweep_commands`, so
the sweep still proves it has teeth.

**measure-progress** no longer runs in the eval lane
(`evaluation.measure_progress: false`); the pipeline's main lane runs
it on main HEAD after merges, when the eval lane is idle, at
`main_lane.nice`, recorded in the `main_progress` table. It never
decides anything.

**Regression set**: `loop/regress/set.json` lists past attempts with
their verdicts and seeded mutants (patches on a fixed base). `python3
-m loop gate-regress` replays them through the gate of `--gate-ref`
(default HEAD) in `loop/.worktrees/regress`, with its own DB and logs in
`loop/.regress/`, and fails on any verdict that differs. Every gate
change must keep it green.

### Gate integrity (loop/gate.py)

- Harness scripts, tolerances, and the asset guard are extracted from
  the baseline commit into `loop/.gate/trusted/` and run from there.
- A diff touching `harness/`, `loop/`, `tools/profile.py`, or
  `tools/check-no-assets.sh` fails. Otherwise a looser gate could merge
  and judge the next candidate. Exceptions: new slice directories in
  `harness/checks/` (a merged check may not be changed or deleted),
  `loop/attempts/`, and the two READMEs.
- `--allow-gate-changes` (on `run-once`, `resume`, and `evaluate`) lets an
  operator run an attempt that is supposed to change the gate. The
  baseline's harness still judges it. Review such a diff by hand.
- Legacy mode: the baseline and reference builds are hashed before the
  agent starts and checked again before comparing. Corpus mode: the
  goldens, the pack and the reference commit are checked against the
  baseline's `harness/corpus/goldens.lock`.

Limits: this catches mistakes and shortcuts, it is not a sandbox. The
agent runs as the same user, so it could alter `.venv/`, `build/`, or
the loop's database. `tools/build.sh` and `tools/build-profile.sh` are
the candidate's own, because Rust slices have to change them.
`python3 -m loop evaluate` runs the branch's loop code (with the
baseline's config and harness) and is a pre-check, not the merge gate.

Merge additionally requires a **substantive change** (diff vs
baseline excluding the loop's own summary). A dry-run/no-op attempt
is finalized at admission and merges nothing.

## Records: DB local, summary committed

- `loop/loop.db` (SQLite, gitignored): `runs`, `attempts`, `tasks`,
  `evaluations`, `events`. Machine-readable history; a future
  localhost monitor reads this. Not deployed, ever, by design.
- `loop/logs/` (gitignored): agent prompt/log, the CLI's raw JSON
  (`*-agent.stdout.json`), seeded-compare output.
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

Before finishing, the agent adds `review` to task.json, with answers to
the four questions of fix-plan 3.5: `observable`, `c_structures`,
`quirks`, `retired_c`. The summary prints them, or `NOT ANSWERED`. The
gate does not judge them. A slice with no real answer to `c_structures`
(which C structures were not carried over, and what replaced them) goes
back, whatever the gate said.

Agent timeout: per agent `timeout_s` by model tier (haiku 1200s, sonnet 2400s, opus 3600s; the prompt states it), else `agent_timeout_s` 1800s; per-eval-step timeout 900s (config). Python
stdlib only; no new dependencies.

## Progress metric: percentage of the engine that is ours

Headline: legacy engine execution eliminated vs the fixed
all-legacy baseline, climbing per merged attempt. Two numbers,
never conflated (full rationale in `loop/progress.py`):

- **Measured** (the real metric): legacy elimination against a
  **fixed baseline**, in **deterministic executed instructions**,
  not walltime:
  `progress% = 100 * (1 - legacy_executed_now / legacy_executed_baseline)`,
  same seeded demo both sides. Two reasons. (1) Incentives: share
  of current CPU time has a moving denominator and rewards
  inefficient new code (slower Rust inflates its own share);
  fixed-baseline progress only rises when legacy code actually
  stops executing. (2) Repeatability: walltime varies run to run
  with machine load; instruction/call counters on a seeded demo
  are identical across runs. Walltime survives only as a secondary
  perf ratio (`total_time / baseline_total_time`, median of
  repeats, >1 = slower), alongside ours/shim share of current
  execution. Neither is ever the headline.
  Measurement path (implemented and proven,
  `tools/build-profile.sh` + `tools/profile.py`): profile build
  with LLVM PGO counters (`-fprofile-instr-generate`; the first
  attempt, `-finstrument-functions`, made the engine idle after
  init), per-function entry counters dumped in-engine at a
  deterministic ledger sample frame (`harness/profile_hook.c`),
  executed instructions estimated as
  sum(entry_count x static instruction count) with frozen
  per-function weights from the profile wasm. Baseline frozen
  2026-12-20: 38,594,667,505 estimated legacy executed instructions,
  108,697,048 calls, seeded demo `demo088-test1` seed 1337,
  10 samples, interpreter included, harness JPEG encoding excluded. Two
  runs gave identical counts. Largest entries: `huffman.c:increment`
  29.7%, `COM_ParseExt` 24.9%, the QVM interpreter loop 18.3%,
  `CL_CgameSystemCalls` 7.1%. The baseline before this one
  (39,744,828,076) charged the harness's own screenshots to the engine;
  the difference is exactly the 1,150,160,571 now listed as harness.
  Inlined functions have no standalone body and are excluded from
  the sum (their instructions are inside callers' weights;
  excluding avoids double counting), so call counts include
  ~56M inlined-helper calls the executed sum does not itemize.
  **The first baseline (445,505,836) was wrong.** The dump stepped
  through LLVM's records at 48 bytes, but this compiler writes 56, so
  it saw about one function in six. The counts were repeatable, which
  is why the repeat check did not notice. `tools/profile.py` now
  rejects a dump with leftover bytes, unknown function names, or no
  `Com_Frame`. Numbers and cost rankings from before this fix are void.
  Honest limits: this is not a basic-block counter; loop trip
  counts inside a function are weighted by static size, so a
  function with a hot inner loop is underweighted relative to
  true executed instructions, and one that usually returns early is
  overweighted (likely for `increment` and `COM_ParseExt`). Startup and
  map loading are included. It is deterministic, repeatable,
  and monotone in the right direction; treat the third decimal
  as noise. Per-function call counts are recorded as diagnostics
  and feed task prioritization (below). Scope is engine-side
  execution only: QVM guest bytecode (game/cgame/ui) excluded, it
  is content and stays QVM by design; harness/web host code
  excluded too. Baseline (`loop/profile-baseline.json`, committed)
  is frozen once from the all-legacy engine; rebaselining is a
  deliberate documented event, never silent.

  How each kind of code is charged (`account()` in
  `tools/profile.py`):
  - *Legacy C*: entry count x the weight frozen in the baseline, so
    unrelated codegen changes do not move progress. C functions the
    baseline does not know (new or renamed) count as legacy at their
    current size and are listed in the report.
  - *Ours and shim*: entry count x current size. Rust is recognized by
    its mangled symbol names, unmangled exports by the prefixes
    `idt3_rs_` (ours) and `idt3_shim_` (shim). A build that contains
    Rust without counters is an error, not 0.
  - *Harness*: the JPEG encoder only runs for the harness's screenshots,
    so it is reported as `harness_jpeg` and left out of legacy and
    progress. The list is `HARNESS` in `tools/profile.py`. Code shared
    with the decoder stays charged, because textures use it.
  - *Interpreter loops*: one entry runs thousands of guest
    instructions, so they are charged per dispatch: the highest region
    counter in `VM_CallInterpreted` (the dispatch label) x the mean
    opcode handler size, `VM_Call` weight / 60 opcodes. The C loop is
    inlined into `VM_Call`, which is why the entry-based metric missed
    it. A Rust interpreter is counted the same way if its loop is in
    `idt3_rs_vm_run`.

  Measurement fails if a function that had counters in the baseline is
  still linked but has none now: it would read as eliminated. When
  several files have a static of the same name, the wasm does not say
  whose body is left, so the check assumes the worst unless the file has
  no counters left at all. It cannot see a function that was renamed or
  fully inlined into its callers while losing its counters.

  Limits of the interpreter figure: it is an average, not weighted by
  which opcodes run, and slightly high because `VM_Call` contains more
  than the loop. Rust's coverage counters may not include one per
  dispatch, so check that number when the first Rust VM lands. The
  guest's own logic is still excluded; only the engine's work of
  interpreting it counts.
- **Proxy** (today): static LOC share over the same scope,
  `engine/code/**/*.{c,h}` legacy vs `rust/**/*.rs` ours plus
  shim (`binder/**/*.rs` + `idtech3-wasm:`-marked patch lines).
  LOC is a weak stand-in for execution (hot loops vs cold init),
  always labeled proxy. Baseline: ~0% ours.

Every attempt records both in the DB `progress` table and in its
committed summary; `python3 -m loop progress` prints the trend and
regenerates gitignored `loop/progress.csv` + `loop/progress.svg`
(dashed = proxy, solid = measured). Chart files are generated, not
committed, so they never make a no-op attempt look substantive.

## Prioritization and predicted vs actual

The agent prompt injects the top legacy functions by
executed-instruction cost from `loop/profile-baseline.json`.
Cost plus complexity/validation risk (behavior-tree substitution
order) guides the pick, under a guardrail: expensive-first does
not override behavior-by-behavior, narrow-boundary-first steering.
A hot function inside an entangled behavior is not automatically
first; the enabling slice that makes it substitutable may be.
The agent must justify its pick citing cost, complexity, and
boundary cleanliness, and record `predicted_progress_delta_pct`
in task.json. The loop stores the prediction and the summary
compares predicted vs actual measured delta after evaluation.
