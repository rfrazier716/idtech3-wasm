#!/usr/bin/env python3
"""Ban list check: the product's ban commands and connect check, which ask rust/server
(server::judge, swept, lifted, nth and is_banned, through binder/src/bans.rs), against the
reference bodies kept under IDT3_C_BANS in sv_ccmds.c and sv_client.c.

Extracts SV_DelBanEntryFromList through SV_DelBanFromList from sv_ccmds.c, SV_IsBanned from
sv_client.c and NET_CompareBaseAdrMask from net_ip.c; builds driver.c around them twice (with
and without -DIDT3_C_BANS) and runs the same generated operator sessions through both: bans
and exceptions by address, subnet and player number, edge subnets, IPv4 and IPv6, supersede
refusals, sweeps, deletes by address and by number, the server not running, and a probe of
the connect check after every step. The console and the list are compared byte for byte.
--negative-test also shows a library that does nothing and each fault (faults.c) is caught.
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
FAULTS = range(1, 12)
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
    start = ccmds.index("static qboolean SV_DelBanEntryFromList")
    end = ccmds.index("/*\n==================\nSV_ListBans_f")
    client = (SERVER / "sv_client.c").read_text()
    c_start = client.index("#ifdef IDT3_C_BANS")
    c_end = client.index("#endif", client.index("#else", c_start)) + len("#endif")
    net = (ROOT / "engine" / "code" / "qcommon" / "net_ip.c").read_text()
    n_start = net.index("qboolean NET_CompareBaseAdrMask")
    n_end = net.index("\n}\n", n_start) + 3
    files = {"REGION": ccmds[start:end], "CLIENT": client[c_start:c_end], "COMPARE": net[n_start:n_end]}
    paths = {}
    for key, text in files.items():
        paths[key] = out / f"{key.lower()}.c"
        paths[key].write_text(text)
    return paths


def build(out: Path, name: str, parts, sources, env, flags=()) -> Path:
    module = out / f"{name}.js"
    defines = [f'-D{k}="{v}"' for k, v in parts.items()]
    defines.append(f'-DBANS_H="{SERVER / "sv_bans.h"}"')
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
    return (f"{count('Added ')} added, {count('supersedes')} refused, {count('Deleting')} deleted, "
            f"{sum(line.endswith('-> 1') for line in lines)} turned away")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/ban-list")
    ap.add_argument("--cases", type=int, default=400)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)

    subprocess.run([str(ROOT / "binder" / "build.sh"), str(out / "rust")], env=env, check=True)
    parts = {k: str(v) for k, v in regions(out).items()}
    with ThreadPoolExecutor(3) as pool:
        c = pool.submit(build, out, "c", parts, [], env, ["-DIDT3_C_BANS"])
        wraps = [f"-Wl,--wrap=idt3_rs_sv_ban_{n}" for n in ("is_banned", "judge", "lift", "nth")]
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
    print("BAN LIST CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
