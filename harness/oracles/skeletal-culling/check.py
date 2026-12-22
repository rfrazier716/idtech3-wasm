#!/usr/bin/env python3
"""Skeletal model culling oracle: rust/render (R_CullFrames in tr_mesh.c,
binder/src/cull.rs) against the C R_MDRCullModel (tr_animation.c) and R_CullIQM
(tr_model_iqm.c), kept under IDT3_C_CULL; answers and r_speeds counters.

Links driver.c with each of the two, asks about 200,000 random views, each of an
MDR (frames strided by their bones) and an IQM (with and without boxes), with
axial and slanted planes, four or five of them, scaled and rotated poses,
coordinates beyond ClearBounds' 99999, r_nocull, and compares a hash of the
answers every hundred queries. --negative-test also shows that a library
that sees everything is caught, and each of a list of faults (faults.c).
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
FAULTS = range(1, 12)
FAULT_QUERIES = 20000


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for oracles."""
    extra = [Path.home() / ".cargo" / "bin"]
    for emsdk in (Path.home() / ".emsdk", Path.home() / "workspace" / "emsdk"):
        extra += [emsdk, emsdk / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


def build(out: Path, name: str, sources, env, flags=()) -> Path:
    module = out / f"{name}.js"
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", "-I", str(CODE), "-sUSE_SDL=2",
         *map(str, [HERE / "driver.c", CODE / "qcommon" / "q_math.c",
                    CODE / "qcommon" / "q_shared.c", *sources]),
         *flags, "-o", str(module), "-sALLOW_MEMORY_GROWTH", "-sENVIRONMENT=node", "-sNODERAWFS",
         "-sERROR_ON_UNDEFINED_SYMBOLS=0", "-sWARN_ON_UNDEFINED_SYMBOLS=0"],
        env=env, check=True)
    return module


def run(module: Path, queries: int, fault=0) -> list[str]:
    r = subprocess.run(["node", str(module), str(fault), str(queries)], capture_output=True, text=True)
    if not fault and (r.returncode or not r.stdout.endswith("done\n")):
        raise SystemExit(f"{module.name} failed:\n{r.stdout[-500:]}{r.stderr[-2000:]}")
    return r.stdout.splitlines()


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path, default=ROOT / "dist")  # unused: no maps needed
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/skeletal-culling")
    ap.add_argument("--queries", type=int, default=200000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)

    subprocess.run([str(ROOT / "binder" / "build.sh"), str(out / "rust")], env=env, check=True)
    wraps = [f"-Wl,--wrap={name}" for name in
             re.findall(r"WRAP\( .*?, (idt3_\w+),", (HERE / "faults.c").read_text())]
    assert len(wraps) == 1
    with ThreadPoolExecutor(3) as pool:
        c = pool.submit(build, out, "c", [], env, ["-DIDT3_C_CULL"])
        rust = pool.submit(build, out, "rust_cull", [HERE / "faults.c", out / "rust" / "libidt3_binder.a"],
                           env, wraps)
        stub = pool.submit(build, out, "stub", [HERE / "stub.c"], env)
        c, rust, stub = c.result(), rust.result(), stub.result()

        expected, got = pool.map(lambda module: run(module, args.queries), (c, rust))
        (out / "expected.txt").write_text("\n".join(expected))
        (out / "got.txt").write_text("\n".join(got))
        found = [f"{a}\n    {b}" for a, b in zip(expected, got) if a != b]
        if len(expected) != len(got):
            found.append(f"{len(expected)} lines\n    {len(got)} lines")
        ok = not found
        print(f"{len(expected)} lines, {len(found)} differences")
        print("".join(f"  {line}\n" for line in found[:10]), end="")
        summary = [line for line in expected if line.startswith(("mdr", "iqm"))]
        print("\n".join(summary))
        for line in summary:  # every answer has to occur
            nums = list(map(int, re.findall(r"\d+", line)))
            if not all(nums):
                print("not enough was tested:", line)
                ok = False

        if args.negative_test:
            sound, same, nothing = pool.map(lambda module: run(module, FAULT_QUERIES), (c, rust, stub))
            ok &= same == sound and nothing != sound
            print("negative test, library that sees everything:", "caught" if nothing != sound else "MISSED")
            results = pool.map(lambda fault: run(rust, FAULT_QUERIES, fault), FAULTS)
            missed = [f for f, result in zip(FAULTS, results) if result == sound]
            print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("SKELETAL CULLING ORACLE:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
