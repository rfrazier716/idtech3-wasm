#!/usr/bin/env python3
"""Map restart check: map_restart composed by
server::Server::operator_orders (drive.rs, a generated Cargo package over
rust/server, never the binder), against the reference SV_MapRestartOrder
kept under IDT3_C_MAPRESTART in sv_ccmds.c.

The C reference (driver.c) generates the situations (same frame, not
running, a restart already pending, delays absent, zero, negative,
padded, signed, unreadable and past 32 bits, warmup on and off, changed
variables, server times near the 32-bit limit), runs them through the
reference body, logs every print, configstring, respawn and result, and
writes the stream the Rust arm reads. Both arms print the same log, byte
for byte. The reference compiles with -fwrapv: its restart-time
arithmetic wraps as the wasm build's did, which is the domain's.

--negative-test also runs an empty outcome and each fault (drive.rs) is
caught."""
import argparse
import os
import shutil
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
SOURCE = ROOT / "engine" / "code" / "server" / "sv_ccmds.c"
REGION_START = "#ifdef IDT3_C_MAPRESTART"
FAULT_CASES = 300
STUB = 1000


def environment():
    """PATH with cargo; the gate does not source emsdk for checks."""
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([str(Path.home() / ".cargo" / "bin"), env["PATH"]])
    return env


def reference_body(out: Path) -> Path:
    """The map restart region (both arms), extracted exactly as
    before the re-root; -DIDT3_C_MAPRESTART picks the reference."""
    text = SOURCE.read_text()
    start = text.index(REGION_START)
    end = text.index("#endif", text.index("#else", start)) + len("#endif")
    reference = out / "region.c"
    reference.write_text(text[start:end] + "\n")
    return reference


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
formats = {{ package = "idt3-formats", path = "{ROOT / 'rust' / 'formats'}" }}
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
    spawns = sum(line.startswith("spawn ") for line in lines)
    waits = sum(line.startswith("configstring ") for line in lines)
    inplace = sum(line.startswith("result 1") for line in lines)
    return f"{spawns} respawns, {waits} delayed, {inplace} in place"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/map-restart")
    ap.add_argument("--cases", type=int, default=600)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)
    stream = out / "map-restart.stream"

    c_flags = [f'-DREGION="{reference_body(out)}"', "-DIDT3_C_MAPRESTART", "-fwrapv"]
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
        fault_stream = out / "map-restart-faults.stream"
        reference_lines = run(c, [str(fault_stream), str(FAULT_CASES)])
        faults = int(subprocess.run([*rust, "--faults"], capture_output=True,
                                     check=True).stdout)
        nothing = run(rust, [str(fault_stream), str(STUB)])
        caught = bool(differences(reference_lines, nothing))
        ok &= caught
        print("negative test, ignored stand-in:", "caught" if caught else "MISSED")
        with ThreadPoolExecutor(4) as pool:
            spoiled = list(pool.map(
                lambda f: differences(reference_lines,
                                      run(rust, [str(fault_stream), str(f)])),
                range(1, faults + 1)))
        missed = [f for f, found in enumerate(spoiled, 1) if not found]
        print(f"negative test, faults: {faults - len(missed)} of {faults} caught"
              + (f", missed {missed}" if missed else ""))
        ok &= not missed
    print("MAP RESTART CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
