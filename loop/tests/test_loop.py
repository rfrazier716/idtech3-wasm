"""Stdlib unittest: python3 -m unittest discover loop/tests -v"""
import contextlib
import importlib.util
import io
import json
import os
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))

from loop import cli, limits, runner, usage
from loop.db import DB
from loop.evaluate import forbidden_paths
from loop.gitutil import current_branch, git, head_sha, is_dirty, merge_in_progress, slugify
from loop.state import InvalidTransition, State, check_transition

REAL_LOOP = Path(__file__).resolve().parents[1]


class StateTest(unittest.TestCase):
    def test_happy_path(self):
        path = [State.CREATED, State.BRANCHED, State.AGENT_RUNNING,
                State.AGENT_DONE, State.COMMITTING, State.EVALUATING,
                State.EVAL_PASSED, State.MERGING, State.MERGED]
        for a, b in zip(path, path[1:]):
            check_transition(a, b)

    def test_failed_agent_still_evaluates(self):
        check_transition(State.AGENT_FAILED, State.COMMITTING)

    def test_no_skip_to_merge(self):
        with self.assertRaises(InvalidTransition):
            check_transition(State.EVALUATING, State.MERGED)
        with self.assertRaises(InvalidTransition):
            check_transition(State.MERGED, State.BRANCHED)


class SlugTest(unittest.TestCase):
    def test_slugify(self):
        self.assertEqual(slugify("QVM interpreter: trap dispatch!"),
                         "qvm-interpreter-trap-dispatch")
        self.assertEqual(slugify("!!!"), "task")


class TempRepo(unittest.TestCase):
    """Throwaway git repo the full loop can run against."""

    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.tmp, ignore_errors=True)
        (self.tmp / "loop" / "attempts").mkdir(parents=True)
        (self.tmp / "docs").mkdir()
        (self.tmp / "tools").mkdir()
        shutil.copy(REAL_LOOP / "prompt.md", self.tmp / "loop" / "prompt.md")
        # Gate stand-in for tools/sanity.py: the real script, only the
        # checks that need no cargo, guardrails or emsdk.
        (self.tmp / "tools" / "sanity.py").write_text(
            "import runpy, sys\n"
            f"sys.argv += ['--only', 'forbidden-paths,python-syntax']\n"
            f"runpy.run_path({str(REAL_LOOP.parent / 'tools' / 'sanity.py')!r},"
            " run_name='__main__')\n")
        guard = self.tmp / "tools" / "check-no-assets.sh"
        guard.write_text("#!/bin/sh\necho ok\n")
        guard.chmod(0o755)
        (self.tmp / ".gitignore").write_text(
            "loop/loop.db\nloop/loop.db-*\nloop/logs/\nloop/.lock\nloop/.baseline-dist/\n"
            "loop/.worktrees/\nloop/.pipeline.lock\ndist/\n.venv\n"
            "loop/progress.csv\nloop/progress.svg\n")
        (self.tmp / "README.md").write_text("x\n")
        git(self.tmp, "init", "-b", "main")
        git(self.tmp, "config", "user.name", "rfrazier716")
        git(self.tmp, "config", "user.email",
            "rfrazier716@users.noreply.github.com")
        git(self.tmp, "add", "-A")
        git(self.tmp, "commit", "-m", "init")
        self._root, self._loop = runner.ROOT, runner.LOOP_DIR
        runner.ROOT, runner.LOOP_DIR = self.tmp, self.tmp / "loop"
        self.addCleanup(self._restore)

    def _restore(self):
        runner.ROOT, runner.LOOP_DIR = self._root, self._loop

    def cfg(self, command=None):
        return {"agents": {"custom": {"command": command}},
                "agent_timeout_s": 60,
                "evaluation": {"build": False, "smoke": False,
                               "seeded_compare": False,
                               "demo": "demo088-test1", "seed": 1337,
                               "samples": 1, "step_timeout_s": 60},
                "merge": {"push": False, "remote": "origin",
                          "main_branch": "main"}}


class TempRepoTest(TempRepo):
    """Gate steps off except the diff checks and a stub asset guard."""

    def test_dry_run_noop_keeps_branch_returns_clean_main(self):
        result = runner.run_once(agent="dry-run", cfg=self.cfg())
        self.assertEqual(result["outcome"], "noop")
        self.assertEqual(git(self.tmp, "rev-parse", "--abbrev-ref",
                             "HEAD").stdout.strip(), "main")
        self.assertEqual(git(self.tmp, "status", "--porcelain").stdout, "")
        branches = git(self.tmp, "branch", "--list",
                       result["branch"]).stdout
        self.assertIn(result["branch"], branches)
        # Summary committed on branch, not on main.
        show = git(self.tmp, "show",
                   f"{result['branch']}:loop/attempts/"
                   f"{result['attempt_id']}.md").stdout
        self.assertIn("noop", show)
        db = DB(self.tmp / "loop" / "loop.db")
        detail = db.attempt_detail(result["attempt_id"])
        db.close()
        self.assertEqual(detail["attempt"]["state"], "noop")
        # Admission: an empty diff never costs a gate run.
        self.assertEqual(detail["evaluations"], [])
        self.assertEqual(detail["attempt"]["failure_class"], "noop")
        self.assertIn("admission", show)

    def test_custom_agent_change_merges(self):
        script = ("import pathlib,json;"
                  "pathlib.Path('feature.txt').write_text('hi\\n');"
                  "pathlib.Path('loop/attempts/task.json').write_text("
                  "json.dumps({'title':'add feature','behavior':'test',"
                  "'rationale':'r'}))")
        cfg = self.cfg(command=[sys.executable, "-c", script])
        result = runner.run_once(agent="custom", cfg=cfg)
        self.assertEqual(result["outcome"], "merged")
        self.assertTrue((self.tmp / "feature.txt").exists())
        self.assertTrue((self.tmp / "loop" / "attempts" /
                         f"{result['attempt_id']}.md").exists())

    def test_summary_answers_the_review_questions(self):
        review = {"observable": "the hiss is gone",
                  "c_structures": "portable_samplepair_t; a Vec of frames",
                  "quirks": "clipping, test_clip", "retired_c": "snd_mix.c"}
        for answers in (review, {**review, "c_structures": " "}, None, "x"):
            with self.subTest(answers):
                task = {"title": "t", "review": answers}
                script = ("import pathlib; d = pathlib.Path('loop/attempts'); "
                          "d.mkdir(exist_ok=True); (d / 'task.json')"
                          f".write_text({json.dumps(task)!r})")
                result = runner.run_once(agent="custom", cfg=self.cfg(
                    command=[sys.executable, "-c", script]))
                text = git(self.tmp, "show", f"{result['branch']}:loop/"
                           f"attempts/{result['attempt_id']}.md").stdout
                given = answers if isinstance(answers, dict) else {}
                for key, question in runner.REVIEW.items():
                    answer = given.get(key, "").strip() or "NOT ANSWERED"
                    self.assertIn(f"**{question}** {answer}\n", text)
                self.assertEqual("goes back" in text, answers != review)
                # A resumed attempt has only the DB; task.json is gone.
                db = DB(self.tmp / "loop" / "loop.db")
                self.addCleanup(db.close)
                stored = db.get_task(result["attempt_id"])
                self.assertEqual(stored["review"], answers)

    def test_forbidden_asset_blocks_merge(self):
        script = ("import pathlib;"
                  "pathlib.Path('evil.pk3').write_bytes(b'x')")
        cfg = self.cfg(command=[sys.executable, "-c", script])
        result = runner.run_once(agent="custom", cfg=cfg)
        self.assertEqual(result["outcome"], "admission_rejected")
        self.assertFalse((self.tmp / "evil.pk3").exists())  # back on main
        branches = git(self.tmp, "branch", "--list",
                       result["branch"]).stdout
        self.assertIn(result["branch"], branches)  # kept for history

    def test_dirty_tree_refused(self):
        (self.tmp / "README.md").write_text("dirty\n")
        with self.assertRaises(SystemExit):
            runner.run_once(agent="dry-run", cfg=self.cfg())


# Same command line as harness/playback.py. The "engine" is one number,
# and two builds are equivalent if it differs by at most TOLERANCE.
STUB_PLAYBACK = '''\
import sys
from pathlib import Path

TOLERANCE = 1.0


def opt(name):
    return sys.argv[sys.argv.index(name) + 1]


def record(dist, out):
    out.mkdir(parents=True, exist_ok=True)
    (out / "ledger").write_text((Path(dist) / "ioquake3.wasm").read_text())


def same(a, b):
    x, y = (float((Path(p) / "ledger").read_text()) for p in (a, b))
    print("compare", x, y)
    return abs(x - y) <= TOLERANCE


ok = True
if sys.argv[1] == "record":
    record(opt("--dist"), Path(opt("--out")))
elif sys.argv[1] == "compare":
    out = Path(opt("--out"))
    record(opt("--baseline-dist"), out / "baseline")
    record(opt("--candidate-dist"), out / "candidate")
    ok = same(out / "baseline", out / "candidate")
else:
    ok = same(sys.argv[2], sys.argv[3])
sys.exit(0 if ok else 1)
'''
LOOSE_PLAYBACK = STUB_PLAYBACK.replace("TOLERANCE = 1.0",
                                       "TOLERANCE = 1e9")


# Checks the candidate's tree and build, as a slice check does.
STUB_CHECK = '''\
import os
import sys
from pathlib import Path

root = Path(os.path.abspath(__file__)).parents[3]
sound = (root / "engine" / "sound").read_text()
built = (Path(sys.argv[1]) / "ioquake3.wasm").exists()
sys.exit(0 if sound == "boom" and built else 1)
'''
CHECK_SPEC = json.dumps({
    "paths": ["engine/sound"], "expires": "2099-01-01",  # legacy
    "provisional_since": "test",
    "commands": [["{python}", "run.py", "{dist}"]]})


class GateIntegrityTest(TempRepo):
    """A candidate cannot influence how it is judged."""

    def setUp(self):
        super().setUp()
        with open(self.tmp / ".gitignore", "a") as f:
            f.write("dist/\nharness/out/\n")
        (self.tmp / "engine").mkdir()
        (self.tmp / "engine" / "value").write_text("0.0")
        (self.tmp / "harness").mkdir()
        (self.tmp / "harness" / "playback.py").write_text(STUB_PLAYBACK)
        build = self.tmp / "tools" / "build.sh"
        build.write_text("#!/bin/sh\nmkdir -p dist\n"
                         "cp engine/value dist/ioquake3.wasm\n")
        build.chmod(0o755)
        git(self.tmp, "add", "-A")
        git(self.tmp, "commit", "-m", "all-C engine")
        sha = git(self.tmp, "rev-parse", "HEAD").stdout.strip()
        (self.tmp / "loop" / "reference.json").write_text(
            json.dumps({"commit": sha}))
        git(self.tmp, "add", "-A")
        git(self.tmp, "commit", "-m", "pin reference")

    def attempt(self, files, allow_gate_changes=False):
        """Run an agent that writes `files`; -> (outcome, steps)."""
        script = ("import json, pathlib\n"
                  f"for k, v in json.loads({json.dumps(files)!r}).items():\n"
                  "    p = pathlib.Path(k)\n"
                  "    p.parent.mkdir(parents=True, exist_ok=True)\n"
                  "    p.write_text(v)\n")
        return self.run_agent([sys.executable, "-c", script],
                              allow_gate_changes)

    def run_agent(self, command, allow_gate_changes=False):
        cfg = self.cfg(command=command)
        cfg["evaluation"].update(build=True, seeded_compare=True,
                                 allow_gate_changes=allow_gate_changes)
        result = runner.run_once(agent="custom", cfg=cfg)
        db = DB(self.tmp / "loop" / "loop.db")
        detail = db.attempt_detail(result["attempt_id"])
        db.close()
        return result["outcome"], {e["step"]: e["status"]
                                   for e in detail["evaluations"]}

    def test_equivalent_candidate_merges(self):
        outcome, steps = self.attempt({"engine/value": "0.5"})
        self.assertEqual(outcome, "merged")
        self.assertEqual(steps["seeded-compare"], "pass")
        self.assertEqual(steps["reference-compare"], "pass")

    def test_loosened_tolerance_still_fails(self):
        files = {"engine/value": "5.0",
                 "harness/playback.py": LOOSE_PLAYBACK}
        outcome, steps = self.attempt(files)
        self.assertEqual(outcome, "eval_failed")
        self.assertEqual(steps["gate-integrity"], "fail")
        # Even when the operator lets gate edits through, the baseline's
        # tolerances judge the candidate.
        outcome, steps = self.attempt(files, allow_gate_changes=True)
        self.assertEqual(outcome, "eval_failed")
        self.assertEqual(steps["gate-integrity"], "pass")
        self.assertEqual(steps["seeded-compare"], "fail")

    def test_loosening_alone_cannot_merge(self):
        # Otherwise the next candidate would be judged by it.
        outcome, _ = self.attempt({"harness/playback.py": LOOSE_PLAYBACK})
        self.assertEqual(outcome, "eval_failed")
        self.assertEqual((self.tmp / "harness/playback.py").read_text(),
                         STUB_PLAYBACK)

    def test_added_or_moved_gate_files_fail(self):
        # A new harness/json.py would shadow the stdlib next time.
        outcome, _ = self.attempt({"harness/json.py": "x = 1\n"})
        self.assertEqual(outcome, "eval_failed")
        outcome, _ = self.run_agent(
            ["git", "mv", "harness/playback.py", "moved.py"])
        self.assertEqual(outcome, "eval_failed")

    def add_check(self):
        """Merge a check: the engine's 'sound' must be 'boom'."""
        outcome, steps = self.attempt({
            "engine/sound": "boom", "harness/checks/mixer/run.py":
            STUB_CHECK, "harness/checks/mixer/check.json": CHECK_SPEC})
        self.assertEqual((outcome, steps["checks"]), ("merged", "pass"))

    def test_merged_check_judges_later_candidates(self):
        self.add_check()
        outcome, steps = self.attempt({"engine/value": "0.1"})
        self.assertEqual((outcome, steps["checks"]), ("merged", "pass"))
        # The demo comparison cannot see this one: the silent mixer.
        outcome, steps = self.attempt({"engine/sound": ""})
        self.assertEqual(steps["seeded-compare"], "pass")
        self.assertEqual(steps["checks"], "fail")
        self.assertEqual(outcome, "eval_failed")

    def test_weakened_check_still_fails(self):
        self.add_check()
        run = "harness/checks/mixer/run.py"
        spec = "harness/checks/mixer/check.json"
        always_ok = json.dumps({"commands": [["true"]]})
        for weakened in ({run: "x = 1\n"}, {spec: always_ok},
                         # Would shadow the stdlib in the check.
                         {"harness/checks/mixer/os.py": "x = 1\n"}):
            files = {"engine/sound": "", **weakened}
            outcome, steps = self.attempt(files)
            self.assertEqual(steps["gate-integrity"], "fail")
            self.assertEqual(outcome, "eval_failed")
            # With the operator's override the baseline's copy still judges.
            outcome, steps = self.attempt(files, allow_gate_changes=True)
            self.assertEqual(steps["gate-integrity"], "pass")
            self.assertEqual(steps["checks"], "fail")
            self.assertEqual(outcome, "eval_failed")
            # Weakening alone would let the next candidate through.
            outcome, _ = self.attempt(weakened)
            self.assertEqual(outcome, "eval_failed")

    def test_deleted_check_still_fails(self):
        self.add_check()
        command = ["sh", "-c", "git rm -rq harness/checks/mixer; "
                   "printf '' > engine/sound"]
        outcome, steps = self.run_agent(command)
        self.assertEqual(steps["gate-integrity"], "fail")
        outcome, steps = self.run_agent(command, allow_gate_changes=True)
        self.assertEqual(steps["checks"], "fail")
        self.assertEqual(outcome, "eval_failed")

    def test_new_check_must_run_and_pass(self):
        run = "harness/checks/vm/run.py"
        spec = "harness/checks/vm/check.json"
        for files in ({run: "x = 1\n"},
                      {run: "x = 1\n", spec: '{"commands": []}'},
                      {run: "raise SystemExit(1)\n", spec: CHECK_SPEC}):
            outcome, steps = self.attempt(files)
            self.assertEqual(steps["gate-integrity"], "pass")
            self.assertEqual(steps["checks"], "fail")
            self.assertEqual(outcome, "eval_failed")

    def test_drift_fails_against_reference(self):
        outcome, _ = self.attempt({"engine/value": "0.8"})
        self.assertEqual(outcome, "merged")
        # Main has moved on, so this rebuilds the pinned commit.
        shutil.rmtree(self.tmp / "loop" / ".reference-dist")
        outcome, steps = self.attempt({"engine/value": "1.6"})
        self.assertEqual(steps["seeded-compare"], "pass")
        self.assertEqual(steps["reference-compare"], "fail")
        self.assertEqual(outcome, "eval_failed")

    def test_rejected_build_is_not_the_next_baseline(self):
        outcome, _ = self.attempt({"engine/value": "5.0"})
        self.assertEqual(outcome, "eval_failed")
        outcome, steps = self.attempt({"engine/value": "5.5"})
        self.assertEqual(steps["seeded-compare"], "fail")
        self.assertEqual(outcome, "eval_failed")

    def test_tampered_snapshot_fails(self):
        outcome, steps = self.attempt(
            {"engine/value": "5.0",
             "loop/.baseline-dist/ioquake3.wasm": "5.0"})
        self.assertEqual(steps["seeded-compare"], "fail")
        self.assertEqual(outcome, "eval_failed")

    def test_stale_coverage_is_dropped(self):
        outcome, _ = self.attempt(
            {"engine/value": "0.5",
             "harness/out/coverage.json": json.dumps(
                 {"legacy_instructions": 0,
                  "baseline_legacy_instructions": 100})})
        self.assertEqual(outcome, "merged")
        db = DB(self.tmp / "loop" / "loop.db")
        rows = db.progress_rows()
        db.close()
        self.assertIsNone(rows[-1]["measured_pct"])

    def test_resume_evaluating_rebuilds_baseline_and_catches_tampering(self):
        # Create an attempt branch with bad engine value and tampered baseline-dist.
        baseline = head_sha(self.tmp)
        aid = "2026-12-19-tampered-resume"
        branch = f"attempt/{aid}"
        git(self.tmp, "checkout", "-b", branch)
        (self.tmp / "engine" / "value").write_text("5.0")
        git(self.tmp, "add", "engine/value")
        git(self.tmp, "commit", "-m", "bad engine")
        # Plant a tampered baseline-dist claiming baseline is 5.0!
        bdist = self.tmp / "loop" / ".baseline-dist"
        bdist.mkdir(parents=True, exist_ok=True)
        (bdist / "ioquake3.wasm").write_text("5.0")
        (bdist / "baseline-commit").write_text(baseline)

        db = DB(self.tmp / "loop" / "loop.db")
        run_id = db.start_run("custom", baseline)
        db.create_attempt(aid, run_id, branch, baseline, "custom")
        for st in (State.BRANCHED, State.AGENT_RUNNING, State.AGENT_DONE,
                   State.COMMITTING, State.EVALUATING):
            db.transition(aid, st)
        db.close()

        cfg = self.cfg()
        cfg["evaluation"].update(build=True, seeded_compare=True)
        res = runner.resume(attempt_id=aid, cfg=cfg)
        self.assertEqual(res["outcome"], "eval_failed")
        db = DB(self.tmp / "loop" / "loop.db")
        steps = {e["step"]: e["status"]
                 for e in db.attempt_detail(aid)["evaluations"]}
        db.close()
        self.assertEqual(steps["seeded-compare"], "fail")


class AccountingTest(unittest.TestCase):
    """tools/profile.py account(), on synthetic counters."""

    WEIGHTS = {"VM_Call": 600, "R_Draw": 100}
    NAMES = ["VM_Call", "VM_CallInterpreted", "R_Draw", "q.c:Inlined"]
    CALLS = {"VM_Call": (5, 5), "VM_CallInterpreted": (5, 1000),
             "R_Draw": (10, 40), "q.c:Inlined": (99, 99)}

    @classmethod
    def setUpClass(cls):
        spec = importlib.util.spec_from_file_location(
            "q3_profile", REAL_LOOP.parent / "tools" / "profile.py")
        cls.prof = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(cls.prof)

    def account(self, calls=None, weights=None, baseline=None):
        calls = calls or self.CALLS
        counts = {self.prof.name_hash(n): c for n, c in calls.items()}
        return self.prof.account(counts, [*self.NAMES, *calls],
                                 weights or self.WEIGHTS, baseline)

    def baseline(self):
        rep = self.account()
        return {"weights": self.WEIGHTS, "inlined": ["Inlined"],
                "dispatch_weights": rep["dispatch_weights"]}

    def test_interpreter_counted_per_dispatch(self):
        rep = self.account()
        # 5*600 + 10*100 + 1000 dispatches * (600/60)
        self.assertEqual(rep["legacy_executed_instructions"], 14000)
        self.assertEqual(rep["inlined_calls"], 99)
        self.assertEqual(
            self.account(baseline=self.baseline())
            ["legacy_executed_instructions"], 14000)

    def test_codegen_changes_do_not_move_progress(self):
        rep = self.account(weights={"VM_Call": 900, "R_Draw": 50,
                                    "Inlined": 70},
                           baseline=self.baseline())
        self.assertEqual(rep["legacy_executed_instructions"], 14000)

    def test_vm_replacement_registers(self):
        calls = {k: v for k, v in self.CALLS.items()
                 if k != "VM_CallInterpreted"}
        calls["idt3_rs_vm_run"] = (5, 1000)
        calls["idt3_shim_vm_call"] = (5, 5)
        rep = self.account(calls, {**self.WEIGHTS, "idt3_rs_vm_run": 300,
                                   "idt3_shim_vm_call": 20},
                           self.baseline())
        self.assertEqual(rep["legacy_executed_instructions"], 4000)
        self.assertEqual(rep["ours_executed_instructions"], 5000)
        self.assertEqual(rep["shim_executed_instructions"], 100)

    def test_renamed_c_is_still_legacy(self):
        calls = {**self.CALLS, "R_Draw2": self.CALLS["R_Draw"]}
        del calls["R_Draw"]
        rep = self.account(calls, {"VM_Call": 600, "R_Draw2": 100},
                           self.baseline())
        self.assertEqual(rep["legacy_executed_instructions"], 14000)
        self.assertEqual(rep["unfrozen_legacy_functions"], ["R_Draw2"])

    def test_uninstrumented_rust_is_an_error(self):
        with self.assertRaises(SystemExit):
            self.account(weights={**self.WEIGHTS, "idt3_rs_fs_read": 50},
                         baseline=self.baseline())

    def test_old_baseline_leaves_interpreter_out(self):
        rep = self.account(baseline={"weights": self.WEIGHTS})
        self.assertEqual(rep["legacy_executed_instructions"], 4000)
        self.assertFalse(rep["interpreter_counted"])

    def test_lost_counters_are_an_error(self):
        # A C function that still runs but is no longer counted would
        # read as eliminated.
        base = {**self.baseline(), "instrumented": self.NAMES}

        def account(instrumented, weights):
            h = self.prof.name_hash
            counts = {h(n): self.CALLS[n] for n in instrumented
                      if n in self.CALLS}
            return self.prof.account(counts, instrumented, weights, base)

        account(self.NAMES, self.WEIGHTS)
        without = [n for n in self.NAMES if n != "R_Draw"]
        with self.assertRaisesRegex(SystemExit, "R_Draw"):
            account(without, self.WEIGHTS)
        # No longer linked: that is real progress.
        rep = account(without, {"VM_Call": 600})
        self.assertEqual(rep["legacy_executed_instructions"], 13000)

    def test_lost_counters_with_shared_static_names(self):
        base = {"instrumented": ["a.c:run", "a.c:init", "b.c:run"]}
        lost = self.prof.lost_counters
        both = {"run": 5, "run_12": 5, "init": 5}
        self.assertEqual(lost(base, base["instrumented"], both), [])
        self.assertEqual(lost(base, ["a.c:init", "b.c:run"], both),
                         ["a.c:run"])
        self.assertEqual(lost(base, ["b.c:run"], both),
                         ["a.c:init", "a.c:run"])
        # a.c was replaced; the remaining body is b.c's.
        self.assertEqual(lost(base, ["b.c:run"], {"run": 5}), [])
        # One body, but a.c is still built: do not guess.
        self.assertEqual(lost(base, ["a.c:init", "b.c:run"],
                              {"run": 5, "init": 5}), ["a.c:run"])

    def test_harness_jpeg_is_not_engine_cost(self):
        calls = {**self.CALLS, "jchuff.c:emit_bits_s": (50, 50)}
        weights = {**self.WEIGHTS, "emit_bits_s": 10}
        rep = self.account(calls, weights)
        self.assertEqual(rep["legacy_executed_instructions"], 14000)
        self.assertEqual(rep["harness_executed_instructions"], 500)
        self.assertEqual(rep["harness_functions"], ["jchuff.c:emit_bits_s"])
        self.assertNotIn("jchuff.c:emit_bits_s",
                         [t["name"] for t in rep["top"]])
        # A baseline that charged it must be compared like for like.
        old = {**self.baseline(), "weights": weights}
        self.assertEqual(self.account(calls, weights, old)
                         ["legacy_executed_instructions"], 14500)
        # Texture loading is engine work and stays charged.
        for name in ("jdhuff.c:decode_mcu", "jpeg_idct_islow",
                     "jpeg_read_header", "jmemmgr.c:alloc_small",
                     "jpeg_alloc_quant_table", "R_LoadJPG",
                     "huffman.c:increment", "jpeg_destroy"):
            self.assertIsNone(self.prof.HARNESS.match(name), name)

    def test_misread_dump_is_rejected(self):
        # A wrong record stride gives repeatable counts for the wrong
        # functions: that is how the first frozen baseline went bad.
        h = self.prof.name_hash
        good = {h("Com_Frame"): (9, 9), h("R_Draw"): (1, 1)}
        names = ["Com_Frame", "R_Draw"]
        self.prof.check_dump(good, 0, names, {})
        for counts, remainder in (
                ({h("R_Draw"): (1, 1)}, 0),            # frame loop missing
                ({**good, "00000000deadbeef": (1, 1)}, 0),
                (good, 8), (good, None)):              # None: old hook
            with self.assertRaises(SystemExit):
                self.prof.check_dump(counts, remainder, names, {})

    def test_origin(self):
        for name, want in (
                ("_RNvCs1_4idt34step", "ours"),
                ("_ZN4idt34step17h0123456789abcdefE", "ours"),
                ("_ZNSt3__26vectorE", "legacy"),
                ("R_Draw", "legacy"), ("idt3_shim_x", "shim")):
            self.assertEqual(self.prof.origin_of(name), want, name)


class ProgressTest(unittest.TestCase):
    def test_proxy_and_measured(self):
        from loop.progress import measure, write_chart
        tmp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp, ignore_errors=True)
        (tmp / "engine" / "code").mkdir(parents=True)
        (tmp / "engine" / "code" / "a.c").write_text(
            "int a;\n// idtech3-wasm: patch\nint b;\nint c;\n")
        (tmp / "rust").mkdir()
        (tmp / "rust" / "lib.rs").write_text("fn x() {}\n")
        m = measure(tmp)
        self.assertIsNone(m["measured_pct"])  # not instrumented, no fake
        self.assertEqual(m["method"], "proxy-only")
        self.assertGreater(m["proxy_pct"], 0)
        # Instrumented build emits coverage: QVM excluded from denom.
        (tmp / "harness" / "out").mkdir(parents=True)
        # Legacy CPU halved vs fixed baseline = 50% progress, even
        # though ours is slow (total 130 vs baseline 100).
        (tmp / "harness" / "out" / "coverage.json").write_text(json.dumps(
            {"legacy_cpu_ms": 50, "ours_cpu_ms": 70, "shim_cpu_ms": 10,
             "baseline_legacy_cpu_ms": 100, "baseline_total_cpu_ms": 100,
             "qvm_cpu_ms_excluded": 9999}))
        m = measure(tmp)
        self.assertEqual(m["measured_pct"], 50.0)
        self.assertEqual(m["perf_ratio"], 1.3)  # slowness visible here
        self.assertAlmostEqual(m["ours_share_pct"], 53.846, places=2)
        rows = [{"attempt_id": "a1", "recorded_at": "t",
                 "proxy_pct": m["proxy_pct"], "measured_pct": 50.0}]
        write_chart(rows, tmp / "p.csv", tmp / "p.svg")
        self.assertIn("50.0", (tmp / "p.csv").read_text())
        self.assertIn("<svg", (tmp / "p.svg").read_text())


class RegistryTest(unittest.TestCase):
    """The real loop/config.json."""

    def setUp(self):
        self.cfg = json.loads((REAL_LOOP / "config.json").read_text())

    def resolve(self, name, model=None):
        return runner.resolve_agent(self.cfg, name, model)

    def command(self, name, model=None, prompt="PROMPT"):
        return runner.agent_command(self.resolve(name, model), prompt,
                                    Path("/p.md"))

    def test_registry(self):
        for name, want in {
                "claude-opus": ("claude", "anthropic", "opus", "default"),
                "neon-xhigh": ("agy", "google", "gemini-4-neon-xhigh",
                               "xhigh"),
                "neon-high": ("agy", "google", "gemini-4-neon-high", "high"),
                "helium-xhigh": ("agy", "google", "gemini-helium-xhigh",
                                 "xhigh"),
                "helium-high": ("agy", "google", "gemini-helium-high",
                                "high")}.items():
            spec = self.resolve(name)
            self.assertEqual((spec["harness"], spec["provider"],
                              spec["model"], spec["effort"]), want)
            cmd = self.command(name)
            self.assertEqual(cmd[cmd.index("--model") + 1], want[2])
            self.assertEqual(cmd[cmd.index("--output-format") + 1], "json")
            self.assertEqual(cmd[cmd.index("-p") + 1], "PROMPT")

    def test_modes_preserved(self):
        cmd = self.command("claude-opus")
        self.assertEqual(cmd[cmd.index("--permission-mode") + 1],
                         "acceptEdits")
        self.assertIn("Bash,Edit,Write,Read,Glob,Grep", cmd)
        self.assertTrue(cmd[cmd.index("--add-dir") + 1].endswith(
            "/workspace/tools/architecture-proposals"))
        cmd = self.command("neon-high")
        self.assertEqual(cmd[cmd.index("--mode") + 1], "accept-edits")
        # Headless agy auto-denies shell without an allow-rule; the
        # first Neon run nooped on denied Bash (2026-12-19).
        self.assertIn("command(*)",
                      cmd[cmd.index("--settings") + 1])
        self.assertIn("--print-timeout", cmd)

    def test_aliases(self):
        self.assertEqual(self.resolve("agy"), self.resolve("neon-xhigh"))
        self.assertEqual(self.resolve("claude"), self.resolve("claude-opus"))
        self.cfg["agents"].update(a={"alias": "b"}, b={"alias": "a"})
        with self.assertRaises(SystemExit):
            self.resolve("a")

    def test_model_override(self):
        spec = self.resolve("agy", "gemini-4-carbon-low")
        self.assertEqual((spec["model"], spec["effort"], spec["provider"]),
                         ("gemini-4-carbon-low", "low", "google"))
        self.assertIn("gemini-4-carbon-low",
                      self.command("agy", "gemini-4-carbon-low"))
        self.assertNotIn("gemini-4-neon-xhigh",
                         self.command("agy", "gemini-4-carbon-low"))
        spec = self.resolve("agy", "claude-opus-5-5-high")
        self.assertEqual((spec["provider"], spec["harness"],
                          spec["effort"]), ("anthropic", "agy", "high"))
        self.assertEqual(self.resolve("claude", "sonnet")["effort"],
                         "default")

    def test_rejected(self):
        for name, model in (("nope", None), ("custom", None),
                            ("dry-run", "opus")):
            with self.assertRaises(SystemExit):
                self.resolve(name, model)

    def test_placeholders_in_prompt_are_left_alone(self):
        self.assertIn("{model} {home}",
                      self.command("agy", prompt="{model} {home}"))

    def test_fallback_bin(self):
        self.cfg["harnesses"]["agy"]["command"][0] = "/nonexistent/agy"
        self.assertEqual(self.command("agy")[0], "agy")


CLAUDE_JSON = {
    "type": "result", "subtype": "success", "is_error": False,
    "duration_ms": 61000, "num_turns": 7, "result": "Did the work.",
    "session_id": "s", "total_cost_usd": 1.25,
    "usage": {"input_tokens": 100, "cache_creation_input_tokens": 2000,
              "cache_read_input_tokens": 30000, "output_tokens": 400,
              "service_tier": "standard"},
    "modelUsage": {"claude-opus-x": {"costUSD": 1.25}}}
# Keys as printed by agy 1.6.1 for a local slash command.
AGY_JSON = {
    "conversation_id": "c", "status": "SUCCESS", "response": "Done.\nOk.",
    "duration_seconds": 12.5, "num_turns": 3,
    "usage": {"input_tokens": 1000000, "output_tokens": 50000,
              "thinking_tokens": 50000, "cache_read_tokens": 400000,
              "total_tokens": 1100000},
    "new_field": {"x": 1}}
PRICES = {"models": {"m": {"input": 1.0, "output": 10.0, "cache_read": 0.1,
                           "source": "test", "date": "2026-01-01"}}}


class UsageTest(unittest.TestCase):
    def tokens(self, parsed):
        return tuple(parsed[k] for k in usage.TOKEN_FIELDS)

    def test_claude(self):
        p = usage.parse("claude", json.dumps(CLAUDE_JSON))
        self.assertEqual(p["text"], "Did the work.")
        self.assertEqual(self.tokens(p), (100, 400, 30000, 2000))
        f = usage.attempt_fields(p, "opus", PRICES)
        self.assertEqual((f["cost_usd"], f["cost_source"]),
                         (1.25, "provider"))
        raw = json.loads(f["usage_json"])
        self.assertEqual(raw["usage"], CLAUDE_JSON["usage"])
        self.assertIn("modelUsage", raw)
        self.assertNotIn("result", raw)

    def test_agy(self):
        p = usage.parse("agy", json.dumps(AGY_JSON, indent=2))
        self.assertEqual(p["text"], "Done.\nOk.")
        self.assertEqual(self.tokens(p), (600000, 100000, 400000, None))
        self.assertEqual(p["raw"]["new_field"], {"x": 1})
        f = usage.attempt_fields(p, "m-xhigh", PRICES)  # suffix stripped
        self.assertAlmostEqual(f["cost_usd"], 0.6 + 1.0 + 0.04)
        self.assertEqual(f["cost_source"], "estimated")

    def test_agy_total_decides_what_is_included(self):
        u = {"input_tokens": 100, "output_tokens": 50,
             "thinking_tokens": 20, "cache_read_tokens": 30}
        for total, want in ((170, (70, 70)), (150, (70, 50)),
                            (200, (100, 70)), (180, (100, 50)),
                            (None, (70, 70)), (999, (70, 70))):
            p = usage.parse("agy", json.dumps(
                {"response": "", "usage": {**u, "total_tokens": total}}))
            self.assertEqual((p["input_tokens"], p["output_tokens"]), want,
                             total)

    def test_noise_around_json(self):
        for text in ("warning\n" + json.dumps(CLAUDE_JSON) + "\nbye\n",
                     "warning\n" + json.dumps(CLAUDE_JSON, indent=2) + "\n",
                     json.dumps([{"type": "system"}, CLAUDE_JSON])):
            self.assertEqual(usage.parse("claude", text)["cost_usd"], 1.25)

    def test_missing_or_garbage(self):
        for harness in ("claude", "agy"):
            for text in ("", "plain text", "{truncated", "[]", "null", "3",
                         "{}", "[" * 100000):
                p = usage.parse(harness, text)
                self.assertEqual(set(p.values()), {None}, text[:20])
            for u in (None, "x", [1], {}, {"input_tokens": "many",
                      "output_tokens": -5, "total_tokens": True,
                      "thinking_tokens": float("nan"),
                      "cache_read_tokens": 10 ** 40}):
                p = usage.parse(harness, json.dumps(
                    {"usage": u, "total_cost_usd": "free"}))
                self.assertEqual(self.tokens(p), (None,) * 4)
                f = usage.attempt_fields(p, "m", PRICES)
                self.assertIsNone(f["cost_usd"])
                self.assertIsNone(f["cost_source"])
                self.assertIsNotNone(f["usage_json"])

    def test_estimate_needs_every_price(self):
        t = {"input_tokens": 1, "output_tokens": 1, "cache_write_tokens": 5}
        self.assertEqual(usage.estimate(t, "m", PRICES), (None, None))
        self.assertEqual(usage.estimate(t, "other", PRICES), (None, None))
        self.assertEqual(usage.estimate(t, None, None), (None, None))

    def test_configured_prices_are_labeled(self):
        cfg = json.loads((REAL_LOOP / "config.json").read_text())
        for name, p in cfg["prices"]["models"].items():
            self.assertTrue({"source", "date"} <= p.keys(), name)
            self.assertEqual(p["source"] == "TODO verify",
                             p.get("placeholder", False), name)
        _, source = usage.estimate({"input_tokens": 1, "output_tokens": 1},
                                   "gemini-4-neon-xhigh", cfg["prices"])
        neon = cfg["prices"]["models"]["gemini-4-neon"]
        self.assertEqual(source, "estimated-placeholder"
                         if neon.get("placeholder") else "estimated")


class RecordingTest(TempRepo):
    """Stub CLIs through the full loop."""

    def run_stub(self, harness, stdout, model=None, task=None, code=0):
        script = (f"import sys; print({stdout!r}); "
                  f"print('warned', file=sys.stderr); sys.exit({code})")
        cfg = self.cfg()
        cfg["harnesses"] = {harness: {
            "output_format": "json",
            "command": [sys.executable, "-c", script, "{model}"]}}
        cfg["agents"]["stub"] = {"harness": harness, "provider": "p",
                                 "model": "m-high", "effort": "high"}
        cfg["prices"] = PRICES
        result = runner.run_once(agent="stub", cfg=cfg, model=model,
                                 task_hint=task)
        db = DB(self.tmp / "loop" / "loop.db")
        self.addCleanup(db.close)
        return result, db.attempt_detail(result["attempt_id"])["attempt"], db

    def summary(self, result):
        return git(self.tmp, "show", f"{result['branch']}:loop/attempts/"
                   f"{result['attempt_id']}.md").stdout

    def test_claude_run_is_recorded(self):
        result, row, _ = self.run_stub("claude", json.dumps(CLAUDE_JSON))
        self.assertEqual(
            [row[k] for k in ("agent", "harness", "provider", "model",
                              "effort", "cost_usd", "cost_source",
                              "session_id")],
            ["stub", "claude", "p", "m-high", "high", 1.25, "provider", "s"])
        self.assertGreater(row["agent_duration_s"], 0)
        text = self.summary(result)
        for part in ("model: m-high; effort: high", "$1.2500",
                     "reported by CLI", "not billed", "Session: `s`"):
            self.assertIn(part, text)
        log = (self.tmp / "loop" / "logs" /
               f"{result['attempt_id']}-agent.log").read_text()
        self.assertTrue(log.startswith("Did the work."))
        self.assertIn("warned", log)

    def test_agy_run_with_override_is_estimated(self):
        result, row, _ = self.run_stub("agy", json.dumps(AGY_JSON),
                                       model="m-low")
        self.assertEqual((row["model"], row["effort"], row["session_id"]),
                         ("m-low", "low", "c"))
        self.assertEqual(row["cost_source"], "estimated")
        text = self.summary(result)
        self.assertIn("ESTIMATED", text)
        self.assertIn("Session: `c`", text)

    def test_garbage_output_does_not_break_the_attempt(self):
        result, row, _ = self.run_stub("claude", "boom", code=3)
        self.assertEqual(result["outcome"], "noop")
        self.assertEqual(row["agent_exit"], 3)
        self.assertIsNone(row["cost_usd"])
        self.assertIsNone(row["usage_json"])
        self.assertIsNone(row["session_id"])
        self.assertIn("cost unknown", self.summary(result))
        self.assertIn("boom", (self.tmp / "loop" / "logs" / (
            result["attempt_id"] + "-agent.log")).read_text())

    def test_same_task_twice_and_rollup(self):
        a, _, _ = self.run_stub("claude", json.dumps(CLAUDE_JSON), task="t")
        b, _, _ = self.run_stub("claude", "garbage", task="t")
        c, _, db = self.run_stub("agy", json.dumps(AGY_JSON), task="t")
        self.assertEqual(len({r["attempt_id"] for r in (a, b, c)}), 3)
        runner.run_once(agent="dry-run", cfg=self.cfg())  # not counted
        agy, claude, total = usage.rollup_lines(db.cost_rollup())[1:]
        self.assertIn("claude/p/m-high: $1.2500", claude)
        self.assertIn("known for 1/2 attempts", claude)
        self.assertIn("agy/p/m-high: $1.6400", agy)
        self.assertIn("project total: $2.8900", total)
        self.assertIn("$1.6400 ESTIMATED", total)
        self.assertIn("$1.2500 reported by CLI", total)
        self.assertIn("known for 2/3 attempts", total)


class MigrationTest(unittest.TestCase):
    def test_old_db_gains_null_columns(self):
        tmp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp, ignore_errors=True)
        conn = sqlite3.connect(tmp / "loop.db")
        conn.executescript("""
            CREATE TABLE runs (id INTEGER PRIMARY KEY,
                started_at TEXT NOT NULL, finished_at TEXT,
                agent TEXT NOT NULL, baseline_sha TEXT, outcome TEXT);
            CREATE TABLE attempts (id TEXT PRIMARY KEY,
                run_id INTEGER NOT NULL REFERENCES runs(id),
                branch TEXT NOT NULL, state TEXT NOT NULL,
                baseline_sha TEXT, head_sha TEXT, agent TEXT NOT NULL,
                agent_exit INTEGER, task_title TEXT, behavior TEXT,
                substantive INTEGER, created_at TEXT NOT NULL,
                finished_at TEXT);
            INSERT INTO runs VALUES (1, 't', 't', 'claude', 's', 'merged');
            INSERT INTO attempts VALUES ('old', 1, 'b', 'merged', 's', 's',
                'claude', 0, 'title', NULL, 1, 't', 't');""")
        conn.close()
        for _ in range(2):  # idempotent
            db = DB(tmp / "loop.db")
            row = db.history()[0]
            self.assertEqual(row["task_title"], "title")
            self.assertIsNone(row["model"])
            self.assertIsNone(row["session_id"])
            self.assertEqual(usage.describe_model(row), "model not recorded")
            self.assertEqual(usage.describe_cost(row), "cost unknown")
            self.assertIn("no attempts", usage.rollup_lines(
                db.cost_rollup())[-1])
            db.close()

    def test_pre_session_id_db_migrates_preserving_rows(self):
        tmp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp, ignore_errors=True)
        conn = sqlite3.connect(tmp / "loop.db")
        conn.executescript("""
            CREATE TABLE runs (id INTEGER PRIMARY KEY,
                started_at TEXT NOT NULL, finished_at TEXT,
                agent TEXT NOT NULL, baseline_sha TEXT, outcome TEXT);
            CREATE TABLE attempts (id TEXT PRIMARY KEY,
                run_id INTEGER NOT NULL REFERENCES runs(id),
                branch TEXT NOT NULL, state TEXT NOT NULL,
                baseline_sha TEXT, head_sha TEXT, agent TEXT NOT NULL,
                agent_exit INTEGER, task_title TEXT, behavior TEXT,
                substantive INTEGER, created_at TEXT NOT NULL,
                finished_at TEXT, harness TEXT, provider TEXT,
                model TEXT, effort TEXT, agent_duration_s REAL,
                input_tokens INTEGER, output_tokens INTEGER,
                cache_read_tokens INTEGER, cache_write_tokens INTEGER,
                cost_usd REAL, cost_source TEXT, usage_json TEXT);
            INSERT INTO runs VALUES (1, 't', 't', 'neon-xhigh', 's', 'merged');
            INSERT INTO attempts VALUES ('prev', 1, 'attempt/prev', 'merged',
                's', 's', 'neon-xhigh', 0, 'kept-title', 'vm', 1, 't', 't',
                'agy', 'google', 'gemini-4-neon-xhigh', 'xhigh', 10.0,
                100, 50, 0, NULL, 0.01, 'estimated',
                '{"conversation_id":"old-conv"}');""")
        conn.close()
        for _ in range(2):
            db = DB(tmp / "loop.db")
            row = db.attempt_detail("prev")["attempt"]
            self.assertEqual(row["task_title"], "kept-title")
            self.assertEqual(row["model"], "gemini-4-neon-xhigh")
            self.assertIsNone(row["session_id"])
            db.close()


class SessionIdTest(unittest.TestCase):
    def test_claude_session_id_parsing(self):
        p = usage.parse("claude", json.dumps(CLAUDE_JSON))
        self.assertEqual(p["session_id"], "s")
        self.assertEqual(usage.attempt_fields(p, "opus", PRICES)["session_id"],
                         "s")
        # Partial init-only JSON object (e.g. killed mid-stream).
        partial = json.dumps({"type": "system", "subtype": "init",
                              "session_id": "sess-mid-42"})
        self.assertEqual(usage.parse("claude", partial)["session_id"],
                         "sess-mid-42")
        # Verbose list without final result message.
        vlist = json.dumps([{"type": "system", "session_id": "sess-list-7"}])
        self.assertEqual(usage.parse("claude", vlist)["session_id"],
                         "sess-list-7")
        # Invalid types ignored.
        for bad in (None, "", "   ", 123, True, ["s"]):
            p = usage.parse("claude", json.dumps(
                {"result": "ok", "session_id": bad}))
            self.assertIsNone(p["session_id"])

    def test_agy_conversation_id_parsing(self):
        p = usage.parse("agy", json.dumps(AGY_JSON))
        self.assertEqual(p["session_id"], "c")
        self.assertEqual(usage.attempt_fields(p, "m-xhigh", PRICES)
                         ["session_id"], "c")
        # Timeout / error envelope as emitted by agy on print_timeout.
        timeout_doc = {
            "conversation_id": "87d7f02b-7e19-49fb-86bc-2c51e9f58665",
            "status": "ERROR",
            "finished_reason": "print_timeout",
        }
        p = usage.parse("agy", json.dumps(timeout_doc))
        self.assertEqual(p["session_id"],
                         "87d7f02b-7e19-49fb-86bc-2c51e9f58665")
        # Claude's key is not used for agy.
        p = usage.parse("agy", json.dumps(
            {"response": "ok", "session_id": "wrong-harness-key"}))
        self.assertIsNone(p["session_id"])

    def test_resume_command_formatting(self):
        self.assertEqual(usage.resume_command("claude", "sess-123"),
                         "claude --resume sess-123")
        self.assertEqual(
            usage.resume_command("agy", "87d7f02b-7e19-49fb-86bc-2c51e9f58665"),
            "agy --conversation 87d7f02b-7e19-49fb-86bc-2c51e9f58665")
        self.assertIsNone(usage.resume_command("claude", None))
        self.assertIsNone(usage.resume_command("agy", "   "))
        self.assertIsNone(usage.resume_command("custom", "abc"))


class ResumeCrashFixture(TempRepo):
    """Helpers to construct crashed attempts at any state-machine node."""

    PATH_TO = {
        State.CREATED: [],
        State.BRANCHED: [State.BRANCHED],
        State.AGENT_RUNNING: [State.BRANCHED, State.AGENT_RUNNING],
        State.AGENT_DONE: [State.BRANCHED, State.AGENT_RUNNING,
                           State.AGENT_DONE],
        State.AGENT_FAILED: [State.BRANCHED, State.AGENT_RUNNING,
                             State.AGENT_FAILED],
        State.COMMITTING: [State.BRANCHED, State.AGENT_RUNNING,
                           State.AGENT_DONE, State.COMMITTING],
        State.EVALUATING: [State.BRANCHED, State.AGENT_RUNNING,
                           State.AGENT_DONE, State.COMMITTING,
                           State.EVALUATING],
        State.EVAL_PASSED: [State.BRANCHED, State.AGENT_RUNNING,
                            State.AGENT_DONE, State.COMMITTING,
                            State.EVALUATING, State.EVAL_PASSED],
        State.EVAL_FAILED: [State.BRANCHED, State.AGENT_RUNNING,
                            State.AGENT_DONE, State.COMMITTING,
                            State.EVALUATING, State.EVAL_FAILED],
        State.MERGING: [State.BRANCHED, State.AGENT_RUNNING,
                        State.AGENT_DONE, State.COMMITTING,
                        State.EVALUATING, State.EVAL_PASSED, State.MERGING],
        State.MERGED: [State.BRANCHED, State.AGENT_RUNNING,
                       State.AGENT_DONE, State.COMMITTING,
                       State.EVALUATING, State.EVAL_PASSED, State.MERGING,
                       State.MERGED],
        State.KEPT_BRANCH: [State.BRANCHED, State.AGENT_RUNNING,
                            State.AGENT_DONE, State.COMMITTING,
                            State.EVALUATING, State.EVAL_FAILED,
                            State.KEPT_BRANCH],
        State.NOOP: [State.BRANCHED, State.AGENT_RUNNING, State.AGENT_DONE,
                     State.COMMITTING, State.EVALUATING, State.EVAL_PASSED,
                     State.NOOP],
        State.ABORTED: [State.ABORTED],
    }

    def dead_pid(self) -> int:
        p = subprocess.Popen([sys.executable, "-c", "pass"])
        p.wait()
        return p.pid

    def spawn_live_process(self):
        p = subprocess.Popen([sys.executable, "-c",
                              "import time; time.sleep(60)"])
        def _stop():
            p.terminate()
            try:
                p.wait(timeout=5)
            except subprocess.TimeoutExpired:
                p.kill()
                p.wait()
        self.addCleanup(_stop)
        return p

    def seed_attempt(self, target_state: State, *,
                     attempt_id="2026-12-19-crash-test",
                     agent="custom", harness=None, model=None,
                     session_id=None, create_branch=True,
                     checkout_branch=True, commit_files=None,
                     dirty_files_map=None, task=None,
                     lock_content=None):
        baseline = head_sha(self.tmp)
        branch = f"attempt/{attempt_id}"
        if create_branch:
            git(self.tmp, "checkout", "-b", branch)
            if commit_files:
                for rel, content in commit_files.items():
                    p = self.tmp / rel
                    p.parent.mkdir(parents=True, exist_ok=True)
                    p.write_text(content)
                git(self.tmp, "add", "-A")
                git(self.tmp, "commit", "-m", "agent commit")
            if dirty_files_map:
                for rel, content in dirty_files_map.items():
                    p = self.tmp / rel
                    p.parent.mkdir(parents=True, exist_ok=True)
                    p.write_text(content)
            if not checkout_branch:
                git(self.tmp, "checkout", "main")
        db = DB(self.tmp / "loop" / "loop.db")
        run_id = db.start_run(agent, baseline)
        db.create_attempt(attempt_id, run_id, branch, baseline, agent)
        updates = {}
        if harness is not None:
            updates["harness"] = harness
        if model is not None:
            updates["model"] = model
        if session_id is not None:
            updates["session_id"] = session_id
        if create_branch:
            updates["head_sha"] = git(self.tmp, "rev-parse",
                                      branch).stdout.strip()
        if updates:
            db.update_attempt(attempt_id, **updates)
        if task:
            db.record_task(attempt_id, task.get("title"),
                           task.get("behavior"), task.get("rationale"))
        for st in self.PATH_TO[target_state]:
            db.transition(attempt_id, st)
        db.close()
        if lock_content is not None:
            (self.tmp / "loop" / ".lock").write_text(lock_content)
        return attempt_id, branch, baseline

    def assert_valid_event_history(self, attempt_id: str):
        db = DB(self.tmp / "loop" / "loop.db")
        detail = db.attempt_detail(attempt_id)
        db.close()
        events = detail["events"]
        self.assertGreaterEqual(len(events), 1)
        self.assertIsNone(events[0]["from_state"])
        self.assertEqual(events[0]["to_state"], State.CREATED.value)
        for prev, cur in zip(events, events[1:]):
            self.assertEqual(cur["from_state"], prev["to_state"])
            check_transition(State(cur["from_state"]), State(cur["to_state"]))
        self.assertEqual(events[-1]["to_state"], detail["attempt"]["state"])


class LockTest(ResumeCrashFixture):
    def test_pid_alive_edge_cases(self):
        self.assertTrue(runner.pid_alive(os.getpid()))
        self.assertFalse(runner.pid_alive(self.dead_pid()))
        for bad in (0, -1, -999, 10 ** 30, True, False, "123", None):
            self.assertFalse(runner.pid_alive(bad), bad)

    def test_stale_dead_pid_lock_cleared_on_resume(self):
        dead = self.dead_pid()
        aid, _, _ = self.seed_attempt(
            State.AGENT_DONE,
            commit_files={"feature.txt": "ok\n"},
            lock_content=f"{dead}\n")
        lock = self.tmp / "loop" / ".lock"
        self.assertEqual(runner.inspect_lock(lock)["state"], "stale")
        # run_once refuses stale lock and hints resume.
        git(self.tmp, "checkout", "main")
        with self.assertRaises(SystemExit) as cm:
            runner.run_once(agent="dry-run", cfg=self.cfg())
        self.assertIn("resume", str(cm.exception))
        self.assertTrue(lock.exists())

        res = runner.resume(attempt_id=aid, cfg=self.cfg())
        self.assertEqual(res["outcome"], "merged")
        self.assertTrue(res["stale_lock_cleared"])
        self.assertFalse(lock.exists())
        self.assertTrue((self.tmp / "feature.txt").exists())

    def test_live_lock_never_cleared(self):
        proc = self.spawn_live_process()
        aid, _, _ = self.seed_attempt(
            State.AGENT_DONE,
            commit_files={"feature.txt": "ok\n"},
            lock_content=f"{proc.pid}\n")
        lock = self.tmp / "loop" / ".lock"
        self.assertEqual(runner.inspect_lock(lock)["state"], "live")
        with self.assertRaises(SystemExit) as cm:
            runner.resume(attempt_id=aid, cfg=self.cfg())
        self.assertIn(str(proc.pid), str(cm.exception))
        # Live lock MUST remain intact.
        self.assertTrue(lock.exists())
        self.assertEqual(lock.read_text().strip(), str(proc.pid))

    def test_empty_and_garbage_pid_lock_handled_cleanly(self):
        for idx, content in enumerate(("", "   \n", "not-a-pid", "-5", "0")):
            aid, _, _ = self.seed_attempt(
                State.CREATED,
                attempt_id=f"2026-12-19-corrupt-{idx}",
                create_branch=False,
                lock_content=content)
            lock = self.tmp / "loop" / ".lock"
            info = runner.inspect_lock(lock)
            self.assertEqual(info["state"], "corrupt", content)
            self.assertFalse(info["alive"], content)
            res = runner.resume(attempt_id=aid, cfg=self.cfg())
            self.assertEqual(res["outcome"], "aborted")
            self.assertTrue(res["stale_lock_cleared"])
            self.assertFalse(lock.exists())


class ResumeStateMachineTest(ResumeCrashFixture):
    def test_resume_from_created_aborts_cleanly_by_default(self):
        aid, _, _ = self.seed_attempt(
            State.CREATED, create_branch=False,
            lock_content=f"{self.dead_pid()}\n")
        res = runner.resume(cfg=self.cfg())
        self.assertEqual(res["attempt_id"], aid)
        self.assertEqual(res["outcome"], "aborted")
        self.assertEqual(current_branch(self.tmp), "main")
        self.assertFalse(is_dirty(self.tmp))
        self.assert_valid_event_history(aid)

    def test_resume_from_created_rerun_agent_idempotent_branch(self):
        # Simulate crash AFTER git checkout -b but BEFORE db.transition(BRANCHED).
        aid, branch, _ = self.seed_attempt(
            State.CREATED, create_branch=True, checkout_branch=True)
        script = ("import pathlib;"
                  "pathlib.Path('from_rerun.txt').write_text('yes\\n')")
        cfg = self.cfg(command=[sys.executable, "-c", script])
        res = runner.resume(attempt_id=aid, cfg=cfg, rerun_agent=True)
        self.assertEqual(res["outcome"], "merged")
        self.assertTrue((self.tmp / "from_rerun.txt").exists())
        self.assertEqual(current_branch(self.tmp), "main")
        self.assert_valid_event_history(aid)

    def test_resume_from_branched_aborts_and_rerun_works(self):
        aid1, _, _ = self.seed_attempt(
            State.BRANCHED, attempt_id="2026-12-19-br-abort")
        res1 = runner.resume(attempt_id=aid1, cfg=self.cfg())
        self.assertEqual(res1["outcome"], "aborted")
        self.assertEqual(current_branch(self.tmp), "main")
        self.assert_valid_event_history(aid1)

        aid2, _, _ = self.seed_attempt(
            State.BRANCHED, attempt_id="2026-12-19-br-rerun")
        script = ("import pathlib;"
                  "pathlib.Path('br_work.txt').write_text('ok\\n')")
        cfg = self.cfg(command=[sys.executable, "-c", script])
        res2 = runner.resume(attempt_id=aid2, cfg=cfg, rerun_agent=True)
        self.assertEqual(res2["outcome"], "merged")
        self.assertTrue((self.tmp / "br_work.txt").exists())
        self.assert_valid_event_history(aid2)

    def test_resume_from_agent_running_with_commit_never_reruns_agent(self):
        marker = self.tmp / "loop" / "logs" / "agent-was-rerun.txt"
        marker.parent.mkdir(parents=True, exist_ok=True)
        bad_script = f"import pathlib; pathlib.Path({str(marker)!r}).write_text('X')"
        cfg = self.cfg(command=[sys.executable, "-c", bad_script])
        aid, _, _ = self.seed_attempt(
            State.AGENT_RUNNING,
            commit_files={"work.txt": "committed before crash\n"},
            checkout_branch=False)
        # Even with rerun_agent=True, an existing commit MUST prevent re-run.
        res = runner.resume(attempt_id=aid, cfg=cfg, rerun_agent=True)
        self.assertEqual(res["outcome"], "merged")
        self.assertFalse(marker.exists(), "agent must never be re-run when commit exists")
        self.assertTrue((self.tmp / "work.txt").exists())
        self.assertEqual(current_branch(self.tmp), "main")
        self.assert_valid_event_history(aid)

    def test_resume_from_agent_running_with_dirty_work_treats_as_failed_and_evaluates(self):
        aid, _, _ = self.seed_attempt(
            State.AGENT_RUNNING,
            dirty_files_map={
                "partial.txt": "uncommitted agent work\n",
                "loop/attempts/task.json": json.dumps({
                    "title": "partial task", "behavior": "test",
                    "rationale": "r"})})
        res = runner.resume(attempt_id=aid, cfg=self.cfg())
        self.assertEqual(res["outcome"], "merged")
        self.assertTrue((self.tmp / "partial.txt").exists())
        self.assertFalse((self.tmp / "loop/attempts/task.json").exists())
        db = DB(self.tmp / "loop" / "loop.db")
        detail = db.attempt_detail(aid)
        db.close()
        states = [e["to_state"] for e in detail["events"]]
        self.assertIn(State.AGENT_FAILED.value, states)
        self.assertEqual(detail["attempt"]["task_title"], "partial task")
        self.assert_valid_event_history(aid)

    def test_resume_from_agent_running_no_work_reports_claude_session(self):
        marker = self.tmp / "loop" / "logs" / "should-not-run.txt"
        marker.parent.mkdir(parents=True, exist_ok=True)
        cfg = self.cfg(command=[sys.executable, "-c",
                                f"import pathlib; pathlib.Path({str(marker)!r}).write_text('X')"])
        aid, _, _ = self.seed_attempt(
            State.AGENT_RUNNING, agent="claude-opus", harness="claude",
            session_id="sess-claude-999")
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            res = runner.resume(attempt_id=aid, cfg=cfg)
        out = buf.getvalue()
        self.assertEqual(res["outcome"], "needs_agent_resume")
        self.assertEqual(res["session_id"], "sess-claude-999")
        self.assertEqual(res["resume_command"], "claude --resume sess-claude-999")
        self.assertIn("sess-claude-999", out)
        self.assertIn("claude --resume sess-claude-999", out)
        self.assertFalse(marker.exists())
        db = DB(self.tmp / "loop" / "loop.db")
        self.assertEqual(db.attempt_detail(aid)["attempt"]["state"],
                         State.AGENT_RUNNING.value)
        db.close()

    def test_resume_from_agent_running_no_work_harvests_agy_stdout_json(self):
        aid, _, _ = self.seed_attempt(
            State.AGENT_RUNNING, agent="neon-xhigh", harness="agy",
            session_id=None)
        raw = self.tmp / "loop" / "logs" / f"{aid}-agent.stdout.json"
        raw.parent.mkdir(parents=True, exist_ok=True)
        raw.write_text(json.dumps({
            "conversation_id": "conv-agy-777",
            "status": "ERROR",
            "finished_reason": "print_timeout",
        }))
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            res = runner.resume(attempt_id=aid, cfg=self.cfg())
        out = buf.getvalue()
        self.assertEqual(res["outcome"], "needs_agent_resume")
        self.assertEqual(res["session_id"], "conv-agy-777")
        self.assertEqual(res["resume_command"],
                         "agy --conversation conv-agy-777")
        self.assertIn("conv-agy-777", out)
        self.assertIn("agy --conversation conv-agy-777", out)
        db = DB(self.tmp / "loop" / "loop.db")
        self.assertEqual(db.attempt_detail(aid)["attempt"]["session_id"],
                         "conv-agy-777")
        db.close()

    def test_resume_from_agent_running_no_work_with_rerun_and_abort(self):
        aid1, _, _ = self.seed_attempt(
            State.AGENT_RUNNING, attempt_id="2026-12-19-ar-abort",
            dirty_files_map={"loop/attempts/task.json": '{"title":"t"}'})
        res1 = runner.resume(attempt_id=aid1, cfg=self.cfg(), abort=True)
        self.assertEqual(res1["outcome"], "aborted")
        self.assertEqual(current_branch(self.tmp), "main")
        self.assertFalse(is_dirty(self.tmp))
        self.assert_valid_event_history(aid1)

        aid2, _, _ = self.seed_attempt(
            State.AGENT_RUNNING, attempt_id="2026-12-19-ar-rerun")
        script = ("import pathlib;"
                  "pathlib.Path('rerun_ok.txt').write_text('ok\\n')")
        cfg = self.cfg(command=[sys.executable, "-c", script])
        res2 = runner.resume(attempt_id=aid2, cfg=cfg, rerun_agent=True)
        self.assertEqual(res2["outcome"], "merged")
        self.assertTrue((self.tmp / "rerun_ok.txt").exists())
        self.assert_valid_event_history(aid2)

    def test_resume_from_agent_done_idempotent_no_empty_commits(self):
        aid, branch, baseline = self.seed_attempt(
            State.AGENT_DONE,
            commit_files={"done.txt": "already committed\n"})
        before_count = int(git(self.tmp, "rev-list", "--count",
                               f"{baseline}..{branch}").stdout.strip())
        self.assertEqual(before_count, 1)
        res = runner.resume(attempt_id=aid, cfg=self.cfg())
        self.assertEqual(res["outcome"], "merged")
        # Exactly 2 commits on branch: original agent commit + summary commit.
        after_count = int(git(self.tmp, "rev-list", "--count",
                              f"{baseline}..{branch}").stdout.strip())
        self.assertEqual(after_count, 2)
        self.assertTrue((self.tmp / "done.txt").exists())
        self.assert_valid_event_history(aid)

    def test_resume_from_agent_failed_and_committing(self):
        aid1, _, _ = self.seed_attempt(
            State.AGENT_FAILED, attempt_id="2026-12-19-af",
            dirty_files_map={"af.txt": "partial\n"})
        res1 = runner.resume(attempt_id=aid1, cfg=self.cfg())
        self.assertEqual(res1["outcome"], "merged")
        self.assertTrue((self.tmp / "af.txt").exists())
        self.assert_valid_event_history(aid1)

        aid2, branch2, base2 = self.seed_attempt(
            State.COMMITTING, attempt_id="2026-12-19-com",
            commit_files={"com.txt": "already committed\n"})
        res2 = runner.resume(attempt_id=aid2, cfg=self.cfg())
        self.assertEqual(res2["outcome"], "merged")
        # No empty duplicate agent commit.
        cnt = int(git(self.tmp, "rev-list", "--count",
                      f"{base2}..{branch2}").stdout.strip())
        self.assertEqual(cnt, 2)
        self.assert_valid_event_history(aid2)

    def test_resume_from_evaluating_replaces_evals_and_dedups_progress(self):
        aid, _, _ = self.seed_attempt(
            State.EVALUATING,
            commit_files={"eval_work.txt": "good\n"},
            task={"title": "eval crash", "behavior": "b", "rationale": "r"})
        # Inject partial/stale evaluation rows and a prior progress row.
        db = DB(self.tmp / "loop" / "loop.db")
        db.record_evaluation(aid, "forbidden-paths", "pass", 0, 0.1, "old")
        db.record_evaluation(aid, "gate-integrity", "fail", 1, 0.2, "stale")
        db.record_progress(aid, {
            "measured_pct": None, "ours_share_pct": None, "perf_ratio": None,
            "proxy_pct": 0.0, "legacy_loc": 10, "ours_loc": 0, "shim_loc": 0,
            "method": "proxy-only"})
        db.close()

        res = runner.resume(attempt_id=aid, cfg=self.cfg())
        self.assertEqual(res["outcome"], "merged")
        self.assertTrue((self.tmp / "eval_work.txt").exists())

        db = DB(self.tmp / "loop" / "loop.db")
        detail = db.attempt_detail(aid)
        prog_count = db.conn.execute(
            "SELECT COUNT(*) FROM progress WHERE attempt_id=?",
            (aid,)).fetchone()[0]
        db.close()
        steps = [e["step"] for e in detail["evaluations"]]
        self.assertEqual(steps,
                         ["sanity", "gate-integrity", "checks"])
        self.assertTrue(all(e["status"] == "pass"
                            for e in detail["evaluations"]))
        self.assertEqual(prog_count, 1)
        self.assert_valid_event_history(aid)

    def test_resume_from_eval_failed_keeps_branch_idempotently(self):
        aid, branch, base = self.seed_attempt(
            State.EVAL_FAILED,
            commit_files={"evil.pk3": "bad\n"})
        res = runner.resume(attempt_id=aid, cfg=self.cfg())
        self.assertEqual(res["outcome"], "eval_failed")
        self.assertEqual(current_branch(self.tmp), "main")
        self.assertFalse((self.tmp / "evil.pk3").exists())
        show = git(self.tmp, "show",
                   f"{branch}:loop/attempts/{aid}.md").stdout
        self.assertIn("eval_failed", show)
        self.assert_valid_event_history(aid)

    def test_resume_from_eval_passed_rederives_merge_vs_noop(self):
        # Case A: substantive change present, even with DB substantive=NULL.
        aid1, _, _ = self.seed_attempt(
            State.EVAL_PASSED, attempt_id="2026-12-19-ep-merge",
            commit_files={"real.txt": "substantive\n"})
        res1 = runner.resume(attempt_id=aid1, cfg=self.cfg())
        self.assertEqual(res1["outcome"], "merged")
        self.assertTrue((self.tmp / "real.txt").exists())
        self.assert_valid_event_history(aid1)

        # Case B: no substantive change -> noop (even if DB had stale substantive=1).
        aid2, _, _ = self.seed_attempt(
            State.EVAL_PASSED, attempt_id="2026-12-19-ep-noop")
        db = DB(self.tmp / "loop" / "loop.db")
        db.update_attempt(aid2, substantive=1)
        db.close()
        res2 = runner.resume(attempt_id=aid2, cfg=self.cfg())
        self.assertEqual(res2["outcome"], "noop")
        self.assertEqual(current_branch(self.tmp), "main")
        self.assert_valid_event_history(aid2)

    def test_resume_from_merging_already_merged_never_double_merges(self):
        aid, branch, _ = self.seed_attempt(
            State.MERGING,
            commit_files={"landed.txt": "hello\n"})
        # Simulate git merge already having completed before crash.
        git(self.tmp, "checkout", "main")
        git(self.tmp, "merge", "--no-ff", branch, "-m", "prior merge")
        main_sha_before = head_sha(self.tmp)
        commit_count_before = int(
            git(self.tmp, "rev-list", "--count", "main").stdout.strip())

        res = runner.resume(attempt_id=aid, cfg=self.cfg())
        self.assertEqual(res["outcome"], "merged")
        self.assertEqual(head_sha(self.tmp), main_sha_before)
        self.assertEqual(
            int(git(self.tmp, "rev-list", "--count", "main").stdout.strip()),
            commit_count_before)
        db = DB(self.tmp / "loop" / "loop.db")
        detail = db.attempt_detail(aid)
        db.close()
        self.assertEqual(detail["attempt"]["state"], State.MERGED.value)
        self.assertIn("already merged", detail["events"][-1]["detail"])
        self.assert_valid_event_history(aid)

    def test_resume_from_merging_not_yet_merged_completes_merge(self):
        aid, branch, _ = self.seed_attempt(
            State.MERGING,
            commit_files={"pending_merge.txt": "hi\n"},
            checkout_branch=True)
        res = runner.resume(attempt_id=aid, cfg=self.cfg())
        self.assertEqual(res["outcome"], "merged")
        self.assertEqual(current_branch(self.tmp), "main")
        self.assertTrue((self.tmp / "pending_merge.txt").exists())
        self.assert_valid_event_history(aid)

    def test_resume_from_merging_in_progress_conflict_aborts_cleanly(self):
        aid, branch, _ = self.seed_attempt(
            State.MERGING,
            commit_files={"README.md": "branch edit\n"},
            checkout_branch=False)
        # Create conflicting commit on main and start merge leaving MERGE_HEAD.
        (self.tmp / "README.md").write_text("main edit\n")
        git(self.tmp, "add", "README.md")
        git(self.tmp, "commit", "-m", "conflicting main edit")
        m = git(self.tmp, "merge", "--no-ff", branch, check=False)
        self.assertNotEqual(m.returncode, 0)
        self.assertTrue(merge_in_progress(self.tmp))

        res = runner.resume(attempt_id=aid, cfg=self.cfg())
        self.assertEqual(res["outcome"], "merge_conflict")
        self.assertFalse(merge_in_progress(self.tmp))
        self.assertFalse(is_dirty(self.tmp))
        self.assertEqual(current_branch(self.tmp), "main")
        self.assertEqual((self.tmp / "README.md").read_text(), "main edit\n")
        self.assert_valid_event_history(aid)

    def test_resume_from_merging_in_progress_clean_completes_merge(self):
        aid, branch, _ = self.seed_attempt(
            State.MERGING,
            commit_files={"clean_merge.txt": "ok\n"},
            checkout_branch=False)
        # Simulate SIGKILL mid-merge: MERGE_HEAD present with staged changes.
        git(self.tmp, "merge", "--no-ff", "--no-commit", branch)
        self.assertTrue(merge_in_progress(self.tmp))

        res = runner.resume(attempt_id=aid, cfg=self.cfg())
        self.assertEqual(res["outcome"], "merged")
        self.assertFalse(merge_in_progress(self.tmp))
        self.assertFalse(is_dirty(self.tmp))
        self.assertTrue((self.tmp / "clean_merge.txt").exists())
        self.assert_valid_event_history(aid)

    def test_resume_terminal_states_are_noop(self):
        for st in (State.MERGED, State.KEPT_BRANCH, State.NOOP, State.ABORTED):
            aid, _, _ = self.seed_attempt(
                st, attempt_id=f"2026-12-19-term-{st.value}",
                create_branch=(st != State.ABORTED),
                checkout_branch=False)
            db = DB(self.tmp / "loop" / "loop.db")
            events_before = len(db.attempt_detail(aid)["events"])
            db.close()
            sha_before = head_sha(self.tmp)

            res = runner.resume(attempt_id=aid, cfg=self.cfg())
            self.assertEqual(res["outcome"], "already_terminal")
            self.assertEqual(res["state"], st.value)
            self.assertEqual(head_sha(self.tmp), sha_before)
            db = DB(self.tmp / "loop" / "loop.db")
            self.assertEqual(len(db.attempt_detail(aid)["events"]),
                             events_before)
            db.close()

        # Calling resume without --attempt when all attempts are terminal.
        res = runner.resume(cfg=self.cfg())
        self.assertEqual(res["outcome"], "nothing_to_do")

    def test_cli_status_hints_and_cli_resume(self):
        (self.tmp / "loop" / "config.json").write_text(json.dumps(self.cfg()))
        git(self.tmp, "add", "loop/config.json")
        git(self.tmp, "commit", "-m", "add loop config")
        # Seed a manual-evaluate row (must NOT trigger interrupted hint).
        self.seed_attempt(
            State.EVALUATING, attempt_id="manual-attempt-x",
            agent="manual", create_branch=False)
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = cli.main(["status"])
        self.assertEqual(rc, 0)
        self.assertNotIn("python3 -m loop resume", buf.getvalue())

        # Now seed an interrupted attempt with a dead lock.
        aid, _, _ = self.seed_attempt(
            State.AGENT_DONE, attempt_id="2026-12-19-cli-test",
            commit_files={"cli_feat.txt": "via cli\n"},
            lock_content=f"{self.dead_pid()}\n")
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = cli.main(["status"])
        self.assertEqual(rc, 0)
        status_out = buf.getvalue()
        self.assertIn("interrupted attempt", status_out)
        self.assertIn(aid, status_out)
        self.assertIn("python3 -m loop resume", status_out)

        # With a live lock, status reports active run instead of interrupted.
        proc = self.spawn_live_process()
        (self.tmp / "loop" / ".lock").write_text(f"{proc.pid}\n")
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = cli.main(["status"])
        self.assertEqual(rc, 0)
        self.assertIn("active run in progress", buf.getvalue())
        self.assertNotIn("interrupted attempt", buf.getvalue())

        # Put dead PID back and run CLI resume --attempt <aid> --no-push.
        (self.tmp / "loop" / ".lock").write_text(f"{self.dead_pid()}\n")
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = cli.main(["resume", "--attempt", aid, "--no-push"])
        self.assertEqual(rc, 0)
        self.assertTrue((self.tmp / "cli_feat.txt").exists())

        # Running CLI resume again finds nothing to do and exits 0.
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = cli.main(["resume"])
        self.assertEqual(rc, 0)
        self.assertIn("nothing_to_do", buf.getvalue())


class LimitsTest(ResumeCrashFixture):
    """Cost caps and failure budget in front of run-once."""

    FAIL = "import pathlib; pathlib.Path('evil.pk3').write_bytes(b'x')"
    PASS = ("import pathlib, uuid; "
            "pathlib.Path('ok.txt').write_text(uuid.uuid4().hex)")

    def config(self, cost=None, script="pass", **lim):
        """Stub CLI that runs `script` and reports `cost`."""
        doc = json.dumps({**CLAUDE_JSON, "total_cost_usd": cost})
        cfg = self.cfg()
        cfg["harnesses"] = {"claude": {
            "output_format": "json",
            "command": [sys.executable, "-c",
                        f"{script}\nprint({doc!r})"]}}
        cfg["agents"]["stub"] = {"harness": "claude"}
        if lim:
            cfg["limits"] = lim
        return cfg

    def run_stub(self, task=None, override=False, agent="stub", **kw):
        with contextlib.redirect_stdout(io.StringIO()) as out:
            result = runner.run_once(agent=agent, task_hint=task,
                                     cfg=self.config(**kw),
                                     override_limits=override)
        self.out = out.getvalue()
        return result

    def query(self, fn):
        db = DB(self.tmp / "loop" / "loop.db")
        try:
            return fn(db)
        finally:
            db.close()

    def row(self, result):
        return self.query(lambda db: db.attempt_detail(
            result["attempt_id"])["attempt"])

    def summary(self, result):
        return git(self.tmp, "show", f"{result['branch']}:loop/attempts/"
                   f"{result['attempt_id']}.md").stdout

    def assert_blocked(self, why, **kw):
        """Refused, and nothing was created or left locked."""
        snapshot = lambda: (git(self.tmp, "branch").stdout, self.query(
            lambda db: [tuple(r) for r in db.history(99)]))
        before = snapshot()
        with self.assertRaises(SystemExit) as caught:
            self.run_stub(**kw)
        self.assertIn(why, str(caught.exception.code))
        self.assertIn("--override-limits", str(caught.exception.code))
        self.assertEqual(snapshot(), before)
        self.assertFalse((self.tmp / "loop" / ".lock").exists())

    def set_attempt(self, result, **fields):
        self.query(lambda db: db.update_attempt(result["attempt_id"],
                                                **fields))

    def test_daily_cap_blocks_at_the_cap(self):
        lim = {"per_day_cost_usd": 5}
        first = self.run_stub(cost=2.5, **lim)
        self.run_stub(cost=2.5, **lim)
        self.assert_blocked("daily cap: $5.00", **lim)
        self.run_stub(agent="dry-run", **lim)  # costs nothing
        # Yesterday's spend does not count.
        self.set_attempt(first, created_at="2000-01-01T23:59:59+00:00")
        self.run_stub(cost=0, **lim)

    def test_low_headroom_warns_but_runs(self):
        lim = {"per_day_cost_usd": 5, "per_attempt_cost_usd": 4}
        self.run_stub(cost=2, **lim)
        self.assertNotIn("headroom", self.out)
        self.run_stub(cost=2, **lim)
        self.assertIn("$3.00 headroom", self.out)

    def test_failure_budget_blocks_only_that_task(self):
        for _ in range(3):
            result = self.run_stub(task="Port the mixer", script=self.FAIL)
            self.assertEqual(result["outcome"], "admission_rejected")
        self.assert_blocked("failure budget: 3", task="port the  MIXER!")
        self.run_stub(task="Port the codec")
        self.run_stub()  # the agent picks
        # Same 40-character attempt slug, different task.
        self.assertIsNotNone(limits.task_key("x" * 50))
        self.assertNotEqual(limits.task_key("x" * 50),
                            limits.task_key("x" * 51))

    def test_merge_resets_failures_and_noop_does_not(self):
        lim = {"max_consecutive_failures": 2}
        self.run_stub(task="t", script=self.FAIL, **lim)
        self.assertEqual(self.run_stub(task="t", script=self.PASS, **lim)
                         ["outcome"], "merged")
        self.run_stub(task="t", script=self.FAIL, **lim)
        self.assertEqual(self.run_stub(task="t", **lim)["outcome"], "noop")
        self.run_stub(task="t", script=self.FAIL, **lim)
        self.assert_blocked("failure budget: 2", task="t", **lim)
        # A merge under override reopens the task.
        self.run_stub(task="t", script=self.PASS, override=True, **lim)
        self.run_stub(task="t", **lim)

    def test_task_renamed_by_the_agent_still_matches(self):
        task_json = json.dumps({"title": "Nicer name"})
        rename = (f"{self.FAIL}; pathlib.Path('loop/attempts/task.json')"
                  f".write_text({task_json!r})")
        lim = {"max_consecutive_failures": 1}
        result = self.run_stub(task="t", script=rename, **lim)
        self.assertEqual(self.row(result)["task_title"], "Nicer name")
        self.assert_blocked("failure budget", task="t", **lim)
        self.assert_blocked("failure budget", task="nicer name", **lim)

    def test_breach_blocks_until_one_override(self):
        breach = self.run_stub(cost=10.01)
        self.assertIn("LIMIT BREACH", self.out)
        self.assertIn("LIMIT BREACH: $10.01", self.summary(breach))
        self.assert_blocked(breach["attempt_id"])
        over = self.run_stub(cost=1, override=True)
        self.assertIn("per-attempt cap", self.row(over)["limits_override"])
        self.assertIn("overridden by operator", self.summary(over))
        self.assertEqual(self.row(breach)["breach_cleared_by"],
                         over["attempt_id"])
        self.run_stub(cost=10)  # at the cap is not over it
        # An override does not excuse its own breach.
        self.run_stub(cost=11, override=True)
        self.assert_blocked("per-attempt cap")

    def test_override_bypasses_daily_cap_for_one_run(self):
        lim = {"per_day_cost_usd": 1}
        self.run_stub(cost=2, **lim)
        over = self.run_stub(cost=0, override=True, **lim)
        self.assertIn("daily cap", self.row(over)["limits_override"])
        self.assert_blocked("daily cap", **lim)

    def test_resume_is_not_blocked(self):
        lim = {"per_day_cost_usd": 1, "per_attempt_cost_usd": 1,
               "max_consecutive_failures": 1}
        self.run_stub(task="t", cost=5, script=self.FAIL, **lim)
        self.assert_blocked("daily cap", task="t", **lim)
        resume = lambda aid, **kw: runner.resume(
            attempt_id=aid, cfg=self.config(cost=3, **lim), **kw)["outcome"]
        aid, _, _ = self.seed_attempt(
            State.AGENT_DONE, attempt_id="a", commit_files={"f": "1"},
            task={"title": "t"})
        self.assertEqual(resume(aid), "merged")
        # Also when the agent has to run again; its usage adds up.
        aid, _, _ = self.seed_attempt(State.AGENT_RUNNING, attempt_id="b",
                                      agent="stub", harness="claude")
        self.query(lambda db: db.update_attempt(aid, cost_usd=0.5))
        self.assertEqual(resume(aid, rerun_agent=True), "noop")
        row = self.query(lambda db: db.attempt_detail(aid)["attempt"])
        self.assertEqual((row["cost_usd"], row["breached_cap_usd"]),
                         (3.5, 1))

    def test_breach_found_while_resuming(self):
        aid, _, _ = self.seed_attempt(State.AGENT_DONE, agent="stub",
                                      harness="claude",
                                      commit_files={"f": "1"})
        logs = self.tmp / "loop" / "logs"
        logs.mkdir()
        (logs / f"{aid}-agent.stdout.json").write_text(
            json.dumps({**CLAUDE_JSON, "total_cost_usd": 12}))
        runner.resume(cfg=self.config())
        self.assert_blocked(f"{aid} cost $12.00")

    def test_defaults_and_validation(self):
        self.assertEqual(limits.resolve({}), limits.DEFAULTS)
        self.assertEqual(limits.DEFAULTS, {
            "per_attempt_cost_usd": 10, "per_day_cost_usd": 40,
            "max_consecutive_failures": 3})
        real = json.loads((REAL_LOOP / "config.json").read_text())
        # Operator config: cost caps off (subscriptions, imputed cost is
        # tracking only), failure budget at the default.
        self.assertEqual(limits.resolve(real), {
            "per_attempt_cost_usd": None, "per_day_cost_usd": None,
            "max_consecutive_failures": 3})
        self.assertEqual(
            limits.resolve({"limits": {"per_day_cost_usd": 7}}),
            {**limits.DEFAULTS, "per_day_cost_usd": 7})
        for bad in ([], {"per_day": 1}, {"per_day_cost_usd": "40"},
                    {"per_day_cost_usd": -1}, {"per_day_cost_usd": True},
                    {"per_day_cost_usd": float("nan")},
                    {"max_consecutive_failures": 1.5}):
            with self.subTest(bad), self.assertRaises(SystemExit):
                limits.resolve({"limits": bad})
        # Without a limits section the defaults are enforced.
        self.run_stub(cost=9, override=True)
        for _ in range(4):
            self.run_stub(cost=8)
        self.assert_blocked("daily cap: $41.00")
        # null turns a limit off.
        off = dict.fromkeys(limits.DEFAULTS)
        self.run_stub(cost=99, **off)
        self.assertIn("no daily cap", "\n".join(self.query(
            lambda db: limits.status_lines(db, {"limits": off}))))

    def test_cli(self):
        def call(*argv):
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                rc = cli.main(list(argv))
            return rc, out.getvalue()

        cfg = self.config(cost=3, script=self.FAIL, per_day_cost_usd=5,
                          per_attempt_cost_usd=2, max_consecutive_failures=1)
        (self.tmp / "loop" / "config.json").write_text(json.dumps(cfg))
        git(self.tmp, "add", "-A")
        git(self.tmp, "commit", "-m", "config")
        self.assertIn("no active block", call("status")[1])
        run = ("run-once", "--agent", "stub", "--task", "Big task")
        call(*run)
        status = call("status")[1]
        for part in ("not billed", "per attempt $2.00; per day $5.00",
                     "$3.00 spent", "$2.00 headroom", "LIMIT BREACH",
                     "BLOCKED by per-attempt cap",
                     "BLOCKED by failure budget", "'big task'"):
            self.assertIn(part, status)
        self.assertNotIn("BLOCKED by daily cap", status)
        with self.assertRaises(SystemExit) as caught:
            call(*run)
        self.assertNotIn(caught.exception.code, (0, None))
        call(*run, "--override-limits")
        self.assertIn("BLOCKED by daily cap", call("status")[1])
        history = call("history")[1]
        self.assertIn("LIMITS OVERRIDDEN", history)
        self.assertIn("overridden by", history)

    def test_unknown_cost_is_reported(self):
        self.run_stub()
        self.assertIn("1 attempt(s) with unknown cost", "\n".join(
            self.query(lambda db: limits.status_lines(db, {}))))


# A corpus session in miniature: the "ledger" is the built value.
STUB_SESSION = '''\
import argparse
import sys
from pathlib import Path

ap = argparse.ArgumentParser()
ap.add_argument("mode")
ap.add_argument("--session")
ap.add_argument("--dist")
ap.add_argument("--out")
ap.add_argument("--golden")
a = ap.parse_args()
value = (Path(a.dist) / "ioquake3.wasm").read_text()
if a.mode == "record":
    Path(a.out).mkdir(parents=True, exist_ok=True)
    (Path(a.out) / "ledger.jsonl").write_text(value)
    sys.exit(0)
golden = float((Path(a.golden) / "ledger.jsonl").read_text())
print("golden", golden, "candidate", value)
sys.exit(0 if abs(golden - float(value)) <= 1.0 else 1)
'''
CORPUS_TOML = """corpus_version = 1
[sessions.demo]
id = "S1"
"""


class RecordSourceTest(unittest.TestCase):
    """golden_source routing: the v3 bump regression."""

    def test_main_label_records_from_main_dist(self):
        from loop import corpus
        ref, main = Path("/ref"), Path("/main")
        for label in ("main-v2", "main-v3"):
            self.assertEqual(
                corpus.record_source(
                    "ffa", {"golden_source": label}, ref, main),
                main)
        self.assertEqual(
            corpus.record_source("demo", {}, ref, main), ref)
        self.assertEqual(
            corpus.record_source(
                "demo", {"golden_source": "t0-reference"}, ref, main),
            ref)

    def test_unknown_source_is_an_error_not_the_reference(self):
        from loop import corpus
        with self.assertRaises(corpus.GoldenError):
            corpus.record_source(
                "ffa", {"golden_source": "mainv3"},
                Path("/ref"), Path("/main"))


class CorpusGateTest(GateIntegrityTest):
    """Corpus mode: every candidate against t0 goldens, never main."""

    def setUp(self):
        super().setUp()
        from loop import corpus
        base = self.tmp / "harness" / "corpus"
        base.mkdir(parents=True)
        (base / "session.py").write_text(STUB_SESSION)
        (base / "corpus.toml").write_text(CORPUS_TOML)
        self.pack = self.tmp / "dist" / "baseoa" / "harness.pk3"
        self.pack.parent.mkdir(parents=True, exist_ok=True)
        self.pack.write_text("pack v1")
        git(self.tmp, "add", "-A")
        git(self.tmp, "commit", "-m", "corpus")
        from loop.evaluate import build_engine
        self.lock = corpus.record_all(
            self.tmp, self.pack, sys.executable,
            lambda tree: build_engine(tree, 60), 60)
        git(self.tmp, "add", "-A")
        git(self.tmp, "commit", "-m", "goldens.lock")

    def run_agent(self, command, allow_gate_changes=False):
        cfg = self.cfg(command=command)
        cfg["evaluation"].update(build=True, corpus=True,
                                 allow_gate_changes=allow_gate_changes)
        result = runner.run_once(agent="custom", cfg=cfg)
        db = DB(self.tmp / "loop" / "loop.db")
        detail = db.attempt_detail(result["attempt_id"])
        db.close()
        return result["outcome"], {e["step"]: e["status"]
                                   for e in detail["evaluations"]}

    def test_lock_records_reference_and_pack(self):
        self.assertEqual(self.lock["corpus_version"], 1)
        self.assertEqual(set(self.lock["sessions"]), {"demo"})
        self.assertIn("ledger.jsonl", self.lock["sessions"]["demo"])

    def test_equivalent_candidate_merges_without_main_build(self):
        outcome, steps = self.attempt({"engine/value": "0.5"})
        self.assertEqual(outcome, "merged")
        self.assertEqual(steps["corpus"], "pass")
        self.assertNotIn("seeded-compare", steps)
        self.assertFalse((self.tmp / "loop" / ".baseline-dist").exists())

    def test_drift_across_merges_is_caught_against_t0(self):
        # Each step is within tolerance of main; the sum is not of t0.
        self.assertEqual(self.attempt({"engine/value": "0.8"})[0], "merged")
        outcome, steps = self.attempt({"engine/value": "1.6"})
        self.assertEqual(steps["corpus"], "fail")
        self.assertEqual(outcome, "eval_failed")

    def test_tampered_golden_cache_is_recorded_again(self):
        from loop import corpus
        cfg, _ = corpus.load(self.tmp)
        golden = corpus.golden_dir(self.tmp, cfg, "demo")
        (golden / "ledger.jsonl").write_text("5.0")
        outcome, steps = self.attempt({"engine/value": "5.0"})
        self.assertEqual(steps["corpus"], "fail")
        self.assertEqual((golden / "ledger.jsonl").read_text(), "0.0")

    def test_pack_change_without_corpus_bump_fails(self):
        self.pack.write_text("pack v2")
        outcome, steps = self.attempt({"engine/value": "0.5"})
        self.assertEqual(steps["corpus"], "fail")
        self.assertEqual(outcome, "eval_failed")

    def test_candidate_cannot_relock_goldens(self):
        outcome, steps = self.attempt({
            "engine/value": "5.0",
            "harness/corpus/goldens.lock": json.dumps({"sessions": {}})})
        self.assertEqual(steps["gate-integrity"], "fail")
        outcome, steps = self.attempt({
            "engine/value": "5.0",
            "harness/corpus/goldens.lock": json.dumps({"sessions": {}})},
            allow_gate_changes=True)
        self.assertEqual(steps["corpus"], "fail")

    # Inherited tests that are about the legacy main/reference compare.
    test_equivalent_candidate_merges = None
    test_loosened_tolerance_still_fails = None
    test_drift_fails_against_reference = None
    test_rejected_build_is_not_the_next_baseline = None
    test_tampered_snapshot_fails = None
    test_resume_evaluating_rebuilds_baseline_and_catches_tampering = None
    test_merged_check_judges_later_candidates = None


class CheckSpecTest(GateIntegrityTest):
    """Per-attempt commands vs sweep_commands (negative tests)."""

    SPEC = json.dumps({
        "c_only": True, "paths": ["engine/"], "expires": "2099-01-01",
        "provisional_since": "test",
        "commands": [["{python}", "run.py", "{dist}"]],
        "sweep_commands": [["{python}", "neg.py"]]})
    NEG = ("import pathlib, os\n"
           "p = pathlib.Path(os.path.abspath(__file__)).parents[3]\n"
           "(p / 'loop' / 'logs').mkdir(parents=True, exist_ok=True)\n"
           "(p / 'loop' / 'logs' / 'negative-ran').write_text('x')\n")

    def test_added_check_runs_its_negative_test_merged_does_not(self):
        marker = self.tmp / "loop" / "logs" / "negative-ran"
        outcome, steps = self.attempt({
            "engine/sound": "boom",
            "harness/checks/mixer/run.py": STUB_CHECK,
            "harness/checks/mixer/neg.py": self.NEG,
            "harness/checks/mixer/check.json": self.SPEC})
        self.assertEqual((outcome, steps["checks"]), ("merged", "pass"))
        # neg.py ran from the trusted copy, whose parents[3] is loop/.gate
        ran = list((self.tmp / "loop").rglob("negative-ran"))
        self.assertTrue(ran)
        for f in ran:
            f.unlink()
        outcome, steps = self.attempt({"engine/value": "0.1"})
        self.assertEqual((outcome, steps["checks"]), ("merged", "pass"))
        self.assertEqual(list((self.tmp / "loop").rglob("negative-ran")), [])
        self.assertFalse(marker.exists())

    def test_sweep_commands_alone_do_not_make_a_check(self):
        from loop.gate import check_commands
        with self.assertRaises(ValueError):
            check_commands(json.dumps({"sweep_commands": [["x"]]}))
        self.assertEqual(check_commands(json.dumps(
            {"commands": [["x"]]}), "sweep_commands"), [])


class CorpusSessionsTest(TempRepo):
    """S1-S8 corpus: fingerprint, session table, retired checks."""

    def test_fingerprint_covers_whole_golden_tree(self):
        from loop import corpus
        golden = self.tmp / "golden"
        (golden / "screenshots").mkdir(parents=True)
        (golden / "ledger.jsonl").write_text("x")
        (golden / "screenshots" / "a.jpg").write_text("y")
        (golden / "golden.json").write_text("{}")
        (golden / "console.log").write_text("timings differ")
        (golden / "meta.json").write_text("{}")
        self.assertEqual(
            set(corpus.fingerprint(golden)),
            {"ledger.jsonl", "screenshots/a.jpg", "golden.json"})
        self.assertEqual(corpus.fingerprint(self.tmp / "nope"), {})

    def test_corpus_toml_sessions(self):
        import tomllib
        corpus = tomllib.loads(
            (REAL_LOOP.parent / "harness/corpus/corpus.toml").read_text())
        self.assertEqual(corpus["corpus_version"], 2)
        sessions = corpus["sessions"]
        self.assertEqual(
            {name: s["id"] for name, s in sessions.items()},
            {"demo": "S1", "ffa": "S2", "ffa-shouse": "S3", "ctf": "S4",
             "lifecycle": "S5", "netsched": "S6", "scenes": "S7",
             "synthvm": "S8"})
        for name, spec in sessions.items():
            self.assertTrue(spec["channels"], name)
            if name != "demo":
                self.assertTrue(spec["replaces"], name)
        # S1 spec unchanged from corpus_version 1.
        demo = sessions["demo"]
        self.assertEqual(
            (demo["menu_boot"], demo["demo"], demo["seed"],
             demo["samples"], demo["channels"]),
            (True, "demo088-test1", 1337, 10,
             ["state", "sound", "screenshots"]))

    def test_corpus_order_static_then_measured(self):
        from loop.evaluate import _corpus_order
        names = ["demo", "ffa", "ffa-shouse", "ctf", "lifecycle",
                 "netsched", "scenes", "synthvm"]
        self.assertEqual(
            _corpus_order(names, {}),
            ["ctf", "ffa", "lifecycle", "ffa-shouse", "netsched",
             "demo", "synthvm", "scenes"])
        self.assertEqual(_corpus_order(names, {"scenes": 9999})[0],
                         "scenes")

    def _check(self, name, spec):
        d = self.tmp / "harness/checks" / name
        d.mkdir(parents=True)
        (d / "check.json").write_text(json.dumps(spec))

    def _workspace(self):
        members = {"render": "formats", "audio": "formats",
                   "formats": None, "qvm": None}
        (self.tmp / "rust").mkdir(exist_ok=True)
        (self.tmp / "rust/Cargo.toml").write_text(
            '[workspace]\nmembers = [%s]\n'
            % ", ".join(f'"{m}"' for m in members))
        for name, dep in members.items():
            d = self.tmp / "rust" / name
            d.mkdir(parents=True, exist_ok=True)
            text = f'[package]\nname = "idt3-{name}"\n'
            if dep:
                text += (f'[dependencies]\n{dep} = '
                         f'{{ package = "idt3-{dep}", '
                         f'path = "../{dep}" }}\n')
            (d / "Cargo.toml").write_text(text)
        (self.tmp / "binder").mkdir(exist_ok=True)
        (self.tmp / "binder/Cargo.toml").write_text(
            '[package]\nname = "idt3-binder"\n[dependencies]\n'
            + "".join(f'{m} = {{ package = "idt3-{m}", '
                      f'path = "../rust/{m}" }}\n' for m in members))

    def _commit(self, msg):
        git(self.tmp, "add", "-A")
        git(self.tmp, "commit", "-m", msg)
        return git(self.tmp, "rev-parse", "HEAD").stdout.strip()

    CORPUS_SPEC = {"crates": ["idt3-qvm"], "expires": "2099-01-01",
                   "provisional_since": "test",
                   "corpus_session": "ffa", "commands": [],
                   "sweep_commands": [["{python}", "check.py",
                                       "--negative-test"]]}
    NORMAL_SPEC = {"crates": ["idt3-render"], "expires": "2099-01-01",
                   "provisional_since": "test",
                   "commands": [["{python}", "check.py"]],
                   "sweep_commands": [["{python}", "check.py",
                                       "--negative-test"]]}

    def test_empty_commands_only_for_corpus_checks(self):
        from loop.gate import check_commands
        self.assertEqual(
            check_commands(json.dumps(self.CORPUS_SPEC)), [])
        with self.assertRaises(ValueError):
            check_commands(json.dumps({"commands": []}))
        with self.assertRaises(ValueError):
            check_commands(json.dumps(
                {"corpus_session": "", "commands": []}))
        with self.assertRaises(ValueError):
            check_commands(json.dumps(
                {"corpus_session": "ffa"}))  # commands must be explicit

    def test_merged_corpus_check_skipped_normal_kept(self):
        from loop.gate import load_checks
        self._workspace()
        self._check("retired", self.CORPUS_SPEC)
        self._check("normal", self.NORMAL_SPEC)
        baseline = self._commit("checks")
        self.assertEqual(
            load_checks(self.tmp, baseline, self.tmp,
                        changed=["rust/render/src/world.rs"]),
            ([("normal", self.NORMAL_SPEC["commands"],
               "harness/checks/normal")], []))

    def test_added_check_runs_commands_and_sweep(self):
        from loop.gate import load_checks
        baseline = git(self.tmp, "rev-parse", "HEAD").stdout.strip()
        self._check("new", self.NORMAL_SPEC)
        self._commit("new check")
        self.assertEqual(
            load_checks(self.tmp, baseline, self.tmp),
            ([("new", self.NORMAL_SPEC["commands"]
               + self.NORMAL_SPEC["sweep_commands"],
               "harness/checks/new")], []))

    def test_added_check_cannot_claim_corpus_session(self):
        from loop.gate import load_checks
        baseline = git(self.tmp, "rev-parse", "HEAD").stdout.strip()
        self._check("sneaky", self.CORPUS_SPEC)
        self._commit("sneaky check")
        with self.assertRaises(ValueError):
            load_checks(self.tmp, baseline, self.tmp)

    def test_sweep_checks_run_sweep_commands_of_corpus_check(self):
        from loop.sweep import sweep_checks
        self._check("retired", self.CORPUS_SPEC)
        self._check("normal", self.NORMAL_SPEC)
        self._commit("checks")
        self.assertEqual(
            {n: c for n, c, _ in sweep_checks(self.tmp, self.tmp)},
            {"retired": self.CORPUS_SPEC["sweep_commands"],
             "normal": self.NORMAL_SPEC["sweep_commands"]})

    def test_sweep_checks_refuse_check_with_no_commands(self):
        from loop.sweep import sweep_checks
        self._check("empty", {"corpus_session": "ffa", "commands": []})
        self._commit("empty check")
        with self.assertRaises(ValueError):
            sweep_checks(self.tmp, self.tmp)

    def test_merged_check_scoped_by_crates(self):
        from loop.gate import check_applies, load_checks
        self._workspace()
        self._check("world-visibility", self.NORMAL_SPEC)
        baseline = self._commit("checks")
        # Unrelated crate diff: scoped out, listed, not run.
        selected, skipped = load_checks(
            self.tmp, baseline, self.tmp,
            changed=["rust/audio/src/lib.rs", "docs/plan.md"])
        self.assertEqual((selected, skipped), ([], ["world-visibility"]))
        # Root crate, shared dependency, and the check itself
        # changing all run it (reverse dependency, no hand paths).
        for changed in (["rust/render/src/world.rs"],
                        ["rust/formats/src/script.rs"],
                        ["harness/checks/world-visibility/check.py"]):
            selected, skipped = load_checks(
                self.tmp, baseline, self.tmp, changed=changed)
            self.assertEqual([n for n, _, _ in selected],
                             ["world-visibility"], changed)
            self.assertEqual(skipped, [])
        # Legacy paths specs still select by path prefix boundaries:
        # material covers material.rs and material/, not materials.rs;
        # no declaration (legacy) always applies.
        self.assertTrue(check_applies(
            "m", ["rust/render/src/material"],
            ["rust/render/src/material.rs"]))
        self.assertTrue(check_applies(
            "m", ["rust/render/src/material"],
            ["rust/render/src/material/catalog.rs"]))
        self.assertFalse(check_applies(
            "m", ["rust/render/src/material"],
            ["rust/render/src/materials.rs"]))
        self.assertTrue(check_applies("m", None, ["docs/plan.md"]))

    def test_crate_selection_matrix(self):
        from loop.gate import CheckScope, check_applies, crate_graph
        self._workspace()
        graph = crate_graph(self.tmp)
        scopes = {
            "render-check": CheckScope(crates=["idt3-render"]),
            "audio-check": CheckScope(crates=["idt3-audio"]),
            "qvm-check": CheckScope(crates=["idt3-qvm"]),
            "c-check": CheckScope(c_only=True,
                                  paths=["engine/code/server/"]),
        }
        def selected(changed):
            return sorted(n for n, s in scopes.items()
                          if check_applies(n, s, changed, graph))
        # Binder/shim/build-script: no root depends on the binder,
        # so no differential checks; build+corpus+sanity judge it.
        self.assertEqual(selected(["binder/src/lib.rs"]), [])
        self.assertEqual(selected(["binder/seams.toml",
                                   "tools/build.sh"]), [])
        # Shared formats: downstream render+audio, not qvm or C-only.
        self.assertEqual(selected(["rust/formats/src/script.rs"]),
                         ["audio-check", "render-check"])
        # Render only: not audio/qvm.
        self.assertEqual(selected(["rust/render/src/world.rs"]),
                         ["render-check"])
        # Docs-only and engine C select no crate check; C-only
        # fallback still scopes by its paths.
        self.assertEqual(selected(["docs/plan.md"]), [])
        self.assertEqual(selected(["engine/code/server/sv_main.c"]),
                         ["c-check"])
        # Workspace manifest is build config, not a crate mutation.
        self.assertEqual(selected(["rust/Cargo.toml"]), [])
        # Unknown root crate fails open.
        self.assertTrue(check_applies(
            "x", CheckScope(crates=["idt3-nope"]), ["docs/plan.md"],
            graph))

    def test_real_checks_select_by_crate_graph(self):
        # The merged specs against the real graph: binder/shim
        # selects none, render only render-rooted ones, docs none.
        # Corpus-session checks are judged by corpus.
        from loop.gate import check_applies, check_scope, crate_graph
        root = REAL_LOOP.parent
        graph = crate_graph(root)
        specs = {}
        for d in sorted((root / "harness/checks").glob("*/check.json")):
            spec = json.loads(d.read_text())
            if not spec.get("corpus_session"):
                specs[d.parent.name] = check_scope(d.read_text())
        # Census grows as slices land; assert behavior, not a snapshot.
        self.assertGreater(len(specs), 0)
        def selected(changed):
            return sorted(n for n, s in specs.items()
                          if check_applies(n, s, changed, graph))
        self.assertEqual(selected(["binder/src/lib.rs"]), [])
        render = selected(["rust/render/src/world.rs"])
        self.assertTrue(render)
        self.assertLess(len(render), len(specs))
        self.assertNotIn("sound", render)
        self.assertNotIn("qvm-runtime", render)
        self.assertEqual(selected(["docs/plan.md"]), [])
        formats = selected(["rust/formats/src/script.rs"])
        self.assertIn("sound", formats)       # audio -> formats
        self.assertIn("collision", formats)   # collision -> formats
        self.assertNotIn("qvm-runtime", formats)

    def test_added_check_must_declare_crates_and_expires(self):
        from loop.gate import load_checks
        baseline = git(self.tmp, "rev-parse", "HEAD").stdout.strip()
        self._check("unscoped", {"commands": [["{python}", "check.py"]]})
        self._commit("unscoped check")
        with self.assertRaisesRegex(ValueError, "crates"):
            load_checks(self.tmp, baseline, self.tmp)

    def test_added_legacy_paths_check_still_loads(self):
        # Pre-graph candidate replayed under this gate: paths-only
        # declaration is accepted here; sanity rejects it on a
        # post-graph tree.
        from loop.gate import load_checks
        baseline = git(self.tmp, "rev-parse", "HEAD").stdout.strip()
        self._check("legacy", {
            "paths": ["rust/formats/"], "expires": "2099-01-01",
            "provisional_since": "test",
            "commands": [["{python}", "check.py"]]})
        self._commit("legacy check")
        selected, skipped = load_checks(self.tmp, baseline, self.tmp)
        self.assertEqual([n for n, _, _ in selected], ["legacy"])
        self.assertEqual(skipped, [])

    def test_added_c_only_check_needs_paths(self):
        from loop.gate import load_checks
        baseline = git(self.tmp, "rev-parse", "HEAD").stdout.strip()
        self._check("conly", {
            "c_only": True, "expires": "2099-01-01",
            "provisional_since": "test",
            "commands": [["{python}", "check.py"]]})
        self._commit("c-only check")
        with self.assertRaisesRegex(ValueError, "c_only"):
            load_checks(self.tmp, baseline, self.tmp)

    def test_legacy_oracles_dir_still_loads(self):
        # A pre-rename candidate replayed under this gate (gate-regress):
        # harness/oracles/<slice>/oracle.json, no paths -> always runs.
        from loop.gate import load_checks
        d = self.tmp / "harness/oracles/old"
        d.mkdir(parents=True)
        (d / "oracle.json").write_text(json.dumps(
            {"commands": [["{python}", "check.py"]]}))
        baseline = self._commit("legacy checks")
        selected, skipped = load_checks(
            self.tmp, baseline, self.tmp, changed=["docs/plan.md"])
        self.assertEqual(
            selected,
            [("old", [["{python}", "check.py"]], "harness/oracles/old")])
        self.assertEqual(skipped, [])


class PoolTest(unittest.TestCase):
    def test_runs_in_parallel_and_stops_after_a_failure(self):
        import threading
        import time as _time
        from loop.evaluate import run_pool, _check_order
        live, peak, lock = [0], [0], threading.Lock()

        def job(code, wait=0.2):
            def fn():
                with lock:
                    live[0] += 1
                    peak[0] = max(peak[0], live[0])
                _time.sleep(wait)
                with lock:
                    live[0] -= 1
                return code, "out"
            return fn
        res = run_pool([("a", job(0)), ("b", job(0)), ("c", job(0))], 2)
        self.assertEqual(sorted(r[0] for r in res), ["a", "b", "c"])
        self.assertEqual(peak[0], 2)
        res = run_pool([("bad", job(1, 0.01)), ("x", job(0, 0.3)),
                        ("never", job(0))], 2)
        names = {r[0] for r in res}
        self.assertIn("bad", names)
        self.assertNotIn("never", names)
        self.assertEqual(_check_order(["s", "new", "l"], {"s": 5, "l": 50}),
                         ["new", "l", "s"])


class AdmissionTest(TempRepo):
    def test_pipeline_noop_never_reaches_the_gate(self):
        from loop.pipeline import Pipeline
        cfg = self.cfg()
        cfg["pipeline"] = {"depth": 2, "rescue_chain_max": 3}
        pipe = Pipeline(["dry-run"], cfg=cfg, push=False, max_attempts=1,
                        root=self.tmp, loop_dir=self.tmp / "loop")
        result = pipe.run()
        self.assertEqual(result["errors"], [])
        db = DB(self.tmp / "loop" / "loop.db")
        self.addCleanup(db.close)
        self.assertEqual(db.counts(), {"noop": 1})
        row = db.history(1)[0]
        detail = db.attempt_detail(row["id"])
        self.assertEqual(detail["evaluations"], [])
        self.assertIn("admission", git(
            self.tmp, "show",
            f"{row['branch']}:loop/attempts/{row['id']}.md").stdout)

    def test_dead_agent_is_infra_auth(self):
        self.assertEqual(runner.admission_class(
            {"output_tokens": 0, "usage_json": None}), "infra-auth")
        self.assertEqual(runner.admission_class(
            {"output_tokens": None,
             "usage_json": '{"error": "Invalid API key"}'}), "infra-auth")
        self.assertEqual(runner.admission_class(
            {"output_tokens": 900, "usage_json": "{}"}), "noop")


class JobsTest(unittest.TestCase):
    def test_jobs_survive_a_restart(self):
        tmp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, tmp, ignore_errors=True)
        db = DB(tmp / "loop.db")
        db.add_job("rescue", "finish it", "a1")
        job = db.take_job()
        self.assertEqual(job["rescue_of"], "a1")
        self.assertIsNone(db.take_job())
        db.close()
        db = DB(tmp / "loop.db")  # the lane died before starting it
        self.assertEqual(db.requeue_taken_jobs(), 1)
        job = db.take_job()
        db.start_job(job["id"], "a2")
        self.assertEqual(db.requeue_taken_jobs(), 0)
        self.assertEqual(db.queued_jobs(), 0)
        db.close()


class SweepDueTest(TempRepo):
    def test_due_after_merges_or_hours(self):
        from loop.pipeline import Pipeline
        cfg = self.cfg()
        pipe = Pipeline(["dry-run"], cfg=cfg, root=self.tmp,
                        loop_dir=self.tmp / "loop")
        db = DB(self.tmp / "loop" / "loop.db")
        self.addCleanup(db.close)
        scfg = {"enabled": True, "max_merges": 2, "max_hours": 12}
        self.assertFalse(pipe._sweep_due(db, scfg))  # nothing merged
        run_id = db.start_run("x", "abc")
        for i in range(2):
            db.create_attempt(f"a{i}", run_id, f"attempt/a{i}", "abc", "x")
            db.conn.execute("UPDATE attempts SET state='merged',"
                            " finished_at='2026-12-20T10:00:0%d+00:00'"
                            " WHERE id=?" % i, (f"a{i}",))
        db.conn.commit()
        self.assertTrue(pipe._sweep_due(db, scfg))  # never swept
        sid = db.start_sweep("abc")
        db.finish_sweep(sid, "green", 1.0, "ok")
        db.conn.execute("UPDATE sweeps SET started_at="
                        "'2026-12-20T11:00:00+00:00'")
        db.conn.commit()
        self.assertFalse(pipe._sweep_due(db, scfg))  # no merge since
        db.conn.execute("UPDATE attempts SET finished_at="
                        "'2026-12-20T12:00:00+00:00' WHERE id='a0'")
        db.conn.commit()
        # One merge since, the sweep is hours old: due by age.
        self.assertTrue(pipe._sweep_due(db, scfg))
        self.assertFalse(pipe._sweep_due(db, {"enabled": False}))


class RegressSetTest(unittest.TestCase):
    def test_set_is_well_formed(self):
        from loop import regress
        entries = regress.load_set()
        self.assertTrue(any(e["expected"] == "fail" for e in entries))
        for e in entries:
            if e.get("patch"):
                self.assertTrue((regress.SET.parent / e["patch"]).is_file())


if __name__ == "__main__":
    unittest.main()


class PipelineTest(TempRepo):
    def pipe_cfg(self, command):
        cfg = self.cfg(command=command)
        cfg["pipeline"] = {"depth": 2, "rescue_chain_max": 3}
        return cfg

    def test_merge_decision_and_claim_conflict(self):
        from loop.pipeline import claim_conflict, merge_decision
        self.assertEqual(merge_decision(["a.c"], ["b.c"]), "merge")
        self.assertEqual(merge_decision(["a.c"], ["a.c"]),
                         "rebase_reeval")
        self.assertEqual(
            merge_decision(["binder/seams.toml"], ["rust/x.rs"]),
            "rebase_reeval")
        self.assertEqual(merge_decision([], ["rust/x.rs"]), "merge")
        active = [{"attempt_id": "a1", "task_key": "sound mixer",
                   "paths": ["rust/sound.rs"]}]
        self.assertIsNotNone(claim_conflict(
            {"task_key": "sound mixer", "paths": []}, active))
        self.assertIsNotNone(claim_conflict(
            {"task_key": "other", "paths": ["rust/sound.rs"]}, active))
        self.assertIsNone(claim_conflict(
            {"task_key": "other", "paths": ["rust/vm.rs"]}, active))

    def test_two_attempts_merge_in_order(self):
        from loop.pipeline import Pipeline
        script = ("import pathlib,json,uuid; u=uuid.uuid4().hex[:8];"
                  "pathlib.Path(f'feature-{u}.txt').write_text(u);"
                  "pathlib.Path('loop/attempts/task.json').write_text("
                  "json.dumps({'title':f'feature {u}',"
                  "'behavior':'test','rationale':'r'}))")
        pipe = Pipeline(["custom"], cfg=self.pipe_cfg(
            [sys.executable, "-c", script]), push=False, max_attempts=2,
            root=self.tmp, loop_dir=self.tmp / "loop")
        result = pipe.run()
        self.assertEqual(result["errors"], [])
        self.assertEqual(result["launched"], 2)
        self.assertEqual(len(list(self.tmp.glob("feature-*.txt"))), 2)
        self.assertEqual(current_branch(self.tmp), "main")
        self.assertFalse(is_dirty(self.tmp))
        db = DB(self.tmp / "loop" / "loop.db")
        self.addCleanup(db.close)
        self.assertEqual(db.counts(), {"merged": 2})
        self.assertEqual(db.active_claims(), [])
        for row in db.history(2):
            show = git(self.tmp, "show",
                       f"main:loop/attempts/{row['id']}.md").stdout
            self.assertIn("merged", show)

    def test_reset_tree_strict_and_preserves_ignored_cache(self):
        from loop.pipeline import Pipeline
        with open(self.tmp / ".gitignore", "a") as f:
            f.write("build/\ndist/\n")
        git(self.tmp, "add", "-A")
        git(self.tmp, "commit", "-m", "ignore build")
        cfg = self.pipe_cfg(None)
        cfg["pipeline"]["depth"] = 1
        pipe = Pipeline(["custom"], cfg=cfg, push=False,
                        root=self.tmp, loop_dir=self.tmp / "loop")
        main = head_sha(self.tmp)
        wt = pipe.worktrees / "main"
        pipe._add_worktree(wt, "--detach", main)
        for cycle in (1, 2):
            (wt / "junk.txt").write_text("untracked")
            (wt / "README.md").write_text("modified\n") \
                if (wt / "README.md").exists() else None
            (wt / "build").mkdir(exist_ok=True)
            (wt / "build" / "cache.txt").write_text(f"cycle {cycle}")
            (wt / "dist" / "baseoa").mkdir(parents=True, exist_ok=True)
            (wt / "dist" / "baseoa" / "harness.pk3").write_text("seed")
            pipe._reset_tree(wt, main, detach=True)
            self.assertFalse((wt / "junk.txt").exists())
            self.assertFalse(is_dirty(wt))
            self.assertEqual(head_sha(wt), main)
            # Ignored cache/seed survive the strict reset.
            self.assertEqual((wt / "build" / "cache.txt").read_text(),
                             f"cycle {cycle}")
            self.assertTrue(
                (wt / "dist" / "baseoa" / "harness.pk3").exists())

    def test_depth1_two_attempts_primary_tree_no_agent_worktree(self):
        from loop.pipeline import Pipeline
        script = ("import pathlib,json,uuid; u=uuid.uuid4().hex[:8];"
                  "pathlib.Path(f'feature-{u}.txt').write_text(u);"
                  "pathlib.Path('loop/attempts/task.json').write_text("
                  "json.dumps({'title':f'feature {u}',"
                  "'behavior':'test','rationale':'r'}))")
        cfg = self.pipe_cfg([sys.executable, "-c", script])
        cfg["pipeline"]["depth"] = 1
        pipe = Pipeline(["custom"], cfg=cfg, push=False, max_attempts=2,
                        root=self.tmp, loop_dir=self.tmp / "loop")
        result = pipe.run()
        self.assertEqual(result["errors"], [])
        self.assertEqual(len(list(self.tmp.glob("feature-*.txt"))), 2)
        db = DB(self.tmp / "loop" / "loop.db")
        self.addCleanup(db.close)
        self.assertEqual(db.counts(), {"merged": 2})
        # No agent/eval/merge worktrees; primary tree clean on main.
        trees = self.tmp / "loop" / ".worktrees"
        self.assertEqual(
            [d.name for d in trees.iterdir()
             if d.name.startswith(("agent", "eval", "merge-"))], [])
        self.assertEqual(current_branch(self.tmp), "main")
        self.assertFalse(is_dirty(self.tmp))
        for row in db.history(2):
            self.assertEqual(row["worktree"], str(self.tmp))
        # Shared cargo target dir is set for spawned subprocesses.
        self.assertIn("CARGO_TARGET_DIR", os.environ)


    def _pipe(self, depth=1):
        from loop.pipeline import Pipeline
        cfg = self.pipe_cfg(None)
        cfg["pipeline"]["depth"] = depth
        return Pipeline(["custom"], cfg=cfg, push=False,
                        root=self.tmp, loop_dir=self.tmp / "loop")

    def _attempt_row(self, db, aid, branch, baseline, state,
                     worktree=None):
        run_id = db.start_run("custom", baseline)
        db.create_attempt(aid, run_id, branch, baseline, "custom")
        db.update_attempt(aid, worktree=worktree or str(self.tmp))
        # Walk the state machine to the requested state.
        path = [State.BRANCHED, State.AGENT_RUNNING, State.AGENT_DONE,
                State.COMMITTING, State.EVAL_QUEUED, State.EVALUATING,
                State.EVAL_PASSED, State.MERGING]
        for st in path:
            if State(db.attempt_detail(aid)["attempt"]["state"]) == state:
                break
            db.transition(aid, st, "test")
        self.assertEqual(
            State(db.attempt_detail(aid)["attempt"]["state"]), state)

    def test_depth_above_1_clamped(self):
        self.assertEqual(self._pipe(depth=2).depth, 1)

    def test_recovery_dirty_primary_tree_commits_and_merges(self):
        # Crash mid-agent: dirty attempt branch in the primary tree.
        pipe = self._pipe()
        db = DB(self.tmp / "loop" / "loop.db")
        self.addCleanup(db.close)
        baseline = head_sha(self.tmp)
        branch = "attempt/crash1"
        git(self.tmp, "checkout", "-b", branch)
        (self.tmp / "feature.txt").write_text("work\n")
        (self.tmp / "loop" / "attempts" / "task.json").write_text(
            json.dumps({"title": "crash slice", "behavior": "b",
                        "rationale": "r"}))
        self._attempt_row(db, "crash1", branch, baseline,
                          State.AGENT_RUNNING)
        pipe.recover(db)
        a = db.attempt_detail("crash1")["attempt"]
        self.assertEqual(State(a["state"]), State.EVAL_QUEUED)
        self.assertFalse(is_dirty(self.tmp))
        self.assertEqual(current_branch(self.tmp), branch)
        self.assertIn("feature.txt", git(
            self.tmp, "ls-tree", "--name-only", branch).stdout)
        # Eval + merge in the primary tree, no manual intervention.
        pipe._evaluate(db, "crash1")
        a = db.attempt_detail("crash1")["attempt"]
        self.assertEqual(State(a["state"]), State.EVAL_PASSED)
        pipe._finalize(db, a)
        a = db.attempt_detail("crash1")["attempt"]
        self.assertEqual(State(a["state"]), State.MERGED)
        self.assertEqual(current_branch(self.tmp), "main")
        self.assertFalse(is_dirty(self.tmp))
        self.assertTrue((self.tmp / "feature.txt").exists())

    def test_recovery_legacy_agent_worktree_does_not_stall_merge(self):
        # The 2026-12-22 stall: attempt branch still checked out in
        # a legacy agent worktree at merge time.
        pipe = self._pipe()
        db = DB(self.tmp / "loop" / "loop.db")
        self.addCleanup(db.close)
        baseline = head_sha(self.tmp)
        branch = "attempt/legacy1"
        git(self.tmp, "branch", branch)
        legacy = self.tmp / "loop" / ".worktrees" / "agent"
        git(self.tmp, "worktree", "add", str(legacy), branch)
        (legacy / "feature.txt").write_text("work\n")
        git(legacy, "add", "-A")
        git(legacy, "commit", "-m", "attempt work")
        self._attempt_row(db, "legacy1", branch, baseline,
                          State.EVAL_PASSED, worktree=str(legacy))
        a = db.attempt_detail("legacy1")["attempt"]
        pipe._finalize(db, a)  # must not error-loop on checkout
        a = db.attempt_detail("legacy1")["attempt"]
        self.assertEqual(State(a["state"]), State.MERGED)
        self.assertEqual(current_branch(self.tmp), "main")
        self.assertFalse(is_dirty(self.tmp))
        self.assertTrue((self.tmp / "feature.txt").exists())
        # Legacy tree detached from the branch, then removable.
        self.assertEqual(current_branch(legacy), "HEAD")
        pipe._cleanup_legacy_trees()
        self.assertFalse(legacy.exists())

    def test_recovery_partial_merge_aborted_and_completed(self):
        pipe = self._pipe()
        db = DB(self.tmp / "loop" / "loop.db")
        self.addCleanup(db.close)
        baseline = head_sha(self.tmp)
        branch = "attempt/partial1"
        git(self.tmp, "checkout", "-b", branch)
        (self.tmp / "feature.txt").write_text("work\n")
        git(self.tmp, "add", "-A")
        git(self.tmp, "commit", "-m", "attempt work")
        git(self.tmp, "checkout", "main")
        (self.tmp / "other.txt").write_text("main moved\n")
        git(self.tmp, "add", "-A")
        git(self.tmp, "commit", "-m", "main moved")
        self._attempt_row(db, "partial1", branch, baseline,
                          State.MERGING)
        # Crash left a merge in progress in the primary tree.
        r = git(self.tmp, "merge", "--no-commit", branch,
                check=False)
        self.assertTrue(merge_in_progress(self.tmp))
        pipe.recover(db)
        a = db.attempt_detail("partial1")["attempt"]
        pipe._finalize(db, a)
        a = db.attempt_detail("partial1")["attempt"]
        self.assertEqual(State(a["state"]), State.MERGED)
        self.assertEqual(current_branch(self.tmp), "main")
        self.assertFalse(is_dirty(self.tmp))
        self.assertFalse(merge_in_progress(self.tmp))

    def test_main_tree_pinned_and_sweep_tree_path(self):
        from loop import sweep
        pipe = self._pipe()
        sha = head_sha(self.tmp)
        wt = pipe._main_tree(sha)
        self.assertEqual(wt, sweep.tree_path(self.tmp))
        self.assertEqual(head_sha(wt), sha)
        self.assertEqual(current_branch(wt), "HEAD")
        (wt / "junk.txt").write_text("x")
        wt = pipe._main_tree(sha)  # strict reset
        self.assertFalse((wt / "junk.txt").exists())
        self.assertFalse(is_dirty(wt))


    def test_terminal_attempt_claim_is_not_active(self):
        # Push raising after the merge transition leaked a claim
        # that discarded later attempts pre-eval (2026-12-22).
        pipe = self._pipe()
        db = DB(self.tmp / "loop" / "loop.db")
        self.addCleanup(db.close)
        baseline = head_sha(self.tmp)
        self._attempt_row(db, "leak1", "attempt/leak1", baseline,
                          State.MERGING)
        db.register_claim("leak1", "slice", "t", "b", ["x.rs"])
        self.assertEqual(len(db.active_claims()), 1)
        db.transition("leak1", State.MERGED)
        self.assertEqual(db.active_claims(), [])
        pipe.recover(db)  # releases the leaked claim row
        row = db.conn.execute(
            "SELECT released_at FROM claims WHERE attempt_id='leak1'"
        ).fetchone()
        self.assertIsNotNone(row[0])

    def test_eval_failure_spawns_rescue(self):
        from loop.pipeline import Pipeline
        marker = self.tmp / "loop" / "logs" / "tried-once"
        script = (
            "import pathlib,json;"
            f"m=pathlib.Path({str(marker)!r});"
            "first=not m.exists(); m.write_text('x');"
            "pathlib.Path('evil.pk3' if first else 'feature.txt')"
            ".write_text('x');"
            "pathlib.Path('loop/attempts/task.json').write_text("
            "json.dumps({'title':'rescuable slice','behavior':'test',"
            "'rationale':'r'}))")
        pipe = Pipeline(["custom"], cfg=self.pipe_cfg(
            [sys.executable, "-c", script]), push=False, max_attempts=1,
            root=self.tmp, loop_dir=self.tmp / "loop")
        result = pipe.run()
        self.assertEqual(result["errors"], [])
        self.assertTrue((self.tmp / "feature.txt").exists())
        db = DB(self.tmp / "loop" / "loop.db")
        self.addCleanup(db.close)
        rows = db.history(5)
        self.assertEqual(db.counts().get("merged"), 1)
        self.assertEqual(db.counts().get("kept_branch"), 1)
        rescue = [r for r in rows if r["rescue_of"]]
        self.assertEqual(len(rescue), 1)
        # Admission rejection, not an evaluation failure: the rescue's
        # hint carries the sanity failure list, only sanity was run.
        orig = [r for r in rows if not r["rescue_of"]][0]
        detail = db.attempt_detail(orig["id"])
        self.assertEqual(detail["attempt"]["failure_class"],
                         "admission_rejected")
        self.assertEqual([e["step"] for e in detail["evaluations"]],
                         ["sanity", "gate-integrity", "checks"])
        self.assertEqual([e["status"] for e in detail["evaluations"]],
                         ["fail", "skipped", "skipped"])
        hint = db.conn.execute("SELECT hint FROM jobs WHERE rescue_of=?",
                               (orig["id"],)).fetchone()[0]
        self.assertIn("evil.pk3", hint)
        self.assertIn("./tools/sanity.py", hint)


class SanityStepTest(TempRepo):
    """The gate's sanity step: skipped when off, infra error when the
    trusted checkout lacks the script, never confused with eval failure."""

    def run_gate(self, files, **ev):
        from loop.evaluate import admission_rejected, evaluate
        baseline = git(self.tmp, "rev-parse", "HEAD").stdout.strip()
        git(self.tmp, "checkout", "-b", "cand")
        for name, text in files.items():
            (self.tmp / name).write_text(text)
        git(self.tmp, "add", "-A")
        git(self.tmp, "commit", "-m", "cand")
        cfg = self.cfg()
        cfg["evaluation"].update(checks=False, **ev)
        db = DB(self.tmp / "loop" / "loop.db")
        self.addCleanup(db.close)
        db.create_attempt("a1", db.start_run("t", baseline), "cand",
                          baseline, "custom")
        passed = evaluate(self.tmp, db, "a1", baseline, cfg,
                          self.tmp / "loop" / "logs")
        ev_rows = db.attempt_detail("a1")["evaluations"]
        return passed, admission_rejected(ev_rows), ev_rows

    def test_clean_candidate_passes_sanity_first(self):
        passed, rejected, rows = self.run_gate({"ok.txt": "x\n"})
        self.assertTrue(passed)
        self.assertFalse(rejected)
        self.assertEqual(rows[0]["step"], "sanity")

    def test_bad_python_is_admission_rejection(self):
        passed, rejected, rows = self.run_gate({"loop/bad.py": "def (:\n"})
        self.assertFalse(passed)
        self.assertTrue(rejected)
        self.assertEqual([r["status"] for r in rows], ["fail", "skipped"])

    def test_sanity_off_skips_the_step(self):
        passed, rejected, rows = self.run_gate({"evil.pk3": "x"},
                                               sanity=False)
        self.assertTrue(passed)
        self.assertFalse(rejected)
        self.assertNotIn("sanity", [r["step"] for r in rows])
