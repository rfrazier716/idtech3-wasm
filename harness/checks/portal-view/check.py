#!/usr/bin/env python3
"""Portal view check: rust/render `look_through` (through
`binder/src/portal.rs`, `idt3_rs_portal_view`) against
R_GetPortalOrientations of renderergl2/tr_main.c: which portal entity a
portal surface belongs to, whether it is a mirror, and the stance of the
camera on the other side (fixed, turning or swaying).

check.py pulls the real function, and PerpendicularVector and
RotatePointAroundVector of q_math.c, out of the C files and builds them
natively behind a small stand-in header. Seeded surfaces (moved by an entity
or not), and scenes of portal and other entities near and far, go through
both sides; every float of the answer is compared bit for bit.
--negative-test shows that deliberate faults in the Rust side, and a stub that
finds no entity, are caught.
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
WANTED = (
    ("qcommon/q_math.c", "MatrixMultiply", r"void "),
    ("qcommon/q_math.c", "VectorNormalize", r"vec_t "),
    ("qcommon/q_math.c", "ProjectPointOnPlane", r"void "),
    ("qcommon/q_math.c", "PerpendicularVector", r"void "),
    ("qcommon/q_math.c", "RotatePointAroundVector", r"void "),
    ("renderergl2/tr_main.c", "R_GetPortalOrientations", r"qboolean "),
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
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/portal-view")
    ap.add_argument("--queries", type=int, default=20000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([str(Path.home() / ".cargo" / "bin"), env["PATH"]])
    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / "portal_c.inc").write_text(extract())
    exe = args.out / "driver"
    subprocess.run(["cc", "-O1", "-w", "-ffp-contract=off", "-I", str(HERE), "-I", str(args.out),
                    str(HERE / "driver.c"), "-o", str(exe), "-lm"], check=True)
    rust = ["cargo", "run", "-q", "--manifest-path", str(ROOT / "rust/Cargo.toml"), "-p",
            "idt3-render", "--example", "portal_check", "--"]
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
