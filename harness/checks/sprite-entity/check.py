#!/usr/bin/env python3
"""Sprite entity check: rust/render `Viewer::billboard` (through
`binder/src/sprite.rs`, `idt3_rs_sprite_quad`) against RB_SurfaceSprite of
renderergl2/tr_surface.c: the quad a sprite entity (RT_SPRITE: explosion
puffs, smoke, flashes) becomes for the viewer, facing it, turned by the
entity's rotation, mirrored in a mirror view, tinted by its byte color.

check.py pulls the real function out of the C file and builds it natively
behind a small stand-in header (RB_AddQuadStamp, which the quad-batch check
covers, records the quad it is given). Seeded viewers, radii (signed zeros
included), rotations (zero, negative zero, quarter turns, huge angles),
mirror flags and colors go through both sides; the Rust side
(`rust/render/examples/billboard_check.rs`) uses the same platform sine and
cosine, and the quad's origin, half extents and color are compared bit for
bit. --negative-test shows that deliberate faults in the Rust side, and a stub
that hands back an empty quad, are caught.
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
WANTED = (("renderergl2/tr_surface.c", "RB_SurfaceSprite", r"static void "),)
FAULTS = (1, 2, 3, 4, 5, 6)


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
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/sprite-entity")
    ap.add_argument("--queries", type=int, default=20000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([str(Path.home() / ".cargo" / "bin"), env["PATH"]])
    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / "sprite_c.inc").write_text(extract())
    exe = args.out / "driver"
    subprocess.run(["cc", "-O1", "-w", "-ffp-contract=off", "-I", str(HERE), "-I", str(args.out),
                    str(HERE / "driver.c"), "-o", str(exe), "-lm"], check=True)
    rust = ["cargo", "run", "-q", "--manifest-path", str(ROOT / "rust/Cargo.toml"), "-p",
            "idt3-render", "--example", "billboard_check", "--"]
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
