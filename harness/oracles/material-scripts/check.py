#!/usr/bin/env python3
"""Material script oracle: rust/render against the code in tr_shader.c.

Links driver.c with each of the two and compares what they print: which
scripts are refused and with what warning, and the text found for each name.
--negative-test also shows that a library that does nothing is caught, and
each of a list of faults (faults.c).
"""
import argparse
import os
import re
import shutil
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import corpus

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
CODE = ROOT / "engine" / "code"
FAULTS = range(1, 16)
FAULT_SETS = 300  # enough to notice each fault


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for oracles."""
    emsdk = Path.home() / "workspace" / "emsdk"
    extra = [Path.home() / ".cargo" / "bin", emsdk, emsdk / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


def build(out: Path, name: str, sources, env, flags=()) -> Path:
    module = out / f"{name}.js"
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", "-I", str(CODE), "-sUSE_SDL=2",
         str(HERE / "driver.c"), str(CODE / "qcommon" / "q_shared.c"), *map(str, sources), *flags,
         "-o", str(module), "-sSTACK_SIZE=5MB", "-sALLOW_MEMORY_GROWTH", "-sENVIRONMENT=node",
         "-sNODERAWFS", "-sERROR_ON_UNDEFINED_SYMBOLS=0"],
        env=env, check=True)
    return module


def run(module: Path, out: Path, fault=0, sets=()) -> list[str]:
    r = subprocess.run(["node", str(module), str(fault), str(out / "corpus"), *map(str, sets)],
                       capture_output=True)
    text = r.stdout.decode("latin-1")
    if not fault and (r.returncode or not text.endswith("done\n")):
        raise SystemExit(f"{module.name} failed:\n{text[-500:]}{r.stderr.decode()[-2000:]}")
    return text.splitlines()


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path, default=ROOT / "dist")
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/material-scripts")
    ap.add_argument("--seed", type=int, default=61)
    ap.add_argument("--sets", type=int, default=1500)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    shutil.rmtree(out / "corpus", ignore_errors=True)
    (out / "corpus").mkdir(parents=True)
    corpus.generate(out / "corpus", args.dist.resolve(), args.seed, args.sets)

    subprocess.run([str(ROOT / "binder" / "build.sh"), str(out / "rust")], env=env, check=True)
    wraps = [f"-Wl,--wrap={name}" for name in
             re.findall(r"WRAP\( .*?, (idt3_\w+),", (HERE / "faults.c").read_text())]
    assert len(wraps) == 3
    with ThreadPoolExecutor(2) as pool:
        c = pool.submit(build, out, "c", [], env, ["-DIDT3_C_SHADER_TEXT"])
        rust = pool.submit(build, out, "rust_scripts",
                           [HERE / "faults.c", out / "rust" / "libidt3_binder.a"], env, wraps)
        c, rust = c.result(), rust.result()
        expected, got = pool.map(lambda module: run(module, out), (c, rust))
    (out / "expected.txt").write_text("\n".join(expected))
    (out / "got.txt").write_text("\n".join(got))

    found = [f"{a}\n    {b}" for a, b in zip(expected, got) if a != b]
    if len(expected) != len(got):
        found.append(f"{len(expected)} lines\n    {len(got)} lines")
    ok = not found
    print(f"{len(expected)} lines, C against Rust: {len(found)} differences")
    print("".join(f"  {line}\n" for line in found[:20]), end="")
    for kind, least in (("synth", 1000), ("build", 100)):
        lines = [line for line in expected if line.startswith(kind)]
        hits = sum(" found " in line for line in lines)
        unknown = sum(line.endswith(" unknown") for line in lines)
        print(f"{kind}: {hits} names found, {unknown} unknown")
        ok &= hits >= least and unknown >= least

    if args.negative_test:
        stub = run(build(out, "stub", [HERE / "stub.c"], env), out)
        caught = stub != expected
        print("negative test, library that does nothing:", "caught" if caught else "MISSED")
        ok &= caught
        sound = run(rust, out, 0, [FAULT_SETS])
        ok &= sound[:-1] == expected[:len(sound) - 1]
        with ThreadPoolExecutor(2) as pool:
            results = pool.map(lambda fault: run(rust, out, fault, [FAULT_SETS]), FAULTS)
            missed = [f for f, result in zip(FAULTS, results) if result == sound]
        print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
              + (f", missed {missed}" if missed else ""))
        ok &= not missed
    print("MATERIAL SCRIPT ORACLE:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
