#!/usr/bin/env python3
"""Live match with the cbot instrument driving the local player.

Slice 1b: cbot steers toward visible goals, fights visible enemies,
and roams otherwise, deciding from snapshot state only and emitting
usercmds through CL_CreateCmd. The scripted keys from bot-match stay
in the config in every leg. With cbot on, the server ledger must
show cbot-shaped traffic: varied angles and axes, distance and
places covered, shots while an enemy is in view, a weapon switch.
With cbot off, the scripted keys drive exactly as in bot-match.

  check.py                  cbot on (aggressor, 2400 ticks), cbot off
  check.py --negative-test  also: determinism re-run, a second seed,
                            and the still / blind /
                            inject faults, each of which must fail
                            its named assertion for its own reason

Thresholds are stated in README.md with the measured values that
justify them. A fault leg passing its named assertion, or failing
only because the ledger differs, is a check failure.
"""
import argparse
import json
import math
import os
import shutil
import socket
import subprocess
import sys
import time
from pathlib import Path
from types import SimpleNamespace

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
sys.path.insert(0, str(ROOT / "harness"))

import smoke  # noqa: E402

LEDGER = "/match.jsonl"
BOTS = [("Angelyss", 2), ("Beret", 3), ("Sarge", 4), ("Penguin", 5)]
TICKS = 2400          # two minutes of play at sv_fps 20
SECOND_TICKS = 1200
SHORT_TICKS = 600
FAULT_TICK = 400

STARTUP = {
    "r_mode": -1, "r_customwidth": 320, "r_customheight": 240,
    "r_postProcess": 0, "r_hdr": 0, "r_normalMapping": 0,
    "r_specularMapping": 0, "r_deluxeMapping": 0, "r_shadows": 0,
    "r_picmip": 2,
    "in_mouse": 0, "in_joystick": 0,
    "fixedtime": 50,      # with sv_fps 20, one server tick per engine frame
}
SERVER = {
    "sv_fps": 20, "sv_pure": 0, "sv_maxclients": 8, "g_gametype": 0,
    "g_doWarmup": 0, "fraglimit": 0, "timelimit": 0,
    "bot_enable": 1, "bot_minplayers": 0,
}

# The same scripted keys bot-match uses. With cbot on they must not
# reach the server; with cbot off (or the inject fault) they must.
PLAYER = [
    ("+forward", 30), ("+left", 12), ("-left", 25), ("+attack", 40),
    ("+moveup", 4), ("-moveup", 30), ("-attack", 10), ("+right", 20),
    ("-right", 40), ("+moveleft", 25), ("-moveleft", 10), ("-forward", 15),
    ("+back", 25), ("-back", 5), ("+left", 34), ("-left", 5),
    ("+forward", 30), ("+attack", 20), ("-attack", 20),
]


def script(map_name: str, ticks: int) -> str:
    lines = [f"set {k} {v}" for k, v in SERVER.items()]
    lines += [f"map {map_name}", "wait 5"]
    for name, skill in BOTS:
        lines += [f"addbot {name} {skill}", "wait 5"]
    lines += ["team free", "wait 5"]
    for _ in range(ticks // sum(n for _, n in PLAYER) + 1):
        for command, frames in PLAYER:
            lines += [command, f"wait {frames}"]
    return "\n".join(lines) + "\n"


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def play(name: str, dist: Path, out: Path, args, ticks: int,
         cbot: int, fault: str = "none", map_name: str = "aggressor",
         seed: int | None = None) -> tuple[list[str], list[str]]:
    """Play one match; returns (ledger lines, console lines)."""
    started = time.time()
    cfg = out / "cbot-match.cfg"
    cfg.write_text(script(map_name, ticks))
    cmds = [f"+set {k} {v}" for k, v in STARTUP.items()]
    # The same cvars in every leg: guests hold cvar numbers, and one
    # more cvar would shift them between legs.
    cmds += [f"+set harness_seed {args.seed if seed is None else seed}",
             f"+set harness_match {ticks}",
             f"+set harness_match_out {LEDGER}",
             "+set harness_match_fault none",
             f"+set harness_match_fault_tick {FAULT_TICK}",
             f"+set cl_cbot {cbot}",
             "+set cl_cbot_seed 0",
             "+set cl_cbot_debug 1",
             f"+set harness_cbot_fault {fault}"]
    cmds.append("+exec cbot-match.cfg")
    files = {LEDGER: b""}
    smoke.PORT = free_port()
    console, _ = smoke.run_engine(
        SimpleNamespace(browser="firefox", full=False, timeout=args.timeout),
        cmds, dist, memfs_out=files,
        extra_files=[("cbot-match.cfg", "/baseoa", str(cfg))],
        stop_when=lambda con, _: any("HARNESS_MATCH_DONE" in x for x in con))
    (out / f"{name}.log").write_text("\n".join(console))
    (out / f"{name}.jsonl").write_bytes(files[LEDGER])
    if not any("HARNESS_MATCH_DONE" in x for x in console):
        raise SystemExit(f"{name}: the match did not finish, see "
                         f"{out / name}.log:\n" + "\n".join(console[-15:]))
    lines = files[LEDGER].decode().splitlines()
    print(f"{name}: {ticks} ticks, {len(lines):,} lines, "
          f"{time.time() - started:.0f}s", flush=True)
    return lines, console


def analyze(lines: list[str]) -> dict:
    """Behavior metrics for the local player, from the server ledger.

    Snapshots land once a second; usercmds land every tick. Shots
    evidence is ammunition spent between snapshots (respawn resets
    excluded), cross-checked against attack usercmds and against an
    enemy being inside the local player's view cone at a snapshot
    endpoint. That establishes shots fired while an enemy was in
    view at ledger resolution; it does not claim per-shot line of
    sight, which only cbot's own sweep can see.
    """
    events = [json.loads(x) for x in lines]
    snaps = [e for e in events if e["t"] == "snap"]
    players: dict[int, list[dict]] = {}
    for s in snaps:
        for p in s["players"]:
            players.setdefault(p["c"], []).append(p)
    people = [c for c, ps in players.items() if not ps[-1]["bot"]]
    if len(people) != 1:
        raise SystemExit(f"expected one local player, found {people}")
    me = people[0]
    cmds = [e for e in events if e["t"] == "cmd" and e["c"] == me]
    ticks = [e for e in events if e["t"] == "tick"]
    mine = players[me]

    distance = 0.0
    cells = set()
    for prev, cur in zip(mine, mine[1:]):
        cells.add(tuple(int(v // 256) for v in cur["origin"]))
        step = math.dist(prev["origin"][:2], cur["origin"][:2])
        # Teleports and respawns jump; walking at full speed covers
        # at most ~320 units in the second between snapshots, plus
        # knockback. Anything larger is not traveled distance.
        if step <= 420 and prev["pmType"] != 3 and cur["pmType"] != 3:
            distance += step
    if mine:
        cells.add(tuple(int(v // 256) for v in mine[0]["origin"]))

    # Ammunition spent, and whether an enemy was in view at either
    # end of the interval it was spent in.
    ammo_spent = 0
    shots_in_view_intervals = 0
    for i, (prev, cur) in enumerate(zip(mine, mine[1:])):
        spent = 0
        for before, after in zip(prev["ammo"], cur["ammo"]):
            if before > after > 0 or (before > 0 and after == 0):
                spent += before - after
        # A respawn refills ammunition; a death interval's spend is
        # still real, but a refill masks it. Count only intervals
        # with no health reset upward from dead.
        if prev["stats"][0] <= 0 and cur["stats"][0] > 0:
            spent = 0
        ammo_spent += spent
        if spent and (enemy_in_view(snaps[i], me)
                      or enemy_in_view(snaps[i + 1], me)):
            shots_in_view_intervals += 1

    yaw_buckets = {int((c["angles"][1] % 65536) // 4096) for c in cmds}
    pitch_buckets = {int((c["angles"][0] % 65536) // 4096) for c in cmds}
    weapons = [c["weapon"] for c in cmds if c["weapon"] != 0]
    switches = sum(1 for a, b in zip(weapons, weapons[1:]) if a != b)
    return {
        "cmds": len(cmds),
        "moving_cmds": sum(1 for c in cmds if any(c["move"])),
        "attack_cmds": sum(1 for c in cmds if c["buttons"] & 1),
        "buttons": sorted({c["buttons"] for c in cmds}),
        "forward_values": len({c["move"][0] for c in cmds}),
        "right_values": len({c["move"][1] for c in cmds}),
        "up_values": sorted({c["move"][2] for c in cmds}),
        "yaw_buckets": len(yaw_buckets),
        "pitch_buckets": len(pitch_buckets),
        "distance": round(distance),
        "cells": len(cells),
        "ammo_spent": ammo_spent,
        "shots_in_view_intervals": shots_in_view_intervals,
        "weapon_switches": switches,
        "weapons_carried": sorted(set(weapons)),
        "weapon0_cmds": sum(1 for c in cmds if c["weapon"] == 0),
        "packetless_ticks": sum(1 for t in ticks if t["packets"][0] == 0),
        "sceneless_ticks": sum(1 for t in ticks if t["scenes"] == 0),
        "ticks": len(ticks),
    }


def enemy_in_view(snap: dict, me: int) -> bool:
    """An enemy player within 1400 units and a 40-degree half-angle
    of the local player's snapshot view direction."""
    mine = next((p for p in snap["players"] if p["c"] == me), None)
    if mine is None or mine["pmType"] == 3:
        return False
    yaw = math.radians(mine["angles"][1])
    forward = (math.cos(yaw), math.sin(yaw))
    for p in snap["players"]:
        if p["c"] == me or p["pmType"] == 3:
            continue
        dx = p["origin"][0] - mine["origin"][0]
        dy = p["origin"][1] - mine["origin"][1]
        dist = math.hypot(dx, dy)
        if dist < 1 or dist > 1400:
            continue
        if (dx * forward[0] + dy * forward[1]) / dist > math.cos(math.radians(40)):
            return True
    return False


def behavior_errors(m: dict, ticks_wanted: int, scale: float = 1.0) -> list[str]:
    """The slice 1b contract, as the server saw it. Thresholds are
    in README.md; `scale` shrinks only the duration-proportional
    ones for shorter legs."""
    errors = []
    if m["cmds"] < ticks_wanted // 2:
        errors.append(f"only {m['cmds']} local usercmds reached the server")
    if m["moving_cmds"] < m["cmds"] // 2:
        errors.append(f"movement in only {m['moving_cmds']} of {m['cmds']} usercmds")
    if m["distance"] < 6000 * scale:
        errors.append(f"distance traveled {m['distance']} units; "
                      "steering is not covering the map")
    if m["cells"] < max(8, int(20 * scale)):
        errors.append(f"only {m['cells']} places visited (256-unit cells)")
    if m["yaw_buckets"] < 12:
        errors.append(f"view yaw covers only {m['yaw_buckets']} of 16 buckets")
    if m["pitch_buckets"] < 4:
        errors.append(f"view pitch covers only {m['pitch_buckets']} of 16 buckets")
    if m["forward_values"] < 8 or m["right_values"] < 8:
        errors.append(f"move axes barely vary: forward {m['forward_values']} "
                      f"values, right {m['right_values']} values")
    if 127 not in m["up_values"]:
        errors.append("never jumped (no up=127 usercmd)")
    if m["ammo_spent"] < 20 * scale:
        errors.append(f"shots fired: only {m['ammo_spent']} ammunition spent")
    if m["shots_in_view_intervals"] < max(2, int(4 * scale)):
        errors.append("shots while an enemy was in view: only "
                      f"{m['shots_in_view_intervals']} snapshot intervals")
    if m["attack_cmds"] < 60 * scale:
        errors.append(f"attack held in only {m['attack_cmds']} usercmds")
    if m["weapon_switches"] < 1:
        errors.append("no weapon switch in usercmds")
    if m["weapon0_cmds"] > m["cmds"] // 4:
        errors.append("weapon 0 in over a quarter of usercmds "
                      "(dead time is not a minority)")
    if m["packetless_ticks"] >= 20:
        errors.append("packets missing on 20+ ticks; snapshots stalled")
    if m["sceneless_ticks"] >= 20:
        errors.append("no picture on 20+ ticks; prediction/render stalled")
    return errors


def scripted_pattern(m: dict) -> bool:
    """The scripted-key signature: move axes only at key values
    (a handful of distinct values, against cbot's hundreds) and a
    flat view pitch. The turn keys do sweep yaw through many
    buckets and pickups do switch weapons, so neither of those
    distinguishes scripted traffic. Cbot traffic must not match
    this; the inject fault must."""
    return (m["forward_values"] <= 4 and m["right_values"] <= 4
            and m["pitch_buckets"] <= 2)


def scripted_errors(lines: list[str]) -> list[str]:
    """Default off: the scripted keys drive, as in bot-match."""
    m = analyze(lines)
    errors = []
    if m["moving_cmds"] < m["cmds"] // 4:
        errors.append("scripted movement missing with cbot off")
    if m["attack_cmds"] == 0:
        errors.append("scripted attack missing with cbot off")
    return errors


def report(name: str, m: dict) -> None:
    print(f"  {name} metrics: " + " ".join(
        f"{k}={v}" for k, v in m.items()), flush=True)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawTextHelpFormatter)
    ap.add_argument("--dist", default=str(ROOT / "dist"))
    ap.add_argument("--out", default=str(ROOT / "harness/out/cbot-match"))
    ap.add_argument("--seed", type=int, default=1337)
    ap.add_argument("--timeout", type=int, default=300)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    if (not os.environ.get("DISPLAY") and not os.environ.get("HARNESS_XVFB")
            and shutil.which("xvfb-run")):
        return subprocess.call(
            ["xvfb-run", "-a", "-s", "-screen 0 1024x768x24", sys.executable,
             str(Path(__file__).resolve()), *sys.argv[1:]],
            env={**os.environ, "HARNESS_XVFB": "1"})

    dist, out = Path(args.dist).resolve(), Path(args.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    errors = []

    on, console = play("cbot-on", dist, out, args, TICKS, cbot=1)
    if not any("CBOT active map=maps/aggressor.bsp" in x for x in console):
        errors.append("cbot-on: no CBOT active line in console")
    metrics = analyze(on)
    report("cbot-on", metrics)
    errors += [f"cbot-on: {e}" for e in behavior_errors(metrics, TICKS)]
    if scripted_pattern(metrics):
        errors.append("cbot-on: traffic matches the scripted-key pattern; "
                      "cbot intent did not replace keyboard sampling")

    off, console = play("cbot-off", dist, out, args, SHORT_TICKS, cbot=0)
    if any("CBOT" in x for x in console):
        errors.append("cbot-off: CBOT line in console with cbot off")
    report("cbot-off", analyze(off))
    errors += [f"cbot-off: {e}" for e in scripted_errors(off)]

    if args.negative_test:
        again, _ = play("cbot-on-again", dist, out, args, TICKS, cbot=1)
        print("same seed twice:", "DIFFERENT" if again != on else "identical")
        if again != on:
            errors.append("cbot-on not deterministic")

        second, console = play("cbot-seed4242", dist, out, args, SECOND_TICKS,
                               cbot=1, seed=4242)
        if not any("CBOT active map=maps/aggressor.bsp" in x for x in console):
            errors.append("cbot-seed4242: no CBOT active line in console")
        metrics = analyze(second)
        report("cbot-seed4242", metrics)
        errors += [f"cbot-seed4242: {e}" for e in
                   behavior_errors(metrics, SECOND_TICKS, scale=0.5)]
        if scripted_pattern(metrics):
            errors.append("cbot-seed4242: traffic matches the scripted-key pattern")

        # Each fault must fail its named assertion for its own
        # reason. The named reason is searched in the behavior
        # errors the fault leg produces; a leg that passes, or
        # fails only on unrelated assertions, is a check failure.
        faults = [
            ("still", "distance traveled"),
            ("blind", "shots fired"),
            ("inject", None),  # named reason is the scripted pattern
        ]
        for fault, named in faults:
            bad, console = play(f"fault-{fault}", dist, out, args,
                                SHORT_TICKS, cbot=1, fault=fault)
            if not any(f"CBOT_FAULT {fault}" in x for x in console):
                errors.append(f"fault-{fault}: fault was never injected")
            metrics = analyze(bad)
            report(f"fault-{fault}", metrics)
            noticed = behavior_errors(metrics, SHORT_TICKS, scale=0.25)
            if fault == "inject":
                caught = scripted_pattern(metrics)
                print(f"  inject: scripted pattern "
                      f"{'noticed' if caught else 'NOT noticed'} {noticed}")
                if not caught:
                    errors.append("negative test, inject: scripted-key "
                                  "pattern did not reach the server, so "
                                  "the bypass was not proven")
            else:
                hits = [e for e in noticed if named in e]
                print(f"  {fault}: {hits[0] if hits else f'not noticed {noticed}'}")
                if not hits:
                    errors.append(f"negative test, {fault}: behavior "
                                  f"assertions did not fail for {named!r}")

    for e in errors:
        print("FAIL:", e, file=sys.stderr)
    print("CBOT MATCH CHECK:", "FAIL" if errors else "PASS")
    return 1 if errors else 0


if __name__ == "__main__":
    raise SystemExit(main())
