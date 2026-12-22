"""tools/corpus.py: list parsing, record refusal, diff summarizer.

  python3 -m unittest discover tools/tests -v

No browser runs: synthetic corpus.toml/goldens.lock/golden dirs in a
throwaway tree, and session output strings copied from the checks'
real first-difference lines.
"""
import hashlib
import importlib.util
import io
import json
import tempfile
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("corpus_tool",
                                              ROOT / "tools/corpus.py")
corpus = importlib.util.module_from_spec(spec)
spec.loader.exec_module(corpus)

CORPUS_TOML = """
corpus_version = 2

[budgets]
corpus = 360
checks = 900

[sessions.demo]
golden_source = "t0-reference"
id = "S1"
channels = ["state", "sound", "screenshots"]

[sessions.ffa]
golden_source = "main-v2"
id = "S2"
replaces = ["bot-match", "qvm-traps game"]
channels = ["entities", "usercmds", "bot-goals", "game-trap-trace",
            "packets"]

[sessions.scenes]
golden_source = "main-v2"
id = "S7"
replaces = ["renderer-scenes"]
channels = ["pictures"]
"""


def sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


class CorpusTreeTest(unittest.TestCase):
    """A synthetic checkout: corpus.toml, lock, cache, dist."""

    def setUp(self):
        self._t = tempfile.TemporaryDirectory()
        self.addCleanup(self._t.cleanup)
        self.root = Path(self._t.name)
        base = self.root / "harness/corpus"
        base.mkdir(parents=True)
        (base / "corpus.toml").write_text(CORPUS_TOML)
        pack = self.root / "dist/baseoa/harness.pk3"
        pack.parent.mkdir(parents=True)
        pack.write_bytes(b"pack")
        (self.root / "dist/ioquake3.wasm").write_bytes(b"wasm")
        self.goldens = {
            "demo": {"ledger.jsonl": b'{"type": "state", "frame": 30}\n'},
            "ffa": {"golden.json": b"{}\n"},
            "scenes": {"golden.json": b'{"scenes": {}}\n'},
        }
        lock_sessions = {}
        for name, files in self.goldens.items():
            golden = self.root / "loop/.gate-cache/corpus/v2" / name
            golden.mkdir(parents=True)
            lock_sessions[name] = {}
            for fname, data in files.items():
                (golden / fname).write_bytes(data)
                lock_sessions[name][fname] = sha(data)
        lock = {
            "corpus_version": 2,
            "reference_commit": "a" * 40,
            "main_recorded_commit": "b" * 40,
            "golden_sources": {"demo": "t0-reference", "ffa": "main-v2",
                               "scenes": "main-v2"},
            "pack_sha256": sha(b"pack"),
            "sessions": lock_sessions,
        }
        (base / "goldens.lock").write_text(json.dumps(lock))

    def main(self, *argv):
        out, err = io.StringIO(), io.StringIO()
        code = corpus.main([*argv, "--root", str(self.root)],
                           out=out, err=err)
        return code, out.getvalue(), err.getvalue()


class ListTest(CorpusTreeTest):
    def test_list_rows(self):
        parsed, lock = corpus.load_corpus(self.root)
        rows = corpus.session_rows(parsed, lock, {"ffa": 123.4})
        self.assertEqual([r["id"] for r in rows], ["S1", "S2", "S7"])
        demo, ffa, _ = rows
        self.assertEqual(demo["name"], "demo")
        self.assertEqual(demo["channels"],
                         ["state", "sound", "screenshots"])
        self.assertEqual(demo["replaces"], [])
        self.assertEqual(demo["golden_source"], "t0-reference")
        self.assertEqual(demo["golden_files"], ["ledger.jsonl"])
        self.assertEqual(demo["budget_s"], 360)
        self.assertEqual(ffa["replaces"],
                         ["bot-match", "qvm-traps game"])
        self.assertEqual(ffa["measured_s"], 123.4)

    def test_list_cli_and_json(self):
        code, out, _ = self.main("list")
        self.assertEqual(code, 0)
        self.assertIn("S2 ffa", out)
        self.assertIn("golden_source: main-v2", out)
        self.assertIn("golden files (1): golden.json", out)
        code, out, _ = self.main("list", "--json")
        self.assertEqual(code, 0)
        data = json.loads(out)
        self.assertEqual(data["corpus_version"], 2)
        self.assertEqual(data["budgets"], {"corpus": 360,
                                           "checks": 900})
        self.assertEqual([s["name"] for s in data["sessions"]],
                         ["demo", "ffa", "scenes"])

    def test_resolve_by_id_and_name(self):
        parsed, _ = corpus.load_corpus(self.root)
        self.assertEqual(corpus.resolve_sessions(parsed, ["S1", "ffa",
                                                          "s1"]),
                         ["demo", "ffa"])
        with self.assertRaises(corpus.SetupError):
            corpus.resolve_sessions(parsed, ["S9"])


class VerifyTest(CorpusTreeTest):
    def test_verify_clean(self):
        code, out, _ = self.main("verify")
        self.assertEqual(code, 0)
        self.assertIn("all goldens match goldens.lock", out)

    def test_verify_lists_missing_and_mismatched(self):
        golden = self.root / "loop/.gate-cache/corpus/v2/ffa"
        (golden / "golden.json").write_bytes(b"tampered")
        (self.root / "loop/.gate-cache/corpus/v2/demo"
         / "ledger.jsonl").unlink()
        code, out, _ = self.main("verify")
        self.assertEqual(code, 1)
        self.assertIn("ffa: golden file golden.json hash mismatch", out)
        self.assertIn("demo: missing golden file ledger.jsonl", out)


class RecordRefusalTest(CorpusTreeTest):
    def test_refuses_without_flag_and_reason(self):
        with mock.patch.object(corpus, "_loop_cli") as loop_cli:
            code, _, err = self.main("record", "--all")
        self.assertEqual(code, 2)
        self.assertIn("--i-know-this-moves-the-golden", err)
        self.assertIn("--reason", err)
        self.assertIn("Nothing was touched", err)
        loop_cli.assert_not_called()

    def test_refuses_flag_without_reason_and_vice_versa(self):
        for argv in (("record", "--all",
                      "--i-know-this-moves-the-golden"),
                     ("record", "--all", "--reason", "because"),
                     ("record", "--all",
                      "--i-know-this-moves-the-golden",
                      "--reason", "   ")):
            with mock.patch.object(corpus, "_loop_cli") as loop_cli:
                code, _, err = self.main(*argv)
            self.assertEqual(code, 2, argv)
            self.assertIn("record refused", err)
            loop_cli.assert_not_called()

    def test_refuses_per_session_even_with_flag_and_reason(self):
        with mock.patch.object(corpus, "_loop_cli") as loop_cli:
            code, _, err = self.main(
                "record", "ffa", "--i-know-this-moves-the-golden",
                "--reason", "bot goals changed on purpose")
        self.assertEqual(code, 2)
        self.assertIn("per-session record is not supported", err)
        self.assertIn("whole corpus", err)
        loop_cli.assert_not_called()

    def test_record_all_with_flag_and_reason_goes_through_loop(self):
        with mock.patch.object(corpus, "_loop_cli",
                               return_value=0) as loop_cli:
            code, out, _ = self.main(
                "record", "--all", "--i-know-this-moves-the-golden",
                "--reason", "harness tap added a field")
        self.assertEqual(code, 0)
        loop_cli.assert_called_once_with(self.root.resolve(),
                                         ["corpus", "record"])
        self.assertIn("Reason: harness tap added a field", out)
        self.assertIn("corpus.toml + harness/corpus/goldens.lock",
                      out)
        self.assertIn("not bumped for you", out)


class DiffSummarizerTest(unittest.TestCase):
    def setUp(self):
        self._t = tempfile.TemporaryDirectory()
        self.addCleanup(self._t.cleanup)
        self.golden = Path(self._t.name) / "golden"
        self.out = Path(self._t.name) / "out"
        self.golden.mkdir()
        self.out.mkdir()

    def write_json(self, base, name, data):
        path = base / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(data))
        return path

    def test_summary_json_artifact_first_key_path(self):
        self.write_json(self.golden, "network-schedule-summary.json",
                        {"counts": {"impaired": {"pkt": 480}},
                         "stats": {"drainedTick": 343}})
        self.write_json(self.out / "network-schedule",
                        "network-schedule-summary.json",
                        {"counts": {"impaired": {"pkt": 481}},
                         "stats": {"drainedTick": 343}})
        lines = corpus.summarize_diff("netsched", self.golden,
                                      self.out, "FAIL somewhere")
        self.assertEqual(len(lines), 1)
        self.assertIn("[decoded-snapshots]", lines[0])
        self.assertIn(".counts.impaired.pkt: golden 480 != "
                      "candidate 481", lines[0])

    def test_summary_float_within_tolerance_is_not_first(self):
        golden = {"stats": {"a": 1.0, "b": 2}}
        candidate = {"stats": {"a": 1.0005, "b": 3}}
        self.assertEqual(
            corpus.first_diff(golden, candidate, rel_tol=True),
            ".stats.b: golden 2 != candidate 3")

    def test_traps_summary_artifact(self):
        self.write_json(self.golden, "qvm-traps-game-summary.json",
                        {"lines": 10, "traps": {"Print": 3}})
        self.write_json(self.out, "qvm-traps-game-summary.json",
                        {"lines": 10, "traps": {"Print": 4}})
        lines = corpus.summarize_diff(
            "ffa", self.golden, self.out,
            "ffa qvm-traps game summary differs in traps: "
            "golden {'Print': 3} != candidate {'Print': 4}")
        self.assertEqual(len(lines), 1)
        self.assertIn("[game-trap-trace]", lines[0])
        self.assertIn(".traps.Print: golden 3 != candidate 4", lines[0])

    def test_ledger_first_divergence_frame_and_field(self):
        golden = [
            {"type": "sound", "frame": 0, "file": "a.wav"},
            {"type": "state", "frame": 30,
             "player": {"origin": [1.0, 2.0, 3.0], "health": 100}},
            {"type": "state", "frame": 60, "player": {"health": 90}},
        ]
        candidate = [
            {"type": "sound", "frame": 0, "file": "a.wav"},
            # Within the 1e-3 ledger tolerance: not the divergence.
            {"type": "state", "frame": 30,
             "player": {"origin": [1.0005, 2.0, 3.0], "health": 99}},
            {"type": "state", "frame": 60, "player": {"health": 1}},
        ]
        (self.golden / "ledger.jsonl").write_text(
            "".join(json.dumps(e) + "\n" for e in golden))
        cand = self.out / "candidate"
        cand.mkdir()
        (cand / "ledger.jsonl").write_text(
            "".join(json.dumps(e) + "\n" for e in candidate))
        output = ("ledger: 3 vs 3 events, 2 differences\n"
                  "  ledger[1].player.health: 100 != 99\n"
                  "  seeded-00030.jpg: mean|diff| 0.500, "
                  "pixels>16 0.0010\n"
                  "  seeded-00060.jpg: mean|diff| 3.250, "
                  "pixels>16 0.0100\n"
                  "COMPARE: FAIL\n")
        lines = corpus.summarize_diff("demo", self.golden, self.out,
                                      output)
        self.assertEqual(len(lines), 2)
        self.assertIn("[state] first divergence at ledger event 1 "
                      "(frame golden 30 vs candidate 30), "
                      "field.player.health: golden 100 != "
                      "candidate 99", lines[0])
        self.assertIn("[screenshots] first differing screenshot "
                      "seeded-00060.jpg", lines[1])

    def test_semantic_difference_from_output(self):
        output = ("$ harness/oracles/bot-match/check.py --dist dist\n"
                  "golden match: DIFFERENT .milestones[2].players[0]"
                  ".origin[1]: 12.5 != 13.5\n"
                  "FAIL: not the golden match: .milestones[2]...\n"
                  "BOT MATCH ORACLE: FAIL\n")
        lines = corpus.summarize_diff("ffa", self.golden, self.out,
                                      output)
        self.assertEqual(len(lines), 1)
        self.assertIn("[entities] first divergence (bot-match): "
                      ".milestones[2].players[0].origin[1]", lines[0])

    def test_netsched_summary_difference_from_output(self):
        output = ("$ harness/oracles/network-schedule/check.py\n"
                  "summary golden: DIFFERENT .stats.drainedTick: "
                  "343 != 350\n")
        lines = corpus.summarize_diff("netsched", self.golden,
                                      self.out, output)
        self.assertIn("[decoded-snapshots]", lines[0])
        self.assertIn(".stats.drainedTick: 343 != 350", lines[0])

    def test_synthvm_summary_dict_from_output(self):
        output = ("$ harness/oracles/qvm-opcodes/check.py --dist d\n"
                  "  FAIL: not the summary golden: "
                  "{'counts': {'binary': 46, 'cvfi': 49}, "
                  "'results_sha256': 'aaa'} != "
                  "{'counts': {'binary': 46, 'cvfi': 48}, "
                  "'results_sha256': 'bbb'}\n")
        lines = corpus.summarize_diff("synthvm", self.golden,
                                      self.out, output)
        self.assertEqual(len(lines), 1)
        self.assertIn("[opcode-results]", lines[0])
        self.assertIn(".counts.cvfi: golden 49 != candidate 48",
                      lines[0])

    def test_scenes_first_differing_scene_from_output(self):
        output = ("golden pictures: 9 of 10 match\n"
                  "FAIL: not the golden picture, aggressor-hall: "
                  "mean 4.20, 3.10% off by more than 16\n"
                  "FAIL: not the golden picture, shouse-yard: "
                  "mean 5.00, 4.00% off by more than 16\n")
        lines = corpus.summarize_diff("scenes", self.golden,
                                      self.out, output)
        self.assertIn("[pictures] first differing scene "
                      "aggressor-hall", lines[0])

    def test_output_only_fallback_is_labelled(self):
        lines = corpus.summarize_diff(
            "ctf", self.golden, self.out,
            "coverage: no flag captures\nCTF ORACLE: FAIL\n")
        self.assertIn("output only", lines[0])
        self.assertIn("CTF ORACLE: FAIL", lines[1])


class RunPoolTest(CorpusTreeTest):
    def test_run_sessions_exit_code_and_diff(self):
        parsed, _ = corpus.load_corpus(self.root)
        out = io.StringIO()

        def fake_runner(root, session, dist, golden, out_dir, log,
                        timeout):
            out_dir.mkdir(parents=True, exist_ok=True)
            log.parent.mkdir(parents=True, exist_ok=True)
            if session == "ffa":
                log.write_text(
                    "$ harness/oracles/bot-match/check.py\n"
                    "golden match: DIFFERENT .seed: 1337 != 42\n")
                return 1
            log.write_text("pass\n")
            return 0

        code = corpus.run_sessions(
            self.root, parsed, ["demo", "ffa"], self.root / "dist",
            self.root / "harness/out/corpus", slots=2, timeout=60,
            fail_fast=False, out=out, runner=fake_runner)
        self.assertEqual(code, 1)
        text = out.getvalue()
        self.assertIn("S1 demo: pass", text)
        self.assertIn("S2 ffa: FAIL exit 1", text)
        self.assertIn("first divergence (bot-match): .seed", text)


if __name__ == "__main__":
    unittest.main()
