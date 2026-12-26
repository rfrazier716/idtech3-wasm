import random
import sys
import unittest
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).parents[1]))
import eval as ev  # noqa: E402


class TestEval(unittest.TestCase):
    def test_pair_matched(self):
        skills = [2, 3, 4, 5, 3, 4, 2, 5]
        for seed in range(50):
            libs, rust = ev.assignment(random.Random(seed), "mixed")
            self.assertEqual(sorted(skills[i] for i in rust), [2, 3, 4, 5])
            self.assertEqual(libs.count("rust"), 4)

    def test_null_all_c(self):
        libs, rust = ev.assignment(random.Random(1), "null")
        self.assertEqual(libs, ["c"] * 8)
        self.assertEqual(len(rust), 4)

    def test_ctf_one_rust_per_team(self):
        for seed in range(50):
            libs, rust = ev.ctf_assignment(random.Random(seed))
            self.assertEqual(len([i for i in rust if i in (0, 2)]), 1)
            self.assertEqual(len([i for i in rust if i in (1, 3)]), 1)

    def test_share_ci_detects_skew(self):
        matches = [{"rust_frag": 30, "c_frag": 10}] * 20
        r = ev.share_ci(matches, "rust_frag", "c_frag",
                        np.random.default_rng(0))
        self.assertAlmostEqual(r["share"], 0.75)
        self.assertFalse(r["in_band"])

    def test_sizing(self):
        s = ev.sizing(2.0, 80)
        self.assertGreater(s["raw_frags_needed"],
                           s["effective_frags_needed"])


if __name__ == "__main__":
    unittest.main()
