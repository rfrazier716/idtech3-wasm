#!/usr/bin/env python3
"""Name pattern check: the product's Com_Filter and Com_FilterPath, which ask rust/vfs
(vfs::matches_name and vfs::path_matches, through binder/src/pattern.rs), against the
reference bodies kept under IDT3_C_PATTERN in common.c.

Extracts the region of common.c holding both, builds driver.c around it with emcc once
as the reference and once as the product, runs fixed and generated patterns and names
(wildcards, sets, ranges, doubled brackets, separators, high bytes, texts around the
63-byte cut) through both and compares every answer. --negative-test also shows a library
that does nothing and each fault (faults.c) is caught.
"""
import argparse
import os
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
SOURCE = ROOT / "engine" / "code" / "qcommon" / "common.c"
FAULTS = range(1, 7)
FAULT_CASES = 4000
REGION_START = "#ifdef IDT3_C_PATTERN"
REGION_END = "Com_RealTime\n"


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for checks."""
    extra = [Path.home() / ".cargo" / "bin"]
    for emsdk in (Path.home() / ".emsdk", Path.home() / "workspace" / "emsdk"):
        extra += [emsdk, emsdk / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


def region(out: Path) -> Path:
    """The part of common.c with both versions of the matchers."""
    text = SOURCE.read_text()
    start = text.index(REGION_START)
    end = text.rindex("/*", 0, text.index(REGION_END))
    path = out / "region.c"
    path.write_text(text[start:end])
    return path


def build(out: Path, name: str, body: Path, sources, env, flags=(), reference=False) -> Path:
    module = out / f"{name}.js"
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", f'-DIMPL="{body}"', *(["-DIDT3_C_PATTERN"] if reference else []),
         str(HERE / "driver.c"), *map(str, sources), *flags,
         "-o", str(module), "-sALLOW_MEMORY_GROWTH", "-sENVIRONMENT=node", "-sNODERAWFS",
         "-sERROR_ON_UNDEFINED_SYMBOLS=0", "-sWARN_ON_UNDEFINED_SYMBOLS=0"],
        env=env, check=True)
    return module


def run(module: Path, cases: int, fault=0) -> list[str]:
    r = subprocess.run(["node", str(module), str(fault), str(cases)],
                       capture_output=True, text=True, errors="surrogateescape")
    if r.returncode or not r.stdout.endswith("done\n"):
        raise SystemExit(f"{module.name} failed:\n{r.stdout[-500:]}{r.stderr[-2000:]}")
    return r.stdout.splitlines()


def differences(expected: list[str], got: list[str]) -> list[str]:
    found = [f"{a}  !=  {b}" for a, b in zip(expected, got) if a != b]
    if len(expected) != len(got):
        found.append(f"{len(expected)} lines != {len(got)} lines")
    return found


def outcomes(lines: list[str]) -> str:
    both = sum(line == "1 1" for line in lines)
    names = sum(line.startswith("1 ") for line in lines)
    paths = sum(line.endswith(" 1") for line in lines)
    return f"{names} names and {paths} paths match, {both} both"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/pattern-match")
    ap.add_argument("--cases", type=int, default=20000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)

    subprocess.run([str(ROOT / "binder" / "build.sh"), str(out / "rust")], env=env, check=True)
    body = region(out)
    with ThreadPoolExecutor(3) as pool:
        c = pool.submit(build, out, "c", body, [], env, reference=True)
        rust = pool.submit(build, out, "rust", body,
                           [HERE / "faults.c", out / "rust" / "libidt3_binder.a"],
                           env, ["-Wl,--wrap=idt3_rs_pattern_matches"])
        stub = pool.submit(build, out, "stub", body, [HERE / "stub.c"], env)
        c, rust, stub = c.result(), rust.result(), stub.result()

        expected, got = pool.map(lambda module: run(module, args.cases), (c, rust))
        found = differences(expected, got)
        print(f"{len(expected) - 1} cases ({outcomes(expected)}), {len(found)} differences")
        for line in found[:10]:
            print("  ", line)
        ok = not found

        if args.negative_test:
            reference_lines = run(c, FAULT_CASES)
            nothing = run(stub, FAULT_CASES)
            caught = bool(differences(reference_lines, nothing))
            ok &= caught
            print("negative test, library that does nothing:", "caught" if caught else "MISSED")
            results = pool.map(lambda fault: run(rust, FAULT_CASES, fault), FAULTS)
            missed = [f for f, r in zip(FAULTS, results) if not differences(reference_lines, r)]
            print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("PATTERN MATCH CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
