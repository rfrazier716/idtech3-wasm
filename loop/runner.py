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
from .evaluate import (admission_rejected, evaluate, prepare, prepare_manual,
                       substantive_files)
from .gitutil import (branch_exists, commits_ahead, current_branch,
                      dirty_files, git, has_staged_changes, head_sha,
                      is_ancestor, is_dirty, merge_in_progress, rev_exists,
                      slugify)
from .progress import measure, write_chart
from .state import State, TERMINAL
from . import limits, usage

ROOT = Path(__file__).resolve().parent.parent
LOOP_DIR = ROOT / "loop"


def load_config() -> dict:
    return json.loads((LOOP_DIR / "config.json").read_text())


def agent_timeout(cfg: dict, spec: dict) -> int:
    """Seconds an agent may run: its own timeout_s (by model tier:
    haiku 20 min, sonnet 40, opus 60), else agent_timeout_s."""
    return int(spec.get("timeout_s") or cfg["agent_timeout_s"])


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


def run_agent(spec, cmd, log_path: Path, timeout, prices, cwd=None):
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
                cmd, cwd=cwd or ROOT, stdin=subprocess.DEVNULL, stdout=out,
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


def render_prompt(attempt_id, branch, baseline_sha, task_hint,
                  root=None, loop_dir=None, active_claims=None,
                  time_budget_s=None):
    root = root or ROOT
    loop_dir = loop_dir or LOOP_DIR
    proposals = sorted((root / "docs").glob("architecture-proposal*.md"))
    prop = "\n".join(f"- `{p.relative_to(root)}` (architecture proposal)"
                     for p in proposals)
    baseline_file = loop_dir / "profile-baseline.json"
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
    text = (loop_dir / "prompt.md").read_text()
    claims = "\n".join(
        f"- {c.get('title') or c['attempt_id']}: "
        f"{c.get('behavior') or ''} (paths: "
        f"{', '.join(c.get('paths') or []) or 'unknown yet'})"
        for c in (active_claims or []))
    return (text.replace("{active_claims}",
                         claims or "- (none; you are the only attempt "
                                   "in flight)")
                .replace("{attempt_id}", attempt_id)
                .replace("{branch}", branch)
                .replace("{baseline_sha}", baseline_sha[:12])
                .replace("{architecture_proposals}",
                         prop or "- (no architecture proposal yet)")
                .replace("{task_hint}", hint)
                .replace("{top_legacy_functions}", top_text)
                .replace("{time_budget}",
                         f"{time_budget_s // 60} minutes" if time_budget_s
                         else "the loop's agent timeout"))


# Questions every attempt answers, in "review" in task.json (fix-plan 3.5).
REVIEW = {
    "observable": "What can a player, guest, or peer observe?",
    "c_structures": "Which C structures were not carried over, and what "
                    "replaced them?",
    "quirks": "Which quirks were kept, and which test covers each?",
    "retired_c": "Which C files left the product build?",
}


def review_lines(task) -> list[str]:
    """A missing answer is shown, not hidden. It does not fail the gate:
    whether an answer is a real one is for the reviewer."""
    answers = (task or {}).get("review")
    if not isinstance(answers, dict):
        answers = {}
    lines = ["## Review questions", ""]
    for key, question in REVIEW.items():
        answer = str(answers.get(key) or "").strip()
        lines += [f"**{question}** {answer or 'NOT ANSWERED'}", ""]
    if not str(answers.get("c_structures") or "").strip():
        lines += ["A slice without a real answer to the second question "
                  "goes back.", ""]
    return lines


def write_summary(attempt, task, eval_rows, outcome, progress=None,
                  loop_dir=None):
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
             *([] if not attempt.get("session_id")
               else [f"- Session: `{attempt['session_id']}`"]),
             "- Agent time: "
             + ("-" if seconds is None else f"{seconds:.0f}s"),
             f"- Tokens: {usage.describe_tokens(attempt)}",
             f"- Cost, {usage.COST_NOTE}: {usage.describe_cost(attempt)}",
             *([] if attempt["breached_cap_usd"] is None
               else ["- LIMIT BREACH: " + limits.describe_breach(
                   attempt["cost_usd"], attempt["breached_cap_usd"])]),
             *([] if not attempt["limits_override"]
               else ["- Limits overridden by operator (--override-limits): "
                     + attempt["limits_override"]]),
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
                  task.get("rationale") or "", "",
                  "Check for paths the seeded demo does not exercise: "
                  + str(task.get("check") or task.get("oracle")
                      or "**none declared**"), ""]
        pred = task.get("predicted_progress_delta_pct")
        if pred is not None:
            actual = (progress or {}).get("measured_pct")
            lines += [f"Predicted progress delta: {pred}% legacy "
                      f"eliminated. Actual measured: "
                      f"{actual if actual is not None else 'not instrumented this run'}"
                      + (f" (error {actual - pred:+.3f} pts)"
                         if actual is not None else ""), ""]
    lines += review_lines(task)
    lines += ["## Evaluation (independent gate)", "",
              "| Step | Status | Exit | Seconds |", "|---|---|---|---|"]
    for r in eval_rows:
        lines.append(f"| {r['step']} | {r['status']} | {r['exit_code']} "
                     f"| {r['duration_s']:.1f} |" if r["duration_s"] is not None
                     else f"| {r['step']} | {r['status']} | | |")
    lines.append("")
    path = (loop_dir or LOOP_DIR) / "attempts" / f"{attempt_id}.md"
    # Git drops the directory on checkout when main has no summaries yet.
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("\n".join(lines))
    return path


# -- lock & process liveness ---------------------------------------------
def pid_alive(pid: int) -> bool:
    """Return True if a positive PID refers to a live (non-zombie) process."""
    if not isinstance(pid, int) or isinstance(pid, bool) or pid <= 0:
        return False
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    except (OverflowError, OSError):
        return False
    proc_stat = Path(f"/proc/{pid}/stat")
    if proc_stat.exists():
        try:
            stat = proc_stat.read_text()
            rparen = stat.rfind(")")
            if rparen != -1 and stat[rparen + 2:rparen + 3] == "Z":
                return False
        except OSError:
            pass
    return True


def inspect_lock(lock: Path) -> dict:
    """Inspect lock file without modifying it.

    Returns {exists, pid, alive, state, detail}, where state is one of:
    'none', 'live', 'stale', 'corrupt'.
    """
    if not lock.exists():
        return {"exists": False, "pid": None, "alive": False,
                "state": "none", "detail": "no lock file"}
    try:
        raw = lock.read_text(errors="replace").strip()
    except FileNotFoundError:
        return {"exists": False, "pid": None, "alive": False,
                "state": "none", "detail": "no lock file"}
    except OSError as e:
        return {"exists": True, "pid": None, "alive": False,
                "state": "corrupt", "detail": f"unreadable lock: {e}"}
    if not raw:
        return {"exists": True, "pid": None, "alive": False,
                "state": "corrupt", "detail": "empty lock file (missing PID)"}
    first = raw.splitlines()[0].strip()
    try:
        pid = int(first)
    except ValueError:
        return {"exists": True, "pid": None, "alive": False,
                "state": "corrupt", "detail": f"garbage PID in lock: {first!r}"}
    if pid <= 0:
        return {"exists": True, "pid": pid, "alive": False,
                "state": "corrupt", "detail": f"invalid PID in lock: {pid}"}
    if pid_alive(pid):
        return {"exists": True, "pid": pid, "alive": True,
                "state": "live", "detail": f"PID {pid} is alive"}
    return {"exists": True, "pid": pid, "alive": False,
            "state": "stale", "detail": f"PID {pid} is dead"}


def _write_lock_exclusive(lock: Path) -> None:
    lock.parent.mkdir(parents=True, exist_ok=True)
    fd = os.open(str(lock), os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o644)
    try:
        os.write(fd, f"{os.getpid()}\n".encode())
    finally:
        os.close(fd)


def acquire_lock(lock: Path, *, allow_clear_stale: bool = False) -> dict:
    """Acquire loop/.lock atomically. Never clears a live lock."""
    info = inspect_lock(lock)
    cleared = False
    reason = None
    if info["exists"]:
        if info["alive"]:
            raise SystemExit(
                f"{lock} exists (held by live PID {info['pid']}); "
                "another loop run is in progress")
        if not allow_clear_stale:
            raise SystemExit(
                f"{lock} exists ({info['detail']}); "
                "run 'python3 -m loop resume' to recover")
        print(f"clearing stale lock {lock} ({info['detail']})")
        lock.unlink(missing_ok=True)
        cleared = True
        reason = info["detail"]
    try:
        _write_lock_exclusive(lock)
    except FileExistsError:
        other = inspect_lock(lock)
        raise SystemExit(
            f"{lock} was created concurrently ({other['detail']}); "
            "refusing to proceed")
    return {"cleared": cleared, "reason": reason}


def status_hints(db: DB) -> list[str]:
    """Status lines surfacing active or interrupted non-terminal attempts."""
    lock = LOOP_DIR / ".lock"
    lock_info = inspect_lock(lock)
    non_term = db.non_terminal_attempts()
    lines = []
    if non_term:
        if lock_info["alive"]:
            lines.append(
                f"active run in progress (PID {lock_info['pid']}):")
            for row in non_term:
                lines.append(
                    f"  {row['id']} [{row['state']}] branch={row['branch']}")
        else:
            lines.append(
                f"interrupted attempt(s) found ({lock_info['detail']}):")
            for row in non_term:
                b_note = ("branch present"
                          if branch_exists(ROOT, row["branch"])
                          else "branch missing")
                s_note = (f", session={row['session_id']}"
                          if row.get("session_id") else "")
                lines.append(
                    f"  {row['id']} [{row['state']}] branch={row['branch']} "
                    f"({b_note}{s_note})")
            latest = non_term[0]["id"]
            lines.append(
                "hint: run 'python3 -m loop resume' "
                f"(or 'python3 -m loop resume --attempt {latest}')")
    elif lock_info["exists"]:
        if lock_info["alive"]:
            lines.append(
                f"note: lock held by live PID {lock_info['pid']}")
        else:
            lines.append(
                f"hint: stale lock file {lock} ({lock_info['detail']}); "
                "run 'python3 -m loop resume' to clean up")
    return lines


# -- shared attempt pipeline ---------------------------------------------
def _infer_harness(attempt: dict, cfg: dict) -> str | None:
    if attempt.get("harness"):
        return attempt["harness"]
    try:
        return resolve_agent(cfg, attempt["agent"],
                             attempt.get("model")).get("harness")
    except SystemExit:
        return None


def _harvest_agent_output(db: DB, attempt: dict, log_dir: Path,
                          cfg: dict) -> dict:
    """Recover session_id (and missing usage) from usage_json or stdout.json."""
    attempt_id = attempt["id"]
    harness = _infer_harness(attempt, cfg)
    updates = {}
    if not attempt.get("session_id") and attempt.get("usage_json"):
        try:
            doc = json.loads(attempt["usage_json"])
        except (ValueError, TypeError):
            doc = None
        sid = usage.extract_session_id(harness, doc)
        if sid:
            updates["session_id"] = sid
    raw_path = log_dir / f"{attempt_id}-agent.stdout.json"
    if (not attempt.get("session_id") and "session_id" not in updates
            and raw_path.exists()):
        stdout = raw_path.read_text(errors="replace")
        if stdout.strip():
            parsed = usage.parse(harness or "", stdout)
            fields = usage.attempt_fields(parsed, attempt.get("model"),
                                          cfg.get("prices"))
            if fields.get("session_id"):
                updates["session_id"] = fields["session_id"]
            if not attempt.get("usage_json") and fields.get("usage_json"):
                for k, v in fields.items():
                    if attempt.get(k) is None and v is not None:
                        updates[k] = v
    if updates:
        db.update_attempt(attempt_id, **updates)
        limits.record_breach(db, attempt_id, cfg)
        attempt = db.attempt_detail(attempt_id)["attempt"]
    return attempt


def _collect_task(db: DB, attempt_id: str, task_hint: str | None = None,
                  loop_dir=None):
    """Read uncommitted task.json once (idempotent), else load from DB."""
    task = None
    task_file = (loop_dir or LOOP_DIR) / "attempts" / "task.json"
    if task_file.exists():
        try:
            parsed = json.loads(task_file.read_text())
            if isinstance(parsed, dict):
                task = parsed
                if db.get_task(attempt_id) is None:
                    db.record_task(attempt_id, task.get("title"),
                                   task.get("behavior"), task.get("rationale"),
                                   task.get("predicted_progress_delta_pct"),
                                   task.get("review"))
        except (ValueError, AttributeError, TypeError):
            task = None
        task_file.unlink(missing_ok=True)
    if task is None:
        task = db.get_task(attempt_id)
    if task is None and task_hint:
        task = {"title": task_hint, "behavior": None,
                "rationale": "assigned by operator"}
        db.record_task(attempt_id, task_hint, None, task["rationale"])
    return task


def _commit_if_dirty(message: str, root=None) -> bool:
    root = root or ROOT
    if not is_dirty(root):
        return False
    git(root, "add", "-A")
    if has_staged_changes(root):
        git(root, "commit", "-m", message)
        return True
    return False


def _commit_summary(attempt_id: str, root=None) -> bool:
    root = root or ROOT
    git(root, "add", f"loop/attempts/{attempt_id}.md")
    if has_staged_changes(root):
        git(root, "commit", "-m", f"attempt {attempt_id}: summary")
        return True
    return False


def _ensure_summary_committed(attempt, task, eval_rows, outcome_text: str,
                              progress, root=None) -> bool:
    root = root or ROOT
    attempt_id = attempt["id"]
    rel = f"loop/attempts/{attempt_id}.md"
    committed = git(root, "show", f"HEAD:{rel}", check=False)
    if (committed.returncode == 0
            and f"- Outcome: {outcome_text}\n" in committed.stdout
            and rel not in dirty_files(root)):
        return False
    write_summary(attempt, task, eval_rows, outcome_text, progress,
                  loop_dir=root / "loop")
    return _commit_summary(attempt_id, root=root)


def _checkout_branch_safe(branch: str, main: str,
                          allow_summary_dirty: str | None = None) -> None:
    if merge_in_progress(ROOT):
        raise SystemExit(
            f"git merge is in progress; resolve before resuming {branch}")
    if not branch_exists(ROOT, branch):
        raise SystemExit(f"attempt branch {branch} does not exist in git")
    cur = current_branch(ROOT)
    if cur == branch:
        if allow_summary_dirty is not None and is_dirty(ROOT):
            rel = f"loop/attempts/{allow_summary_dirty}.md"
            extra = [f for f in dirty_files(ROOT) if f != rel]
            if extra:
                raise SystemExit(
                    f"working tree dirty on {branch} ({', '.join(extra[:3])});"
                    " clean before resuming")
        return
    if is_dirty(ROOT):
        raise SystemExit(
            f"working tree dirty on {cur}; commit or stash before resuming "
            f"{branch}")
    git(ROOT, "checkout", branch)


def _execute_agent(db: DB, attempt_id: str, branch: str, baseline_sha: str,
                   spec: dict, task_hint: str | None, cfg: dict,
                   log_dir: Path, root=None, active_claims=None) -> int:
    root = root or ROOT
    prompt_file = log_dir / f"{attempt_id}-prompt.md"
    if prompt_file.exists():
        prompt = prompt_file.read_text()
    else:
        prompt = render_prompt(attempt_id, branch, baseline_sha, task_hint,
                               root=root, loop_dir=root / "loop",
                               active_claims=active_claims,
                               time_budget_s=agent_timeout(cfg, spec))
        prompt_file.write_text(prompt)
    cmd = agent_command(spec, prompt, prompt_file)

    cur_state = State(db.attempt_detail(attempt_id)["attempt"]["state"])
    if cur_state == State.BRANCHED:
        db.transition(attempt_id, State.AGENT_RUNNING,
                      "dry-run" if cmd is None else cmd[0])
    agent_exit = 0
    if cmd is None:
        print("  dry-run agent: no changes")
    else:
        agent_exit, fields = run_agent(
            spec, cmd, log_dir / f"{attempt_id}-agent.log",
            agent_timeout(cfg, spec), cfg.get("prices"), cwd=root)
        # resume --rerun-agent: the first run's usage still counts.
        before = db.attempt_detail(attempt_id)["attempt"]
        for k in (*usage.TOKEN_FIELDS, "cost_usd", "agent_duration_s"):
            if before[k] is not None:
                fields[k] = before[k] + (fields.get(k) or 0)
        if fields.get("cost_source") is None and before["cost_source"]:
            fields["cost_source"] = before["cost_source"]
        db.update_attempt(attempt_id, **fields)
        limits.record_breach(db, attempt_id, cfg)
        row = db.attempt_detail(attempt_id)["attempt"]
        print(f"  agent exit {agent_exit} "
              f"({row['agent_duration_s']:.0f}s), "
              f"{usage.describe_cost(row)}")
    db.update_attempt(attempt_id, agent_exit=agent_exit)
    db.transition(attempt_id,
                  State.AGENT_DONE if agent_exit == 0
                  else State.AGENT_FAILED, f"exit {agent_exit}")
    return agent_exit


def _complete_merge(db: DB, attempt_id: str, branch: str, baseline_sha: str,
                    main: str, cfg: dict, task=None, push=None,
                    root=None) -> str:
    # root: tree that owns `main` (pipeline merge lane). Local alias
    # shadows the module global for the body below.
    ROOT = root or globals()["ROOT"]
    if merge_in_progress(ROOT):
        print("  found git merge in progress; aborting partial merge")
        git(ROOT, "merge", "--abort")
    cur = current_branch(ROOT)
    if cur != main:
        if is_dirty(ROOT):
            raise SystemExit(
                f"working tree dirty on {cur}; cannot verify/complete merge")
        git(ROOT, "checkout", main)
    elif is_dirty(ROOT):
        raise SystemExit(
            f"working tree dirty on {main}; cannot verify/complete merge")

    attempt = db.attempt_detail(attempt_id)["attempt"]
    has_branch = branch_exists(ROOT, branch)
    ref = (branch if has_branch
           else attempt["head_sha"]
           if (attempt["head_sha"] and rev_exists(ROOT, attempt["head_sha"]))
           else None)

    do_push = cfg["merge"]["push"] if push is None else push
    if ref is None:
        outcome = "branch_missing"
        db.transition(attempt_id, State.KEPT_BRANCH, outcome)
        return outcome

    if (commits_ahead(ROOT, baseline_sha, ref) > 0
            and is_ancestor(ROOT, ref, main)):
        outcome = "merged"
        db.transition(attempt_id, State.MERGED, "already merged in git")
        if do_push:
            git(ROOT, "push", cfg["merge"]["remote"], main)
            print(f"  already merged to {main}; pushed")
        else:
            print(f"  already merged to {main} (push disabled)")
        return outcome

    if not has_branch:
        outcome = "branch_missing"
        db.transition(attempt_id, State.KEPT_BRANCH, outcome)
        return outcome

    if commits_ahead(ROOT, baseline_sha, branch) == 0:
        outcome = "nothing_to_merge"
        db.transition(attempt_id, State.KEPT_BRANCH, outcome)
        return outcome

    if task is None:
        task = db.get_task(attempt_id)
    title = (task or {}).get("title") or attempt_id
    merge = git(ROOT, "merge", "--no-ff", branch, "-m",
                f"Merge {branch}: {title}", check=False)
    if merge.returncode != 0:
        git(ROOT, "merge", "--abort", check=False)
        outcome = "merge_conflict"
        db.transition(attempt_id, State.KEPT_BRANCH, outcome)
        return outcome

    outcome = "merged"
    db.transition(attempt_id, State.MERGED)
    if do_push:
        git(ROOT, "push", cfg["merge"]["remote"], main)
        print(f"  merged to {main} and pushed")
    else:
        print(f"  merged to {main} (push disabled)")
    return outcome


def _finalize_attempt(db: DB, attempt_id: str, branch: str,
                      outcome: str, root=None, loop_dir=None) -> dict:
    loop_dir = loop_dir or LOOP_DIR
    write_chart(db.progress_rows(), loop_dir / "progress.csv",
                loop_dir / "progress.svg")
    db.update_attempt(attempt_id, finished_at=now(),
                      head_sha=head_sha(root or ROOT))
    return {"attempt_id": attempt_id, "branch": branch, "outcome": outcome}


def admission_class(attempt: dict) -> str:
    """Why an attempt with an empty diff has none: 'infra-auth' when the
    agent produced nothing at all (auth or quota failure, zero output
    tokens), else 'noop'."""
    usage = attempt.get("usage_json") or ""
    dead = attempt.get("output_tokens") == 0 or any(
        k in usage.lower() for k in ("authentication", "unauthorized",
                                     "invalid api key", "quota exceeded",
                                     "resource_exhausted", "rate limit"))
    return "infra-auth" if dead else "noop"


def _admission_noop(db: DB, attempt_id: str, branch: str, task,
                    root=None) -> dict:
    """COMMITTING -> NOOP without a gate run, summary on the branch."""
    attempt = db.attempt_detail(attempt_id)["attempt"]
    cls = admission_class(attempt)
    db.update_attempt(attempt_id, failure_class=cls)
    _ensure_summary_committed(
        attempt, task, [], f"noop (admission: no substantive change, "
        f"no gate run; class {cls})", measure(root or ROOT), root=root)
    db.transition(attempt_id, State.NOOP, f"admission: {cls}")
    if root is not None:
        return {"outcome": "noop", "failure_class": cls}
    return _finalize_attempt(db, attempt_id, branch, "noop")


def _drive_from_state(db: DB, attempt_id: str, cfg: dict, log_dir: Path, *,
                      push=None, pins=None, task=None, task_hint=None,
                      is_resume: bool = False) -> dict:
    """Advance an attempt from AGENT_DONE..MERGING to a terminal state."""
    main = cfg["merge"]["main_branch"]
    attempt = db.attempt_detail(attempt_id)["attempt"]
    branch = attempt["branch"]
    baseline_sha = attempt["baseline_sha"]
    state = State(attempt["state"])

    if state in (State.AGENT_DONE, State.AGENT_FAILED):
        _checkout_branch_safe(branch, main)
        if task is None:
            task = _collect_task(db, attempt_id, task_hint)
        db.transition(attempt_id, State.COMMITTING)
        state = State.COMMITTING

    if state == State.COMMITTING:
        _checkout_branch_safe(branch, main)
        if task is None:
            task = _collect_task(db, attempt_id, task_hint)
        attempt = db.attempt_detail(attempt_id)["attempt"]
        _commit_if_dirty(
            f"attempt {attempt_id}: agent work (exit {attempt['agent_exit']})")
        substantive = substantive_files(ROOT, baseline_sha)
        db.update_attempt(attempt_id, substantive=1 if substantive else 0,
                          head_sha=head_sha(ROOT))
        if not substantive:
            # Admission: an empty diff never costs a gate run.
            return _admission_noop(db, attempt_id, branch, task)
        db.transition(attempt_id, State.EVALUATING)
        state = State.EVALUATING

    if state == State.EVALUATING:
        _checkout_branch_safe(branch, main)
        if task is None:
            task = _collect_task(db, attempt_id, task_hint)
        if is_dirty(ROOT):
            raise SystemExit(
                f"working tree dirty on {branch} during evaluating; "
                "commit or clean before resuming")
        substantive = substantive_files(ROOT, baseline_sha)
        db.update_attempt(attempt_id, substantive=1 if substantive else 0,
                          head_sha=head_sha(ROOT))
        if is_resume:
            db.clear_evaluations(attempt_id)
        if pins is None and cfg["evaluation"].get("seeded_compare", True):
            pins = prepare_manual(ROOT, baseline_sha, cfg,
                                  force_rebuild=is_resume)
        passed = evaluate(ROOT, db, attempt_id, baseline_sha, cfg, log_dir,
                          pins)
        progress = measure(ROOT)
        db.record_progress(attempt_id, progress)
        print(f"  progress: proxy {progress['proxy_pct']}% ours "
              f"(measured: {progress['measured_pct']})")
        if not passed:
            db.transition(attempt_id, State.EVAL_FAILED)
            state = State.EVAL_FAILED
        else:
            db.transition(attempt_id, State.EVAL_PASSED)
            state = State.EVAL_PASSED

    if state == State.EVAL_FAILED:
        _checkout_branch_safe(branch, main, allow_summary_dirty=attempt_id)
        detail = db.attempt_detail(attempt_id)
        if task is None:
            task = db.get_task(attempt_id)
        progress = db.get_progress(attempt_id) or measure(ROOT)
        outcome = "admission_rejected" if admission_rejected(
            detail["evaluations"]) else "eval_failed"
        _ensure_summary_committed(detail["attempt"], task,
                                  detail["evaluations"], outcome, progress)
        db.transition(attempt_id, State.KEPT_BRANCH, outcome)
        return _finalize_attempt(db, attempt_id, branch, outcome)

    if state == State.EVAL_PASSED:
        _checkout_branch_safe(branch, main, allow_summary_dirty=attempt_id)
        detail = db.attempt_detail(attempt_id)
        if task is None:
            task = db.get_task(attempt_id)
        progress = db.get_progress(attempt_id) or measure(ROOT)
        # Re-derive merge decision from git diff vs baseline.
        substantive = substantive_files(ROOT, baseline_sha)
        db.update_attempt(attempt_id, substantive=1 if substantive else 0)
        if not substantive:
            outcome = "noop"
            _ensure_summary_committed(
                detail["attempt"], task, detail["evaluations"],
                "noop (gate passed, no substantive change, nothing to merge)",
                progress)
            db.transition(attempt_id, State.NOOP, outcome)
            return _finalize_attempt(db, attempt_id, branch, outcome)
        _ensure_summary_committed(detail["attempt"], task,
                                  detail["evaluations"], "merged", progress)
        db.transition(attempt_id, State.MERGING)
        state = State.MERGING

    if state == State.MERGING:
        outcome = _complete_merge(db, attempt_id, branch, baseline_sha,
                                  main, cfg, task=task, push=push)
        return _finalize_attempt(db, attempt_id, branch, outcome)

    raise RuntimeError(f"unexpected state in _drive_from_state: {state.value}")


def _check_limits(db: DB, cfg: dict, spec: dict, task_hint: str | None,
                  override: bool) -> str | None:
    """Refuse to launch if a limit blocks it.

    Returns what the operator's override bypassed, None without one."""
    if spec["command"] is None:  # dry-run costs nothing
        return None
    blocks = limits.active_blocks(db, cfg, task_hint)
    if override:
        for b in blocks:
            print(f"  --override-limits: ignoring {b}")
        return "; ".join(blocks) or "nothing was blocking"
    if blocks:
        raise SystemExit(
            "loop limits: not launching an agent (no attempt created)\n"
            + "\n".join(f"  {b}" for b in blocks)
            + "\n  --override-limits bypasses this for one run")
    if warning := limits.headroom_warning(db, cfg):
        print(f"  {warning}")
    return None


def run_once(agent="dry-run", task_hint=None, cfg=None, push=None,
             model=None, override_limits=False) -> dict:
    cfg = cfg or load_config()
    limits.resolve(cfg)  # reject a bad config before anything starts
    spec = resolve_agent(cfg, agent, model)
    agent = spec["name"]
    main = cfg["merge"]["main_branch"]
    if current_branch(ROOT) != main:
        raise SystemExit(f"loop must start on {main} "
                         f"(on {current_branch(ROOT)})")
    if is_dirty(ROOT):
        raise SystemExit("working tree dirty; loop refuses to start "
                         "(commit or stash first)")
    pipe_lock = inspect_lock(LOOP_DIR / ".pipeline.lock")
    if pipe_lock["alive"]:
        raise SystemExit("pipeline is running; serial run-once refused")
    lock = LOOP_DIR / ".lock"
    acquire_lock(lock, allow_clear_stale=False)

    db = DB(LOOP_DIR / "loop.db")
    try:
        override = _check_limits(db, cfg, spec, task_hint, override_limits)
    except BaseException:
        db.close()
        lock.unlink(missing_ok=True)
        raise
    log_dir = LOOP_DIR / "logs"
    log_dir.mkdir(exist_ok=True)
    baseline_sha = head_sha(ROOT)
    slug = slugify(task_hint) if task_hint else f"{agent}-{uuid.uuid4().hex[:6]}"
    attempt_id = f"{date.today().isoformat()}-{slug}"
    if (db.attempt_detail(attempt_id) is not None
            or branch_exists(ROOT, f"attempt/{attempt_id}")):
        # Same task again today, e.g. with another model.
        attempt_id += f"-{agent}-{uuid.uuid4().hex[:6]}"
    branch = f"attempt/{attempt_id}"
    run_id = db.start_run(agent, baseline_sha)
    db.create_attempt(attempt_id, run_id, branch, baseline_sha, agent)
    db.update_attempt(attempt_id, **{k: spec[k] for k in (
        "harness", "provider", "model", "effort")},
        task_key=limits.task_key(task_hint), limits_override=override)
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

        if override:
            db.clear_breaches(attempt_id)
        _execute_agent(db, attempt_id, branch, baseline_sha, spec,
                       task_hint, cfg, log_dir)
        result = _drive_from_state(db, attempt_id, cfg, log_dir, push=push,
                                   pins=pins, task_hint=task_hint,
                                   is_resume=False)
        outcome = result["outcome"]
        return result
    finally:
        # Always return to a clean main.
        try:
            if current_branch(ROOT) != main:
                if is_dirty(ROOT):
                    git(ROOT, "add", "-A")
                    if has_staged_changes(ROOT):
                        git(ROOT, "commit", "-m",
                            f"attempt {attempt_id}: leftover work",
                            check=False)
                git(ROOT, "checkout", main, check=False)
        finally:
            db.finish_run(run_id, outcome)
            db.close()
            lock.unlink(missing_ok=True)
            print(f"attempt {attempt_id}: {outcome}; back on {main} "
                  f"({'clean' if not is_dirty(ROOT) else 'DIRTY'})")


def resume(attempt_id: str | None = None, cfg=None, push=None,
           rerun_agent: bool = False, abort: bool = False) -> dict:
    """Resume an interrupted attempt from its last completed state."""
    if rerun_agent and abort:
        raise SystemExit("cannot combine --rerun-agent and --abort")
    # Limits never block a resume; they only gate new launches in run_once.
    cfg = cfg or load_config()
    limits.resolve(cfg)
    main = cfg["merge"]["main_branch"]
    lock = LOOP_DIR / ".lock"
    log_dir = LOOP_DIR / "logs"
    log_dir.mkdir(parents=True, exist_ok=True)

    lock_result = acquire_lock(lock, allow_clear_stale=True)
    db = DB(LOOP_DIR / "loop.db")
    return_to_main = False
    agent_was_run = False
    target_branch = None
    finish_run_id = None
    finish_outcome = None
    resumed_id = None
    try:
        if attempt_id is not None:
            detail = db.attempt_detail(attempt_id)
            if detail is None:
                raise SystemExit(f"no attempt {attempt_id!r} in DB")
            attempt = detail["attempt"]
        else:
            non_term = db.non_terminal_attempts()
            if not non_term:
                msg = ("no interrupted (non-terminal) attempt to resume; "
                       "nothing to do")
                if lock_result["cleared"]:
                    msg += f" (cleared stale lock: {lock_result['reason']})"
                print(msg)
                return {"attempt_id": None, "branch": None,
                        "outcome": "nothing_to_do",
                        "stale_lock_cleared": lock_result["cleared"]}
            cur = current_branch(ROOT)
            attempt = next((a for a in non_term if a["branch"] == cur),
                           non_term[0])
            if len(non_term) > 1:
                others = [a["id"] for a in non_term
                          if a["id"] != attempt["id"]]
                print("note: other non-terminal attempts exist: "
                      + ", ".join(others))
            attempt_id = attempt["id"]

        resumed_id = attempt_id
        branch = attempt["branch"]
        target_branch = branch
        baseline_sha = attempt["baseline_sha"]
        run_id = attempt["run_id"]
        state = State(attempt["state"])

        if state in TERMINAL:
            print(f"attempt {attempt_id} is already terminal "
                  f"({state.value}); nothing to do")
            return {"attempt_id": attempt_id, "branch": branch,
                    "outcome": "already_terminal", "state": state.value,
                    "stale_lock_cleared": lock_result["cleared"]}

        print(f"resuming attempt {attempt_id} from state {state.value} "
              f"(branch={branch})")
        pins = None

        if state in (State.CREATED, State.BRANCHED):
            has_branch = branch_exists(ROOT, branch)
            has_commits = (has_branch
                           and commits_ahead(ROOT, baseline_sha, branch) > 0)
            on_branch = current_branch(ROOT) == branch
            work_dirty = ([f for f in dirty_files(ROOT)
                           if f != "loop/attempts/task.json"]
                          if on_branch else [])
            if has_commits or work_dirty:
                if rerun_agent:
                    print("  existing work/commits found on branch; "
                          "refusing to re-run agent, proceeding to "
                          "commit/evaluate")
                return_to_main = True
                _checkout_branch_safe(branch, main)
                if state == State.CREATED:
                    db.transition(attempt_id, State.BRANCHED, branch)
                db.transition(attempt_id, State.AGENT_RUNNING,
                              "resumed with existing work")
                db.transition(attempt_id, State.AGENT_FAILED,
                              "resumed after crash; existing work found")
                result = _drive_from_state(
                    db, attempt_id, cfg, log_dir, push=push, pins=pins,
                    is_resume=True)
                finish_run_id, finish_outcome = run_id, result["outcome"]
                result["stale_lock_cleared"] = lock_result["cleared"]
                return result

            if not rerun_agent:
                return_to_main = True
                db.transition(attempt_id, State.ABORTED,
                              f"aborted on resume from {state.value}")
                db.update_attempt(attempt_id, finished_at=now())
                finish_run_id, finish_outcome = run_id, "aborted"
                print(f"attempt {attempt_id}: aborted cleanly from "
                      f"{state.value}")
                return {"attempt_id": attempt_id, "branch": branch,
                        "outcome": "aborted",
                        "stale_lock_cleared": lock_result["cleared"]}

            if merge_in_progress(ROOT):
                raise SystemExit(
                    "git merge is in progress; resolve before resuming")
            if current_branch(ROOT) != branch and is_dirty(ROOT):
                raise SystemExit(
                    f"working tree dirty on {current_branch(ROOT)}; "
                    "commit or stash first")
            return_to_main = True
            if cfg["evaluation"].get("seeded_compare", True):
                pins = prepare_manual(ROOT, baseline_sha, cfg,
                                      force_rebuild=True)
            if has_branch:
                if current_branch(ROOT) != branch:
                    git(ROOT, "checkout", branch)
            else:
                git(ROOT, "checkout", "-b", branch, baseline_sha)
            if state == State.CREATED:
                db.transition(attempt_id, State.BRANCHED, branch)
            spec = resolve_agent(cfg, attempt["agent"], attempt.get("model"))
            agent_was_run = True
            _execute_agent(db, attempt_id, branch, baseline_sha, spec,
                           attempt.get("task_title"), cfg, log_dir)
            result = _drive_from_state(
                db, attempt_id, cfg, log_dir, push=push, pins=pins,
                is_resume=True)
            finish_run_id, finish_outcome = run_id, result["outcome"]
            result["stale_lock_cleared"] = lock_result["cleared"]
            return result

        if state == State.AGENT_RUNNING:
            attempt = _harvest_agent_output(db, attempt, log_dir, cfg)
            has_branch = branch_exists(ROOT, branch)
            has_commits = (has_branch
                           and commits_ahead(ROOT, baseline_sha, branch) > 0)
            on_branch = current_branch(ROOT) == branch
            work_dirty = ([f for f in dirty_files(ROOT)
                           if f != "loop/attempts/task.json"]
                          if on_branch else [])

            if has_commits or work_dirty:
                if rerun_agent:
                    print("  existing agent commit/work found on branch; "
                          "refusing to re-run agent, proceeding to "
                          "commit/evaluate")
                return_to_main = True
                _checkout_branch_safe(branch, main)
                db.transition(attempt_id, State.AGENT_FAILED,
                              "resumed after crash; existing agent work found")
                result = _drive_from_state(
                    db, attempt_id, cfg, log_dir, push=push, pins=pins,
                    is_resume=True)
                finish_run_id, finish_outcome = run_id, result["outcome"]
                result["stale_lock_cleared"] = lock_result["cleared"]
                return result

            harness = _infer_harness(attempt, cfg)
            session_id = attempt.get("session_id")
            resume_cmd = usage.resume_command(harness, session_id)

            if abort:
                return_to_main = True
                if on_branch:
                    (LOOP_DIR / "attempts" / "task.json").unlink(
                        missing_ok=True)
                db.transition(attempt_id, State.ABORTED,
                              "aborted on resume (agent died with no work)")
                db.update_attempt(attempt_id, finished_at=now())
                finish_run_id, finish_outcome = run_id, "aborted"
                print(f"attempt {attempt_id}: aborted from agent_running")
                return {"attempt_id": attempt_id, "branch": branch,
                        "outcome": "aborted",
                        "session_id": session_id,
                        "resume_command": resume_cmd,
                        "stale_lock_cleared": lock_result["cleared"]}

            if rerun_agent:
                if merge_in_progress(ROOT):
                    raise SystemExit(
                        "git merge is in progress; resolve before resuming")
                if current_branch(ROOT) != branch and is_dirty(ROOT):
                    raise SystemExit(
                        f"working tree dirty on {current_branch(ROOT)}; "
                        "commit or stash first")
                return_to_main = True
                if cfg["evaluation"].get("seeded_compare", True):
                    pins = prepare_manual(ROOT, baseline_sha, cfg,
                                          force_rebuild=True)
                if has_branch:
                    if current_branch(ROOT) != branch:
                        git(ROOT, "checkout", branch)
                else:
                    git(ROOT, "checkout", "-b", branch, baseline_sha)
                spec = resolve_agent(cfg, attempt["agent"],
                                     attempt.get("model"))
                agent_was_run = True
                _execute_agent(db, attempt_id, branch, baseline_sha, spec,
                               attempt.get("task_title"), cfg, log_dir)
                result = _drive_from_state(
                    db, attempt_id, cfg, log_dir, push=push, pins=pins,
                    is_resume=True)
                finish_run_id, finish_outcome = run_id, result["outcome"]
                result["stale_lock_cleared"] = lock_result["cleared"]
                return result

            print(f"attempt {attempt_id} interrupted during agent_running "
                  f"with no commits or file changes on {branch}.")
            if session_id:
                print(f"  session_id: {session_id}")
                if resume_cmd:
                    print(f"  resume command: {resume_cmd}")
                    print(f"  to continue manually: git checkout {branch} && "
                          f"{resume_cmd}")
                    print(f"  then run: python3 -m loop resume "
                          f"--attempt {attempt_id}")
                else:
                    print(f"  (no resume command template for harness "
                          f"{harness!r})")
            else:
                print("  no session/conversation ID captured "
                      "(CLI may have exited before emitting JSON)")
            print(f"  to re-run agent from scratch: python3 -m loop resume "
                  f"--attempt {attempt_id} --rerun-agent")
            print(f"  to abort: python3 -m loop resume "
                  f"--attempt {attempt_id} --abort")
            return {"attempt_id": attempt_id, "branch": branch,
                    "outcome": "needs_agent_resume",
                    "session_id": session_id,
                    "resume_command": resume_cmd,
                    "stale_lock_cleared": lock_result["cleared"]}

        if state in (State.AGENT_DONE, State.AGENT_FAILED):
            _harvest_agent_output(db, attempt, log_dir, cfg)
        return_to_main = True
        result = _drive_from_state(
            db, attempt_id, cfg, log_dir, push=push, pins=pins,
            is_resume=True)
        finish_run_id, finish_outcome = run_id, result["outcome"]
        result["stale_lock_cleared"] = lock_result["cleared"]
        return result
    finally:
        try:
            if return_to_main and current_branch(ROOT) != main:
                if not merge_in_progress(ROOT):
                    if (agent_was_run and current_branch(ROOT) == target_branch
                            and is_dirty(ROOT)):
                        git(ROOT, "add", "-A")
                        if has_staged_changes(ROOT):
                            git(ROOT, "commit", "-m",
                                f"attempt {resumed_id}: leftover work",
                                check=False)
                    if not is_dirty(ROOT):
                        git(ROOT, "checkout", main, check=False)
        finally:
            if finish_run_id is not None:
                db.finish_run(finish_run_id, finish_outcome)
            db.close()
            lock.unlink(missing_ok=True)
            if finish_run_id is not None:
                print(f"attempt {resumed_id}: {finish_outcome}; back on {main} "
                      f"({'clean' if not is_dirty(ROOT) else 'DIRTY'})")
