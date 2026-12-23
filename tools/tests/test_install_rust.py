"""tools/install-rust.sh against a stub rustup (no network, no real install).

  python3 -m unittest discover tools/tests -v

The stub logs every rustup argv to a file and answers `rustup run` with the
version given in STUB_RUSTC. The pin is read from binder/rust-toolchain.toml,
so these tests fail if the script stops deriving its arguments from the pin.
"""
import os
import stat
import subprocess
import tempfile
import tomllib
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "tools" / "install-rust.sh"
PIN = tomllib.loads((ROOT / "binder" / "rust-toolchain.toml").read_text())["toolchain"]

STUB = """#!/usr/bin/env bash
echo "$*" >> "$STUB_LOG"
if [ "$1" = run ]; then
    echo "rustc ${STUB_RUSTC:-0.0.0 (stub)}"
fi
exit "${STUB_EXIT:-0}"
"""


class InstallRustTest(unittest.TestCase):
    def setUp(self):
        self._t = tempfile.TemporaryDirectory()
        self.addCleanup(self._t.cleanup)
        self.bin = Path(self._t.name) / "bin"
        self.bin.mkdir()
        stub = self.bin / "rustup"
        stub.write_text(STUB)
        stub.chmod(stub.stat().st_mode | stat.S_IEXEC)
        self.log = Path(self._t.name) / "rustup.log"

    def run_script(self, rustc_version=None, extra_env=None):
        env = dict(os.environ)
        env["PATH"] = f"{self.bin}{os.pathsep}{env['PATH']}"
        env["STUB_LOG"] = str(self.log)
        env["STUB_RUSTC"] = rustc_version or f"{PIN['channel']} (stub)"
        env.update(extra_env or {})
        return subprocess.run(["bash", str(SCRIPT)], cwd=ROOT, env=env,
                              capture_output=True, text=True)

    def calls(self):
        return self.log.read_text().splitlines() if self.log.exists() else []

    def expected_install(self):
        args = ["toolchain", "install", PIN["channel"], "--profile", PIN["profile"]]
        for c in PIN["components"]:
            args += ["-c", c]
        for t in PIN["targets"]:
            args += ["-t", t]
        return " ".join(args)

    def test_install_passes_pinned_channel_components_and_targets(self):
        r = self.run_script()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(self.expected_install(), self.calls())
        # Never the bare form that older rustup rejects.
        self.assertNotIn("toolchain install", self.calls())

    def test_rerun_is_idempotent(self):
        first = self.run_script()
        self.log.unlink()
        second = self.run_script()
        self.assertEqual(first.returncode, 0, first.stderr)
        self.assertEqual(second.returncode, 0, second.stderr)
        self.assertEqual(self.calls()[0], self.expected_install())

    def test_verifies_binder_resolves_pinned_rustc(self):
        r = self.run_script()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(f"run {PIN['channel']} rustc --version", self.calls())
        self.assertIn(f"rust: rustc {PIN['channel']} ", r.stdout)

    def test_wrong_rustc_version_fails(self):
        r = self.run_script(rustc_version="0.0.1 (wrong)")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("expected rustc", r.stderr)

    def test_install_failure_fails(self):
        r = self.run_script(extra_env={"STUB_EXIT": "1"})
        self.assertNotEqual(r.returncode, 0)

    def test_missing_rustup_fails_with_hint(self):
        # Hide the stub; keep system PATH but no rustup in it.
        env = dict(os.environ)
        env["PATH"] = "/usr/bin:/bin"
        r = subprocess.run(["bash", str(SCRIPT)], cwd=ROOT, env=env,
                           capture_output=True, text=True)
        if subprocess.run(["bash", "-c", "PATH=/usr/bin:/bin command -v rustup"],
                          capture_output=True).returncode == 0:
            self.skipTest("rustup lives in /usr/bin on this host")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("rustup not found", r.stderr)


if __name__ == "__main__":
    unittest.main()
