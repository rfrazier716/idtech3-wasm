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


def dirty_files(root: Path) -> list[str]:
    out = git(root, "status", "--porcelain", "-z", "-uall").stdout
    if not out:
        return []
    parts = out.split("\0")
    files = []
    i = 0
    while i < len(parts):
        entry = parts[i]
        if not entry:
            i += 1
            continue
        status = entry[:2]
        files.append(entry[3:])
        i += 2 if ("R" in status or "C" in status) else 1
    return files


def has_staged_changes(root: Path) -> bool:
    return git(root, "diff", "--cached", "--quiet", check=False).returncode != 0


def branch_exists(root: Path, branch: str) -> bool:
    return git(root, "show-ref", "--verify", "--quiet",
               f"refs/heads/{branch}", check=False).returncode == 0


def rev_exists(root: Path, rev: str) -> bool:
    return git(root, "rev-parse", "--verify", "--quiet",
               f"{rev}^{{commit}}", check=False).returncode == 0


def commits_ahead(root: Path, base: str, head: str) -> int:
    return int(git(root, "rev-list", "--count",
                   f"{base}..{head}").stdout.strip())


def is_ancestor(root: Path, ancestor: str, descendant: str) -> bool:
    return git(root, "merge-base", "--is-ancestor", ancestor, descendant,
               check=False).returncode == 0


def merge_in_progress(root: Path) -> bool:
    return git(root, "rev-parse", "--verify", "--quiet",
               "MERGE_HEAD", check=False).returncode == 0


def slugify(text: str, maxlen=40) -> str:
    slug = re.sub(r"[^a-z0-9]+", "-", text.lower()).strip("-")
    return (slug[:maxlen].strip("-") or "task")


def changed_files(root: Path, base: str, head="HEAD"):
    out = git(root, "diff", "--name-only", f"{base}...{head}").stdout
    return [l for l in out.splitlines() if l.strip()]
