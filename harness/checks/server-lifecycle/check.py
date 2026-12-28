#!/usr/bin/env python3
"""Server lifecycle check: map_restart, map change, intermission, kick, vote,
spectator follow, and non-20 sv_fps multi-tick frames. See README.md.

  check.py                      play both scenarios twice, verify byte-identical
                                determinism, assert all lifecycle transitions,
                                and compare with golden-<scenario>.json
  check.py --negative-test      also: real engine faults + targeted lifecycle
                                and comparator faults must each be caught for
                                the right reason
  check.py --write-golden       accept current runs as golden-<scenario>.json
  check.py --only NAME          run one scenario (lifecycle or tick30)
  check.py --baseline-dist DIR  also play on another build and compare ledgers
"""
import argparse
import copy
import importlib.util
import json
import os
import shutil
import subprocess
import sys
import time
from collections import Counter
from pathlib import Path
from types import SimpleNamespace

HERE = Path(__file__).resolve().parent
GOLDEN_DIR = HERE     # --golden-dir overrides (corpus t0 goldens)

_spec = importlib.util.spec_from_file_location(
    "bot_match_check", HERE.parent / "bot-match" / "check.py")
bm = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(bm)

SEED = 1337
LIFECYCLE_TICKS = 900
TICK30_TICKS = 440
TOLERANCE = bm.TOLERANCE

BOTS = [("Angelyss", 2), ("Beret", 3), ("Sarge", 4), ("Penguin", 5)]

# Constants from bg_public.h / server.h
PM_NORMAL = 0
PM_INTERMISSION = 5
PMF_FOLLOW = 4096
TEAM_FREE = 0
CS_CONNECTED = 3
CS_ACTIVE = 4
ET_MOVER = 4
PERS_SCORE = 0
PERS_TEAM = 3
PERS_KILLED = 8

PLAYER_STEP = [
    ("+forward", 20), ("+left", 10), ("-left", 15), ("+attack", 25),
    ("-attack", 10), ("+right", 15), ("-right", 15), ("-forward", 10),
]

BAD_CONSOLE = (
    "ERR_DROP",
    "ERR_FATAL",
    "Server crashed",
    "Server disconnected",
    "timed out",
    "Reliable command overflow",
    "ERROR:",
)


def move_block(waits: int) -> list[str]:
    """Scripted local player movement (Com_Frame runs Cbuf_Execute twice/frame)."""
    out: list[str] = []
    rem = waits
    i = 0
    while rem > 0:
        cmd, n = PLAYER_STEP[i % len(PLAYER_STEP)]
        step = min(n, rem)
        out += [cmd, f"wait {step}"]
        rem -= step
        i += 1
    out += ["-forward", "-left", "-right", "-attack"]
    return out


def lifecycle_cfgs(include_restart: bool = True) -> dict[str, str]:
    """Two-script single-session lifecycle scenario:
      seg1.cfg (aggressor): combat -> team spectator + follow 4 -> wait >5s
        cooldown -> team free -> map_restart 0 -> combat with fraglimit 2 ->
        intermission -> +attack ready -> ExitLevel vstr nextmap
      seg2.cfg (oa_shouse, via nextmap): combat -> kick Angelyss ->
        callvote kick Beret (executes via EXEC_APPEND after 3s vote delay)
    """
    seg1 = [
        "set sv_fps 20",
        "set sv_pure 0",
        "set sv_maxclients 8",
        "set g_gametype 0",
        "set g_doWarmup 0",
        "set fraglimit 0",
        "set timelimit 0",
        "set g_allowVote 1",
        'set g_voteNames "*"',
        "set bot_enable 1",
        "set bot_minplayers 0",
        "map aggressor",
        "wait 10",
    ]
    for name, skill in BOTS:
        seg1 += [f"addbot {name} {skill}", "wait 10"]
    seg1 += ["team free", "wait 10"]
    seg1 += move_block(360)
    # Spectator follow: >5s cooldown (wait 216 ~= 108 frames = 5.4s) before
    # team free so the game's 5-second team-switch limit allows rejoining.
    seg1 += ["team spectator", "wait 6", "follow 4", "wait 216",
             "team free", "wait 50"]
    if include_restart:
        seg1 += ["map_restart 0", "wait 10"]
    seg1 += ['set nextmap "map oa_shouse; exec seg2.cfg"',
             "set fraglimit 2", "wait 4"]
    seg1 += move_block(380)
    # Pulse +attack during intermission so ClientIntermissionThink latches
    # readyToExit, then end seg1 so cmd_text is empty for ExitLevel's
    # EXEC_APPEND "vstr nextmap".
    for _ in range(5):
        seg1 += ["+attack", "wait 6", "-attack", "wait 14"]

    seg2 = [
        "set fraglimit 0",
        "wait 10",
    ]
    seg2 += move_block(200)
    seg2 += ["kick Angelyss", "wait 60"]
    # End seg2 here so CheckVote's EXEC_APPEND "clientkick 2" runs after 3s.
    seg2 += ["callvote kick Beret"]
    return {
        "seg1.cfg": "\n".join(seg1) + "\n",
        "seg2.cfg": "\n".join(seg2) + "\n",
    }


def tick30_cfgs() -> dict[str, str]:
    """sv_fps 30 (frameMsec = 1000/30 = 33 ms) with fixedtime 50: carries
    nonzero sv.timeResidual across frames and runs alternating 1- and 2-tick
    server frames."""
    lines = [
        "set sv_fps 30",
        "set sv_pure 0",
        "set sv_maxclients 8",
        "set g_gametype 0",
        "set g_doWarmup 0",
        "set fraglimit 0",
        "set timelimit 0",
        "set bot_enable 1",
        "set bot_minplayers 0",
        "map aggressor",
        "wait 5",
    ]
    for name, skill in BOTS:
        lines += [f"addbot {name} {skill}", "wait 5"]
    lines += ["team free", "wait 5"]
    lines += move_block(640)
    return {"tick30.cfg": "\n".join(lines) + "\n"}


def play(name: str, dist: Path, out: Path, args, cfgs: dict[str, str],
         entry: str, ticks: int, seed: int = SEED,
         fault: str = "", fault_tick: int = 400) -> tuple[list[str], str]:
    """Play one match with custom cfg(s); returns (ledger_lines, console_log)."""
    started = time.time()
    extra = []
    cfg_dir = out / f"cfg-{name}"
    cfg_dir.mkdir(parents=True, exist_ok=True)
    for fname, text in cfgs.items():
        p = cfg_dir / fname
        p.write_text(text)
        extra.append((fname, "/baseoa", str(p)))

    cmds = [f"+set {k} {v}" for k, v in bm.STARTUP.items()]
    cmds += [
        f"+set harness_seed {seed}",
        f"+set harness_match {ticks}",
        f"+set harness_match_out {bm.LEDGER}",
        f"+set harness_match_fault {fault or 'none'}",
        f"+set harness_match_fault_tick {fault_tick}",
        f"+exec {entry}",
    ]
    files = {bm.LEDGER: b""}
    bm.smoke.PORT = bm.free_port()
    console, _ = bm.smoke.run_engine(
        SimpleNamespace(browser="firefox", full=False, timeout=args.timeout),
        cmds, dist, memfs_out=files, extra_files=extra,
        stop_when=lambda con, _: any("HARNESS_MATCH_DONE" in x for x in con))
    log = "\n".join(console)
    (out / f"{name}.log").write_text(log)
    (out / f"{name}.jsonl").write_bytes(files[bm.LEDGER])
    if not any("HARNESS_MATCH_DONE" in x for x in console):
        raise SystemExit(f"{name}: match did not finish, see "
                         f"{out / name}.log:\n" + "\n".join(console[-15:]))
    if fault and not any("HARNESS_MATCH_FAULT" in x for x in console):
        raise SystemExit(f"{name}: fault '{fault}' was never injected")
    lines = files[bm.LEDGER].decode().splitlines()
    print(f"{name}: {ticks} ticks, {len(lines):,} lines, "
          f"{len(files[bm.LEDGER]):,} bytes, {time.time() - started:.1f}s",
          flush=True)
    return lines, log


def parse_events(lines: list[str]):
    events = [json.loads(x) for x in lines]
    ticks = [e for e in events if e["t"] == "tick"]
    snaps = [e for e in events if e["t"] == "snap"]
    return events, ticks, snaps


def check_console_health(log: str) -> list[tuple[str, str]]:
    bad = [line for line in log.splitlines()
           if any(pat in line for pat in BAD_CONSOLE)]
    if bad:
        return [("health", f"console error/disconnect: {bad[0]}")]
    return []


def last_cmd_ticks(events: list[dict]) -> dict[int, int]:
    """Client number -> last tick on which a usercmd was recorded."""
    last: dict[int, int] = {}
    cur = 0
    for e in events:
        if e["t"] == "tick":
            cur = e["tick"]
        elif e["t"] == "cmd":
            last[e["c"]] = cur
    return last


def player_map(snap: dict) -> dict[int, dict]:
    return {p["c"]: p for p in snap["players"]}


def origin_close(a: list[float], b: list[float], tol: float = TOLERANCE) -> bool:
    return all(abs(x - y) <= tol for x, y in zip(a, b))


def moving_movers(snaps: list[dict]) -> list[int]:
    """Entity IDs of ET_MOVER entities whose origin changes across snaps."""
    seen: dict[int, set] = {}
    for s in snaps:
        for e in s["entities"]:
            if e["eType"] == ET_MOVER:
                seen.setdefault(e["id"], set()).add(tuple(e["origin"]))
    return sorted(i for i, o in seen.items() if len(o) > 1)


def analyze_lifecycle(lines: list[str], log: str) -> tuple[dict, list[str], list[tuple[str, str]]]:
    """Verify every observable transition in the lifecycle match.
    Returns (transitions_dict, report_lines, [(tag, error_msg), ...])."""
    events, ticks, snaps = parse_events(lines)
    errors: list[tuple[str, str]] = check_console_health(log)
    report: list[str] = []
    trans: dict = {}

    if len(ticks) != LIFECYCLE_TICKS:
        errors.append(("tick_count", f"expected {LIFECYCLE_TICKS} ticks, got {len(ticks)}"))

    # Locate sv.time discontinuities:
    #   +450 ms = SV_MapRestart_f (4 settle frames of +100 ms + 50 ms tick)
    #   < 0 ms  = SV_SpawnServer (SV_ClearServer resets sv.time to 0 -> 450 ms)
    pos_jumps = []
    neg_jumps = []
    unexpected_dts = []
    for a, b in zip(ticks, ticks[1:]):
        dt = b["time"] - a["time"]
        if dt == 50:
            continue
        if dt == 450:
            pos_jumps.append((b["tick"], a["time"], b["time"]))
        elif dt < 0:
            neg_jumps.append((b["tick"], a["time"], b["time"]))
        else:
            unexpected_dts.append((b["tick"], dt))

    if unexpected_dts:
        errors.append(("tick_dt", f"unexpected sv.time deltas: {unexpected_dts[:5]}"))

    # 1. Mid-match map_restart 0 time jump
    if len(pos_jumps) != 1:
        errors.append(("map_restart_jump",
                       f"expected 1 +450ms map_restart jump, got {pos_jumps}"))
        restart_tick = None
    else:
        restart_tick, r_from, r_to = pos_jumps[0]
        trans["restart_tick"] = restart_tick
        trans["restart_from_ms"] = r_from
        trans["restart_to_ms"] = r_to
        report.append(f"map_restart jump at tick {restart_tick}: {r_from} -> {r_to} ms")

    # 2. Mid-session map change time reset
    if len(neg_jumps) != 1:
        errors.append(("map_change_jump",
                       f"expected 1 negative map-change time reset, got {neg_jumps}"))
        change_tick = None
    else:
        change_tick, c_from, c_to = neg_jumps[0]
        trans["map_change_tick"] = change_tick
        trans["map_change_from_ms"] = c_from
        trans["map_change_to_ms"] = c_to
        if c_to != 450:
            errors.append(("map_change_jump",
                           f"post-map-change sv.time={c_to}, expected 450"))
        if restart_tick is not None and change_tick <= restart_tick:
            errors.append(("map_change_jump",
                           f"map change ({change_tick}) before restart ({restart_tick})"))
        report.append(f"map change jump at tick {change_tick}: {c_from} -> {c_to} ms")

    # Segment snapshots
    pre_restart = [s for s in snaps if restart_tick is not None and s["tick"] < restart_tick]
    mid_snaps = [s for s in snaps
                 if restart_tick is not None and change_tick is not None
                 and restart_tick <= s["tick"] < change_tick]
    post_change = [s for s in snaps if change_tick is not None and s["tick"] >= change_tick]

    # 3. Initial combat on aggressor (before restart). Exclude PMF_FOLLOW
    #    clients because SpectatorClientEndFrame copies the followed target's
    #    playerState_t (including score/deaths) onto the spectator.
    if pre_restart:
        all5 = any(set(player_map(s)) == {0, 1, 2, 3, 4} for s in pre_restart)
        max_scores = max(
            sum(p["persistant"][PERS_SCORE] for p in s["players"]
                if not (p["pmFlags"] & PMF_FOLLOW))
            for s in pre_restart)
        max_deaths = max(
            sum(p["persistant"][PERS_KILLED] for p in s["players"]
                if not (p["pmFlags"] & PMF_FOLLOW))
            for s in pre_restart)
        if not all5:
            errors.append(("initial_combat", "never had all 5 clients active before restart"))
        if max_scores < 2 or max_deaths < 2:
            errors.append(("initial_combat",
                           f"insufficient pre-restart combat: scores={max_scores}, deaths={max_deaths}"))
        report.append(f"pre-restart aggressor: max scores={max_scores}, deaths={max_deaths}")

    # 4. Spectator follow + rejoin before restart
    if pre_restart:
        follow_snaps = []
        follow_origins = set()
        for s in pre_restart:
            pm = player_map(s)
            p0, p4 = pm.get(0), pm.get(4)
            if p0 and (p0["pmFlags"] & PMF_FOLLOW):
                if p4 and origin_close(p0["origin"], p4["origin"]):
                    follow_snaps.append(s["tick"])
                    follow_origins.add(tuple(round(v, 1) for v in p0["origin"]))
                else:
                    errors.append(("spectator_follow",
                                   f"tick {s['tick']}: PMF_FOLLOW set but origin != bot 4"))
        if len(follow_snaps) < 2:
            errors.append(("spectator_follow",
                           f"expected >=2 spectator follow snaps, got {follow_snaps}"))
        elif len(follow_origins) < 2:
            errors.append(("spectator_follow",
                           "followed target did not move across follow snapshots"))
        else:
            trans["follow_first_snap"] = follow_snaps[0]
            trans["follow_last_snap"] = follow_snaps[-1]
            # Verify rejoin to TEAM_FREE after follow and before restart
            rejoined = [
                s["tick"] for s in pre_restart
                if s["tick"] > follow_snaps[-1]
                and 0 in player_map(s)
                and not (player_map(s)[0]["pmFlags"] & PMF_FOLLOW)
                and player_map(s)[0]["persistant"][PERS_TEAM] == TEAM_FREE
            ]
            if not rejoined:
                errors.append(("spectator_follow",
                               "local player did not rejoin TEAM_FREE after spectator follow"))
            else:
                trans["rejoin_snap"] = rejoined[0]
            report.append(f"spectator follow snaps={follow_snaps[0]}..{follow_snaps[-1]} "
                          f"({len(follow_snaps)} snaps, {len(follow_origins)} distinct positions), "
                          f"rejoined at snap {rejoined[0] if rejoined else None}")

    # 5. Mid-match map_restart 0 state reset & client preservation
    if pre_restart and mid_snaps:
        before = pre_restart[-1]
        after = mid_snaps[0]
        b_scores = sum(p["persistant"][PERS_SCORE] for p in before["players"])
        b_deaths = sum(p["persistant"][PERS_KILLED] for p in before["players"])
        a_scores = sum(p["persistant"][PERS_SCORE] for p in after["players"])
        a_deaths = sum(p["persistant"][PERS_KILLED] for p in after["players"])
        if b_scores <= 0 or b_deaths <= 0:
            errors.append(("map_restart_reset",
                           f"pre-restart snap {before['tick']} had zero scores/deaths ({b_scores}/{b_deaths})"))
        if a_scores != 0 or a_deaths != 0:
            errors.append(("map_restart_reset",
                           f"scores/deaths did not reset after map_restart: "
                           f"snap {after['tick']} has scores={a_scores}, deaths={a_deaths}"))
        if set(player_map(after)) != {0, 1, 2, 3, 4}:
            errors.append(("map_restart_reset",
                           f"clients changed across map_restart: {sorted(player_map(after))}"))
        if any(p["state"] != CS_ACTIVE for p in after["players"]):
            errors.append(("map_restart_reset",
                           f"non-active client after map_restart: "
                           f"{[(p['c'], p['state']) for p in after['players']]}"))
        report.append(f"map_restart reset: snap {before['tick']} scores/deaths "
                      f"{b_scores}/{b_deaths} -> snap {after['tick']} {a_scores}/{a_deaths}, "
                      f"5 clients active")

    # 6. Post-restart combat -> fraglimit -> PM_INTERMISSION
    if mid_snaps:
        max_p_score = max(
            max(p["persistant"][PERS_SCORE] for p in s["players"])
            for s in mid_snaps)
        if max_p_score < 2:
            errors.append(("post_restart_combat",
                           f"post-restart max player score={max_p_score}, expected >=2 (fraglimit)"))
        if "hit the fraglimit" not in log:
            errors.append(("post_restart_combat", "no fraglimit hit in console"))

        inter_snaps = [
            s["tick"] for s in mid_snaps
            if s["players"] and all(p["pmType"] == PM_INTERMISSION for p in s["players"])
        ]
        if len(inter_snaps) < 4:
            errors.append(("intermission",
                           f"expected >=4 PM_INTERMISSION snaps, got {inter_snaps}"))
        else:
            trans["intermission_first_snap"] = inter_snaps[0]
            trans["intermission_last_snap"] = inter_snaps[-1]
            report.append(f"intermission snaps={inter_snaps[0]}..{inter_snaps[-1]} "
                          f"({len(inter_snaps)} snaps, all 5 players pmType=5)")

    # 7. Map change aggressor -> oa_shouse state & moving platforms
    if post_change:
        idx_agg = log.find("Server: aggressor")
        idx_sh = log.find("Server: oa_shouse")
        if idx_agg < 0 or idx_sh < 0 or idx_sh <= idx_agg:
            errors.append(("map_change_state",
                           "console missing ordered Server: aggressor -> Server: oa_shouse"))
        first_post = post_change[0]
        if set(player_map(first_post)) != {0, 1, 2, 3, 4}:
            errors.append(("map_change_state",
                           f"expected all 5 clients to carry over to oa_shouse, "
                           f"got {sorted(player_map(first_post))}"))
        if any(p["state"] < CS_CONNECTED for p in first_post["players"]):
            errors.append(("map_change_state", "disconnected client after map change"))
        if (sum(p["persistant"][PERS_SCORE] for p in first_post["players"]) != 0 or
                sum(p["persistant"][PERS_KILLED] for p in first_post["players"]) != 0):
            errors.append(("map_change_state",
                           "scores/deaths did not reset on map change to oa_shouse"))
        agg_movers = moving_movers(pre_restart + mid_snaps)
        sh_movers = moving_movers(post_change)
        if agg_movers:
            errors.append(("map_change_state",
                           f"unexpected movers on aggressor: {agg_movers}"))
        if len(sh_movers) < 5:
            errors.append(("map_change_state",
                           f"expected 5 moving oa_shouse platforms after map change, got {sh_movers}"))
        trans["shouse_moving_movers"] = sh_movers
        post_scores = max(sum(p["persistant"][PERS_SCORE] for p in s["players"])
                          for s in post_change)
        post_deaths = max(sum(p["persistant"][PERS_KILLED] for p in s["players"])
                          for s in post_change)
        if post_scores < 1 or post_deaths < 1:
            errors.append(("map_change_state",
                           f"no combat on oa_shouse: scores={post_scores}, deaths={post_deaths}"))
        report.append(f"oa_shouse after change: 5 clients carried over, "
                      f"moving movers={sh_movers}, max scores/deaths={post_scores}/{post_deaths}")

    # 8. Direct kick (Angelyss = client 1) and vote-kick (Beret = client 2)
    cmds_last = last_cmd_ticks(events)
    if post_change:
        # Track client presence across oa_shouse snapshots
        c1_snaps = [s["tick"] for s in post_change if 1 in player_map(s)]
        c2_snaps = [s["tick"] for s in post_change if 2 in player_map(s)]
        no_c1_snaps = [s["tick"] for s in post_change if 1 not in player_map(s)]
        no_c2_snaps = [s["tick"] for s in post_change if 2 not in player_map(s)]

        # Direct kick of client 1 (Angelyss)
        if "Angelyss^7 was kicked" not in log:
            errors.append(("direct_kick", "console missing 'Angelyss^7 was kicked'"))
        if not c1_snaps or not no_c1_snaps:
            errors.append(("direct_kick",
                           f"client 1 not cleanly kicked on oa_shouse (present={c1_snaps}, absent={no_c1_snaps})"))
        elif max(c1_snaps) >= min(no_c1_snaps):
            errors.append(("direct_kick", "client 1 reappeared after kick"))
        elif cmds_last.get(1, LIFECYCLE_TICKS) > min(no_c1_snaps):
            errors.append(("direct_kick",
                           f"kicked client 1 still emitted usercmds at tick {cmds_last.get(1)}"))
        else:
            trans["kick_last_cmd_tick"] = cmds_last[1]
            trans["kick_absent_snap"] = min(no_c1_snaps)

        # Vote kick of client 2 (Beret)
        if ("called a vote." not in log or "Vote passed." not in log or
                "Beret^7 was kicked" not in log):
            errors.append(("vote_kick",
                           "console missing vote call/pass/Beret kick sequence"))
        if not c2_snaps or not no_c2_snaps:
            errors.append(("vote_kick",
                           f"client 2 not cleanly vote-kicked on oa_shouse (present={c2_snaps}, absent={no_c2_snaps})"))
        elif max(c2_snaps) >= min(no_c2_snaps):
            errors.append(("vote_kick", "client 2 reappeared after vote kick"))
        elif no_c1_snaps and min(no_c2_snaps) <= min(no_c1_snaps):
            errors.append(("vote_kick",
                           f"client 2 left ({min(no_c2_snaps)}) not after direct kick ({min(no_c1_snaps)})"))
        elif cmds_last.get(2, LIFECYCLE_TICKS) > min(no_c2_snaps):
            errors.append(("vote_kick",
                           f"vote-kicked client 2 still emitted usercmds at tick {cmds_last.get(2)}"))
        else:
            trans["vote_kick_last_cmd_tick"] = cmds_last[2]
            trans["vote_kick_absent_snap"] = min(no_c2_snaps)

        # Remaining 3 players stay active through end
        final_pm = player_map(post_change[-1])
        if set(final_pm) != {0, 3, 4} or any(p["state"] != CS_ACTIVE for p in final_pm.values()):
            errors.append(("vote_kick",
                           f"unexpected final players: {[(c, p['state']) for c, p in sorted(final_pm.items())]}"))
        for c in (0, 3, 4):
            if cmds_last.get(c, 0) < LIFECYCLE_TICKS - 5:
                errors.append(("health", f"surviving client {c} stopped cmds at tick {cmds_last.get(c)}"))
        report.append(f"kicks on oa_shouse: direct kick c1 last cmd={cmds_last.get(1)} "
                      f"(absent>={min(no_c1_snaps) if no_c1_snaps else None}), "
                      f"vote kick c2 last cmd={cmds_last.get(2)} "
                      f"(absent>={min(no_c2_snaps) if no_c2_snaps else None}), "
                      f"final active={sorted(final_pm)}")

    return trans, report, errors


def frame_multiplicities(ticks: list[dict], start_index: int = 20) -> Counter:
    """Group ticks into engine frames: the first tick of a Com_Frame carries
    the previous frame's client render/cgame traps (scenes > 0 or cgameTraps > 0);
    subsequent server ticks inside the same SV_Frame loop have both == 0.
    Starts at the first frame boundary at/after start_index so a 2-tick frame is
    never split at the window edge."""
    idx = start_index
    while idx < len(ticks) and ticks[idx]["scenes"] == 0 and ticks[idx]["cgameTraps"][0] == 0:
        idx += 1
    sizes: list[int] = []
    cur = 0
    for t in ticks[idx:]:
        if t["scenes"] > 0 or t["cgameTraps"][0] > 0:
            if cur:
                sizes.append(cur)
            cur = 1
        else:
            cur += 1
    if cur:
        sizes.append(cur)
    return Counter(sizes)


def analyze_tick30(lines: list[str], log: str) -> tuple[dict, list[str], list[tuple[str, str]]]:
    """Verify sv_fps 30 (dt = 33 ms) + multi-tick server frames with residual carry."""
    events, ticks, snaps = parse_events(lines)
    errors: list[tuple[str, str]] = check_console_health(log)
    report: list[str] = []

    if len(ticks) != TICK30_TICKS:
        errors.append(("tick_count", f"expected {TICK30_TICKS} ticks, got {len(ticks)}"))

    dts = Counter(b["time"] - a["time"] for a, b in zip(ticks, ticks[1:]))
    if set(dts) != {33}:
        errors.append(("tick_dt", f"expected all dt == 33 ms (sv_fps 30), got {dict(dts)}"))

    mult = frame_multiplicities(ticks, start_index=20)
    one_tick = mult.get(1, 0)
    two_tick = mult.get(2, 0)
    if two_tick < 50 or one_tick < 50:
        errors.append(("multi_tick",
                       f"expected alternating 1- and 2-tick frames (>=50 each), got {dict(mult)}"))
    if any(k not in (1, 2) for k in mult):
        errors.append(("multi_tick", f"unexpected ticks-per-frame multiplicity: {dict(mult)}"))

    idx0 = 20
    while idx0 < len(ticks) and ticks[idx0]["scenes"] == 0 and ticks[idx0]["cgameTraps"][0] == 0:
        idx0 += 1
    zero_cgame_ticks = sum(1 for t in ticks[idx0:]
                           if t["scenes"] == 0 and t["cgameTraps"][0] == 0)
    if zero_cgame_ticks < 50:
        errors.append(("multi_tick",
                       f"too few in-frame second ticks (zero scenes & cgameTraps): {zero_cgame_ticks}"))

    # Combat & client liveness check
    if not snaps:
        errors.append(("tick_combat", "no snapshots recorded"))
    else:
        last_pm = player_map(snaps[-1])
        if set(last_pm) != {0, 1, 2, 3, 4} or any(p["state"] != CS_ACTIVE for p in last_pm.values()):
            errors.append(("health", f"unexpected active players: {sorted(last_pm)}"))
        goals = Counter(e["kind"] for e in events if e["t"] == "goal")
        deaths = sum(p["persistant"][PERS_KILLED] for p in snaps[-1]["players"])
        scores = sum(p["persistant"][PERS_SCORE] for p in snaps[-1]["players"])
        if deaths < 2 or scores < 2:
            errors.append(("tick_combat",
                           f"insufficient combat at sv_fps 30: scores={scores}, deaths={deaths}"))
        if goals["long"] == 0 or goals["nearby"] == 0:
            errors.append(("tick_combat", f"missing bot goals: {dict(goals)}"))
        report.append(f"sv_fps 30: dts={dict(dts)}, frame_mult={dict(sorted(mult.items()))}, "
                      f"in-frame 2nd ticks={zero_cgame_ticks}, scores={scores}, deaths={deaths}, "
                      f"goals={dict(goals)}")

    meta = {
        "dt_counts": {str(k): v for k, v in sorted(dts.items())},
        "frame_multiplicity": {str(k): v for k, v in sorted(mult.items())},
    }
    return meta, report, errors


def milestone_snapshot(snap: dict, counts: Counter) -> dict:
    """Semantic milestone (meaning only, no C memory hashes)."""
    return {
        "tick": snap["tick"],
        "time": snap["time"],
        "entities": dict(sorted(Counter(
            str(x["eType"]) if x["eType"] < 13 else "event"
            for x in snap["entities"]).items())),
        "events": {k: counts[k] for k in sorted(counts)
                   if k in ("goal long", "goal nearby", "cmd")},
        "players": [{k: p[k] for k in (
            "c", "bot", "state", "pmType", "pmFlags",
            "origin", "velocity", "weapon", "stats", "persistant", "ammo"
        )} for p in snap["players"]],
    }


def lifecycle_golden_payload(lines: list[str], trans: dict) -> dict:
    # Sample every lifecycle phase: initial combat (200), spectator follow (240),
    # rejoined pre-restart (340), post-restart reset (360), post-restart combat
    # (500), intermission (620), post-map-change oa_shouse (700), pre-kick
    # oa_shouse (760), post-direct-kick (840), post-vote-kick end (900).
    wanted = {200, 240, 340, 360, 500, 620, 700, 760, 840, LIFECYCLE_TICKS}
    out, counts = [], Counter()
    for line in lines:
        e = json.loads(line)
        counts["goal " + e["kind"] if e["t"] == "goal" else e["t"]] += 1
        if e["t"] == "snap" and e["tick"] in wanted:
            out.append(milestone_snapshot(e, counts))
    return {
        "scenario": "lifecycle",
        "maps": ["aggressor", "oa_shouse"],
        "bots": [list(b) for b in BOTS],
        "seed": SEED,
        "ticks": LIFECYCLE_TICKS,
        "transitions": trans,
        "milestones": out,
    }


def tick30_golden_payload(lines: list[str], meta: dict) -> dict:
    wanted = {100, 200, 300, 400, TICK30_TICKS}
    out, counts = [], Counter()
    for line in lines:
        e = json.loads(line)
        counts["goal " + e["kind"] if e["t"] == "goal" else e["t"]] += 1
        if e["t"] == "snap" and e["tick"] in wanted:
            out.append(milestone_snapshot(e, counts))
    return {
        "scenario": "tick30",
        "map": "aggressor",
        "sv_fps": 30,
        "fixedtime": 50,
        "bots": [list(b) for b in BOTS],
        "seed": SEED,
        "ticks": TICK30_TICKS,
        "tick_profile": meta,
        "milestones": out,
    }


def write_golden(path: Path, payload: dict):
    data = dict(payload)
    rows = ",\n".join(json.dumps(m) for m in data.pop("milestones"))
    path.write_text(json.dumps(data)[:-1] + f', "milestones": [\n{rows}\n]}}\n')
    print(f"wrote {path}")


def check_golden(name: str, path: Path, payload: dict, write: bool,
                 errors: list[str]):
    if write:
        if errors:
            print(f"{name}: not writing {path.name} due to errors")
            return
        write_golden(path, payload)
        return
    if not path.is_file():
        errors.append(f"{name}: missing golden {path.name} (run with --write-golden)")
        return
    want = json.loads(path.read_text())
    diff = bm.semantic_difference(want, json.loads(json.dumps(payload)))
    print(f"{name}: golden match:", f"DIFFERENT {diff}" if diff else "same")
    if diff:
        errors.append(f"{name}: not the golden match: {diff}")


def run_lifecycle(dist: Path, out: Path, args) -> tuple[list[str], list[str], str, dict]:
    cfgs = lifecycle_cfgs(include_restart=True)
    errors: list[str] = []
    first, log1 = play("lifecycle-run1", dist, out, args, cfgs, "seg1.cfg",
                       LIFECYCLE_TICKS)
    if not args.single_run:
        second, _ = play("lifecycle-run2", dist, out, args, cfgs, "seg1.cfg",
                         LIFECYCLE_TICKS)
        diff = bm.first_difference(first, second)
        print("lifecycle: same seed twice:", "DIFFERENT" if diff else "identical")
        if diff:
            errors.append(f"lifecycle: not deterministic: {diff}")

    trans, report, tagged = analyze_lifecycle(first, log1)
    print("\n".join("  " + r for r in report))
    errors += [f"lifecycle [{t}]: {m}" for t, m in tagged]

    payload = lifecycle_golden_payload(first, trans)
    check_golden("lifecycle", GOLDEN_DIR / "golden-lifecycle.json", payload,
                 args.write_golden, errors)

    if args.baseline_dist:
        base, _ = play("lifecycle-baseline", Path(args.baseline_dist).resolve(),
                       out, args, cfgs, "seg1.cfg", LIFECYCLE_TICKS)
        diff = bm.first_difference(base, first)
        print("lifecycle: baseline build:", "DIFFERENT" if diff else "identical")
        if diff:
            errors.append(f"lifecycle: differs from baseline build: {diff}")
    return errors, first, log1, trans


def run_tick30(dist: Path, out: Path, args) -> tuple[list[str], list[str], str, dict]:
    cfgs = tick30_cfgs()
    errors: list[str] = []
    first, log1 = play("tick30-run1", dist, out, args, cfgs, "tick30.cfg",
                       TICK30_TICKS)
    if not args.single_run:
        second, _ = play("tick30-run2", dist, out, args, cfgs, "tick30.cfg",
                         TICK30_TICKS)
        diff = bm.first_difference(first, second)
        print("tick30: same seed twice:", "DIFFERENT" if diff else "identical")
        if diff:
            errors.append(f"tick30: not deterministic: {diff}")

    meta, report, tagged = analyze_tick30(first, log1)
    print("\n".join("  " + r for r in report))
    errors += [f"tick30 [{t}]: {m}" for t, m in tagged]

    payload = tick30_golden_payload(first, meta)
    check_golden("tick30", GOLDEN_DIR / "golden-tick30.json", payload,
                 args.write_golden, errors)

    if args.baseline_dist:
        base, _ = play("tick30-baseline", Path(args.baseline_dist).resolve(),
                       out, args, cfgs, "tick30.cfg", TICK30_TICKS)
        diff = bm.first_difference(base, first)
        print("tick30: baseline build:", "DIFFERENT" if diff else "identical")
        if diff:
            errors.append(f"tick30: differs from baseline build: {diff}")
    return errors, first, log1, meta


def mutate_lines(lines: list[str], fn) -> list[str]:
    out = []
    for line in lines:
        e = json.loads(line)
        fn(e)
        out.append(json.dumps(e, separators=(",", ":")))
    return out


def check_engine_fault(label: str, fault: str, fault_tick: int,
                       good: list[str], bad: list[str]) -> str:
    """Must equal good before fault_tick, differ at/after fault_tick, and show
    a consequence in tick.players on a later tick."""
    a, b = bm.by_tick(good), bm.by_tick(bad)
    diffs = {i + 1: f for i, (x, y) in enumerate(zip(a, b))
             if (f := bm.differing_fields(x, y))}
    if not diffs:
        return "not noticed"
    first = min(diffs)
    if first < fault_tick:
        return f"differs at tick {first}, before fault tick {fault_tick}"
    later = set().union(*(f for t, f in diffs.items() if t > first))
    if not bm.FAULTS[fault] & later:
        return f"no consequence in {bm.FAULTS[fault]}, only {sorted(later)}"
    print(f"  {label}: noticed at tick {first} (injected at {fault_tick}), "
          f"{len(diffs)} ticks differ, {len(later)} fields")
    return ""


def negative_tests(dist: Path, out: Path, args,
                   life_lines: list[str], life_log: str, life_trans: dict,
                   t30_lines: list[str], t30_log: str, t30_meta: dict) -> list[str]:
    """Every fault must be caught, and specifically for the expected reason."""
    errors: list[str] = []

    def expect(what: str, problem: str):
        print(f"  {what}: {'MISSED (' + problem + ')' if problem else 'caught'}")
        if problem:
            errors.append(f"negative test, {what}: {problem}")

    def expect_tag(what: str, tagged: list[tuple[str, str]], want_tag: str):
        tags = {t for t, _ in tagged}
        problem = "" if want_tag in tags else f"expected tag '{want_tag}', got {sorted(tags)}"
        expect(what, problem)

    # --- Real engine runs (reusing sv_harness.c fault hooks + missing command) ---

    # 1. Engine fault `entity` on lifecycle AFTER map_restart + intermission +
    #    map change to oa_shouse (injected at tick 640, run to tick 720).
    post_fault_tick = life_trans["map_change_tick"] + 40
    bad_life, _ = play("fault-life-entity", dist, out, args,
                       lifecycle_cfgs(include_restart=True), "seg1.cfg",
                       ticks=post_fault_tick + 80, fault="entity",
                       fault_tick=post_fault_tick)
    expect("engine fault entity after map change (oa_shouse)",
           check_engine_fault("fault-life-entity", "entity", post_fault_tick,
                              life_lines, bad_life))

    # 2. Engine fault `entity` on tick30 (sv_fps 30 multi-tick frames, tick 200).
    bad_t30, _ = play("fault-tick30-entity", dist, out, args,
                      tick30_cfgs(), "tick30.cfg", ticks=320,
                      fault="entity", fault_tick=200)
    expect("engine fault entity at sv_fps 30",
           check_engine_fault("fault-tick30-entity", "entity", 200,
                              t30_lines, bad_t30))

    # 3. Real engine run where map_restart 0 is silently omitted (400 ticks).
    no_rst_lines, no_rst_log = play("fault-no-restart", dist, out, args,
                                    lifecycle_cfgs(include_restart=False),
                                    "seg1.cfg", ticks=400)
    _, _, tagged = analyze_lifecycle(no_rst_lines, no_rst_log)
    expect_tag("real run with map_restart omitted", tagged, "map_restart_jump")

    # --- Targeted lifecycle & comparator fault injections ---

    # 4. Restart time jump happens, but scores/deaths fail to reset.
    rst_tick = life_trans["restart_tick"]
    first_post_rst_snap = next(
        json.loads(x)["tick"] for x in life_lines
        if '"t":"snap"' in x and json.loads(x)["tick"] >= rst_tick)

    def keep_scores(e):
        if e["t"] == "snap" and e["tick"] == first_post_rst_snap:
            e["players"][4]["persistant"][PERS_SCORE] = 2
            e["players"][2]["persistant"][PERS_KILLED] = 1

    _, _, tagged = analyze_lifecycle(mutate_lines(life_lines, keep_scores), life_log)
    expect_tag("restart scores/deaths not reset", tagged, "map_restart_reset")

    # 5. Map change to wrong map: sv.time resets, but no oa_shouse moving
    #    platforms appear after map change AND golden diverges.
    chg_tick = life_trans["map_change_tick"]

    def strip_movers(e):
        if e["t"] == "snap" and e["tick"] >= chg_tick:
            e["entities"] = [x for x in e["entities"] if x["eType"] != ET_MOVER]

    wrong_map = mutate_lines(life_lines, strip_movers)
    bad_trans, _, tagged = analyze_lifecycle(wrong_map, life_log)
    expect_tag("map change missing oa_shouse movers", tagged, "map_change_state")
    golden_life = json.loads((GOLDEN_DIR / "golden-lifecycle.json").read_text())
    bad_payload = lifecycle_golden_payload(wrong_map, bad_trans)
    expect("wrong map differs from lifecycle golden",
           "" if bm.semantic_difference(golden_life, bad_payload) else "same golden")

    # 6. Spectator follow broken (PMF_FOLLOW stripped).
    def drop_follow(e):
        if e["t"] == "snap" and e["tick"] < rst_tick:
            for p in e["players"]:
                if p["c"] == 0:
                    p["pmFlags"] &= ~PMF_FOLLOW

    _, _, tagged = analyze_lifecycle(mutate_lines(life_lines, drop_follow), life_log)
    expect_tag("spectator follow broken", tagged, "spectator_follow")

    # 7. Intermission skipped (PM_INTERMISSION replaced with PM_NORMAL).
    def drop_intermission(e):
        if e["t"] == "snap" and rst_tick <= e["tick"] < chg_tick:
            for p in e["players"]:
                if p["pmType"] == PM_INTERMISSION:
                    p["pmType"] = PM_NORMAL

    _, _, tagged = analyze_lifecycle(mutate_lines(life_lines, drop_intermission), life_log)
    expect_tag("intermission missing", tagged, "intermission")

    # 8. Direct kick ignored (client 1 kept in all post-change snapshots).
    sample_c1 = next(
        copy.deepcopy(p)
        for x in life_lines if '"t":"snap"' in x
        for e in [json.loads(x)] if e["tick"] >= chg_tick
        for p in e["players"] if p["c"] == 1)

    def keep_c1(e):
        if e["t"] == "snap" and e["tick"] >= chg_tick:
            if all(p["c"] != 1 for p in e["players"]):
                e["players"].append(copy.deepcopy(sample_c1))

    _, _, tagged = analyze_lifecycle(mutate_lines(life_lines, keep_c1), life_log)
    expect_tag("direct kick ignored (client 1 stays)", tagged, "direct_kick")

    # 9. Vote kick ignored (client 2 kept in all post-change snapshots).
    sample_c2 = next(
        copy.deepcopy(p)
        for x in life_lines if '"t":"snap"' in x
        for e in [json.loads(x)] if e["tick"] >= chg_tick
        for p in e["players"] if p["c"] == 2)

    def keep_c2(e):
        if e["t"] == "snap" and e["tick"] >= chg_tick:
            if all(p["c"] != 2 for p in e["players"]):
                e["players"].append(copy.deepcopy(sample_c2))

    _, _, tagged = analyze_lifecycle(mutate_lines(life_lines, keep_c2), life_log)
    expect_tag("vote kick ignored (client 2 stays)", tagged, "vote_kick")

    # 10. Tick variant faults: wrong sv_fps (dt=50) and single-tick frames only.
    def force_dt50(e):
        if e["t"] == "tick":
            e["time"] = 400 + e["tick"] * 50

    _, _, tagged = analyze_tick30(mutate_lines(t30_lines, force_dt50), t30_log)
    expect_tag("tick30 wrong sv_fps (dt=50)", tagged, "tick_dt")

    def force_single_tick(e):
        if e["t"] == "tick":
            e["scenes"] = 1
            e["cgameTraps"][0] = max(1, e["cgameTraps"][0])

    _, _, tagged = analyze_tick30(mutate_lines(t30_lines, force_single_tick), t30_log)
    expect_tag("tick30 single tick per frame", tagged, "multi_tick")

    # 11. Nondeterministic segment + tolerance boundary (0.01 caught, 0.0001
    #     caught by byte compare but passes semantic golden).
    def tamper_coord(delta: float) -> list[str]:
        lines = list(life_lines)
        for i, line in enumerate(lines):
            e = json.loads(line)
            if e["t"] == "snap" and e["tick"] == 760:
                bot = next(p for p in e["players"] if p["bot"])
                bot["origin"][0] = round(bot["origin"][0] + delta, 6)
                lines[i] = json.dumps(e, separators=(",", ":"))
                return lines
        raise SystemExit("tamper: snap 760 not found")

    for delta, golden_must_fail in ((0.01, True), (0.0001, False)):
        tampered = tamper_coord(delta)
        byte_diff = bool(bm.first_difference(life_lines, tampered))
        sem_diff = bool(bm.semantic_difference(
            golden_life,
            json.loads(json.dumps(lifecycle_golden_payload(tampered, life_trans)))))
        problem = ""
        if not byte_diff:
            problem = "byte compare missed it"
        elif sem_diff != golden_must_fail:
            problem = (f"golden {'missed' if golden_must_fail else 'rejected'} "
                       f"delta={delta}")
        expect(f"nondeterministic oa_shouse segment (delta={delta})", problem)

    # 12. Stubbed compare: empty golden milestones and empty ledger must both fail.
    stub_golden = dict(golden_life, milestones=[])
    expect("stubbed empty golden rejected",
           "" if bm.semantic_difference(
               stub_golden,
               json.loads(json.dumps(lifecycle_golden_payload(life_lines, life_trans))))
           else "stub golden matched")
    _, _, stub_tagged = analyze_lifecycle([], "")
    expect("empty stub ledger rejected",
           "" if len({t for t, _ in stub_tagged}) >= 3 else f"too few errors: {stub_tagged}")

    return errors


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawTextHelpFormatter)
    ap.add_argument("--dist", default=str(bm.ROOT / "dist-debug"))
    ap.add_argument("--baseline-dist")
    ap.add_argument("--out", default=str(bm.ROOT / "harness/out/server-lifecycle"))
    ap.add_argument("--timeout", type=int, default=240)
    ap.add_argument("--only", choices=("lifecycle", "tick30"))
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

    started = time.time()
    dist, out = Path(args.dist).resolve(), Path(args.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    global GOLDEN_DIR
    GOLDEN_DIR = args.golden_dir.resolve()
    if args.write_golden:
        GOLDEN_DIR.mkdir(parents=True, exist_ok=True)
    errors: list[str] = []

    life_res = t30_res = None
    if args.only in (None, "lifecycle"):
        errs, l_lines, l_log, l_trans = run_lifecycle(dist, out, args)
        errors += errs
        life_res = (l_lines, l_log, l_trans)
    if args.only in (None, "tick30"):
        errs, t_lines, t_log, t_meta = run_tick30(dist, out, args)
        errors += errs
        t30_res = (t_lines, t_log, t_meta)

    if args.negative_test:
        if life_res is None or t30_res is None:
            raise SystemExit("--negative-test requires both scenarios")
        print("negative test:", flush=True)
        errors += negative_tests(dist, out, args, *life_res, *t30_res)

    for e in errors:
        print("FAIL:", e, file=sys.stderr)
    print(f"SERVER LIFECYCLE CHECK ({time.time() - started:.1f}s):",
          "FAIL" if errors else "PASS")
    return 1 if errors else 0


if __name__ == "__main__":
    raise SystemExit(main())
