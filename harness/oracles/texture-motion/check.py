#!/usr/bin/env python3
"""Texture motion oracle: rust/render `Motion` against the tcMod matrices of
renderergl2/tr_shade_calc.c.

check.py pulls the real functions out of the C file (the wave helpers and the
five RB_Calc*TexMatrix), builds them natively behind a small stand-in header,
and runs them on a seeded stream of clocks and parameters. The Rust side
(`rust/render/examples/motion_oracle.rs`) is fed the same inputs and tables and
the six floats of each matrix are compared bit for bit. --negative-test shows
that deliberate faults in the Rust side are caught.
"""
import argparse
import os
import re
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
SOURCE = ROOT / "engine/code/renderergl2/tr_shade_calc.c"
WANTED = ("TableForFunc", "EvalWaveForm", "RB_CalcStretchTexMatrix", "RB_CalcScaleTexMatrix",
          "RB_CalcScrollTexMatrix", "RB_CalcTransformTexMatrix", "RB_CalcRotateTexMatrix")
FAULTS = (1, 2, 3, 4, 5, 6)


def extract(text: str) -> str:
    lines = text.splitlines()
    out = [next(l for l in lines if l.startswith("#define\tWAVEVALUE") or l.startswith("#define WAVEVALUE"))]
    for name in WANTED:
        start = next(i for i, l in enumerate(lines)
                     if re.match(rf"^(static )?(void|float \*|float) ?\*?{name}\(", l.replace("\t", " ")))
        end = next(i for i in range(start, len(lines)) if lines[i] == "}")
        out += [""] + lines[start:end + 1]
    return "\n".join(out) + "\n"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path)
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/texture-motion")
    ap.add_argument("--queries", type=int, default=100000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([str(Path.home() / ".cargo" / "bin"), env["PATH"]])
    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / "motion_c.inc").write_text(extract(SOURCE.read_text()))
    exe = args.out / "driver"
    subprocess.run(["cc", "-O1", "-w", "-ffp-contract=off", "-I", str(HERE), "-I", str(args.out),
                    str(HERE / "driver.c"), "-lm", "-o", str(exe)], check=True)
    rust = ["cargo", "run", "-q", "--manifest-path", str(ROOT / "rust/Cargo.toml"), "-p",
            "idt3-render", "--example", "motion_oracle", "--"]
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
        # A library that does nothing.
        r = subprocess.run([*rust, "--fault", "0", "--stub"], input=c, capture_output=True, text=True, env=env)
        print(f"stub: {'caught' if r.returncode else 'NOT CAUGHT'}")
        failed |= r.returncode == 0
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
