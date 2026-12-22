#!/usr/bin/env python3
"""Flare sight check: rust/render (render::sight, through binder/src/flare.rs)
against the C R_FlareSighting in renderergl2/tr_flares.c (IDT3_C_FLARE).

Cuts the function out of tr_flares.c, builds it twice (the C reference, and the
product's text, which asks Rust) with emcc into one module with the Rust library, and
compares matrix and planes bit for bit for 200,000 random cases (infinity, NaN).
--negative-test also shows that a library that writes zeros is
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
    src = (CODE / "renderergl2" / "tr_flares.c").read_text()
    main = (CODE / "renderergl2" / "tr_main.c").read_text()
    func = re.search(r"static qboolean R_FlareSighting\(.*?\n}\n", src, re.S)
    decl = re.search(r"#if defined\( __wasm__ \) && !defined\( IDT3_C_FLARE \)[^\n]*\nint idt3_rs_flare_sight.*?#endif\n", src, re.S)
    if not (func and decl):
        sys.exit("R_FlareSighting or the declaration not found in tr_flares.c")
    helpers = [re.search(r"void R_Transform%s\(.*?\n}\n" % n, main, re.S) for n in ("ModelToClip", "ClipToWindow")]
    if not all(helpers):
        sys.exit("R_TransformModelToClip or R_TransformClipToWindow not found in tr_main.c")
    body = func.group(0)
    if "IDT3_C_FLARE" not in body:
        sys.exit("R_FlareSighting does not ask Rust")
    return "\n".join([
        *(h.group(0) for h in helpers), decl.group(0),
        "#define IDT3_C_FLARE", body.replace("R_FlareSighting", "c_R_FlareSighting", 1), "#undef IDT3_C_FLARE",
        body.replace("R_FlareSighting", "rust_R_FlareSighting", 1)])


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
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/flare-sight")
    ap.add_argument("--cases", type=int, default=200000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)
    (out / "sight.inc").write_text(extract())

    subprocess.run([str(ROOT / "binder" / "build.sh"), str(out / "rust")], env=env, check=True)
    with ThreadPoolExecutor(2) as pool:
        rust = pool.submit(build, out, "rust", [HERE / "faults.c", out / "rust" / "libidt3_binder.a"],
                           env, ["-Wl,--wrap=idt3_rs_flare_sight"])
        stub = pool.submit(build, out, "stub", [HERE / "stub.c"], env)
        rust, stub = rust.result(), stub.result()

        result = run(rust, args.cases)
        print(result, end="")
        ok = differences(result) == 0
        seen = int(re.search(r"seen: (\d+)", result).group(1))
        if not int(re.search(r"odd values: (\d+)", result).group(1)) or seen < 1000 or seen > args.cases - 1000:
            print("not enough was tested")
            ok = False

        if args.negative_test:
            nothing = run(stub, FAULT_CASES)
            caught = differences(nothing) > 0
            ok &= caught
            print("negative test, library that writes zeros:", "caught" if caught else "MISSED")
            results = pool.map(lambda fault: run(rust, FAULT_CASES, fault), FAULTS)
            missed = [f for f, r in zip(FAULTS, results) if differences(r) == 0]
            print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("FLARE SIGHT CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
