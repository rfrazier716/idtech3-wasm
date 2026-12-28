#!/usr/bin/env python3
"""Map checksum check: rust/vfs (vfs::block_checksum, driven natively
through drive.rs; E5 re-root) against Com_BlockChecksum in
qcommon/md4.c, which has left the product.

Builds the C arm with emcc as before; the Rust arm is a native binary
whose case generation mirrors driver.c exactly. Runs every length up
to 300 bytes, random lengths up to a megabyte, one 4 MB buffer and the
maps of the pack through both, and compares the checksums.
--negative-test also shows a library that does nothing (fault 6,
stub.c semantics) and each fault 1-5 (faults.c semantics in drive.rs)
is caught. No case or fault removed.
"""
import argparse
import os
import shutil
import subprocess
import sys
import zipfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
CODE = ROOT / "engine" / "code"
QCOMMON = CODE / "qcommon"
FAULTS = range(1, 6)
FAULT_CASES = 300


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for checks."""
    extra = [Path.home() / ".cargo" / "bin"]
    for emsdk in (Path.home() / ".emsdk", Path.home() / "workspace" / "emsdk"):
        extra += [emsdk, emsdk / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


def extract_maps(dist: Path, out_dir: Path) -> list[Path]:
    maps = {}
    for pack in sorted((dist / "baseoa").glob("*.pk3")):
        with zipfile.ZipFile(pack) as z:
            for name in z.namelist():
                if name.lower().endswith(".bsp"):
                    maps[Path(name).name] = z.read(name)
    out_dir.mkdir(parents=True, exist_ok=True)
    paths = []
    for name in sorted(maps):
        (out_dir / name).write_bytes(maps[name])
        paths.append(out_dir / name)
    return paths


def build(out: Path, name: str, sources, env, flags=()) -> Path:
    module = out / f"{name}.js"
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", "-I", str(CODE),
         str(HERE / "driver.c"), *map(str, sources), *flags,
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
vfs = {{ package = "idt3-vfs", path = "{ROOT / 'rust' / 'vfs'}" }}
[workspace]
""")
    shutil.copyfile(ROOT / "rust" / "Cargo.lock", package / "Cargo.lock")
    subprocess.run(["cargo", "build", "--release", "--quiet",
                    "--manifest-path", str(package / "Cargo.toml"),
                    "--target-dir", str(package / "target")],
                   cwd=ROOT / "rust", env=env, check=True)
    return package / "target" / "release" / "drive"


def run(module: Path, cases: int, maps, fault=0) -> list[str]:
    argv = ["node", str(module)] if module.suffix == ".js" else [str(module)]
    r = subprocess.run([*argv, str(fault), str(cases), *map(str, maps)],
                       capture_output=True, text=True)
    if r.returncode or not r.stdout.endswith("done\n"):
        raise SystemExit(f"{module.name} failed:\n{r.stdout[-500:]}{r.stderr[-2000:]}")
    return r.stdout.splitlines()


def differences(expected: list[str], got: list[str]) -> list[str]:
    found = [f"{a}  !=  {b}" for a, b in zip(expected, got) if a != b]
    if len(expected) != len(got):
        found.append(f"{len(expected)} lines != {len(got)} lines")
    return found


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path, default=ROOT / "dist-debug")
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/map-checksum")
    ap.add_argument("--cases", type=int, default=3000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)
    maps = extract_maps(args.dist.resolve(), out / "maps")

    with ThreadPoolExecutor(2) as pool:
        c = pool.submit(build, out, "c", [QCOMMON / "md4.c"], env)
        rust = pool.submit(build_rust, out, env)
        c, rust = c.result(), rust.result()
        stub = rust  # fault 6: does-nothing library

        expected, got = pool.map(lambda module: run(module, args.cases, maps), (c, rust))
        found = differences(expected, got)
        print(f"{len(expected) - 2} checksums ({len(maps)} maps), {len(found)} differences")
        for line in found[:10]:
            print("  ", line)
        ok = not found
        if not maps:
            print("no maps found in", args.dist / "baseoa", "(synthetic buffers only)")

        if args.negative_test:
            reference = run(c, FAULT_CASES, [])
            nothing = run(stub, FAULT_CASES, [], 6)
            caught = bool(differences(reference, nothing))
            ok &= caught
            print("negative test, library that does nothing:", "caught" if caught else "MISSED")
            results = pool.map(lambda fault: run(rust, FAULT_CASES, [], fault), FAULTS)
            missed = [f for f, r in zip(FAULTS, results) if not differences(reference, r)]
            print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("MAP CHECKSUM CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
