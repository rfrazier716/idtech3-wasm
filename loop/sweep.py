"""Sweep: check the checks, on main, off the per-attempt path.

    python3 -m loop sweep [--ref main] [--slots 1]

Per-attempt gate runs leave out what tests the deterministic checks
themselves rather than the candidate: negative tests, determinism
re-runs, and variants (bot-match-maps aggressor-4242). The sweep runs
them on main HEAD: every check's "sweep_commands" (its "commands" if it
has none), and the corpus sessions twice against the locked goldens. A red
sweep is recorded in the `sweeps` table and printed loudly; the
pipeline runs one when it is idle and enough merges or hours have
passed (config "sweep"). Not built yet: bisecting a red sweep to the
culprit merge, and stopping the merge lane on red
(loop/gate-redesign-plan.md, section 6).
"""
import time
from pathlib import Path

from . import corpus as corpus_mod
from . import gate
from .evaluate import (_corpus_order, _python, _run, build_engine,
                       run_checks, run_pool)
from .gitutil import git, head_sha


def sweep_checks(tree: Path, trusted: Path) -> list:
    """[(name, sweep commands, dir)] of the checks in the trusted
    checkout. The sweep runs every check regardless of its crate
    scoping: scoping only prunes the per-attempt gate."""
    out = []
    for name, base in sorted(gate.check_locations(tree, "HEAD").items()):
        spec = trusted / base / name / gate.CHECK_SPEC
        if not spec.is_file():
            spec = trusted / base / name / gate.LEGACY_CHECK_SPEC
        text = spec.read_text()
        # A check retired into the corpus has empty "commands"; its
        # sweep_commands (negative tests) are what the sweep runs. A
        # check with neither must fail loudly, not pass on no commands.
        commands = (gate.check_commands(text, "sweep_commands")
                    or gate.check_commands(text))
        if not commands:
            raise ValueError(f"{name}: no sweep or per-attempt commands")
        out.append((name, commands, base + name))
    return out


def tree_path(root: Path) -> Path:
    """The pinned-main worktree sweeps run in."""
    return root / "loop" / ".worktrees" / "main"


def run(root: Path, cfg: dict, db, log_dir: Path, ref: str = "main",
        slots: int | None = None, nice: int | None = None) -> bool:
    scfg = cfg.get("sweep", {})
    slots = slots or int(scfg.get("slots", 1))
    nice = nice if nice is not None else int(scfg.get("nice", 10))
    ev = cfg["evaluation"]
    timeout = int(scfg.get("step_timeout_s", ev.get("step_timeout_s", 900)
                           * 2))
    sha = git(root, "rev-parse", ref).stdout.strip()
    # Pinned-main worktree, shared with the pipeline main lane: the
    # one second tree, because a sweep overlaps the agent working
    # in the primary tree. Strictly reset to the pinned commit.
    tree = tree_path(root)
    if (tree / ".git").exists():
        git(tree, "checkout", "-f", "--detach", sha, check=False)
        git(tree, "reset", "--hard", sha, check=False)
        git(tree, "clean", "-fd", check=False)
    if not (tree / ".git").exists() or head_sha(tree) != sha:
        git(root, "worktree", "prune", check=False)
        if tree.exists():
            git(root, "worktree", "remove", "--force", str(tree),
                check=False)
        git(root, "worktree", "add", "--detach", str(tree), sha)
    from .regress import _seed
    _seed(root, tree)
    out_dir = log_dir / f"sweep-{sha[:12]}-{int(time.time())}"
    out_dir.mkdir(parents=True, exist_ok=True)
    t0 = time.monotonic()
    sweep_id = db.start_sweep(sha)
    parts, ok = [], True

    code, out = build_engine(tree, timeout, nice=nice)
    parts.append(f"== build -> exit {code}\n{out[-3000:]}")
    if code != 0:
        ok = False
    else:
        trusted = gate.trusted_checkout(tree, sha)
        for name in ("engine", "web", "rust", "binder"):
            link = trusted / name
            if not link.exists():
                link.symlink_to(tree / name, target_is_directory=True)
        pack = tree / "dist" / gate.PACK
        dist = gate.copy_artifacts(tree / "dist", tree / "loop" / ".gate" /
                                   "sweep-dist", pack)
        # Corpus twice: determinism of the product on the locked goldens.
        try:
            goldens = corpus_mod.ensure_goldens(
                tree, trusted, sha, pack, _python(tree),
                lambda t: build_engine(t, timeout), timeout)
            def corpus_job(run_no, session):
                def fn():
                    c, o, _ = _run(
                        ["nice", "-n", str(nice), _python(tree),
                         str(trusted / corpus_mod.CORPUS_DIR / "session.py"),
                         "run", "--session", session, "--dist", str(dist),
                         "--golden", str(goldens[session]), "--out",
                         str(out_dir / f"corpus-{session}-{run_no}")],
                        trusted, timeout)
                    return c, o
                return (run_no, session), fn

            order = _corpus_order(list(goldens), {})
            jobs = [corpus_job(run_no, session)
                    for run_no in (1, 2) for session in order]
            results = run_pool(jobs, slots, stop_on_failure=False)
            rank = {s: i for i, s in enumerate(order)}
            for (run_no, session), c, o, d in sorted(
                    results, key=lambda r: (r[0][0], rank[r[0][1]])):
                parts.append(f"== corpus {session} run {run_no} -> "
                             f"exit {c} ({d:.0f}s)\n{o[-2000:]}")
                ok = ok and c == 0
        except corpus_mod.GoldenError as e:
            parts.append(f"== corpus: goldens unavailable: {e}")
            ok = False
        code, text = run_checks(tree, trusted, sweep_checks(tree, trusted),
                                dist, out_dir / "checks", timeout, slots,
                                stop_on_failure=False, nice=nice)
        parts.append(text)
        ok = ok and code == 0
    dur = time.monotonic() - t0
    text = "\n".join(parts)
    (out_dir / "sweep.log").write_text(text)
    db.finish_sweep(sweep_id, "green" if ok else "red", dur, text)
    print(f"sweep {sha[:12]}: {'GREEN' if ok else 'RED'} in "
          f"{dur / 60:.1f} min; log {out_dir / 'sweep.log'}")
    return ok
