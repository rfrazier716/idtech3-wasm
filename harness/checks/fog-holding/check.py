#!/usr/bin/env python3
"""Fog holding check: rust/render (render::fog_holding, through binder/src/fog.rs) against
the C that finds which fog volume a sprite, a model frame or a polygon is in (IDT3_C_FOGNUM):
R_SpriteFogNum (tr_main.c), R_ComputeFogNum (tr_mesh.c), R_MDRComputeFogNum (tr_animation.c),
R_ComputeIQMFogNum (tr_model_iqm.c) and the fog part of RE_AddPolyToScene (tr_scene.c).

Cuts the functions out, builds each twice (the C reference, and the product's text, which
asks Rust) with emcc into one module with the Rust library, and compares the fog number
for 200,000 random cases (touching sides, infinity, NaN, no world, no world model).
--negative-test also shows that a library that finds no fog is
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
FAULTS = range(1, 9)
FAULT_CASES = 20000


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for checks."""
    extra = [Path.home() / ".cargo" / "bin"]
    for emsdk in (Path.home() / ".emsdk", Path.home() / "workspace" / "emsdk"):
        extra += [emsdk, emsdk / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


FUNCTIONS = [
    ("tr_main.c", "int R_SpriteFogNum"),
    ("tr_mesh.c", "int R_ComputeFogNum"),
    ("tr_animation.c", "int R_MDRComputeFogNum"),
    ("tr_model_iqm.c", "int R_ComputeIQMFogNum"),
    ("tr_scene.c", "void RE_AddPolyToScene"),
]


def extract() -> str:
    c, rust = [], []
    for file, head in FUNCTIONS:
        src = (CODE / "renderergl2" / file).read_text()
        m = re.search(re.escape(head) + r"\(.*?\n}\n", src, re.S)
        if not m:
            sys.exit(f"{head} not found in {file}")
        body, name = m.group(0), head.split()[1]
        if "IDT3_C_FOGNUM" not in body:
            sys.exit(f"{name} does not ask Rust")
        c.append(body.replace(name, "c_" + name, 1))
        rust.append(body.replace(name, "rust_" + name, 1))
    return "\n".join(["#define IDT3_C_FOGNUM", *c, "#undef IDT3_C_FOGNUM", *rust])


def build(out: Path, name: str, sources, env, flags=()) -> Path:
    module = out / f"{name}.js"
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", "-I", str(CODE), "-I", str(out), "-sUSE_SDL=2",
         *map(str, [HERE / "driver.c", CODE / "qcommon" / "q_math.c",
                    CODE / "qcommon" / "q_shared.c", CODE / "renderergl2" / "tr_extramath.c", *sources]),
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
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/fog-holding")
    ap.add_argument("--cases", type=int, default=200000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)
    (out / "holding.inc").write_text(extract())

    subprocess.run([str(ROOT / "binder" / "build.sh"), str(out / "rust")], env=env, check=True)
    with ThreadPoolExecutor(2) as pool:
        rust = pool.submit(build, out, "rust", [HERE / "faults.c", out / "rust" / "libidt3_binder.a"],
                           env, ["-Wl,--wrap=idt3_rs_fog_holding_ball", "-Wl,--wrap=idt3_rs_fog_holding_frame", "-Wl,--wrap=idt3_rs_fog_holding_poly"])
        stub = pool.submit(build, out, "stub", [HERE / "stub.c"], env)
        rust, stub = rust.result(), stub.result()

        result = run(rust, args.cases)
        print(result, end="")
        ok = differences(result) == 0
        counts = dict(line.split(": ") for line in result.splitlines() if ": " in line)
        if not (int(counts["odd values"]) and int(counts["inside a fog"])):
            print("not enough was tested")
            ok = False

        if args.negative_test:
            nothing = run(stub, FAULT_CASES)
            caught = differences(nothing) > 0
            ok &= caught
            print("negative test, library that finds no fog:", "caught" if caught else "MISSED")
            results = pool.map(lambda fault: run(rust, FAULT_CASES, fault), FAULTS)
            missed = [f for f, r in zip(FAULTS, results) if differences(r) == 0]
            print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("FOG HOLDING CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
