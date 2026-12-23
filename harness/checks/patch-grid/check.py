#!/usr/bin/env python3
"""Curved patch grid check: rust/render (render::PatchGrid and render::mesh_normals,
through binder/src/patch.rs) against the C R_SubdividePatchToGrid and MakeMeshNormals
in renderergl2/tr_curve.c (built without IDT3_RUST_CURVE).

Builds tr_curve.c twice with emcc, the C reference (no define) and the product's
text that asks Rust (IDT3_RUST_CURVE, as renderer_gl2.cmake sets it), against a cut-down tr_local.h, into one module with the Rust
library, and compares grids bit for bit on random patches (flat, bent, cylinders that
wrap, random, points on top of each other, all in one place, NaN), six r_subdivisions
values, up to the grid size limit, and a line inserted for stitching after each.
--negative-test also shows that a library that cuts nothing is caught, and each of a
list of faults (faults.c).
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
FAULTS = range(1, 11)
FAULT_CASES = 3000
RENAMES = ["R_SubdividePatchToGrid", "R_GridInsertColumn", "R_GridInsertRow", "R_CreateSurfaceGridMesh"]


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for checks."""
    extra = [Path.home() / ".cargo" / "bin"]
    for emsdk in (Path.home() / ".emsdk", Path.home() / "workspace" / "emsdk"):
        extra += [emsdk, emsdk / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


def texts(out: Path):
    """tr_curve.c twice beside the cut-down header, its functions renamed."""
    src = (CODE / "renderergl2" / "tr_curve.c").read_text()
    if "IDT3_RUST_CURVE" not in src:
        sys.exit("tr_curve.c has no IDT3_RUST_CURVE block")
    made = []
    for prefix, flag in (("c", ""), ("rust", "#define IDT3_RUST_CURVE\n")):
        text = src
        for name in RENAMES:
            text = re.sub(rf"\b{name}\b", f"{prefix}_{name[2:]}", text)
        path = out / f"curve_{prefix}.c"
        path.write_text(flag + text)
        made.append(path)
    return made


def build(out: Path, name: str, sources, env, flags=()) -> Path:
    module = out / f"{name}.js"
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", "-I", str(HERE), "-I", str(CODE),
         *map(str, [HERE / "driver.c", CODE / "qcommon" / "q_math.c", CODE / "qcommon" / "q_shared.c",
                    *texts(out), *sources]),
         *flags, "-o", str(module), "-sALLOW_MEMORY_GROWTH", "-sSTACK_SIZE=4MB", "-sENVIRONMENT=node",
         "-sNODERAWFS", "-sERROR_ON_UNDEFINED_SYMBOLS=0", "-sWARN_ON_UNDEFINED_SYMBOLS=0"],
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
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/patch-grid")
    ap.add_argument("--cases", type=int, default=20000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)

    subprocess.run([str(ROOT / "binder" / "build.sh"), str(out / "rust")], env=env, check=True)
    rust = build(out, "rust", [HERE / "faults.c", out / "rust" / "libidt3_binder.a"], env,
                 ["-Wl,--wrap=idt3_rs_patch_grid", "-Wl,--wrap=idt3_rs_patch_normals"])
    result = run(rust, args.cases)
    print(result, end="")
    ok = differences(result) == 0
    seen = list(map(int, result.splitlines()[-2].split(":")[-1].split()))
    if not all(seen):  # every kind of case has to occur
        print("not enough was tested")
        ok = False

    if args.negative_test:
        stub = build(out, "stub", [HERE / "stub.c"], env)
        nothing = run(stub, FAULT_CASES)
        caught = differences(nothing) > 0
        ok &= caught
        print("negative test, library that cuts nothing:", "caught" if caught else "MISSED")
        with ThreadPoolExecutor(4) as pool:
            results = list(pool.map(lambda fault: run(rust, FAULT_CASES, fault), FAULTS))
        missed = [f for f, r in zip(FAULTS, results) if differences(r) == 0]
        print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
              + (f", missed {missed}" if missed else ""))
        ok &= not missed
    print("PATCH GRID CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
