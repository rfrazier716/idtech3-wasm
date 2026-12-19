"""One loop iteration: branch -> agent -> commit -> evaluate -> merge/keep.

Deterministic scaffolding; the only nondeterministic part is the
agent process itself. Whatever the agent does, the loop always ends
back on a clean main, with the attempt in the DB and a summary
markdown committed on the attempt branch (merged to main with it on
success, kept on the branch on failure/noop).
"""
import json
import os
import shutil
import subprocess
import time
import uuid
from datetime import date
from pathlib import Path

from .db import DB, now
from .evaluate import evaluate, prepare, substantive_files
from .gitutil import current_branch, git, head_sha, is_dirty, slugify
from .progress import measure, write_chart
from .state import State
from . import usage

ROOT = Path(__file__).resolve().parent.parent
LOOP_DIR = ROOT / "loop"


def load_config() -> dict:
    return json.loads((LOOP_DIR / "config.json").read_text())


def resolve_agent(cfg: dict, name: str, model: str | None = None) -> dict:
    """Registry entry merged over its harness, aliases followed.

    -> {name, harness, provider, model, effort, command, ...};
    command None means internal dry-run."""
    agents = cfg["agents"]
    seen = set()
    while (spec := agents.get(name, {} if name == "dry-run" else None)
           ) is not None and "alias" in spec:
        if name in seen:
            raise SystemExit(f"agent alias loop at {name!r}")
        seen.add(name)
        name = spec["alias"]
    if spec is None:
        raise SystemExit(f"unknown agent {name!r}; config has "
                         f"{sorted(agents)}")
    harness = spec.get("harness", name)
    out = {"provider": None, "model": None, "effort": None, "command": None,
           **cfg.get("harnesses", {}).get(harness, {}), **spec,
           "name": name, "harness": harness}
    if name == "dry-run":
        out["command"] = None
    elif not out["command"]:
        raise SystemExit(f"agent {name!r} has no command in "
                         "loop/config.json (set one for custom)")
    takes_model = any("{model}" in p for p in out["command"] or [])
    if model:
        if not takes_model:
            raise SystemExit(f"agent {name!r} has no {{model}} placeholder "
                             "in its command; --model would be ignored")
        if model != out["model"]:
            # agy puts the effort in the model name.
            suffix = usage.EFFORT_SUFFIX.search(model)
            out["effort"] = suffix.group(1) if suffix else "default"
            if model.startswith("gemini"):
                out["provider"] = "google"
            elif model.startswith(("claude", "opus", "sonnet", "haiku",
                                   "fable")):
                out["provider"] = "anthropic"
            out["model"] = model
    elif takes_model and not out["model"]:
        raise SystemExit(f"agent {name!r} needs a model (--model)")
    return out


def agent_command(spec: dict, prompt: str, prompt_file: Path):
    """Fill the command template; None means internal dry-run."""
    if spec["command"] is None:
        return None
    # {prompt} last: placeholders inside the prompt text stay as they are.
    cmd = [p.replace("{model}", spec["model"] or "")
            .replace("{prompt_file}", str(prompt_file))
            .replace("{home}", str(Path.home()))
            .replace("{prompt}", prompt) for p in spec["command"]]
    if (spec.get("fallback_bin") and not Path(cmd[0]).exists()
            and shutil.which(cmd[0]) is None):
        cmd[0] = spec["fallback_bin"]
    return cmd


def run_agent(spec, cmd, log_path: Path, timeout, prices):
    """Run the CLI -> (exit code, usage columns for the attempt).

    JSON output is kept as <log>.stdout.json; the log itself gets the
    readable answer plus stderr, as with text output."""
    as_json = spec.get("output_format") == "json"
    raw_path = log_path.with_suffix(".stdout.json")
    err_path = log_path.with_suffix(".stderr")
    t0 = time.monotonic()
    with open(raw_path if as_json else log_path, "w") as out, \
            open(err_path if as_json else os.devnull, "w") as err:
        try:
            code = subprocess.run(
                cmd, cwd=ROOT, stdin=subprocess.DEVNULL, stdout=out,
                stderr=err if as_json else subprocess.STDOUT,
                timeout=timeout).returncode
        except subprocess.TimeoutExpired:
            code = 124
    fields = {"agent_duration_s": time.monotonic() - t0}
    if as_json:
        stdout = raw_path.read_text(errors="replace")
        parsed = usage.parse(spec["harness"], stdout)
        text = stdout if parsed["text"] is None else parsed["text"]
        stderr = err_path.read_text(errors="replace")
        log_path.write_text(
            text + (f"\n--- stderr ---\n{stderr}" if stderr else ""))
        err_path.unlink()
        fields.update(usage.attempt_fields(parsed, spec["model"], prices))
    return code, fields


def render_prompt(attempt_id, branch, baseline_sha, task_hint):
    proposals = sorted((ROOT / "docs").glob("architecture-proposal*.md"))
    prop = "\n".join(f"- `{p.relative_to(ROOT)}` (architecture proposal)"
                     for p in proposals)
    baseline_file = LOOP_DIR / "profile-baseline.json"
    if baseline_file.exists():
        top = json.loads(baseline_file.read_text()).get("top", [])[:15]
        top_text = "\n".join(
            f"- {t['share_pct']:.2f}% of legacy executed instructions: "
            f"`{t['name']}` (calls={t['calls']:,}, "
            f"static weight={t['weight']})" for t in top)
    else:
        top_text = ("- (no profile baseline yet; run "
                    "tools/build-profile.sh + tools/profile.py run "
                    "--freeze-baseline)")
    hint = (f"The task for this iteration is: {task_hint}"
            if task_hint else
            "No task was assigned; choosing it is part of your job.")
    text = (LOOP_DIR / "prompt.md").read_text()
    return (text.replace("{attempt_id}", attempt_id)
                .replace("{branch}", branch)
                .replace("{baseline_sha}", baseline_sha[:12])
                .replace("{architecture_proposals}",
                         prop or "- (no architecture proposal yet)")
                .replace("{task_hint}", hint)
                .replace("{top_legacy_functions}", top_text))


def write_summary(attempt, task, eval_rows, outcome, progress=None):
    """attempt: the attempts row."""
    attempt_id = attempt["id"]
    seconds = attempt["agent_duration_s"]
    lines = [f"# Attempt {attempt_id}", "",
             f"- Branch: `{attempt['branch']}`",
             f"- Baseline: `{attempt['baseline_sha'][:12]}`",
             f"- Agent: {attempt['agent']} (exit {attempt['agent_exit']})",
             f"- Harness: {attempt['harness'] or '-'}; "
             f"provider: {attempt['provider'] or '-'}; "
             f"model: {attempt['model'] or '-'}; "
             f"effort: {attempt['effort'] or '-'}",
             "- Agent time: "
             + ("-" if seconds is None else f"{seconds:.0f}s"),
             f"- Tokens: {usage.describe_tokens(attempt)}",
             f"- Cost, {usage.COST_NOTE}: {usage.describe_cost(attempt)}",
             f"- Outcome: {outcome}",
             f"- Finished: {now()}", ""]
    if progress:
        measured = (f"{progress['measured_pct']}% legacy execution "
                    f"eliminated vs fixed baseline (ours share "
                    f"{progress.get('ours_share_pct')}%, perf ratio "
                    f"{progress.get('perf_ratio')})"
                    if progress["measured_pct"] is not None
                    else "legacy elimination: not instrumented yet")
        lines += [f"Progress (ours vs legacy C): {measured}; "
                  f"{progress['proxy_pct']}% static LOC proxy "
                  f"(ours {progress['ours_loc']} + shim "
                  f"{progress['shim_loc']} vs legacy "
                  f"{progress['legacy_loc']} LOC; QVM guest excluded). "
                  "See loop/README.md 'Progress metric'.", ""]
    if task:
        lines += [f"## Task: {task.get('title', '(untitled)')}", "",
                  f"Behavior: {task.get('behavior', '?')}", "",
                  task.get("rationale", ""), "",
                  "Oracle for paths the seeded demo does not exercise: "
                  + str(task.get("oracle") or "**none declared**"), ""]
        pred = task.get("predicted_progress_delta_pct")
        if pred is not None:
            actual = (progress or {}).get("measured_pct")
            lines += [f"Predicted progress delta: {pred}% legacy "
                      f"eliminated. Actual measured: "
                      f"{actual if actual is not None else 'not instrumented this run'}"
                      + (f" (error {actual - pred:+.3f} pts)"
                         if actual is not None else ""), ""]
    lines += ["## Evaluation (independent gate)", "",
              "| Step | Status | Exit | Seconds |", "|---|---|---|---|"]
    for r in eval_rows:
        lines.append(f"| {r['step']} | {r['status']} | {r['exit_code']} "
                     f"| {r['duration_s']:.1f} |" if r["duration_s"] is not None
                     else f"| {r['step']} | {r['status']} | | |")
    lines.append("")
    path = LOOP_DIR / "attempts" / f"{attempt_id}.md"
    # Git drops the directory on checkout when main has no summaries yet.
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("\n".join(lines))
    return path


def run_once(agent="dry-run", task_hint=None, cfg=None, push=None,
             model=None) -> dict:
    cfg = cfg or load_config()
    spec = resolve_agent(cfg, agent, model)
    agent = spec["name"]
    main = cfg["merge"]["main_branch"]
    if current_branch(ROOT) != main:
        raise SystemExit(f"loop must start on {main} "
                         f"(on {current_branch(ROOT)})")
    if is_dirty(ROOT):
        raise SystemExit("working tree dirty; loop refuses to start "
                         "(commit or stash first)")
    lock = LOOP_DIR / ".lock"
    if lock.exists():
        raise SystemExit(f"{lock} exists; another loop run in progress?")
    lock.write_text(str(os.getpid()))

    db = DB(LOOP_DIR / "loop.db")
    log_dir = LOOP_DIR / "logs"
    log_dir.mkdir(exist_ok=True)
    baseline_sha = head_sha(ROOT)
    slug = slugify(task_hint) if task_hint else f"{agent}-{uuid.uuid4().hex[:6]}"
    attempt_id = f"{date.today().isoformat()}-{slug}"
    if (db.attempt_detail(attempt_id) is not None
            or git(ROOT, "branch", "--list",
                   f"attempt/{attempt_id}").stdout.strip()):
        # Same task again today, e.g. with another model.
        attempt_id += f"-{agent}-{uuid.uuid4().hex[:6]}"
    branch = f"attempt/{attempt_id}"
    run_id = db.start_run(agent, baseline_sha)
    db.create_attempt(attempt_id, run_id, branch, baseline_sha, agent)
    db.update_attempt(attempt_id, **{k: spec[k] for k in (
        "harness", "provider", "model", "effort")})
    outcome = "aborted"
    try:
        # Main's build and the frozen reference, hashed before any agent
        # edits. The hashes stay in this process.
        pins = None
        if cfg["evaluation"].get("seeded_compare", True):
            pins = prepare(ROOT, baseline_sha, cfg)

        git(ROOT, "checkout", "-b", branch)
        db.transition(attempt_id, State.BRANCHED, branch)
        print(f"attempt {attempt_id} on {branch} (agent={agent}, "
              f"model={spec['model']}, effort={spec['effort']})")

        prompt = render_prompt(attempt_id, branch, baseline_sha, task_hint)
        prompt_file = log_dir / f"{attempt_id}-prompt.md"
        prompt_file.write_text(prompt)
        cmd = agent_command(spec, prompt, prompt_file)

        db.transition(attempt_id, State.AGENT_RUNNING,
                      "dry-run" if cmd is None else cmd[0])
        agent_exit = 0
        if cmd is None:
            print("  dry-run agent: no changes")
        else:
            agent_exit, fields = run_agent(
                spec, cmd, log_dir / f"{attempt_id}-agent.log",
                cfg["agent_timeout_s"], cfg.get("prices"))
            db.update_attempt(attempt_id, **fields)
            row = db.attempt_detail(attempt_id)["attempt"]
            print(f"  agent exit {agent_exit} "
                  f"({row['agent_duration_s']:.0f}s), "
                  f"{usage.describe_cost(row)}")
        db.update_attempt(attempt_id, agent_exit=agent_exit)
        db.transition(attempt_id,
                      State.AGENT_DONE if agent_exit == 0
                      else State.AGENT_FAILED, f"exit {agent_exit}")

        # Task the agent picked (uncommitted by contract).
        task = None
        task_file = LOOP_DIR / "attempts" / "task.json"
        if task_file.exists():
            try:
                task = json.loads(task_file.read_text())
                db.record_task(attempt_id, task.get("title"),
                               task.get("behavior"), task.get("rationale"),
                               task.get("predicted_progress_delta_pct"))
            except (ValueError, AttributeError):
                task = None
            task_file.unlink()
        if task is None and task_hint:
            task = {"title": task_hint, "behavior": None,
                    "rationale": "assigned by operator"}
            db.record_task(attempt_id, task_hint, None, task["rationale"])

        # Commit whatever exists, even on agent failure.
        db.transition(attempt_id, State.COMMITTING)
        if is_dirty(ROOT):
            git(ROOT, "add", "-A")
            git(ROOT, "commit", "-m",
                f"attempt {attempt_id}: agent work (exit {agent_exit})")
        substantive = substantive_files(ROOT, baseline_sha)
        db.update_attempt(attempt_id, substantive=1 if substantive else 0,
                          head_sha=head_sha(ROOT))

        # Independent gate.
        db.transition(attempt_id, State.EVALUATING)
        passed = evaluate(ROOT, db, attempt_id, baseline_sha, cfg, log_dir,
                          pins)
        progress = measure(ROOT)
        db.record_progress(attempt_id, progress)
        print(f"  progress: proxy {progress['proxy_pct']}% ours "
              f"(measured: {progress['measured_pct']})")
        detail = db.attempt_detail(attempt_id)

        if not passed:
            outcome = "eval_failed"
            db.transition(attempt_id, State.EVAL_FAILED)
            write_summary(detail["attempt"], task, detail["evaluations"],
                          outcome, progress)
            _commit_summary(attempt_id)
            db.transition(attempt_id, State.KEPT_BRANCH, outcome)
        elif not substantive:
            outcome = "noop"
            db.transition(attempt_id, State.EVAL_PASSED)
            write_summary(detail["attempt"], task, detail["evaluations"],
                          "noop (gate passed, no substantive change, "
                          "nothing to merge)", progress)
            _commit_summary(attempt_id)
            db.transition(attempt_id, State.NOOP, outcome)
        else:
            db.transition(attempt_id, State.EVAL_PASSED)
            write_summary(detail["attempt"], task, detail["evaluations"],
                          "merged", progress)
            _commit_summary(attempt_id)
            db.transition(attempt_id, State.MERGING)
            git(ROOT, "checkout", main)
            merge = git(ROOT, "merge", "--no-ff", branch, "-m",
                        f"Merge {branch}: "
                        f"{(task or {}).get('title', attempt_id)}",
                        check=False)
            if merge.returncode != 0:
                git(ROOT, "merge", "--abort", check=False)
                outcome = "merge_conflict"
                db.transition(attempt_id, State.KEPT_BRANCH, outcome)
            else:
                outcome = "merged"
                db.transition(attempt_id, State.MERGED)
                do_push = cfg["merge"]["push"] if push is None else push
                if do_push:
                    git(ROOT, "push", cfg["merge"]["remote"], main)
                    print(f"  merged to {main} and pushed")
                else:
                    print(f"  merged to {main} (push disabled)")
        write_chart(db.progress_rows(), LOOP_DIR / "progress.csv",
                    LOOP_DIR / "progress.svg")
        db.update_attempt(attempt_id, finished_at=now(),
                          head_sha=head_sha(ROOT))
        return {"attempt_id": attempt_id, "branch": branch,
                "outcome": outcome}
    finally:
        # Always return to a clean main.
        try:
            if current_branch(ROOT) != main:
                if is_dirty(ROOT):
                    git(ROOT, "add", "-A")
                    git(ROOT, "commit", "-m",
                        f"attempt {attempt_id}: leftover work", check=False)
                git(ROOT, "checkout", main, check=False)
        finally:
            db.finish_run(run_id, outcome)
            db.close()
            lock.unlink(missing_ok=True)
            print(f"attempt {attempt_id}: {outcome}; back on {main} "
                  f"({'clean' if not is_dirty(ROOT) else 'DIRTY'})")


def _commit_summary(attempt_id):
    git(ROOT, "add", f"loop/attempts/{attempt_id}.md")
    git(ROOT, "commit", "-m", f"attempt {attempt_id}: summary")
