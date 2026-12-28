#!/usr/bin/env python3
"""Record and verify Phase 2.3 QVM trap transcripts for game, cgame, and ui.

Runs headless Firefox + llvmpipe (via harness/smoke.py's run_engine) against
dist/ (using the minimal harness pack dist/baseoa/harness.pk3 by default).

Scenarios:
  game   - live local server on map aggressor with bots Angelyss + Beret
           (exercises server host, qagame.qvm, entity linking, G_LOCATE_GAME_DATA,
            between-call C server entity/client writes, botlib, and reentrant
            BOTLIB_USER_COMMAND -> GAME_CLIENT_THINK).
  cgame  - seeded demo088-test1 playback (exercises cgame.qvm, CG_INIT,
           reentrant CG_UPDATESCREEN, renderer/sound/collision/snapshot traps).
  ui     - scripted menu navigation (exercises ui.qvm, UI_INIT, UI_REFRESH,
           scripted UI_KEY_EVENT navigation across submenus, cvars, 2D drawing).

Usage:
  .venv/bin/python harness/checks/qvm-traps/record.py --all --debug --repeat 2
  .venv/bin/python harness/checks/qvm-traps/record.py --scenario game --debug
  .venv/bin/python harness/checks/qvm-traps/record.py --negative-test
"""
import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
from collections import Counter
from pathlib import Path
from types import SimpleNamespace

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
sys.path.insert(0, str(ROOT / "harness"))

import smoke  # noqa: E402

TABLE_PATH = HERE / "trap_signatures.json"
DEFAULT_OUT = ROOT / "harness" / "out" / "transcripts"

RENDER_CMDS = [
    "+set r_mode -1",
    "+set r_customwidth 800",
    "+set r_customheight 600",
    "+set r_postProcess 0",
    "+set r_hdr 0",
    "+set r_normalMapping 0",
    "+set r_specularMapping 0",
    "+set r_deluxeMapping 0",
    "+set r_shadows 0",
    "+set r_picmip 2",
]


# ui scenario input: real key presses on the game canvas,
# each followed by the frames to run before the next.
# Down, Down, Enter opens a submenu; Down, Escape backs out;
# Up, Enter opens a second submenu; Escape backs out.
UI_KEYS = [
    ("ArrowDown", 3), ("ArrowDown", 3), ("Enter", 5),
    ("ArrowDown", 3), ("Escape", 5), ("ArrowUp", 3),
    ("Enter", 5), ("Escape", 5),
]
# Each press is a keydown and a keyup, each one UI_KEY_EVENT.
UI_KEY_EVENTS = 2 * len(UI_KEYS)


def drive_ui(page) -> None:
    """Menu session with real browser input under manual
    stepping: wait for the menu, settle five frames, press
    the keys, then flush the transcript and step until it is
    written."""
    page.step_until(lambda p, _c: p["menu"], limit=600)
    page.step(5)
    for key, frames in UI_KEYS:
        page.press(key)
        page.step(frames)
    page.exec("harness_transcript_flush")
    page.step_until(
        lambda _p, c: any("HARNESS_TRANSCRIPT_DONE " in l for l in c),
        limit=60)


def scenario_cmds(scenario: str, seed: int, debug: bool,
                  fault_trap: int = -1):
    """Return (memfs_path, engine_cmds, drive) for the given
    scenario; drive is None for console-scripted scenarios."""
    base = list(RENDER_CMDS) + [
        "+set fixedtime 50",
        f"+set harness_seed {seed}",
        f"+set harness_transcript_debug {1 if debug else 0}",
        "+set harness_transcript_vclock 50",
    ]
    if fault_trap >= 0:
        base.append(f"+set harness_transcript_fault_trap {fault_trap}")

    if scenario == "ui":
        memfs = "/transcript-ui.jsonl"
        cmds = base + [
            "+set harness_transcript ui",
            f"+set harness_transcript_out {memfs}",
        ]
        return memfs, cmds, drive_ui

    if scenario == "cgame":
        memfs = "/transcript-cgame.jsonl"
        cmds = base + [
            "+set timedemo 1",
            "+set harness_transcript cgame",
            f"+set harness_transcript_out {memfs}",
            "+demo demo088-test1; wait 35; harness_transcript_flush",
        ]
        return memfs, cmds, None

    if scenario == "game":
        memfs = "/transcript-game.jsonl"
        script = "; ".join([
            "map aggressor",
            "wait 6",
            "addbot Angelyss 2",
            "wait 3",
            "addbot Beret 2",
            "wait 10",
            "map_restart 0",
            "wait 15",
            "harness_transcript_flush",
        ])
        cmds = base + [
            "+set harness_transcript qagame",
            f"+set harness_transcript_out {memfs}",
            "+set sv_pure 0",
            "+set g_gametype 0",
            "+set bot_enable 1",
            "+set g_doWarmup 0",
            "+set fraglimit 0",
            "+set timelimit 0",
            "+set sv_maxclients 8",
            f"+{script}",
        ]
        return memfs, cmds, None

    raise ValueError(f"unknown scenario: {scenario}")


def record_one(scenario: str, dist: Path, seed: int, debug: bool,
               timeout: int, full: bool = False,
               fault_trap: int = -1) -> tuple[bytes, list[str], dict]:
    memfs_path, cmds, drive = scenario_cmds(scenario, seed, debug, fault_trap)
    args = SimpleNamespace(browser="firefox", full=full, timeout=timeout)
    memfs_out: dict[str, bytes] = {memfs_path: b""}

    def stop_when(console, _names):
        return any("HARNESS_TRANSCRIPT_DONE " in l for l in console)

    console, _shots = smoke.run_engine(
        args, cmds, dist, stop_when=stop_when, memfs_out=memfs_out,
        drive=drive,
    )
    raw = memfs_out.get(memfs_path, b"")
    done_lines = [l for l in console if "HARNESS_TRANSCRIPT_DONE " in l]
    meta: dict = {}
    if done_lines:
        for m in re.finditer(r"(\w+)=([^\s]+)", done_lines[-1]):
            k, v = m.group(1), m.group(2)
            meta[k] = int(v) if v.isdigit() else v
    return raw, console, meta


def inspect_transcript(scenario: str, raw: bytes, table: dict) -> dict:
    """Validate transcript JSONL structure against the trap signature table."""
    mod_key = scenario  # "game", "cgame", "ui"
    mod = table["modules"][mod_key]
    trap_by_id = {t["id"]: t for t in mod["traps"]}
    exp_by_id = {e["id"]: e for e in mod["exports"]}

    counts = Counter()
    trap_ids = Counter()
    export_ids = Counter()
    trap_writes = 0
    host_writes = 0
    unpredicted = []
    summary = None
    lines = raw.decode("utf-8").splitlines()
    for lineno, line in enumerate(lines, 1):
        ev = json.loads(line)
        t = ev["t"]
        counts[t] += 1
        if t == "enter":
            eid = ev["call"]
            export_ids[eid] += 1
            if eid in exp_by_id:
                expected_n = len(exp_by_id[eid]["args"])
                if len(ev["args"]) != expected_n:
                    raise AssertionError(
                        f"{scenario}:{lineno}: export {eid} args len {len(ev['args'])} != {expected_n}"
                    )
        elif t in ("trap", "trap_call"):
            tid = ev["id"]
            trap_ids[tid] += 1
            if tid not in trap_by_id:
                raise AssertionError(f"{scenario}:{lineno}: unknown trap id {tid}")
            expected_n = len(trap_by_id[tid]["args"])
            if len(ev["args"]) != expected_n:
                raise AssertionError(
                    f"{scenario}:{lineno}: trap {tid} args len {len(ev['args'])} != {expected_n}"
                )
            for off, hx in ev.get("w", []):
                if not isinstance(off, int) or len(hx) % 2 != 0:
                    raise AssertionError(f"{scenario}:{lineno}: bad write span")
                trap_writes += 1
        elif t == "trap_ret":
            for off, hx in ev.get("w", []):
                if not isinstance(off, int) or len(hx) % 2 != 0:
                    raise AssertionError(f"{scenario}:{lineno}: bad write span")
                trap_writes += 1
        elif t == "host_write":
            for off, hx in ev.get("w", []):
                if not isinstance(off, int) or len(hx) % 2 != 0:
                    raise AssertionError(f"{scenario}:{lineno}: bad host_write span")
                host_writes += 1
        elif t == "unpredicted":
            unpredicted.append(ev)
        elif t == "summary":
            summary = ev

    return {
        "scenario": scenario,
        "bytes": len(raw),
        "sha256": hashlib.sha256(raw).hexdigest(),
        "lines": len(lines),
        "events": dict(counts),
        "unique_traps": len(trap_ids),
        "unique_exports": len(export_ids),
        "top_traps": [
            (tid, trap_by_id[tid]["name"], cnt)
            for tid, cnt in trap_ids.most_common(8)
        ],
        "exports_seen": [
            (eid, exp_by_id[eid]["name"] if eid in exp_by_id else str(eid), cnt)
            for eid, cnt in sorted(export_ids.items())
        ],
        "trap_write_spans": trap_writes,
        "host_write_spans": host_writes,
        "unpredicted": unpredicted,
        "summary": summary,
    }


def first_diff_line(a: bytes, b: bytes) -> str:
    la = a.decode("utf-8", errors="replace").splitlines()
    lb = b.decode("utf-8", errors="replace").splitlines()
    for i, (xa, xb) in enumerate(zip(la, lb), 1):
        if xa != xb:
            return f"line {i}:\n  run1: {xa[:200]}\n  run2: {xb[:200]}"
    if len(la) != len(lb):
        return f"line count differs: run1={len(la)} run2={len(lb)}"
    return "identical"


def run_negative_test(dist: Path, out_dir: Path, seed: int, timeout: int,
                      full: bool) -> bool:
    """Verify debug mode ACTUALLY detects an unpredicted write when a trap's
    predicted write range is deliberately omitted (UI_GETGLCONFIG = 43)."""
    print("\n=== negative-test: fault-inject UI_GETGLCONFIG (trap 43) ===")
    raw, console, meta = record_one(
        "ui", dist, seed, debug=True, timeout=timeout, full=full, fault_trap=43
    )
    (out_dir / "negative-test.log").write_text("\n".join(console))
    unpred_lines = [l for l in console if "HARNESS_TRANSCRIPT_UNPREDICTED" in l]
    caught = any("trap=43(UI_GETGLCONFIG)" in l for l in unpred_lines)
    unpred_count = meta.get("unpredicted", 0)
    print(f"  done meta: {meta}")
    print(f"  unpredicted events caught: {unpred_count} (UI_GETGLCONFIG caught={caught})")
    if unpred_lines:
        print(f"  sample: {unpred_lines[0]}")
    ok = caught and unpred_count > 0 and len(raw) > 0
    print(f"  NEGATIVE TEST: {'PASS' if ok else 'FAIL'}")
    return ok


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--dist", default=str(ROOT / "dist-debug"))
    ap.add_argument("--out", default=str(DEFAULT_OUT))
    ap.add_argument("--scenario", choices=["game", "cgame", "ui"], action="append")
    ap.add_argument("--all", action="store_true", help="run all three QVM scenarios")
    ap.add_argument("--debug", action="store_true",
                    help="enable full guest-memory hashing around every trap")
    ap.add_argument("--repeat", type=int, default=1,
                    help="record N times and assert identical transcripts")
    ap.add_argument("--negative-test", action="store_true",
                    help="verify debug mode catches a deliberately omitted write prediction")
    ap.add_argument("--seed", type=int, default=1337)
    ap.add_argument("--timeout", type=int, default=300)
    ap.add_argument("--full", action="store_true")
    args = ap.parse_args()

    if (not os.environ.get("DISPLAY")
            and not os.environ.get("HARNESS_XVFB")
            and shutil.which("xvfb-run")):
        env = {**os.environ, "HARNESS_XVFB": "1"}
        return subprocess.call(
            ["xvfb-run", "-a", "-s", "-screen 0 1024x768x24",
             sys.executable, str(Path(__file__).resolve())] + sys.argv[1:],
            env=env,
        )

    dist = Path(args.dist)
    out_dir = Path(args.out)
    out_dir.mkdir(parents=True, exist_ok=True)
    table = json.loads(TABLE_PATH.read_text())

    scenarios = args.scenario or (["ui", "cgame", "game"] if args.all else [])
    if not scenarios and not args.negative_test:
        scenarios = ["ui", "cgame", "game"]

    all_ok = True
    reports = {}

    for sc in scenarios:
        print(f"\n=== scenario: {sc} (debug={args.debug}, repeat={args.repeat}) ===")
        runs: list[bytes] = []
        for r in range(1, args.repeat + 1):
            raw, console, meta = record_one(
                sc, dist, args.seed, args.debug, args.timeout, args.full
            )
            (out_dir / f"{sc}-run{r}.log").write_text("\n".join(console))
            if not raw or not meta:
                print(f"  run {r}: FAILED (no transcript or missing DONE sentinel)")
                print("\n".join(console[-20:]))
                all_ok = False
                break
            out_file = out_dir / (f"{sc}.jsonl" if r == 1 else f"{sc}-run{r}.jsonl")
            out_file.write_bytes(raw)
            info = inspect_transcript(sc, raw, table)
            runs.append(raw)
            print(
                f"  run {r}: {info['bytes']:,} bytes, {info['lines']:,} lines, "
                f"enters={info['events'].get('enter', 0)}, "
                f"traps={info['events'].get('trap', 0) + info['events'].get('trap_call', 0)}, "
                f"unique_traps={info['unique_traps']}, "
                f"trap_writes={info['trap_write_spans']}, "
                f"host_writes={info['host_write_spans']}, "
                f"reentrant={info['events'].get('trap_call', 0)}, "
                f"unpredicted={len(info['unpredicted'])}, "
                f"sha256={info['sha256'][:16]}"
            )
            if info["unpredicted"]:
                print(f"  ERROR: {len(info['unpredicted'])} unpredicted writes!")
                for u in info["unpredicted"][:10]:
                    print(f"    {u}")
                all_ok = False
            if r == 1:
                reports[sc] = info
                # Scenario-specific semantic coverage assertions:
                if info["events"].get("enter", 0) == 0 or info["unique_traps"] < 10:
                    print(f"  ERROR: {sc} transcript too sparse")
                    all_ok = False
                if sc == "game":
                    exp_names = {n for _, n, _ in info["exports_seen"]}
                    # Must actually exercise game QVM + bots + between-call writes!
                    for req in ("GAME_INIT", "GAME_RUN_FRAME", "BOTAI_START_FRAME", "GAME_CLIENT_THINK"):
                        if req not in exp_names:
                            print(f"  ERROR: game scenario missed export {req}")
                            all_ok = False
                    if info["host_write_spans"] == 0:
                        print("  ERROR: game scenario recorded 0 between-call C server writes")
                        all_ok = False
                    if info["events"].get("trap_call", 0) == 0:
                        print("  ERROR: game scenario recorded 0 reentrant traps (BOTLIB_USER_COMMAND)")
                        all_ok = False
                if sc == "ui":
                    exp_names = {n for _, n, _ in info["exports_seen"]}
                    for req in ("UI_INIT", "UI_REFRESH", "UI_KEY_EVENT"):
                        if req not in exp_names:
                            print(f"  ERROR: ui scenario missed export {req}")
                            all_ok = False
                    # Every real key transition reaches the UI
                    # guest: a dropped press is a failure.
                    keys = sum(c for _, n, c in info["exports_seen"]
                               if n == "UI_KEY_EVENT")
                    if keys != UI_KEY_EVENTS:
                        print(f"  ERROR: ui scenario saw {keys} "
                              f"UI_KEY_EVENT calls, expected "
                              f"{UI_KEY_EVENTS} (one per key "
                              f"down and up)")
                        all_ok = False
                if sc == "cgame":
                    exp_names = {n for _, n, _ in info["exports_seen"]}
                    for req in ("CG_INIT", "CG_DRAW_ACTIVE_FRAME"):
                        if req not in exp_names:
                            print(f"  ERROR: cgame scenario missed export {req}")
                            all_ok = False

        if len(runs) >= 2:
            for r in range(2, len(runs) + 1):
                if runs[0] != runs[r - 1]:
                    print(f"  DETERMINISM FAIL (run 1 vs run {r}):")
                    print("   ", first_diff_line(runs[0], runs[r - 1]))
                    all_ok = False
                else:
                    print(f"  determinism run 1 == run {r}: IDENTICAL ({len(runs[0]):,} bytes, sha256={hashlib.sha256(runs[0]).hexdigest()[:16]})")

    if args.negative_test:
        if not run_negative_test(dist, out_dir, args.seed, args.timeout, args.full):
            all_ok = False

    (out_dir / "report.json").write_text(json.dumps(reports, indent=2) + "\n")
    print("\nTRANSCRIPT CHECK:", "PASS" if all_ok else "FAIL")
    return 0 if all_ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
