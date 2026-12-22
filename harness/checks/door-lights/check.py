#!/usr/bin/env python3
"""Door lights check: rust/render (render::Placement and render::lamps_near_box,
through binder/src/light.rs and tr_light_rust.c) against the C R_TransformDlights
and R_DlightBmodel in renderergl2/tr_light.c (kept under IDT3_C_LIGHTING).

Builds tr_light.c twice with emcc, once with IDT3_C_LIGHTING and once with the
Rust library, runs the same random cases through both and compares one hash per
case: the light places bit for bit, the light bits of every surface of the door,
the entity's flag. Cases: 0 to 32 lights, near and far, turned, scaled and exact
axes, inverted boxes, zero, NaN and infinity, a negative light count, and the
back end's own call. --negative-test also shows that a library that does nothing
is caught, and each of a list of faults (faults.c).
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
GL2 = CODE / "renderergl2"
FAULTS = range(1, 10)
FAULT_CASES = 20000


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for checks."""
    extra = [Path.home() / ".cargo" / "bin"]
    for emsdk in (Path.home() / ".emsdk", Path.home() / "workspace" / "emsdk"):
        extra += [emsdk, emsdk / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


def build(out: Path, name: str, sources, env, flags=()) -> Path:
    module = out / f"{name}.js"
    # Symbols nobody calls here, such as OpenGL's, may be missing.
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", "-I", str(CODE), "-sUSE_SDL=2",
         *map(str, [HERE / "driver.c", GL2 / "tr_light.c",
                    CODE / "qcommon" / "q_math.c", CODE / "qcommon" / "q_shared.c", *sources]),
         *flags, "-o", str(module), "-sALLOW_MEMORY_GROWTH", "-sENVIRONMENT=node", "-sNODERAWFS",
         "-sERROR_ON_UNDEFINED_SYMBOLS=0", "-sWARN_ON_UNDEFINED_SYMBOLS=0"],
        env=env, check=True)
    return module


def run(module: Path, cases: int, fault=0) -> list[str]:
    r = subprocess.run(["node", str(module), str(fault), str(cases)], capture_output=True, text=True)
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
    ap.add_argument("--dist", type=Path, default=ROOT / "dist")  # unused: no maps needed
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/door-lights")
    ap.add_argument("--cases", type=int, default=100000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)

    subprocess.run([str(ROOT / "binder" / "build.sh"), str(out / "rust")], env=env, check=True)
    wraps = [f"-Wl,--wrap={name}" for name in
             sorted(set(re.findall(r"__wrap_(idt3_\w+)", (HERE / "faults.c").read_text())))]
    assert len(wraps) == 2
    with ThreadPoolExecutor(3) as pool:
        c = pool.submit(build, out, "c", [], env, ["-DIDT3_C_LIGHTING"])
        rust = pool.submit(build, out, "rust", [HERE / "faults.c", out / "rust" / "libidt3_binder.a"], env, wraps)
        stub = pool.submit(build, out, "stub", [HERE / "stub.c"], env)
        c, rust, stub = c.result(), rust.result(), stub.result()

        expected, got = pool.map(lambda module: run(module, args.cases), (c, rust))
        found = differences(expected, got)
        print(f"{args.cases} cases, {len(found)} differences")
        for line in found[:10]:
            print("  ", line)
        print(expected[-2])
        ok = not found
        seen = list(map(int, expected[-2].split(":")[-1].split()))
        if not all(seen):  # every kind of case has to occur
            print("not enough was tested")
            ok = False

        if args.negative_test:
            reference = expected[:FAULT_CASES] + expected[-2:]
            nothing = run(stub, FAULT_CASES)
            caught = bool(differences(reference, nothing))
            ok &= caught
            print("negative test, library that does nothing:", "caught" if caught else "MISSED")
            results = pool.map(lambda fault: run(rust, FAULT_CASES, fault), FAULTS)
            missed = [f for f, r in zip(FAULTS, results) if not differences(reference, r)]
            print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("DOOR LIGHTS CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
