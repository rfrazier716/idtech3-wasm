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

Checks: forbidden-paths, check-no-assets, rust-guardrails (includes the
oracle negative-test documentation rule), cargo-fmt, cargo-check,
cargo-clippy, cargo-test, python-syntax, oracle-specs.

Needs no emsdk. Tools must not import loop/, so the forbidden-path
constants below duplicate loop/evaluate.py's.
"""
import argparse
import os
import re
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


def c_guardrails(ctx):
    code, out = _run([sys.executable,
                      str(SCRIPT_DIR / "check-rust-guardrails.py"),
                      "source", "--root", str(ctx.root)], ctx.root, 300)
    return [] if code == 0 else [
        f"rust-guardrails: {out[-1500:]}\n    fix: see rust/README.md and "
        "docs/fix-plan.md 3.4; an oracle's README.md must document its "
        "--negative-test"]


def _cargo(ctx, name, args, hint, tool=None):
    rust = ctx.root / "rust"
    if not (rust / "Cargo.toml").is_file():
        return []
    if tool:
        code, out = _run(["cargo", tool, "--version"], rust, 60)
        if code != 0:
            return [f"{name}: {tool} unavailable ({out[-200:]}); "
                    f"install: rustup component add {tool}"]
    code, out = _run(["cargo", *args], rust)
    return [] if code == 0 else [f"{name}: {out[-1500:]}\n    fix: {hint}"]


def _changed_rs(ctx):
    """Changed Rust files, relative to rust/ (None: cannot tell)."""
    try:
        return {f[len("rust/"):] for f in changed_files(ctx.root,
                ctx.baseline) if f.startswith("rust/") and f.endswith(".rs")}
    except RuntimeError:
        return None


def _ratchet(ctx, name, args, tool, hint, pattern):
    """Lint debt predating the change is not the change's problem: run
    the tool over the workspace, fail only on findings in changed files
    (or on any output at all when the tool fails without findings)."""
    rust = ctx.root / "rust"
    if not (rust / "Cargo.toml").is_file():
        return []
    code, out = _run(["cargo", tool, "--version"], rust, 60)
    if code != 0:
        return [f"{name}: {tool} unavailable ({out[-200:]}); install: "
                f"rustup component add {'rustfmt' if tool == 'fmt' else tool}"]
    code, out = _run(["cargo", *args], rust)
    if code == 0:
        return []
    changed = _changed_rs(ctx)
    hits = [m for m in pattern.findall(out)]
    mine = [m for m in hits if changed is None or
            m.removeprefix(str(rust) + "/") in changed]
    if hits and not mine:
        return []  # only findings in files this change did not touch
    if not hits:
        return [f"{name}: {out[-1500:]}\n    fix: {hint}"]
    return [f"{name}: findings in changed file {m}\n    fix: {hint}"
            for m in sorted(set(mine))]


FMT_RE = re.compile(r"^Diff in (\S+?)(?::\d+)?:?$", re.M)
CLIPPY_RE = re.compile(r"^(?:error|warning).*\n\s+--> (\S+?):\d+:\d+", re.M)


def c_fmt(ctx):
    return _ratchet(ctx, "cargo-fmt", ["fmt", "--all", "--check"], "fmt",
                    "cd rust && cargo fmt --all (only this file's diff is "
                    "enforced; older files are not your problem)", FMT_RE)


def c_check(ctx):
    return _cargo(ctx, "cargo-check", ["check", "--workspace",
                                       "--all-targets", "--locked"],
                  "fix the compile errors above (cd rust && cargo check)")


def c_clippy(ctx):
    return _ratchet(ctx, "cargo-clippy",
                    ["clippy", "--workspace", "--all-targets", "--locked",
                     "--", "-D", "warnings"], "clippy",
                    "fix the warnings (cd rust && cargo clippy); findings "
                    "in files you did not change are ignored", CLIPPY_RE)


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


def c_oracles(ctx):
    import json
    base, bad = ctx.root / "harness" / "oracles", []
    for d in sorted(base.glob("*")) if base.is_dir() else []:
        if not d.is_dir() or d.name == "__pycache__":
            continue
        try:
            spec = json.loads((d / "oracle.json").read_text())
            if not spec.get("commands"):
                bad.append(f"{d.name}: oracle.json has empty 'commands'")
        except (OSError, ValueError) as e:
            bad.append(f"{d.name}: no usable oracle.json ({e}); every "
                       "oracle needs one")
        if not (d / "README.md").is_file():
            bad.append(f"{d.name}: README.md missing")
    return bad


CHECKS = [
    ("forbidden-paths", c_forbidden, True),
    ("check-no-assets", c_no_assets, True),
    ("rust-guardrails", c_guardrails, True),
    ("cargo-fmt", c_fmt, True),
    ("cargo-check", c_check, False),
    ("cargo-clippy", c_clippy, False),
    ("cargo-test", c_test, False),
    ("python-syntax", c_python, True),
    ("oracle-specs", c_oracles, True),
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
