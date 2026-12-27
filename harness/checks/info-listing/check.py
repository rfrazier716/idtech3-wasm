#!/usr/bin/env python3
"""Info listing check: rust/netcode (netcode::info::listing, driven
natively through drive.rs; E5 re-root) against the reference
Info_Print body kept under IDT3_C_INFOPRINT in common.c.

Extracts the reference body from common.c and builds driver.c
around it with emcc; the Rust arm is a native binary whose case
generation mirrors driver.c exactly and which replicates the
product printing loop around the crate call. Both run the same
fixed and generated info strings (leading, doubled and trailing
separators, keys around the 20-column pad, empty keys and values,
dangling keys, values past Com_Printf's 4096-byte message, carets
and high bytes) and the console output is compared byte for byte (high bytes
escaped as \\xNN in both arms, so node cannot mangle the C arm's stdout).
Same cases, same faults 1-8 (faults.c semantics in drive.rs),
same does-nothing negative (fault 9, stub.c semantics). No case
or fault removed.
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
SOURCE = ROOT / "engine" / "code" / "qcommon" / "common.c"
FAULTS = range(1, 9)
STUB_FAULT = 9
FAULT_CASES = 1500
REFERENCE_START = "#ifdef IDT3_C_INFOPRINT"
PRODUCT_START = "#else // idtech3-wasm: the listing's lines are rust/netcode's"


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for checks."""
    extra = [Path.home() / ".cargo" / "bin"]
    for emsdk in (Path.home() / ".emsdk", Path.home() / "workspace" / "emsdk"):
        extra += [emsdk, emsdk / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


def reference_body(out: Path) -> Path:
    """The reference Info_Print, in its own file."""
    text = SOURCE.read_text()
    start = text.index(REFERENCE_START)
    middle = text.index(PRODUCT_START, start)
    reference = out / "reference.c"
    reference.write_text(text[text.index("\n", start) + 1:middle])
    return reference


def build(out: Path, body: Path, env) -> Path:
    module = out / "c.js"
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", f'-DIMPL="{body}"',
         str(HERE / "driver.c"),
         "-o", str(module), "-sALLOW_MEMORY_GROWTH", "-sENVIRONMENT=node", "-sNODERAWFS",
         "-sERROR_ON_UNDEFINED_SYMBOLS=0", "-sWARN_ON_UNDEFINED_SYMBOLS=0"],
        env=env, check=True)
    return module


def build_rust(out: Path, env) -> Path:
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
netcode = {{ package = "idt3-netcode", path = "{ROOT / 'rust' / 'netcode'}" }}
[workspace]
""")
    shutil.copyfile(ROOT / "rust" / "Cargo.lock", package / "Cargo.lock")
    subprocess.run(["cargo", "build", "--release", "--quiet",
                    "--manifest-path", str(package / "Cargo.toml"),
                    "--target-dir", str(package / "target")],
                   cwd=ROOT / "rust", env=env, check=True)
    return package / "target" / "release" / "drive"


def run(module: Path, cases: int, fault=0) -> list[str]:
    argv = ["node", str(module)] if module.suffix == ".js" else [str(module)]
    r = subprocess.run([*argv, str(fault), str(cases)],
                       capture_output=True, text=True, errors="surrogateescape")
    if r.returncode or not r.stdout.endswith("done\n"):
        raise SystemExit(f"{module.name} failed:\n{r.stdout[-500:]}{r.stderr[-2000:]}")
    return r.stdout.splitlines()


def differences(expected: list[str], got: list[str]) -> list[str]:
    found = [f"{a}  !=  {b}" for a, b in zip(expected, got) if a != b]
    if len(expected) != len(got):
        found.append(f"{len(expected)} lines != {len(got)} lines")
    return found


def outcomes(lines: list[str]) -> str:
    missing = sum(line.endswith(" MISSING VALUE") for line in lines)
    long = sum(len(line) > 4000 for line in lines)
    return f"{missing} missing values, {long} lines past 4000 bytes"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/info-listing")
    ap.add_argument("--cases", type=int, default=4000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)

    reference = reference_body(out)
    with ThreadPoolExecutor(2) as pool:
        c = pool.submit(build, out, reference, env)
        rust = pool.submit(build_rust, out, env)
        c, rust = c.result(), rust.result()

        expected, got = pool.map(lambda module: run(module, args.cases), (c, rust))
        found = differences(expected, got)
        print(f"{len(expected) - 1} lines ({outcomes(expected)}), {len(found)} differences")
        for line in found[:10]:
            print("  ", line)
        ok = not found

        if args.negative_test:
            reference_lines = run(c, FAULT_CASES)
            nothing = run(rust, FAULT_CASES, STUB_FAULT)
            caught = bool(differences(reference_lines, nothing))
            ok &= caught
            print("negative test, library that does nothing:", "caught" if caught else "MISSED")
            results = pool.map(lambda fault: run(rust, FAULT_CASES, fault), FAULTS)
            missed = [f for f, r in zip(FAULTS, results) if not differences(reference_lines, r)]
            print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("INFO LISTING CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
