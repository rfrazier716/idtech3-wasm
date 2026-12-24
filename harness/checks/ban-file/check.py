#!/usr/bin/env python3
"""Ban file check: the operator's rehash and the saves after it, which the Rust arm answers from
server::Lobby (drive.rs, a generated Cargo package over rust/server, never the binder), against the
reference bodies kept under IDT3_C_BANFILE in sv_ccmds.c.

The C reference (driver.c) starts every case from a seed list (so stale slots match), reads the
case's file the way SV_RehashBans_f does, prints the count and what SV_WriteBans writes, and
writes the stream the Rust arm reads. Both arms then print the same text, byte for byte.

--negative-test also runs a lobby that does nothing and each fault (drive.rs) is caught.
"""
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
STUB = 1000


def environment():
    """PATH with cargo; the gate does not source emsdk for checks."""
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([str(Path.home() / ".cargo" / "bin"), env["PATH"]])
    return env


def region(out: Path) -> Path:
    """The ban file region of sv_ccmds.c (reference and product arms; the reference is selected)."""
    ccmds = (SERVER / "sv_ccmds.c").read_text()
    start = ccmds.index("#ifdef IDT3_C_BANFILE")
    end = ccmds.index("#endif", ccmds.index("#else", start)) + len("#endif")
    path = out / "region.c"
    path.write_text(ccmds[start:end] + "\n")
    return path


def build_c(out: Path, part: Path, env) -> list:
    binary = out / "c"
    subprocess.run(
        ["cc", "-O2", "-DNDEBUG", "-w", "-DIDT3_C_BANFILE", f'-DREGION="{part}"',
         str(HERE / "driver.c"), "-o", str(binary)],
        env=env, check=True)
    return [str(binary)]


def build_rust(out: Path, env) -> list:
    """A generated Cargo package over rust/server (material-parse pattern), never the binder."""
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
    subprocess.run(["cargo", "build", "--release", "--quiet", "--manifest-path", str(package / "Cargo.toml"),
                    "--target-dir", str(package / "target")], cwd=ROOT / "rust", env=env, check=True)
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
    entries = sum(line.startswith("count ") and line != "count 0" for line in lines)
    written = sum(line.startswith("written ") and not line.startswith("written 0:") for line in lines)
    return f"{entries} listings with entries, {written} files written"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/ban-file")
    ap.add_argument("--cases", type=int, default=600)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)
    stream = out / "file.stream"

    part = region(out)
    with ThreadPoolExecutor(2) as pool:
        c = pool.submit(build_c, out, part, env)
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
        faults = int(subprocess.run([*rust, "--faults"], capture_output=True, check=True).stdout)
        nothing = run(rust, [str(stream), str(STUB)])
        caught = bool(differences(expected, nothing))
        ok &= caught
        print("negative test, library that does nothing:", "caught" if caught else "MISSED")
        with ThreadPoolExecutor(4) as pool:
            spoiled = list(pool.map(lambda f: differences(expected, run(rust, [str(stream), str(f)])),
                                    range(1, faults + 1)))
        missed = [f for f, found in enumerate(spoiled, 1) if not found]
        print(f"negative test, faults: {faults - len(missed)} of {faults} caught"
              + (f", missed {missed}" if missed else ""))
        ok &= not missed
    print("BAN FILE CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
