#!/usr/bin/env python3
"""Picture shrinking check: rust/render (render::stretch and render::Halver, through
binder/src/shrink.rs) against ResampleTexture, R_MipMapsRGB and R_MipMapNormalHeight of
renderergl2/tr_image.c (IDT3_C_SHRINK).

Cuts them out of tr_image.c, builds them twice (the C reference, and the product's text,
which asks Rust) with emcc into one module with the Rust library, and compares bit for bit
colour halving, normal-map halving (plain and swizzled) and stretching over even, odd, thin
and single-pixel sizes. --negative-test also shows that a library that answers nothing is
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
FAULTS = range(1, 8)
SYMBOLS = ["halver_halve", "picture_stretch"]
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
    src = (CODE / "renderergl2" / "tr_image.c").read_text()
    head = re.search(r"#if defined\( __wasm__ \) && !defined\( IDT3_C_SHRINK \)[^\n]*\n.*?#endif\n", src, re.S)
    funcs = [re.search(rf"\nstatic void\s+{name}\s*\(.*?\n#endif\n", src, re.S) for name in RENAMED]
    if not head or not all(funcs):
        sys.exit("the shrinking functions were not found in tr_image.c")
    text = head.group(0) + "".join(f.group(0) for f in funcs)
    if text.count("IDT3_C_SHRINK") < 4:
        sys.exit("tr_image.c does not ask Rust for picture shrinking")

    def side(prefix: str, reference: bool) -> str:
        names = RENAMED + ([] if reference else ["s_halver", "AskRustToHalve"])
        defs = "".join(f"#define {n} {prefix}_{n}\n" for n in names)
        undefs = "".join(f"#undef {n}\n" for n in names)
        flag = ("#define IDT3_C_SHRINK\n", "#undef IDT3_C_SHRINK\n") if reference else ("", "")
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
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/picture-shrink")
    ap.add_argument("--cases", type=int, default=2000, help="random sizes after the fixed grid")
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)
    (out / "shrink.inc").write_text(extract())

    subprocess.run([str(ROOT / "binder" / "build.sh"), str(out / "rust")], env=env, check=True)
    wraps = [f"-Wl,--wrap=idt3_rs_{s}" for s in SYMBOLS]
    with ThreadPoolExecutor(2) as pool:
        rust = pool.submit(build, out, "rust", [HERE / "faults.c", out / "rust" / "libidt3_binder.a"],
                           env, wraps)
        stub = pool.submit(build, out, "stub", [HERE / "stub.c"], env)
        rust, stub = rust.result(), stub.result()

        result = run(rust, args.cases)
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
    print("PICTURE SHRINK CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
