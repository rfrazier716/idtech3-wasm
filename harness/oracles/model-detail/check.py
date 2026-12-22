#!/usr/bin/env python3
"""Model level of detail oracle: rust/render (render::Detail, through
binder/src/detail.rs) against the C R_ComputeLOD and ProjectRadius in
renderergl2/tr_mesh.c (IDT3_C_LOD).

Cuts both R_ComputeLOD texts (the product's, which asks Rust, and the C
reference) and ProjectRadius out of tr_mesh.c, builds them with emcc into one
module with the Rust library, so ri.ftol is the Wasm build's lrintf, and
compares the level chosen for 200,000 random MD3 and MDR models, views and
settings (behind the eye, on the eye plane, no size, odd matrices, NaN and
infinity, r_lodscale above 20 and below 0, large r_lodbias, 0 to 8 levels).
--negative-test also shows that a library that always answers 0 is caught,
and each of a list of faults (faults.c).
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
    """PATH with emcc and cargo; the gate does not source emsdk for oracles."""
    extra = [Path.home() / ".cargo" / "bin"]
    for emsdk in (Path.home() / ".emsdk", Path.home() / "workspace" / "emsdk"):
        extra += [emsdk, emsdk / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


def extract() -> str:
    src = (CODE / "renderergl2" / "tr_mesh.c").read_text()
    project = re.search(r"static float ProjectRadius\(.*?\n}\n", src, re.S)
    product = re.search(r"#if defined\( __wasm__ \) && !defined\( IDT3_C_LOD \)\n(.*?)#else\n"
                        r"(int R_ComputeLOD\(.*?\n\treturn lod;\n}\n)", src, re.S)
    if not project or not product:
        sys.exit("ProjectRadius or the two R_ComputeLOD not found in tr_mesh.c")
    rust = product.group(1).replace("int R_ComputeLOD(", "static int rust_ComputeLOD(")
    c = product.group(2).replace("int R_ComputeLOD(", "static int c_ComputeLOD(")
    return "\n".join([project.group(0), c, rust])


def build(out: Path, name: str, sources, env, flags=()) -> Path:
    module = out / f"{name}.js"
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", "-I", str(CODE), "-I", str(out), "-sUSE_SDL=2",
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
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/model-detail")
    ap.add_argument("--cases", type=int, default=200000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)
    (out / "lod.inc").write_text(extract())

    subprocess.run([str(ROOT / "binder" / "build.sh"), str(out / "rust")], env=env, check=True)
    with ThreadPoolExecutor(2) as pool:
        rust = pool.submit(build, out, "rust", [HERE / "faults.c", out / "rust" / "libidt3_binder.a"],
                           env, ["-Wl,--wrap=idt3_rs_model_detail"])
        stub = pool.submit(build, out, "stub", [HERE / "stub.c"], env)
        rust, stub = rust.result(), stub.result()

        result = run(rust, args.cases)
        print(result, end="")
        ok = differences(result) == 0
        seen = list(map(int, result.splitlines()[-2].split(":")[1].split()))
        if not all(seen):  # every level and the eye plane have to occur
            print("not enough was tested")
            ok = False

        if args.negative_test:
            nothing = run(stub, FAULT_CASES)
            caught = differences(nothing) > 0
            ok &= caught
            print("negative test, library that always answers 0:", "caught" if caught else "MISSED")
            results = pool.map(lambda fault: run(rust, FAULT_CASES, fault), FAULTS)
            missed = [f for f, r in zip(FAULTS, results) if differences(r) == 0]
            print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("MODEL DETAIL ORACLE:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
