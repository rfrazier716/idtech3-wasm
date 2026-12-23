#!/usr/bin/env python3
"""Ban check: the product's SV_Ban_f and SV_BanNum_f (banUser, banClient), which asks
rust/server (server::kick, Kick::Seat, through binder/src/seats.rs) whether the numbered seat
is dropped, against the reference body kept under IDT3_C_KICKS in sv_ccmds.c.

Extracts the kick bodies and SV_Ban_f and SV_BanNum_f from sv_ccmds.c, builds driver.c around them twice
with emcc (with IDT3_C_KICKS: the reference; without: the product, linked to the Rust library),
runs the same generated rooms and arguments through both (the host's seat, bots, empty seats,
bad numbers, the server not running) and compares the console, the clients dropped and the
zombie stamps. --negative-test also shows a library that does nothing and each fault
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
SOURCE = ROOT / "engine" / "code" / "server" / "sv_ccmds.c"
FAULTS = range(1, 7)
FAULT_CASES = 1000
KICKS_START = "#ifdef IDT3_C_KICKS // idtech3-wasm: reference only"
KICKS_PRODUCT = "#else // idtech3-wasm: which seats a kick drops"
BAN_START = "static void SV_Ban_f( void ) {"
BAN_END = "#ifdef IDT3_C_BANFILE"


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for checks."""
    extra = [Path.home() / ".cargo" / "bin"]
    for emsdk in (Path.home() / ".emsdk", Path.home() / "workspace" / "emsdk"):
        extra += [emsdk, emsdk / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


def body(out: Path) -> Path:
    """The kick region (both halves) and SV_Ban_f and SV_BanNum_f, in one file; IDT3_C_KICKS picks."""
    text = SOURCE.read_text()
    start = text.index(KICKS_START)
    end = text.index("\n#endif", text.index(KICKS_PRODUCT, start)) + len("\n#endif\n")
    num = text.index(BAN_START)
    num_end = text.rindex("#endif", num, text.index(BAN_END, num))
    if text[num:num_end].count("IDT3_C_KICKS") != 2:
        raise SystemExit("the ban commands keep no IDT3_C_KICKS reference")
    path = out / "bannum.c"
    path.write_text(text[start:end] + "\n" + text[num:num_end])
    return path


def build(out: Path, name: str, impl: Path, sources, env, flags=()) -> Path:
    module = out / f"{name}.js"
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", f'-DIMPL="{impl}"',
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
    dropped = sum(line.startswith("drop ") for line in lines)
    host = sum(line == "Cannot kick host player" for line in lines)
    bad = sum(line.startswith(("Bad ", "Client ", "Usage")) for line in lines)
    sent = sum(line.startswith("oob ") for line in lines)
    return f"{sent} bans sent, {dropped} seats dropped, {host} host refusals, {bad} bad numbers or usage"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/bannum")
    ap.add_argument("--cases", type=int, default=4000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)

    subprocess.run([str(ROOT / "binder" / "build.sh"), str(out / "rust")], env=env, check=True)
    impl = body(out)
    with ThreadPoolExecutor(3) as pool:
        c = pool.submit(build, out, "c", impl, [], env, ["-DIDT3_C_KICKS"])
        rust = pool.submit(build, out, "rust", impl,
                           [HERE / "faults.c", out / "rust" / "libidt3_binder.a"],
                           env, ["-Wl,--wrap=idt3_rs_sv_kick"])
        stub = pool.submit(build, out, "stub", impl, [HERE / "stub.c"], env)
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
    print("BANNUM CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
