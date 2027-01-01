#!/usr/bin/env python3
"""CTF team-match check: g_gametype 4 on ps37ctf2, bots on both teams plus a
scripted local player. See README.md.

  check.py                      play the match twice, verify byte-identical
                                determinism, assert team/flag/score behavior,
                                and compare with golden-ctf.json
  check.py --negative-test      also: a real engine fault + targeted team/flag
                                and comparator faults must each be caught for
                                the right reason
  check.py --write-golden       accept the current run as golden-ctf.json
  check.py --baseline-dist DIR  also play on another build and compare ledgers
  check.py --explore            play once and print the analysis (no golden)
"""
import argparse
import importlib.util
import json
import os
import re
import shutil
import subprocess
import sys
import time
from collections import Counter
from pathlib import Path
from types import SimpleNamespace

HERE = Path(__file__).resolve().parent

_spec = importlib.util.spec_from_file_location(
    "bot_match_check", HERE.parent / "bot-match" / "check.py")
bm = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(bm)

SEED = 1337
MAP = "ps37ctf2"
TICKS = 4800  # scout: ps37ctf2 captures every seed at 4800; 3000 too short
DUMP_EVERY = 200          # ticks between client configstring dumps
TOLERANCE = bm.TOLERANCE

# (name, skill, team). Client 0 is the scripted local player on red.
# 3v3 bots; the scripted local player (red) does not play objectives, so
# red needs a third bot or blue captures unopposed and red never carries
# (ps37ctf2 explore, 2026-12-25).
BOTS = [("Angelyss", 4, "red"), ("Beret", 4, "blue"), ("Sarge", 3, "red"),
        ("Penguin", 3, "blue"), ("Kyonshi", 2, "red"), ("Ayumi", 2, "blue")]

# Constants from bg_public.h / q_shared.h
TEAM_FREE, TEAM_RED, TEAM_BLUE, TEAM_SPECTATOR = 0, 1, 2, 3
PW_REDFLAG, PW_BLUEFLAG = 7, 8
PERS_SCORE, PERS_TEAM, PERS_KILLED, PERS_CAPTURES = 0, 3, 8, 14
ET_ITEM = 2
EF_NODRAW = 0x80
SVF_NOCLIENT = 0x1
CS_ACTIVE = 4
CS_SCORES1, CS_SCORES2, CS_FLAGSTATUS = 6, 7, 23

PLAYER_STEP = [
    ("+forward", 20), ("+left", 10), ("-left", 15), ("+attack", 25),
    ("-attack", 10), ("+right", 15), ("-right", 15), ("-forward", 10),
]

BAD_CONSOLE = (
    "ERR_DROP", "ERR_FATAL", "Server crashed", "Server disconnected",
    "timed out", "Reliable command overflow", "ERROR:",
)


def move_block(waits: int) -> list[str]:
    """Scripted local player movement (Com_Frame runs Cbuf_Execute twice per
    frame, so `wait 2` is about one tick)."""
    out: list[str] = []
    rem, i = waits, 0
    while rem > 0:
        cmd, n = PLAYER_STEP[i % len(PLAYER_STEP)]
        step = min(n, rem)
        out += [cmd, f"wait {step}"]
        rem -= step
        i += 1
    return out + ["-forward", "-left", "-right", "-attack"]


def ctf_cfg(ticks: int = TICKS, bots=BOTS, local_team: str = "red",
            gametype: int = 4) -> dict[str, str]:
    lines = [
        "set sv_fps 20", "set sv_pure 0", "set sv_maxclients 8",
        f"set g_gametype {gametype}", "set g_doWarmup 0", "set g_teamAutoJoin 0",
        "set g_teamForceBalance 0", "set fraglimit 0", "set timelimit 0",
        "set capturelimit 0", "set bot_enable 1", "set bot_minplayers 0",
        f"map {MAP}", "wait 10",
    ]
    for name, skill, team in bots:
        lines += [f"addbot {name} {skill} {team}", "wait 10"]
    lines += [f"team {local_team}", "wait 10"]
    # Movement interleaved with tick-stamped configstring dumps. The dump
    # number n is taken roughly every DUMP_EVERY ticks; it is a sampling
    # point, not an exact tick (the analysis keys on order, not tick).
    for n in range(ticks // DUMP_EVERY + 2):
        lines += [f"echo CTF_DUMP {n}", "configstrings", "echo CTF_DUMP_END"]
        lines += move_block(2 * DUMP_EVERY)
    return {"ctf.cfg": "\n".join(lines) + "\n"}


def play(name: str, dist: Path, out: Path, args, cfgs: dict[str, str],
         ticks: int = TICKS, seed: int = SEED, fault: str = "",
         fault_tick: int = 400) -> tuple[list[str], str]:
    """Play one match; returns (ledger_lines, console_log)."""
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
        "+exec ctf.cfg",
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


# --- Console: CTF announcements and client configstring dumps ------------

COLOR = re.compile(r"\^[0-9A-Za-z]")
EVENT_PATTERNS = [
    ("pickup", re.compile(r"^(\S+) got the (RED|BLUE) flag!$")),
    ("capture", re.compile(r"^(\S+) captured the (RED|BLUE) flag!$")),
    ("return", re.compile(r"^(\S+) returned the (RED|BLUE) flag!$")),
    ("timeout_return", re.compile(r"^()The (RED|BLUE) flag has returned!$")),
    ("carrier_frag", re.compile(r"^(\S+) fragged (RED|BLUE)'s flag carrier!$")),
]
DUMP = re.compile(r"^CTF_DUMP (\d+)$")
CS_LINE = re.compile(r"^\s*(\d+): (.*)$")


def parse_console(log: str) -> tuple[list[list], list[dict]]:
    """(events, dumps). events: [dump_index, kind, player, flag] in console
    order, dump_index = number of configstring dumps printed before it.
    dumps: {"n", "scores1", "scores2", "flags"} from CL_Configstrings_f.
    Stops at HARNESS_MATCH_DONE so frames executed during browser teardown
    cannot leak extra dumps or announcements past the ledger end."""
    events: list[list] = []
    dumps: list[dict] = []
    cur = None
    for raw in log.splitlines():
        line = COLOR.sub("", raw).strip()
        if line.startswith("HARNESS_MATCH_DONE"):
            break
        m = DUMP.match(line)
        if m:
            cur = {"n": int(m.group(1))}
            continue
        if line == "CTF_DUMP_END":
            if cur is not None:
                dumps.append(cur)
            cur = None
            continue
        if cur is not None:
            m = CS_LINE.match(raw)
            if m and int(m.group(1)) in (CS_SCORES1, CS_SCORES2, CS_FLAGSTATUS):
                key = {CS_SCORES1: "scores1", CS_SCORES2: "scores2",
                       CS_FLAGSTATUS: "flags"}[int(m.group(1))]
                cur[key] = m.group(2).strip()
            continue
        for kind, pat in EVENT_PATTERNS:
            m = pat.match(line)
            if m:
                events.append([len(dumps), kind, m.group(1), m.group(2)])
                break
    return events, dumps


# --- Ledger ---------------------------------------------------------------

def parse_events(lines: list[str]):
    events = [json.loads(x) for x in lines]
    return (events, [e for e in events if e["t"] == "tick"],
            [e for e in events if e["t"] == "snap"])


def player_map(snap: dict) -> dict[int, dict]:
    return {p["c"]: p for p in snap["players"]}


def expected_teams(bots=BOTS, local_team: str = "red") -> dict[int, int]:
    code = {"red": TEAM_RED, "blue": TEAM_BLUE}
    return {0: code[local_team], **{i + 1: code[t] for i, (_, _, t) in enumerate(bots)}}


def flag_entities(snap: dict) -> tuple[dict[int, list[dict]], dict[int, list[dict]]]:
    """(bases, dropped) per flag team. A base flag stays at its spawn point
    and is hidden (EF_NODRAW, SVF_NOCLIENT, contents 0) while away; a dropped
    flag is a separate item entity (Team_DroppedFlag)."""
    bases: dict[int, list[dict]] = {TEAM_RED: [], TEAM_BLUE: []}
    dropped: dict[int, list[dict]] = {TEAM_RED: [], TEAM_BLUE: []}
    for e in snap["entities"]:
        if e["eType"] != ET_ITEM or e["model"] not in FLAG_MODEL.values():
            continue
        team = TEAM_RED if e["model"] == FLAG_MODEL[TEAM_RED] else TEAM_BLUE
        at_base = all(abs(a - b) <= 1.0 for a, b in zip(e["origin"], FLAG_BASE[team]))
        (bases if at_base and e["trType"] == 0 and not (e["eFlags"] & 0x20)
         else dropped)[team].append(e)
    return bases, dropped


def base_present(e: dict) -> bool:
    return not (e["eFlags"] & EF_NODRAW) and not (e["svFlags"] & SVF_NOCLIENT) \
        and e["contents"] != 0


# Item indices of team_CTF_redflag / team_CTF_blueflag in the OpenArena 0.8.8
# qagame bg_itemlist, and the ps37ctf2 flag bases (team_CTF_*flag origins
# in the BSP entity lump; oa_ctf2 retired 2026-12-25, hazard-dominated).
FLAG_MODEL = {TEAM_RED: 34, TEAM_BLUE: 35}
FLAG_BASE = {TEAM_RED: (1536.0, -1088.0, 24.0), TEAM_BLUE: (-992.0, 864.0, 24.0)}
CARRIED = {PW_REDFLAG: TEAM_RED, PW_BLUEFLAG: TEAM_BLUE}   # powerup -> flag team
NAME = {TEAM_RED: "RED", TEAM_BLUE: "BLUE"}
OTHER = {TEAM_RED: TEAM_BLUE, TEAM_BLUE: TEAM_RED}


def analyze(lines: list[str], log: str, ticks_expected: int = TICKS,
            teams_expected: dict[int, int] | None = None
            ) -> tuple[dict, list[str], list[tuple[str, str]]]:
    """Assert every observable team/flag/score behavior. Returns
    (facts for the golden, report lines, [(tag, message), ...])."""
    teams_expected = teams_expected or expected_teams()
    events, ticks, snaps = parse_events(lines)
    cevents, dumps = parse_console(log)
    errors: list[tuple[str, str]] = []
    report: list[str] = []
    facts: dict = {}

    bad = [x for x in log.splitlines() if any(p in x for p in BAD_CONSOLE)]
    if bad:
        errors.append(("health", f"console error/disconnect: {bad[0]}"))
    if len(ticks) != ticks_expected:
        errors.append(("tick_count", f"expected {ticks_expected} ticks, got {len(ticks)}"))
    if not snaps:
        errors.append(("teams", "no snapshots"))
        errors.append(("flags_at_base", "no snapshots"))
        errors.append(("scores", "no snapshots"))
        return facts, report, errors

    # 1. Teams: every client on its assigned team from PERS_TEAM once joined
    #    (the local player starts as a spectator until `team red` runs).
    settled = [s for s in snaps if s["tick"] >= 100]
    wrong = []
    for s in settled:
        pm = player_map(s)
        if set(pm) != set(teams_expected):
            wrong.append((s["tick"], "clients", sorted(pm)))
            continue
        for c, team in teams_expected.items():
            if pm[c]["persistant"][PERS_TEAM] != team or pm[c]["state"] != CS_ACTIVE:
                wrong.append((s["tick"], c, pm[c]["persistant"][PERS_TEAM]))
    if wrong or not settled:
        errors.append(("teams", f"PERS_TEAM/clients not as assigned: {wrong[:4]}"))
    facts["teams"] = {str(c): t for c, t in sorted(teams_expected.items())}
    report.append(f"teams from PERS_TEAM: {facts['teams']} "
                  f"in {len(settled)} settled snapshots")

    # 2. Both flags at their bases at the start (entities + CS_FLAGSTATUS).
    bases, dropped = flag_entities(snaps[0])
    for team in (TEAM_RED, TEAM_BLUE):
        if len(bases[team]) != 1 or not base_present(bases[team][0]) or dropped[team]:
            errors.append(("flags_at_base",
                           f"{NAME[team]} flag not at its base at tick {snaps[0]['tick']}: "
                           f"bases={bases[team]}, dropped={dropped[team]}"))
    if not dumps or dumps[0].get("flags") != "00":
        errors.append(("flags_at_base",
                       f"first CS_FLAGSTATUS is {dumps[0].get('flags') if dumps else None}, not '00'"))

    # 3. Carry: PW_REDFLAG only on blue players and vice versa, one carrier
    #    per flag, base flag hidden while carried or dropped, shown otherwise.
    carry_spans: dict[str, list[list[int]]] = {"RED": [], "BLUE": []}
    open_span: dict[int, list[int] | None] = {TEAM_RED: None, TEAM_BLUE: None}
    for s in snaps:
        bases, dropped = flag_entities(s)
        carriers: dict[int, list[int]] = {TEAM_RED: [], TEAM_BLUE: []}
        for p in s["players"]:
            for pw, flag in CARRIED.items():
                if p["powerups"][pw]:
                    carriers[flag].append(p["c"])
                    if p["persistant"][PERS_TEAM] != OTHER[flag]:
                        errors.append(("carry", f"tick {s['tick']}: client {p['c']} "
                                       f"(team {p['persistant'][PERS_TEAM]}) carries "
                                       f"its own {NAME[flag]} flag"))
        for flag in (TEAM_RED, TEAM_BLUE):
            if len(carriers[flag]) > 1:
                errors.append(("carry", f"tick {s['tick']}: {NAME[flag]} flag carried "
                               f"by {carriers[flag]}"))
            if len(bases[flag]) != 1:
                errors.append(("flag_state", f"tick {s['tick']}: {len(bases[flag])} "
                               f"{NAME[flag]} base flags"))
                continue
            away = bool(carriers[flag]) or bool(dropped[flag])
            if away == base_present(bases[flag][0]):
                errors.append(("flag_state", f"tick {s['tick']}: {NAME[flag]} base flag "
                               f"{'shown' if not away else 'hidden'} with carriers="
                               f"{carriers[flag]}, dropped={len(dropped[flag])}"))
            if carriers[flag] and dropped[flag]:
                errors.append(("flag_state", f"tick {s['tick']}: {NAME[flag]} flag both "
                               f"carried and dropped"))
            c = carriers[flag][0] if carriers[flag] else None
            span = open_span[flag]
            if span and span[0] != c:
                carry_spans[NAME[flag]].append(span[:])
                span = None
            if c is not None and span is None:
                span = [c, s["tick"], s["tick"]]
            elif span is not None:
                span[2] = s["tick"]
            open_span[flag] = span
    for flag, span in open_span.items():
        if span:
            carry_spans[NAME[flag]].append(span)
    for name in ("RED", "BLUE"):
        if not carry_spans[name]:
            errors.append(("carry", f"no player ever carried the {name} flag "
                           f"(PW_{name}FLAG)"))
    facts["carry_spans"] = carry_spans
    report.append("carried (client, first, last snap): " + ", ".join(
        f"{k} {v}" for k, v in carry_spans.items()))

    # 4. Captures in the ledger: PERS_CAPTURES of a carrier goes up exactly
    #    when it stops carrying, and the enemy base flag is back.
    captures = []
    prev = None
    for s in snaps:
        if prev:
            pp, pm = player_map(prev), player_map(s)
            for c, p in pm.items():
                if c not in pp:
                    continue
                gain = p["persistant"][PERS_CAPTURES] - pp[c]["persistant"][PERS_CAPTURES]
                if gain == 0:
                    continue
                team = p["persistant"][PERS_TEAM]
                flag = OTHER.get(team)
                pw = PW_REDFLAG if flag == TEAM_RED else PW_BLUEFLAG
                bases, _ = flag_entities(s)
                if gain != 1 or flag is None:
                    errors.append(("capture", f"tick {s['tick']}: client {c} captures +{gain}"))
                elif not pp[c]["powerups"][pw] or p["powerups"][pw]:
                    errors.append(("capture", f"tick {s['tick']}: client {c} scored a "
                                   f"capture without delivering the {NAME[flag]} flag"))
                elif not bases[flag] or not base_present(bases[flag][0]):
                    errors.append(("capture", f"tick {s['tick']}: {NAME[flag]} flag not "
                                   f"back at its base after capture"))
                captures.append([s["tick"], c, NAME[flag]])
        prev = s
    if not captures:
        errors.append(("capture", "no capture in the ledger (PERS_CAPTURES)"))
    facts["captures"] = captures

    # 5. Console announcements: pickups of both flags, captures, returns,
    #    consistent with the ledger.
    kinds = Counter(k for _, k, _, _ in cevents)
    picked = {f for _, k, _, f in cevents if k == "pickup"}
    if picked != {"RED", "BLUE"}:
        errors.append(("events", f"flag pickups announced for {sorted(picked)}, "
                       f"expected RED and BLUE"))
    cons_caps = [(who, f) for _, k, who, f in cevents if k == "capture"]
    if len(cons_caps) != len(captures):
        errors.append(("events", f"{len(cons_caps)} captures announced, "
                       f"{len(captures)} in the ledger"))
    if kinds["return"] + kinds["timeout_return"] == 0:
        errors.append(("events", "no flag return announced"))
    facts["console_events"] = cevents
    report.append(f"console: {dict(kinds)}; captures {cons_caps}")

    # 6. Team scores: CS_SCORES1/2 in every dump equal the captures announced
    #    before it; final PERS_CAPTURES per team equal all captures.
    for d in dumps:
        try:
            s1, s2 = int(d["scores1"]), int(d["scores2"])
        except (KeyError, ValueError):
            errors.append(("scores", f"dump {d['n']}: no CS_SCORES1/2: {d}"))
            continue
        # An event's index counts the dumps printed before it, so the events
        # printed before dump n are those with index <= n.
        before = [f for i, k, _, f in cevents if k == "capture" and i <= d["n"]]
        want1, want2 = before.count("BLUE"), before.count("RED")
        if (s1, s2) != (want1, want2):
            errors.append(("scores", f"dump {d['n']}: CS_SCORES1/2 = {s1}/{s2}, "
                           f"captures announced before it = {want1}/{want2}"))
    final = player_map(snaps[-1])
    team_caps = {t: sum(p["persistant"][PERS_CAPTURES] for p in final.values()
                        if p["persistant"][PERS_TEAM] == t) for t in (TEAM_RED, TEAM_BLUE)}
    red_caps = sum(1 for _, f in cons_caps if f == "BLUE")
    blue_caps = sum(1 for _, f in cons_caps if f == "RED")
    if (team_caps[TEAM_RED], team_caps[TEAM_BLUE]) != (red_caps, blue_caps):
        errors.append(("scores", f"final PERS_CAPTURES red/blue = {team_caps[TEAM_RED]}/"
                       f"{team_caps[TEAM_BLUE]}, captures announced {red_caps}/{blue_caps}"))
    if len(dumps) < ticks_expected // DUMP_EVERY - 1:
        errors.append(("scores", f"only {len(dumps)} configstring dumps"))
    statuses = sorted({d.get("flags", "?") for d in dumps})
    if any(len(x) != 2 or set(x) - set("012") for x in statuses):
        errors.append(("flags_at_base", f"malformed CS_FLAGSTATUS values {statuses}"))
    facts["dumps"] = [[d["n"], d.get("scores1"), d.get("scores2"), d.get("flags")]
                      for d in dumps]
    report.append(f"captures in ledger (snap, client, flag): {captures}; final "
                  f"team captures red/blue {team_caps[TEAM_RED]}/{team_caps[TEAM_BLUE]}; "
                  f"CS_SCORES1/2 at last dump {dumps[-1].get('scores1') if dumps else None}/"
                  f"{dumps[-1].get('scores2') if dumps else None}; "
                  f"CS_FLAGSTATUS values {statuses}")

    # 7. Combat and the local player.
    deaths = sum(p["persistant"][PERS_KILLED] for p in final.values())
    if deaths < 3:
        errors.append(("combat", f"only {deaths} deaths"))
    last_cmd = {}
    cur = 0
    for e in events:
        if e["t"] == "tick":
            cur = e["tick"]
        elif e["t"] == "cmd":
            last_cmd[e["c"]] = cur
    if last_cmd.get(0, 0) < ticks_expected - 5:
        errors.append(("health", f"local player stopped usercmds at {last_cmd.get(0)}"))
    report.append(f"deaths {deaths}; local player team "
                  f"{final.get(0, {}).get('persistant', [0] * 4)[PERS_TEAM]}")
    return facts, report, errors


# --- Golden ----------------------------------------------------------------

def milestone_snapshot(snap: dict, counts: Counter) -> dict:
    bases, dropped = flag_entities(snap)
    return {
        "tick": snap["tick"],
        "time": snap["time"],
        "entities": dict(sorted(Counter(
            str(x["eType"]) if x["eType"] < 13 else "event"
            for x in snap["entities"]).items())),
        "events": {k: counts[k] for k in sorted(counts)
                   if k in ("goal long", "goal nearby", "cmd")},
        "flags": {NAME[t]: {"base": base_present(bases[t][0]) if bases[t] else None,
                            "dropped": [x["origin"] for x in dropped[t]]}
                  for t in (TEAM_RED, TEAM_BLUE)},
        "players": [{k: p[k] for k in (
            "c", "bot", "state", "pmType", "origin", "velocity", "weapon",
            "stats", "persistant", "ammo", "powerups")} for p in snap["players"]],
    }


GOLDEN_TICKS = {300, 760, 900, 1300, 1660, 2000, 2380, 2500, 2700, TICKS}


def golden_payload(lines: list[str], facts: dict) -> dict:
    out, counts = [], Counter()
    for line in lines:
        e = json.loads(line)
        counts["goal " + e["kind"] if e["t"] == "goal" else e["t"]] += 1
        if e["t"] == "snap" and e["tick"] in GOLDEN_TICKS:
            out.append(milestone_snapshot(e, counts))
    return {"scenario": "ctf", "map": MAP, "gametype": 4,
            "bots": [list(b) for b in BOTS], "seed": SEED, "ticks": TICKS,
            "facts": facts, "milestones": out}


def write_golden(path: Path, payload: dict):
    data = dict(payload)
    rows = ",\n".join(json.dumps(m) for m in data.pop("milestones"))
    path.write_text(json.dumps(data)[:-1] + f', "milestones": [\n{rows}\n]}}\n')
    print(f"wrote {path}")


GOLDEN = HERE / "golden-ctf.json"


def golden_diff(payload: dict) -> str:
    return bm.semantic_difference(json.loads(GOLDEN.read_text()),
                                  json.loads(json.dumps(payload)))


# --- Negative tests --------------------------------------------------------

def mutate_lines(lines: list[str], fn) -> list[str]:
    out = []
    for line in lines:
        e = json.loads(line)
        fn(e)
        out.append(json.dumps(e, separators=(",", ":")))
    return out


def check_engine_fault(fault: str, fault_tick: int, good: list[str],
                       bad: list[str]) -> str:
    """Equal before fault_tick, different from it on, with a consequence in
    tick.players on a later tick."""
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
    print(f"  engine fault {fault}: noticed at tick {first} (injected at "
          f"{fault_tick}), {len(diffs)} ticks differ, {len(later)} fields")
    return ""


def negative_tests(dist: Path, out: Path, args, lines: list[str], log: str,
                   facts: dict) -> list[str]:
    errors: list[str] = []

    def expect(what: str, problem: str):
        print(f"  {what}: {'MISSED (' + problem + ')' if problem else 'caught'}")
        if problem:
            errors.append(f"negative test, {what}: {problem}")

    def expect_tags(what: str, tagged: list[tuple[str, str]], want: set[str]):
        tags = {t for t, _ in tagged}
        missing = want - tags
        expect(what, f"expected tags {sorted(want)}, got {sorted(tags)}" if missing else "")

    first_cap_tick, _, first_flag = (facts["captures"][0] if facts["captures"]
                                     else (1660, None, "RED"))
    captured = TEAM_RED if first_flag == "RED" else TEAM_BLUE
    # The team whose flag was taken does not score: CS_SCORES1 is
    # red's, CS_SCORES2 blue's.
    scorer_cs = CS_SCORES2 if captured == TEAM_RED else CS_SCORES1

    # Real engine runs.
    # 1. sv_harness.c `entity` fault while a flag is carried, before the capture.
    fault_tick = first_cap_tick - 200
    bad, _ = play("fault-entity", dist, out, args, ctf_cfg(fault_tick + 160),
                  ticks=fault_tick + 160, fault="entity", fault_tick=fault_tick)
    expect("engine fault entity before the capture",
           check_engine_fault("entity", fault_tick, lines, bad))

    # 2. Same script with CTF rules switched off (g_gametype 0): no teams, no
    #    flags, no team scores. Stands in for a game host that ignores team play.
    ffa_ticks = 400
    ffa_lines, ffa_log = play("fault-ffa", dist, out, args,
                              ctf_cfg(ffa_ticks, gametype=0), ticks=ffa_ticks)
    _, _, tagged = analyze(ffa_lines, ffa_log, ticks_expected=ffa_ticks)
    expect_tags("real run without CTF rules (g_gametype 0)", tagged,
                {"teams", "flags_at_base"})

    # Targeted faults on the good ledger / console.
    def run(fn=None, new_log=None):
        ls = mutate_lines(lines, fn) if fn else lines
        return analyze(ls, log if new_log is None else new_log)[2]

    # 3. Client 2 (Beret, blue) reported on red.
    def swap_team(e):
        if e["t"] == "snap" and e["tick"] >= 100:
            for p in e["players"]:
                if p["c"] == 2:
                    p["persistant"][PERS_TEAM] = TEAM_RED
    expect_tags("client on the wrong team", run(swap_team), {"teams"})

    # 4. Flag powerups never set on carriers.
    def no_powerups(e):
        if e["t"] == "snap":
            for p in e["players"]:
                p["powerups"][PW_REDFLAG] = p["powerups"][PW_BLUEFLAG] = 0
    expect_tags("carried flag powerups dropped", run(no_powerups), {"carry", "flag_state"})

    # 5. A red player carrying its own (red) flag.
    def own_flag(e):
        if e["t"] == "snap":
            for p in e["players"]:
                if p["powerups"][PW_REDFLAG]:
                    p["powerups"][PW_BLUEFLAG] = p["powerups"][PW_REDFLAG]
                    p["powerups"][PW_REDFLAG] = 0
    expect_tags("flag carried by its own team", run(own_flag), {"carry"})

    # 6. Base flag still shown while carried.
    def base_shown(e):
        if e["t"] == "snap":
            for x in e["entities"]:
                if x["eType"] == ET_ITEM and x["model"] in FLAG_MODEL.values():
                    x["eFlags"] &= ~EF_NODRAW
                    x["svFlags"] &= ~SVF_NOCLIENT
                    x["contents"] = x["contents"] or 1073741824
    expect_tags("base flag not hidden while away", run(base_shown), {"flag_state"})

    # 7. Flag never returns to its base after the first capture.
    def never_back(e):
        if e["t"] == "snap" and e["tick"] >= first_cap_tick:
            bases, _ = flag_entities(e)
            for x in bases[captured]:
                x["eFlags"] |= EF_NODRAW
                x["svFlags"] |= SVF_NOCLIENT
                x["contents"] = 0
    expect_tags("flag never back at its base", run(never_back), {"flag_state", "capture"})

    # 8. Capture not credited (PERS_CAPTURES stays 0).
    def no_credit(e):
        if e["t"] == "snap":
            for p in e["players"]:
                p["persistant"][PERS_CAPTURES] = 0
    expect_tags("capture not credited to the capturer", run(no_credit),
                {"capture", "events", "scores"})

    # 9. Team score configstring not updated after a capture.
    stale = re.sub(rf"(?m)^(\s*{scorer_cs}: )\d+$", r"\g<1>0", log)
    expect_tags("scoring team's score not updated", run(new_log=stale), {"scores"})

    # 10. Capture announcement missing / returns missing.
    no_cap = "\n".join(x for x in log.splitlines() if "captured the" not in x)
    expect_tags("capture announcement missing", run(new_log=no_cap), {"events", "scores"})
    no_ret = "\n".join(x for x in log.splitlines()
                       if "returned the" not in x and "has returned" not in x)
    expect_tags("flag returns missing", run(new_log=no_ret), {"events"})

    # 11. Flags not at base at the start.
    no_start = log.replace("  23: 00", "  23: 11", 1)
    expect_tags("flags not at base at the start", run(new_log=no_start), {"flags_at_base"})

    # 12. Nondeterministic segment + tolerance boundary.
    def tamper(delta: float) -> list[str]:
        out_lines = list(lines)
        for i, line in enumerate(out_lines):
            e = json.loads(line)
            if e["t"] == "snap" and e["tick"] == 2000:
                bot = next(p for p in e["players"] if p["bot"])
                bot["origin"][0] = round(bot["origin"][0] + delta, 6)
                out_lines[i] = json.dumps(e, separators=(",", ":"))
                return out_lines
        raise SystemExit("tamper: snap 2000 not found")

    for delta, must_fail in ((0.01, True), (0.0001, False)):
        t = tamper(delta)
        byte_diff = bool(bm.first_difference(lines, t))
        sem_diff = bool(golden_diff(golden_payload(t, facts)))
        problem = ("byte compare missed it" if not byte_diff else
                   f"golden {'missed' if must_fail else 'rejected'} delta={delta}"
                   if sem_diff != must_fail else "")
        expect(f"nondeterministic segment (delta={delta})", problem)

    # 13. Stubbed compare: empty golden milestones, empty ledger.
    stub = dict(json.loads(GOLDEN.read_text()), milestones=[])
    expect("stubbed empty golden rejected",
           "" if bm.semantic_difference(stub, json.loads(json.dumps(
               golden_payload(lines, facts)))) else "stub golden matched")
    _, _, stub_tagged = analyze([], "")
    expect("empty stub ledger rejected",
           "" if len({t for t, _ in stub_tagged}) >= 3 else f"too few errors: {stub_tagged}")
    return errors


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawTextHelpFormatter)
    ap.add_argument("--dist", default=str(bm.ROOT / "dist-debug"))
    ap.add_argument("--baseline-dist")
    ap.add_argument("--out", default=str(bm.ROOT / "harness/out/ctf-match"))
    ap.add_argument("--timeout", type=int, default=600)
    ap.add_argument("--single-run", action="store_true",
                    help="per-attempt gate mode: skip the determinism re-run (the sweep runs it)")
    ap.add_argument("--negative-test", action="store_true")
    ap.add_argument("--write-golden", action="store_true")
    ap.add_argument("--golden-dir", type=Path, default=HERE,
                    help="directory holding the golden file(s) "
                         "(default: this check's own directory; the "
                         "corpus passes its t0 golden dir)")
    ap.add_argument("--explore", action="store_true")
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
    global GOLDEN
    GOLDEN = args.golden_dir.resolve() / "golden-ctf.json"
    if args.write_golden:
        GOLDEN.parent.mkdir(parents=True, exist_ok=True)
    errors: list[str] = []
    cfg = ctf_cfg()

    first, log = play("ctf-run1", dist, out, args, cfg)
    if not args.explore and not args.single_run:
        second, log2 = play("ctf-run2", dist, out, args, cfg)
        diff = bm.first_difference(first, second)
        print("ctf: same seed twice:", "DIFFERENT" if diff else "identical")
        if diff:
            errors.append(f"ctf: not deterministic: {diff}")
        if parse_console(log) != parse_console(log2):
            print("ctf: console events/dumps twice: DIFFERENT")
            errors.append("ctf: console events/dumps differ between runs")

    facts, report, tagged = analyze(first, log)
    print("\n".join("  " + r for r in report))
    errors += [f"ctf [{t}]: {m}" for t, m in tagged]

    payload = golden_payload(first, facts)
    if args.write_golden:
        if errors:
            print("not writing golden due to errors")
        else:
            write_golden(GOLDEN, payload)
    elif not args.explore:
        if not GOLDEN.is_file():
            errors.append("missing golden-ctf.json (run with --write-golden)")
        else:
            diff = golden_diff(payload)
            print("ctf: golden match:", f"DIFFERENT {diff}" if diff else "same")
            if diff:
                errors.append(f"ctf: not the golden match: {diff}")

    if args.baseline_dist:
        base, base_log = play("ctf-baseline", Path(args.baseline_dist).resolve(), out, args, cfg)
        diff = bm.first_difference(base, first)
        print("ctf: baseline build:", "DIFFERENT" if diff else "identical")
        if diff:
            errors.append(f"ctf: differs from baseline build: {diff}")
        if parse_console(base_log) != parse_console(log):
            errors.append("ctf: console events/dumps differ from baseline build")

    if args.negative_test:
        print("negative test:", flush=True)
        errors += negative_tests(dist, out, args, first, log, facts)

    for e in errors:
        print("FAIL:", e, file=sys.stderr)
    print(f"CTF MATCH CHECK ({time.time() - started:.1f}s):",
          "FAIL" if errors else "PASS")
    return 1 if errors else 0


if __name__ == "__main__":
    raise SystemExit(main())
