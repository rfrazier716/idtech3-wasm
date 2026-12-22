#!/usr/bin/env python3
"""Corpus sessions: one boot of the product per session, several channels.

  session.py record --session demo --dist REFERENCE_DIST --out GOLDEN_DIR
  session.py run    --session demo --dist CANDIDATE_DIST --golden GOLDEN_DIR --out OUT

`record` is run once per corpus version on the frozen all-C reference
(by `python3 -m loop corpus record`, or by the gate when the cache is
empty; the result must match goldens.lock). `run` records the candidate
and compares it with the golden. Exit 0 = equivalent.

Thin drivers on the existing scenario code, not rewrites: S1 on
harness/smoke.py + harness/playback.py, S2-S8 on the deterministic
checks under harness/checks/ (their scenario, coverage assertions and
comparison rules are theirs). A check that owns a golden payload takes
--golden-dir: record runs it with --write-golden into the golden dir,
run compares against that dir instead of the check's own committed
golden. Checks without a golden payload (network-schedule,
qvm-opcodes, virtual-clock) write/compare a summary json there.

Record leaves ONLY golden artifacts in --out (check scratch goes to
out/_run and is removed), so loop/corpus.py can fingerprint the whole
tree. Run leaves candidate artifacts under --out/<step>/.
"""
import argparse
import json
import shutil
import subprocess
import sys
import tomllib
from collections import Counter
from pathlib import Path

HERE = Path(__file__).resolve().parent
HARNESS = HERE.parent
CHECKS = HARNESS / "checks"
if not CHECKS.is_dir():  # pre-rename trusted checkout
    CHECKS = HARNESS / "oracles"

# session -> [(check dir, extra args, golden files it must produce,
#              single-run)] for the golden-payload/summary checks.
# S2's qvm-traps game transcript is a separate step (below): it has no
# --golden-dir mode, its summary is extracted here.
CHECK_STEPS = {
    "ffa": [("bot-match", [], ["golden.json"], True)],
    "ffa-shouse": [("bot-match-maps", ["--only", "shouse"],
                    ["golden-shouse.json"], True)],
    "ctf": [("ctf-match", [], ["golden-ctf.json"], True)],
    "lifecycle": [("server-lifecycle", [],
                   ["golden-lifecycle.json", "golden-tick30.json"], True)],
    "netsched": [("network-schedule", [],
                  ["network-schedule-summary.json"], True)],
    "scenes": [("renderer-scenes", [], ["golden.json"], True)],
    "synthvm": [("qvm-opcodes", [], ["qvm-opcodes-summary.json"], False),
                ("virtual-clock", [], ["virtual-clock-summary.json"],
                 False)],
}
TRAPS_REPORT = "qvm-traps-game-report.json"
TRAPS_SUMMARY = "qvm-traps-game-summary.json"


def load_corpus() -> dict:
    return tomllib.loads((HERE / "corpus.toml").read_text())


def _call(script: Path, *args) -> int:
    cmd = [sys.executable, str(script), *map(str, args)]
    print("$", " ".join(cmd[1:]), flush=True)
    return subprocess.call(cmd)


def _check_step(check: str, extra: list, dist: Path, scratch: Path,
                golden_dir: Path, single_run: bool, record: bool) -> int:
    scratch.mkdir(parents=True, exist_ok=True)
    args = ["--dist", dist, "--out", scratch, "--golden-dir", golden_dir]
    if record:
        args.append("--write-golden")
    if single_run:
        args.append("--single-run")
    return _call(CHECKS / check / "check.py", *(args + extra))


def traps_summary(transcript: Path) -> dict:
    """Trap/export counts of a qvm-traps game transcript.

    Counts only, no hashes or bytes: whether a Rust build reproduces
    the reference transcript byte for byte is not assumed (the sweep's
    --repeat 2 still proves determinism on one build). Names come from
    the trap signature table next to record.py.
    """
    table = json.loads((CHECKS / "qvm-traps" /
                        "trap_signatures.json").read_text())
    mod = table["modules"]["game"]
    trap_name = {t["id"]: t["name"] for t in mod["traps"]}
    export_name = {e["id"]: e["name"] for e in mod["exports"]}
    events, traps, exports = Counter(), Counter(), Counter()
    trap_writes = host_writes = lines = 0
    for line in transcript.read_text().splitlines():
        if not line.strip():
            continue
        lines += 1
        ev = json.loads(line)
        events[ev["t"]] += 1
        if ev["t"] == "enter":
            exports[export_name.get(ev["call"], str(ev["call"]))] += 1
        elif ev["t"] in ("trap", "trap_call"):
            traps[trap_name.get(ev["id"], str(ev["id"]))] += 1
            trap_writes += len(ev.get("w", []))
        elif ev["t"] == "trap_ret":
            trap_writes += len(ev.get("w", []))
        elif ev["t"] == "host_write":
            host_writes += len(ev.get("w", []))
    return {"scenario": "game", "lines": lines,
            "events": dict(sorted(events.items())),
            "traps": dict(sorted(traps.items())),
            "exports": dict(sorted(exports.items())),
            "trap_write_spans": trap_writes,
            "host_write_spans": host_writes,
            "unpredicted": events.get("unpredicted", 0)}


def _traps_step(dist: Path, scratch: Path) -> int:
    """qvm-traps game scenario; record.py's exit code carries its
    coverage assertions (exports seen, host writes, reentrant traps,
    no unpredicted writes)."""
    scratch.mkdir(parents=True, exist_ok=True)
    return _call(CHECKS / "qvm-traps" / "record.py",
                 "--scenario", "game", "--debug",
                 "--dist", dist, "--out", scratch)


def record_demo(spec: dict, dist: Path, out: Path) -> int:
    return _call(HARNESS / "playback.py", "record", "--demo", spec["demo"],
                 "--seed", spec["seed"], "--samples", spec["samples"],
                 "--dist", dist, "--out", out)


def record_session(session: str, spec: dict, dist: Path, out: Path) -> int:
    if session == "demo":
        return record_demo(spec, dist, out)
    out.mkdir(parents=True, exist_ok=True)
    scratch_root = out / "_run"
    code = 0
    try:
        for check, extra, goldens, single in CHECK_STEPS[session]:
            code = _check_step(check, extra, dist, scratch_root / check,
                               out, single, record=True)
            if code != 0:
                print(f"{session}: recording {check} FAIL")
                return code
            missing = [g for g in goldens if not (out / g).is_file()]
            if missing:
                # Some checks skip writing on coverage errors without
                # failing themselves; a golden dir missing files must
                # never be locked.
                print(f"{session}: {check} wrote no {missing}",
                      file=sys.stderr)
                return 1
        if session == "ffa":
            scratch = scratch_root / "qvm-traps-game"
            code = _traps_step(dist, scratch)
            if code != 0:
                print("ffa: recording qvm-traps game FAIL")
                return code
            shutil.copy2(scratch / "report.json", out / TRAPS_REPORT)
            (out / TRAPS_SUMMARY).write_text(
                json.dumps(traps_summary(scratch / "game.jsonl"),
                           indent=2, sort_keys=True) + "\n")
        return 0
    finally:
        if code != 0:
            for log in sorted(scratch_root.rglob("*.log")):
                tail = log.read_text(errors="replace").splitlines()[-15:]
                print(f"--- tail of {log.relative_to(out)} ---\n"
                      + "\n".join(tail))
        shutil.rmtree(scratch_root, ignore_errors=True)


def run_session(session: str, spec: dict, dist: Path, golden: Path,
                out: Path) -> int:
    if session == "demo":
        if not (golden / "ledger.jsonl").is_file():
            print(f"no golden ledger in {golden}", file=sys.stderr)
            return 2
        if spec.get("menu_boot"):
            code = _call(HARNESS / "smoke.py", "--dist", dist)
            if code != 0:
                print("S1 menu boot: FAIL")
                return code
            print("S1 menu boot: pass")
        code = record_demo(spec, dist, out / "candidate")
        if code != 0:
            print("S1 demo record: FAIL")
            return code
        code = _call(HARNESS / "playback.py", "compare-ledgers", golden,
                     out / "candidate")
        print(f"S1 demo vs locked golden: {'pass' if code == 0 else 'FAIL'}")
        return code

    out.mkdir(parents=True, exist_ok=True)
    for check, extra, goldens, single in CHECK_STEPS[session]:
        missing = [g for g in goldens if not (golden / g).is_file()]
        if missing:
            print(f"no golden {missing} in {golden}", file=sys.stderr)
            return 2
        code = _check_step(check, extra, dist, out / check, golden,
                           single, record=False)
        print(f"{session} {check} vs locked golden: "
              f"{'pass' if code == 0 else 'FAIL'}")
        if code != 0:
            return code
    if session == "ffa":
        if not (golden / TRAPS_SUMMARY).is_file():
            print(f"no golden {TRAPS_SUMMARY} in {golden}", file=sys.stderr)
            return 2
        scratch = out / "qvm-traps-game"
        code = _traps_step(dist, scratch)
        if code != 0:
            print("ffa qvm-traps game: FAIL")
            return code
        got = traps_summary(scratch / "game.jsonl")
        (out / TRAPS_SUMMARY).write_text(
            json.dumps(got, indent=2, sort_keys=True) + "\n")
        want = json.loads((golden / TRAPS_SUMMARY).read_text())
        if got != want:
            for key in sorted(set(got) | set(want)):
                if got.get(key) != want.get(key):
                    print(f"ffa qvm-traps game summary differs in {key}: "
                          f"golden {want.get(key)} != candidate "
                          f"{got.get(key)}")
            print("ffa qvm-traps game vs locked golden: FAIL")
            return 1
        print("ffa qvm-traps game vs locked golden: pass")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawTextHelpFormatter)
    ap.add_argument("mode", choices=("record", "run"))
    ap.add_argument("--session", required=True)
    ap.add_argument("--dist", type=Path, required=True)
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--golden", type=Path)
    args = ap.parse_args()
    spec = load_corpus()["sessions"].get(args.session)
    if spec is None:
        print(f"no session {args.session!r} in corpus.toml", file=sys.stderr)
        return 2
    if args.session != "demo" and args.session not in CHECK_STEPS:
        print(f"session {args.session!r} has no driver yet", file=sys.stderr)
        return 2

    if args.mode == "record":
        return record_session(args.session, spec, args.dist, args.out)
    if args.golden is None:
        print("run needs --golden", file=sys.stderr)
        return 2
    return run_session(args.session, spec, args.dist, args.golden,
                       args.out)


if __name__ == "__main__":
    raise SystemExit(main())
