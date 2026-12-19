"""Independent evaluation gate.

Runs after the agent exits, regardless of what the agent claimed.
Steps, in order, stop at first failure (rest recorded as skipped):

  forbidden-paths  diff vs baseline: no assets/archives/large files,
                   nothing under dist/, harness/out/, .venv/, no DBs
  check-no-assets  tools/check-no-assets.sh (repo's own guard)
  build            tools/build.sh (emsdk sourced if present)
  smoke            harness/smoke.py menu boot
  seeded-compare   harness/playback.py compare: baseline dist
                   snapshot (main, taken before branching) vs the
                   candidate dist just built, same demo+seed

The baseline dist snapshot is only the engine artifacts
(ioquake3.html/js/wasm/config) plus a symlink to the harness pack:
the pack is content, identical for both sides, so sharing it does
not weaken the comparison; the engine binary is what differs.
"""
import os
import shutil
import subprocess
import time
from pathlib import Path

from .gitutil import changed_files, git

FORBIDDEN_SUFFIXES = (".pk3", ".zip", ".data", ".wasm", ".7z", ".tar",
                      ".tar.gz", ".tga", ".wav", ".ogg", ".mp3", ".db",
                      ".dm_68", ".dm_71")
FORBIDDEN_PREFIXES = ("dist/", "harness/out/", ".venv/", "build/",
                      "loop/logs/", "loop/.baseline-dist/")
MAX_FILE_BYTES = 1_048_576


def forbidden_paths(root: Path, baseline_sha: str):
    bad = []
    for f in changed_files(root, baseline_sha):
        if f.startswith("engine/"):
            continue  # upstream subtree carries its own binaries
        if f.startswith(FORBIDDEN_PREFIXES):
            bad.append(f"{f} (forbidden prefix)")
        elif f.lower().endswith(FORBIDDEN_SUFFIXES):
            bad.append(f"{f} (asset/archive suffix)")
        elif f.lower().endswith((".jpg", ".png")) and not (
                f.startswith("docs/images/")):
            bad.append(f"{f} (image outside docs/images/)")
        else:
            p = root / f
            if p.is_file() and p.stat().st_size > MAX_FILE_BYTES:
                bad.append(f"{f} ({p.stat().st_size} bytes > 1MB)")
    return bad


def substantive_files(root: Path, baseline_sha: str):
    """Changed files excluding the loop's own attempt summary."""
    return [f for f in changed_files(root, baseline_sha)
            if not (f.startswith("loop/attempts/") and f.endswith(".md"))]


def snapshot_baseline_dist(root: Path) -> Path:
    """Copy main's engine artifacts aside before the agent runs."""
    src = root / "dist"
    dst = root / "loop" / ".baseline-dist"
    if dst.exists():
        shutil.rmtree(dst)
    (dst / "baseoa").mkdir(parents=True)
    for name in ("ioquake3.html", "ioquake3.js", "ioquake3.wasm",
                 "ioquake3-config.json"):
        if (src / name).exists():
            shutil.copy2(src / name, dst / name)
    pack = src / "baseoa" / "harness.pk3"
    if pack.exists():
        os.symlink(pack.resolve(), dst / "baseoa" / "harness.pk3")
    return dst


def _run(cmd, root, timeout, env_extra=None):
    env = dict(os.environ)
    if env_extra:
        env.update(env_extra)
    t0 = time.monotonic()
    try:
        r = subprocess.run(cmd, cwd=root, capture_output=True, text=True,
                           timeout=timeout, env=env)
        return r.returncode, (r.stdout + r.stderr), time.monotonic() - t0
    except subprocess.TimeoutExpired as e:
        out = (e.stdout or b"").decode(errors="replace") if isinstance(
            e.stdout, bytes) else (e.stdout or "")
        return 124, out + f"\nTIMEOUT after {timeout}s", time.monotonic() - t0


def _python(root: Path) -> str:
    venv = root / ".venv" / "bin" / "python"
    return str(venv) if venv.exists() else "python3"


def evaluate(root: Path, db, attempt_id: str, baseline_sha: str,
             cfg: dict, log_dir: Path) -> bool:
    """Run the gate, record every step, return overall pass."""
    ev = cfg["evaluation"]
    timeout = ev.get("step_timeout_s", 900)
    steps = []

    def step(name, fn):
        steps.append((name, fn))

    def s_forbidden():
        bad = forbidden_paths(root, baseline_sha)
        return (1, "forbidden paths:\n" + "\n".join(bad)) if bad else \
            (0, "no forbidden paths in diff")

    def s_guard():
        return _run(["./tools/check-no-assets.sh"], root, timeout)[:2]

    def s_build():
        emsdk = Path.home() / "workspace" / "emsdk" / "emsdk_env.sh"
        if emsdk.exists():
            cmd = ["bash", "-c",
                   f"source {emsdk} >/dev/null 2>&1 && ./tools/build.sh"]
        else:
            cmd = ["./tools/build.sh"]
        return _run(cmd, root, timeout)[:2]

    def s_smoke():
        return _run([_python(root), "harness/smoke.py"], root, timeout)[:2]

    def s_seeded():
        baseline = root / "loop" / ".baseline-dist"
        if not (baseline / "ioquake3.wasm").exists():
            return 2, ("no baseline dist snapshot; build main first "
                       "(loop snapshots dist/ before branching)")
        out = log_dir / f"seeded-{attempt_id}"
        return _run([_python(root), "harness/playback.py", "compare",
                     "--demo", ev["demo"], "--seed", str(ev["seed"]),
                     "--samples", str(ev["samples"]),
                     "--baseline-dist", str(baseline),
                     "--candidate-dist", str(root / "dist"),
                     "--out", str(out)], root, timeout)[:2]

    step("forbidden-paths", s_forbidden)
    step("check-no-assets", s_guard)
    if ev.get("build", True):
        step("build", s_build)
    if ev.get("smoke", True):
        step("smoke", s_smoke)
    if ev.get("seeded_compare", True):
        step("seeded-compare", s_seeded)

    passed = True
    for name, fn in steps:
        if not passed:
            db.record_evaluation(attempt_id, name, "skipped", None, 0,
                                 "skipped after earlier failure")
            continue
        t0 = time.monotonic()
        code, out = fn()
        dur = time.monotonic() - t0
        status = "pass" if code == 0 else "fail"
        db.record_evaluation(attempt_id, name, status, code, dur, out)
        print(f"  eval {name}: {status} ({dur:.1f}s)")
        if code != 0:
            print("    " + "\n    ".join(out.strip().splitlines()[-8:]))
            passed = False
    return passed
