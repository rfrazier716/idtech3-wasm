#!/usr/bin/env python3
"""Pure clients check: the product's SV_VerifyPaks_f, which asks rust/server
(server::judge_purity, through idt3_rs_sv_purity in binder/src/purity.rs), against
the reference body kept under IDT3_C_PURITY in sv_client.c.

Extracts both bodies from sv_client.c, builds driver.c around each with emcc, runs the
same generated cp reports through both (honest, stale, cut short, wrong cgame/ui,
'@' in place of a checksum, bad delimiter, repeated or unloaded pk3s, flipped count,
trailing garbage, more than 1024 loaded pk3s, sv_pure 0) and compares what happens to
the client. --negative-test also shows a library that does nothing and each fault
(faults.c) is caught.
"""
import argparse
import os
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
SOURCE = ROOT / "engine" / "code" / "server" / "sv_client.c"
FAULTS = range(1, 7)
FAULT_CASES = 1500
REFERENCE_START = "#ifdef IDT3_C_PURITY"
PRODUCT_START = "#else // idtech3-wasm: the cp report is judged by rust/server"


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for checks."""
    extra = [Path.home() / ".cargo" / "bin"]
    for emsdk in (Path.home() / ".emsdk", Path.home() / "workspace" / "emsdk"):
        extra += [emsdk, emsdk / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


def bodies(out: Path) -> tuple[Path, Path]:
    """The reference and product SV_VerifyPaks_f, each in its own file."""
    text = SOURCE.read_text()
    start = text.index(REFERENCE_START)
    middle = text.index(PRODUCT_START, start)
    end = text.index("#endif", middle)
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
                       capture_output=True, text=True)
    if r.returncode or not r.stdout.endswith("done\n"):
        raise SystemExit(f"{module.name} failed:\n{r.stdout[-500:]}{r.stderr[-2000:]}")
    return r.stdout.splitlines()


def differences(expected: list[str], got: list[str]) -> list[str]:
    found = [f"{a}  !=  {b}" for a, b in zip(expected, got) if a != b]
    if len(expected) != len(got):
        found.append(f"{len(expected)} lines != {len(got)} lines")
    return found


def outcomes(lines: list[str]) -> str:
    kinds = {}
    for line in lines[:-1]:
        kind = ("ignored" if "ignored=1" in line else "dropped" if "dropped=1" in line
                else "authentic" if "pure=1" in line else "untouched")
        kinds[kind] = kinds.get(kind, 0) + 1
    return ", ".join(f"{n} {k}" for k, n in sorted(kinds.items()))


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/pure-clients")
    ap.add_argument("--cases", type=int, default=6000)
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
                           env, ["-Wl,--wrap=idt3_rs_sv_purity"])
        stub = pool.submit(build, out, "stub", product, [HERE / "stub.c"], env)
        c, rust, stub = c.result(), rust.result(), stub.result()

        expected, got = pool.map(lambda module: run(module, args.cases), (c, rust))
        found = differences(expected, got)
        print(f"{len(expected) - 1} reports ({outcomes(expected)}), {len(found)} differences")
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
    print("PURE CLIENTS CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
