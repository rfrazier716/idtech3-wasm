#!/usr/bin/env python3
"""Live bot matches beyond bot-match: other map, seed and skills. See README.md.

  check.py                      play each match twice, compare, check coverage
                                and compare with golden-<match>.json
  check.py --negative-test      also: faults must each be noticed
  check.py --write-golden       accept the current matches as goldens
  check.py --only NAME          one match (no negative test unless asked)

The match machinery (script, ledger, fault hooks, comparisons) is that of
../bot-match/check.py, loaded from there, so both checks read one ledger the
same way. Only the match parameters differ.
"""
import argparse
import importlib.util
import json
import os
import re
import shutil
import subprocess
import sys
from collections import Counter
from pathlib import Path

HERE = Path(__file__).resolve().parent

_spec = importlib.util.spec_from_file_location(
    "bot_match_check", HERE.parent / "bot-match" / "check.py")
bm = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(bm)

TICKS = 1200          # one minute of play at sv_fps 20
GOLDEN_DIR = HERE     # --golden-dir overrides (corpus t0 goldens)

# name -> (map, seed, bots). Skills 1 and 5 were not in bot-match (2 to 5).
MATCHES = {
    # lava pit, bobbing platforms, jump pads; not the map bot-match plays
    "shouse": ("oa_shouse", 1337,
               [("Kyonshi", 1), ("Grism", 2), ("Major", 4), ("Tanisha", 5)]),
    # bot-match's map and bots, another seed, skills at both ends
    "aggressor-4242": ("aggressor", 4242,
                       [("Angelyss", 1), ("Beret", 5), ("Sarge", 1), ("Penguin", 5)]),
}

# Obituaries the cgame prints (CG_Obituary): "<victim>^7 <message>", with
# " by " or "'s " when another player did it. Chat ("<name>^7: ...") is not
# one.
OBITUARY = re.compile(r"^\S+\^7 (was|ate|almost|does|cratered|sank|melted|"
                      r"suicides|blew|tripped|killed|should|found|saw|tried)")
WORLD = {
    "lava": "does a back flip into the lava",
    "falling": "cratered",
    "trigger_hurt": "was in the wrong place",
    "crushed": "was squished",
    "water": "sank like a rock",
    "slime": "melted",
}


def use(name: str):
    """Point the shared machinery at one match."""
    bm.MAP, _, bm.BOTS = MATCHES[name]
    bm.TICKS = TICKS
    bm.GOLDEN = GOLDEN_DIR / f"golden-{name}.json"


def obituaries(log: str) -> Counter:
    causes = Counter()
    for line in log.splitlines():
        if not OBITUARY.match(line):
            continue
        if " by " in line or "'s " in line:
            causes["frag"] += 1
        else:
            causes[next((c for c, m in WORLD.items() if m in line), "other")] += 1
    return causes


def movers(lines: list[str]) -> tuple[set[int], dict[int, int]]:
    """(mover entities that move, client -> snapshots standing on a mover).
    eType 4 is ET_MOVER; `ground` is the player's groundEntityNum."""
    seen: dict[int, set] = {}
    riders: Counter = Counter()
    for line in lines:
        e = json.loads(line)
        if e["t"] != "snap":
            continue
        ids = set()
        for x in e["entities"]:
            if x["eType"] == 4:
                ids.add(x["id"])
                seen.setdefault(x["id"], set()).add(tuple(x["origin"]))
        for p in e["players"]:
            if p["ground"] in ids:
                riders[p["c"]] += 1
    return {i for i, o in seen.items() if len(o) > 1}, dict(riders)


def map_coverage(name: str, lines: list[str], log: str) -> tuple[list[str], list[str]]:
    report, errors = bm.coverage(lines)
    moving, riders = movers(lines)
    deaths = obituaries(log)
    report += [f"moving movers {sorted(moving)}; snapshots on a mover per "
               f"client {riders}", f"obituaries {dict(deaths)}"]
    if MATCHES[name][0] == "oa_shouse":
        if not moving:
            errors.append("coverage: no moving platform")
        if not deaths["lava"]:
            errors.append("coverage: no death in lava")
        # Only what was seen is claimed: nobody is seen standing on a
        # platform; see README.md and coverage.md.
    if not sum(deaths.values()):
        errors.append("coverage: no obituary printed")
    return report, errors


def check_match(name: str, dist: Path, out: Path, args) -> tuple[list[str], list[str]]:
    """Returns (errors, ledger of the first run)."""
    use(name)
    seed = MATCHES[name][1]
    errors = []
    first = bm.play(f"{name}-run1", dist, out, args, TICKS, seed)
    if not args.single_run:
        second = bm.play(f"{name}-run2", dist, out, args, TICKS, seed)
        diff = bm.first_difference(first, second)
        print(f"{name}: same seed twice:", "DIFFERENT" if diff else "identical")
        if diff:
            errors.append(f"{name}: not deterministic: {diff}")
    report, missing = map_coverage(name, first, (out / f"{name}-run1.log").read_text())
    print("\n".join("  " + r for r in report))
    errors += [f"{name}: {m}" for m in missing]

    result = json.loads(json.dumps(bm.milestones(first, seed)))
    if args.write_golden:
        if errors:
            print("\n".join(errors), f"\nnot writing {bm.GOLDEN.name}")
            return errors, first
        rows = ",\n".join(json.dumps(m) for m in result.pop("milestones"))
        bm.GOLDEN.write_text(json.dumps(result)[:-1]
                             + f', "milestones": [\n{rows}\n]}}\n')
        print(f"wrote {bm.GOLDEN}")
    else:
        diff = bm.semantic_difference(json.loads(bm.GOLDEN.read_text()), result)
        print(f"{name}: golden match:", f"DIFFERENT {diff}" if diff else "same")
        if diff:
            errors.append(f"{name}: not the golden match: {diff}")

    if args.baseline_dist:
        base = bm.play(f"{name}-baseline", Path(args.baseline_dist).resolve(),
                       out, args, TICKS, seed)
        diff = bm.first_difference(base, first)
        print(f"{name}: baseline build:", "DIFFERENT" if diff else "identical")
        if diff:
            errors.append(f"{name}: differs from the baseline build: {diff}")
    return errors, first


def golden_of(name: str) -> list[dict]:
    return json.loads((GOLDEN_DIR / f"golden-{name}.json").read_text())["milestones"]


def negative_tests(dist: Path, out: Path, args, ledgers: dict) -> list[str]:
    """Each fault must be noticed, and for the right reason."""
    errors = []

    def expect(what: str, problem: str):
        print(f"  {what}: {'MISSED' if problem else 'noticed'}")
        if problem:
            errors.append(f"negative test, {what}: {problem}")

    # 1. Engine faults (the hooks of sv_harness.c) on the other map: the first
    #    difference must be at the fault and have a consequence after it.
    use("shouse")
    seed = MATCHES["shouse"][1]
    good = ledgers["shouse"]
    for fault in ("goal", "entity"):
        bad = bm.play(f"shouse-fault-{fault}", dist, out, args, bm.FAULT_TICKS,
                      seed, fault)
        expect(f"engine fault {fault} on oa_shouse", bm.check_fault(fault, good, bad))

    # 2. Another seed is another match: the golden must tell them apart before
    #    the end of the shorter run.
    use("aggressor-4242")
    ticks = 400
    other = bm.play("aggressor-4243", dist, out, args, ticks, seed=4243)
    got = bm.milestones(other, 4243)["milestones"]
    want = [m for m in golden_of("aggressor-4242") if m["tick"] <= ticks]
    diff = bm.semantic_difference(want, json.loads(json.dumps(got)))
    expect("wrong seed (4243 for 4242)", "" if diff else "same milestones")

    # 3. Wrong map: the shouse match against the aggressor golden, milestones
    #    only (the map's name alone must not be what tells them apart).
    use("shouse")
    got = json.loads(json.dumps(bm.milestones(good, seed)))["milestones"]
    diff = bm.semantic_difference(golden_of("aggressor-4242"), got)
    expect("wrong map (oa_shouse for aggressor)", "" if diff else "same milestones")

    # 4. Ledger tampering. One bot origin coordinate in one snapshot moved by
    #    0.01 (over the 0.001 tolerance) must fail both the byte comparison and
    #    the golden; moved by 0.0001 it must fail bytes but pass the golden,
    #    or the tolerance is not what the README says.
    def tampered(delta: float) -> list[str]:
        lines = list(good)
        for i, line in enumerate(lines):
            e = json.loads(line)
            if e["t"] == "snap" and e["tick"] == bm.GOLDEN_EVERY * 3:
                bot = next(p for p in e["players"] if p["bot"])
                bot["origin"][0] = round(bot["origin"][0] + delta, 6)
                lines[i] = json.dumps(e, separators=(",", ":"))
                return lines
        raise SystemExit("tamper: no snapshot at the golden tick")

    golden = json.loads(bm.GOLDEN.read_text())
    for delta, caught in ((0.01, True), (0.0001, False)):
        bad = tampered(delta)
        byte = bool(bm.first_difference(good, bad))
        semantic = bool(bm.semantic_difference(
            golden, json.loads(json.dumps(bm.milestones(bad, seed)))))
        problem = ""
        if not byte:
            problem = "byte comparison did not see it"
        elif semantic != caught:
            problem = (f"golden comparison {'missed' if caught else 'failed on'} "
                       f"a change of {delta}")
        expect(f"ledger tampered by {delta}", problem)

    # 5. A match in which nothing happens: bots frozen at their first place,
    #    and a match cut short, must both fail coverage.
    def frozen() -> list[str]:
        first: dict[int, list] = {}
        lines = []
        for line in good:
            e = json.loads(line)
            if e["t"] == "snap":
                for p in e["players"]:
                    if p["bot"]:
                        p["origin"] = first.setdefault(p["c"], p["origin"])
                line = json.dumps(e, separators=(",", ":"))
            lines.append(line)
        return lines

    _, missing = bm.coverage(frozen())
    expect("frozen bots", "" if any("moves about" in m for m in missing)
           else f"coverage passed: {missing}")
    short = [x for x in good if '"tick":' not in x or json.loads(x).get("tick", 0) <= 40]
    _, missing = map_coverage("shouse", short, "")
    expect("match cut to 2 seconds", "" if any("deaths" in m for m in missing)
           and any("obituary" in m for m in missing)
           else f"coverage passed: {missing}")
    return errors


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawTextHelpFormatter)
    ap.add_argument("--dist", default=str(bm.ROOT / "dist-debug"))
    ap.add_argument("--baseline-dist")
    ap.add_argument("--out", default=str(bm.ROOT / "harness/out/bot-match-maps"))
    ap.add_argument("--timeout", type=int, default=240)
    ap.add_argument("--only", choices=sorted(MATCHES))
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
    global GOLDEN_DIR
    GOLDEN_DIR = args.golden_dir.resolve()
    if args.write_golden:
        GOLDEN_DIR.mkdir(parents=True, exist_ok=True)
    errors, ledgers = [], {}
    for name in [args.only] if args.only else MATCHES:
        errs, ledgers[name] = check_match(name, dist, out, args)
        errors += errs
    if args.negative_test:
        if set(ledgers) != set(MATCHES):
            raise SystemExit("--negative-test needs all matches")
        print("negative test:")
        errors += negative_tests(dist, out, args, ledgers)

    for e in errors:
        print("FAIL:", e, file=sys.stderr)
    print("BOT MATCH MAPS CHECK:", "FAIL" if errors else "PASS")
    return 1 if errors else 0


if __name__ == "__main__":
    raise SystemExit(main())
