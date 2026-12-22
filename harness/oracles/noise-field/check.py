#!/usr/bin/env python3
"""Noise oracle: rust/render `Noise` against renderercommon/tr_noise.c.

Builds driver.c with the C source natively (rand() redirected to a seeded
stream), then feeds its draws and answers to the Rust side
(`rust/render/examples/noise_oracle.rs`). Answers are compared bit for bit.
--negative-test shows that four deliberate faults in the Rust side are caught.
"""
import argparse
import os
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
CODE = ROOT / "engine" / "code"
FAULTS = (1, 2, 3, 4)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path)
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/noise-field")
    ap.add_argument("--queries", type=int, default=100000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([str(Path.home() / ".cargo" / "bin"), env["PATH"]])
    args.out.mkdir(parents=True, exist_ok=True)
    exe = args.out / "driver"
    # A copy, so that its quoted include finds our stand-in header first.
    source = args.out / "tr_noise.c"
    source.write_bytes((CODE / "renderercommon/tr_noise.c").read_bytes())
    subprocess.run(["cc", "-O1", "-w", "-Drand=oracle_rand", "-I", str(HERE),
                    str(HERE / "driver.c"), str(source),
                    "-lm", "-o", str(exe)], check=True)
    rust = ["cargo", "run", "-q", "--manifest-path", str(ROOT / "rust/Cargo.toml"), "-p",
            "idt3-render", "--example", "noise_oracle", "--"]
    failed = False
    for seed in (1, 1337, 424242):
        c = subprocess.run([str(exe), str(seed), str(args.queries)], capture_output=True, text=True,
                           check=True).stdout
        r = subprocess.run(rust, input=c, capture_output=True, text=True, env=env)
        print(f"seed {seed}: {r.stdout.strip()}{r.stderr[-400:]}")
        failed |= r.returncode != 0
    if args.negative_test and not failed:
        c = subprocess.run([str(exe), "7", "20000"], capture_output=True, text=True, check=True).stdout
        for fault in FAULTS:
            r = subprocess.run([*rust, "--fault", str(fault)], input=c, capture_output=True,
                               text=True, env=env)
            caught = r.returncode != 0
            print(f"fault {fault}: {'caught' if caught else 'NOT CAUGHT'}")
            failed |= not caught
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
