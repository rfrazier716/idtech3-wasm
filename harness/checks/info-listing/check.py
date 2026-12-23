#!/usr/bin/env python3
"""Info listing check: the product's Info_Print, which asks rust/netcode
(netcode::info::listing, through binder/src/info.rs), against the reference body kept
under IDT3_C_INFOPRINT in common.c.

Extracts both bodies from common.c, builds driver.c around each with emcc, runs the same
fixed and generated info strings through both (leading, doubled and trailing separators,
keys around the 20-column pad, empty keys and values, dangling keys, values past
Com_Printf's 4096-byte message, carets and high bytes) and compares the console byte for
byte. --negative-test also shows a library that does nothing and each fault (faults.c) is
caught.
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
FAULTS = range(1, 9)
FAULT_CASES = 1500
REFERENCE_START = "#ifdef IDT3_C_INFOPRINT"
PRODUCT_START = "#else // idtech3-wasm: the listing's lines are rust/netcode's"


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for checks."""
    extra = [Path.home() / ".cargo" / "bin"]
    for emsdk in (Path.home() / ".emsdk", Path.home() / "workspace" / "emsdk"):
        extra += [emsdk, emsdk / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


def bodies(out: Path) -> tuple[Path, Path]:
    """The reference and product Info_Print, each in its own file."""
    text = SOURCE.read_text()
    start = text.index(REFERENCE_START)
    middle = text.index(PRODUCT_START, start)
    end = text.index("\n#endif", middle) + 1
    reference, product = out / "reference.c", out / "product.c"
    reference.write_text(text[text.index("\n", start) + 1:middle])
    product.write_text(text[text.index("\n", middle) + 1:end])
    return reference, product


def build(out: Path, name: str, body: Path, sources, env, flags=()) -> Path:
    module = out / f"{name}.js"
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", f'-DIMPL="{body}"',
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
    missing = sum(line.endswith(" MISSING VALUE") for line in lines)
    long = sum(len(line) > 4000 for line in lines)
    return f"{missing} missing values, {long} lines past 4000 bytes"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/info-listing")
    ap.add_argument("--cases", type=int, default=4000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)

    subprocess.run([str(ROOT / "binder" / "build.sh"), str(out / "rust")], env=env, check=True)
    reference, product = bodies(out)
    with ThreadPoolExecutor(3) as pool:
        c = pool.submit(build, out, "c", reference, [], env)
        rust = pool.submit(build, out, "rust", product,
                           [HERE / "faults.c", out / "rust" / "libidt3_binder.a"],
                           env, ["-Wl,--wrap=idt3_rs_info_line"])
        stub = pool.submit(build, out, "stub", product, [HERE / "stub.c"], env)
        c, rust, stub = c.result(), rust.result(), stub.result()

        expected, got = pool.map(lambda module: run(module, args.cases), (c, rust))
        found = differences(expected, got)
        print(f"{len(expected) - 1} lines ({outcomes(expected)}), {len(found)} differences")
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
    print("INFO LISTING CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
