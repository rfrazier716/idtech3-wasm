#!/usr/bin/env python3
"""Corpus sessions: one boot of the product per session, several channels.

  session.py record --session demo --dist REFERENCE_DIST --out GOLDEN_DIR
  session.py run    --session demo --dist CANDIDATE_DIST --golden GOLDEN_DIR --out OUT

`record` is run once per corpus version on the frozen all-C reference
(by `python3 -m loop corpus record`, or by the gate when the cache is
empty; the result must match goldens.lock). `run` records the candidate
and compares it with the golden. Exit 0 = equivalent.

Thin driver on harness/smoke.py and harness/playback.py: the comparison
rules (state within tolerance, sound exact, screenshots perceptual) are
theirs.
"""
import argparse
import subprocess
import sys
import tomllib
from pathlib import Path

HERE = Path(__file__).resolve().parent
HARNESS = HERE.parent


def load_corpus() -> dict:
    return tomllib.loads((HERE / "corpus.toml").read_text())


def _call(script: str, *args) -> int:
    cmd = [sys.executable, str(HARNESS / script), *map(str, args)]
    print("$", " ".join(cmd[1:]), flush=True)
    return subprocess.call(cmd)


def record_demo(spec: dict, dist: Path, out: Path) -> int:
    return _call("playback.py", "record", "--demo", spec["demo"],
                 "--seed", spec["seed"], "--samples", spec["samples"],
                 "--dist", dist, "--out", out)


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
    if args.session != "demo":
        print(f"session {args.session!r} has no driver yet", file=sys.stderr)
        return 2

    if args.mode == "record":
        return record_demo(spec, args.dist, args.out)

    if args.golden is None or not (args.golden / "ledger.jsonl").is_file():
        print(f"no golden ledger in {args.golden}", file=sys.stderr)
        return 2
    if spec.get("menu_boot"):
        code = _call("smoke.py", "--dist", args.dist)
        if code != 0:
            print("S1 menu boot: FAIL")
            return code
        print("S1 menu boot: pass")
    code = record_demo(spec, args.dist, args.out / "candidate")
    if code != 0:
        print("S1 demo record: FAIL")
        return code
    code = _call("playback.py", "compare-ledgers", args.golden,
                 args.out / "candidate")
    print(f"S1 demo vs t0 golden: {'pass' if code == 0 else 'FAIL'}")
    return code


if __name__ == "__main__":
    raise SystemExit(main())
