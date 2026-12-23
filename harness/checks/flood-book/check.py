#!/usr/bin/env python3
"""Flood book check: the product's SVC_RateLimitAddress, which asks rust/server
(server::FloodBook, through binder/src/flood.rs) which bucket an address is held to and
whether its request is refused, against the reference kept under IDT3_C_FLOOD in sv_main.c
(the bucket array, hash chains, SVC_BucketForAddress and SVC_RateLimit).

Extracts the region from sv_main.c, builds driver.c around it twice (with and without
-DIDT3_C_FLOOD) and runs the same generated request stream through both: shared hash chains,
IPv4/IPv6 byte collisions, loopback and bot askers, a clock that starts at 0, jumps and runs
backwards, floods that fill all 16384 places. Every verdict is compared. --negative-test
also shows a library that does nothing and each fault (faults.c) is caught.
"""
import argparse
import os
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
SOURCE = ROOT / "engine" / "code" / "server" / "sv_main.c"
START = "#ifdef IDT3_C_FLOOD // idtech3-wasm: reference only; the book"
END = "#ifdef IDT3_C_BROWSER"
FAULTS = range(1, 8)
FAULT_REQUESTS = 60000


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for checks."""
    extra = [Path.home() / ".cargo" / "bin"]
    for emsdk in (Path.home() / ".emsdk", Path.home() / "workspace" / "emsdk"):
        extra += [emsdk, emsdk / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


def region(out: Path) -> Path:
    text = SOURCE.read_text()
    start = text.index(START)
    path = out / "region.c"
    path.write_text(text[start:text.index(END, start)])
    return path


def build(out: Path, name: str, body: Path, sources, env, flags=()) -> Path:
    module = out / f"{name}.js"
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", f'-DREGION="{body}"',
         str(HERE / "driver.c"), *map(str, sources), *flags,
         "-o", str(module), "-sALLOW_MEMORY_GROWTH", "-sENVIRONMENT=node", "-sNODERAWFS",
         "-sERROR_ON_UNDEFINED_SYMBOLS=0", "-sWARN_ON_UNDEFINED_SYMBOLS=0"],
        env=env, check=True)
    return module


def run(module: Path, requests: int, fault=0) -> list[str]:
    r = subprocess.run(["node", str(module), str(fault), str(requests)],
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
    verdicts = "".join(line.split()[1] for line in lines[:-1] if len(line.split()) > 1)
    return f"{verdicts.count('.')} let through, {verdicts.count('x')} refused"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/flood-book")
    ap.add_argument("--requests", type=int, default=400000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)

    subprocess.run([str(ROOT / "binder" / "build.sh"), str(out / "rust")], env=env, check=True)
    body = region(out)
    with ThreadPoolExecutor(3) as pool:
        c = pool.submit(build, out, "c", body, [], env, ["-DIDT3_C_FLOOD"])
        rust = pool.submit(build, out, "rust", body,
                           [HERE / "faults.c", out / "rust" / "libidt3_binder.a"], env,
                           ["-Wl,--wrap=idt3_rs_sv_flood_address"])
        stub = pool.submit(build, out, "stub", body, [HERE / "stub.c"], env)
        c, rust, stub = c.result(), rust.result(), stub.result()

        expected, got = pool.map(lambda module: run(module, args.requests), (c, rust))
        found = differences(expected, got)
        print(f"{args.requests} requests ({outcomes(expected)}), {len(found)} differences")
        for line in found[:10]:
            print("  ", line)
        ok = not found

        if args.negative_test:
            reference_lines = run(c, FAULT_REQUESTS)
            nothing = run(stub, FAULT_REQUESTS)
            caught = bool(differences(reference_lines, nothing))
            ok &= caught
            print("negative test, library that does nothing:", "caught" if caught else "MISSED")
            results = pool.map(lambda fault: run(rust, FAULT_REQUESTS, fault), FAULTS)
            missed = [f for f, r in zip(FAULTS, results) if not differences(reference_lines, r)]
            print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("FLOOD BOOK CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
