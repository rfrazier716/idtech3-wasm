#!/usr/bin/env python3
"""Picture brightness check: rust/render (render::Brightness, through
binder/src/brightness.rs) against the C tables, R_GammaCorrect, R_LightScaleTexture
and R_SetColorMappings of renderergl2/tr_image.c (IDT3_C_BRIGHTNESS).

Cuts them out of tr_image.c, builds them twice (the C reference, and the product's
text, which asks Rust) with emcc into one module with the Rust library, and compares
bit for bit the hardware gamma ramp, picture pixels in all four cases and screenshot
gamma, over a grid of r_gamma/r_intensity settings (with out-of-range ones) and
random settings. --negative-test also shows that a library that answers nothing is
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
FAULTS = range(1, 10)
SYMBOLS = ["new", "ramp", "screen", "picture"]
RENAMED = ["R_GammaCorrect", "R_LightScaleTexture", "R_SetColorMappings"]


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for checks."""
    extra = [Path.home() / ".cargo" / "bin"]
    for emsdk in (Path.home() / ".emsdk", Path.home() / "workspace" / "emsdk"):
        extra += [emsdk, emsdk / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


def extract() -> str:
    src = (CODE / "renderergl2" / "tr_image.c").read_text()
    head = re.search(r"#if defined\( __wasm__ \) && !defined\( IDT3_C_BRIGHTNESS \)[^\n]*\n.*?#endif\n", src, re.S)
    funcs = [re.search(rf"\nvoid\s+{name}\s*\(.*?\n}}\n", src, re.S) for name in RENAMED]
    if not head or not all(funcs):
        sys.exit("the brightness tables or functions were not found in tr_image.c")
    text = head.group(0) + "".join(f.group(0) for f in funcs)
    if text.count("IDT3_C_BRIGHTNESS") < 4:
        sys.exit("tr_image.c does not ask Rust for picture brightness")

    def side(prefix: str, reference: bool) -> str:
        names = RENAMED + (["s_gammatable", "s_intensitytable"] if reference else ["s_brightness"])
        defs = "".join(f"#define {n} {prefix}_{n}\n" for n in names)
        undefs = "".join(f"#undef {n}\n" for n in names)
        flag = ("#define IDT3_C_BRIGHTNESS\n", "#undef IDT3_C_BRIGHTNESS\n") if reference else ("", "")
        return flag[0] + defs + text + undefs + flag[1]

    return side("c", True) + side("rust", False)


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


def run(module: Path, extra: int, fault=0) -> str:
    r = subprocess.run(["node", str(module), str(fault), str(extra)], capture_output=True, text=True)
    if r.returncode or not r.stdout.endswith("done\n"):
        raise SystemExit(f"{module.name} failed:\n{r.stdout[-500:]}{r.stderr[-2000:]}")
    return r.stdout


def differences(output: str) -> int:
    return int(re.search(r"(\d+) differences", output).group(1))


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path, default=ROOT / "dist")  # unused: no assets needed
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/picture-brightness")
    ap.add_argument("--settings", type=int, default=2000, help="random settings after the fixed grid")
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)
    (out / "brightness.inc").write_text(extract())

    subprocess.run([str(ROOT / "binder" / "build.sh"), str(out / "rust")], env=env, check=True)
    wraps = [f"-Wl,--wrap=idt3_rs_brightness_{s}" for s in SYMBOLS]
    with ThreadPoolExecutor(2) as pool:
        rust = pool.submit(build, out, "rust", [HERE / "faults.c", out / "rust" / "libidt3_binder.a"],
                           env, wraps)
        stub = pool.submit(build, out, "stub", [HERE / "stub.c"], env)
        rust, stub = rust.result(), stub.result()

        result = run(rust, args.settings)
        print(result, end="")
        ok = differences(result) == 0

        if args.negative_test:
            nothing = run(stub, 0)
            caught = differences(nothing) > 0
            ok &= caught
            print("negative test, library that answers nothing:", "caught" if caught else "MISSED")
            results = pool.map(lambda fault: run(rust, 0, fault), FAULTS)
            missed = [f for f, r in zip(FAULTS, results) if differences(r) == 0]
            print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("PICTURE BRIGHTNESS CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
