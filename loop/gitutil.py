"""Small git helpers. All subprocess, no shell, repo-root relative."""
import re
import subprocess
from pathlib import Path


def git(root: Path, *args, check=True, timeout=120):
    r = subprocess.run(["git", "-C", str(root), *args],
                       capture_output=True, text=True, timeout=timeout)
    if check and r.returncode != 0:
        raise RuntimeError(f"git {' '.join(args)} failed: {r.stderr.strip()}")
    return r


def current_branch(root: Path) -> str:
    return git(root, "rev-parse", "--abbrev-ref", "HEAD").stdout.strip()


def head_sha(root: Path) -> str:
    return git(root, "rev-parse", "HEAD").stdout.strip()


def is_dirty(root: Path) -> bool:
    return bool(git(root, "status", "--porcelain").stdout.strip())


def slugify(text: str, maxlen=40) -> str:
    slug = re.sub(r"[^a-z0-9]+", "-", text.lower()).strip("-")
    return (slug[:maxlen].strip("-") or "task")


def changed_files(root: Path, base: str, head="HEAD"):
    out = git(root, "diff", "--name-only", f"{base}...{head}").stdout
    return [l for l in out.splitlines() if l.strip()]
