#!/usr/bin/env python3
"""Live bot match: the same seed must give the same ledger. See README.md.

  check.py                      play the match twice, compare, check coverage
                                and compare with golden.json
  check.py --negative-test      also: four faults must each be noticed
  check.py --write-golden       accept the current match as golden.json
  check.py --baseline-dist DIR  also play on another build and compare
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

GOLDEN = HERE / "golden.json"
LEDGER = "/match.jsonl"
MAP = "aggressor"
BOTS = [("Angelyss", 2), ("Beret", 3), ("Sarge", 4), ("Penguin", 5)]
TICKS = 2400          # two minutes of play at sv_fps 20
FAULT_TICK = 400      # the bots are in the game and fighting
FAULT_TICKS = 600     # length of a run with a fault
GOLDEN_EVERY = 200    # ticks
TOLERANCE = 1e-3

# On the command line, because they are read at startup. The engine takes 32
# commands there and drops the rest, so everything else is in the script.
STARTUP = {
    # small picture: the match is under test here, not the drawing
    "r_mode": -1, "r_customwidth": 320, "r_customheight": 240,
    "r_postProcess": 0, "r_hdr": 0, "r_normalMapping": 0,
    "r_specularMapping": 0, "r_deluxeMapping": 0, "r_shadows": 0,
    "r_picmip": 2,
    "in_mouse": 0, "in_joystick": 0,
    "fixedtime": 50,      # with sv_fps 20, one server tick per engine frame
}
SERVER = {
    "sv_fps": 20, "sv_pure": 0, "sv_maxclients": 8, "g_gametype": 0, "g_doWarmup": 0,
    "fraglimit": 0, "timelimit": 0, "bot_enable": 1, "bot_minplayers": 0,
}

# The local player. It goes through the client: key state, usercmd, packet,
# server, snapshot, prediction. 400 frames, repeated.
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
         seed: int, fault: str = "") -> list[str]:
    """Play one match; returns the ledger's lines."""
    started = time.time()
    cfg = out / "bot-match.cfg"
    cfg.write_text(script())
    cmds = [f"+set {k} {v}" for k, v in STARTUP.items()]
    cmds += [f"+set harness_seed {seed}", f"+set harness_match {ticks}",
             f"+set harness_match_out {LEDGER}",
             # in every run: guests hold cvar numbers, and one more cvar
             # would shift them
             f"+set harness_match_fault {fault or 'none'}",
             f"+set harness_match_fault_tick {FAULT_TICK}"]
    cmds.append("+exec bot-match.cfg")
    files = {LEDGER: b""}
    smoke.PORT = free_port()
    console, _ = smoke.run_engine(
        SimpleNamespace(browser="firefox", full=False, timeout=args.timeout),
        cmds, dist, memfs_out=files,
        extra_files=[("bot-match.cfg", "/baseoa", str(cfg))],
        stop_when=lambda con, _: any("HARNESS_MATCH_DONE" in x for x in con))
    (out / f"{name}.log").write_text("\n".join(console))
    (out / f"{name}.jsonl").write_bytes(files[LEDGER])
    if not any("HARNESS_MATCH_DONE" in x for x in console):
        raise SystemExit(f"{name}: the match did not finish, see "
                         f"{out / name}.log:\n" + "\n".join(console[-15:]))
    if fault and not any("HARNESS_MATCH_FAULT" in x for x in console):
        raise SystemExit(f"{name}: the fault was never injected")
    lines = files[LEDGER].decode().splitlines()
    print(f"{name}: {ticks} ticks, {len(lines):,} lines, "
          f"{len(files[LEDGER]):,} bytes, {time.time() - started:.0f}s",
          flush=True)
    return lines


def by_tick(lines: list[str]) -> list[list[dict]]:
    """Ledger lines grouped by the tick that ends them. Snapshots follow their
    tick line, so they open the next group."""
    groups, group = [], []
    for line in lines:
        event = json.loads(line)
        if event["t"] in ("meta", "summary"):
            continue
        group.append(event)
        if event["t"] == "tick":
            groups.append(group)
            group = []
    return groups


def differing_fields(a: list[dict], b: list[dict]) -> set[str]:
    fields = set()
    for x, y in zip(a, b):
        if x["t"] != y["t"]:
            fields.add("events")
            break
        fields |= {f"{x['t']}.{k}" for k in x if x[k] != y.get(k)}
    if len(a) != len(b):
        fields.add("events")
    return fields


def first_difference(a: list[str], b: list[str]) -> str:
    for i, (x, y) in enumerate(zip(a, b), 1):
        if x != y:
            return f"line {i}:\n    {x[:300]}\n    {y[:300]}"
    return "" if len(a) == len(b) else f"{len(a)} lines, {len(b)} lines"


def coverage(lines: list[str]) -> tuple[list[str], list[str]]:
    """(report, errors): a match in which nothing happens proves nothing."""
    events = [json.loads(x) for x in lines]
    kinds = Counter(e["t"] for e in events)
    goals = Counter(e["kind"] for e in events if e["t"] == "goal")
    travel = Counter(e["travel"] & 0xffffff for e in events
                     if e["t"] == "move" and e["travel"])
    commands = Counter(e["c"] for e in events if e["t"] == "cmd")
    snaps = [e for e in events if e["t"] == "snap"]
    ticks = [e for e in events if e["t"] == "tick"]
    players: dict[int, list[dict]] = {}
    for s in snaps:
        for p in s["players"]:
            players.setdefault(p["c"], []).append(p)
    bots = {c for c, ps in players.items() if ps[-1]["bot"]}
    people = set(players) - bots
    # persistant[]: 0 score, 8 killed; stats[0] health
    deaths = {c: ps[-1]["persistant"][8] for c, ps in players.items()}
    score = {c: ps[-1]["persistant"][0] for c, ps in players.items()}
    weapons = {p["weapon"] for ps in players.values() for p in ps}
    places = {c: len({tuple(int(v) // 128 for v in p["origin"]) for p in ps})
              for c, ps in players.items()}
    report = [
        f"events {dict(kinds)}",
        f"goals {dict(goals)}; travel types {dict(sorted(travel.items()))}",
        f"usercmds per client {dict(sorted(commands.items()))}",
        f"score {score}, deaths {deaths}, places {places}",
        f"weapons held {sorted(weapons)}",
        f"most entities {max(len(s['entities']) for s in snaps)}, "
        f"event types {len({e['event'] & 255 for s in snaps for e in s['entities']})}",
    ]
    checks = {
        f"{len(BOTS)} bots": len(bots) == len(BOTS),
        "one local player": len(people) == 1,
        "usercmds from everyone": set(commands) == set(players),
        "long and nearby goals": goals["long"] > 0 and goals["nearby"] > 0,
        "2 ways to travel": len(travel) >= 2,
        "a weapon choice": kinds["weapon"] > 0,
        "everyone moves about": min(places.values()) >= 5,
        "damage and deaths": sum(deaths.values()) >= 3,
        "3 weapons held": len(weapons) >= 3,
        "sounds": sum(1 for e in events if e["t"] == "sound" and e["file"]) > 0,
        "packets on every tick": sum(1 for t in ticks if t["packets"][0] == 0) < 20,
        "a picture on every tick": sum(1 for t in ticks if t["scenes"] == 0) < 20,
    }
    return report, [f"coverage: no {k}" for k, ok in checks.items() if not ok]


def milestones(lines: list[str], seed: int) -> dict:
    """What golden.json holds: meaning only, no hashes, so that storage and
    the order of draws may change but the match may not."""
    out, counts = [], Counter()
    for line in lines:
        e = json.loads(line)
        counts["goal " + e["kind"] if e["t"] == "goal" else e["t"]] += 1
        if e["t"] == "snap" and e["tick"] % GOLDEN_EVERY == 0:
            out.append({
                "tick": e["tick"], "time": e["time"],
                "entities": dict(sorted(Counter(
                    str(x["eType"]) if x["eType"] < 13 else "event"
                    for x in e["entities"]).items())),
                "events": {k: counts[k] for k in sorted(counts)
                           if k in ("goal long", "goal nearby", "cmd")},
                "players": [{k: p[k] for k in (
                    "c", "origin", "velocity", "weapon", "stats",
                    "persistant", "ammo")} for p in e["players"]]})
    return {"map": MAP, "bots": BOTS, "seed": seed, "ticks": TICKS,
            "milestones": out}


def semantic_difference(a, b, path="") -> str:
    """First difference; numbers with a fraction within TOLERANCE."""
    if isinstance(a, dict) and isinstance(b, dict) and set(a) == set(b):
        pairs = [(a[k], b[k], f"{path}.{k}") for k in a]
    elif isinstance(a, (list, tuple)) and isinstance(b, (list, tuple)) \
            and len(a) == len(b):
        pairs = [(x, y, f"{path}[{i}]") for i, (x, y) in enumerate(zip(a, b))]
    elif isinstance(a, float) and isinstance(b, float):
        return "" if abs(a - b) <= TOLERANCE else f"{path}: {a} != {b}"
    else:
        return "" if a == b else f"{path}: {a!r} != {b!r}"
    return next(filter(None, (semantic_difference(*p) for p in pairs)), "")


# Fault -> ledger fields, at least one of which must differ in a tick AFTER
# the fault. A difference in the record of the fault itself is not enough.
FAULTS = {
    "goal": {"tick.players"},
    "entity": {"tick.players"},
    "usercmd": {"tick.players"},
    "packet": {"tick.packets"},
}


def check_fault(fault: str, good: list[str], bad: list[str]) -> str:
    """Empty if the ledger shows the fault from its tick on and not before."""
    a, b = by_tick(good), by_tick(bad)
    diffs = {i + 1: f for i, (x, y) in enumerate(zip(a, b))
             if (f := differing_fields(x, y))}
    if not diffs:
        return "not noticed"
    first = min(diffs)
    if first < FAULT_TICK:
        return f"differs at tick {first}, before the fault"
    later = set().union(*(f for t, f in diffs.items() if t > first))
    if not FAULTS[fault] & later:
        return f"no consequence in {FAULTS[fault]}, only {sorted(later)}"
    print(f"  {fault}: noticed at tick {first} (injected at {FAULT_TICK}), "
          f"{len(diffs)} ticks differ, in {len(later)} fields")
    return ""


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawTextHelpFormatter)
    ap.add_argument("--dist", default=str(ROOT / "dist-debug"))
    ap.add_argument("--baseline-dist")
    ap.add_argument("--out", default=str(ROOT / "harness/out/bot-match"))
    ap.add_argument("--seed", type=int, default=1337)
    ap.add_argument("--timeout", type=int, default=240)
    ap.add_argument("--single-run", action="store_true",
                    help="per-attempt gate mode: skip the determinism re-run (the sweep runs it)")
    ap.add_argument("--negative-test", action="store_true")
    ap.add_argument("--write-golden", action="store_true")
    ap.add_argument("--golden-dir", type=Path, default=HERE,
                    help="directory holding the golden file(s) "
                         "(default: this check's own directory; the "
                         "corpus passes its t0 golden dir)")
    args = ap.parse_args()
    if (not os.environ.get("DISPLAY") and not os.environ.get("HARNESS_XVFB")
            and shutil.which("xvfb-run")):
        return subprocess.call(
            ["xvfb-run", "-a", "-s", "-screen 0 1024x768x24", sys.executable,
             str(Path(__file__).resolve()), *sys.argv[1:]],
            env={**os.environ, "HARNESS_XVFB": "1"})

    dist, out = Path(args.dist).resolve(), Path(args.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    global GOLDEN
    GOLDEN = args.golden_dir.resolve() / "golden.json"
    if args.write_golden:
        GOLDEN.parent.mkdir(parents=True, exist_ok=True)
    errors = []

    first = play("run1", dist, out, args, TICKS, args.seed)
    if not args.single_run:
        second = play("run2", dist, out, args, TICKS, args.seed)
        diff = first_difference(first, second)
        print("same seed twice:", "DIFFERENT" if diff else "identical")
        if diff:
            errors.append(f"not deterministic: {diff}")

    report, missing = coverage(first)
    print("\n".join("  " + r for r in report))
    errors += missing

    result = json.loads(json.dumps(milestones(first, args.seed)))
    if args.write_golden:
        if errors:
            print("\n".join(errors), "\nnot writing golden.json")
            return 1
        rows = ",\n".join(json.dumps(m) for m in result.pop("milestones"))
        GOLDEN.write_text(json.dumps(result)[:-1]
                          + f', "milestones": [\n{rows}\n]}}\n')
        print(f"wrote {GOLDEN}")
    elif args.seed == 1337:
        diff = semantic_difference(json.loads(GOLDEN.read_text()), result)
        print("golden match:", f"DIFFERENT {diff}" if diff else "same")
        if diff:
            errors.append(f"not the golden match: {diff}")

    if args.baseline_dist:
        base = play("baseline", Path(args.baseline_dist).resolve(), out, args,
                    TICKS, args.seed)
        diff = first_difference(base, first)
        print("baseline build:", "DIFFERENT" if diff else "identical")
        if diff:
            errors.append(f"differs from the baseline build: {diff}")

    if args.negative_test:
        for fault in FAULTS:
            bad = play(f"fault-{fault}", dist, out, args, FAULT_TICKS,
                       args.seed, fault)
            problem = check_fault(fault, first, bad)
            if problem:
                errors.append(f"negative test, {fault}: {problem}")

    for e in errors:
        print("FAIL:", e, file=sys.stderr)
    print("BOT MATCH CHECK:", "FAIL" if errors else "PASS")
    return 1 if errors else 0


if __name__ == "__main__":
    raise SystemExit(main())
