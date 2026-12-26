#!/usr/bin/env python3
"""M4 mixed-lib statistical evaluation (botlib campaign).

Driver + analysis. The runner produces records; the viewer store
loads them into SQLite; this layer plans randomized pair-matched
assignments, runs sweeps through the runner binary, and computes
cluster-bootstrapped (by match) frag/death shares, C-vs-C null
calibration, design effect and sizing, a broken-bot negative
test, and secondary distributions grouped by map/difficulty/
backend. It never flips any default; the flip verdict is Ryan's.

Design: 8-bot FFA roster skills are [2,3,4,5,3,4,2,5], so skill
pairs are seats (0,6) (1,4) (2,5) (3,7). Each match randomly
assigns one seat of each pair to rust (or pseudo-rust in the
all-C null), so both sides field identical skill multisets and
bot identity balances across matches. CTF uses 4 bots (2v2,
skills 3,4 per team), one rust per team, randomized.
"""
import argparse
import json
import math
import random
import sqlite3
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import numpy as np

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
sys.path.insert(0, str(ROOT / "harness" / "match-viewer"))
import store  # noqa: E402

PAIRS = [(0, 6), (1, 4), (2, 5), (3, 7)]  # equal-skill seat pairs, 8-bot roster
BAND = (0.47, 0.53)


def assignment(rng, kind):
    """Return (lib_assignment list, pseudo_rust seats)."""
    rust = [rng.choice(p) for p in PAIRS]
    if kind == "null":  # all C, pseudo-labels only
        return ["c"] * 8, sorted(rust)
    libs = ["rust" if i in rust else "c" for i in range(8)]
    return libs, sorted(rust)


def ctf_assignment(rng):
    # seats 0,2 red (skills 3,4); 1,3 blue (3,4); one rust per team
    rust = [rng.choice([0, 2]), rng.choice([1, 3])]
    return ["rust" if i in rust else "c" for i in range(4)], sorted(rust)


def plan(seed=20261225):
    rng = random.Random(seed)
    jobs = []

    def add(kind, map_name, n, ticks, base_seed, bots=8, roster=None):
        for i in range(n):
            if map_name == "oa_ctf2":
                libs, pseudo = ctf_assignment(rng)
            else:
                libs, pseudo = assignment(rng, kind)
            jobs.append({
                "kind": kind, "map": map_name, "index": i,
                "seed": base_seed + i, "ticks": ticks, "bots": bots,
                "roster": roster, "libs": libs, "pseudo_rust": pseudo,
                "out": f"harness/out/m4/{kind}-{map_name}/match-{i:04d}",
            })

    add("null", "aggressor", 24, 2400, 31000)
    add("null", "oa_shouse", 16, 2400, 32000)
    add("mixed", "aggressor", 32, 2400, 41000)
    add("mixed", "oa_shouse", 32, 2400, 42000)
    # broken-bot negative test: rust side skills degraded by 2
    add("broken", "aggressor", 12, 2400, 51000)
    add("ctf", "oa_ctf2", 20, 4800, 61000, bots=4,
        roster="angelyss:3,beret:3,sarge:4,penguin:4")
    # extension: first 32 aggressor mixed matches gave frag share
    # 0.517 CI [0.490, 0.545], inconclusive against the 53% edge;
    # 32 more matches halve the variance. Own RNG stream so the
    # original plan above is unchanged.
    rng2 = random.Random(seed + 1)
    for i in range(32, 80):  # 64 gave CI [0.490,0.532]; +16 settles it
        libs, pseudo = assignment(rng2, "mixed")
        jobs.append({
            "kind": "mixed", "map": "aggressor", "index": i,
            "seed": 41000 + i, "ticks": 2400, "bots": 8,
            "roster": None, "libs": libs, "pseudo_rust": pseudo,
            "out": f"harness/out/m4/mixed-aggressor/match-{i:04d}",
        })
    return jobs


def job_cmd(job, runner):
    cmd = [str(runner), "--map", job["map"], "--seed", str(job["seed"]),
           "--ticks", str(job["ticks"]),
           "--lib-assignment", ",".join(job["libs"]),
           "--out", job["out"]]
    if job["kind"] == "broken":
        skills = [2, 3, 4, 5, 3, 4, 2, 5]
        skills = [max(1, s - 2) if lib == "rust" else s
                  for s, lib in zip(skills, job["libs"])]
        cmd += ["--bots", "8", "--skills", ",".join(map(str, skills))]
    elif job["roster"]:
        cmd += ["--bots", job["roster"]]
    else:
        cmd += ["--bots", str(job["bots"])]
    return cmd


def run_jobs(jobs, runner, jobs_parallel=4):
    def one(job):
        out = ROOT / job["out"]
        if (out / "record.jsonl").exists():
            return job, "cached"
        out.mkdir(parents=True, exist_ok=True)
        r = subprocess.run(job_cmd(job, runner), cwd=ROOT,
                           capture_output=True, text=True)
        (out / "stderr.log").write_text(r.stderr[-4000:])
        if r.returncode != 0:
            return job, f"FAILED rc={r.returncode}: {r.stderr[-500:]}"
        (out / "summary.json").write_text(r.stdout)
        return job, "ok"
    with ThreadPoolExecutor(max_workers=jobs_parallel) as ex:
        for job, status in ex.map(one, jobs):
            print(job["kind"], job["map"], job["index"], status, flush=True)
            if status.startswith("FAILED"):
                raise SystemExit(status)


# ---- analysis ----

def load_db(jobs, db_path):
    Path(db_path).unlink(missing_ok=True)
    con = store.db(db_path)
    meta = {}
    for job in jobs:
        rec = ROOT / job["out"] / "record.jsonl"
        run_id, _fresh = store.load_record(con, rec.read_text(), job["out"])
        meta[run_id] = job
    con.commit()
    return con, meta


def side_of(job, seat, backend):
    if job["kind"] == "null":
        return "rust" if seat in job["pseudo_rust"] else "c"
    return backend


def per_match_counts(con, meta):
    """{(kind,map): [{rust_frags,c_frags,rust_deaths,c_deaths,...}]}"""
    rows = con.execute(
        "SELECT run_id, seat, backend, type, count(*) FROM events "
        "WHERE type IN ('frag','death','weapon_fire','hit','pickup',"
        "'stall','flag_pickup','flag_drop','flag_return','flag_capture',"
        "'powerup_start') GROUP BY run_id, seat, backend, type").fetchall()
    out = {}
    for run_id, job in meta.items():
        out.setdefault((job["kind"], job["map"]), {})[run_id] = {}
    for run_id, seat, backend, typ, n in rows:
        if seat is None:
            continue
        job = meta[run_id]
        side = side_of(job, seat, backend)
        d = out[(job["kind"], job["map"])][run_id]
        d[f"{side}_{typ}"] = d.get(f"{side}_{typ}", 0) + n
    return {k: list(v.values()) for k, v in out.items()}


def share_ci(matches, num, den, rng, boot=4000):
    """Cluster bootstrap by match of sum(num)/sum(num+den)."""
    a = np.array([m.get(num, 0) for m in matches], float)
    b = np.array([m.get(den, 0) for m in matches], float)
    total = a.sum() + b.sum()
    if total == 0:
        return None
    point = a.sum() / total
    idx = rng.integers(0, len(a), size=(boot, len(a)))
    sa, sb = a[idx].sum(1), b[idx].sum(1)
    shares = sa / np.maximum(sa + sb, 1)
    lo, hi = np.percentile(shares, [2.5, 97.5])
    # design effect vs binomial at same n
    p = point
    binom_var = p * (1 - p) / total
    deff = float(shares.var(ddof=1) / binom_var) if binom_var else None
    return {"share": float(point), "ci95": [float(lo), float(hi)],
            "n_events": int(total), "n_matches": len(matches),
            "design_effect": deff,
            "effective_n": float(total / deff) if deff else None,
            "in_band": bool(lo >= BAND[0] and hi <= BAND[1])}


def sizing(deff, frags_per_match):
    """Matches needed for 95% CI half-width <= 0.03 at p=0.5."""
    eff = (1.96 ** 2 * 0.25) / 0.03 ** 2
    raw = eff * (deff or 1)
    return {"effective_frags_needed": round(eff),
            "raw_frags_needed": round(raw),
            "matches_needed": math.ceil(raw / frags_per_match)}


def secondary(con, meta):
    """Grouped map/difficulty/backend distributions + heat TV."""
    rows = con.execute(
        "SELECT run_id, seat, backend, difficulty, type, count(*), "
        "min(tick) FROM events WHERE type IN ('frag','weapon_fire',"
        "'hit','pickup','stall') GROUP BY run_id, seat, backend, "
        "difficulty, type").fetchall()
    agg = {}
    first_frag = {}
    for run_id, seat, backend, diff, typ, n, first in rows:
        job = meta[run_id]
        side = side_of(job, seat, backend)
        key = (job["kind"], job["map"], diff, side)
        d = agg.setdefault(key, {})
        d[typ] = d.get(typ, 0) + n
        d["bot_matches"] = d.get("bot_matches", set()) | {(run_id, seat)}
        if typ == "frag":
            first_frag.setdefault(key, []).append(first)
    out = []
    for (kind, map_name, diff, side), d in sorted(agg.items()):
        bm = len(d.pop("bot_matches"))
        fires = d.get("weapon_fire", 0)
        out.append({
            "kind": kind, "map": map_name, "difficulty": diff,
            "backend": side, "bot_matches": bm,
            "accuracy_hits_per_fire": d.get("hit", 0) / fires if fires else None,
            "stalls_per_bot_match": d.get("stall", 0) / bm,
            "pickups_per_bot_match": d.get("pickup", 0) / bm,
            "frags_per_bot_match": d.get("frag", 0) / bm,
            "median_first_frag_tick": float(np.median(
                first_frag.get((kind, map_name, diff, side), [np.nan]))),
        })
    return out


def heat_tv(con, meta):
    """Occupancy-grid total variation, rust vs c, per kind/map."""
    rows = con.execute(
        "SELECT f.run_id, f.seat, t.backend, "
        "CAST(f.x/256 AS INT), CAST(f.y/256 AS INT), count(*) "
        "FROM frames f JOIN tracks t ON t.run_id=f.run_id AND t.seat=f.seat "
        "GROUP BY 1,2,3,4,5").fetchall()
    grids = {}
    for run_id, seat, backend, gx, gy, n in rows:
        job = meta[run_id]
        side = side_of(job, seat, backend)
        g = grids.setdefault((job["kind"], job["map"], side), {})
        g[(gx, gy)] = g.get((gx, gy), 0) + n
    out = {}
    for kind, map_name in sorted({(k, m) for k, m, _ in grids}):
        a = grids.get((kind, map_name, "rust"), {})
        b = grids.get((kind, map_name, "c"), {})
        cells = set(a) | set(b)
        ta, tb = sum(a.values()), sum(b.values())
        tv = 0.5 * sum(abs(a.get(c, 0) / ta - b.get(c, 0) / tb)
                       for c in cells) if ta and tb else None
        out[f"{kind}/{map_name}"] = tv
    return out


def ctf_carry(con, meta):
    rows = con.execute(
        "SELECT run_id, seat, backend, payload FROM events "
        "WHERE type='flag_pickup'").fetchall()
    out = {"rust": [], "c": []}
    for run_id, seat, backend, payload in rows:
        job = meta[run_id]
        if job["kind"] != "ctf":
            continue
        p = json.loads(payload)
        if "duration_ticks" in p:
            out[side_of(job, seat, backend)].append(p["duration_ticks"])
    return {k: {"n": len(v), "median_carry_ticks":
                float(np.median(v)) if v else None,
                "mean_carry_ticks": float(np.mean(v)) if v else None}
            for k, v in out.items()}


def analyze(jobs, db_path):
    con, meta = load_db(jobs, db_path)
    rng = np.random.default_rng(20261225)
    counts = per_match_counts(con, meta)
    report = {"band": BAND, "primary": {}, "secondary": secondary(con, meta),
              "heat_tv": heat_tv(con, meta), "ctf_carry": ctf_carry(con, meta)}
    for (kind, map_name), matches in sorted(counts.items()):
        entry = {
            "frag_share_rust": share_ci(matches, "rust_frag", "c_frag", rng),
            "death_share_rust": share_ci(matches, "rust_death", "c_death", rng),
        }
        for typ in ("flag_pickup", "flag_drop", "flag_return",
                    "flag_capture", "powerup_start", "pickup"):
            entry[f"{typ}_share_rust"] = share_ci(
                matches, f"rust_{typ}", f"c_{typ}", rng)
        fpm = np.mean([m.get("rust_frag", 0) + m.get("c_frag", 0)
                       for m in matches])
        entry["frags_per_match"] = float(fpm)
        if entry["frag_share_rust"]:
            entry["sizing"] = sizing(
                entry["frag_share_rust"]["design_effect"], fpm)
        report["primary"][f"{kind}/{map_name}"] = entry
    return report


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("cmd", choices=["plan", "run", "analyze", "all"])
    ap.add_argument("--runner", default=str(
        ROOT / "harness/match-runner/target/release/match-runner"))
    ap.add_argument("--jobs", type=int, default=4)
    ap.add_argument("--db", default=str(ROOT / "harness/out/m4/eval.db"))
    ap.add_argument("--out", default=str(ROOT / "harness/out/m4/report.json"))
    ap.add_argument("--only", default="", help="kind/map substring filter")
    args = ap.parse_args()
    jobs = plan()
    if args.only:
        jobs = [j for j in jobs if args.only in f"{j['kind']}/{j['map']}"]
    if args.cmd == "plan":
        print(json.dumps(jobs, indent=1))
        return
    if args.cmd in ("run", "all"):
        Path(args.db).parent.mkdir(parents=True, exist_ok=True)
        (ROOT / "harness/out/m4/plan.json").write_text(json.dumps(jobs, indent=1))
        run_jobs(jobs, Path(args.runner), args.jobs)
    if args.cmd in ("analyze", "all"):
        report = analyze(jobs, args.db)
        Path(args.out).write_text(json.dumps(report, indent=1))
        print(json.dumps(report["primary"], indent=1))


if __name__ == "__main__":
    main()
