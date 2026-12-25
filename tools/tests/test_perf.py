"""tools/perf.py percentile/jitter math against known answers.

  python3 -m unittest discover tools/tests -v

Expected values below are computed by hand from the definition
(rank = q * (n - 1), linear interpolation), not by calling the code
under test through another path.
"""
import importlib.util
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("perf", ROOT / "tools/perf.py")
perf = importlib.util.module_from_spec(spec)
spec.loader.exec_module(perf)


class PercentileTest(unittest.TestCase):
    def test_one_to_hundred(self):
        vals = [float(i) for i in range(1, 101)]
        # rank p50 = 49.5 -> between 50 and 51; p95 = 94.05 -> 95.05;
        # p99 = 98.01 -> 99.01.
        self.assertAlmostEqual(perf.percentile(vals, 0.50), 50.5)
        self.assertAlmostEqual(perf.percentile(vals, 0.95), 95.05)
        self.assertAlmostEqual(perf.percentile(vals, 0.99), 99.01)
        self.assertAlmostEqual(perf.percentile(vals, 0.0), 1.0)
        self.assertAlmostEqual(perf.percentile(vals, 1.0), 100.0)

    def test_single_and_empty(self):
        self.assertEqual(perf.percentile([7.0], 0.99), 7.0)
        self.assertTrue(perf.percentile([], 0.5) != perf.percentile([], 0.5))

    def test_frame_stats_with_hitch_tail(self):
        # 90 frames at 10ms, 9 at 20ms, 1 at 100ms (n=100).
        # p50 = 10; p95 rank 94.05 lands inside the 20ms block -> 20;
        # p99 rank 98.01 interpolates 20 -> 100 by 0.01 -> 20.8;
        # jitter = 20.8 - 10 = 10.8; hitch (>2*10) is only the 100.
        st = perf.frame_stats([10.0] * 90 + [20.0] * 9 + [100.0])
        self.assertEqual(st["n"], 100)
        self.assertAlmostEqual(st["p50_ms"], 10.0)
        self.assertAlmostEqual(st["p95_ms"], 20.0)
        self.assertAlmostEqual(st["p99_ms"], 20.8)
        self.assertAlmostEqual(st["jitter_ms"], 10.8)
        self.assertAlmostEqual(st["hitch_rate"], 0.01)
        self.assertAlmostEqual(st["mean_ms"], 11.8)
        self.assertAlmostEqual(st["max_ms"], 100.0)

    def test_frame_stats_unsorted_input(self):
        st = perf.frame_stats([100.0] + [20.0] * 9 + [10.0] * 90)
        self.assertAlmostEqual(st["p99_ms"], 20.8)

    def test_parse_and_trim_frame_times(self):
        console = ["boot", "frame-times-raw n=3 dt=10.00,20.50,30.25",
                   "noise", "frame-times-raw n=2 dt=40.00,50.00"]
        self.assertEqual(perf.parse_frame_times(console),
                         [10.0, 20.5, 30.25, 40.0, 50.0])
        self.assertEqual(
            perf.trim_intervals([1.0, 2.0, 3.0, 4.0, 5.0], 2, 2),
            [3.0, 4.0])
        self.assertEqual(perf.trim_intervals([1.0, 2.0], 0, 0),
                         [1.0, 2.0])


if __name__ == "__main__":
    unittest.main()
