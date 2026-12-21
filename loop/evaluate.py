"""Independent evaluation gate.

Runs after the agent exits, regardless of what the agent claimed.
Steps, in order, stop at first failure (rest recorded as skipped):

  forbidden-paths    diff vs baseline: no assets/archives/large files,
                     nothing under dist/, harness/out/, .venv/, no DBs
  gate-integrity     candidate did not edit the gate (loop/gate.py)
  check-no-assets    the baseline's asset guard, on the candidate tree
  build              tools/build.sh (emsdk sourced if present)
  smoke              harness/smoke.py menu boot
  seeded-compare     main's build vs the candidate build
  reference-compare  frozen all-C build vs the candidate build
  oracles            merged slice oracles (harness/oracles/) and any the
                     candidate adds, on the candidate build and tree

Harness code and tolerances always come from the baseline commit, not
the candidate's working tree. All dists share the pack snapshotted
before the agent ran; only the engine artifacts differ.

After a pass, measure-progress runs the profile build. It is recorded
but never decides the outcome.
"""
import os
import shutil
import subprocess
import time
from pathlib import Path

from . import gate
from .gitutil import changed_files

FORBIDDEN_SUFFIXES = (".pk3", ".zip", ".data", ".wasm", ".7z", ".tar",
                      ".tar.gz", ".tga", ".wav", ".ogg", ".mp3", ".db",
                      ".dm_68", ".dm_71")
FORBIDDEN_PREFIXES = ("dist/", "harness/out/", ".venv/", "build/",
                      "loop/logs/", "loop/.baseline-dist/",
                      "loop/.reference-dist/", "loop/.gate/",
                      "loop/.worktrees/", "loop/.pipeline.lock")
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


def build_engine(tree: Path, timeout, script="tools/build.sh"):
    """Run a build script of `tree` -> (exit_code, output)."""
    emsdk = Path.home() / "workspace" / "emsdk" / "emsdk_env.sh"
    cmd = (["bash", "-c", f"source {emsdk} >/dev/null 2>&1 && ./{script}"]
           if emsdk.exists() else [f"./{script}"])
    return _run(cmd, tree, timeout)[:2]


def _pin(root, baseline_dist, baseline_sha, cfg) -> dict:
    """Ensure the frozen reference; hash both dists."""
    ev = cfg["evaluation"]
    if not (baseline_dist / "ioquake3.wasm").exists():
        raise SystemExit("no baseline build to compare against")
    ref = gate.load_reference(root, baseline_sha,
                              ev.get("allow_gate_changes", False))
    if ref is None:
        raise SystemExit("baseline has no loop/reference.json: no frozen "
                         "all-C reference to compare against")
    try:
        reference = gate.ensure_reference(
            root, ref, baseline_sha, baseline_dist,
            lambda tree: build_engine(tree, ev.get("step_timeout_s", 900)))
    except RuntimeError as e:
        raise SystemExit(str(e))
    return {"baseline": gate.manifest(baseline_dist),
            "reference": gate.manifest(reference)}


def prepare(root: Path, baseline_sha: str, cfg: dict) -> dict:
    """On main, before the agent: snapshot main's build and the frozen
    reference. Returns their hashes for evaluate() to verify later."""
    ev = cfg["evaluation"]
    dist = root / "dist"
    if ev.get("build", True) or not (dist / "ioquake3.wasm").exists():
        # Always rebuild: dist/ may hold the previous, rejected candidate.
        print("building main for the baseline snapshot")
        code, out = build_engine(root, ev.get("step_timeout_s", 900))
        if code != 0:
            raise SystemExit(f"baseline build failed:\n{out[-2000:]}")
    snapshot = gate.copy_artifacts(dist, root / "loop" / ".baseline-dist",
                                   dist / gate.PACK)
    (snapshot / "baseline-commit").write_text(baseline_sha)
    return _pin(root, snapshot, baseline_sha, cfg)


def prepare_manual(root: Path, baseline_sha: str, cfg: dict,
                   force_rebuild: bool = False) -> dict:
    """`loop evaluate` / `loop resume` run after the fact: main can no
    longer be built in place, so export it and build it separately."""
    ev = cfg["evaluation"]
    snapshot = root / "loop" / ".baseline-dist"
    stamp = snapshot / "baseline-commit"
    need_build = (
        not (stamp.exists() and stamp.read_text() == baseline_sha
             and (snapshot / "ioquake3.wasm").exists())
        or (force_rebuild and ev.get("build", True))
    )
    if need_build:
        print("building the baseline commit in a separate tree")
        tree = gate.export(root, baseline_sha, root / "loop" / ".gate" /
                           "baseline-src", gate.BUILD_INPUTS)
        code, out = build_engine(tree, ev.get("step_timeout_s", 900))
        if code != 0:
            raise SystemExit(f"baseline build failed:\n{out[-2000:]}")
        pack = root / "dist" / gate.PACK
        saved_pack = None
        if not pack.exists() and (snapshot / gate.PACK).exists():
            saved_pack = root / "loop" / ".gate" / "saved-harness.pk3"
            saved_pack.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(snapshot / gate.PACK, saved_pack)
            pack = saved_pack
        try:
            gate.copy_artifacts(tree / "dist", snapshot, pack)
        finally:
            if saved_pack is not None:
                saved_pack.unlink(missing_ok=True)
        stamp.write_text(baseline_sha)
    return _pin(root, snapshot, baseline_sha, cfg)


def evaluate(root: Path, db, attempt_id: str, baseline_sha: str,
             cfg: dict, log_dir: Path, pins: dict | None = None) -> bool:
    """Run the gate, record every step, return overall pass.

    pins: result of prepare(); required when seeded_compare is on."""
    ev = cfg["evaluation"]
    timeout = ev.get("step_timeout_s", 900)
    steps = []
    work = root / "loop" / ".gate"
    baseline = root / "loop" / ".baseline-dist"
    reference = root / "loop" / ".reference-dist"
    candidate = work / "candidate-dist"
    seeded_out = log_dir / f"seeded-{attempt_id}"
    # From git objects, so edits to the working tree cannot reach it.
    trusted = gate.trusted_checkout(root, baseline_sha)
    # A leftover report must never be recorded as this attempt's number.
    coverage = root / "harness" / "out" / "coverage.json"
    coverage.unlink(missing_ok=True)

    def step(name, fn):
        steps.append((name, fn))

    def harness(script, *args):
        return _run([_python(root), str(trusted / "harness" / script),
                     *args], trusted, timeout)[:2]

    def stage_candidate():
        pack = baseline / gate.PACK
        gate.copy_artifacts(root / "dist", candidate,
                            pack if pack.exists()
                            else root / "dist" / gate.PACK)

    def pin_problem(name, dist):
        want = (pins or {}).get(name)
        if not want or "ioquake3.wasm" not in want:
            return f"no pinned {name} dist (prepare() not run?)"
        if gate.manifest(dist) != want:
            return f"{name} dist changed since it was pinned"
        return None

    def s_forbidden():
        bad = forbidden_paths(root, baseline_sha)
        return (1, "forbidden paths:\n" + "\n".join(bad)) if bad else \
            (0, "no forbidden paths in diff")

    def s_integrity():
        changed = gate.protected_changes(root, baseline_sha)
        if not changed:
            return 0, "gate files unchanged"
        msg = "candidate changes gate files:\n" + "\n".join(changed)
        if ev.get("allow_gate_changes", False):
            return 0, msg + "\nallowed by operator (--allow-gate-changes)"
        return 1, msg + ("\noperator must review, then rerun with "
                         "--allow-gate-changes")

    def s_guard():
        # $0 points into the candidate tree, so the trusted script text
        # checks that tree.
        script = (trusted / "tools" / "check-no-assets.sh").read_text()
        return _run(["bash", "-c", script,
                     str(root / "tools" / "check-no-assets.sh")],
                    root, timeout)[:2]

    def s_build():
        # A build that silently produces nothing must not reuse old output.
        for name in gate.ARTIFACTS:
            (root / "dist" / name).unlink(missing_ok=True)
        return build_engine(root, timeout)

    def s_smoke():
        stage_candidate()
        return harness("smoke.py", "--dist", str(candidate))

    seed_args = ["--demo", ev["demo"], "--seed", str(ev["seed"]),
                 "--samples", str(ev["samples"])]

    def s_seeded():
        problem = pin_problem("baseline", baseline)
        if problem:
            return 2, problem
        stage_candidate()
        return harness("playback.py", "compare", *seed_args,
                       "--baseline-dist", str(baseline),
                       "--candidate-dist", str(candidate),
                       "--out", str(seeded_out))

    def s_reference():
        problem = pin_problem("reference", reference)
        if problem:
            return 2, problem
        dist = gate.copy_artifacts(reference, work / "reference-dist",
                                   baseline / gate.PACK)
        code, out = harness("playback.py", "record", *seed_args,
                            "--dist", str(dist),
                            "--out", str(seeded_out / "reference"))
        if code != 0:
            return code, out
        code, diff = harness("playback.py", "compare-ledgers",
                             str(seeded_out / "reference"),
                             str(seeded_out / "candidate"))
        return code, out + diff

    def s_oracles():
        try:
            oracles = gate.load_oracles(root, baseline_sha, trusted,
                                        ev.get("allow_gate_changes", False))
        except ValueError as e:
            return 2, f"cannot run the slice oracles: {e}"
        if not oracles:
            return 0, "no slice oracles"
        stage_candidate()
        log = []
        for name, commands in oracles:
            values = {"{python}": _python(root), "{dist}": str(candidate),
                      "{out}": str(log_dir / f"oracles-{attempt_id}" / name)}
            for command in commands:
                argv = [values.get(a, a) for a in command]
                code, out, dur = _run(argv, trusted / gate.ORACLES / name,
                                      timeout)
                log.append(f"== {name}: {' '.join(command)} -> exit {code} "
                           f"({dur:.0f}s)\n{out}")
                if code != 0:
                    return code, "\n".join(log)
        return 0, "\n".join(log)

    def measure_progress():
        code, out = build_engine(root, timeout, "tools/build-profile.sh")
        if code != 0:
            return code, out
        return _run([_python(root), str(trusted / "tools" / "profile.py"),
                     "run", *seed_args, "--dist", str(root / "dist-profile"),
                     "--out-dir", str(coverage.parent)],
                    trusted, timeout)[:2]

    step("forbidden-paths", s_forbidden)
    step("gate-integrity", s_integrity)
    step("check-no-assets", s_guard)
    if ev.get("build", True):
        step("build", s_build)
    if ev.get("smoke", True):
        step("smoke", s_smoke)
    if ev.get("seeded_compare", True):
        step("seeded-compare", s_seeded)
        step("reference-compare", s_reference)
    if ev.get("oracles", True):
        step("oracles", s_oracles)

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

    if passed and ev.get("measure_progress", False):
        t0 = time.monotonic()
        code, out = measure_progress()
        if code != 0:
            coverage.unlink(missing_ok=True)
        db.record_evaluation(attempt_id, "measure-progress",
                             "pass" if code == 0 else "fail", code,
                             time.monotonic() - t0, out)
        print(f"  measure-progress: {'ok' if code == 0 else 'FAILED'} "
              "(informational, does not gate)")
        if code != 0:
            print("    " + "\n    ".join(out.strip().splitlines()[-8:]))
    return passed
