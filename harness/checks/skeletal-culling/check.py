#!/usr/bin/env python3
"""Skeletal model culling check: rust/render
(render::Frustum::model_staged, driven natively through drive.rs;
E5 re-root) against the C R_MDRCullModel (tr_animation.c) and
R_CullIQM (tr_model_iqm.c), kept under IDT3_C_CULL; answers and
r_speeds counters.

Builds the C arm with emcc as before; the Rust arm is a native binary
whose case generation mirrors driver.c exactly and which applies the
C shims' counters and IQM box-only case. Compares every MDR and IQM
answer and the twelve counters for 200,000 random views, each of an
MDR (frames strided by their bones) and an IQM (with and without
boxes), with axial and slanted planes, four or five of them, scaled
and rotated poses, coordinates beyond ClearBounds' 99999, r_nocull.
Same cases, same faults 1-11 (faults.c semantics in drive.rs), same
does-nothing negative (fault 12, stub.c semantics: everything In).
No case or fault removed.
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
FAULTS = range(1, 12)
STUB_FAULT = 12
FAULT_CASES = 20000


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for checks."""
    extra = [Path.home() / ".cargo" / "bin"]
    for emsdk in (Path.home() / ".emsdk", Path.home() / "workspace" / "emsdk"):
        extra += [emsdk, emsdk / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


def build(out: Path, env) -> Path:
    module = out / "c.js"
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", "-I", str(CODE), "-sUSE_SDL=2",
         *map(str, [HERE / "driver.c", CODE / "qcommon" / "q_math.c",
                    CODE / "qcommon" / "q_shared.c"]),
         "-DIDT3_C_CULL",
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


def differences(expected: list[str], got: list[str]) -> tuple[int, list[str]]:
    found = []
    count = 0
    for a, b in zip(expected, got):
        if a != b:
            count += 1
            if len(found) < 10:
                found.append(f"{a[:160]}  !=  {b[:160]}")
    if len(expected) != len(got):
        count += 1
        found.append(f"{len(expected)} lines != {len(got)} lines")
    return count, found


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path, default=ROOT / "dist-debug")  # unused: no maps needed
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/skeletal-culling")
    ap.add_argument("--queries", type=int, default=200000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)

    with ThreadPoolExecutor(2) as pool:
        c = pool.submit(build, out, env)
        rust = pool.submit(build_rust, out, env)
        c, rust = c.result(), rust.result()

        expected, got = pool.map(lambda module: run(module, args.queries), (c, rust))
        count, found = differences(expected, got)
        print(f"{args.queries} queries, {count} differences")
        for line in found:
            print("  ", line)
        summary = expected[-3:-1]
        print("\n".join(summary))
        ok = count == 0
        for line in summary:  # every answer has to occur
            nums = list(map(int, re.findall(r"\d+", line)))
            if not all(nums):
                print("not enough was tested:", line)
                ok = False

        if args.negative_test:
            reference = run(c, FAULT_CASES)
            nothing = run(rust, FAULT_CASES, STUB_FAULT)
            caught = differences(reference, nothing)[0] > 0
            ok &= caught
            print("negative test, library that sees everything:", "caught" if caught else "MISSED")
            results = pool.map(lambda fault: run(rust, FAULT_CASES, fault), FAULTS)
            missed = [f for f, r in zip(FAULTS, results) if differences(reference, r)[0] == 0]
            print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("SKELETAL CULLING CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
