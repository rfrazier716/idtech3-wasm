#!/usr/bin/env python3
"""Fog holding check: rust/render (render::fog_holding with
render::Extent, driven natively through drive.rs; E5 re-root)
against the C that finds which fog volume a sprite, a model frame
or a polygon is in (IDT3_C_FOGNUM): R_SpriteFogNum (tr_main.c),
R_ComputeFogNum (tr_mesh.c), R_MDRComputeFogNum (tr_animation.c),
R_ComputeIQMFogNum (tr_model_iqm.c) and the fog part of
RE_AddPolyToScene (tr_scene.c).

Cuts the five C functions out and builds that arm with emcc; the
Rust arm is a native binary whose case generation mirrors driver.c
exactly and which replicates the product callers' guards and
assembly around the crate call. Both print the fog number for
200,000 random cases (touching sides, infinity, NaN, no world, no
world model). Same cases, same faults 1-8 (faults.c semantics in
drive.rs), same does-nothing negative (fault 9, stub.c
semantics). No case or fault removed.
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
FAULTS = range(1, 9)
STUB_FAULT = 9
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
    c = []
    for file, head in FUNCTIONS:
        src = (CODE / "renderergl2" / file).read_text()
        m = re.search(re.escape(head) + r"\(.*?\n}\n", src, re.S)
        if not m:
            sys.exit(f"{head} not found in {file}")
        body, name = m.group(0), head.split()[1]
        if "IDT3_C_FOGNUM" not in body:
            sys.exit(f"{name} does not ask Rust")
        c.append(body.replace(name, "c_" + name, 1))
    return "\n".join(["#define IDT3_C_FOGNUM", *c])


def build(out: Path, env) -> Path:
    module = out / "c.js"
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", "-I", str(CODE), "-I", str(out), "-sUSE_SDL=2",
         *map(str, [HERE / "driver.c", CODE / "qcommon" / "q_math.c",
                    CODE / "qcommon" / "q_shared.c", CODE / "renderergl2" / "tr_extramath.c"]),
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


def differences(expected: list[str], got: list[str]) -> list[str]:
    found = [f"{a}  !=  {b}" for a, b in zip(expected, got) if a != b]
    if len(expected) != len(got):
        found.append(f"{len(expected)} lines != {len(got)} lines")
    return found


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path, default=ROOT / "dist-debug")  # unused: no maps needed
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/fog-holding")
    ap.add_argument("--cases", type=int, default=200000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)
    (out / "holding.inc").write_text(extract())

    with ThreadPoolExecutor(2) as pool:
        c = pool.submit(build, out, env)
        rust = pool.submit(build_rust, out, env)
        c, rust = c.result(), rust.result()

        expected, got = pool.map(lambda module: run(module, args.cases), (c, rust))
        found = differences(expected, got)
        print(f"{args.cases} cases, {len(found)} differences")
        for line in found[:10]:
            print("  ", line)
        print(expected[-3])
        print(expected[-2])
        ok = not found
        if not int(expected[-3].split(":")[1]) or not int(expected[-2].split(":")[1]):
            print("not enough was tested")
            ok = False

        if args.negative_test:
            reference = run(c, FAULT_CASES)
            nothing = run(rust, FAULT_CASES, STUB_FAULT)
            caught = bool(differences(reference, nothing))
            ok &= caught
            print("negative test, library that finds no fog:", "caught" if caught else "MISSED")
            results = pool.map(lambda fault: run(rust, FAULT_CASES, fault), FAULTS)
            missed = [f for f, r in zip(FAULTS, results) if not differences(reference, r)]
            print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("FOG HOLDING CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
