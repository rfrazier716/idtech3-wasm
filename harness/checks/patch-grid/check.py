#!/usr/bin/env python3
"""Curved patch grid check: rust/render (render::PatchGrid and
render::mesh_normals, driven natively through drive.rs; E5
re-root) against the C R_SubdividePatchToGrid and MakeMeshNormals
in renderergl2/tr_curve.c (built without IDT3_RUST_CURVE).

Builds the C reference text of tr_curve.c with emcc as before,
against a cut-down tr_local.h. The C arm writes each case's control
points bit for bit to a stream (its generation uses cos/sin, so it
is not mirrored) and prints a hash of every compared field; the
Rust arm is a native binary that reads the stream, cuts the grid,
and does the same work the product text around the crate does.
Compares grids through those hashes on random patches (flat, bent,
cylinders that wrap, random, points on top of each other, all in
one place, NaN), six r_subdivisions values, up to the grid size
limit, and a line inserted for stitching after each.
--negative-test also shows that a library that cuts nothing
(fault 11, stub.c semantics) is caught, and each fault 1-10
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
    """tr_curve.c beside the cut-down header, its functions renamed."""
    src = (CODE / "renderergl2" / "tr_curve.c").read_text()
    if "IDT3_RUST_CURVE" not in src:
        sys.exit("tr_curve.c has no IDT3_RUST_CURVE block")
    text = src
    for name in RENAMES:
        text = re.sub(rf"\b{name}\b", f"c_{name[2:]}", text)
    path = out / "curve_c.c"
    path.write_text(text)
    return [path]


def build(out: Path, env) -> Path:
    module = out / "c.js"
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", "-I", str(HERE), "-I", str(CODE),
         *map(str, [HERE / "driver.c", CODE / "qcommon" / "q_math.c", CODE / "qcommon" / "q_shared.c",
                    *texts(out)]),
         "-o", str(module), "-sALLOW_MEMORY_GROWTH", "-sSTACK_SIZE=4MB", "-sENVIRONMENT=node",
         "-sNODERAWFS", "-sERROR_ON_UNDEFINED_SYMBOLS=0", "-sWARN_ON_UNDEFINED_SYMBOLS=0"],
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


def run_c(module: Path, stream: Path, cases: int) -> list[str]:
    r = subprocess.run(["node", str(module), str(stream), str(cases)],
                       capture_output=True, text=True)
    if r.returncode or not r.stdout.endswith("done\n"):
        raise SystemExit(f"{module.name} failed:\n{r.stdout[-500:]}{r.stderr[-2000:]}")
    return r.stdout.splitlines()


def run_rust(module: Path, stream: Path, fault=0) -> list[str]:
    r = subprocess.run([str(module), str(stream), str(fault)],
                       capture_output=True, text=True)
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
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/patch-grid")
    ap.add_argument("--cases", type=int, default=20000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)

    with ThreadPoolExecutor(2) as pool:
        c = pool.submit(build, out, env)
        rust = pool.submit(build_rust, out, env)
        c, rust = c.result(), rust.result()
        stub = rust  # fault 11: cuts nothing

        stream = out / "cases.stream"
        expected = run_c(c, stream, args.cases)
        got = run_rust(rust, stream)
        found = differences(expected, got)
        print(f"{expected[-3]}, {len(found)} differences")
        for line in found[:10]:
            print("  ", line)
        print(expected[-2])
        ok = not found
        seen = list(map(int, expected[-2].split(":")[-1].split()))
        if not all(seen):  # every kind of case has to occur
            print("not enough was tested")
            ok = False

        if args.negative_test:
            fault_stream = out / "fault.stream"
            reference = run_c(c, fault_stream, FAULT_CASES)
            nothing = run_rust(stub, fault_stream, 11)
            caught = bool(differences(reference, nothing))
            ok &= caught
            print("negative test, library that cuts nothing:", "caught" if caught else "MISSED")
            with ThreadPoolExecutor(4) as faults:
                results = list(faults.map(lambda fault: run_rust(rust, fault_stream, fault), FAULTS))
            missed = [f for f, r in zip(FAULTS, results) if not differences(reference, r)]
            print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("PATCH GRID CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
