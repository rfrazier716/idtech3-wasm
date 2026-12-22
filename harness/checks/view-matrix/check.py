#!/usr/bin/env python3
"""View matrix check: rust/render (render::Camera, through binder/src/viewpoint.rs)
against the C R_RotateForViewer, myGlMultMatrix and s_flipMatrix in renderergl2/tr_main.c
(IDT3_C_VIEWPOINT).

Cuts the functions out of tr_main.c, builds the function twice (the C reference, and the
product's text, which asks Rust) with emcc into one module with the Rust library, and
compares tr.or and the view's world orientation bit for bit for 200,000 random cameras
(odd axes, infinity and NaN).
--negative-test also shows that a library that returns a zero matrix is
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


def extract() -> str:
    src = (CODE / "renderergl2" / "tr_main.c").read_text()
    flip = re.search(r"static float\s+s_flipMatrix\[16\] = \{.*?\n};\n", src, re.S)
    mult = re.search(r"void myGlMultMatrix\(.*?\n}\n", src, re.S)
    view = re.search(r"void R_RotateForViewer \(void\).*?\n}\n", src, re.S)
    decl = re.search(r"#if defined\( __wasm__ \) && !defined\( IDT3_C_VIEWPOINT \)[^\n]*\nvoid idt3_rs_view_matrix.*?#endif\n", src, re.S)
    if not (flip and mult and view and decl):
        sys.exit("s_flipMatrix, myGlMultMatrix, R_RotateForViewer or the declaration not found in tr_main.c")
    body = view.group(0)
    if "IDT3_C_VIEWPOINT" not in body:
        sys.exit("R_RotateForViewer does not ask Rust")
    return "\n".join([
        decl.group(0), flip.group(0), mult.group(0),
        "#define IDT3_C_VIEWPOINT", body.replace("R_RotateForViewer", "c_RotateForViewer", 1), "#undef IDT3_C_VIEWPOINT",
        body.replace("R_RotateForViewer", "rust_RotateForViewer", 1)])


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
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/view-matrix")
    ap.add_argument("--cases", type=int, default=200000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)
    (out / "view.inc").write_text(extract())

    subprocess.run([str(ROOT / "binder" / "build.sh"), str(out / "rust")], env=env, check=True)
    with ThreadPoolExecutor(2) as pool:
        rust = pool.submit(build, out, "rust", [HERE / "faults.c", out / "rust" / "libidt3_binder.a"],
                           env, ["-Wl,--wrap=idt3_rs_view_matrix"])
        stub = pool.submit(build, out, "stub", [HERE / "stub.c"], env)
        rust, stub = rust.result(), stub.result()

        result = run(rust, args.cases)
        print(result, end="")
        ok = differences(result) == 0
        seen = int(result.splitlines()[-2].split(":")[1])
        if not seen:  # odd values have to occur
            print("not enough was tested")
            ok = False

        if args.negative_test:
            nothing = run(stub, FAULT_CASES)
            caught = differences(nothing) > 0
            ok &= caught
            print("negative test, library that returns a zero matrix:", "caught" if caught else "MISSED")
            results = pool.map(lambda fault: run(rust, FAULT_CASES, fault), FAULTS)
            missed = [f for f, r in zip(FAULTS, results) if differences(r) == 0]
            print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("VIEW MATRIX CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
