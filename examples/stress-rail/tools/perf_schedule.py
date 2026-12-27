#!/usr/bin/env python3
"""S4b interleaved perf schedule (measurement host).

Runs, in randomized interleaved order (seed pinned):
- primary: 5 pairs c-c vs rust-rust, gate on
- diagonals: 5 runs each c-rust, rust-c, gate on
- overhead: 3 pairs gate on/off for c-c and rust-rust
  (gate-off runs measure checkpoint elapsed only)
Each run is a fresh browser via perf_run.py; JSON per run plus
manifest.json in --out. Sequential: one browser at a time.
"""
import argparse
import json
import pathlib
import random
import subprocess
import sys
import time

HERE = pathlib.Path(__file__).resolve().parent


def schedule():
    rng = random.Random(20261226)
    runs = []
    for pair in range(5):
        order = ["c-c", "rust-rust"]
        rng.shuffle(order)
        for v in order:
            runs.append((f"primary-p{pair}-{v}", v, 1))
    diag = []
    for i in range(5):
        diag += [(f"diag-{i}-c-rust", "c-rust", 1),
                 (f"diag-{i}-rust-c", "rust-c", 1)]
    rng.shuffle(diag)
    runs += diag
    over = []
    for v in ["c-c", "rust-rust"]:
        for pair in range(3):
            order = [0, 1]
            rng.shuffle(order)
            for g in order:
                over.append((f"overhead-{v}-p{pair}-g{g}", v, g))
    rng.shuffle(over)
    runs += over
    return runs


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", type=pathlib.Path, required=True)
    ap.add_argument("--dist", type=pathlib.Path,
                    default=HERE.parents[2] / "dist")
    args = ap.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    manifest = []
    for label, variant, gate in schedule():
        out = args.out / f"{label}.json"
        if out.exists():
            print(f"skip {label}", flush=True)
            manifest.append({"label": label, "variant": variant,
                             "gate": gate, "skipped": True})
            continue
        print(f"run {label} {time.strftime('%H:%M:%S')}", flush=True)
        t0 = time.time()
        rc = subprocess.call(
            [sys.executable, str(HERE / "perf_run.py"),
             "--variant", variant, "--gate", str(gate),
             "--dist", str(args.dist), "--out", str(out)])
        manifest.append({"label": label, "variant": variant,
                         "gate": gate, "rc": rc,
                         "elapsed_s": round(time.time() - t0, 1)})
        (args.out / "manifest.json").write_text(
            json.dumps(manifest, indent=2))
        print(f"done {label} rc={rc}", flush=True)
    print("SCHEDULE COMPLETE", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
