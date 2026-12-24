#!/usr/bin/env python3
"""Status table check: the operator's status composed by
server::Server::operator_command (drive.rs, a generated Cargo package over
rust/server, never the binder), against the reference SV_Status_f kept under
IDT3_C_STATUS in sv_ccmds.c.

The C reference (driver.c) generates the server states (every seat state,
names with color codes, lone and doubled carets and high bytes, long names
and addresses, edge numbers for score, ping and rate, the server not
running), runs them through the reference body, prints the console, and
writes the stream the Rust arm reads. Both arms print the same text, byte
for byte.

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
SOURCE = ROOT / "engine" / "code" / "server" / "sv_ccmds.c"
REFERENCE_START = "#ifdef IDT3_C_STATUS"
PRODUCT_START = "#else // idtech3-wasm: the table's layout is rust/server's"
FAULT_CASES = 1000
STUB = 1000


def environment():
    """PATH with cargo; the gate does not source emsdk for checks."""
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([str(Path.home() / ".cargo" / "bin"), env["PATH"]])
    return env


def reference_body(out: Path) -> Path:
    """The reference SV_Status_f, extracted exactly as before the
    re-root: from the IDT3_C_STATUS guard to the product arm."""
    text = SOURCE.read_text()
    start = text.index(REFERENCE_START)
    middle = text.index(PRODUCT_START, start)
    reference = out / "reference.c"
    reference.write_text(text[text.index("\n", start) + 1:middle])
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
    seats = sum(line.count("^7") for line in lines if not line.startswith("map: "))
    stopped = sum(line == "Server is not running." for line in lines)
    return f"{seats} seat lines, {stopped} not running"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/status-table")
    ap.add_argument("--cases", type=int, default=4000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)
    stream = out / "status-table.stream"

    c_flags = [f'-DIMPL="{reference_body(out)}"']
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
        fault_stream = out / "status-table-faults.stream"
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
    print("STATUS TABLE CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
