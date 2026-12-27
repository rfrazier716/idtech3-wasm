#!/usr/bin/env python3
"""Sanity: cheap deterministic rules, run before you commit.

  ./tools/sanity.py                 # working tree vs HEAD (staged, unstaged, new)
  ./tools/sanity.py --quick         # skip clippy, cargo check and cargo test
  ./tools/sanity.py --baseline SHA  # committed diff SHA...HEAD (the gate's mode)
  ./tools/sanity.py --root DIR      # judge another tree (the gate: candidate)

Every check runs; all failures are collected and printed with the rule and
a fix hint; exit 1 if any failed, 0 if clean. Failing sanity at the gate is
an admission rejection: the candidate bounces back to the agent with this
list and never consumes an evaluation.

Checks: forbidden-paths, check-no-assets, doc-images, generated-docs,
rust-guardrails (includes the check negative-test documentation rule),
rewrite-stats, cargo-fmt, cargo-check, cargo-clippy, cargo-test,
python-syntax, check-specs.

Needs no emsdk. Tools must not import loop/, so the forbidden-path
constants below duplicate loop/evaluate.py's.
"""
import argparse
import os
import subprocess
import sys
import time
from pathlib import Path

SCRIPT_DIR = Path(__file__).resolve().parent

# Duplicate of loop/evaluate.py (keep in step).
FORBIDDEN_SUFFIXES = (".pk3", ".zip", ".data", ".wasm", ".7z", ".tar",
                      ".tar.gz", ".tga", ".wav", ".ogg", ".mp3", ".db",
                      ".dm_68", ".dm_71")
FORBIDDEN_PREFIXES = ("dist/", "harness/out/", ".venv/", "build/",
                      "loop/logs/", "loop/.baseline-dist/",
                      "loop/.reference-dist/", "loop/.gate/",
                      "loop/.worktrees/", "loop/.pipeline.lock")
MAX_FILE_BYTES = 1_048_576
CARGO_TIMEOUT = 900


def _env():
    env = dict(os.environ)
    cargo_bin = Path.home() / ".cargo" / "bin"
    if cargo_bin.is_dir() and str(cargo_bin) not in env.get("PATH", ""):
        env["PATH"] = f"{cargo_bin}:{env.get('PATH', '')}"
    return env


def _run(cmd, cwd, timeout=CARGO_TIMEOUT, input_=None):
    try:
        p = subprocess.run(cmd, cwd=cwd, env=_env(), text=True,
                           capture_output=True, timeout=timeout)
    except FileNotFoundError as e:
        return 127, f"{cmd[0]}: not found ({e})"
    except subprocess.TimeoutExpired:
        return 124, f"timed out after {timeout}s: {' '.join(cmd)}"
    return p.returncode, (p.stdout + p.stderr).strip()


def changed_files(root: Path, baseline):
    def git(*a):
        code, out = _run(["git", *a], root, 60)
        if code != 0:
            raise RuntimeError(f"git {' '.join(a)}: {out}")
        return [l for l in out.splitlines() if l.strip()]
    if baseline:
        return git("diff", "--name-only", f"{baseline}...HEAD")
    files = set(git("diff", "--name-only", "HEAD"))
    files |= set(git("ls-files", "--others", "--exclude-standard"))
    return sorted(files)


def forbidden_paths(root: Path, files):
    bad = []
    for f in files:
        if f.startswith("engine/"):
            continue  # upstream subtree carries its own binaries
        if f.startswith(FORBIDDEN_PREFIXES):
            bad.append(f"{f}: forbidden prefix; keep build output and "
                       "logs out of git (git rm --cached)")
        elif f.lower().endswith(FORBIDDEN_SUFFIXES):
            bad.append(f"{f}: asset/archive suffix; assets are fetched, "
                       "never committed")
        elif f.lower().endswith((".jpg", ".png")) and not f.startswith(
                "docs/images/"):
            bad.append(f"{f}: image outside docs/images/")
        else:
            p = root / f
            if p.is_file() and p.stat().st_size > MAX_FILE_BYTES:
                bad.append(f"{f}: {p.stat().st_size} bytes > 1MB")
    return bad


# Each check -> list of failure strings (empty = pass).
def c_forbidden(ctx):
    try:
        files = changed_files(ctx.root, ctx.baseline)
    except RuntimeError as e:
        return [f"cannot list changed files: {e}"]
    return forbidden_paths(ctx.root, files)


def c_no_assets(ctx):
    # $0 points into the tree being judged (the script cds to its own
    # parent), so a trusted script text checks that tree.
    script = (SCRIPT_DIR / "check-no-assets.sh").read_text()
    code, out = _run(["bash", "-c", script,
                      str(ctx.root / "tools" / "check-no-assets.sh")],
                     ctx.root, 120)
    return [] if code == 0 else [f"check-no-assets.sh: {out[-1500:]} "
                                 "(remove the files; see AGENTS.md rules)"]


# Project-state docs do not count as image references: status,
# progress, campaign, plan, and milestone records are not repo
# content, so a screenshot only they embed is PR evidence, not a
# canonical doc image. Patterns are docs/-relative.
STATE_DOC_PATTERNS = ("*-progress.md", "*-campaign*.md", "campaign-*.md",
                      "plan.md", "fix-plan.md", "behavior-tree.md",
                      "architecture-proposal*.md", "botlib-m[0-9]*.md",
                      "*-evaluation.md", "*-flip.md", "*-rca.md",
                      "*-design.md")
# Images kept without a doc reference, by basename, with the reason
# recorded beside the entry. Empty is the healthy state.
IMAGE_ALLOWLIST = frozenset()


def c_doc_images(ctx):
    """Every docs/images/ file is referenced from a kept doc.

    check-no-assets caps each screenshot at 256KB and confines it to
    docs/images/, but had no reference requirement, which is how 95
    accumulated. Canonical screenshots a kept doc embeds stay; PR
    evidence belongs in the PR. Scans the filesystem, not git, so
    an untracked image is caught before it is committed.
    """
    import fnmatch
    images_dir = ctx.root / "docs" / "images"
    if not images_dir.is_dir():
        return []
    images = sorted(p for p in images_dir.iterdir() if p.is_file())
    if not images:
        return []
    referenced = set()
    for doc in sorted(ctx.root.rglob("*.md")):
        rel = doc.relative_to(ctx.root).as_posix()
        if rel.startswith(("engine/", "loop/attempts/", "harness/out/",
                           "node_modules/")) or "/.worktrees/" in rel:
            continue
        if rel.startswith("docs/") and "/" not in rel[5:] and any(
                fnmatch.fnmatch(rel[5:], pat)
                for pat in STATE_DOC_PATTERNS):
            continue
        try:
            text = doc.read_text(errors="replace")
        except OSError:
            continue
        for img in images:
            if img.name not in referenced and img.name in text:
                referenced.add(img.name)
    return [f"docs/images/{img.name}: not referenced from any kept "
            "doc; embed it in one, allowlist it in tools/sanity.py "
            "with a reason, or keep it in the PR instead"
            for img in images
            if img.name not in referenced
            and img.name not in IMAGE_ALLOWLIST]


def c_generated_docs(ctx):
    """Generated docs match their sources.

    docs/tools/checks.md is generated from harness/checks/*/check.json
    and docs/tutorials/reader.html from the tutorial Markdown; both
    drifted or could drift silently because nothing ran the
    generators' --check. Trusted generator scripts judge ctx.root,
    as with check-no-assets.
    """
    bad = []
    for label, script, fix in (
            ("check-catalog", SCRIPT_DIR / "gen-check-catalog.py",
             "python3 tools/gen-check-catalog.py"),
            ("tutorial-reader",
             SCRIPT_DIR.parent / "docs" / "tutorials" /
             "build-reader.py",
             "python3 docs/tutorials/build-reader.py")):
        if not script.is_file():
            bad.append(f"{label}: generator script missing: {script}; "
                       "a missing generator cannot prove the doc fresh")
            continue
        code, out = _run([sys.executable, str(script), "--check",
                          "--root", str(ctx.root)], ctx.root, 120)
        if code != 0:
            bad.append(f"{label}: {out[-500:]}\n    fix: {fix}, "
                       "then commit the result")
    return bad


def c_guardrails(ctx):
    code, out = _run([sys.executable,
                      str(SCRIPT_DIR / "check-rust-guardrails.py"),
                      "source", "--root", str(ctx.root)], ctx.root, 300)
    return [] if code == 0 else [
        f"rust-guardrails: {out[-1500:]}\n    fix: see rust/README.md; "
        "a check's README.md must document its "
        "--negative-test"]


def c_rewrite_stats(ctx):
    """Rewrite-share instrumentation covers every seam (issue #5).

    The generated seam table, C name header, and per-seam guards are
    committed source derived from binder/seams.toml. Adding a seam
    without regenerating would leave it silently uncounted, so this
    fails until the generator is re-run. A tree with neither
    stats.rs nor seams.toml predates the instrumentation, or
    postdates binder deletion, and is judged by its era's rules.
    Seams without stats would silently uncount every crossing.
    """
    if not (ctx.root / "binder" / "src" / "stats.rs").is_file():
        if (ctx.root / "binder" / "seams.toml").is_file():
            return ["rewrite-stats: binder/seams.toml exists but "
                    "binder/src/stats.rs is missing"]
        return []
    code, out = _run([sys.executable,
                      str(SCRIPT_DIR / "gen-rewrite-stats.py"),
                      "--check", "--root", str(ctx.root)], ctx.root, 120)
    return [] if code == 0 else [
        f"rewrite-stats: {out[-1500:]}\n    fix: "
        "python3 tools/gen-rewrite-stats.py, then commit the result"]


def _cargo(ctx, name, args, hint, tool=None):
    rust = ctx.root / "rust"
    if not (rust / "Cargo.toml").is_file():
        return []
    if tool:
        code, out = _run(["cargo", tool, "--version"], rust, 60)
        if code != 0:
            component = "rustfmt" if tool == "fmt" else tool
            return [f"{name}: {tool} unavailable ({out[-200:]}); "
                    f"install: rustup component add {component}"]
    code, out = _run(["cargo", *args], rust)
    return [] if code == 0 else [f"{name}: {out[-1500:]}\n    fix: {hint}"]


def c_fmt(ctx):
    # Tree-wide since the one-time fmt/clippy cleanup commit; no ratchet.
    return _cargo(ctx, "cargo-fmt", ["fmt", "--all", "--check"],
                  "cd rust && cargo fmt --all", tool="fmt")


def c_check(ctx):
    return _cargo(ctx, "cargo-check", ["check", "--workspace",
                                       "--all-targets", "--locked"],
                  "fix the compile errors above (cd rust && cargo check)")


def c_clippy(ctx):
    # Tree-wide since the one-time fmt/clippy cleanup commit; no ratchet.
    return _cargo(ctx, "cargo-clippy",
                  ["clippy", "--workspace", "--all-targets", "--locked",
                   "--", "-D", "warnings"],
                  "fix the warnings (cd rust && cargo clippy "
                  "--workspace --all-targets -- -D warnings)",
                  tool="clippy")


def c_test(ctx):
    return _cargo(ctx, "cargo-test", ["test", "--workspace", "--locked"],
                  "cd rust && cargo test")


def c_python(ctx):
    bad = []
    for d in ("loop", "harness", "tools"):
        for p in sorted((ctx.root / d).rglob("*.py")):
            rel = p.relative_to(ctx.root).as_posix()
            if "/.worktrees/" in f"/{rel}" or "/.venv/" in f"/{rel}" \
                    or rel.startswith(("loop/.", "harness/out/")):
                continue
            try:
                compile(p.read_bytes(), rel, "exec")
            except (SyntaxError, ValueError) as e:
                bad.append(f"{rel}: {type(e).__name__}: {e}")
    return bad


def _crate_names(root: Path):
    """Workspace + binder crate names, parsed from the manifests
    (tools must not import loop/, so this duplicates the gate's
    graph names; selection itself is the gate's job)."""
    import tomllib
    names = set()
    for manifest in (root / "rust" / "Cargo.toml",
                     root / "binder" / "Cargo.toml"):
        if not manifest.is_file():
            continue
        try:
            spec = tomllib.loads(manifest.read_text())
        except (OSError, ValueError):
            continue
        if "package" in spec:
            names.add(spec["package"]["name"])
        for member in spec.get("workspace", {}).get("members", []):
            for d in sorted(manifest.parent.glob(member)):
                m = d / "Cargo.toml"
                if m.is_file():
                    try:
                        names.add(tomllib.loads(m.read_text())
                                  ["package"]["name"])
                    except (OSError, ValueError, KeyError):
                        pass
    return names


def c_checks(ctx):
    """Every check spec declares its scope and lifecycle.

    Corpus scenarios are law and run every attempt; a per-module
    differential check is provisional: "crates" roots it in the
    crate(s) whose behavior it covers and the gate selects it by
    reverse dependency (a shared-crate or binder diff selects every
    downstream check; no hand-declared paths to drift), or
    "c_only": true with "paths" scopes a check covering only C.
    "expires" is the date to retire it into the corpus or renew it,
    "provisional_since" records the commit that introduced it (its
    age). A spec without them would run on every attempt forever,
    which is no longer added.

    Legacy trees are judged by the rules of their era, so replays
    and in-flight pre-graph candidates are not bounced for a
    declaration they could not have made: a tree with only the
    pre-rename harness/oracles/ needs spec + commands, and a
    pre-graph tree (no check declares "crates" or "c_only") is
    scoped by "paths". Once any check declares the new scope the
    tree is post-graph and every check must: a candidate adding a
    paths-only check to a post-graph tree fails here, with the fix.
    """
    import datetime
    import json
    bad = []
    bases = [(ctx.root / "harness" / "checks", "check.json", True)]
    legacy = ctx.root / "harness" / "oracles"
    if legacy.is_dir():
        # Legacy specs are scoped too once checks/ exists; alone, they
        # are an old tree replayed under this gate.
        bases.append((legacy, "oracle.json", bases[0][0].is_dir()))
    # First pass: is this a post-graph tree?
    post_graph = False
    for base, spec_name, _scoped in bases:
        for d in sorted(base.glob("*")) if base.is_dir() else []:
            try:
                spec = json.loads((d / spec_name).read_text())
            except (OSError, ValueError):
                continue
            if isinstance(spec, dict) and (spec.get("crates")
                                           or spec.get("c_only")):
                post_graph = True
    crate_names = _crate_names(ctx.root) if post_graph else set()
    for base, spec_name, scoped in bases:
        for d in sorted(base.glob("*")) if base.is_dir() else []:
            if not d.is_dir() or d.name == "__pycache__":
                continue
            try:
                spec = json.loads((d / spec_name).read_text())
                if not isinstance(spec, dict):
                    raise ValueError("spec must be a JSON object")
                if not spec.get("commands"):
                    # Retired into a corpus session: empty commands is
                    # the point, but the sweep must still carry its
                    # negative tests, or nothing checks the check.
                    session = spec.get("corpus_session")
                    if not (isinstance(session, str) and session):
                        bad.append(f"{d.name}: {spec_name} has empty "
                                   "'commands' and no 'corpus_session'")
                    elif not spec.get("sweep_commands"):
                        bad.append(f"{d.name}: corpus check (session "
                                   f"{session}) has empty "
                                   "'sweep_commands'")
                if scoped:
                    paths = spec.get("paths")
                    paths_ok = (isinstance(paths, list) and paths and all(
                        isinstance(x, str) and x
                        and not x.startswith("/") for x in paths))
                    if post_graph:
                        crates = spec.get("crates")
                        c_only = spec.get("c_only", False)
                        if crates and c_only:
                            bad.append(
                                f"{d.name}: {spec_name} declares both "
                                '\"crates\" and \"c_only\"; root it in '
                                "its crate(s), or declare it C-only")
                        elif crates:
                            if not (isinstance(crates, list) and crates
                                    and all(isinstance(x, str) and x
                                            for x in crates)):
                                bad.append(
                                    f"{d.name}: {spec_name} \"crates\" "
                                    "must be a non-empty list of root "
                                    "crate names")
                            else:
                                unknown = [c for c in crates
                                           if c not in crate_names]
                                if unknown:
                                    bad.append(
                                        f"{d.name}: {spec_name} "
                                        f"\"crates\" names unknown "
                                        f"crate(s) {unknown}; valid: "
                                        f"{sorted(crate_names)}")
                            if paths is not None:
                                bad.append(
                                    f"{d.name}: {spec_name} declares "
                                    '\"paths\" beside \"crates\"; '
                                    "selection is by reverse "
                                    "dependency, hand paths are only "
                                    'for "c_only" checks (drop "paths")')
                        elif c_only is True:
                            if not paths_ok:
                                bad.append(
                                    f"{d.name}: {spec_name} is "
                                    '\"c_only\" and needs \"paths\": '
                                    "a non-empty list of repo-relative "
                                    "C prefixes scoping when it runs")
                        else:
                            bad.append(
                                f"{d.name}: {spec_name} needs "
                                '\"crates\": the root crate(s) whose '
                                "behavior it covers (selection is by "
                                "reverse dependency), or "
                                '\"c_only\": true with \"paths\" if '
                                "it covers only C (no new "
                                "every-attempt checks; corpus "
                                "scenarios are law)")
                    elif not paths_ok:
                        bad.append(
                            f"{d.name}: {spec_name} needs \"paths\": a "
                            "non-empty list of repo-relative module "
                            "prefixes scoping when it runs (no new "
                            "every-attempt checks; corpus scenarios "
                            "are law)")
                    expires = spec.get("expires")
                    try:
                        expiry = datetime.date.fromisoformat(expires)
                    except (TypeError, ValueError):
                        bad.append(f"{d.name}: {spec_name} needs "
                                   "\"expires\": an ISO date to retire "
                                   "it into the corpus or renew it")
                    else:
                        if expiry < datetime.date.today():
                            bad.append(
                                f"{d.name}: check expired {expires}; "
                                "retire it into a corpus session or "
                                "renew \"expires\" as an operator "
                                "change")
                    if not (isinstance(spec.get("provisional_since"),
                                       str)
                            and spec["provisional_since"]):
                        bad.append(f"{d.name}: {spec_name} needs "
                                   "\"provisional_since\": the commit "
                                   "that introduced the check")
            except (OSError, ValueError) as e:
                bad.append(f"{d.name}: no usable {spec_name} ({e}); "
                           "every check needs one")
            if not (d / "README.md").is_file():
                bad.append(f"{d.name}: README.md missing")
    return bad


CHECKS = [
    ("forbidden-paths", c_forbidden, True),
    ("check-no-assets", c_no_assets, True),
    ("doc-images", c_doc_images, True),
    ("generated-docs", c_generated_docs, True),
    ("rust-guardrails", c_guardrails, True),
    ("rewrite-stats", c_rewrite_stats, True),
    ("cargo-fmt", c_fmt, True),
    ("cargo-check", c_check, False),
    ("cargo-clippy", c_clippy, False),
    ("cargo-test", c_test, False),
    ("python-syntax", c_python, True),
    ("check-specs", c_checks, True),
]


class Ctx:
    def __init__(self, root, baseline):
        self.root, self.baseline = root, baseline


def run(root: Path, baseline=None, quick=False, out=sys.stdout, only=None):
    """-> (failure count, [(name, failures, seconds, skipped)])."""
    ctx, rows, total = Ctx(root, baseline), [], 0
    for name, fn, is_quick in CHECKS:
        if only and name not in only:
            continue
        if quick and not is_quick:
            rows.append((name, [], 0.0, True))
            continue
        t0 = time.monotonic()
        try:
            fails = fn(ctx)
        except Exception as e:  # a crashing check is a failure, not a crash
            fails = [f"{name} crashed: {type(e).__name__}: {e}"]
        rows.append((name, fails, time.monotonic() - t0, False))
        total += len(fails)
        for f in fails:
            print(f"FAIL [{name}] {f}", file=out)
    print("\nsanity summary", file=out)
    for name, fails, dur, skipped in rows:
        st = "skip" if skipped else ("FAIL" if fails else "pass")
        print(f"  {name:<16} {st:<5} {dur:6.1f}s", file=out)
    print(f"sanity: {'FAILED, ' + str(total) + ' problem(s)' if total else 'clean'}",
          file=out)
    return total, rows


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--root", type=Path, default=SCRIPT_DIR.parent)
    ap.add_argument("--baseline", help="diff SHA...HEAD instead of the "
                    "working tree vs HEAD")
    ap.add_argument("--quick", action="store_true",
                    help="skip cargo check, clippy and test")
    ap.add_argument("--only", help="comma-separated check names")
    ap.add_argument("--skip", help="comma-separated check names to skip")
    a = ap.parse_args(argv)
    names = {c[0] for c in CHECKS}
    only = set(a.only.split(",")) if a.only else None
    skip = set(a.skip.split(",")) if a.skip else set()
    if ((only or set()) | skip) - names:
        ap.error(f"unknown checks {sorted(((only or set()) | skip) - names)}"
                 f"; known: {sorted(names)}")
    if skip:
        only = (only or names) - skip
    total, _ = run(a.root.resolve(), a.baseline, a.quick, only=only)
    return 1 if total else 0


if __name__ == "__main__":
    sys.exit(main())
