#!/usr/bin/env python3
"""Sprite deform check: rust/render `Viewer` against AutospriteDeform and
Autosprite2Deform of renderergl2/tr_shade_calc.c.

check.py pulls the real functions out of the C file (with GlobalVectorToLocal
and the edgeVerts table), builds them natively behind a small stand-in header,
and runs them on seeded batches of quads, triangle corners, viewer and entity
axes. The Rust side (`rust/render/examples/sprite_check.rs`) is fed the same
inputs; every sprite frame (autosprite) and every position float (autosprite2)
is compared bit for bit. --negative-test shows that deliberate faults in the
Rust side, and a library that does nothing, are caught.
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
WANTED = ("GlobalVectorToLocal", "AutospriteDeform", "Autosprite2Deform")
FAULTS = (1, 2, 3, 4, 5, 6, 7)


def extract(text: str) -> str:
    lines = text.splitlines()
    start = next(i for i, l in enumerate(lines) if l.startswith("int edgeVerts[6][2]"))
    end = next(i for i in range(start, len(lines)) if lines[i] == "};")
    out = lines[start:end + 1]
    for name in WANTED:
        start = next(i for i, l in enumerate(lines)
                     if re.match(rf"^(static )?void {name}\(", l.replace("\t", " ")))
        end = next(i for i in range(start, len(lines)) if lines[i] == "}")
        out += [""] + lines[start:end + 1]
    return "\n".join(out) + "\n"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path)
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/sprite-deform")
    ap.add_argument("--queries", type=int, default=30000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([str(Path.home() / ".cargo" / "bin"), env["PATH"]])
    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / "sprite_c.inc").write_text(extract(SOURCE.read_text()))
    exe = args.out / "driver"
    subprocess.run(["cc", "-O1", "-w", "-ffp-contract=off", "-I", str(HERE), "-I", str(args.out),
                    str(HERE / "driver.c"), "-lm", "-o", str(exe)], check=True)
    rust = ["cargo", "run", "-q", "--manifest-path", str(ROOT / "rust/Cargo.toml"), "-p",
            "idt3-render", "--example", "sprite_check", "--"]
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
        r = subprocess.run([*rust, "--stub"], input=c, capture_output=True, text=True, env=env)
        print(f"stub: {'caught' if r.returncode else 'NOT CAUGHT'}")
        failed |= r.returncode == 0
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
