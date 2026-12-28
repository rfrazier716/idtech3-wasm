#!/usr/bin/env python3
"""Loopback network schedule check: impairment, prediction misses, and convergence.

  check.py                  run no-impairment reference + impaired match twice,
                            verify impairment, prediction misses, convergence,
                            and determinism
  check.py --negative-test  also run all six hook faults (noop, clock, old,
                            delta, reliable, predict) and require each to be
                            caught for its own reason
  check.py --write-golden --golden-dir DIR
                            accept the validate() stats + event counts as
                            DIR/network-schedule-summary.json (corpus S6);
                            with --golden-dir alone, compare against it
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
BOTS = []  # no bots (v4): Rust bots kill/knockback the scripted player
# differently ref vs impaired, diverging end origin past tol; this check
# judges network convergence, bot behavior is corpus S2-S4
FROM = 100            # first impaired server tick (inclusive)
UNTIL = 340           # first direct server tick after impairment (exclusive)
TICKS = 460           # 23 s of game time at sv_fps 20 (6 s settle window)
MAX_FRAMES = 12       # matches MAX_FRAMES in sv_net_harness.c
SCHEDULE = (200, 150, 250, 2, 2)  # drop/1000, dup/1000, reorder/1000, latency, jitter

CS_ACTIVE = 4
CA_ACTIVE = 8
PS_TOLERANCE = 1e-3
REF_ANGLE_TOL = 0.1
REF_ORIGIN_TOL = 16.0  # dropped usercmds during impairment shift server-side path
SETTLE_SNAP_LAG_MS = 100
CHAT_TICKS = (120, 160, 200, 240, 280, 320, 360)

PS_FIELDS = (
    "origin", "velocity", "angles", "commandTime", "pmType", "ground",
    "weapon", "viewheight", "stats", "persistant", "ammo", "powerups",
)
BAD_CONSOLE = (
    "Client command overflow",
    "Server command overflow",
    "Server connection timed out",
    "timed out",
    "disconnected",
    "ERR_DROP",
)

STARTUP = {
    "r_mode": -1, "r_customwidth": 320, "r_customheight": 240,
    "r_postProcess": 0, "r_hdr": 0, "r_normalMapping": 0,
    "r_specularMapping": 0, "r_deluxeMapping": 0, "r_shadows": 0,
    "r_picmip": 2,
    "in_mouse": 0, "in_joystick": 0,
    "fixedtime": 50,
}
SERVER = {
    "sv_fps": 20, "sv_pure": 0, "sv_maxclients": 8, "g_gametype": 0, "g_doWarmup": 0,
    "fraglimit": 0, "timelimit": 0, "bot_enable": 1, "bot_minplayers": 0,
    "cg_showmiss": 1,
}
PLAYER = [
    ("+forward", 25), ("+left", 10), ("-left", 20), ("+attack", 20),
    ("+moveup", 4), ("-moveup", 20), ("-attack", 10), ("+right", 16),
    ("-right", 20), ("+moveleft", 20), ("-moveleft", 10), ("-forward", 10),
    ("+back", 15), ("-back", 5), ("+left", 20), ("-left", 5),
]

# Fault -> required failure tag(s). Each must fail for the right reason, not
# merely by differing from an un-faulted run.
FAULTS = {
    "noop": {"impairment", "misses_imp"},
    "clock": {"determinism"},
    "old": {"accepted_monotonic"},
    "delta": {"convergence"},
    "reliable": {"reliable_ack"},
    "predict": {"misses_settle", "ref_match"},
}


def script() -> str:
    lines = [f"set {k} {v}" for k, v in SERVER.items()]
    lines += [f"map {MAP}", "wait 5"]
    for name, skill in BOTS:
        lines += [f"addbot {name} {skill}", "wait 5"]
    lines += ["team free", "wait 5"]
    elapsed = 0
    chats = list(CHAT_TICKS)
    while elapsed < TICKS + 100:
        for command, frames in PLAYER:
            lines += [command, f"wait {frames}"]
            elapsed += frames
            if chats and elapsed >= chats[0]:
                lines.append(f'say "netcheck {chats.pop(0)}"')
    return "\n".join(lines) + "\n"


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def play(name: str, dist: Path, out: Path, args, seed: int,
         fault: str = "none", net_off: int = 0) -> tuple[list[dict], list[str]]:
    """Run one match; returns (parsed ledger events, console lines)."""
    started = time.time()
    cfg = out / "network-schedule.cfg"
    cfg.write_text(script())
    drop, dup, reo, lat, jit = SCHEDULE
    net_cfg = f"{seed} {FROM} {UNTIL} {drop} {dup} {reo} {lat} {jit} {fault}"
    cmds = [f"+set {k} {v}" for k, v in STARTUP.items()]
    cmds += [
        f"+set harness_seed {seed}",
        f"+set harness_match {TICKS}",
        f"+set harness_match_out {LEDGER}",
        # Keep the cvar list identical across runs so guest cvar indices match.
        "+set harness_match_fault none",
        "+set harness_match_fault_tick 0",
        f'+set harness_net "{net_cfg}"',
        f"+set harness_net_off {net_off}",
        "+exec network-schedule.cfg",
    ]
    files = {LEDGER: b""}
    smoke.PORT = free_port()
    console, _ = smoke.run_engine(
        SimpleNamespace(browser="firefox", full=False, timeout=args.timeout),
        cmds, dist, memfs_out=files,
        extra_files=[("network-schedule.cfg", "/baseoa", str(cfg))],
        stop_when=lambda con, _: any("HARNESS_MATCH_DONE" in x for x in con))
    (out / f"{name}.log").write_text("\n".join(console))
    (out / f"{name}.jsonl").write_bytes(files[LEDGER])
    if not any("HARNESS_MATCH_DONE" in x for x in console):
        raise SystemExit(f"{name}: match did not finish, see {out / name}.log:\n"
                         + "\n".join(console[-15:]))
    events = [json.loads(line) for line in files[LEDGER].decode().splitlines()]
    nets = sum(1 for e in events if e["t"] == "net")
    pkts = sum(1 for e in events if e["t"] == "pkt")
    print(f"{name}: {TICKS} ticks, {nets} net / {pkts} pkt lines, "
          f"{time.time() - started:.1f}s", flush=True)
    return events, console


def net_stream(events: list[dict]) -> list[dict]:
    return [e for e in events if e["t"] in ("pkt", "net")]


def first_stream_diff(a: list[dict], b: list[dict]) -> str:
    sa, sb = net_stream(a), net_stream(b)
    for i, (x, y) in enumerate(zip(sa, sb), 1):
        if x != y:
            return f"event {i}: {x} != {y}"
    return "" if len(sa) == len(sb) else f"{len(sa)} vs {len(sb)} pkt/net events"


def values_close(a, b, tol: float, path: str = "") -> str:
    if isinstance(a, list) and isinstance(b, list) and len(a) == len(b):
        for i, (x, y) in enumerate(zip(a, b)):
            diff = values_close(x, y, tol, f"{path}[{i}]")
            if diff:
                return diff
        return ""
    if isinstance(a, float) or isinstance(b, float):
        return "" if abs(a - b) <= tol else f"{path}: {a} != {b}"
    return "" if a == b else f"{path}: {a!r} != {b!r}"


def angle_diff(a: float, b: float) -> float:
    return abs((a - b + 180.0) % 360.0 - 180.0)


def check_inversions(events: list[dict]) -> dict[str, int]:
    """Count scheduled release-order inversions per direction from pkt lines."""
    cur_tick = 0
    releases: dict[str, list[tuple[int, int]]] = {"client": [], "server": []}
    for e in events:
        if e["t"] == "net":
            cur_tick = e["tick"]
        elif e["t"] == "pkt" and e["delay"] >= 0:
            extra = 1 if e["from"] == "client" else 0
            releases[e["from"]].append((e["n"], cur_tick + e["delay"] + extra))
    out = {}
    for direction, items in releases.items():
        newest_rel = -1
        inversions = 0
        for _, rel in items:
            if rel < newest_rel:
                inversions += 1
            else:
                newest_rel = rel
        out[direction] = inversions
    return out


def validate(events: list[dict], console: list[str],
             ref_events: list[dict]) -> tuple[dict[str, list[str]], dict]:
    """Validate one impaired run; returns ({tag: [reasons]}, summary stats)."""
    failures: dict[str, list[str]] = {}

    def fail(tag: str, msg: str) -> None:
        failures.setdefault(tag, []).append(msg)

    nets = [e for e in events if e["t"] == "net"]
    pkts = [e for e in events if e["t"] == "pkt"]
    ref_nets = [e for e in ref_events if e["t"] == "net"]
    if len(nets) != TICKS:
        fail("ledger", f"expected {TICKS} net lines, got {len(nets)}")
        return failures, {}

    # Connection health: no disconnect/timeout/overflow in console or state.
    for line in console:
        for needle in BAD_CONSOLE:
            if needle in line:
                fail("health", f"console error ({needle}): {line.strip()}")
    first_active = next((e["tick"] for e in nets if e["state"] == [CS_ACTIVE, CA_ACTIVE]), None)
    if first_active is None or first_active >= FROM:
        fail("health", f"client not active before tick {FROM} (first={first_active})")
    else:
        for e in nets:
            if e["tick"] >= first_active and e["state"] != [CS_ACTIVE, CA_ACTIVE]:
                fail("health", f"tick {e['tick']}: state {e['state']} != {[CS_ACTIVE, CA_ACTIVE]}")
                break

    # (a) Impairment happened in both directions for every kind.
    imp_end = next(e for e in nets if e["tick"] == UNTIL - 1)
    last = nets[-1]
    inversions = check_inversions(events)
    for key, label in (("fromClient", "client"), ("fromServer", "server")):
        dir_pkts = [p for p in pkts if p["from"] == label]
        t = last[key]
        ie = imp_end[key]
        for field in ("dropped", "delayed", "duplicated", "copies"):
            if t[field] <= 0:
                fail("impairment", f"{key}.{field} == {t[field]}")
        if ie["late"] <= 0:
            fail("impairment", f"{key}.late during impairment == {ie['late']}")
        if inversions[label] <= 0:
            fail("impairment", f"{key}: no release-order inversion in pkt stream")
        expected_pkts = t["dropped"] + t["delayed"] + sum(
            1 for p in dir_pkts if p["delay"] == 0)
        if len(dir_pkts) != expected_pkts:
            fail("impairment", f"{key}: pkt count {len(dir_pkts)} != {expected_pkts}")
        if t["copies"] != t["duplicated"]:
            fail("impairment", f"{key}: copies {t['copies']} != duplicated {t['duplicated']}")
        if t["arrived"] != len(dir_pkts) - t["dropped"] + t["duplicated"]:
            fail("impairment", f"{key}: arrived {t['arrived']} != sent-dropped+dup")
        if t["held"] != 0:
            fail("queue", f"{key}.held == {t['held']} at end")
        if any(e[key]["overflow"] != 0 for e in nets):
            fail("queue", f"{key}.overflow > 0")

    # (b) Prediction misses during impairment; none after queue drains.
    misses_imp = sum(e["misses"] for e in nets if FROM <= e["tick"] < UNTIL)
    worst_imp = max((e["worstMiss"] for e in nets if FROM <= e["tick"] < UNTIL), default=0.0)
    if misses_imp <= 0:
        fail("misses_imp", f"no prediction misses during ticks [{FROM}, {UNTIL})")

    drained_tick = next(
        (e["tick"] for e in nets
         if e["tick"] >= UNTIL and e["fromClient"]["held"] == 0 and e["fromServer"]["held"] == 0),
        None,
    )
    if drained_tick is None:
        fail("queue", "held queues did not drain after impairment ended")
        misses_settle = -1
        worst_settle = 0.0
    else:
        if drained_tick > UNTIL + MAX_FRAMES:
            fail("queue", f"queue drained late at tick {drained_tick} (> {UNTIL + MAX_FRAMES})")
        settle_misses = [(e["tick"], e["misses"], e["worstMiss"])
                         for e in nets if e["tick"] >= drained_tick and e["misses"] > 0]
        misses_settle = sum(m for _, m, _ in settle_misses)
        worst_settle = max((w for _, _, w in settle_misses), default=0.0)
        if misses_settle > 0:
            t0, m0, w0 = settle_misses[0]
            fail("misses_settle", f"{misses_settle} prediction miss(es) after drain "
                 f"(first tick {t0}: {m0}, worst {w0:.3f})")

    # Sequence and reliable-command invariants across the whole run.
    prev_acc0 = prev_sack = None
    acc0_drops = sack_drops = sack_gt_cmd = 0
    for e in nets:
        if "accepted" not in e:
            continue
        a0 = e["accepted"][0]
        if prev_acc0 is not None and a0 < prev_acc0:
            acc0_drops += 1
        prev_acc0 = a0
        _, scmd, sack = e["serverCommands"]
        _, clast, cack = e["clientCommands"]
        if sack > scmd:
            sack_gt_cmd += 1
        if prev_sack is not None and sack < prev_sack:
            sack_drops += 1
        prev_sack = sack
        if cack > clast:
            fail("reliable_ack", f"tick {e['tick']}: client reliableAck {cack} > last {clast}")
    if acc0_drops:
        fail("accepted_monotonic", f"server accepted[0] regressed {acc0_drops} time(s)")
    if sack_gt_cmd or sack_drops:
        fail("reliable_ack", f"server reliableAck > client cmdSeq on {sack_gt_cmd} tick(s), "
             f"regressed {sack_drops} time(s)")

    # (c) Convergence after settle: client snapshot matches server(snapTime),
    # strings/entity counts/sequences catch up, and state matches reference.
    by_time = {e["time"]: e for e in nets if "server" in e}
    settle_start = UNTIL + MAX_FRAMES
    settle_nets = [e for e in nets if e["tick"] >= settle_start]
    if not settle_nets:
        fail("convergence", "no settle ticks")
    else:
        for e in settle_nets:
            if "server" not in e:
                fail("convergence", f"tick {e['tick']}: missing snapshot/state")
                break
            lag = e["time"] - e["snapTime"]
            if lag < 0 or lag > SETTLE_SNAP_LAG_MS:
                fail("convergence", f"tick {e['tick']}: snap lag {lag}ms > {SETTLE_SNAP_LAG_MS}ms")
                break
            srv = by_time.get(e["snapTime"])
            if srv is None:
                fail("convergence", f"tick {e['tick']}: no server tick at snapTime {e['snapTime']}")
                break
            for field in PS_FIELDS:
                diff = values_close(e["client"][field], srv["server"][field],
                                    PS_TOLERANCE, f"tick{e['tick']}.{field}")
                if diff:
                    fail("convergence", f"client != server(snapTime): {diff}")
                    break
            else:
                if e["entitiesSent"][0] != e["entitiesGot"][0]:
                    fail("convergence", f"tick {e['tick']}: entity count "
                         f"{e['entitiesSent'][0]} != {e['entitiesGot'][0]}")
                    break
                if e["serverStrings"] != e["clientStrings"]:
                    fail("convergence", f"tick {e['tick']}: configstrings differ")
                    break
                if e["accepted"][1] != e["snapNumber"]:
                    fail("convergence", f"tick {e['tick']}: client accepted seq "
                         f"{e['accepted'][1]} != snapNumber {e['snapNumber']}")
                    break
                continue
            break

        if "serverCommands" in last:
            sc = last["serverCommands"]
            cc = last["clientCommands"]
            if not (sc[0] == sc[1] == sc[2]):
                fail("reliable_ack", f"end serverCommands not drained: {sc}")
            if not (cc[0] == cc[1] == cc[2]):
                fail("reliable_ack", f"end clientCommands not drained: {cc}")
        if settle_nets[-1]["snapNumber"] <= settle_nets[0]["snapNumber"]:
            fail("convergence", f"snapNumber stalled during settle "
                 f"({settle_nets[0]['snapNumber']} -> {settle_nets[-1]['snapNumber']})")

    # Compare final settled client state against the no-impairment reference.
    ref_last = ref_nets[-1]
    if "client" in last and "client" in ref_last:
        if last["state"] != ref_last["state"]:
            fail("ref_match", f"end state {last['state']} != ref {ref_last['state']}")
        lag, ref_lag = last["time"] - last["snapTime"], ref_last["time"] - ref_last["snapTime"]
        if lag != ref_lag:
            fail("ref_match", f"end snapLag {lag}ms != ref {ref_lag}ms")
        for i in range(3):
            ad = angle_diff(last["client"]["angles"][i], ref_last["client"]["angles"][i])
            if ad > REF_ANGLE_TOL:
                fail("ref_match", f"end angles[{i}] diff {ad:.3f} deg > {REF_ANGLE_TOL}")
        org_d = sum((a - b) ** 2 for a, b in zip(
            last["client"]["origin"], ref_last["client"]["origin"])) ** 0.5
        if org_d > REF_ORIGIN_TOL:
            fail("ref_match", f"end origin dist {org_d:.3f} > {REF_ORIGIN_TOL}")
    else:
        fail("ref_match", "missing client state at end")

    stats = {
        "fromClient": last["fromClient"],
        "fromServer": last["fromServer"],
        "impLate": {"client": imp_end["fromClient"]["late"],
                    "server": imp_end["fromServer"]["late"]},
        "inversions": inversions,
        "missesImp": misses_imp,
        "worstMissImp": worst_imp,
        "drainedTick": drained_tick,
        "missesSettle": misses_settle,
        "worstMissSettle": worst_settle,
        "fragmentsInWindow": {
            "client": last["fromClient"]["fragments"] - nets[FROM - 2]["fromClient"]["fragments"],
            "server": last["fromServer"]["fragments"] - nets[FROM - 2]["fromServer"]["fragments"],
        },
        "refOriginDist": (
            sum((a - b) ** 2 for a, b in zip(
                last["client"]["origin"], ref_last["client"]["origin"])) ** 0.5
            if "client" in last and "client" in ref_last else -1.0
        ),
        "refYawDiff": (
            angle_diff(last["client"]["angles"][1], ref_last["client"]["angles"][1])
            if "client" in last and "client" in ref_last else -1.0
        ),
    }
    return failures, stats


SUMMARY = "network-schedule-summary.json"
# Float stats (worst prediction miss, end origin distance) may move a
# little between the C reference and a Rust build; counts may not.
FLOAT_TOL = 1e-3


def summary_of(args, events: list[dict], ref_events: list[dict],
               stats: dict) -> dict:
    def counts(evs):
        return dict(sorted(Counter(e["t"] for e in evs).items()))
    return {"scenario": "network-schedule", "seed": args.seed,
            "map": MAP, "ticks": TICKS, "from": FROM, "until": UNTIL,
            "schedule": list(SCHEDULE),
            "counts": {"impaired": counts(events),
                       "reference": counts(ref_events)},
            "stats": stats}


def summary_difference(want, got, path="") -> str:
    """First difference; ints/strings exact, floats within FLOAT_TOL
    (absolute and relative)."""
    if isinstance(want, dict) and isinstance(got, dict):
        if set(want) != set(got):
            return f"{path}: keys {sorted(want)} != {sorted(got)}"
        pairs = [(want[k], got[k], f"{path}.{k}") for k in want]
    elif isinstance(want, list) and isinstance(got, list):
        if len(want) != len(got):
            return f"{path}: {len(want)} != {len(got)} entries"
        pairs = [(x, y, f"{path}[{i}]")
                 for i, (x, y) in enumerate(zip(want, got))]
    elif isinstance(want, float) or isinstance(got, float):
        tol = FLOAT_TOL + FLOAT_TOL * abs(want)
        return "" if abs(want - got) <= tol else \
            f"{path}: {want} != {got} (tol {tol:g})"
    else:
        return "" if want == got else f"{path}: {want!r} != {got!r}"
    return next(filter(None, (summary_difference(*p) for p in pairs)), "")


def print_stats(stats: dict) -> None:
    if not stats:
        return
    for key in ("fromClient", "fromServer"):
        d = stats[key]
        print(f"  {key}: sent={d['sent']} dropped={d['dropped']} delayed={d['delayed']} "
              f"dup={d['duplicated']} arrived={d['arrived']} late={d['late']} "
              f"copies={d['copies']} held={d['held']} most={d['most']} "
              f"overflow={d['overflow']} fragments={d['fragments']}")
    print(f"  impairment-window late={stats['impLate']}, "
          f"pkt inversions={stats['inversions']}, "
          f"fragments in [{FROM}, {UNTIL})={stats['fragmentsInWindow']}")
    print(f"  misses during impairment: {stats['missesImp']} (worst {stats['worstMissImp']:.3f}); "
          f"drained@{stats['drainedTick']}; "
          f"misses after drain: {stats['missesSettle']} (worst {stats['worstMissSettle']:.3f})")
    print(f"  vs ref at end: origin dist {stats['refOriginDist']:.3f} "
          f"(tol {REF_ORIGIN_TOL}), yaw diff {stats['refYawDiff']:.3f} deg (tol {REF_ANGLE_TOL})")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawTextHelpFormatter)
    ap.add_argument("--dist", default=str(ROOT / "dist-debug"))
    ap.add_argument("--out", default=str(ROOT / "harness/out/network-schedule"))
    ap.add_argument("--seed", type=int, default=4243)  # 4242: drain-tick miss + origin 20>16 (v4)
    ap.add_argument("--timeout", type=int, default=180)
    ap.add_argument("--single-run", action="store_true",
                    help="per-attempt gate mode: skip the determinism re-run (the sweep runs it)")
    ap.add_argument("--negative-test", action="store_true")
    ap.add_argument("--write-golden", action="store_true",
                    help="write the summary golden (see --golden-dir)")
    ap.add_argument("--golden-dir", type=Path,
                    help="directory holding network-schedule-summary.json "
                         "(the corpus passes its t0 golden dir; without "
                         "it no summary is written or compared)")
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

    ref_events, _ = play("ref", dist, out, args, args.seed, net_off=1)
    first, first_con = play("run1", dist, out, args, args.seed)
    if not args.single_run:
        second, _ = play("run2", dist, out, args, args.seed)
        diff = first_stream_diff(first, second)
        print("same seed twice (pkt/net):", "DIFFERENT" if diff else "identical")
        if diff:
            errors.append(f"not deterministic: {diff}")

    failures, stats = validate(first, first_con, ref_events)
    print_stats(stats)
    for tag, msgs in sorted(failures.items()):
        for msg in msgs:
            errors.append(f"{tag}: {msg}")

    if args.write_golden or args.golden_dir:
        golden_dir = (args.golden_dir or HERE).resolve()
        summary = summary_of(args, first, ref_events, stats)
        if args.write_golden:
            if errors or not stats:
                print("not writing summary golden due to errors")
            else:
                golden_dir.mkdir(parents=True, exist_ok=True)
                (golden_dir / SUMMARY).write_text(
                    json.dumps(summary, indent=2, sort_keys=True) + "\n")
                print(f"wrote {golden_dir / SUMMARY}")
        elif not (golden_dir / SUMMARY).is_file():
            errors.append(f"missing {SUMMARY} in {golden_dir} "
                          "(run with --write-golden)")
        else:
            want = json.loads((golden_dir / SUMMARY).read_text())
            diff = summary_difference(want, summary)
            print("summary golden:", f"DIFFERENT {diff}" if diff else "same")
            if diff:
                errors.append(f"not the summary golden: {diff}")

    if args.negative_test:
        print("negative tests:")
        for fault, required in FAULTS.items():
            bad1, con1 = play(f"fault-{fault}", dist, out, args, args.seed, fault=fault)
            f_map, _ = validate(bad1, con1, ref_events)
            if fault == "clock":
                bad2, _ = play("fault-clock-2", dist, out, args, args.seed, fault=fault)
                cdiff = first_stream_diff(bad1, bad2)
                if cdiff:
                    f_map.setdefault("determinism", []).append(cdiff)
            missing = required - set(f_map)
            if missing:
                errors.append(
                    f"negative test, {fault}: expected {sorted(required)}, "
                    f"got {sorted(f_map)} (missing {sorted(missing)})")
            else:
                reasons = "; ".join(f"{t}={f_map[t][0]}" for t in sorted(required))
                print(f"  {fault}: caught ({reasons})")

    for e in errors:
        print("FAIL:", e, file=sys.stderr)
    print("NETWORK SCHEDULE CHECK:", "FAIL" if errors else "PASS")
    return 1 if errors else 0


if __name__ == "__main__":
    raise SystemExit(main())
