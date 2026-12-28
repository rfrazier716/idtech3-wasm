#!/usr/bin/env python3
"""Picture brightness check: rust/render (render::Brightness,
driven natively through drive.rs; E5 re-root) against the C tables,
R_GammaCorrect, R_LightScaleTexture and R_SetColorMappings of
renderergl2/tr_image.c (IDT3_C_BRIGHTNESS).

Cuts the C reference text out of tr_image.c and builds it with emcc
as before; the Rust arm is a native binary whose case generation
mirrors driver.c exactly. Compares, through a hash of every
compared byte string, the hardware gamma ramp, picture pixels in
all four cases and screenshot gamma, over a grid of
r_gamma/r_intensity settings (with out-of-range ones) and random
settings. --negative-test also shows that a library that answers
nothing (fault 10, stub.c semantics) is caught, and each fault 1-9
(faults.c semantics in drive.rs). No case or fault removed.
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
FAULTS = range(1, 10)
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

    names = RENAMED + ["s_gammatable", "s_intensitytable"]
    defs = "".join(f"#define {n} c_{n}\n" for n in names)
    undefs = "".join(f"#undef {n}\n" for n in names)
    return "#define IDT3_C_BRIGHTNESS\n" + defs + text + undefs + "#undef IDT3_C_BRIGHTNESS\n"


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


def run(module: Path, extra: int, fault=0) -> list[str]:
    argv = ["node", str(module)] if module.suffix == ".js" else [str(module)]
    r = subprocess.run([*argv, str(fault), str(extra)], capture_output=True, text=True)
    if r.returncode or not r.stdout.endswith("done\n"):
        raise SystemExit(f"{module.name} failed:\n{r.stdout[-500:]}{r.stderr[-2000:]}")
    return r.stdout.splitlines()


def differences(expected: list[str], got: list[str]) -> list[str]:
    found = [f"{a}  !=  {b}" for a, b in zip(expected, got) if a != b]
    if len(expected) != len(got):
        found.append(f"{len(expected)} lines != {len(got)} lines")
    return found

def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path, default=ROOT / "dist-debug")  # unused: no assets needed
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/picture-brightness")
    ap.add_argument("--settings", type=int, default=2000, help="random settings after the fixed grid")
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)
    (out / "brightness.inc").write_text(extract())

    with ThreadPoolExecutor(2) as pool:
        c = pool.submit(build, out, env)
        rust = pool.submit(build_rust, out, env)
        c, rust = c.result(), rust.result()
        stub = rust  # fault 10: does-nothing library

        expected, got = pool.map(lambda module: run(module, args.settings), (c, rust))
        found = differences(expected, got)
        print(f"{expected[-3]}, {expected[-2]}, {len(found)} differences")
        for line in found[:10]:
            print("  ", line)
        ok = not found

        if args.negative_test:
            reference = run(c, 0)
            nothing = run(stub, 0, 10)
            caught = bool(differences(reference, nothing))
            ok &= caught
            print("negative test, library that answers nothing:", "caught" if caught else "MISSED")
            results = pool.map(lambda fault: run(rust, 0, fault), FAULTS)
            missed = [f for f, r in zip(FAULTS, results) if not differences(reference, r)]
            print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("PICTURE BRIGHTNESS CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
