"""tools/sanity.py collects every failure, never stops at the first.

  python3 -m unittest discover tools/tests -v

Seeded violations go into a throwaway git repo; only the cheap checks run
(--only), so no cargo or emsdk is needed.
"""
import importlib.util
import io
import json
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("sanity", ROOT / "tools/sanity.py")
sanity = importlib.util.module_from_spec(spec)
spec.loader.exec_module(sanity)


def git(root, *a):
    subprocess.run(["git", *a], cwd=root, check=True, capture_output=True)


class SanityTest(unittest.TestCase):
    def setUp(self):
        self._t = tempfile.TemporaryDirectory()
        self.addCleanup(self._t.cleanup)
        self.root = Path(self._t.name)
        git(self.root, "init", "-b", "main")
        git(self.root, "config", "user.name", "t")
        git(self.root, "config", "user.email", "t@example.com")
        (self.root / "README.md").write_text("x\n")
        git(self.root, "add", "-A")
        git(self.root, "commit", "-m", "init")

    def run_sanity(self, **kw):
        out = io.StringIO()
        n, rows = sanity.run(self.root, out=out, **kw)
        return n, {r[0]: r for r in rows}, out.getvalue()

    def test_clean_tree(self):
        n, rows, _ = self.run_sanity(only={"forbidden-paths", "python-syntax",
                                           "check-specs"})
        self.assertEqual(n, 0)

    def test_all_failures_collected_not_just_first(self):
        (self.root / "evil.pk3").write_bytes(b"x")  # untracked, forbidden
        (self.root / "tools").mkdir()
        (self.root / "tools/bad.py").write_text("def (:\n")
        (self.root / "harness/checks/foo").mkdir(parents=True)
        (self.root / "harness/checks/foo/check.json").write_text(
            json.dumps({"commands": []}))
        n, rows, out = self.run_sanity(
            only={"forbidden-paths", "python-syntax", "check-specs"})
        # pk3, bad.py, empty commands, no paths/expires/provisional_since, no README
        self.assertEqual(n, 7)
        for name in ("forbidden-paths", "python-syntax", "check-specs"):
            self.assertTrue(rows[name][1], name)
        self.assertIn("evil.pk3", out)
        self.assertIn("bad.py", out)
        self.assertIn("FAILED", out)

    def test_only_small_golden_jpegs_are_allowed_beside_docs_images(self):
        goldens = self.root / "harness/e2e/games/g/goldens"
        goldens.mkdir(parents=True)
        (goldens / "ok.jpg").write_bytes(b"x")
        n, _, _ = self.run_sanity(only={"forbidden-paths"})
        self.assertEqual(n, 0)
        (goldens / "big.jpg").write_bytes(b"x" * 262_145)
        (goldens / "wrong.png").write_bytes(b"x")
        (goldens.parent / "beside.jpg").write_bytes(b"x")
        (goldens / "deeper").mkdir()
        (goldens / "deeper/nested.jpg").write_bytes(b"x")
        n, _, out = self.run_sanity(only={"forbidden-paths"})
        self.assertEqual(n, 4, out)
        self.assertNotIn("ok.jpg", out)

    def test_baseline_mode_sees_committed_diff_only(self):
        base = subprocess.run(["git", "rev-parse", "HEAD"], cwd=self.root,
                              capture_output=True, text=True).stdout.strip()
        (self.root / "evil.pk3").write_bytes(b"x")
        git(self.root, "add", "-A")
        git(self.root, "commit", "-m", "c")
        n, _, _ = self.run_sanity(baseline=base, only={"forbidden-paths"})
        self.assertEqual(n, 1)
        n, _, _ = self.run_sanity(only={"forbidden-paths"})  # vs HEAD: clean
        self.assertEqual(n, 0)


    def test_missing_generator_script_fails_generated_docs(self):
        orig = sanity.SCRIPT_DIR
        sanity.SCRIPT_DIR = self.root / "no-tools-here"
        self.addCleanup(setattr, sanity, "SCRIPT_DIR", orig)
        n, rows, out = self.run_sanity(only={"generated-docs"})
        self.assertEqual(n, 2, out)  # both generators missing
        self.assertIn("generator script missing", out)

    def test_quick_skips_cargo(self):
        _, rows, _ = self.run_sanity(quick=True,
                                     only={"cargo-test", "forbidden-paths"})
        self.assertTrue(rows["cargo-test"][3])  # skipped
        self.assertFalse(rows["forbidden-paths"][3])

    def test_crashing_check_is_a_failure(self):
        def boom(ctx):
            raise RuntimeError("boom")
        orig = sanity.CHECKS
        sanity.CHECKS = [("boom", boom, True)]
        self.addCleanup(setattr, sanity, "CHECKS", orig)
        n, _, out = self.run_sanity()
        self.assertEqual(n, 1)
        self.assertIn("crashed", out)

    def test_corpus_check_spec_needs_sweep_commands(self):
        d = self.root / "harness/checks/foo"
        d.mkdir(parents=True, exist_ok=True)
        (d / "README.md").write_text("x\n")
        (d / "check.json").write_text(json.dumps({
            "paths": ["engine/"], "expires": "2099-01-01",
            "provisional_since": "test",
            "corpus_session": "ffa", "commands": [],
            "sweep_commands": [["check.py", "--negative-test"]]}))
        n, _, out = self.run_sanity(only={"check-specs"})
        self.assertEqual(n, 0, out)
        (d / "check.json").write_text(json.dumps({
            "paths": ["engine/"], "expires": "2099-01-01",
            "provisional_since": "test",
            "corpus_session": "ffa", "commands": []}))
        n, _, out = self.run_sanity(only={"check-specs"})
        self.assertEqual(n, 1, out)
        self.assertIn("sweep_commands", out)

    def test_check_spec_needs_paths_expires_and_not_expired(self):
        d = self.root / "harness/checks/foo"
        d.mkdir(parents=True, exist_ok=True)
        (d / "README.md").write_text("x\n")
        (d / "check.json").write_text(json.dumps(
            {"commands": [["check.py"]]}))
        n, _, out = self.run_sanity(only={"check-specs"})
        self.assertEqual(n, 3, out)  # paths, expires, provisional_since
        self.assertIn("paths", out)
        (d / "check.json").write_text(json.dumps({
            "paths": ["rust/render/"], "expires": "2000-01-01",
            "provisional_since": "test", "commands": [["check.py"]]}))
        n, _, out = self.run_sanity(only={"check-specs"})
        self.assertEqual(n, 1, out)
        self.assertIn("expired", out)

    def _spec(self, name, spec):
        d = self.root / "harness/checks" / name
        d.mkdir(parents=True, exist_ok=True)
        (d / "README.md").write_text("x\n")
        (d / "check.json").write_text(json.dumps(spec))

    def _workspace(self):
        (self.root / "rust/render").mkdir(parents=True)
        (self.root / "rust/Cargo.toml").write_text(
            '[workspace]\nmembers = ["render"]\n')
        (self.root / "rust/render/Cargo.toml").write_text(
            '[package]\nname = "idt3-render"\n')

    BASE = {"expires": "2099-01-01", "provisional_since": "test",
            "commands": [["check.py"]]}

    def test_post_graph_tree_enforces_crates_declaration(self):
        self._workspace()
        self._spec("good", {**self.BASE, "crates": ["idt3-render"]})
        n, _, out = self.run_sanity(only={"check-specs"})
        self.assertEqual(n, 0, out)
        # Paths-only beside a crates spec: rejected, with the fix.
        self._spec("legacy", {**self.BASE, "paths": ["rust/render/"]})
        n, _, out = self.run_sanity(only={"check-specs"})
        self.assertEqual(n, 1, out)
        self.assertIn("legacy", out)
        self.assertIn("crates", out)

    def test_post_graph_rejects_unknown_crate_and_paths_beside_crates(self):
        self._workspace()
        self._spec("bad", {**self.BASE, "crates": ["idt3-nope"]})
        n, _, out = self.run_sanity(only={"check-specs"})
        self.assertEqual(n, 1, out)
        self.assertIn("unknown", out)
        self._spec("bad", {**self.BASE, "crates": ["idt3-render"],
                           "paths": ["rust/render/"]})
        n, _, out = self.run_sanity(only={"check-specs"})
        self.assertEqual(n, 1, out)
        self.assertIn("paths", out)

    def test_c_only_fallback_is_explicit(self):
        self._workspace()
        self._spec("good", {**self.BASE, "crates": ["idt3-render"]})
        self._spec("conly", {**self.BASE, "c_only": True,
                             "paths": ["engine/code/server/"]})
        n, _, out = self.run_sanity(only={"check-specs"})
        self.assertEqual(n, 0, out)
        self._spec("conly", {**self.BASE, "c_only": True})
        n, _, out = self.run_sanity(only={"check-specs"})
        self.assertEqual(n, 1, out)
        self.assertIn("c_only", out)

    def test_real_tree_is_clean_of_forbidden_and_syntax(self):
        n, _, out = (lambda o: (*sanity.run(ROOT, out=o,
                     only={"python-syntax", "check-specs"}), o.getvalue()))(
            io.StringIO())
        self.assertEqual(n, 0, out)


if __name__ == "__main__":
    unittest.main()
