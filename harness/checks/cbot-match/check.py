#!/usr/bin/env python3
"""Live match with the cbot instrument driving the local player.

Slice 1a of the cbot campaign is inert: cbot holds its view angles,
asks for no movement and no buttons (except a respawn attack while
dead), and keeps its current weapon. The scripted keys from bot-match
stay in the config, so inert usercmds at the server prove cbot intent
replaced keyboard sampling in CL_CreateCmd, travelled the packet
path, and came back as snapshots the client renders from.

  check.py                  cbot on, then cbot off (scripted keys drive)
  check.py --negative-test  also: determinism re-run, and the inject
                            fault must fail the inert assertions for
                            the named reason (scripted movement)
"""
import argparse
import json
import os
import shutil
import socket
import subprocess
import sys
import time
from collections import Counter
from pathlib import Path
from types import SimpleNamespace

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
sys.path.insert(0, str(ROOT / "harness"))

import smoke  # noqa: E402

LEDGER = "/match.jsonl"
MAP = "aggressor"
BOTS = [("Angelyss", 2), ("Beret", 3), ("Sarge", 4), ("Penguin", 5)]
TICKS = 1200          # one minute of play at sv_fps 20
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


def script() -> str:
    lines = [f"set {k} {v}" for k, v in SERVER.items()]
    lines += [f"map {MAP}", "wait 5"]
    for name, skill in BOTS:
        lines += [f"addbot {name} {skill}", "wait 5"]
    lines += ["team free", "wait 5"]
    for _ in range(TICKS // sum(n for _, n in PLAYER) + 1):
        for command, frames in PLAYER:
            lines += [command, f"wait {frames}"]
    return "\n".join(lines) + "\n"


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def play(name: str, dist: Path, out: Path, args, ticks: int,
         cbot: int, fault: str = "none") -> tuple[list[str], list[str]]:
    """Play one match; returns (ledger lines, console lines)."""
    started = time.time()
    cfg = out / "cbot-match.cfg"
    cfg.write_text(script())
    cmds = [f"+set {k} {v}" for k, v in STARTUP.items()]
    # The same cvars in every leg: guests hold cvar numbers, and one
    # more cvar would shift them between legs.
    cmds += [f"+set harness_seed {args.seed}",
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


def local_cmds(lines: list[str]) -> tuple[int, list[dict], list[dict]]:
    """(local client number, its usercmds at the server, tick lines)."""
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
    return me, cmds, ticks


def inert_errors(lines: list[str], ticks_wanted: int) -> list[str]:
    """The slice 1a contract, as the server saw it. Empty means inert
    cbot usercmds drove the local player for the whole match."""
    errors = []
    _, cmds, ticks = local_cmds(lines)
    if len(cmds) < ticks_wanted // 2:
        errors.append(f"only {len(cmds)} local usercmds reached the server")
    moving = [c for c in cmds if any(c["move"])]
    if moving:
        errors.append(
            f"scripted movement reached the server in {len(moving)} "
            f"usercmds (first move {moving[0]['move']}); cbot intent "
            "did not replace keyboard sampling")
    buttons = Counter(c["buttons"] for c in cmds)
    # 0, or 1 (attack) for respawn pulses while dead. Nothing else.
    if set(buttons) - {0, 1}:
        errors.append(f"unexpected buttons {dict(buttons)}")
    if buttons[1] > len(cmds) // 4:
        errors.append(f"attack held in {buttons[1]} usercmds; "
                      "that is scripted fire, not respawn pulses")
    angles = Counter(tuple(c["angles"]) for c in cmds)
    if angles and angles.most_common(1)[0][1] < len(cmds) * 3 // 5:
        errors.append(f"view angles wander: {len(angles)} distinct, "
                      f"commonest in {angles.most_common(1)[0][1]} "
                      f"of {len(cmds)} usercmds")
    # Weapon 0 is the dead player's ps.weapon, stamped while cbot
    # asks to respawn; alive, inert cbot keeps the current weapon.
    if sum(1 for c in cmds if c["weapon"] == 0) > len(cmds) // 6:
        errors.append("local usercmds mostly carry weapon 0")
    if sum(1 for t in ticks if t["packets"][0] == 0) >= 20:
        errors.append("packets missing on 20+ ticks; snapshots stalled")
    if sum(1 for t in ticks if t["scenes"] == 0) >= 20:
        errors.append("no picture on 20+ ticks; prediction/render stalled")
    return errors


def scripted_errors(lines: list[str]) -> list[str]:
    """Default off: the scripted keys drive, as in bot-match."""
    _, cmds, _ = local_cmds(lines)
    errors = []
    if sum(1 for c in cmds if any(c["move"])) < len(cmds) // 4:
        errors.append("scripted movement missing with cbot off")
    if sum(1 for c in cmds if c["buttons"] & 1) == 0:
        errors.append("scripted attack missing with cbot off")
    return errors


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawTextHelpFormatter)
    ap.add_argument("--dist", default=str(ROOT / "dist"))
    ap.add_argument("--out", default=str(ROOT / "harness/out/cbot-match"))
    ap.add_argument("--seed", type=int, default=1337)
    ap.add_argument("--timeout", type=int, default=240)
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
    if not any(f"CBOT active map=maps/{MAP}.bsp" in x for x in console):
        errors.append("cbot-on: no CBOT active line in console")
    errors += [f"cbot-on: {e}" for e in inert_errors(on, TICKS)]

    off, console = play("cbot-off", dist, out, args, SHORT_TICKS, cbot=0)
    if any("CBOT" in x for x in console):
        errors.append("cbot-off: CBOT line in console with cbot off")
    errors += [f"cbot-off: {e}" for e in scripted_errors(off)]

    if args.negative_test:
        again, _ = play("cbot-on-again", dist, out, args, TICKS, cbot=1)
        print("same seed twice:", "DIFFERENT" if again != on else "identical")
        if again != on:
            errors.append("cbot-on not deterministic")
        bad, console = play("fault-inject", dist, out, args, SHORT_TICKS,
                            cbot=1, fault="inject")
        if not any("CBOT_FAULT inject" in x for x in console):
            errors.append("fault-inject: fault was never injected")
        noticed = inert_errors(bad, SHORT_TICKS)
        named = [e for e in noticed if "scripted movement" in e]
        print("  inject:", named[0] if named else f"not noticed {noticed}")
        if not named:
            errors.append("negative test, inject: inert assertions did "
                          "not fail for scripted movement")

    for e in errors:
        print("FAIL:", e, file=sys.stderr)
    print("CBOT MATCH CHECK:", "FAIL" if errors else "PASS")
    return 1 if errors else 0


if __name__ == "__main__":
    raise SystemExit(main())
