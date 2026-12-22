#!/usr/bin/env python3
"""Sky box point check: rust/render `SkyPoint` (through `binder/src/sky.rs`,
`idt3_rs_sky_point`) against MakeSkyVec of renderergl2/tr_sky.c: the point of a
sky box side at a grid position and the picture coordinate there.

check.py pulls the real function out of the C file and builds it natively
behind a small stand-in header. Seeded sides, grid positions (on the grid,
beyond the sides, on the edges), far planes and seam edges go through both
sides; the Rust side (`rust/render/examples/sky_cloud_coords_check.rs`) is compared
bit for bit. --negative-test shows that deliberate faults in the Rust side,
and a stub, are caught.
"""
import argparse
import os
import re
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
CODE = ROOT / "engine/code"
FAULTS = (1, 2, 3, 4, 5)


def extract() -> str:
    lines = (CODE / "renderergl2/tr_sky.c").read_text().splitlines()
    start = next(i for i, l in enumerate(lines) if l.startswith("static void MakeSkyVec"))
    end = next(i for i, l in enumerate(lines) if l.startswith("static int\tsky_texorder"))
    init = next(i for i, l in enumerate(lines) if l.startswith("#define SQR"))
    init_end = next(i for i, l in enumerate(lines) if i > init and l.startswith("//====="))
    return "\n".join(lines[start:end] + lines[init:init_end]) + "\n"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path)
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/sky-cloud-coords")
    ap.add_argument("--queries", type=int, default=50)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([str(Path.home() / ".cargo" / "bin"), env["PATH"]])
    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / "sky_c.inc").write_text(extract())
    exe = args.out / "driver"
    subprocess.run(["cc", "-O1", "-w", "-ffp-contract=off", "-I", str(HERE), "-I", str(args.out),
                    str(HERE / "driver.c"), "-o", str(exe), "-lm"], check=True)
    rust = ["cargo", "run", "-q", "--manifest-path", str(ROOT / "rust/Cargo.toml"), "-p",
            "idt3-render", "--example", "sky_cloud_coords_check", "--"]
    failed = False
    for seed in (1, 1337, 424242):
        c = subprocess.run([str(exe), str(seed), str(args.queries)], capture_output=True, text=True,
                           check=True).stdout
        r = subprocess.run(rust, input=c, capture_output=True, text=True, env=env)
        print(f"seed {seed}: {r.stdout.strip()}{r.stderr[-400:]}")
        failed |= r.returncode != 0
    if args.negative_test and not failed:
        c = subprocess.run([str(exe), "7", "40"], capture_output=True, text=True, check=True).stdout
        for fault in FAULTS:
            r = subprocess.run([*rust, "--fault", str(fault)], input=c, capture_output=True,
                               text=True, env=env)
            caught = r.returncode != 0
            print(f"fault {fault}: {'caught' if caught else 'NOT CAUGHT'}")
            failed |= not caught
        r = subprocess.run([*rust, "--stub"], input=c, capture_output=True, text=True, env=env)
        print(f"stub: {'caught' if r.returncode else 'NOT CAUGHT'}")
        failed |= r.returncode == 0
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
