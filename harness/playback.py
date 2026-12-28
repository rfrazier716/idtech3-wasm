#!/usr/bin/env python3
"""Seeded deterministic demo playback: record / compare.

The demo is pluggable: --demo takes a demo name inside the loaded
pack (default demo088-test1, bundled in the OpenArena harness pack)
or a path to a .dm_68/.dm_71 file on disk, which is injected
through the harness overlay pack at demos/. External demos need their map and
assets present: use --full or a pack that contains them. Demo files
are never committed to the repo.

  record          one seeded run -> ledger dir
                  (ledger.jsonl, screenshots/, meta.json, console.log)
  compare         same demo+seed against two dists (e.g. main vs
                  branch build), diff ledgers + screenshots
  compare-ledgers diff two recorded ledger dirs (or .jsonl files)

Exit code 0 = equivalent within tolerance (ledger semantic diff:
discrete exact, floats 1e-3; screenshots perceptual: mean|diff|<=2,
pixels>16 <=2%), 1 = divergence, 2 = usage/setup error.

Examples:
  .venv/bin/python harness/playback.py record --demo demo088-test1 \
      --seed 1337 --samples 20 --out harness/out/golden
  .venv/bin/python harness/playback.py record --demo ~/demos/match.dm_71 \
      --seed 42 --full --out harness/out/match-golden
  .venv/bin/python harness/playback.py compare --demo demo088-test1 \
      --seed 1337 --baseline-dist dist-main --candidate-dist dist \
      --out harness/out/compare
  .venv/bin/python harness/playback.py compare-ledgers \
      harness/out/golden harness/out/compare/candidate
"""
import argparse
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path
from types import SimpleNamespace

sys.path.insert(0, str(Path(__file__).resolve().parent))
from smoke import (ROOT, OUT, run_engine, parse_ledger, ledger_diff,
                   screenshot_diff)

RENDER_CMDS = ["+set r_mode -1", "+set r_customwidth 800",
               "+set r_customheight 600", "+set r_postProcess 0",
               "+set r_hdr 0", "+set r_normalMapping 0",
               "+set r_specularMapping 0", "+set r_deluxeMapping 0",
               "+set r_shadows 0", "+set r_picmip 2"]


def resolve_demo(demo: str):
    """Return (demo_name, extra_files). Path -> overlay pack."""
    p = Path(demo).expanduser()
    if p.suffix.startswith(".dm_") or p.exists():
        if not p.exists():
            raise SystemExit(f"demo file not found: {p}")
        name = p.name.rsplit(".dm_", 1)[0]
        extra = [(f"baseoa/demos/{p.name}", "/baseoa/demos", str(p))]
        return name, extra
    return demo, None


def record(demo, seed, samples, dist, out_dir: Path, full=False,
           browser="firefox", timeout=300) -> dict:
    name, extra = resolve_demo(demo)
    cmds = RENDER_CMDS + ["+set fixedtime 50", "+set timedemo 1",
                          f"+set harness_seed {seed}",
                          "+set harness_ledger 1", f"+demo {name}"]
    args = SimpleNamespace(browser=browser, full=full, timeout=timeout)

    def done(console, names):
        states = sum(1 for l in console
                     if "HARNESS_LEDGER" in l and '"type":"state"' in l)
        return states >= samples and len(names) >= samples

    console, shots = run_engine(args, cmds, Path(dist), stop_when=done,
                                extra_files=extra)
    ledger = parse_ledger(console)
    states = [e for e in ledger if e["type"] == "state"][:samples]
    if len(states) < samples:
        out_dir.mkdir(parents=True, exist_ok=True)
        (out_dir / "console.log").write_text("\n".join(console))
        raise SystemExit(
            f"only {len(states)}/{samples} state samples captured "
            f"(demo '{name}' loaded? map/assets in pack?); "
            f"see {out_dir}/console.log")
    last_frame = states[-1]["frame"]
    ledger = [e for e in ledger if e["frame"] <= last_frame]
    shots = {k: shots[k] for k in sorted(shots)[:samples]}

    if out_dir.exists():
        shutil.rmtree(out_dir)
    (out_dir / "screenshots").mkdir(parents=True)
    with open(out_dir / "ledger.jsonl", "w") as f:
        for e in ledger:
            f.write(json.dumps(e) + "\n")
    for shot_name, data in shots.items():
        (out_dir / "screenshots" / shot_name).write_bytes(data)
    (out_dir / "console.log").write_text("\n".join(console))
    meta = {"demo": demo, "demo_name": name, "seed": seed,
            "samples": samples, "last_frame": last_frame,
            "state_samples": len(states),
            "sound_events": sum(1 for e in ledger if e["type"] == "sound"),
            "screenshots": sorted(shots), "dist": str(dist),
            "full_pack": full}
    (out_dir / "meta.json").write_text(json.dumps(meta, indent=2) + "\n")
    print(f"recorded {out_dir}: {meta['state_samples']} state, "
          f"{meta['sound_events']} sound, {len(shots)} screenshots, "
          f"last frame {last_frame}")
    return meta


def load_ledger(path: Path):
    if path.is_dir():
        ledger_file = path / "ledger.jsonl"
        shots_dir = path / "screenshots"
    else:
        ledger_file, shots_dir = path, None
    ledger = [json.loads(l) for l in ledger_file.read_text().splitlines()
              if l.strip()]
    shots = {}
    if shots_dir and shots_dir.is_dir():
        shots = {p.name: p for p in sorted(shots_dir.glob("*.jpg"))}
    return ledger, shots


def compare_dirs(a: Path, b: Path) -> bool:
    la, sa = load_ledger(a)
    lb, sb = load_ledger(b)
    diffs = ledger_diff(la, lb, "ledger")
    print(f"ledger: {len(la)} vs {len(lb)} events, "
          f"{len(diffs)} differences")
    for d in diffs[:20]:
        print(" ", d)
    ok = not diffs
    names = sorted(set(sa) & set(sb))
    if sa or sb:
        print(f"screenshot pairs: {len(names)}")
        if len(names) != max(len(sa), len(sb)):
            print(f"  count mismatch: {len(sa)} vs {len(sb)}")
            ok = False
    for name in names:
        d = screenshot_diff(sa[name], sb[name])
        if d is None:
            print(f"  {name}: size mismatch"); ok = False; continue
        mad, frac = d
        print(f"  {name}: mean|diff| {mad:.3f}, pixels>16 {frac:.4f}")
        if mad > 2.0 or frac > 0.02:
            ok = False
    print("COMPARE:", "pass" if ok else "FAIL")
    return ok


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="mode", required=True)

    def common(p):
        p.add_argument("--demo", default="demo088-test1",
                       help="demo name in pack or path to .dm_68/.dm_71 file")
        p.add_argument("--seed", type=int, default=1337)
        p.add_argument("--samples", type=int, default=20)
        p.add_argument("--full", action="store_true",
                       help="full OpenArena set instead of harness pack")
        p.add_argument("--browser", choices=["firefox", "chromium"],
                       default=os.environ.get("HARNESS_BROWSER", "firefox"))
        p.add_argument("--timeout", type=int, default=300)

    r = sub.add_parser("record"); common(r)
    r.add_argument("--dist", default=str(ROOT / "dist-debug"))
    r.add_argument("--out", required=True)
    c = sub.add_parser("compare"); common(c)
    c.add_argument("--baseline-dist", required=True)
    c.add_argument("--candidate-dist", required=True)
    c.add_argument("--out", required=True)
    cl = sub.add_parser("compare-ledgers")
    cl.add_argument("a"); cl.add_argument("b")
    args = ap.parse_args()

    # Firefox/llvmpipe needs a display; re-exec under xvfb like smoke.py
    if getattr(args, "browser", None) == "firefox" \
            and not os.environ.get("DISPLAY") \
            and not os.environ.get("HARNESS_XVFB") \
            and shutil.which("xvfb-run"):
        env = {**os.environ, "HARNESS_XVFB": "1"}
        return subprocess.call(
            ["xvfb-run", "-a", "-s", "-screen 0 1024x768x24",
             sys.executable, str(Path(__file__).resolve())] + sys.argv[1:],
            env=env)

    if args.mode == "record":
        record(args.demo, args.seed, args.samples, args.dist,
               Path(args.out), args.full, args.browser, args.timeout)
        return 0
    if args.mode == "compare":
        out = Path(args.out)
        record(args.demo, args.seed, args.samples, args.baseline_dist,
               out / "baseline", args.full, args.browser, args.timeout)
        record(args.demo, args.seed, args.samples, args.candidate_dist,
               out / "candidate", args.full, args.browser, args.timeout)
        return 0 if compare_dirs(out / "baseline", out / "candidate") else 1
    if args.mode == "compare-ledgers":
        return 0 if compare_dirs(Path(args.a), Path(args.b)) else 1
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
