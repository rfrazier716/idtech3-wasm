#!/usr/bin/env python3
"""Text tokenizer check: rust/formats `tokens::next` against COM_ParseExt of
qcommon/q_shared.c.

check.py pulls the C body of COM_ParseExt (and SkipWhitespace) out of the C
file and builds it natively with unsigned chars, as on Wasm. driver.c runs it on
seeded texts (words, quotes, both comment kinds, control and high bytes,
overlong tokens, cut-off strings) with random line-break permission per call,
and prints token, next offset and the line counters. The Rust side
(`rust/formats/examples/tokens_check.rs`) replays the same texts and compares.
--negative-test shows that deliberate faults and a do-nothing tokenizer are
caught.
"""
import argparse
import os
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
SOURCE = ROOT / "engine/code/qcommon/q_shared.c"
FAULTS = (1, 2, 3, 4, 5, 6)


def extract(text: str) -> str:
    lines = text.splitlines()
    out = []
    start = next(i for i, l in enumerate(lines) if "static char *SkipWhitespace(" in l)
    end = next(i for i in range(start, len(lines)) if lines[i] == "}")
    out += lines[start:end + 1] + [""]
    start = next(i for i, l in enumerate(lines) if l == "#else") + 1
    assert lines[start].startswith("char *COM_ParseExt(")
    end = next(i for i in range(start, len(lines)) if lines[i].startswith("#endif"))
    return "\n".join(out + lines[start:end]) + "\n"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path)
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/token-parse")
    ap.add_argument("--texts", type=int, default=20000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([str(Path.home() / ".cargo" / "bin"), env["PATH"]])
    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / "parse_c.inc").write_text(extract(SOURCE.read_text()))
    exe = args.out / "driver"
    subprocess.run(["cc", "-O1", "-w", "-funsigned-char", "-I", str(args.out),
                    str(HERE / "driver.c"), "-o", str(exe)], check=True)
    rust = ["cargo", "run", "-q", "--release", "--manifest-path", str(ROOT / "rust/Cargo.toml"), "-p",
            "idt3-formats", "--example", "tokens_check", "--"]
    failed = False
    for seed in (1, 1337, 424242):
        c = subprocess.run([str(exe), str(seed), str(args.texts)], capture_output=True, text=True,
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
