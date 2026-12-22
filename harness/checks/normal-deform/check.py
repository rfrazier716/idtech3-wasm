#!/usr/bin/env python3
"""Normal deform check: rust/render `Wiggle` against RB_CalcDeformNormals of
renderergl2/tr_shade_calc.c (`deformVertexes normal`).

check.py pulls the real function out of the C file, together with what it
calls: Q_rsqrt (qcommon/q_math.c), VectorNormalizeFast (qcommon/q_shared.h),
R_VaoPackNormal and R_VaoUnpackNormal (renderergl2/tr_vbo.c), and builds them
natively with the C noise field (renderercommon/tr_noise.c, rand() redirected
to a seeded stream) behind small stand-in headers. The Rust side
(`rust/render/examples/normals_check.rs`) gets the same rand() draws and
batches, and every packed normal is compared bit for bit. --negative-test
shows that deliberate faults in the Rust side, and a stub that leaves the
normals alone, are caught.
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
# (file, function, signature prefix before the name)
WANTED = (
    ("qcommon/q_math.c", "Q_rsqrt", r"float "),
    ("qcommon/q_shared.h", "VectorNormalizeFast", r"static ID_INLINE void "),
    ("renderergl2/tr_vbo.c", "R_VaoPackNormal", r"void "),
    ("renderergl2/tr_vbo.c", "R_VaoUnpackNormal", r"void "),
    ("renderergl2/tr_shade_calc.c", "RB_CalcDeformNormals", r"void "),
)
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
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/normal-deform")
    ap.add_argument("--queries", type=int, default=30000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([str(Path.home() / ".cargo" / "bin"), env["PATH"]])
    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / "normals_c.inc").write_text(extract())
    noise = args.out / "tr_noise.c"
    noise.write_bytes((CODE / "renderercommon/tr_noise.c").read_bytes())
    exe = args.out / "driver"
    subprocess.run(["cc", "-O1", "-w", "-ffp-contract=off", "-Drand=check_rand", "-I", str(HERE),
                    "-I", str(args.out), str(HERE / "driver.c"), str(noise), "-lm", "-o", str(exe)],
                   check=True)
    rust = ["cargo", "run", "-q", "--manifest-path", str(ROOT / "rust/Cargo.toml"), "-p",
            "idt3-render", "--example", "normals_check", "--"]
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
        r = subprocess.run([*rust, "--stub"], input=c, capture_output=True, text=True, env=env)
        print(f"stub: {'caught' if r.returncode else 'NOT CAUGHT'}")
        failed |= r.returncode == 0
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
