#!/usr/bin/env python3
"""Quad and polygon batch check: rust/render `Batch::stamp` and `Batch::fan`
against RB_AddQuadStampExt and RB_SurfacePolychain of
renderergl2/tr_surface.c (generated quads and game polygons appended to the
draw batch), with R_VaoPackNormal and R_VaoPackColor of tr_vbo.c.

check.py pulls the real functions out of the C files and builds them natively
behind a small stand-in header (the VAO switch and overflow flush, which stay
C around the Rust call, are no-ops). Seeded quads (signed zeros, unit colors,
facing directions) and polygons (0 to 63 corners; fewer than three write no
triangle) are appended to a batch full of stale values, at offsets near the
16-bit index wrap; the Rust side (`rust/render/examples/quad_check.rs`) gets
the same input and stale tail, and every column is compared bit for bit, one
slot past the new geometry included. --negative-test shows that deliberate
faults in the Rust side, and a stub that writes nothing, are caught.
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
WANTED = (("renderergl2/tr_vbo.c", "R_VaoPackNormal", r"void "),
          ("renderergl2/tr_vbo.c", "R_VaoPackColor", r"void "),
          ("renderergl2/tr_surface.c", "RB_AddQuadStampExt", r"void "),
          ("renderergl2/tr_surface.c", "RB_SurfacePolychain", r"static void "))
FAULTS = (1, 2, 3, 4, 5, 6, 7)


def extract() -> str:
    out = []
    for name, func, prefix in WANTED:
        lines = (CODE / name).read_text().splitlines()
        start = next(i for i, l in enumerate(lines)
                     if re.match(rf"^{prefix}{func}\s*\([^;]*$", l.replace("\t", " ")))
        end = next(i for i in range(start, len(lines)) if lines[i].rstrip() == "}")
        out += [""] + lines[start:end + 1]
    return "\n".join(out) + "\n"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path)
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/quad-batch")
    ap.add_argument("--queries", type=int, default=20000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([str(Path.home() / ".cargo" / "bin"), env["PATH"]])
    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / "quad_c.inc").write_text(extract())
    exe = args.out / "driver"
    subprocess.run(["cc", "-O1", "-w", "-I", str(HERE), "-I", str(args.out), str(HERE / "driver.c"),
                    "-o", str(exe)], check=True)
    rust = ["cargo", "run", "-q", "--manifest-path", str(ROOT / "rust/Cargo.toml"), "-p",
            "idt3-render", "--example", "quad_check", "--"]
    failed = False
    for seed in (1, 1337, 424242):
        c = subprocess.run([str(exe), str(seed), str(args.queries)], capture_output=True, text=True,
                           check=True).stdout
        r = subprocess.run(rust, input=c, capture_output=True, text=True, env=env)
        print(f"seed {seed}: {r.stdout.strip()}{r.stderr[-400:]}")
        failed |= r.returncode != 0
    if args.negative_test and not failed:
        c = subprocess.run([str(exe), "7", "5000"], capture_output=True, text=True, check=True).stdout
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
