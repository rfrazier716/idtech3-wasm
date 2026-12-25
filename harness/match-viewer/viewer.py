#!/usr/bin/env python3
"""Match viewer: consumer for match-runner records.

Two separate tools, per Ryan's architecture direction: the
runner (harness/match-runner) produces per-match record
files and sweep indexes; this viewer loads one or more
runs, toggles/compares run to run, and aggregates across
runs. It never runs a match.

  viewer.py list      PATH...            enumerate runs
  viewer.py aggregate PATH... [--json]   headless aggregates
  viewer.py build     PATH... --out DIR  self-contained HTML

PATH is a record.jsonl, a match directory, or a sweep
directory; several paths load several runs. Aggregates come
from aggregate.py, shared verbatim between the CLI and the
generated page: one computation, two front ends. The page
works opened as a local file — no server, no external
requests, data embedded in index.html.
"""
import argparse
import json
import struct
import sys
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.path.insert(0, str(HERE))

from aggregate import TICK_HZ, WEAPONS, aggregate_runs  # noqa: E402
from records import RecordError, load_runs  # noqa: E402


def aas_areas(pack, map_name):
    """Top-down AAS area boxes from the harness pack.

    Same lump walk as harness/checks/cbot-match/trace.py.
    Missing pack or map yields no areas; the map still draws
    from bot positions alone.
    """
    try:
        with zipfile.ZipFile(pack) as z:
            data = bytearray(z.read(f"maps/{map_name}.aas"))
    except Exception:
        return []
    if len(data) < 124:
        return []
    version = struct.unpack_from("<i", data, 4)[0]
    if version == 5:
        for i in range(8, 124):
            data[i] ^= ((i - 8) * 119) & 0xFF
    off, length = struct.unpack_from("<ii", data, 12 + 7 * 8)
    areas = []
    for k in range(length // 48):
        base = off + k * 48
        mins = struct.unpack_from("<3f", data, base + 12)
        maxs = struct.unpack_from("<3f", data, base + 24)
        if maxs[0] > mins[0]:
            areas.append([round(mins[0]), round(mins[1]),
                          round(maxs[0]), round(maxs[1])])
    return areas


def run_events(run):
    """Events derivable from per-tick rows.

    Score changes are read directly. Deaths and respawns are
    inferred from health crossing zero and labeled inferred:
    the record has no death event (schema 1).
    """
    events = []
    seats = len(run.roster)
    prev = [None] * seats
    for frame in run.frames:
        for seat, row in enumerate(frame):
            if row is None:
                continue
            p = prev[seat]
            if p is not None:
                name = run.roster[seat]["name"]
                if row["score"] > p["score"]:
                    events.append({"tick": row["tick"], "seat": seat,
                                   "type": "frag",
                                   "note": f"{name} score "
                                           f"{p['score']}->{row['score']}"})
                elif row["score"] < p["score"]:
                    events.append({"tick": row["tick"], "seat": seat,
                                   "type": "score_down",
                                   "note": f"{name} score "
                                           f"{p['score']}->{row['score']} "
                                           f"(suicide?)"})
                if p["hp"] > 0 >= row["hp"]:
                    events.append({"tick": row["tick"], "seat": seat,
                                   "type": "death_inferred",
                                   "note": f"{name} hp {p['hp']}->"
                                           f"{row['hp']} (inferred)"})
                if p["hp"] <= 0 < row["hp"]:
                    events.append({"tick": row["tick"], "seat": seat,
                                   "type": "respawn_inferred",
                                   "note": f"{name} back at hp "
                                           f"{row['hp']} (inferred)"})
                if row["weap"] != p["weap"] and row["hp"] > 0:
                    events.append({"tick": row["tick"], "seat": seat,
                                   "type": "weapon",
                                   "note": f"{name} "
                                           f"{WEAPONS[p['weap']]}->"
                                           f"{WEAPONS[row['weap']]}"})
            prev[seat] = row
    events.sort(key=lambda e: (e["tick"], e["seat"]))
    return events


def compact_frames(run):
    frames = []
    for frame in run.frames:
        frames.append([
            None if row is None else [
                round(row["o"][0]), round(row["o"][1]),
                round(row["o"][2]), round(row["a"][1]),
                row["hp"], row["armor"], row["weap"], row["score"]]
            for row in frame])
    return frames


def build_data(runs, pack):
    aggregate = aggregate_runs(runs)
    maps = {}
    for run in runs:
        if run.map not in maps:
            maps[run.map] = {"areas": aas_areas(pack, run.map)}
    run_data = []
    for run, run_agg in zip(runs, aggregate["per_run"]):
        heat = aggregate["heat_maps"].get(run.map, {})
        run_data.append({
            "label": run.label, "map": run.map, "seed": run.seed,
            "ticks": run.ticks, "roster": run.roster,
            "frames": compact_frames(run),
            "events": run_events(run),
            "aggregate": run_agg,
            "heat_cells": run_agg["heat_cells"],
            "heat_peak": heat.get("peak", 0),
        })
    return {"weapons": WEAPONS, "tick_hz": TICK_HZ, "maps": maps,
            "runs": run_data, "aggregate": aggregate}


def cmd_list(args):
    runs, skipped = load_runs(args.paths)
    for run in runs:
        print(f"{run.label}\tmap={run.map} ticks={run.ticks} "
              f"bots={len(run.roster)} "
              f"score_sum={run.summary.get('score_sum')} "
              f"rows={'yes' if run.has_rows else 'none'} "
              f"{run.path}")
    for note in skipped:
        print(f"skipped (sweep index): {note}", file=sys.stderr)
    return 0


def cmd_aggregate(args):
    runs, skipped = load_runs(args.paths)
    for note in skipped:
        print(f"skipped (sweep index): {note}", file=sys.stderr)
    agg = aggregate_runs(runs)
    if args.json:
        print(json.dumps(agg, indent=1))
        return 0
    print(f"runs={agg['runs']} maps={','.join(agg['maps'])} "
          f"ticks={agg['total_ticks']} score_sum={agg['score_sum']} "
          f"deaths={agg['deaths_sum']} mixed_lib={agg['mixed_lib']}")
    for run_agg in agg["per_run"]:
        print(f"  {run_agg['label']}: score={run_agg['score_sum']} "
              f"deaths={run_agg['deaths_sum']} "
              f"scores={[b['score'] for b in run_agg['bots']]} "
              f"deaths_by_bot={[b['deaths'] for b in run_agg['bots']]}")
    for lib, slot in sorted(agg["by_lib"].items()):
        ci = slot["score_share_ci95"]
        print(f"  lib {lib}: slots={slot['slots']} "
              f"score={slot['score']} share={slot['score_share']}"
              + (f" ci95={ci}" if ci else " (no contrast)")
              + f" deaths={slot['deaths']} "
                f"deaths_share={slot['deaths_share']}")
    for note in agg["notes"]:
        print(f"  note: {note}")
    return 0


def cmd_build(args):
    runs, skipped = load_runs(args.paths)
    for note in skipped:
        print(f"skipped (sweep index): {note}", file=sys.stderr)
    for run in runs:
        if not run.has_rows:
            raise RecordError(
                f"{run.label}: record has no per-tick rows "
                f"(--record none); viewer needs rows, "
                f"use `aggregate` for summary-only records")
    data = build_data(runs, Path(args.pack))
    template = (HERE / "template.html").read_text()
    payload = json.dumps(data, separators=(",", ":")).replace(
        "</", "<\\/")
    html = template.replace("__DATA__", payload)
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    (out / "index.html").write_text(html)
    (out / "data.json").write_text(json.dumps(data))
    size = (out / "index.html").stat().st_size
    print(f"runs={len(runs)} maps={sorted(data['maps'])} "
          f"areas={ {m: len(v['areas']) for m, v in data['maps'].items()} } "
          f"index={out / 'index.html'} ({size} bytes)")
    return 0


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__)
    sub = ap.add_subparsers(dest="cmd", required=True)
    for name, fn in (("list", cmd_list), ("aggregate", cmd_aggregate),
                     ("build", cmd_build)):
        p = sub.add_parser(name)
        p.add_argument("paths", nargs="+")
        p.set_defaults(fn=fn)
    sub.choices["aggregate"].add_argument("--json", action="store_true")
    build = sub.choices["build"]
    build.add_argument("--out", required=True)
    build.add_argument("--pack",
                       default=str(ROOT / "dist/baseoa/harness.pk3"))
    args = ap.parse_args(argv)
    try:
        return args.fn(args)
    except RecordError as e:
        print(f"error: {e}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
