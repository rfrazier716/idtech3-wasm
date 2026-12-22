#!/usr/bin/env python3
"""Curved surface batch check: rust/render `CurveView::allowed_error`,
`lines_kept` and `Batch::grid` against LodErrorForVolume and RB_SurfaceGrid of
renderergl2/tr_surface.c (which rows and columns of a patch a view keeps, by
the patch's distance and r_lodCurveError, and the kept grid written into the
draw batch as strip triangles).

check.py pulls the real functions out of the C file and builds them natively
behind a small stand-in header (the VAO cache and switch, and the flush
between strips, which stay C around the Rust calls, are no-ops). Seeded
patches (1 to 65 lines each way, line errors below, at, above the allowed one
and not a number), views, and tolerances (negative, zero, 250, random) are
appended to a batch full of stale values; the Rust side
(`rust/render/examples/patch_check.rs`) gets the same input and stale tail and
the allowed error, the counts and every column are compared bit for bit, one
slot past the largest possible grid included. --negative-test shows that
deliberate faults in the Rust side, and a stub that writes nothing, are caught.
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
WANTED = (("renderergl2/tr_surface.c", "LodErrorForVolume", r"static float\s+"),
          ("renderergl2/tr_surface.c", "RB_SurfaceGrid", r"static void "))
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
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/patch-batch")
    ap.add_argument("--queries", type=int, default=2000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([str(Path.home() / ".cargo" / "bin"), env["PATH"]])
    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / "grid_c.inc").write_text(extract())
    exe = args.out / "driver"
    subprocess.run(["cc", "-O1", "-w", "-ffp-contract=off", "-I", str(HERE), "-I", str(args.out), str(HERE / "driver.c"),
                    "-o", str(exe), "-lm"], check=True)
    rust = ["cargo", "run", "-q", "--manifest-path", str(ROOT / "rust/Cargo.toml"), "-p",
            "idt3-render", "--example", "patch_check", "--"]
    failed = False
    for seed in (1, 1337, 424242):
        c = subprocess.run([str(exe), str(seed), str(args.queries)], capture_output=True, text=True,
                           check=True).stdout
        r = subprocess.run(rust, input=c, capture_output=True, text=True, env=env)
        print(f"seed {seed}: {r.stdout.strip()}{r.stderr[-400:]}")
        failed |= r.returncode != 0
    if args.negative_test and not failed:
        c = subprocess.run([str(exe), "7", "1000"], capture_output=True, text=True, check=True).stdout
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
