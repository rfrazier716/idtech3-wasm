#!/usr/bin/env python3
"""Seat lookup check: which player an operator means, asked of
server::Server::player_by_handle and player_by_number (drive.rs, a generated
Cargo package over rust/server, never the binder), against the reference
SV_GetPlayerByHandle and SV_GetPlayerByNum kept under IDT3_C_SEATS in
sv_ccmds.c.

The C reference (driver.c) generates the seatings and arguments (names with
color codes, case, unprintable bytes, numbers that wrap, the empty string,
the server not running), runs them through the reference bodies, prints the
console and the chosen seat, and writes the stream the Rust arm reads. Both
arms print the same text, byte for byte.

--negative-test also runs a domain that does nothing and each fault
(drive.rs) is caught."""
import argparse
import os
import shutil
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
SERVER = ROOT / "engine" / "code" / "server"
FAULT_CASES = 150
STUB = 1000


def environment():
    """PATH with cargo; the gate does not source emsdk for checks."""
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([str(Path.home() / ".cargo" / "bin"), env["PATH"]])
    return env


def regions(out: Path) -> dict[str, Path]:
    """The C regions the driver includes, extracted exactly as before
    the re-root, each in its own file."""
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


def build_c(out: Path, env, flags) -> list:
    binary = out / "c"
    subprocess.run(
        ["cc", "-O2", "-DNDEBUG", "-w", *flags,
         str(HERE / "driver.c"), "-o", str(binary)],
        env=env, check=True)
    return [str(binary)]


def build_rust(out: Path, env) -> list:
    """A generated Cargo package over rust/server (material-parse
    pattern), never the binder."""
    package = out / "drive"
    package.mkdir(exist_ok=True)
    (package / "Cargo.toml").write_text(f"""
[package]
name = "drive"
version = "0.0.0"
edition = "2024"
[[bin]]
name = "drive"
path = "{HERE / 'drive.rs'}"
[dependencies]
server = {{ package = "idt3-server", path = "{ROOT / 'rust' / 'server'}" }}
[workspace]
""")
    shutil.copyfile(ROOT / "rust" / "Cargo.lock", package / "Cargo.lock")
    subprocess.run(["cargo", "build", "--release", "--quiet", "--manifest-path",
                    str(package / "Cargo.toml"),
                    "--target-dir", str(package / "target")],
                   cwd=ROOT / "rust", env=env, check=True)
    return [str(package / "target" / "release" / "drive")]


def run(program: list, args: list[str]) -> list[str]:
    r = subprocess.run([*program, *args], capture_output=True)
    text = r.stdout.decode("latin-1")
    if r.returncode or not text.endswith("done\n"):
        raise SystemExit(f"{program[0]} {args} failed:\n{text[-800:]}{r.stderr.decode('latin-1')[-2000:]}")
    return text.splitlines()


def differences(expected: list[str], got: list[str]) -> list[str]:
    found = [f"{a[:120]}  !=  {b[:120]}" for a, b in zip(expected, got) if a != b]
    if len(expected) != len(got):
        found.append(f"{len(expected)} lines != {len(got)} lines")
    return found


def outcomes(lines: list[str]) -> str:
    count = lambda text: sum(text in line for line in lines)
    found = sum(" handle " in l and not l.endswith(": -1") for l in lines)
    return (f"{found} handles found, "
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
    stream = out / "seat-lookup.stream"

    parts = regions(out)
    c_flags = [f'-D{k}="{v}"' for k, v in parts.items()]
    c_flags.append(f'-DSEATS_H="{SERVER / "sv_seats.h"}"')
    c_flags.append("-DIDT3_C_SEATS")
    with ThreadPoolExecutor(2) as pool:
        c = pool.submit(build_c, out, env, c_flags)
        rust = pool.submit(build_rust, out, env)
        c, rust = c.result(), rust.result()

    expected = run(c, [str(stream), str(args.cases)])
    got = run(rust, [str(stream)])
    found = differences(expected, got)
    print(f"{len(expected) - 1} lines ({outcomes(expected)}), {len(found)} differences")
    for line in found[:10]:
        print("  ", line)
    ok = not found

    if args.negative_test:
        fault_stream = out / "seat-lookup-faults.stream"
        reference_lines = run(c, [str(fault_stream), str(FAULT_CASES)])
        faults = int(subprocess.run([*rust, "--faults"], capture_output=True,
                                     check=True).stdout)
        nothing = run(rust, [str(fault_stream), str(STUB)])
        caught = bool(differences(reference_lines, nothing))
        ok &= caught
        print("negative test, domain that does nothing:", "caught" if caught else "MISSED")
        with ThreadPoolExecutor(4) as pool:
            spoiled = list(pool.map(
                lambda f: differences(reference_lines,
                                      run(rust, [str(fault_stream), str(f)])),
                range(1, faults + 1)))
        missed = [f for f, found in enumerate(spoiled, 1) if not found]
        print(f"negative test, faults: {faults - len(missed)} of {faults} caught"
              + (f", missed {missed}" if missed else ""))
        ok &= not missed
    print("SEAT LOOKUP CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
