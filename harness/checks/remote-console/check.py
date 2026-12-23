#!/usr/bin/env python3
"""Remote console check: the product's SVC_RemoteCommand, which asks rust/server
(server::RemoteConsole, through binder/src/rcon.rs) whether an rcon packet is obeyed and which
command it runs, against the reference kept under IDT3_C_RCON in sv_main.c (the static
bad-password bucket, the password test and the walk over Cmd_Cmd).

Extracts the region from sv_main.c, builds driver.c around it twice (with and without
-DIDT3_C_RCON) and runs the same generated packet stream through both. Every print, redirect
and executed command is compared. --negative-test also shows a library that does nothing and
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
SOURCE = ROOT / "engine" / "code" / "server" / "sv_main.c"
START = "#ifdef IDT3_C_RCON"
END = "/*\n=================\nSV_ConnectionlessPacket"
FAULTS = range(1, 8)
FAULT_REQUESTS = 20000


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
    text = "\n".join(lines)
    return (f"{text.count('  execute [')} obeyed, {text.count('[Bad rcon from')} bad, "
            f"{text.count('rate limit exceeded')} dropped")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/remote-console")
    ap.add_argument("--requests", type=int, default=100000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)

    subprocess.run([str(ROOT / "binder" / "build.sh"), str(out / "rust")], env=env, check=True)
    body = region(out)
    with ThreadPoolExecutor(3) as pool:
        c = pool.submit(build, out, "c", body, [], env, ["-DIDT3_C_RCON"])
        rust = pool.submit(build, out, "rust", body,
                           [HERE / "faults.c", out / "rust" / "libidt3_binder.a"], env,
                           ["-Wl,--wrap=idt3_rs_sv_rcon"])
        stub = pool.submit(build, out, "stub", body, [HERE / "stub.c"], env)
        c, rust, stub = c.result(), rust.result(), stub.result()

        expected, got = pool.map(lambda module: run(module, args.requests), (c, rust))
        found = differences(expected, got)
        print(f"{args.requests} packets ({outcomes(expected)}), {len(found)} differences")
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
    print("REMOTE CONSOLE CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
