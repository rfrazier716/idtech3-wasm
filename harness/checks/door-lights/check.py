#!/usr/bin/env python3
"""Door lights check: rust/render (render::Placement::local and
render::lamps_near_box, driven natively through drive.rs; E5 re-root)
against the C R_TransformDlights and R_DlightBmodel in
renderergl2/tr_light.c (kept under IDT3_C_LIGHTING).

Builds the C arm with emcc; the Rust arm is a native binary whose case
generation mirrors driver.c exactly, with the surface marking the C
glue around the crate made. Both print one line per case for 100,000
cases: the entity flag, every surface kind and light bits, and every
light place as float bits (NaN as "nan"), the sentinels included.
Same cases, same faults 1-9 (faults.c semantics in drive.rs), same
does-nothing negative (fault 10, stub.c semantics). No case or fault
removed.
"""
import argparse
import os
import shutil
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
CODE = ROOT / "engine" / "code"
GL2 = CODE / "renderergl2"
FAULTS = range(1, 10)
STUB_FAULT = 10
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
    # Symbols nobody calls here, such as OpenGL's, may be missing.
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", "-I", str(CODE), "-sUSE_SDL=2",
         *map(str, [HERE / "driver.c", GL2 / "tr_light.c",
                    CODE / "qcommon" / "q_math.c", CODE / "qcommon" / "q_shared.c"]),
         "-DIDT3_C_LIGHTING", "-o", str(module), "-sALLOW_MEMORY_GROWTH", "-sENVIRONMENT=node", "-sNODERAWFS",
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


def run(module: Path, out: Path, name: str, cases: int, fault=0) -> Path:
    """One arm's lines, streamed to a file: a line per case is wide."""
    argv = ["node", str(module)] if module.suffix == ".js" else [str(module)]
    path = out / f"{name}.txt"
    with open(path, "wb") as sink:
        r = subprocess.run([*argv, str(fault), str(cases)], stdout=sink,
                           stderr=subprocess.PIPE, text=True)
    with open(path, "rb") as source:
        source.seek(max(0, path.stat().st_size - 64))
        tail = source.read()
    if r.returncode or not tail.endswith(b"done\n"):
        raise SystemExit(f"{module.name} failed:\n{tail.decode(errors='replace')}{r.stderr[-2000:]}")
    return path


def differences(expected: Path, got: Path):
    """Count of differing lines, the first few, and the expected tail."""
    found, first, tail = 0, [], []
    with open(expected, "rb") as want, open(got, "rb") as have:
        while True:
            a, b = want.readline(), have.readline()
            if not a and not b:
                break
            if a:
                tail = (tail + [a.decode().rstrip("\n")])[-3:]
            if a != b:
                found += 1
                if len(first) < 10:
                    first.append(f"{a.decode(errors='replace').strip()[:200]}  !=  "
                                 f"{b.decode(errors='replace').strip()[:200]}")
    return found, first, tail


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path, default=ROOT / "dist-debug")  # unused: no maps needed
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/door-lights")
    ap.add_argument("--cases", type=int, default=100000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)

    with ThreadPoolExecutor(2) as pool:
        c = pool.submit(build, out, env)
        rust = pool.submit(build_rust, out, env)
        c, rust = c.result(), rust.result()

        expected = run(c, out, "expected", args.cases)
        got = run(rust, out, "got", args.cases)
        found, first, tail = differences(expected, got)
        print(f"{args.cases} cases, {found} differences")
        for line in first:
            print("  ", line)
        print(tail[-2])
        ok = not found
        seen = list(map(int, tail[-2].split(":")[-1].split()))
        if not all(seen):  # every kind of case has to occur
            print("not enough was tested")
            ok = False

        if args.negative_test:
            reference = run(c, out, "reference", FAULT_CASES)
            nothing = run(rust, out, "got", FAULT_CASES, STUB_FAULT)
            caught = bool(differences(reference, nothing)[0])
            ok &= caught
            print("negative test, library that does nothing:", "caught" if caught else "MISSED")
            missed = [f for f in FAULTS
                      if not differences(reference, run(rust, out, "got", FAULT_CASES, f))[0]]
            print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("DOOR LIGHTS CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
