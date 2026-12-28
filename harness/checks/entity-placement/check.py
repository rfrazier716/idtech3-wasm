#!/usr/bin/env python3
"""Entity placement check: rust/render (render::Entity::seen_from,
driven natively through drive.rs; E5 re-root) against the C
R_RotateForEntity and myGlMultMatrix in renderergl2/tr_main.c
(IDT3_C_PLACEMENT).

Cuts both C functions out of tr_main.c and builds them with emcc; the
Rust arm is a native binary whose case generation mirrors driver.c
exactly and which applies the C shim's copy and sprite case. Compares
all of the orientation bit for bit for 200,000 random entities and
views (scaled axes, a zero first axis, infinity and NaN, sprites that
only take the world's). Same cases, same faults 1-10 (faults.c
semantics in drive.rs), same does-nothing negative (fault 11, stub.c
semantics: places everything at the origin). No case or fault removed.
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
FAULTS = range(1, 11)
STUB_FAULT = 11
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
    mult = re.search(r"void myGlMultMatrix\(.*?\n}\n", src, re.S)
    entity = re.search(r"void R_RotateForEntity\(.*?\n}\n", src, re.S)
    if not (mult and entity):
        sys.exit("myGlMultMatrix or R_RotateForEntity not found in tr_main.c")
    body = entity.group(0)
    if "IDT3_C_PLACEMENT" not in body:
        sys.exit("R_RotateForEntity does not ask Rust")
    return "\n".join([
        mult.group(0),
        "#define IDT3_C_PLACEMENT",
        body.replace("R_RotateForEntity(", "c_RotateForEntity(", 1),
        "#undef IDT3_C_PLACEMENT"])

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
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/entity-placement")
    ap.add_argument("--cases", type=int, default=200000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)
    (out / "place.inc").write_text(extract())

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
        seen = list(map(int, expected[-2].split(":")[1].split()))
        if not all(seen):  # scaled axes, odd values and sprites have to occur
            print("not enough was tested")
            ok = False

        if args.negative_test:
            reference = run(c, FAULT_CASES)
            nothing = run(rust, FAULT_CASES, STUB_FAULT)
            caught = differences(reference, nothing)[0] > 0
            ok &= caught
            print("negative test, library that places everything at the origin:", "caught" if caught else "MISSED")
            results = pool.map(lambda fault: run(rust, FAULT_CASES, fault), FAULTS)
            missed = [f for f, r in zip(FAULTS, results) if differences(reference, r)[0] == 0]
            print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("ENTITY PLACEMENT CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
