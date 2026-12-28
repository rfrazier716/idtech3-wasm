#!/usr/bin/env python3
"""Box view check: rust/render (render::through_box, driven natively
through drive.rs; E5 re-root) against the C R_SetupProjectionOrtho in
renderergl2/tr_main.c (IDT3_C_ORTHO).

Cuts the C function out of tr_main.c and builds it with emcc; the Rust
arm is a native binary whose case generation mirrors driver.c exactly
and which applies the C shim's plane type, sign bits and flag.
Compares matrix, planes and flags bit for bit for 200,000 random
cases (either box corner order, infinity, NaN, zero). Same cases,
same faults 1-8 (faults.c semantics in drive.rs), same does-nothing
negative (fault 9, stub.c semantics: writes nothing). No case or
fault removed.
"""
import argparse
import os
import re
import shutil
import subprocess
import tempfile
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

def extract() -> str:
    src = (CODE / "renderergl2" / "tr_main.c").read_text()
    func = re.search(r"void R_SetupProjectionOrtho\(.*?\n}\n", src, re.S)
    if not func:
        sys.exit("R_SetupProjectionOrtho not found in tr_main.c")
    body = func.group(0)
    if "IDT3_C_ORTHO" not in body:
        sys.exit("R_SetupProjectionOrtho does not ask Rust")
    return "\n".join([
        "#define IDT3_C_ORTHO",
        body.replace("R_SetupProjectionOrtho", "c_R_SetupProjectionOrtho", 1),
        "#undef IDT3_C_ORTHO"])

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
    if module.suffix != ".js":
        r = subprocess.run([str(module), str(fault), str(cases)],
                           capture_output=True, text=True)
        text = r.stdout
    else:
        # The C arm writes its answers to a file: node queues stdout
        # writes while the wasm runs, and 200,000 long lines would
        # fill its heap before any of them drain.
        with tempfile.NamedTemporaryFile(suffix=".txt", delete=False) as f:
            path = Path(f.name)
        try:
            r = subprocess.run(["node", str(module), str(fault), str(cases), str(path)],
                               capture_output=True, text=True)
            text = path.read_text()
        finally:
            path.unlink(missing_ok=True)
    if r.returncode or not text.endswith("done\n"):
        raise SystemExit(f"{module.name} failed:\n{text[-500:]}{r.stderr[-2000:]}")
    return text.splitlines()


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
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/box-view")
    ap.add_argument("--cases", type=int, default=200000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)
    (out / "ortho.inc").write_text(extract())

    with ThreadPoolExecutor(2) as pool:
        c = pool.submit(build, out, env)
        rust = pool.submit(build_rust, out, env)
        c, rust = c.result(), rust.result()

        expected, got = pool.map(lambda module: run(module, args.cases), (c, rust))
        count, found = differences(expected, got)
        print(f"{args.cases} cases, {count} differences")
        for line in found:
            print("  ", line)
        print(expected[-2])
        ok = count == 0
        if not int(expected[-2].split(":")[1]):  # odd values have to occur
            print("not enough was tested")
            ok = False

        if args.negative_test:
            reference = run(c, FAULT_CASES)
            nothing = run(rust, FAULT_CASES, STUB_FAULT)
            caught = differences(reference, nothing)[0] > 0
            ok &= caught
            print("negative test, library that writes zeros:", "caught" if caught else "MISSED")
            results = pool.map(lambda fault: run(rust, FAULT_CASES, fault), FAULTS)
            missed = [f for f, r in zip(FAULTS, results) if differences(reference, r)[0] == 0]
            print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("BOX VIEW CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
