"""Locked goldens of the fixed corpus (harness/corpus/).

Goldens are recorded once per corpus version and stored in the gate
cache. S1 comes from the frozen all-C reference build
(loop/reference.json); S2-S8 taps postdate that reference, so their
v2 goldens were recorded once from main HEAD (see corpus.toml
golden_source). Either way the lock, not the source, is what
candidates are judged against.
(loop/.gate-cache/, shared by the primary and pinned-main trees). Their
sha256 is committed in harness/corpus/goldens.lock; the gate refuses
goldens that do not match it, and records them again from the
reference only when the cache is empty, checking the result against the
"""
import hashlib
import json
import shutil
import subprocess
import tomllib
from pathlib import Path

from . import gate
from .gitutil import git

CORPUS_DIR = "harness/corpus"
LOCK = "goldens.lock"


class GoldenError(RuntimeError):
    """Goldens missing, unlocked, or not what the lock says."""


def cache_root(root: Path) -> Path:
    """loop/.gate-cache of the main clone, also from the main tree."""
    common = Path(git(root, "rev-parse", "--path-format=absolute",
                      "--git-common-dir").stdout.strip())
    cache = common.parent / "loop" / ".gate-cache"
    cache.mkdir(parents=True, exist_ok=True)
    ignore = cache / ".gitignore"
    if not ignore.exists():  # ignores itself, whatever .gitignore says
        ignore.write_text("*\n")
    return cache


def load(tree: Path) -> tuple[dict, dict | None]:
    """(corpus.toml, goldens.lock or None) of a checkout."""
    base = tree / CORPUS_DIR
    corpus = tomllib.loads((base / "corpus.toml").read_text())
    lock_path = base / LOCK
    lock = json.loads(lock_path.read_text()) if lock_path.exists() else None
    return corpus, lock


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def fingerprint(golden: Path) -> dict:
    """{relative path: sha256} of every file under the golden dir.

    Record mode leaves only golden artifacts there (session.py cleans
    its scratch), so the whole tree is what the comparison reads. For
    S1 that is the same set as before: ledger.jsonl + screenshots/*.
    console.log (wall-clock timings) and meta.json (dist path) are
    playback byproducts, not compared artifacts, and differ between
    recordings of the same reference, so they are excluded.
    """
    if not golden.is_dir():
        return {}
    skip = {"console.log", "meta.json"}
    return {f.relative_to(golden).as_posix(): sha256(f)
            for f in sorted(golden.rglob("*"))
            if f.is_file() and f.name not in skip}


def golden_dir(root: Path, corpus: dict, session: str) -> Path:
    return (cache_root(root) / "corpus" /
            f"v{corpus['corpus_version']}" / session)


def reference_dist(root: Path, baseline_sha: str, build,
                   allow_worktree=False) -> Path:
    """The frozen all-C reference build, in the shared cache. Built once
    per pinned commit (the stamp file says which)."""
    ref = gate.load_reference(root, baseline_sha, allow_worktree)
    if ref is None:
        raise GoldenError("baseline has no loop/reference.json")
    dst = cache_root(root) / "reference-dist"
    stamp = dst / "reference-commit"
    if (stamp.exists() and stamp.read_text() == ref["commit"]
            and (dst / "ioquake3.wasm").exists()):
        return dst
    tree = gate.export(root, ref["commit"], cache_root(root) /
                       "reference-src", gate.REFERENCE_BUILD_INPUTS)
    code, out = build(tree)
    if code != 0 or not (tree / "dist" / "ioquake3.wasm").exists():
        raise GoldenError(f"reference build failed:\n{out[-2000:]}")
    gate.copy_artifacts(tree / "dist", dst, None,
                        gate.REFERENCE_ARTIFACTS)
    stamp.write_text(ref["commit"])
    shutil.rmtree(tree, ignore_errors=True)
    return dst


def _record(python: str, trusted: Path, session: str, ref: Path,
            pack: Path, out: Path, timeout: int) -> None:
    dist = gate.copy_artifacts(ref, out.parent / f".{session}-dist",
                               pack, gate.REFERENCE_ARTIFACTS)
    try:
        r = subprocess.run(
            [python, str(trusted / CORPUS_DIR / "session.py"), "record",
             "--session", session, "--dist", str(dist), "--out", str(out)],
            cwd=trusted, capture_output=True, text=True, timeout=timeout)
    finally:
        shutil.rmtree(dist, ignore_errors=True)
    if r.returncode != 0:
        raise GoldenError(f"recording {session} failed:\n"
                          + (r.stdout + r.stderr)[-2000:])


def ensure_goldens(root: Path, trusted: Path, baseline_sha: str, pack: Path,
                   python: str, build, timeout: int,
                   allow_worktree=False) -> dict:
    """{session: golden dir}, all matching the trusted goldens.lock.

    Raises GoldenError if the lock is missing, is for another corpus
    version, reference or pack, or a re-recording does not reproduce
    it."""
    corpus, lock = load(trusted)
    if lock is None:
        raise GoldenError(f"no {CORPUS_DIR}/{LOCK}: operator must run "
                          "`python3 -m loop corpus record` and commit it")
    ref = gate.load_reference(root, baseline_sha, allow_worktree)
    if lock.get("corpus_version") != corpus["corpus_version"]:
        raise GoldenError("goldens.lock is for corpus_version "
                          f"{lock.get('corpus_version')}, corpus.toml says "
                          f"{corpus['corpus_version']}")
    if ref is None or lock.get("reference_commit") != ref["commit"]:
        raise GoldenError("goldens.lock was recorded from another "
                          "reference commit than loop/reference.json")
    if lock.get("pack_sha256") != sha256(pack):
        raise GoldenError(f"the pack {pack} is not the one the goldens "
                          "were recorded with (goldens.lock pack_sha256)")
    dirs = {}
    for session in corpus["sessions"]:
        want = lock.get("sessions", {}).get(session)
        if not want:
            raise GoldenError(f"session {session} is not in goldens.lock")
        golden = golden_dir(root, corpus, session)
        if not (golden.is_dir() and fingerprint(golden) == want):
            if corpus["sessions"][session].get(
                    "golden_source", "t0-reference") != "t0-reference":
                raise GoldenError(
                    f"{session} golden missing from the cache and its "
                    f"source is not the t0 reference (taps postdate it), "
                    f"so it cannot be re-recorded here; operator must "
                    f"restore the cache or bump the corpus and record")
            refdist = reference_dist(root, baseline_sha, build,
                                     allow_worktree)
            tmp = golden.with_name(golden.name + ".tmp")
            shutil.rmtree(tmp, ignore_errors=True)
            tmp.parent.mkdir(parents=True, exist_ok=True)
            _record(python, trusted, session, refdist, pack, tmp, timeout)
            got = fingerprint(tmp)
            if got != want:
                shutil.rmtree(tmp, ignore_errors=True)
                raise GoldenError(
                    f"re-recording {session} on the reference does not "
                    "reproduce goldens.lock (nondeterminism, or the "
                    "harness changed without a corpus bump)")
            shutil.rmtree(golden, ignore_errors=True)
            tmp.rename(golden)
        dirs[session] = golden
    return dirs


def record_source(session: str, spec: dict, refdist: Path,
                  maindist: Path) -> Path:
    """Which dist a session records from, by golden_source.

    "t0-reference" is the frozen reference; "main-v<N>" is the
    current tree's dist/ at corpus_version N. Anything else is
    an error, never a silent reference recording: at the v3
    bump the label moved main-v2 -> main-v3 while this check
    still matched the exact string "main-v2", so S2-S8 routed
    to the frozen reference, which has no harness_match tap
    (sv_harness.c HARNESS_MATCH_DONE never prints there), and
    recording ffa failed as "the match did not finish"."""
    source = spec.get("golden_source", "t0-reference")
    if source == "t0-reference":
        return refdist
    if source.startswith("main-"):
        return maindist
    raise GoldenError(
        f"{session}: unknown golden_source {source!r}; "
        f"expected 't0-reference' or 'main-v<N>'")


def record_all(root: Path, pack: Path, python: str, build,
               timeout: int, check_repeat: bool = True) -> dict:
    """Operator: record every session once into the cache and write
    harness/corpus/goldens.lock in the working tree. t0-reference
    sessions record from the frozen reference; main-v<N> sessions
    from the current tree's dist/ (build main first; the lock
    records the commit). With check_repeat, record twice and
    refuse a lock that does not repeat."""
    corpus, _ = load(root)
    sha = git(root, "rev-parse", "HEAD").stdout.strip()
    ref = gate.load_reference(root, sha, allow_worktree=True)
    refdist = reference_dist(root, sha, build, allow_worktree=True)
    maindist = root / "dist"
    # Validate every source before recording anything, so an
    # unknown label fails here, not as a session timeout.
    srcs = {session: record_source(session, spec, refdist, maindist)
            for session, spec in corpus["sessions"].items()}
    if maindist in srcs.values() and not (
            maindist / "ioquake3.wasm").exists():
        raise GoldenError("no dist/ioquake3.wasm: build main before "
                          "recording main goldens")
    sessions = {}
    sources = {}
    for session, spec in corpus["sessions"].items():
        src = srcs[session]
        sources[session] = spec.get("golden_source", "t0-reference")
        golden = golden_dir(root, corpus, session)
        shutil.rmtree(golden, ignore_errors=True)
        golden.parent.mkdir(parents=True, exist_ok=True)
        _record(python, root, session, src, pack, golden, timeout)
        sessions[session] = fingerprint(golden)
        if check_repeat:
            again = golden.with_name(golden.name + ".repeat")
            shutil.rmtree(again, ignore_errors=True)
            _record(python, root, session, src, pack, again, timeout)
            same = fingerprint(again) == sessions[session]
            shutil.rmtree(again, ignore_errors=True)
            if not same:
                raise GoldenError(f"{session}: two recordings differ; "
                                  "cannot lock it")
    lock = {"corpus_version": corpus["corpus_version"],
            "reference_commit": ref["commit"],
            "reference_wasm_sha256": sha256(refdist / "ioquake3.wasm"),
            "main_recorded_commit": sha,
            "main_wasm_sha256": (sha256(maindist / "ioquake3.wasm")
                                 if (maindist / "ioquake3.wasm").exists()
                                 else None),
            "golden_sources": sources,
            "pack_sha256": sha256(pack),
            "sessions": sessions}
    (root / CORPUS_DIR / LOCK).write_text(json.dumps(lock, indent=2) + "\n")
    return lock
