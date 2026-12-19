"""Stdlib unittest: python3 -m unittest discover loop/tests -v"""
import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))

from loop import runner
from loop.db import DB
from loop.evaluate import forbidden_paths
from loop.gitutil import git, slugify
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


class TempRepoTest(unittest.TestCase):
    """Full loop against a throwaway git repo, gate steps stubbed off
    except forbidden-paths + a stub asset guard."""

    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.tmp, ignore_errors=True)
        (self.tmp / "loop" / "attempts").mkdir(parents=True)
        (self.tmp / "docs").mkdir()
        (self.tmp / "tools").mkdir()
        shutil.copy(REAL_LOOP / "prompt.md", self.tmp / "loop" / "prompt.md")
        guard = self.tmp / "tools" / "check-no-assets.sh"
        guard.write_text("#!/bin/sh\necho ok\n")
        guard.chmod(0o755)
        (self.tmp / ".gitignore").write_text(
            "loop/loop.db\nloop/logs/\nloop/.lock\nloop/.baseline-dist/\n")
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
        steps = {e["step"]: e["status"] for e in detail["evaluations"]}
        self.assertEqual(steps["forbidden-paths"], "pass")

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

    def test_forbidden_asset_blocks_merge(self):
        script = ("import pathlib;"
                  "pathlib.Path('evil.pk3').write_bytes(b'x')")
        cfg = self.cfg(command=[sys.executable, "-c", script])
        result = runner.run_once(agent="custom", cfg=cfg)
        self.assertEqual(result["outcome"], "eval_failed")
        self.assertFalse((self.tmp / "evil.pk3").exists())  # back on main
        branches = git(self.tmp, "branch", "--list",
                       result["branch"]).stdout
        self.assertIn(result["branch"], branches)  # kept for history

    def test_dirty_tree_refused(self):
        (self.tmp / "README.md").write_text("dirty\n")
        with self.assertRaises(SystemExit):
            runner.run_once(agent="dry-run", cfg=self.cfg())


if __name__ == "__main__":
    unittest.main()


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
        self.assertAlmostEqual(m["ours_share_pct"], 61.538, places=2)
        rows = [{"attempt_id": "a1", "recorded_at": "t",
                 "proxy_pct": m["proxy_pct"], "measured_pct": 50.0}]
        write_chart(rows, tmp / "p.csv", tmp / "p.svg")
        self.assertIn("50.0", (tmp / "p.csv").read_text())
        self.assertIn("<svg", (tmp / "p.svg").read_text())
