#!/usr/bin/env python3
"""Ban by seat check: banUser and banClient composed by
server::Server::operator_orders (drive.rs, a generated Cargo package over
rust/server, never the binder), against the reference SV_Ban_f and
SV_BanNum_f kept under IDT3_C_KICKS in sv_ccmds.c.

The C reference (driver.c) generates the rooms and arguments (the host's
seat, bots, empty seats, bad numbers, authorize states, the server not
running), runs them through the reference bodies, prints the console
including the packets sent, and writes the stream the Rust arm reads.
Both arms print the same text, byte for byte.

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
KICKS_START = "#ifdef IDT3_C_KICKS // idtech3-wasm: reference only"
KICKS_PRODUCT = "#else // idtech3-wasm: which seats a kick drops"
BAN_START = "static void SV_Ban_f( void ) {"
BAN_END = "#ifdef IDT3_C_BANFILE"
FAULT_CASES = 1000
STUB = 1000


def environment():
    """PATH with cargo; the gate does not source emsdk for checks."""
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([str(Path.home() / ".cargo" / "bin"), env["PATH"]])
    return env


def reference_body(out: Path) -> Path:
    """The kick region (both halves) and SV_Ban_f/SV_BanNum_f,
    extracted exactly as before the re-root; IDT3_C_KICKS
    picks the reference half at compile time."""
    text = SOURCE.read_text()
    start = text.index(KICKS_START)
    end = text.index("\n#endif", text.index(KICKS_PRODUCT, start)) + len("\n#endif\n")
    num = text.index(BAN_START)
    num_end = text.rindex("#endif", num, text.index(BAN_END, num))
    if text[num:num_end].count("IDT3_C_KICKS") != 2:
        raise SystemExit("the ban commands keep no IDT3_C_KICKS reference")
    reference = out / "reference.c"
    reference.write_text(text[start:end] + "\n" + text[num:num_end])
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
    stream = out / "bannum.stream"

    c_flags = [f'-DIMPL="{reference_body(out)}"', "-DIDT3_C_KICKS"]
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
        fault_stream = out / "bannum-faults.stream"
        reference_lines = run(c, [str(fault_stream), str(FAULT_CASES)])
        faults = int(subprocess.run([*rust, "--faults"], capture_output=True,
                                     check=True).stdout)
        nothing = run(rust, [str(fault_stream), str(STUB)])
        caught = bool(differences(reference_lines, nothing))
        ok &= caught
        print("negative test, empty outcome:", "caught" if caught else "MISSED")
        with ThreadPoolExecutor(4) as pool:
            spoiled = list(pool.map(
                lambda f: differences(reference_lines,
                                      run(rust, [str(fault_stream), str(f)])),
                range(1, faults + 1)))
        missed = [f for f, found in enumerate(spoiled, 1) if not found]
        print(f"negative test, faults: {faults - len(missed)} of {faults} caught"
              + (f", missed {missed}" if missed else ""))
        ok &= not missed
    print("BANNUM CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
