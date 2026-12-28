#!/usr/bin/env python3
"""Picture shrinking check: rust/render (render::stretch and
render::Halver, driven natively through drive.rs) against
ResampleTexture, R_MipMapsRGB and R_MipMapNormalHeight of
renderergl2/tr_image.c (IDT3_C_SHRINK).

Builds the C arm with emcc as before; the Rust arm is a native
binary whose case generation mirrors driver.c exactly. Same cases,
same faults 1-7 (faults.c semantics in drive.rs), same
answers-nothing negative (fault 8, stub.c semantics). No case or
fault removed.
"""
import argparse
import os
import re
import shutil
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
CODE = ROOT / "engine" / "code"
FAULTS = range(1, 8)
FAULT_CASES = 0
RENAMED = ["ResampleTexture", "R_MipMapsRGB", "R_MipMapNormalHeight"]


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for checks."""
    extra = [Path.home() / ".cargo" / "bin"]
    for emsdk in (Path.home() / ".emsdk", Path.home() / "workspace" / "emsdk"):
        extra += [emsdk, emsdk / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


def extract() -> str:
    """The C reference out of tr_image.c, renamed c_*."""
    src = (CODE / "renderergl2" / "tr_image.c").read_text()
    funcs = [re.search(rf"\nstatic void\s+{name}\s*\(.*?\n#endif\n", src, re.S)
             for name in RENAMED]
    if not all(funcs):
        sys.exit("the shrinking functions were not found in tr_image.c")
    text = "".join(f.group(0) for f in funcs)
    if text.count("IDT3_C_SHRINK") < 3:
        sys.exit("tr_image.c does not carry the C reference")
    defs = "".join(f"#define {n} c_{n}\n" for n in RENAMED)
    undefs = "".join(f"#undef {n}\n" for n in RENAMED)
    return "#define IDT3_C_SHRINK\n" + defs + text + undefs + "#undef IDT3_C_SHRINK\n"


def build(out: Path, env) -> Path:
    module = out / "c.js"
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", "-I", str(CODE), "-I", str(out), "-sUSE_SDL=2",
         *map(str, [HERE / "driver.c", CODE / "qcommon" / "q_math.c",
                    CODE / "qcommon" / "q_shared.c"]),
         "-o", str(module), "-sALLOW_MEMORY_GROWTH", "-sENVIRONMENT=node", "-sNODERAWFS",
         "-sERROR_ON_UNDEFINED_SYMBOLS=0", "-sWARN_ON_UNDEFINED_SYMBOLS=0"],
        env=env, check=True)
    return module


def build_rust(out: Path, env) -> Path:
    package = out / "drive"
    package.mkdir(exist_ok=True)
    (package / "Cargo.toml").write_text(f"""
[package]
name = "drive"
version = "0.0.0"
edition = "2024"
[[bin]]
name = "drive"
path = "{HERE / 'drive.rs'}"
[dependencies]
render = {{ package = "idt3-render", path = "{ROOT / 'rust' / 'render'}" }}
[workspace]
""")
    shutil.copyfile(ROOT / "rust" / "Cargo.lock", package / "Cargo.lock")
    subprocess.run(["cargo", "build", "--release", "--quiet",
                    "--manifest-path", str(package / "Cargo.toml"),
                    "--target-dir", str(package / "target")],
                   cwd=ROOT / "rust", env=env, check=True)
    return package / "target" / "release" / "drive"


def run(module: Path, cases: int, fault=0) -> list[str]:
    argv = ["node", str(module)] if module.suffix == ".js" else [str(module)]
    r = subprocess.run([*argv, str(fault), str(cases)], capture_output=True, text=True)
    if r.returncode or not r.stdout.endswith("done\n"):
        raise SystemExit(f"{module.name} failed:\n{r.stdout[-500:]}{r.stderr[-2000:]}")
    return r.stdout.splitlines()


def stream(module: Path, cases: int, fault=0):
    argv = ["node", str(module)] if module.suffix == ".js" else [str(module)]
    return subprocess.Popen([*argv, str(fault), str(cases)],
                            stdout=subprocess.PIPE, text=True)


def compare(expected: Path, got: Path, cases: int, fault=0):
    """Line by line, so the base64 buffers never sit in memory whole.
    Returns (lines, differences, first differences, seen line)."""
    left, right = stream(expected, cases), stream(got, cases, fault)
    lines = differences = 0
    first = []
    seen = last = ""
    while True:
        a, b = left.stdout.readline(), right.stdout.readline()
        if not a and not b:
            break
        lines += 1
        last = a
        if a.startswith("seen:"):
            seen = a.rstrip("\n")
        if a != b:
            differences += 1
            if len(first) < 10:
                first.append(f"{a[:200].rstrip()}  !=  {b[:200].rstrip()}")
    for proc, module in ((left, expected), (right, got)):
        if proc.wait() or lines < 2 or last != "done\n" or not seen:
            raise SystemExit(f"{module.name} failed")
    return lines, differences, first, seen


def compare_reference(reference: list[str], got: Path, cases: int, fault: int) -> int:
    proc = stream(got, cases, fault)
    differences = 0
    for a in reference:
        if proc.stdout.readline().rstrip("\n") != a:
            differences += 1
    if proc.stdout.readline():
        differences += 1
    if proc.wait():
        raise SystemExit(f"{got.name} failed")
    return differences


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path, default=ROOT / "dist-debug")  # unused: no maps needed
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/picture-shrink")
    ap.add_argument("--cases", type=int, default=2000, help="random sizes after the fixed grid")
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)
    (out / "shrink.inc").write_text(extract())

    with ThreadPoolExecutor(2) as pool:
        c = pool.submit(build, out, env)
        rust = pool.submit(build_rust, out, env)
        c, rust = c.result(), rust.result()

        lines, found, first, seen_line = compare(c, rust, args.cases)
        print(f"{lines - 2} cases, {found} differences")
        for line in first:
            print("  ", line)
        print(seen_line)
        ok = not found
        seen = list(map(int, seen_line.split(":")[-1].split()))
        if not all(seen):  # every kind of case has to occur
            print("not enough was tested")
            ok = False

        if args.negative_test:
            reference = run(c, FAULT_CASES)
            caught = bool(compare_reference(reference, rust, FAULT_CASES, 8))
            ok &= caught
            print("negative test, library that answers nothing:", "caught" if caught else "MISSED")
            results = pool.map(
                lambda fault: compare_reference(reference, rust, FAULT_CASES, fault), FAULTS)
            missed = [f for f, r in zip(FAULTS, results) if not r]
            print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("PICTURE SHRINK CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
