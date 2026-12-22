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
PROTECTED_FILES = ("tools/check-no-assets.sh", "tools/profile.py",
                   "tools/sanity.py")
# Attempts and docs are not gate code.
UNPROTECTED_PREFIXES = ("loop/attempts/",)
UNPROTECTED_FILES = ("harness/README.md", "loop/README.md")
# A candidate may add harness/checks/<new slice>/. Once merged, a
# check judges later candidates, so from then on it is gate code.
CHECKS = "harness/checks/"
CHECK_SPEC = "check.json"
# Pre-rename location (2026-12-22): a replay judging an old candidate
# with this gate, or a candidate branched before the rename, still has
# its checks here. Read-only fallback; new checks go in CHECKS.
LEGACY_CHECKS = "harness/oracles/"
LEGACY_CHECK_SPEC = "oracle.json"
CHECK_DIRS = (CHECKS, LEGACY_CHECKS)


def _check_dir_of(f: str, merged) -> bool:
    """True if `f` is inside a candidate-added check directory."""
    for base in CHECK_DIRS:
        name, slash, _ = f.removeprefix(base).partition("/")
        if f.startswith(base) and slash and name not in merged:
            return True
    return False


def protected_changes(root: Path, baseline_sha: str):
    """Gate files the candidate added, modified, deleted or renamed."""
    # --no-renames: otherwise a moved file is listed only at its new path.
    out = git(root, "diff", "--name-only", "--no-renames",
              f"{baseline_sha}...HEAD").stdout
    merged = check_names(root, baseline_sha)
    return [f for f in out.splitlines()
            if (f.startswith(PROTECTED_PREFIXES) or f in PROTECTED_FILES)
            and not f.startswith(UNPROTECTED_PREFIXES)
            and f not in UNPROTECTED_FILES
            and not _check_dir_of(f, merged)]


def check_locations(root: Path, sha: str) -> dict[str, str]:
    """{slice: directory prefix} of the checks in commit `sha`.

    CHECKS wins over the legacy directory for a slice in both."""
    found = {}
    for base in CHECK_DIRS:
        out = git(root, "ls-tree", "-d", "--name-only", sha, "--",
                  base).stdout
        for line in out.splitlines():
            found.setdefault(Path(line).name, base)
    return found


def check_names(root: Path, sha: str) -> list[str]:
    """Slices with a check in commit `sha`."""
    return sorted(check_locations(root, sha))


def corpus_session(text: str) -> str | None:
    """The corpus session a check.json says retired it, or None.

    A merged check whose per-attempt work moved into a corpus session
    (harness/corpus/corpus.toml) carries "corpus_session": "<name>"
    and "commands": []; its negative tests stay in "sweep_commands".
    Raises ValueError on a malformed value."""
    spec = json.loads(text)
    session = spec.get("corpus_session") if isinstance(spec, dict) else None
    if session is not None and not (isinstance(session, str) and session):
        raise ValueError('"corpus_session" must be a session name')
    return session


def check_commands(text: str, key: str = "commands") -> list[list[str]]:
    """Commands of a check.json. Raises ValueError if "commands" is
    missing or empty: a check that checks nothing must not count as
    passed. The one exception is a check retired into the corpus
    ("corpus_session" set), whose "commands" is []. Other keys
    (sweep_commands) may be absent -> []."""
    spec = json.loads(text)
    commands = spec.get(key) if isinstance(spec, dict) else None
    if commands is None and key != "commands":
        return []
    if commands == [] and key == "commands" and corpus_session(text):
        return []
    if not isinstance(commands, list) or not commands or not all(
            isinstance(c, list) and c and all(isinstance(a, str) for a in c)
            for c in commands):
        raise ValueError(f'needs "{key}": a non-empty list of argument '
                         "lists")
    return commands


def check_scope(text: str):
    """(paths, expires) declared by a check.json, either possibly None.

    "paths" scopes the check: it runs per attempt only when the
    candidate diff touches one of these repo-relative prefixes (a
    prefix matches at a "/" or "." boundary, so "rust/render/src/material"
    covers both material.rs and material/). "expires" is the ISO date
    by which the check must be retired into the corpus or renewed.
    Raises ValueError on malformed values."""
    spec = json.loads(text)
    if not isinstance(spec, dict):
        raise ValueError("check.json must be a JSON object")
    paths = spec.get("paths")
    if paths is not None and not (
            isinstance(paths, list) and paths and all(
                isinstance(x, str) and x and not x.startswith("/")
                for x in paths)):
        raise ValueError('"paths" must be a non-empty list of '
                         "repo-relative path prefixes")
    expires = spec.get("expires")
    if expires is not None:
        import datetime
        try:
            datetime.date.fromisoformat(expires)
        except (TypeError, ValueError):
            raise ValueError('"expires" must be an ISO date '
                             "(YYYY-MM-DD)") from None
    return paths, expires


def _path_touched(prefix: str, changed) -> bool:
    p = prefix.rstrip("/")
    return any(f == p or (f.startswith(p) and f[len(p)] in "/.")
               for f in changed)


def check_applies(name: str, paths, changed) -> bool:
    """Does a merged check run against this candidate diff?

    No declared paths (a legacy spec) means it always runs. Otherwise
    it runs only when the diff touches its paths or the check itself.
    Corpus scenarios are law and run every attempt; a per-module
    differential check runs only when its module mutated."""
    if not paths:
        return True
    if any(f.startswith(base + name + "/")
           for base in CHECK_DIRS for f in changed):
        return True
    return any(_path_touched(p, changed) for p in paths)


def load_checks(root: Path, baseline_sha: str, trusted: Path,
                allow_candidate_spec=False, gate_sha: str | None = None,
                changed=None):
    """([(slice, commands, dir)], [scoped-out slice names]).

    Merged deterministic checks come from the trusted checkout (the
    baseline commit, or `gate_sha` when a replay judges an old candidate
    with a newer gate); a merged check that `gate_sha` lacks is taken
    from the baseline, at whichever of harness/checks/ or the legacy
    harness/oracles/ it lives in. A merged check runs its per-attempt
    "commands" only when the candidate diff (baseline...HEAD, or
    `changed`) touches its declared "paths" or the check itself; a
    spec with no "paths" (legacy) always runs. A check retired into a
    corpus session ("corpus_session", empty "commands") is judged by
    the corpus step and skipped here. Slices the candidate adds are
    copied there from HEAD, so that a broken check fails now and not
    after it is merged; they always run "commands" and then
    "sweep_commands" (their negative test, once, in this attempt), and
    must declare "paths" and "expires": no new every-attempt checks.
    A candidate-added check cannot claim a corpus session: it is not
    in the trusted corpus.toml yet.

    allow_candidate_spec covers introducing check.json: only with
    --allow-gate-changes, and only for a merged check that has none."""
    merged_loc = check_locations(root, baseline_sha)
    head_loc = check_locations(root, "HEAD")
    merged = sorted(merged_loc)
    added = [n for n in sorted(head_loc) if n not in merged_loc]
    if added:
        extract(root, "HEAD", trusted,
                [head_loc[n] + n for n in added])
    if gate_sha:
        missing = [n for n in merged
                   if not any((trusted / base / n).is_dir()
                              for base in CHECK_DIRS)]
        if missing:
            extract(root, baseline_sha, trusted,
                    [merged_loc[n] + n for n in missing])
    # A check that reads engine sources finds the candidate's at the
    # usual place relative to itself.
    for name in ("engine", "web", "rust", "binder"):
        link = trusted / name
        if (root / name).is_dir() and not link.is_symlink():
            link.symlink_to(root / name, target_is_directory=True)
    if changed is None:
        changed = git(root, "diff", "--name-only", "--no-renames",
                      f"{baseline_sha}...HEAD").stdout.splitlines()
    checks, skipped = [], []
    for name in merged + added:
        spec_path = next(
            (trusted / base / name / spec_name
             for base in CHECK_DIRS
             for spec_name in (CHECK_SPEC, LEGACY_CHECK_SPEC)
             if (trusted / base / name / spec_name).is_file()), None)
        if spec_path is not None:
            text = spec_path.read_text()
            rel_dir = spec_path.parent.relative_to(trusted).as_posix()
        else:
            text = None
            for base in CHECK_DIRS:
                for spec_name in (CHECK_SPEC, LEGACY_CHECK_SPEC):
                    r = git(root, "show", f"HEAD:{base}{name}/{spec_name}",
                            check=False)
                    if r.returncode == 0:
                        text, rel_dir = r.stdout, base + name
                        break
                if text is not None:
                    break
            if not allow_candidate_spec or text is None:
                raise ValueError(f"{name}: no {CHECK_SPEC}, so the gate "
                                 "cannot run it")
        try:
            commands = check_commands(text)
            paths, expires = check_scope(text)
            if name in added:
                if not paths or not expires:
                    raise ValueError(
                        'a new check must declare "paths" (the module '
                        'prefixes that scope it) and "expires" (an ISO '
                        "date to retire it into the corpus or renew "
                        "it); every-attempt checks are not added any "
                        "more, corpus scenarios are law")
                if corpus_session(text) and not commands:
                    raise ValueError(
                        '"corpus_session" with empty "commands" is only '
                        "for a merged check already in the corpus")
                commands = commands + check_commands(text, "sweep_commands")
            elif corpus_session(text) and not commands:
                continue  # judged by its corpus session, not per attempt
            elif not check_applies(name, paths, changed):
                skipped.append(name)
                continue
            if not commands:
                raise ValueError("no commands to run")
            checks.append((name, commands, rel_dir))
        except ValueError as e:
            raise ValueError(f"{name}/{CHECK_SPEC}: {e}") from e
    return checks, skipped


def private_dir(path: Path) -> Path:
    """Fresh directory that ignores itself, whatever .gitignore says."""
    if path.exists():
        shutil.rmtree(path)
    path.mkdir(parents=True)
    (path / ".gitignore").write_text("*\n")
    return path


def export(root: Path, sha: str, dest: Path, paths) -> Path:
    """Extract `paths` (those that exist) of commit `sha` into a fresh
    dest."""
    return extract(root, sha, private_dir(dest), paths)


def extract(root: Path, sha: str, dest: Path, paths) -> Path:
    present = git(root, "ls-tree", "--name-only", sha, "--",
                  *paths).stdout.split()
    if present:
        r = subprocess.run(["git", "-C", str(root), "archive", sha, "--",
                            *present], capture_output=True, check=True)
        with tarfile.open(fileobj=io.BytesIO(r.stdout)) as tar:
            tar.extractall(dest, filter="data")
    return dest


def trusted_checkout(root: Path, sha: str) -> Path:
    """Gate code of commit `sha` (the baseline; a newer gate commit only
    in `loop gate-regress` replays)."""
    return export(root, sha, root / "loop" / ".gate" / "trusted",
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
