#!/usr/bin/env python3
"""View projection check: rust/render (render::set_sides and set_depth, through
binder/src/projection.rs) against the C R_SetupProjection and R_SetupProjectionZ in
renderergl2/tr_main.c (kept unless IDT3_RUST_PROJECTION).

Cuts both texts of the function (the product's in tr_projection_rust.c, which asks
Rust, and the C reference in tr_main.c), builds them with emcc into one module with the Rust
library, and compares the five planes bit for bit on 200,000 random views: centered
and off-center lenses, stereo shifts, with and without a far limit, odd
orientations, zero, NaN and infinity. --negative-test also shows that a library that finds nothing is
caught, and each of a list of faults (faults.c).
"""
import argparse
import os
import re
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
CODE = ROOT / "engine" / "code"
FAULTS = range(1, 12)
FAULT_CASES = 20000


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for checks."""
    extra = [Path.home() / ".cargo" / "bin"]
    for emsdk in (Path.home() / ".emsdk", Path.home() / "workspace" / "emsdk"):
        extra += [emsdk, emsdk / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


def extract() -> str:
    """The C reference out of tr_main.c and the product's text out of tr_projection_rust.c,
    renamed c_* and rust_*."""
    gl2 = CODE / "renderergl2"
    c = re.findall(r"#ifndef IDT3_RUST_PROJECTION[^\n]*\n(.*?)#endif // IDT3_RUST_PROJECTION\n",
                   (gl2 / "tr_main.c").read_text(), re.S)
    if len(c) != 1:
        sys.exit(f"expected 1 IDT3_RUST_PROJECTION block in tr_main.c, found {len(c)}")
    rust = re.sub(r'#include "tr_local.h"\n', "", (gl2 / "tr_projection_rust.c").read_text())
    def rename(text, prefix):
        for name in ("Projection", "ProjectionZ"):
            text = re.sub(rf"\bR_Setup{name}\s*\(", f"{prefix}_Setup{name}(", text, count=1)
        return text
    if "R_SetupProjectionZ" not in rust:
        sys.exit("no R_SetupProjectionZ in tr_projection_rust.c")
    return rename(c[0], "c") + "\n" + rename(rust, "rust")


def build(out: Path, name: str, sources, env, flags=()) -> Path:
    module = out / f"{name}.js"
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", "-I", str(CODE), "-I", str(out),
         *map(str, [HERE / "driver.c", CODE / "qcommon" / "q_math.c",
                    CODE / "qcommon" / "q_shared.c", *sources]),
         *flags, "-o", str(module), "-sALLOW_MEMORY_GROWTH", "-sENVIRONMENT=node", "-sNODERAWFS",
         "-sERROR_ON_UNDEFINED_SYMBOLS=0", "-sWARN_ON_UNDEFINED_SYMBOLS=0"],
        env=env, check=True)
    return module


def run(module: Path, cases: int, fault=0) -> str:
    r = subprocess.run(["node", str(module), str(fault), str(cases)], capture_output=True, text=True)
    if r.returncode or not r.stdout.endswith("done\n"):
        raise SystemExit(f"{module.name} failed:\n{r.stdout[-500:]}{r.stderr[-2000:]}")
    return r.stdout


def differences(output: str) -> int:
    return int(re.search(r"(\d+) differences", output).group(1))


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path, default=ROOT / "dist")  # unused: no maps needed
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/view-projection")
    ap.add_argument("--cases", type=int, default=200000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)
    (out / "projection.inc").write_text(extract())

    subprocess.run([str(ROOT / "binder" / "build.sh"), str(out / "rust")], env=env, check=True)
    with ThreadPoolExecutor(2) as pool:
        rust = pool.submit(build, out, "rust", [HERE / "faults.c", out / "rust" / "libidt3_binder.a"], env,
                           ["-Wl,--wrap=idt3_rs_projection_sides", "-Wl,--wrap=idt3_rs_projection_depth"])
        stub = pool.submit(build, out, "stub", [HERE / "stub.c"], env)
        rust, stub = rust.result(), stub.result()

        result = run(rust, args.cases)
        print(result, end="")
        ok = differences(result) == 0
        seen = list(map(int, result.splitlines()[-2].split(":")[-1].split()))
        if not all(seen):  # every kind of case has to occur
            print("not enough was tested")
            ok = False

        if args.negative_test:
            nothing = run(stub, FAULT_CASES)
            caught = differences(nothing) > 0
            ok &= caught
            print("negative test, library that finds nothing:", "caught" if caught else "MISSED")
            results = pool.map(lambda fault: run(rust, FAULT_CASES, fault), FAULTS)
            missed = [f for f, r in zip(FAULTS, results) if differences(r) == 0]
            print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("VIEW PROJECTION CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
