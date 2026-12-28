"""Independent evaluation gate.

Runs after the agent exits, regardless of what the agent claimed.
Steps, in order, stop at first failure (rest recorded as skipped):

  sanity             the baseline's tools/sanity.py --baseline on the
                     candidate tree (evaluation.sanity): forbidden
                     paths, asset guard, rust guardrails, fmt/clippy/
                     check/test, python syntax, check specs. A failure
                     here is an ADMISSION REJECTION, not an evaluation
                     failure: nothing below runs, and the pipeline
                     bounces the failure list back to the agent.
  gate-integrity     candidate did not edit the gate (loop/gate.py);
                     stays here: the candidate cannot self-certify
  build              tools/build.sh (emsdk sourced if present)
  corpus             fixed corpus sessions (harness/corpus/) on the
                     candidate build, against locked goldens recorded once
                     from the frozen all-C reference (evaluation.corpus)
  checks            deterministic checks (harness/checks/<slice>/):
                     a merged one's per-attempt "commands" only when
                     the diff mutates a crate its root "crates"
                     transitively depend on (binder/shim diffs
                     select none; corpus
                     scenarios are law and always run; a "c_only" or
                     legacy spec selects by "paths", one declaring
                     neither always runs), plus the
                     "commands" and "sweep_commands" of any the
                     candidate adds; evaluation.check_slots at a time

Legacy steps, off once evaluation.corpus is on (kept for the side-by-
side period and the loop's own tests): smoke, seeded-compare (main's
build vs the candidate) and reference-compare (frozen all-C build,
recorded again every attempt).

Harness code and tolerances always come from the baseline commit (or,
in `loop gate-regress` replays, from the gate commit under test), not
the candidate's working tree. All dists share the pack snapshotted
before the agent ran; only the engine artifacts differ.

After a pass, measure-progress (evaluation.measure_progress) runs the
profile build. It is recorded but never decides the outcome; the
pipeline runs it on main after merges instead (main lane).
"""
import json
import os
import shutil
import signal
import subprocess
import threading
import time
from pathlib import Path

from . import corpus as corpus_mod
from . import gate
from .gitutil import changed_files

# Legacy copy: the gate no longer uses these (tools/sanity.py carries its
# own), kept for tests and `loop` callers.
FORBIDDEN_SUFFIXES = (".pk3", ".zip", ".data", ".wasm", ".7z", ".tar",
                      ".tar.gz", ".tga", ".wav", ".ogg", ".mp3", ".db",
                      ".dm_68", ".dm_71")
FORBIDDEN_PREFIXES = ("dist/", "harness/out/", ".venv/", "build/",
                      "loop/logs/", "loop/.baseline-dist/",
                      "loop/.reference-dist/", "loop/.gate/",
                      "loop/.worktrees/", "loop/.pipeline.lock")
MAX_FILE_BYTES = 1_048_576
SANITY_STEP = "sanity"


def admission_rejected(evaluations) -> bool:
    """True if the recorded steps show the candidate failed sanity: an
    admission rejection that never consumed an evaluation."""
    return any(e["step"] == SANITY_STEP and e["status"] == "fail"
               for e in evaluations)


def sanity_failures(db, attempt_id) -> str:
    """The sanity failure list to hand back to the agent."""
    return db.evaluation_output(attempt_id, SANITY_STEP)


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
    """-> (exit code, stdout+stderr, seconds). On timeout the whole
    process group goes (browsers, xvfb), exit 124."""
    env = dict(os.environ)
    if env_extra:
        env.update(env_extra)
    t0 = time.monotonic()
    p = subprocess.Popen(cmd, cwd=root, stdout=subprocess.PIPE,
                         stderr=subprocess.STDOUT, text=True, env=env,
                         start_new_session=True)
    try:
        out, _ = p.communicate(timeout=timeout)
        return p.returncode, out, time.monotonic() - t0
    except subprocess.TimeoutExpired:
        try:
            os.killpg(p.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        out, _ = p.communicate()
        return 124, (out or "") + f"\nTIMEOUT after {timeout}s", \
            time.monotonic() - t0


def _check_order(names, times: dict):
    """Longest first (last recorded wall time), so 2 slots finish
    together; unknown checks (new ones) first of all."""
    return sorted(names, key=lambda n: -times.get(n, 1e9))


# Static longest-first guess for the corpus sessions (S4, S2, S5, S3,
# S6, S1, S8, S7 by the checks they replace), until corpus-times.json
# in the gate cache has measured wall times.
CORPUS_ORDER = ("ctf", "ffa", "lifecycle", "ffa-shouse", "netsched",
                "demo", "synthvm", "scenes")


def _corpus_order(names, times: dict):
    """Longest first: measured wall time when known, else the static
    order above (unknown sessions last)."""
    def estimate(name):
        if name in times:
            return times[name]
        if name in CORPUS_ORDER:
            return (len(CORPUS_ORDER) - CORPUS_ORDER.index(name)) * 60
        return 0
    return sorted(names, key=lambda n: -estimate(n))


def run_pool(jobs, slots: int, stop_on_failure: bool = True):
    """jobs: [(name, fn)], fn() -> (code, text). Runs `slots` at a time;
    after the first failure no new job starts (unless not
    stop_on_failure). -> [(name, code, text, seconds)] in completion
    order, skipped jobs absent."""
    results, lock = [], threading.Lock()
    pending = list(jobs)
    failed = threading.Event()

    def worker():
        while True:
            with lock:
                if not pending or failed.is_set():
                    return
                name, fn = pending.pop(0)
            t0 = time.monotonic()
            try:
                code, text = fn()
            except Exception as e:  # a crashing job fails, not the gate
                code, text = 2, f"{type(e).__name__}: {e}"
            with lock:
                results.append((name, code, text, time.monotonic() - t0))
            if code != 0 and stop_on_failure:
                failed.set()

    threads = [threading.Thread(target=worker, daemon=True)
               for _ in range(max(1, slots))]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    return results


def _python(root: Path) -> str:
    venv = root / ".venv" / "bin" / "python"
    return str(venv) if venv.exists() else "python3"


def build_engine(tree: Path, timeout, script="tools/build.sh", nice=None):
    """Build `tree` -> (exit_code, output): the product into dist/, then
    the debug build the harness runs against into dist-debug/. A tree
    from before the product/debug split ignores --debug and rebuilds
    dist/, which carried the harness then (gate.harness_dist)."""
    emsdk = next((p for p in (Path.home() / "workspace" / "emsdk",
                              Path.home() / ".emsdk")
                  if (p / "emsdk_env.sh").exists()), None)
    cmd = (["bash", "-c", f"source {emsdk / 'emsdk_env.sh'} >/dev/null 2>&1"
            f" && ./{script} && ./{script} --debug"] if emsdk
           else ["bash", "-c", f"./{script} && ./{script} --debug"])
    if nice is not None:
        cmd = ["nice", "-n", str(nice), *cmd]
    return _run(cmd, tree, timeout)[:2]


def _pin(root, baseline_dist, baseline_sha, cfg) -> dict:
    """Ensure the frozen reference; hash both dists."""
    ev = cfg["evaluation"]
    if not (baseline_dist / "host_web.wasm").exists():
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
            "reference": gate.manifest(reference,
                                       gate.REFERENCE_ARTIFACTS)}


def prepare(root: Path, baseline_sha: str, cfg: dict) -> dict:
    """On main, before the agent: snapshot main's build and the frozen
    reference. Returns their hashes for evaluate() to verify later."""
    ev = cfg["evaluation"]
    dist = root / "dist"
    if ev.get("build", True) or not (dist / "host_web.wasm").exists():
        # Always rebuild: dist/ may hold the previous, rejected candidate.
        print("building main for the baseline snapshot")
        code, out = build_engine(root, ev.get("step_timeout_s", 900))
        if code != 0:
            raise SystemExit(f"baseline build failed:\n{out[-2000:]}")
    snapshot = gate.copy_artifacts(gate.harness_dist(root),
                                   root / "loop" / ".baseline-dist",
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
             and (snapshot / "host_web.wasm").exists())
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
            gate.copy_artifacts(gate.harness_dist(tree), snapshot, pack)
        finally:
            if saved_pack is not None:
                saved_pack.unlink(missing_ok=True)
        stamp.write_text(baseline_sha)
    return _pin(root, snapshot, baseline_sha, cfg)


def run_checks(root: Path, trusted: Path, checks, dist: Path,
               out_dir: Path, timeout: int, slots: int,
               stop_on_failure: bool = True, nice: int | None = None):
    """Run deterministic checks [(name, commands[, dir])] from the trusted
    checkout on `dist`, `slots` at a time, longest first. -> (exit code
    of the first failure or 0, summary text with failures last).
    Full logs: out_dir/<name>.log."""
    out_dir.mkdir(parents=True, exist_ok=True)
    times_file = corpus_mod.cache_root(root) / "check-times.json"
    try:
        times = json.loads(times_file.read_text())
    except (OSError, ValueError):
        times = {}
    specs = {c[0]: c[1] for c in checks}
    dirs = {c[0]: (c[2] if len(c) > 2 else gate.CHECKS + c[0])
            for c in checks}
    prefix = ["nice", "-n", str(nice)] if nice is not None else []

    def job(name):
        def fn():
            values = {"{python}": _python(root), "{dist}": str(dist),
                      "{out}": str(out_dir / name)}
            log = []
            code = 0
            for command in specs[name]:
                argv = prefix + [values.get(a, a) for a in command]
                code, out, dur = _run(argv, trusted / dirs[name],
                                      timeout)
                log.append(f"== {name}: {' '.join(command)} -> exit "
                           f"{code} ({dur:.0f}s)\n{out}")
                if code != 0:
                    break
            text = "\n".join(log)
            (out_dir / f"{name}.log").write_text(text)
            return code, text
        return name, fn

    order = _check_order(list(specs), times)
    results = run_pool([job(n) for n in order], slots, stop_on_failure)
    if stop_on_failure:  # per-attempt times only; sweeps run longer
        for name, code, _, dur in results:
            if code == 0:
                times[name] = round(dur, 1)
        try:
            times_file.write_text(json.dumps(times, indent=1,
                                             sort_keys=True))
        except OSError:
            pass
    failed = [r for r in results if r[1] != 0]
    ran = {r[0] for r in results}
    summary = [f"{n}: {'pass' if c == 0 else f'FAIL exit {c}'} "
               f"({d:.0f}s)" for n, c, _, d in results]
    summary += [f"{n}: not run (stopped after a failure)"
                for n in order if n not in ran]
    head = (f"{len(results)} of {len(order)} checks run, {slots} at a "
            f"time; logs in {out_dir}\n" + "\n".join(summary))
    # Failures last: the DB keeps the tail of this text.
    body = "\n".join(t for _, c, t, _ in results if c == 0)[-4000:]
    tail = "\n".join(t[-6000:] for _, c, t, _ in failed)
    return (failed[0][1] if failed else 0), \
        "\n".join(x for x in (head, body, tail) if x)


def evaluate(root: Path, db, attempt_id: str, baseline_sha: str,
             cfg: dict, log_dir: Path, pins: dict | None = None,
             gate_sha: str | None = None) -> bool:
    """Run the gate, record every step, return overall pass.

    pins: result of prepare(); required when seeded_compare is on.
    gate_sha: judge with the gate code of this commit instead of the
    baseline's (loop gate-regress replays only)."""
    ev = cfg["evaluation"]
    timeout = ev.get("step_timeout_s", 900)
    steps = []
    work = root / "loop" / ".gate"
    baseline = root / "loop" / ".baseline-dist"
    reference = root / "loop" / ".reference-dist"
    candidate = work / "candidate-dist"
    seeded_out = log_dir / f"seeded-{attempt_id}"
    # From git objects, so edits to the working tree cannot reach it.
    trusted = gate.trusted_checkout(root, gate_sha or baseline_sha)
    allow_gate = ev.get("allow_gate_changes", False)
    # A leftover report must never be recorded as this attempt's number.
    coverage = root / "harness" / "out" / "coverage.json"
    coverage.unlink(missing_ok=True)

    def step(name, fn):
        steps.append((name, fn))

    def harness(script, *args):
        return _run([_python(root), str(trusted / "harness" / script),
                     *args], trusted, timeout)[:2]

    def stage_candidate():
        gate.copy_artifacts(gate.harness_dist(root), candidate, pack_path())

    def pin_problem(name, dist):
        want = (pins or {}).get(name)
        marker = ("ioquake3.wasm" if name == "reference"
                  else "host_web.wasm")
        if not want or marker not in want:
            return f"no pinned {name} dist (prepare() not run?)"
        artifacts = (gate.REFERENCE_ARTIFACTS if name == "reference"
                     else gate.ARTIFACTS)
        if gate.manifest(dist, artifacts) != want:
            return f"{name} dist changed since it was pinned"
        return None

    def s_sanity():
        script = trusted / "tools" / "sanity.py"
        if not script.is_file():
            return 2, "gate infrastructure: tools/sanity.py missing from " \
                      "the trusted checkout"
        env = {"CARGO_TARGET_DIR": os.environ.get(
            "CARGO_TARGET_DIR",
            str(Path.home() / ".cache" / "idtech3-wasm" /
                "cargo-target"))}
        skip = ev.get("sanity_skip") or []
        return _run([_python(root), str(script), "--root", str(root),
                     "--baseline", baseline_sha,
                     *(["--skip", ",".join(skip)] if skip else [])],
                    trusted, timeout,
                    env_extra=env)[:2]

    def s_integrity():
        changed = gate.protected_changes(root, baseline_sha)
        if not changed:
            return 0, "gate files unchanged"
        msg = "candidate changes gate files:\n" + "\n".join(changed)
        if ev.get("allow_gate_changes", False):
            return 0, msg + "\nallowed by operator (--allow-gate-changes)"
        return 1, msg + ("\noperator must review, then rerun with "
                         "--allow-gate-changes")

    def s_build():
        # A build that silently produces nothing must not reuse old output.
        for name in gate.ARTIFACTS:
            (root / "dist" / name).unlink(missing_ok=True)
            (root / gate.DEBUG_DIST / name).unlink(missing_ok=True)
        return build_engine(root, timeout)

    def s_artifact_guardrails():
        # Same artifact guardrails GitHub CI runs, judged by the
        # trusted checkout's script against the candidate build:
        # product imports exact-gl, cbot absence, and every linked
        # object a Rust codegen unit (no C in the product).
        script = trusted / "tools" / "check-rust-guardrails.py"
        if not script.is_file() or \
                "check_product_imports" not in script.read_text():
            # Baseline predates product guardrails; its harness
            # mode would judge a build the candidate no longer makes.
            return 0, "trusted checkout predates product guardrails"
        return _run([_python(root), str(script), "product",
                     "--root", str(root)], root, timeout)[:2]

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
                                   baseline / gate.PACK,
                                   gate.REFERENCE_ARTIFACTS)
        code, out = harness("playback.py", "record", *seed_args,
                            "--dist", str(dist),
                            "--out", str(seeded_out / "reference"))
        if code != 0:
            return code, out
        code, diff = harness("playback.py", "compare-ledgers",
                             str(seeded_out / "reference"),
                             str(seeded_out / "candidate"))
        return code, out + diff

    def pack_path():
        # Legacy: the pack snapshotted with main's build. Corpus: the
        # tree's pack, which goldens.lock pins by hash.
        pack = baseline / gate.PACK
        return pack if pack.exists() and not ev.get("corpus", False) \
            else root / "dist" / gate.PACK

    def s_corpus():
        try:
            goldens = corpus_mod.ensure_goldens(
                root, trusted, baseline_sha, pack_path(), _python(root),
                lambda tree: build_engine(tree, timeout), timeout,
                allow_gate)
        except corpus_mod.GoldenError as e:
            return 2, f"locked goldens unavailable (gate infrastructure, not " \
                      f"the candidate): {e}"
        stage_candidate()
        slots = int(ev.get("corpus_slots", 2))
        out_dir = log_dir / f"corpus-{attempt_id}"
        out_dir.mkdir(parents=True, exist_ok=True)
        times_file = corpus_mod.cache_root(root) / "corpus-times.json"
        try:
            times = json.loads(times_file.read_text())
        except (OSError, ValueError):
            times = {}

        def job(session):
            def fn():
                code, out, _ = _run(
                    [_python(root), str(trusted / corpus_mod.CORPUS_DIR /
                                        "session.py"), "run",
                     "--session", session, "--dist", str(candidate),
                     "--golden", str(goldens[session]),
                     "--out", str(out_dir / session)],
                    trusted, timeout)
                (out_dir / f"{session}.log").write_text(out)
                return code, out
            return session, fn

        order = _corpus_order(list(goldens), times)
        results = run_pool([job(s) for s in order], slots)
        for name, code, _, dur in results:
            if code == 0:
                times[name] = round(dur, 1)
        try:
            times_file.write_text(json.dumps(times, indent=1,
                                             sort_keys=True))
        except OSError:
            pass
        failed = [r for r in results if r[1] != 0]
        ran = {r[0] for r in results}
        summary = [f"{n}: {'pass' if c == 0 else f'FAIL exit {c}'} "
                   f"({d:.0f}s)" for n, c, _, d in results]
        summary += [f"{n}: not run (stopped after a failure)"
                    for n in order if n not in ran]
        head = (f"{len(results)} of {len(order)} corpus sessions run, "
                f"{slots} at a time; logs in {out_dir}\n"
                + "\n".join(summary))
        # Failures last: the DB keeps the tail of this text.
        body = "\n".join(f"== {n} -> exit {c} ({d:.0f}s)\n{t}"
                          for n, c, t, d in results if c == 0)[-4000:]
        tail = "\n".join(f"== {n} -> exit {c} ({d:.0f}s)\n{t[-6000:]}"
                          for n, c, t, d in failed)
        return (failed[0][1] if failed else 0), \
            "\n".join(x for x in (head, body, tail) if x)

    def s_checks():
        try:
            checks, scoped_out = gate.load_checks(
                root, baseline_sha, trusted, allow_gate, gate_sha)
        except ValueError as e:
            return 2, f"cannot run the slice checks: {e}"
        note = (f"scoped out (diff mutates none of their crates): "
                f"{', '.join(scoped_out)}\n" if scoped_out else "")
        ages = []
        for name, _commands, rel_dir in checks:
            for spec_name in (gate.CHECK_SPEC, gate.LEGACY_CHECK_SPEC):
                spec = trusted / rel_dir / spec_name
                if spec.is_file():
                    try:
                        since = json.loads(
                            spec.read_text()).get("provisional_since")
                    except ValueError:
                        since = None
                    if since:
                        ages.append(f"{name} (provisional since {since})")
                    break
        if ages:
            note += "provisional checks running: " + ", ".join(ages) + "\n"
        if not checks:
            return 0, note + "no slice checks apply to this diff"
        stage_candidate()
        code, out = run_checks(root, trusted, checks, candidate,
                               log_dir / f"checks-{attempt_id}", timeout,
                               int(ev.get("check_slots", 1)))
        return code, note + out

    def measure_progress():
        # Legacy elimination is proven by the product linker map
        # (every linked object Rust), not by a profile build: the
        # binder/profile machinery retired with the harness build.
        script = trusted / "tools" / "check-rust-guardrails.py"
        code, out = _run([_python(root), str(script), "product",
                          "--root", str(root)], root, timeout)[:2]
        if code == 0:
            coverage.parent.mkdir(parents=True, exist_ok=True)
            coverage.write_text(json.dumps({
                "legacy_instructions": 0, "ours_instructions": 1,
                "shim_instructions": 0,
                "baseline_legacy_instructions": 1,
                "baseline_total_instructions": 1}) + "\n")
        return code, out

    use_corpus = ev.get("corpus", False)
    if ev.get("sanity", True):
        step(SANITY_STEP, s_sanity)
    step("gate-integrity", s_integrity)
    if ev.get("build", True):
        step("build", s_build)
        if ev.get("artifact_guardrails", True):
            step("artifact-guardrails", s_artifact_guardrails)
    if use_corpus:
        step("corpus", s_corpus)
    else:
        if ev.get("smoke", True):
            step("smoke", s_smoke)
        if ev.get("seeded_compare", True):
            step("seeded-compare", s_seeded)
            step("reference-compare", s_reference)
    if ev.get("checks", ev.get("oracles", True)):
        step("checks", s_checks)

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


def measure_main(tree: Path, cfg: dict, nice: int = 19):
    """Main lane: build the raw product and prove no C is linked
    (product guardrails over the linker map). -> (exit code, output,
    coverage json or None). Informational; never gates anything.
    Replaces the retired profile/PGO measurement: legacy linked
    into the product is zero by construction, so the measured
    number is that proof, not an instruction count."""
    ev = cfg["evaluation"]
    timeout = ev.get("step_timeout_s", 900)
    coverage = tree / "harness" / "out" / "coverage.json"
    coverage.unlink(missing_ok=True)
    code, out = build_engine(tree, timeout, nice=nice)
    if code != 0:
        return code, out, None
    code, out2, _ = _run(["nice", "-n", str(nice), _python(tree),
                          str(tree / "tools" /
                              "check-rust-guardrails.py"),
                          "product", "--root", str(tree)],
                         tree, timeout)
    cov = None
    if code == 0:
        cov = json.dumps({
            "legacy_instructions": 0, "ours_instructions": 1,
            "shim_instructions": 0,
            "baseline_legacy_instructions": 1,
            "baseline_total_instructions": 1}) + "\n"
        coverage.parent.mkdir(parents=True, exist_ok=True)
        coverage.write_text(cov)
    return code, out + out2, cov
