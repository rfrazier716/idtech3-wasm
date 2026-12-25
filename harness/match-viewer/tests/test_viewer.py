"""Unit tests for the match viewer loader + aggregation.

Plain tool test suite, not a harness check: this tool gates
no product behavior, its inputs are synthetic records, and
the guardrail check-spec machinery (crates, expiry,
--negative-test) exists for behavior the corpus cannot
observe in the product. The negative cases live here as
tests instead: unknown schema, corrupt line, missing
record, and bad CLI input all fail loudly.
"""
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
TOOL = HERE.parent
sys.path.insert(0, str(TOOL))

from aggregate import aggregate_runs, wilson_ci  # noqa: E402
from records import RecordError, load_record, load_runs  # noqa: E402


def write_record(dirpath, roster, scores, deaths, ticks=40,
                 seed=7, schema=1, mover=True):
    dirpath.mkdir(parents=True, exist_ok=True)
    lines = [{"t": "meta", "schema": schema, "map": "aggressor",
              "seed": seed, "ticks": ticks, "gametype": 0,
              "record": "per-tick", "roster": roster}]
    for tick in range(1, ticks + 1):
        for seat in range(len(roster)):
            # Seat 0 stands still (stuck proxy), others move.
            x = 0.0 if seat == 0 or not mover else tick * 20.0
            score = scores[seat] if tick == ticks else (
                1 if seat == 1 and tick >= 10 else 0)
            lines.append({
                "t": "bot", "tick": tick, "c": seat,
                "o": [x, seat * 100.0, 0.0],
                "v": [0.0 if seat == 0 else 400.0, 0.0, 0.0],
                "a": [0.0, 90.0, 0.0], "hp": 100, "armor": 50,
                "weap": 7 if tick < 20 else 5, "score": score})
    lines.append({"t": "summary", "ticks": ticks, "scores": scores,
                  "deaths": deaths, "score_sum": sum(scores),
                  "path_units": [100] * len(roster),
                  "record_hash": "abc"})
    path = dirpath / "record.jsonl"
    path.write_text("\n".join(json.dumps(x) for x in lines) + "\n")
    return path


MIXED = [{"name": "a", "skill": 3, "lib": "c"},
         {"name": "b", "skill": 3, "lib": "rust"},
         {"name": "c", "skill": 4, "lib": "c"},
         {"name": "d", "skill": 4, "lib": "rust"}]


class LoaderTests(unittest.TestCase):
    def test_single_and_sweep_enumeration(self):
        with tempfile.TemporaryDirectory() as td:
            td = Path(td)
            write_record(td / "one", MIXED, [1, 2, 3, 4], [4, 3, 2, 1])
            runs, skipped = load_runs([td / "one"])
            self.assertEqual(len(runs), 1)
            self.assertEqual(skipped, [])
            self.assertTrue(runs[0].has_rows)

            sweep = td / "sweep"
            for i in range(2):
                write_record(sweep / f"match-{i:04d}", MIXED,
                             [1, 1, 1, 1], [1, 1, 1, 1], seed=10 + i)
            (sweep / "sweep-summary.json").write_text(json.dumps({
                "schema": 1, "per_match": [
                    {"index": 0, "seed": 10, "status": "ok",
                     "out": "match-0000",
                     "record": "match-0000/record.jsonl"},
                    {"index": 1, "seed": 11, "status": "ok",
                     "out": "match-0001",
                     "record": "match-0001/record.jsonl"},
                    {"index": 2, "seed": 12, "status": "failed",
                     "out": "match-0002",
                     "record": "match-0002/record.jsonl"}]}))
            runs, skipped = load_runs([sweep])
            self.assertEqual([r.seed for r in runs], [10, 11])
            self.assertEqual(len(skipped), 1)

    def test_unknown_schema_fails_loudly(self):
        with tempfile.TemporaryDirectory() as td:
            path = write_record(Path(td) / "x", MIXED, [0] * 4,
                                [0] * 4, schema=99)
            with self.assertRaisesRegex(RecordError, "unknown record schema 99"):
                load_record(path)

    def test_corrupt_and_missing_fail_loudly(self):
        with tempfile.TemporaryDirectory() as td:
            td = Path(td)
            bad = td / "record.jsonl"
            bad.write_text('{"t":"meta","schema":1,"map":"m",'
                           '"seed":1,"ticks":1,"roster":[]}\nnot json\n')
            with self.assertRaisesRegex(RecordError, "corrupt JSON"):
                load_record(bad)
            with self.assertRaisesRegex(RecordError, "no such"):
                load_runs([td / "nope"])
            empty = td / "empty"
            empty.mkdir()
            with self.assertRaisesRegex(RecordError, "no record"):
                load_runs([empty])


class AggregateTests(unittest.TestCase):
    def test_mixed_lib_split_and_ci(self):
        with tempfile.TemporaryDirectory() as td:
            td = Path(td)
            write_record(td / "m1", MIXED, [10, 12, 8, 14],
                         [12, 9, 11, 8], seed=1)
            write_record(td / "m2", MIXED, [9, 11, 10, 12],
                         [10, 10, 9, 9], seed=2)
            runs, _ = load_runs([td / "m1", td / "m2"])
            agg = aggregate_runs(runs)
            self.assertTrue(agg["mixed_lib"])
            self.assertEqual(agg["score_sum"], 86)
            self.assertEqual(agg["by_lib"]["c"]["score"], 37)
            self.assertEqual(agg["by_lib"]["rust"]["score"], 49)
            self.assertAlmostEqual(
                agg["by_lib"]["rust"]["score_share"], 49 / 86, places=3)
            ci = agg["by_lib"]["rust"]["score_share_ci95"]
            self.assertLess(ci[0], 49 / 86)
            self.assertGreater(ci[1], 49 / 86)
            self.assertEqual(agg["by_lib"]["c"]["slots"], 4)
            self.assertIn("aggressor", agg["heat_maps"])

    def test_single_lib_has_no_contrast_ci(self):
        with tempfile.TemporaryDirectory() as td:
            roster = [dict(m, lib="c") for m in MIXED]
            write_record(Path(td) / "m", roster, [1, 2, 3, 4],
                         [4, 3, 2, 1])
            runs, _ = load_runs([Path(td) / "m"])
            agg = aggregate_runs(runs)
            self.assertFalse(agg["mixed_lib"])
            self.assertEqual(agg["by_lib"]["c"]["score_share"], 1.0)
            self.assertIsNone(agg["by_lib"]["c"]["score_share_ci95"])

    def test_derived_bot_stats(self):
        with tempfile.TemporaryDirectory() as td:
            write_record(Path(td) / "m", MIXED, [0, 5, 0, 0],
                         [1, 1, 1, 1])
            runs, _ = load_runs([Path(td) / "m"])
            bots = aggregate_runs(runs)["per_run"][0]["bots"]
            # Seat 1 scores first at tick 10 = 0.5 s.
            self.assertEqual(bots[1]["time_to_first_frag_s"], 0.5)
            self.assertIsNone(bots[0]["time_to_first_frag_s"])
            # Seat 0 never moves: stuck proxy fires; seat 1 moves.
            self.assertGreater(bots[0]["stuck_proxy"]["episodes"], 0)
            self.assertEqual(bots[1]["stuck_proxy"]["episodes"], 0)
            self.assertEqual(bots[0]["weapon_seconds"]["railgun"], 0.95)
            self.assertEqual(bots[0]["health"]["median"], 100)

    def test_wilson_edges(self):
        self.assertIsNone(wilson_ci(0, 0))
        lo, hi = wilson_ci(50, 100)
        self.assertLess(lo, 0.5)
        self.assertGreater(hi, 0.5)


class CliTests(unittest.TestCase):
    def run_cli(self, *argv):
        return subprocess.run(
            [sys.executable, str(TOOL / "viewer.py"), *argv],
            capture_output=True, text=True)

    def test_aggregate_json_and_bad_input(self):
        with tempfile.TemporaryDirectory() as td:
            write_record(Path(td) / "m", MIXED, [1, 2, 3, 4],
                         [4, 3, 2, 1])
            ok = self.run_cli("aggregate", str(Path(td) / "m"), "--json")
            self.assertEqual(ok.returncode, 0, ok.stderr)
            self.assertEqual(json.loads(ok.stdout)["score_sum"], 10)
            bad = self.run_cli("aggregate", str(Path(td) / "missing"))
            self.assertNotEqual(bad.returncode, 0)
            self.assertIn("error:", bad.stderr)

    def test_build_self_contained(self):
        with tempfile.TemporaryDirectory() as td:
            td = Path(td)
            write_record(td / "m", MIXED, [1, 2, 3, 4], [4, 3, 2, 1])
            out = td / "viewer"
            res = self.run_cli("build", str(td / "m"), "--out", str(out),
                               "--pack", str(td / "nope.pk3"))
            self.assertEqual(res.returncode, 0, res.stderr)
            html = (out / "index.html").read_text()
            self.assertIn("match viewer", html)
            self.assertNotIn("http://", html)
            self.assertNotIn("https://", html)
            self.assertTrue((out / "data.json").is_file())

    def test_template_bounds_not_spread(self):
        # Regression: bounds() spread every frame point of every run
        # into Math.min(...xs), which throws RangeError past ~20 runs
        # and leaves the page dead (found on a 32-match sweep).
        template = (Path(__file__).resolve().parent.parent
                    / "template.html").read_text()
        self.assertNotIn("Math.min(...", template.replace(
            "Math.min(...) throws", ""))
        self.assertNotIn("Math.max(...", template)


if __name__ == "__main__":
    unittest.main()
