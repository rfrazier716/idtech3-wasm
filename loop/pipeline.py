"""Pipelined loop: agent lane overlaps the gate. Design and merge
semantics: loop/pipeline-design.md. Gate itself is unchanged
(loop/evaluate.py, judged from the baseline commit).

One orchestrator, three lanes (threads; agent and gate are
subprocesses, so the GIL is not the bottleneck on 1.5 cores):
agent -> eval FIFO -> merge/finalize serialized in creation order.

Single-lane (pipeline.depth 1): the agent reuses one golden
worktree, strictly reset to the attempt branch and verified clean
before spawn, so build/dist/target caches (all gitignored) carry
over between attempts instead of a fresh worktree per attempt.
Eval, main-lane and sweep keep their persistent worktrees (they
overlap the agent); merge keeps a per-merge worktree. Depth > 1
keeps per-attempt agent worktrees. CARGO_TARGET_DIR is shared
across attempts/lanes for cache reuse. The gate's trusted
checkout stays: reset+verify proves the tree was clean at spawn,
not that the candidate did not edit gate code in its diff; gate
code and tolerances still come from the baseline commit's git
objects, and protected-paths still rejects gate edits.
"""
import json
import os
import queue
import shutil
import threading
import time
import uuid
from datetime import date
from pathlib import Path

from . import limits, runner
from .db import DB, now
from .evaluate import (admission_rejected, evaluate, prepare_manual,
                       sanity_failures, substantive_files)
from .gitutil import (branch_exists, changed_files, commits_ahead,
                      current_branch, git, head_sha, is_ancestor,
                      is_dirty, slugify)
from .progress import measure
from .state import State, TERMINAL

# Files whose concurrent edit is a semantic conflict even when the
# other side's paths are disjoint (registries both slices append to).
SHARED_REGISTRIES = {
    "binder/seams.toml", "binder/retired.toml", "Cargo.lock",
    "binder/Cargo.lock", "rust/Cargo.toml", "docs/fix-plan.md",
    "docs/coverage.md",
}


def merge_decision(main_paths, attempt_paths):
    """Main moved since the attempt's baseline: 'merge' if disjoint
    and no shared registry touched, else 'rebase_reeval'."""
    main_paths, attempt_paths = set(main_paths), set(attempt_paths)
    if main_paths & attempt_paths:
        return "rebase_reeval"
    if (main_paths | attempt_paths) & SHARED_REGISTRIES and \
            main_paths and attempt_paths:
        # Only a problem if both sides actually changed something and
        # at least one touched a registry the other slice reads.
        if main_paths & SHARED_REGISTRIES or \
                attempt_paths & SHARED_REGISTRIES:
            return "rebase_reeval"
    return "merge"


def claim_conflict(claim, active):
    """claim/active: dicts with task_key + paths. Earlier claim wins."""
    for other in active:
        if claim.get("task_key") and \
                claim["task_key"] == other.get("task_key"):
            return other
        if set(claim.get("paths") or []) & set(other.get("paths") or []):
            return other
    return None


class Pipeline:
    def __init__(self, agents, cfg=None, push=None, max_attempts=None,
                 root=None, loop_dir=None):
        self.root = root or runner.ROOT
        self.loop_dir = loop_dir or runner.LOOP_DIR
        self.cfg = cfg or runner.load_config()
        limits.resolve(self.cfg)
        pcfg = self.cfg.get("pipeline", {})
        self.depth = int(pcfg.get("depth", 2))
        self.rescue_max = int(pcfg.get("rescue_chain_max", 3))
        self.agents = agents
        self.agent_i = 0
        self.push = push
        self.max_attempts = max_attempts
        self.launched = 0
        self.stop = threading.Event()
        self.eval_q = queue.Queue()
        self.wake = threading.Event()
        self.lane_state = {}
        self.worktrees = self.loop_dir / ".worktrees"
        self.log_dir = self.loop_dir / "logs"
        self.log_dir.mkdir(parents=True, exist_ok=True)
        self.worktrees.mkdir(parents=True, exist_ok=True)
        self.errors = []
        # Circuit breaker: agent spec -> time.time() until which it is
        # skipped (dead auth / quota seen at admission).
        self.paused = {}
        self.auth_pause_s = int(pcfg.get("auth_pause_s", 1800))
        os.environ.setdefault(
            "CARGO_TARGET_DIR",
            str(Path.home() / ".cache" / "idtech3-wasm" /
                "cargo-target"))

    # -- helpers ------------------------------------------------------
    def db(self):
        return DB(self.loop_dir / "loop.db")

    def main_sha(self):
        return git(self.root, "rev-parse",
                   self.cfg["merge"]["main_branch"]).stdout.strip()

    def _seed_tree(self, tree: Path):
        """Gitignored runtime bits a fresh worktree lacks."""
        venv = self.root / ".venv"
        tree_venv = tree / ".venv"
        if tree_venv.is_symlink() and tree_venv.resolve() != venv.resolve():
            tree_venv.unlink()
        if venv.exists() and not tree_venv.exists():
            tree_venv.symlink_to(venv, target_is_directory=True)
        (tree / "loop" / "attempts").mkdir(parents=True, exist_ok=True)
        pack = self.root / "dist" / "baseoa" / "harness.pk3"
        if pack.exists() and not (tree / "dist" / "baseoa" /
                                  "harness.pk3").exists():
            dst = tree / "dist" / "baseoa"
            dst.mkdir(parents=True, exist_ok=True)
            shutil.copy2(pack, dst / "harness.pk3")

    def _add_worktree(self, path: Path, *args):
        if path.exists():
            git(self.root, "worktree", "remove", "--force", str(path),
                check=False)
            shutil.rmtree(path, ignore_errors=True)
        git(self.root, "worktree", "prune", check=False)
        git(self.root, "worktree", "add", str(path), *args)
        self._seed_tree(path)
        return path

    def _reset_tree(self, path: Path, ref: str, detach=False):
        """Strict reset of a reused worktree to `ref`, verified.

        checkout -f + reset --hard + git clean -fd: untracked
        non-ignored files go, gitignored seeds and caches stay
        (dist pack, .venv, build/, target/: .gitignore covers
        them, and clean without -x never touches ignored files).
        Scoped to this worktree only; the operator tree, loop DB
        and logs live elsewhere. Raises unless HEAD is `ref` and
        the tree is clean, so a failed reset never spawns an
        agent on a dirty tree."""
        args = ["checkout", "-f"] + (["--detach"] if detach else []) \
            + [ref]
        git(path, *args)
        git(path, "reset", "--hard", ref)
        git(path, "clean", "-fd")
        want = git(self.root, "rev-parse", ref).stdout.strip()
        if head_sha(path) != want or is_dirty(path):
            raise RuntimeError(
                f"reset of {path} to {ref} did not verify clean")
        self._seed_tree(path)
        return path

    def _agent_tree(self, attempt_id, branch, baseline):
        """Golden agent worktree at depth 1, fresh per attempt
        above that. Returns (path, golden)."""
        if self.depth > 1:
            wt = self.worktrees / f"agent-{attempt_id}"
            return self._add_worktree(wt, branch), False
        wt = self.worktrees / "agent"
        if (wt / ".git").exists():
            try:
                return self._reset_tree(wt, branch), True
            except Exception as e:
                print(f"pipeline: golden agent tree reset failed "
                      f"({e!r}); recreating")
                self._remove_worktree(wt)
        return self._add_worktree(wt, branch), True

    def _remove_worktree(self, path: Path):
        git(self.root, "worktree", "remove", "--force", str(path),
            check=False)
        shutil.rmtree(path, ignore_errors=True)
        git(self.root, "worktree", "prune", check=False)

    def _heartbeat(self):
        while not self.stop.is_set():
            try:
                (self.log_dir / "pipeline-heartbeat.json").write_text(
                    json.dumps({"at": now(), "lanes": self.lane_state,
                                "launched": self.launched}))
            except OSError:
                pass
            self.stop.wait(30)

    # -- recovery -----------------------------------------------------
    def recover(self, db):
        """Requeue non-terminal attempts by state. See design doc."""
        for a in db.attempts_in_states(
                [s for s in State if s not in TERMINAL]):
            state, aid = State(a["state"]), a["id"]
            print(f"pipeline recover: {aid} [{state.value}]")
            if state in (State.CREATED, State.BRANCHED,
                         State.AGENT_RUNNING, State.AGENT_DONE,
                         State.AGENT_FAILED, State.COMMITTING):
                wt = Path(a["worktree"]) if a.get("worktree") else None
                has_work = bool(
                    branch_exists(self.root, a["branch"]) and
                    commits_ahead(self.root, a["baseline_sha"],
                                  a["branch"]) > 0)
                dirty = bool(wt and wt.exists() and is_dirty(wt))
                if has_work or dirty:
                    if wt and wt.exists() and dirty:
                        runner._collect_task(db, aid, loop_dir=wt / "loop")
                        runner._commit_if_dirty(
                            f"attempt {aid}: recovered work", root=wt)
                    if state in (State.CREATED, State.BRANCHED):
                        db.transition(aid, State.BRANCHED, "recovery")
                        state = State.BRANCHED
                    if state == State.BRANCHED:
                        db.transition(aid, State.AGENT_RUNNING, "recovery")
                        state = State.AGENT_RUNNING
                    if state == State.AGENT_RUNNING:
                        db.transition(aid, State.AGENT_FAILED,
                                      "recovered after crash")
                        state = State.AGENT_FAILED
                    if state in (State.AGENT_DONE, State.AGENT_FAILED):
                        db.transition(aid, State.COMMITTING, "recovery")
                    db.transition(aid, State.EVAL_QUEUED, "recovery")
                    self.eval_q.put(aid)
                else:
                    if state == State.CREATED:
                        db.transition(aid, State.ABORTED, "recovery: no work")
                    elif state == State.BRANCHED:
                        db.transition(aid, State.ABORTED, "recovery: no work")
                    elif state == State.AGENT_RUNNING:
                        db.transition(aid, State.ABORTED, "recovery: no work")
                    else:
                        db.transition(aid, State.COMMITTING, "recovery")
                        db.transition(aid, State.EVAL_QUEUED, "recovery")
                        self.eval_q.put(aid)
                        continue
                    db.update_attempt(aid, finished_at=now())
                    db.release_claim(aid)
                    self._maybe_rescue(db, a, "agent died with no work")
            elif state == State.EVALUATING:
                db.transition(aid, State.EVAL_QUEUED, "recovery")
                self.eval_q.put(aid)
            elif state == State.EVAL_QUEUED:
                self.eval_q.put(aid)
            elif state == State.MERGING:
                # Merge lane re-derives from git; already-merged is
                # detected there. MERGING has no edge back, so the
                # merge lane accepts it as-is.
                pass
            self.wake.set()

    def _maybe_rescue(self, db, attempt, why, extra=""):
        chain = 0
        cur = attempt
        while cur and cur.get("rescue_of"):
            chain += 1
            detail = db.attempt_detail(cur["rescue_of"])
            cur = detail["attempt"] if detail else None
        if chain >= self.rescue_max:
            print(f"pipeline: rescue chain cap for {attempt['id']}, "
                  "slice stops")
            return
        task = db.get_task(attempt["id"]) or {}
        title = task.get("title") or attempt.get("task_title")
        hint = (f"Rescue {attempt['id']} ({why}). "
                + (f"Task was: {title}. " if title else "")
                + f"Read its summary/branch {attempt['branch']} and "
                  "the gate failure in loop/logs/, then finish or "
                  "re-pick the slice on current main. Do not redo "
                  "work that already merged."
                + (f"\n\n{extra}" if extra else ""))
        db.add_job("rescue", hint, attempt["id"])
        self.wake.set()

    # -- agent lane ---------------------------------------------------
    def _next_agent(self):
        """Next agent in the rotation that the circuit breaker has not
        paused; None if all are paused."""
        for _ in range(len(self.agents)):
            agent = self.agents[self.agent_i % len(self.agents)]
            self.agent_i += 1
            if self.paused.get(agent, 0) <= time.time():
                return agent
        return None

    def agent_lane(self):
        db = self.db()
        try:
            while not self.stop.is_set():
                if self.max_attempts is not None and \
                        self.launched >= self.max_attempts and \
                        db.queued_jobs() == 0 and \
                        db.non_terminal_count() == 0:
                    return
                if db.non_terminal_count() >= self.depth:
                    self.wake.wait(5)
                    self.wake.clear()
                    continue
                job = db.take_job()
                if self.max_attempts is not None and \
                        self.launched >= self.max_attempts and job is None:
                    # A rescue may still be queued by a failing attempt.
                    self.wake.wait(5)
                    self.wake.clear()
                    continue
                agent = self._next_agent()
                if agent is None:
                    self.wake.wait(30)
                    self.wake.clear()
                    continue
                self.lane_state["agent"] = agent
                try:
                    self._run_attempt_agent(db, agent, job)
                except BaseException as e:  # lane must survive one bad attempt
                    if job:
                        db.requeue_job(job["id"])
                    self.errors.append(f"agent lane: {e!r}")
                    print(f"pipeline agent lane error: {e!r}")
                    time.sleep(5)
                self.wake.set()
        finally:
            db.close()

    def _run_attempt_agent(self, db, agent, job):
        rotation_name = agent
        spec = runner.resolve_agent(self.cfg, agent)
        agent = spec["name"]
        hint = job["hint"] if job else None
        override = runner._check_limits(db, self.cfg, spec, hint, False) \
            if spec["command"] is not None else None
        baseline = self.main_sha()
        slug = slugify(hint) if hint else f"{agent}-{uuid.uuid4().hex[:6]}"
        attempt_id = f"{date.today().isoformat()}-{slug}"
        if db.attempt_detail(attempt_id) is not None or \
                branch_exists(self.root, f"attempt/{attempt_id}"):
            attempt_id += f"-{agent}-{uuid.uuid4().hex[:6]}"
        branch = f"attempt/{attempt_id}"
        wt = (self.worktrees / f"agent-{attempt_id}"
              if self.depth > 1 else self.worktrees / "agent")
        run_id = db.start_run(agent, baseline)
        db.create_attempt(attempt_id, run_id, branch, baseline, agent)
        db.update_attempt(
            attempt_id,
            **{k: spec[k] for k in ("harness", "provider", "model",
                                    "effort")},
            task_key=limits.task_key(hint), limits_override=override,
            worktree=str(wt),
            rescue_of=job["rescue_of"] if job else None)
        if job:
            db.start_job(job["id"], attempt_id)
        self.launched += 1
        outcome = "eval_queued"
        try:
            git(self.root, "branch", branch, baseline)
            wt, golden = self._agent_tree(attempt_id, branch,
                                          baseline)
            db.transition(attempt_id, State.BRANCHED, branch)
            claims = db.active_claims(exclude_attempt=attempt_id)
            print(f"pipeline attempt {attempt_id} on {branch} "
                  f"(agent={agent}, baseline={baseline[:12]}, "
                  f"claims in flight={len(claims)})")
            runner._execute_agent(db, attempt_id, branch, baseline, spec,
                                  hint, self.cfg, self.log_dir, root=wt,
                                  active_claims=claims)
            task = runner._collect_task(db, attempt_id, hint,
                                        loop_dir=wt / "loop")
            db.transition(attempt_id, State.COMMITTING)
            runner._commit_if_dirty(
                f"attempt {attempt_id}: agent work", root=wt)
            paths = substantive_files(wt, baseline)
            db.update_attempt(attempt_id,
                              substantive=1 if paths else 0,
                              head_sha=head_sha(wt),
                              task_key=limits.task_key(
                                  (task or {}).get("title")) or
                              limits.task_key(hint))
            if not paths:
                # Admission: an empty diff never reaches the eval lane.
                res = runner._admission_noop(db, attempt_id, branch, task,
                                             root=wt)
                runner._finalize_attempt(db, attempt_id, branch, "noop",
                                         root=wt, loop_dir=self.loop_dir)
                if res["failure_class"] == "infra-auth":
                    self.paused[rotation_name] = time.time() + self.auth_pause_s
                    print(f"pipeline: {agent} looks dead (auth/quota, no "
                          f"output); paused {self.auth_pause_s}s")
                print(f"pipeline {attempt_id}: noop at admission "
                      f"({res['failure_class']}), no gate run")
                outcome = "noop"
                return
            claim = {"task_key": limits.task_key(
                         (task or {}).get("title")),
                     "paths": paths}
            conflict = claim_conflict(
                claim, db.active_claims(exclude_attempt=attempt_id))
            db.register_claim(attempt_id, claim["task_key"],
                              (task or {}).get("title"),
                              (task or {}).get("behavior"), paths)
            if conflict:
                print(f"pipeline {attempt_id}: claim conflict with "
                      f"{conflict['attempt_id']}, discarding pre-eval")
                db.transition(attempt_id, State.EVAL_QUEUED,
                              "claim conflict")
                # Finalize lane writes summary + kept_branch.
                db.update_attempt(attempt_id, substantive=0)
                self.eval_q.put(("discard", attempt_id,
                                 f"claim_conflict with "
                                 f"{conflict['attempt_id']}"))
                outcome = "claim_conflict"
            else:
                db.transition(attempt_id, State.EVAL_QUEUED)
                self.eval_q.put(attempt_id)
        except BaseException:
            outcome = "agent_lane_error"
            raise
        finally:
            db.finish_run(run_id, outcome)
            if self.depth > 1:
                self._remove_worktree(wt)
            else:
                # Leave the golden tree clean at the baseline;
                # caches/seeds (ignored) carry to the next attempt.
                # A reset failure removes it; next spawn recreates.
                try:
                    if (wt / ".git").exists():
                        self._reset_tree(wt, baseline, detach=True)
                except Exception as e:
                    print(f"pipeline: golden agent tree cleanup "
                          f"failed ({e!r}); removing")
                    self._remove_worktree(wt)
            self.wake.set()

    # -- eval lane ----------------------------------------------------
    def eval_lane(self):
        db = self.db()
        wt = self.worktrees / "eval"
        try:
            while not self.stop.is_set():
                try:
                    item = self.eval_q.get(timeout=5)
                except queue.Empty:
                    if self.max_attempts is not None and \
                            self.launched >= self.max_attempts and \
                            db.queued_jobs() == 0 and \
                            db.non_terminal_count() == 0:
                        return
                    continue
                if isinstance(item, tuple):  # discard: no gate burn
                    _, aid, why = item
                    self.lane_state["eval"] = f"discard {aid}"
                    a = db.attempt_detail(aid)["attempt"]
                    if State(a["state"]) == State.EVAL_QUEUED:
                        db.transition(aid, State.EVALUATING, why)
                        db.transition(aid, State.EVAL_FAILED, why)
                    self.wake.set()
                    continue
                aid = item
                self.lane_state["eval"] = aid
                try:
                    self._evaluate(db, wt, aid)
                except BaseException as e:
                    self.errors.append(f"eval lane {aid}: {e!r}")
                    print(f"pipeline eval lane error {aid}: {e!r}")
                    a = db.attempt_detail(aid)
                    if a and State(a["attempt"]["state"]) == \
                            State.EVAL_QUEUED:
                        db.transition(aid, State.EVALUATING,
                                      f"eval lane error: {e!r}")
                        a = db.attempt_detail(aid)
                    if a and State(a["attempt"]["state"]) == \
                            State.EVALUATING:
                        db.transition(aid, State.EVAL_FAILED,
                                      f"eval lane error: {e!r}")
                self.wake.set()
        finally:
            db.close()

    def _evaluate(self, db, wt, aid):
        a = db.attempt_detail(aid)["attempt"]
        if State(a["state"]) != State.EVAL_QUEUED:
            return
        baseline, branch = a["baseline_sha"], a["branch"]
        head = git(self.root, "rev-parse", branch).stdout.strip()
        if (wt / ".git").exists():
            try:
                self._reset_tree(wt, head, detach=True)
            except Exception as e:
                print(f"pipeline: eval tree reset failed ({e!r}); "
                      "recreating")
                self._remove_worktree(wt)
                self._add_worktree(wt, "--detach", head)
        else:
            self._add_worktree(wt, "--detach", head)
        self._seed_tree(wt)
        db.transition(aid, State.EVALUATING)
        db.clear_evaluations(aid)
        pins = None
        if self.cfg["evaluation"].get("seeded_compare", True):
            pins = prepare_manual(wt, baseline, self.cfg)
        passed = evaluate(wt, db, aid, baseline, self.cfg,
                          self.log_dir, pins)
        progress = measure(wt)
        db.record_progress(aid, progress)
        if not passed and admission_rejected(
                db.attempt_detail(aid)["evaluations"]):
            db.update_attempt(aid, failure_class="admission_rejected")
            print(f"pipeline {aid}: ADMISSION REJECTED (sanity); no "
                  "evaluation consumed")
        print(f"pipeline {aid}: gate {'pass' if passed else 'fail'}; "
              f"proxy {progress['proxy_pct']}% "
              f"(measured: {progress['measured_pct']})")
        db.transition(aid, State.EVAL_PASSED if passed
                      else State.EVAL_FAILED)
        self.wake.set()

    # -- merge / finalize lane ----------------------------------------
    def merge_lane(self):
        db = self.db()
        try:
            while not self.stop.is_set():
                pending = db.attempts_in_states(
                    [s for s in State if s not in TERMINAL])
                if not pending:
                    if self.max_attempts is not None and \
                            self.launched >= self.max_attempts and \
                            db.queued_jobs() == 0:
                        return
                    self.wake.wait(5)
                    self.wake.clear()
                    continue
                oldest = pending[0]
                state = State(oldest["state"])
                if state not in (State.EVAL_PASSED, State.EVAL_FAILED,
                                 State.MERGING):
                    self.wake.wait(5)
                    self.wake.clear()
                    continue
                self.lane_state["merge"] = oldest["id"]
                try:
                    self._finalize(db, oldest)
                except BaseException as e:
                    self.errors.append(f"merge lane {oldest['id']}: {e!r}")
                    print(f"pipeline merge lane error "
                          f"{oldest['id']}: {e!r}")
                    time.sleep(5)
                self.wake.set()
        finally:
            db.close()

    def _finalize(self, db, a):
        aid, branch, baseline = a["id"], a["branch"], a["baseline_sha"]
        state = State(a["state"])
        main = self.cfg["merge"]["main_branch"]
        task = db.get_task(aid)
        progress = db.get_progress(aid)
        wt = self.worktrees / f"merge-{aid}"

        if state == State.EVAL_FAILED:
            self._add_worktree(wt, branch)
            try:
                detail = db.attempt_detail(aid)
                runner._ensure_summary_committed(
                    detail["attempt"], task, detail["evaluations"],
                    "admission_rejected" if admission_rejected(
                        detail["evaluations"]) else "eval_failed",
                    progress or measure(wt), root=wt)
            finally:
                self._remove_worktree(wt)
            db.transition(aid, State.KEPT_BRANCH, "eval_failed")
            db.release_claim(aid)
            runner._finalize_attempt(db, aid, branch, "eval_failed",
                                     root=self.root,
                                     loop_dir=self.loop_dir)
            rejected = admission_rejected(detail["evaluations"])
            print(f"pipeline {aid}: kept_branch "
                  f"({'admission_rejected' if rejected else 'eval_failed'})")
            if rejected:
                self._maybe_rescue(
                    db, a, "admission rejected: sanity failed",
                    "Fix these ./tools/sanity.py failures, rerun "
                    "./tools/sanity.py until clean, then recommit:\n"
                    + sanity_failures(db, aid))
            else:
                self._maybe_rescue(db, a, "gate failed")
            return

        # EVAL_PASSED or MERGING (recovery).
        if state == State.EVAL_PASSED:
            diff = git(self.root, "diff", "--name-only",
                       f"{baseline}...{branch}").stdout.splitlines()
            paths = [f for f in diff if not (
                f.startswith("loop/attempts/") and f.endswith(".md"))]
            if not paths:
                self._add_worktree(wt, branch)
                try:
                    detail = db.attempt_detail(aid)
                    runner._ensure_summary_committed(
                        detail["attempt"], task, detail["evaluations"],
                        "noop (gate passed, no substantive change, "
                        "nothing to merge)", progress or measure(wt),
                        root=wt)
                finally:
                    self._remove_worktree(wt)
                db.transition(aid, State.NOOP, "noop")
                db.release_claim(aid)
                runner._finalize_attempt(db, aid, branch, "noop",
                                         root=self.root,
                                         loop_dir=self.loop_dir)
                print(f"pipeline {aid}: noop")
                return
            main_now = self.main_sha()
            if main_now != baseline and \
                    not is_ancestor(self.root, branch, main):
                main_paths = changed_files(self.root, baseline, main_now)
                if merge_decision(main_paths, paths) == "rebase_reeval":
                    print(f"pipeline {aid}: main moved with overlap, "
                          "rebasing + full re-eval")
                    self._add_worktree(wt, branch)
                    try:
                        r = git(wt, "rebase", main_now, check=False)
                        if r.returncode != 0:
                            git(wt, "rebase", "--abort", check=False)
                            detail = db.attempt_detail(aid)
                            runner._ensure_summary_committed(
                                detail["attempt"], task,
                                detail["evaluations"],
                                "merge_conflict (rebase onto moved "
                                "main failed)", progress or measure(wt),
                                root=wt)
                            db.transition(aid, State.KEPT_BRANCH,
                                          "merge_conflict")
                            db.release_claim(aid)
                            runner._finalize_attempt(
                                db, aid, branch, "merge_conflict",
                                root=self.root, loop_dir=self.loop_dir)
                            print(f"pipeline {aid}: kept_branch "
                                  "(merge_conflict)")
                            self._maybe_rescue(db, a, "rebase conflict")
                            return
                    finally:
                        self._remove_worktree(wt)
                    db.update_attempt(aid, baseline_sha=main_now,
                                      head_sha=git(
                                          self.root, "rev-parse",
                                          branch).stdout.strip())
                    db.clear_evaluations(aid)
                    db.transition(aid, State.EVAL_QUEUED,
                                  "rebased onto moved main; re-eval")
                    self.eval_q.put(aid)
                    return
                print(f"pipeline {aid}: main moved, disjoint paths, "
                      "merging gated candidate")
            # Summary on the attempt branch, then merge.
            self._add_worktree(wt, branch)
            try:
                detail = db.attempt_detail(aid)
                runner._ensure_summary_committed(
                    detail["attempt"], task, detail["evaluations"],
                    "merged", progress or measure(wt), root=wt)
            finally:
                self._remove_worktree(wt)
            db.transition(aid, State.MERGING)
        outcome = runner._complete_merge(
            db, aid, branch, baseline, main, self.cfg, task=task,
            push=self.push, root=self.root)
        db.release_claim(aid)
        runner._finalize_attempt(db, aid, branch, outcome,
                                 root=self.root, loop_dir=self.loop_dir)
        print(f"pipeline {aid}: {outcome}")
        if outcome != "merged":
            self._maybe_rescue(db, a, outcome)

    # -- main lane: measure-progress on main, off the eval lane --------
    def main_lane(self):
        """After merges, when the eval lane is idle: measure-progress on
        main HEAD at nice 19, recorded per main commit. Never blocks
        or decides anything (it failed 24% of the time on infra)."""
        mcfg = self.cfg.get("main_lane", {})
        scfg = self.cfg.get("sweep", {})
        if not (mcfg.get("measure_progress") or scfg.get("enabled")):
            return
        from .evaluate import measure_main
        db = self.db()
        wt = self.worktrees / "main-lane"
        try:
            while not self.stop.is_set():
                self.stop.wait(60)
                if self.stop.is_set():
                    return
                sha = self.main_sha()
                busy = db.attempts_in_states([State.EVALUATING,
                                              State.EVAL_QUEUED])
                if busy:
                    continue
                if self._sweep_due(db, scfg):
                    self._run_sweep(db)
                    continue
                if not mcfg.get("measure_progress") or \
                        sha in db.main_progress_shas():
                    continue
                self.lane_state["main"] = f"measure {sha[:12]}"
                t0 = time.monotonic()
                try:
                    if wt.exists():
                        git(wt, "checkout", "-f", "--detach", sha,
                            check=False)
                    if not wt.exists() or head_sha(wt) != sha:
                        self._add_worktree(wt, "--detach", sha)
                    self._seed_tree(wt)
                    code, out, cov = measure_main(
                        wt, self.cfg, int(mcfg.get("nice", 19)))
                except Exception as e:  # never takes the pipeline down
                    code, out, cov = 2, repr(e), None
                db.record_main_progress(sha, "pass" if code == 0 else
                                        "fail", time.monotonic() - t0,
                                        out, cov)
                print(f"pipeline main lane: measure-progress on "
                      f"{sha[:12]}: {'ok' if code == 0 else 'FAILED'}")
                self.lane_state["main"] = "idle"
        finally:
            db.close()

    def _sweep_due(self, db, scfg) -> bool:
        """Idle, and max_merges merges or max_hours since the last sweep
        (and at least one merge: nothing new to sweep otherwise)."""
        if not scfg.get("enabled"):
            return False
        last = db.last_sweep()
        merges = db.merges_since(last["started_at"] if last else None)
        if merges == 0:
            return False
        if merges >= int(scfg.get("max_merges", 8)) or last is None:
            return True
        from datetime import datetime
        age_h = (datetime.now(datetime.fromisoformat(
            last["started_at"]).tzinfo) - datetime.fromisoformat(
            last["started_at"])).total_seconds() / 3600
        return age_h >= float(scfg.get("max_hours", 12))

    def _run_sweep(self, db):
        from . import sweep
        self.lane_state["main"] = "sweep"
        try:
            ok = sweep.run(self.root, self.cfg, db, self.log_dir)
            if not ok:
                print("pipeline: SWEEP RED on main; see the sweeps table "
                      "and loop/logs/sweep-*; operator must look")
        except Exception as e:  # never takes the pipeline down
            self.errors.append(f"sweep: {e!r}")
            print(f"pipeline sweep error: {e!r}")
        self.lane_state["main"] = "idle"

    # -- run ------------------------------------------------------------
    def run(self):
        main = self.cfg["merge"]["main_branch"]
        if current_branch(self.root) != main or is_dirty(self.root):
            raise SystemExit(
                f"pipeline must own a clean {main} tree "
                f"(on {current_branch(self.root)}, "
                f"dirty={is_dirty(self.root)})")
        serial_lock = runner.inspect_lock(self.loop_dir / ".lock")
        if serial_lock["alive"]:
            raise SystemExit("serial loop lock is live; refusing pipeline")
        lock = self.loop_dir / ".pipeline.lock"
        runner.acquire_lock(lock, allow_clear_stale=True)
        db = self.db()
        try:
            n = db.requeue_taken_jobs()
            if n:
                print(f"pipeline recover: {n} rescue job(s) requeued")
            self.recover(db)
        finally:
            db.close()
        threads = [threading.Thread(target=t, name=n, daemon=True)
                   for t, n in ((self.agent_lane, "agent"),
                                (self.eval_lane, "eval"),
                                (self.merge_lane, "merge"),
                                (self._heartbeat, "heartbeat"),
                                (self.main_lane, "main"))]
        for t in threads:
            t.start()
        try:
            while any(t.is_alive() for t in threads[:3]):
                for t in threads[:3]:
                    t.join(timeout=5)
                if self.max_attempts is not None and \
                        self.launched >= self.max_attempts:
                    db = self.db()
                    done = db.non_terminal_count() == 0 and \
                        db.queued_jobs() == 0
                    db.close()
                    if done:
                        break
        except KeyboardInterrupt:
            print("pipeline: stopping (lanes finish current phase on "
                  "next start via recovery)")
        finally:
            self.stop.set()
            self.wake.set()
            lock.unlink(missing_ok=True)
        return {"launched": self.launched, "errors": self.errors}
