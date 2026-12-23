#!/usr/bin/env python3
"""Seat lookup check: the product's SV_GetPlayerByHandle and SV_GetPlayerByNum, which ask
rust/server (server::by_handle and by_number, through binder/src/seats.rs), against the
reference bodies kept under IDT3_C_SEATS in sv_ccmds.c.

Extracts both functions from sv_ccmds.c and Q_CleanStr, Q_IsColorString and Q_stricmpn from
q_shared.c; builds driver.c around them twice (with and without -DIDT3_C_SEATS) and runs the
same generated seatings and arguments through both: names with color codes, case, unprintable
bytes, numbers that wrap, the empty string, the server not running. The console and the chosen
seat are compared byte for byte. --negative-test also shows a library that does nothing and
each fault (faults.c) is caught.
"""
import argparse
import os
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
SERVER = ROOT / "engine" / "code" / "server"
FAULTS = range(1, 10)
FAULT_CASES = 150


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for checks."""
    extra = [Path.home() / ".cargo" / "bin"]
    for emsdk in (Path.home() / ".emsdk", Path.home() / "workspace" / "emsdk"):
        extra += [emsdk, emsdk / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


def regions(out: Path) -> dict[str, Path]:
    """The C regions the driver includes, each in its own file."""
    ccmds = (SERVER / "sv_ccmds.c").read_text()
    start = ccmds.index("static client_t *SV_GetPlayerByHandle")
    end = ccmds.index("//=====", ccmds.index("static client_t *SV_GetPlayerByNum"))
    shared = (ROOT / "engine" / "code" / "qcommon" / "q_shared.c").read_text()
    pieces = []
    for head, tail in (("qboolean Q_IsColorString", "\n}\n"), ("int Q_stricmpn", "\n}\n"), ("char *Q_CleanStr", "\n}\n")):
        i = shared.index(head)
        pieces.append(shared[i:shared.index(tail, i) + len(tail)])
    files = {"REGION": ccmds[start:end], "QSHARED": "\n".join(pieces)}
    paths = {}
    for key, text in files.items():
        paths[key] = out / f"{key.lower()}.c"
        paths[key].write_text(text)
    return paths


def build(out: Path, name: str, parts, sources, env, flags=()) -> Path:
    module = out / f"{name}.js"
    defines = [f'-D{k}="{v}"' for k, v in parts.items()]
    defines.append(f'-DSEATS_H="{SERVER / "sv_seats.h"}"')
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", *defines,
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
    count = lambda text: sum(text in line for line in lines)
    return (f"{sum(l.startswith(('0.', '1.')) is False and ' handle ' in l and not l.endswith(': -1') for l in lines)} handles found, "
            f"{count('is not on the server')} not found, {count('Bad slot number')} not numbers, "
            f"{count('Bad client slot')} out of range, {count('is not active')} empty seats")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/seat-lookup")
    ap.add_argument("--cases", type=int, default=400)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)

    subprocess.run([str(ROOT / "binder" / "build.sh"), str(out / "rust")], env=env, check=True)
    parts = {k: str(v) for k, v in regions(out).items()}
    with ThreadPoolExecutor(3) as pool:
        c = pool.submit(build, out, "c", parts, [], env, ["-DIDT3_C_SEATS"])
        wraps = [f"-Wl,--wrap=idt3_rs_sv_player_{n}" for n in ("handle", "number")]
        rust = pool.submit(build, out, "rust", parts,
                           [HERE / "faults.c", out / "rust" / "libidt3_binder.a"], env, wraps)
        stub = pool.submit(build, out, "stub", parts, [HERE / "stub.c"], env)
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
    print("SEAT LOOKUP CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
