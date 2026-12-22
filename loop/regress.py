"""Gate regression set: replay past candidates through a gate and diff
the verdicts with the recorded ones (loop/gate-redesign-plan.md, M0).

    python3 -m loop gate-regress [--only ID ...] [--gate-ref REF]

Each entry of loop/regress/set.json is a past attempt branch (or a
seeded mutant: a patch on a fixed base commit) with the verdict the gate
must reach. Every later gate change must reproduce every real-defect
verdict and catch every mutant.

Replays run in their own worktree (loop/.worktrees/regress), their own
DB and logs (loop/.regress/), never the loop's: a pinned golden
checkout that must coexist with whatever the primary tree holds. The candidate is judged
by the gate code of --gate-ref (default HEAD: the gate under test), with
the deterministic checks that existed at the candidate's baseline.
Results: loop/.regress/results-<time>.json and a table on stdout.
"""
import json
import shutil
import time
from datetime import datetime, timezone
from pathlib import Path

from .db import DB
from .evaluate import evaluate, substantive_files
from .gitutil import git, head_sha

SET = Path(__file__).resolve().parent / "regress" / "set.json"


def load_set(path: Path = SET) -> list[dict]:
    entries = json.loads(path.read_text())["entries"]
    for e in entries:
        if e.get("expected") not in ("pass", "fail", "noop"):
            raise ValueError(f"{e.get('id')}: expected must be pass, fail "
                             "or noop")
        if not (e.get("branch") or e.get("patch")):
            raise ValueError(f"{e['id']}: needs a branch or a patch")
    return entries


def _worktree(root: Path, path: Path, sha: str) -> Path:
    if path.exists():
        git(path, "checkout", "-f", "--detach", sha, check=False)
        git(path, "clean", "-fdq", "-e", "build/", "-e", "dist/",
            "-e", ".venv", "-e", "loop/.gate", "-e", "target/", check=False)
        if head_sha(path) == sha:
            return path
        git(root, "worktree", "remove", "--force", str(path), check=False)
        shutil.rmtree(path, ignore_errors=True)
    git(root, "worktree", "prune", check=False)
    git(root, "worktree", "add", "--detach", str(path), sha)
    return path


def _seed(root: Path, tree: Path):
    venv = tree / ".venv"
    if (root / ".venv").exists() and not venv.exists():
        venv.symlink_to(root / ".venv", target_is_directory=True)
    pack = root / "dist" / "baseoa" / "harness.pk3"
    dst = tree / "dist" / "baseoa" / "harness.pk3"
    if pack.exists():
        dst.parent.mkdir(parents=True, exist_ok=True)
        if not dst.exists() or dst.stat().st_size != pack.stat().st_size:
            shutil.copy2(pack, dst)


def candidate(root: Path, entry: dict, tree: Path) -> tuple[str, str]:
    """Check out the candidate in `tree` -> (baseline sha, head sha)."""
    if entry.get("patch"):
        base = entry["baseline"]
        _worktree(root, tree, base)
        patch = SET.parent / entry["patch"]
        git(tree, "apply", str(patch))
        git(tree, "-c", "user.name=gate-regress",
            "-c", "user.email=gate-regress@localhost",
            "commit", "-qam", f"mutant {entry['id']}")
        return base, head_sha(tree)
    sha = git(root, "rev-parse", entry["branch"]).stdout.strip()
    _worktree(root, tree, sha)
    return entry["baseline"], sha


def replay(root: Path, entry: dict, cfg: dict, gate_sha: str,
           work: Path) -> dict:
    tree = root / "loop" / ".worktrees" / "regress"
    t0 = time.monotonic()
    baseline, head = candidate(root, entry, tree)
    _seed(root, tree)
    rid = f"regress-{entry['id']}-{int(time.time())}"
    if not substantive_files(tree, baseline):
        verdict, steps = "noop", []
    else:
        db = DB(work / "regress.db")
        try:
            run_id = db.start_run("gate-regress", baseline)
            db.create_attempt(rid, run_id, f"regress/{entry['id']}",
                              baseline, "gate-regress")
            passed = evaluate(tree, db, rid, baseline, cfg, work / "logs",
                              gate_sha=gate_sha)
            steps = [{k: e[k] for k in ("step", "status", "duration_s")}
                     for e in db.attempt_detail(rid)["evaluations"]]
            db.finish_run(run_id, "pass" if passed else "fail")
        finally:
            db.close()
        verdict = "pass" if passed else "fail"
    wall = time.monotonic() - t0
    failed = [s["step"] for s in steps if s["status"] == "fail"]
    return {"id": entry["id"], "expected": entry["expected"],
            "verdict": verdict, "match": verdict == entry["expected"],
            "failed_step": failed[0] if failed else None,
            "wall_min": round(wall / 60, 1), "steps": steps,
            "baseline": baseline, "head": head, "replay_id": rid,
            "original": entry.get("original")}


def run(root: Path, cfg: dict, only=None, gate_ref="HEAD") -> int:
    gate_sha = git(root, "rev-parse", gate_ref).stdout.strip()
    # Recorded verdicts predate the lint rules (cargo fmt/clippy): a
    # merged candidate with findings in its files was legitimately
    # "pass". Every other sanity rule replays.
    cfg = {**cfg, "evaluation": {**cfg["evaluation"],
                                 "sanity_skip": ["cargo-fmt",
                                                 "cargo-clippy"]}}
    work = root / "loop" / ".regress"
    work.mkdir(parents=True, exist_ok=True)
    entries = [e for e in load_set() if not only or e["id"] in only]
    if only and len(entries) != len(set(only)):
        known = {e["id"] for e in load_set()}
        raise SystemExit(f"unknown entries: {sorted(set(only) - known)}")
    stamp = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    out = work / f"results-{stamp}.json"
    results = []
    for e in entries:
        print(f"gate-regress {e['id']}: expect {e['expected']}", flush=True)
        r = replay(root, e, cfg, gate_sha, work)
        results.append(r)
        out.write_text(json.dumps({"gate_sha": gate_sha,
                                   "results": results}, indent=2) + "\n")
        print(f"gate-regress {e['id']}: {r['verdict']} "
              f"({'as expected' if r['match'] else 'MISMATCH'}) "
              f"in {r['wall_min']} min"
              + (f", failed at {r['failed_step']}" if r["failed_step"]
                 else ""), flush=True)
    print(f"\n{'entry':58} {'expect':7} {'got':5} {'new min':>7} "
          f"{'old min':>7}")
    for r in results:
        old = (r.get("original") or {}).get("gate_minutes")
        print(f"{r['id'][:58]:58} {r['expected']:7} {r['verdict']:5} "
              f"{r['wall_min']:7} {old if old is not None else '-':>7}"
              + ("" if r["match"] else "  MISMATCH"))
    print(f"results: {out}")
    return 0 if all(r["match"] for r in results) else 1
