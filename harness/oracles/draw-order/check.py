#!/usr/bin/env python3
"""Draw order oracle: rust/render `draw_order` against R_RadixSort in tr_main.c.

Extracts R_Radix and R_RadixSort from the C source (so the reference is the
real text), builds a native driver, and compares the order of payloads after
sorting, list by list, with the Rust side (`rust/render/examples/order_oracle.rs`).
--negative-test shows that deliberate faults in the Rust side are caught.
"""
import argparse
import os
import re
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
FAULTS = (1, 2, 3, 4, 5, 6)


def extract() -> str:
    src = (ROOT / "engine/code/renderergl2/tr_main.c").read_text()
    m = re.search(r"/\*\n=+\nR_Radix\n.*?(?=\n//=====)", src, re.S)
    if not m:
        sys.exit("R_Radix not found in tr_main.c")
    text = m.group(0)
    # The #if keeps the product's Rust call out of the reference text.
    text = re.sub(r"#if defined\( __wasm__ \).*?#else\n", "", text, flags=re.S)
    text = re.sub(r"\n#endif\s*$", "", text)
    return text


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path)
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/draw-order")
    ap.add_argument("--cases", type=int, default=2000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([str(Path.home() / ".cargo" / "bin"), env["PATH"]])
    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / "radix.inc").write_text(extract())
    exe = args.out / "driver"
    subprocess.run(["cc", "-O1", "-w", "-I", str(args.out), str(HERE / "driver.c"), "-o", str(exe)],
                   check=True)
    rust = ["cargo", "run", "-q", "--manifest-path", str(ROOT / "rust/Cargo.toml"), "-p",
            "idt3-render", "--example", "order_oracle", "--"]
    failed = False
    for seed in (1, 1337, 424242):
        c = subprocess.run([str(exe), str(seed), str(args.cases)], capture_output=True, text=True,
                           check=True).stdout
        r = subprocess.run(rust, input=c, capture_output=True, text=True, env=env)
        print(f"seed {seed}: {r.stdout.strip()}{r.stderr[-400:]}")
        failed |= r.returncode != 0
    if args.negative_test and not failed:
        c = subprocess.run([str(exe), "7", "500"], capture_output=True, text=True, check=True).stdout
        for fault in FAULTS:
            r = subprocess.run([*rust, "--fault", str(fault)], input=c, capture_output=True,
                               text=True, env=env)
            caught = r.returncode != 0
            print(f"fault {fault}: {'caught' if caught else 'NOT CAUGHT'}")
            failed |= not caught
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
