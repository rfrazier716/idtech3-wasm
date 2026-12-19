"""Stdlib unittest: python3 -m unittest discover loop/tests -v"""
import importlib.util
import json
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))

from loop import runner, usage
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


class TempRepo(unittest.TestCase):
    """Throwaway git repo the full loop can run against."""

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
            "loop/loop.db\nloop/logs/\nloop/.lock\nloop/.baseline-dist/\n"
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

    def test_slice_oracle_can_be_added(self):
        outcome, _ = self.attempt({"harness/oracles/vm/run.py": "x = 1\n"})
        self.assertEqual(outcome, "merged")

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
        self.assertAlmostEqual(m["ours_share_pct"], 61.538, places=2)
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
                              "effort", "cost_usd", "cost_source")],
            ["stub", "claude", "p", "m-high", "high", 1.25, "provider"])
        self.assertGreater(row["agent_duration_s"], 0)
        text = self.summary(result)
        for part in ("model: m-high; effort: high", "$1.2500",
                     "reported by CLI", "not billed"):
            self.assertIn(part, text)
        log = (self.tmp / "loop" / "logs" /
               f"{result['attempt_id']}-agent.log").read_text()
        self.assertTrue(log.startswith("Did the work."))
        self.assertIn("warned", log)

    def test_agy_run_with_override_is_estimated(self):
        result, row, _ = self.run_stub("agy", json.dumps(AGY_JSON),
                                       model="m-low")
        self.assertEqual((row["model"], row["effort"]), ("m-low", "low"))
        self.assertEqual(row["cost_source"], "estimated")
        self.assertIn("ESTIMATED", self.summary(result))

    def test_garbage_output_does_not_break_the_attempt(self):
        result, row, _ = self.run_stub("claude", "boom", code=3)
        self.assertEqual(result["outcome"], "noop")
        self.assertEqual(row["agent_exit"], 3)
        self.assertIsNone(row["cost_usd"])
        self.assertIsNone(row["usage_json"])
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
            self.assertEqual(usage.describe_model(row), "model not recorded")
            self.assertEqual(usage.describe_cost(row), "cost unknown")
            self.assertIn("no attempts", usage.rollup_lines(
                db.cost_rollup())[-1])
            db.close()


if __name__ == "__main__":
    unittest.main()
