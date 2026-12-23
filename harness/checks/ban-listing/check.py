#!/usr/bin/env python3
"""Ban listing check: the product's SV_ListBans_f, which asks rust/server (server::listing, through
binder/src/bans.rs), against the reference body kept under IDT3_C_BANLISTING in sv_ccmds.c.

Extracts the IDT3_C_BANLISTING region of sv_ccmds.c (both arms), builds driver.c around it twice
and runs generated lists (none, bans only, exceptions only, mixed, alternating, loopback, bots,
IPv4 and IPv6 with and without ports, edge subnets, the full 1024 entries, server not running)
through both; the console text must be equal byte for byte. --negative-test also shows a library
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
SERVER = ROOT / "engine" / "code" / "server"
FAULTS = range(1, 7)
FAULT_CASES = 300
WRAPPED = ("listing",)


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for checks."""
    extra = [Path.home() / ".cargo" / "bin"]
    for emsdk in (Path.home() / ".emsdk", Path.home() / "workspace" / "emsdk"):
        extra += [emsdk, emsdk / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


def region(out: Path) -> Path:
    """The ban listing region of sv_ccmds.c, reference and product arms."""
    ccmds = (SERVER / "sv_ccmds.c").read_text()
    start = ccmds.index("#ifdef IDT3_C_BANLISTING")
    end = ccmds.index("#endif", ccmds.index("#else", start)) + len("#endif")
    path = out / "region.c"
    path.write_text(ccmds[start:end] + "\n")
    return path


def build(out: Path, name: str, part: Path, sources, env, flags=()) -> Path:
    module = out / f"{name}.js"
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", f'-DREGION="{part}"', f'-DBANS_H="{SERVER / "sv_bans.h"}"',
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
    found = [f"{a[:120]}  !=  {b[:120]}" for a, b in zip(expected, got) if a != b]
    if len(expected) != len(got):
        found.append(f"{len(expected)} lines != {len(got)} lines")
    return found


def outcomes(lines: list[str]) -> str:
    listed = sum(line.startswith("| Ban #") or line.startswith("| Except #") for line in lines)
    return f"{listed} entries listed"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/ban-listing")
    ap.add_argument("--cases", type=int, default=600)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)

    subprocess.run([str(ROOT / "binder" / "build.sh"), str(out / "rust")], env=env, check=True)
    part = region(out)
    with ThreadPoolExecutor(3) as pool:
        c = pool.submit(build, out, "c", part, [], env, ["-DIDT3_C_BANLISTING"])
        wraps = [f"-Wl,--wrap=idt3_rs_sv_ban_{n}" for n in WRAPPED]
        rust = pool.submit(build, out, "rust", part,
                           [HERE / "faults.c", out / "rust" / "libidt3_binder.a"], env, wraps)
        stub = pool.submit(build, out, "stub", part, [HERE / "stub.c"], env)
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
    print("BAN LISTING CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
