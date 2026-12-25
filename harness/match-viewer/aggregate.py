"""Aggregation over match records: one computation, two front ends.

The CLI (`viewer.py aggregate`) and the generated HTML viewer
both render exactly what aggregate_runs() returns, so the
number in the viewer is the number a check can enforce
headlessly. Campaign M1d statistics build on this module:
it is where the C-vs-C null calibration and design-effect
sizing belong, replacing the naive interval below.

Honesty limits (record schema 1): there is no frag
attribution, means of death, damage, shot accuracy, or
pickup event in the record, and nothing here invents them.
"Score" is the game's score (frags net of suicides), not a
pure frag count. Deaths come from the summary line. Weapon
time is time holding a weapon, not firing it. The stuck
proxy is low displacement at low speed; a bot deliberately
holding a position looks the same. The frag-share interval
is a Wilson interval treating frags as independent; frags
inside one match are correlated, so the true interval is
wider — M1d measures that design effect from C-vs-C sweeps
before any equivalence claim rests on this number.
"""
import math
from collections import Counter, defaultdict

TICK_HZ = 20
WEAPONS = ["none", "gauntlet", "machinegun", "shotgun", "grenade",
           "rocket", "lightning", "railgun", "plasma", "bfg",
           "grapple", "nailgun", "prox", "chaingun"]
HEAT_CELL = 96  # world units per heat-map cell


def _dist(values):
    if not values:
        return None
    vals = sorted(values)

    def q(p):
        return vals[min(len(vals) - 1, int(p * len(vals)))]

    return {"n": len(vals), "mean": round(sum(vals) / len(vals), 2),
            "min": vals[0], "p10": q(0.10), "median": q(0.50),
            "p90": q(0.90), "max": vals[-1]}


def wilson_ci(successes, total, z=1.96):
    """Wilson score interval for a proportion; None if no data."""
    if total <= 0:
        return None
    p = successes / total
    denom = 1 + z * z / total
    center = (p + z * z / (2 * total)) / denom
    half = z * math.sqrt(p * (1 - p) / total
                         + z * z / (4 * total * total)) / denom
    return [round(max(0.0, center - half), 4),
            round(min(1.0, center + half), 4)]


def _bot_rows(run, seat):
    return [frame[seat] for frame in run.frames
            if frame[seat] is not None]


def _time_to_first_frag(rows):
    prev = 0
    for row in rows:
        if row["score"] > prev:
            return round(row["tick"] / TICK_HZ, 2)
        prev = max(prev, row["score"])
    return None


def _stuck_episodes(rows):
    """Low-displacement, low-speed windows (see honesty note).

    1 s windows stepped 0.5 s; a window counts when XY
    displacement is under 40 units, mean XY speed under
    80 u/s, and the bot is alive throughout. Overlapping
    windows merge into one episode.
    """
    episodes = []
    window, step = TICK_HZ, TICK_HZ // 2
    i = 0
    while i + window <= len(rows):
        seg = rows[i:i + window]
        disp = math.dist(seg[0]["o"][:2], seg[-1]["o"][:2])
        speed = sum(math.hypot(r["v"][0], r["v"][1])
                    for r in seg) / window
        if disp < 40 and speed < 80 and all(r["hp"] > 0 for r in seg):
            start = seg[0]["tick"]
            end = seg[-1]["tick"]
            if episodes and start - episodes[-1][1] <= step:
                episodes[-1][1] = end
            else:
                episodes.append([start, end])
            i += step
        else:
            i += step
    return {"episodes": len(episodes),
            "seconds": round(sum(e - s + 1 for s, e in episodes)
                             / TICK_HZ, 2),
            "spans": episodes}


def _heat_cells(run):
    cells = Counter()
    for frame in run.frames:
        for row in frame:
            if row is not None and row["hp"] > 0:
                cells[(int(row["o"][0] // HEAT_CELL),
                       int(row["o"][1] // HEAT_CELL))] += 1
    return cells


def aggregate_run(run):
    scores = run.summary.get("scores", [])
    deaths = run.summary.get("deaths", [])
    paths = run.summary.get("path_units", [])
    bots = []
    for seat, member in enumerate(run.roster):
        rows = _bot_rows(run, seat) if run.has_rows else []
        weapon_ticks = Counter(r["weap"] for r in rows)
        bots.append({
            "seat": seat, "name": member["name"],
            "skill": member.get("skill"), "lib": member.get("lib", "c"),
            "score": scores[seat] if seat < len(scores) else None,
            "deaths": deaths[seat] if seat < len(deaths) else None,
            "path_units": paths[seat] if seat < len(paths) else None,
            "time_to_first_frag_s": _time_to_first_frag(rows),
            "weapon_seconds": {
                WEAPONS[w] if w < len(WEAPONS) else str(w):
                    round(n / TICK_HZ, 2)
                for w, n in sorted(weapon_ticks.items())},
            "health": _dist([r["hp"] for r in rows if r["hp"] > 0]),
            "armor": _dist([r["armor"] for r in rows]),
            "stuck_proxy": _stuck_episodes(rows) if rows else None,
        })
    by_lib = {}
    for bot in bots:
        slot = by_lib.setdefault(bot["lib"], {"slots": 0, "score": 0,
                                              "deaths": 0})
        slot["slots"] += 1
        slot["score"] += bot["score"] or 0
        slot["deaths"] += bot["deaths"] or 0
    return {
        "label": run.label, "map": run.map, "seed": run.seed,
        "ticks": run.ticks, "gametype": run.meta.get("gametype"),
        "record": run.meta.get("record"),
        "score_sum": run.summary.get("score_sum"),
        "deaths_sum": sum(deaths),
        "record_hash": run.summary.get("record_hash"),
        "bots": bots, "by_lib": by_lib,
        "heat_cells": [[x, y, n] for (x, y), n
                       in sorted(_heat_cells(run).items())]
        if run.has_rows else [],
    }


def aggregate_runs(runs):
    per_run = [aggregate_run(run) for run in runs]
    by_lib = {}
    for run_agg in per_run:
        for lib, slot in run_agg["by_lib"].items():
            total = by_lib.setdefault(
                lib, {"slots": 0, "score": 0, "deaths": 0})
            for key in total:
                total[key] += slot[key]
    score_total = sum(s["score"] for s in by_lib.values())
    deaths_total = sum(s["deaths"] for s in by_lib.values())
    mixed = len(by_lib) > 1
    for lib, slot in by_lib.items():
        slot["score_share"] = (round(slot["score"] / score_total, 4)
                               if score_total else None)
        slot["deaths_share"] = (round(slot["deaths"] / deaths_total, 4)
                                if deaths_total else None)
        # With one lib there is no contrast to interval-estimate;
        # a Wilson interval around 1.0 would be a fiction.
        slot["score_share_ci95"] = (
            wilson_ci(slot["score"], score_total) if mixed else None)
        slot["deaths_share_ci95"] = (
            wilson_ci(slot["deaths"], deaths_total) if mixed else None)

    # Per-bot distributions across runs, grouped by identity.
    grouped = defaultdict(list)
    for run_agg in per_run:
        for bot in run_agg["bots"]:
            grouped[(bot["name"], bot["skill"], bot["lib"])].append(bot)
    bot_distributions = []
    for (name, skill, lib), entries in sorted(grouped.items()):
        bot_distributions.append({
            "name": name, "skill": skill, "lib": lib,
            "runs": len(entries),
            "score": _dist([e["score"] for e in entries
                            if e["score"] is not None]),
            "deaths": _dist([e["deaths"] for e in entries
                             if e["deaths"] is not None]),
            "path_units": _dist([e["path_units"] for e in entries
                                 if e["path_units"] is not None]),
            "time_to_first_frag_s": _dist(
                [e["time_to_first_frag_s"] for e in entries
                 if e["time_to_first_frag_s"] is not None]),
            "stuck_seconds": _dist(
                [e["stuck_proxy"]["seconds"] for e in entries
                 if e["stuck_proxy"]]),
        })

    # Heat maps are per map; cells from different maps never mix.
    heat = {}
    for run in runs:
        if not run.has_rows:
            continue
        cells = heat.setdefault(run.map, Counter())
        cells.update(_heat_cells(run))
    heat_maps = {}
    for map_name, cells in heat.items():
        peak = max(cells.values()) if cells else 0
        heat_maps[map_name] = {
            "cell_units": HEAT_CELL, "peak": peak,
            "cells": [[x, y, n] for (x, y), n in sorted(cells.items())],
        }

    return {
        "runs": len(runs),
        "maps": sorted({run.map for run in runs}),
        "total_ticks": sum(run.ticks for run in runs),
        "score_sum": score_total,
        "deaths_sum": deaths_total,
        "mixed_lib": mixed,
        "by_lib": by_lib,
        "per_run": per_run,
        "bot_distributions": bot_distributions,
        "heat_maps": heat_maps,
        "notes": [
            "score is frags net of suicides, not a pure frag count",
            "no frag attribution, means of death, damage, accuracy, "
            "or pickups in record schema 1",
            "frag-share CI treats frags as independent; within-match "
            "correlation widens it (M1d design effect)",
            "stuck proxy is low displacement at low speed; holding "
            "a position looks the same",
        ],
    }
