#!/usr/bin/env python3
"""Download requests check: the first download round for a name a
client asked for, settled through server::Server's download round
(drive.rs, a generated Cargo package over rust/server and
rust/netcode, never the binder), against the reference
SV_WriteDownloadToClient kept under IDT3_C_DOWNLOADS in sv_client.c.

The C reference (driver.c) generates the requests (referenced and
unreferenced pk3s, id and Team Arena paks, downloads disabled, pure
and not, names cut at the path limit, a referenced list past the
token limit), runs the first write through the reference body,
prints the return, the client fields and the console/message log,
and writes the stream the Rust arm reads. Both arms print the same
text, byte for byte.

--negative-test also runs a domain that does nothing and each fault
(drive.rs) is caught.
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
SOURCE = ROOT / "engine" / "code" / "server" / "sv_client.c"
FAULT_CASES = 1500
REFERENCE_START = "#ifdef IDT3_C_DOWNLOADS"
PRODUCT_START = "#else // idtech3-wasm: whether a download is served"
STUB = 1000


def environment():
    """PATH with cargo; the gate does not source emsdk for checks."""
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([str(Path.home() / ".cargo" / "bin"), env["PATH"]])
    return env


def reference_body(out: Path) -> Path:
    """The reference SV_WriteDownloadToClient, extracted exactly as
    before the re-root: from the IDT3_C_DOWNLOADS guard to the
    product arm."""
    text = SOURCE.read_text()
    start = text.index(REFERENCE_START)
    middle = text.index(PRODUCT_START, start)
    reference = out / "reference.c"
    reference.write_text(text[text.index("\n", start) + 1:middle])
    return reference


def build_c(out: Path, body: Path, env) -> list:
    binary = out / "c"
    subprocess.run(
        ["cc", "-O2", "-DNDEBUG", "-w", f'-DIMPL="{body}"',
         str(HERE / "driver.c"), "-o", str(binary)],
        env=env, check=True)
    return [str(binary)]


def build_rust(out: Path, env) -> list:
    """A generated Cargo package over rust/server and rust/netcode
    (material-parse pattern), never the binder."""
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
netcode = {{ package = "idt3-netcode", path = "{ROOT / 'rust' / 'netcode'}" }}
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
    refused = sum(line == "long -1" for line in lines)
    served = sum("beginning" in line for line in lines)
    return f"{served} served, {refused} refused"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/download-requests")
    ap.add_argument("--cases", type=int, default=6000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)
    stream = out / "download-requests.stream"

    body = reference_body(out)
    with ThreadPoolExecutor(2) as pool:
        c = pool.submit(build_c, out, body, env)
        rust = pool.submit(build_rust, out, env)
        c, rust = c.result(), rust.result()

    expected = run(c, [str(stream), str(args.cases)])
    got = run(rust, [str(stream)])
    found = differences(expected, got)
    print(f"{args.cases} requests ({outcomes(expected)}), {len(found)} differences")
    for line in found[:10]:
        print("  ", line)
    ok = not found

    if args.negative_test:
        fault_stream = out / "download-requests-faults.stream"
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
    print("DOWNLOAD REQUESTS CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
