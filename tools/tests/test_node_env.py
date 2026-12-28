import os
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
PINNED = (ROOT / ".nvmrc").read_text().strip()


def run_node_env(env):
    return subprocess.run(
        ["/bin/bash", "-c", ". tools/node-env.sh && node --version"],
        cwd=ROOT, env=env, capture_output=True, text=True, timeout=30,
    )


class NodeEnvTest(unittest.TestCase):
    def base_env(self, home, path):
        return {"HOME": str(home), "PATH": path}

    def test_nvm_node_wins_over_path_node(self):
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp)
            nvm_dir = home / ".nvm"
            fake_bin = home / "fakebin"
            fake_bin.mkdir()
            # A wrong-major Node first on PATH, as emsdk_env.sh would
            # provide, must not become the build Node.
            (fake_bin / "node").write_text("#!/bin/sh\necho v22.0.0\n")
            (fake_bin / "node").chmod(0o755)
            nvm_dir.mkdir()
            (nvm_dir / "nvm.sh").write_text(
                "nvm() {\n"
                f'  [ "$1" = use ] && PATH="{fake_bin}-nvm:$PATH"\n'
                "}\n"
            )
            nvm_bin = home / "fakebin-nvm"
            nvm_bin.mkdir()
            (nvm_bin / "node").write_text(
                f"#!/bin/sh\necho v{PINNED}.0.0\n")
            (nvm_bin / "node").chmod(0o755)
            env = self.base_env(home, f"{fake_bin}:/usr/bin:/bin")
            result = run_node_env(env)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(result.stdout.strip(), f"v{PINNED}.0.0")

    def test_missing_pinned_node_fails_clearly(self):
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp)
            nvm_dir = home / ".nvm"
            nvm_dir.mkdir()
            (nvm_dir / "nvm.sh").write_text("nvm() { return 1; }\n")
            # Empty nvm plus no matching Node on PATH fails clearly.
            empty = home / "empty"
            empty.mkdir()
            env = self.base_env(home, str(empty))
            result = run_node_env(env)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("required for the host shell tests", result.stderr)
            self.assertIn("./tools/setup.sh", result.stderr)

    def test_no_nvm_no_node_fails_clearly(self):
        with tempfile.TemporaryDirectory() as tmp:
            empty = Path(tmp) / "empty"
            empty.mkdir()
            env = self.base_env(Path(tmp), str(empty))
            result = run_node_env(env)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("required for the host shell tests", result.stderr)
            self.assertIn("do not source emsdk_env.sh", result.stderr)

    def test_ci_reads_same_pin(self):
        workflow = (ROOT / ".github/workflows/build.yml").read_text()
        self.assertIn("actions/setup-node@v4", workflow)
        self.assertIn("node-version-file: .nvmrc", workflow)

    def test_setup_emsdk_is_optional(self):
        setup = (ROOT / "tools/setup.sh").read_text()
        self.assertIn("--with-emsdk", setup)
        self.assertIn("nvm install", setup)
        build = (ROOT / "tools/build-host-web.sh").read_text()
        self.assertIn(". tools/node-env.sh", build)
        self.assertNotIn("emsdk", build)


if __name__ == "__main__":
    unittest.main()
