"""Gate integrity: what judges a candidate never comes from the candidate.

Four mechanisms, used by loop/evaluate.py and loop/runner.py:

1. Protected paths. A diff touching the harness, the loop, or the
   asset guard fails the gate unless the operator launched the loop
   with --allow-gate-changes. Otherwise a candidate could merge a
   looser gate for the *next* candidate to exploit.
2. Trusted checkout. Harness code, tolerances and the asset guard are
   extracted from the baseline commit's git objects and run from there,
   with or without --allow-gate-changes.
3. Pinned artifacts. The baseline and reference dists are hashed
   before the agent starts; the hashes live in the loop process, and
   are re-checked before comparing.
4. Frozen all-C reference. loop/reference.json pins one commit. Every
   candidate is compared with it as well as with main, so errors that
   are each within tolerance cannot add up across merges.

This protects against mistakes and shortcuts by an agent working in
the same checkout. It is not a sandbox: see loop/README.md.
"""
import hashlib
import io
import json
import shutil
import tarfile
import subprocess
from pathlib import Path

from .gitutil import git

ARTIFACTS = ("ioquake3.html", "ioquake3.js", "ioquake3.wasm",
             "ioquake3-config.json")
PACK = "baseoa/harness.pk3"
# Everything that determines the shipped engine build.
BUILD_INPUTS = ("engine", "web", "rust", "binder", "Cargo.toml",
                "Cargo.lock", "tools/build.sh")

PROTECTED_PREFIXES = ("harness/", "loop/")
PROTECTED_FILES = ("tools/check-no-assets.sh", "tools/profile.py")
# Slices add their oracles here; attempts and docs are not gate code.
UNPROTECTED_PREFIXES = ("harness/oracles/", "loop/attempts/")
UNPROTECTED_FILES = ("harness/README.md", "loop/README.md")


def protected_changes(root: Path, baseline_sha: str):
    """Gate files the candidate added, modified, deleted or renamed."""
    # --no-renames: otherwise a moved file is listed only at its new path.
    out = git(root, "diff", "--name-only", "--no-renames",
              f"{baseline_sha}...HEAD").stdout
    return [f for f in out.splitlines()
            if (f.startswith(PROTECTED_PREFIXES) or f in PROTECTED_FILES)
            and not f.startswith(UNPROTECTED_PREFIXES)
            and f not in UNPROTECTED_FILES]


def private_dir(path: Path) -> Path:
    """Fresh directory that ignores itself, whatever .gitignore says."""
    if path.exists():
        shutil.rmtree(path)
    path.mkdir(parents=True)
    (path / ".gitignore").write_text("*\n")
    return path


def export(root: Path, sha: str, dest: Path, paths) -> Path:
    """Extract `paths` (those that exist) of commit `sha` into dest."""
    private_dir(dest)
    present = git(root, "ls-tree", "--name-only", sha, "--",
                  *paths).stdout.split()
    if present:
        r = subprocess.run(["git", "-C", str(root), "archive", sha, "--",
                            *present], capture_output=True, check=True)
        with tarfile.open(fileobj=io.BytesIO(r.stdout)) as tar:
            tar.extractall(dest, filter="data")
    return dest


def trusted_checkout(root: Path, baseline_sha: str) -> Path:
    return export(root, baseline_sha, root / "loop" / ".gate" / "trusted",
                  ("harness", "loop", "tools"))


def manifest(dist: Path) -> dict:
    """{relative path: sha256} of the files that define a dist."""
    return {name: hashlib.sha256((dist / name).read_bytes()).hexdigest()
            for name in (*ARTIFACTS, PACK) if (dist / name).exists()}


def copy_artifacts(src: Path, dst: Path, pack: Path | None) -> Path:
    private_dir(dst)
    (dst / "baseoa").mkdir()
    for name in ARTIFACTS:
        if (src / name).exists():
            shutil.copy2(src / name, dst / name)
    if pack is not None and pack.exists():
        shutil.copy2(pack, dst / PACK)
    return dst


def load_reference(root: Path, baseline_sha: str, allow_worktree=False):
    """The pin as of the baseline commit, never the candidate's version.

    allow_worktree covers introducing the pin: only with
    --allow-gate-changes, and only if the baseline has none."""
    r = git(root, "show", f"{baseline_sha}:loop/reference.json",
            check=False)
    if r.returncode == 0:
        return json.loads(r.stdout)
    path = root / "loop" / "reference.json"
    if allow_worktree and path.exists():
        return json.loads(path.read_text())
    return None


def _inputs(root: Path, sha: str) -> str:
    return git(root, "ls-tree", sha, "--", *BUILD_INPUTS).stdout


def ensure_reference(root: Path, ref: dict, baseline_sha: str,
                     baseline_dist: Path, build) -> Path:
    """Return loop/.reference-dist for the pinned commit, making it if
    needed. build(source_dir) -> (exit_code, output)."""
    commit = ref["commit"]
    dst = root / "loop" / ".reference-dist"
    stamp = dst / "reference-commit"
    if (stamp.exists() and stamp.read_text() == commit
            and (dst / "ioquake3.wasm").exists()):
        return dst
    if _inputs(root, commit) == _inputs(root, baseline_sha):
        # Main still has the reference's exact build inputs, so main's
        # build is the reference build.
        src = baseline_dist
    else:
        tree = export(root, commit, root / "loop" / ".gate" /
                      "reference-src", BUILD_INPUTS)
        code, out = build(tree)
        if code != 0:
            raise RuntimeError(f"reference build failed:\n{out[-2000:]}")
        src = tree / "dist"
    if not (src / "ioquake3.wasm").exists():
        raise RuntimeError(f"no engine artifacts in {src}")
    copy_artifacts(src, dst, None)
    stamp.write_text(commit)
    return dst
