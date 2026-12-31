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
import os
import json
import shutil
import tarfile
import subprocess
from pathlib import Path

from .gitutil import git

ARTIFACTS = ("host_web.wasm", "host.js", "raw.html", "index.html",
             "engine-client.js", "engine-worker-core.js", "engine-worker.js", "jank.js", "capture.js")
# The frozen all-C reference predates the raw entry flip; its dist
# carries the Emscripten page. Only the corpus S1 bootstrap and the
# reference compare boot it, until an operator corpus bump.
REFERENCE_ARTIFACTS = ("ioquake3.html", "ioquake3.js", "ioquake3.wasm",
                       "ioquake3-config.json")
PACK = "baseoa/harness.pk3"
# The harness runs against the debug build (tools/build.sh --debug,
# the harness feature and the hooked page). A tree from before the
# product/debug split has only dist/, which carried the harness.
DEBUG_DIST = "dist-debug"
# Everything that determines the shipped engine build.
BUILD_INPUTS = ("engine", "web", "rust", "Cargo.toml",
                "Cargo.lock", "tools/build.sh",
                "tools/build-host-web.sh")
# The frozen reference predates the binder deletion; exporting it
# needs its era's inputs, binder included.
REFERENCE_BUILD_INPUTS = ("engine", "web", "rust", "binder",
                          "Cargo.toml", "Cargo.lock",
                          "tools/build.sh")

PROTECTED_PREFIXES = ("harness/", "loop/")
PROTECTED_FILES = ("tools/check-no-assets.sh",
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


class CheckScope:
    """What a check.json declares about when the check runs.

    "crates": the root crate(s) whose behavior the check covers. The
    gate selects the check when the candidate diff mutates a crate a
    root transitively depends on (or the root itself), computed from
    the cargo dependency graph: no hand-declared paths to drift.
    "c_only": true with "paths" is the explicit fallback for a check
    covering only C, with no crate to root it in. A legacy spec with
    only "paths" (pre-graph candidate, gate-regress replay) still
    selects by paths; sanity rejects it on a post-graph tree. A spec
    with neither always runs (pre-rename legacy)."""

    __slots__ = ("crates", "paths", "c_only", "expires")

    def __init__(self, crates=None, paths=None, c_only=False,
                 expires=None):
        self.crates = crates
        self.paths = paths
        self.c_only = c_only
        self.expires = expires

    def __repr__(self):
        return (f"CheckScope(crates={self.crates!r}, "
                f"paths={self.paths!r}, c_only={self.c_only!r}, "
                f"expires={self.expires!r})")


def check_scope(text: str) -> CheckScope:
    """The CheckScope a check.json declares. Raises ValueError on
    malformed values."""
    spec = json.loads(text)
    if not isinstance(spec, dict):
        raise ValueError("check.json must be a JSON object")
    crates = spec.get("crates")
    if crates is not None and not (
            isinstance(crates, list) and crates and all(
                isinstance(x, str) and x for x in crates)):
        raise ValueError('"crates" must be a non-empty list of root '
                         "crate names")
    c_only = spec.get("c_only", False)
    if not isinstance(c_only, bool):
        raise ValueError('"c_only" must be true or absent')
    if crates and c_only:
        raise ValueError('"crates" and "c_only" contradict: root the '
                         "check in its crate(s), or declare it C-only "
                         'with "paths"')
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
    return CheckScope(crates, paths, c_only, expires)


class CrateGraph:
    """Crate dependency graph of the tree: rust/ workspace members.

    deps: {crate: {crates it directly depends on}}; dirs: {crate:
    repo-relative manifest directory}. Selection is reverse
    dependency only: a check rooted at R runs when the diff mutates
    any crate in R's transitive closure, so a shared-crate change
    (formats, abi) selects every downstream check automatically.
    Shim C, build-script and workspace-manifest diffs select no
    differential checks;
    build, corpus and sanity judge those. There is deliberately
    no pseudo-crate or mutate-everything fallback for them."""

    def __init__(self, deps, dirs):
        self.deps = deps
        self.dirs = dirs
        self._closure = {}

    def closure(self, crate: str) -> set:
        if crate not in self._closure:
            seen, stack = set(), [crate]
            while stack:
                c = stack.pop()
                if c not in seen:
                    seen.add(c)
                    stack.extend(self.deps.get(c, ()))
            self._closure[crate] = seen
        return self._closure[crate]

    def mutated(self, changed) -> set:
        """Crates whose manifest directory the diff touches. Paths
        in no crate (engine/, build scripts, workspace
        manifest) mutate nothing."""
        out = set()
        for f in changed:
            hits = [c for c, d in self.dirs.items()
                    if f == d or f.startswith(d + "/")]
            if hits:
                out.add(max(hits, key=lambda c: len(self.dirs[c])))
        return out

    def selects(self, roots, changed) -> bool:
        if any(r not in self.deps for r in roots):
            return True  # unknown root crate: fail open, run the check
        mutated = self.mutated(changed)
        return any(self.closure(r) & mutated for r in roots)


def _manifest_packages(root: Path, manifest: Path):
    """[(crate, dir, [dependency crate names])] for one manifest,
    from cargo metadata; a tomllib parse when cargo is unavailable
    or refuses (offline fixture trees, gate-regress replays)."""
    env = dict(os.environ)
    cargo_bin = Path.home() / ".cargo" / "bin"
    if cargo_bin.is_dir() and str(cargo_bin) not in env.get("PATH", ""):
        env["PATH"] = f"{cargo_bin}:{env.get('PATH', '')}"
    try:
        r = subprocess.run(
            ["cargo", "metadata", "--no-deps", "--offline",
             "--format-version", "1", "--manifest-path", str(manifest)],
            capture_output=True, text=True, timeout=120, env=env)
        if r.returncode == 0:
            return [(pkg["name"],
                     Path(pkg["manifest_path"]).parent
                     .relative_to(root).as_posix(),
                     [d["name"] for d in pkg["dependencies"]])
                    for pkg in json.loads(r.stdout)["packages"]]
    except (OSError, subprocess.TimeoutExpired, ValueError, KeyError):
        pass
    import tomllib
    out = []

    def one(path: Path):
        spec = tomllib.loads(path.read_text())
        deps = []
        for table in ("dependencies", "dev-dependencies",
                      "build-dependencies"):
            for key, val in spec.get(table, {}).items():
                deps.append(val.get("package", key)
                            if isinstance(val, dict) else key)
        out.append((spec["package"]["name"],
                    path.parent.relative_to(root).as_posix(), deps))

    spec = tomllib.loads(manifest.read_text())
    if "package" in spec:
        one(manifest)
    for member in spec.get("workspace", {}).get("members", []):
        for d in sorted(manifest.parent.glob(member)):
            if (d / "Cargo.toml").is_file():
                one(d / "Cargo.toml")
    return out


_graph_cache = {}


def crate_graph(root: Path) -> CrateGraph:
    """The tree's CrateGraph, cached on the manifests' stamps (the
    pipeline process outlives attempts whose manifests may move)."""
    manifests = [root / "rust" / "Cargo.toml"]
    manifests = [m for m in manifests if m.is_file()]
    stamp = tuple((str(m), m.stat().st_mtime_ns, m.stat().st_size)
                  for m in manifests)
    if stamp not in _graph_cache:
        packages = {}
        for m in manifests:
            for name, d, deps in _manifest_packages(root, m):
                packages[name] = (d, deps)
        _graph_cache.clear()
        _graph_cache[stamp] = CrateGraph(
            {name: {d for d in deps if d in packages}
             for name, (_d, deps) in packages.items()},
            {name: d for name, (d, _deps) in packages.items()})
    return _graph_cache[stamp]


def _path_touched(prefix: str, changed) -> bool:
    p = prefix.rstrip("/")
    return any(f == p or (f.startswith(p) and f[len(p)] in "/.")
               for f in changed)


def check_applies(name: str, scope, changed, graph=None) -> bool:
    """Does a merged check run against this candidate diff?

    The check itself changing always runs it. A crate-rooted check
    runs when the diff mutates a crate in a root's transitive
    closure (shim/build-script diffs select none; build,
    corpus and sanity judge those); a C-only or legacy
    paths-scoped check runs when the diff touches its paths; a spec
    declaring neither (pre-rename legacy) always runs. Corpus
    scenarios are law and run every attempt; a per-module
    differential check runs only when its module mutated."""
    if isinstance(scope, (list, tuple)) or scope is None:
        scope = CheckScope(paths=list(scope) if scope else None)
    if any(f.startswith(base + name + "/")
           for base in CHECK_DIRS for f in changed):
        return True
    if scope.crates:
        if graph is None or not graph.deps:
            return True  # no graph to scope by: fail open
        if graph.selects(scope.crates, changed):
            return True
        # A transitional spec declaring both selects by either.
        return bool(scope.paths) and any(
            _path_touched(p, changed) for p in scope.paths)
    if scope.paths:
        return any(_path_touched(p, changed) for p in scope.paths)
    return True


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
    `changed`) mutates a crate its declared root "crates"
    transitively depend on (or the check itself; a
    C-only or legacy spec selects by its "paths", a spec declaring
    neither always runs). A check retired into a
    corpus session ("corpus_session", empty "commands") is judged by
    the corpus step and skipped here. Slices the candidate adds are
    copied there from HEAD, so that a broken check fails now and not
    after it is merged; they always run "commands" and then
    "sweep_commands" (their negative test, once, in this attempt), and
    must declare root "crates" (or "c_only" with "paths") and
    "expires": no new every-attempt checks. A legacy "paths"-only
    declaration is still accepted here so pre-graph candidates
    replay under this gate; sanity rejects it on a post-graph tree.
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
    for name in ("engine", "web", "rust"):
        link = trusted / name
        if (root / name).is_dir() and not link.exists():
            link.symlink_to(root / name, target_is_directory=True)
    if changed is None:
        changed = git(root, "diff", "--name-only", "--no-renames",
                      f"{baseline_sha}...HEAD").stdout.splitlines()
    graph = crate_graph(root)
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
            scope = check_scope(text)
            if name in added:
                if scope.c_only and not scope.paths:
                    raise ValueError(
                        'a "c_only" check must declare "paths" (the '
                        "C prefixes that scope it)")
                if not (scope.crates or scope.paths) or not scope.expires:
                    raise ValueError(
                        'a new check must declare "crates" (the root '
                        "crate(s) whose behavior it covers; selection "
                        "is by reverse dependency), or \"c_only\": true "
                        'with "paths" if it covers only C, and '
                        '"expires" (an ISO date to retire it into the '
                        "corpus or renew it); every-attempt checks "
                        "are not added any more, corpus scenarios "
                        "are law")
                if corpus_session(text) and not commands:
                    raise ValueError(
                        '"corpus_session" with empty "commands" is only '
                        "for a merged check already in the corpus")
                commands = commands + check_commands(text, "sweep_commands")
            elif corpus_session(text) and not commands:
                continue  # judged by its corpus session, not per attempt
            elif not check_applies(name, scope, changed, graph):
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


def harness_dist(tree: Path) -> Path:
    """The build the harness runs against in `tree`: dist-debug/ when
    the tree built one, else dist/ (trees from before the split)."""
    debug = tree / DEBUG_DIST
    return debug if (debug / "host_web.wasm").exists() else tree / "dist"


def manifest(dist: Path, artifacts=ARTIFACTS) -> dict:
    """{relative path: sha256} of the files that define a dist."""
    return {name: hashlib.sha256((dist / name).read_bytes()).hexdigest()
            for name in (*artifacts, PACK) if (dist / name).exists()}


def copy_artifacts(src: Path, dst: Path, pack: Path | None,
                   artifacts=ARTIFACTS) -> Path:
    private_dir(dst)
    (dst / "baseoa").mkdir()
    for name in artifacts:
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
    if (_inputs(root, commit) == _inputs(root, baseline_sha)
            and (baseline_dist / "ioquake3.wasm").exists()):
        # Main still has the reference's exact build inputs and its
        # build carries the reference artifacts, so main's build is
        # the reference build. A raw baseline snapshot never does:
        # the reference is built from its pinned tree instead.
        src = baseline_dist
    else:
        tree = export(root, commit, root / "loop" / ".gate" /
                      "reference-src", REFERENCE_BUILD_INPUTS)
        code, out = build(tree)
        if code != 0:
            raise RuntimeError(f"reference build failed:\n{out[-2000:]}")
        src = tree / "dist"
    if not (src / "ioquake3.wasm").exists():
        raise RuntimeError(f"no engine artifacts in {src}")
    copy_artifacts(src, dst, None, REFERENCE_ARTIFACTS)
    stamp.write_text(commit)
    return dst
