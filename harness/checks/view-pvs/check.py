#!/usr/bin/env python3
"""View-PVS check: cgame's trap_R_inPVS, rust/collision
(collision::Space::sees, driven natively through drive.rs; E5
re-root) against the C rule of tr_world.c R_inPVS on the cm_*.c
tree (reference.c).

Builds the C arm with emcc as before; the Rust arm is a native
binary whose case generation mirrors driver.c exactly, seeding its
points with the map checksum from rust/vfs as CM_LoadMap did.
Compares every line, each eye's 384 answers packed as bits, on the
real .bsp maps of the build's packs. Same cases, same faults 1-5
(faults.c semantics in drive.rs), same does-nothing negative
(fault 6, stub.c semantics). No case or fault removed.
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
STUB_FAULT = 6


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
        dest = out_dir / name
        dest.write_bytes(maps[name])
        paths.append(dest)
    return paths


def build(out: Path, env) -> Path:
    module = out / "c.js"
    sources = [*(QCOMMON / f"cm_{part}.c" for part in ("load", "patch", "polylib", "test", "trace")),
               HERE / "reference.c"]
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", "-ftrivial-auto-var-init=zero",
         "-I", str(CODE), "-I", str(HERE),
         str(HERE / "driver.c"), str(HERE / "host.c"),
         str(QCOMMON / "q_math.c"), str(QCOMMON / "q_shared.c"), str(QCOMMON / "md4.c"),
         *map(str, sources),
         "-o", str(module), "-sSTACK_SIZE=5MB", "-sALLOW_MEMORY_GROWTH",
         "-sENVIRONMENT=node", "-sNODERAWFS"],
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
collision = {{ package = "idt3-collision", path = "{ROOT / 'rust' / 'collision'}" }}
vfs = {{ package = "idt3-vfs", path = "{ROOT / 'rust' / 'vfs'}" }}
[workspace]
""")
    shutil.copyfile(ROOT / "rust" / "Cargo.lock", package / "Cargo.lock")
    subprocess.run(["cargo", "build", "--release", "--quiet",
                    "--manifest-path", str(package / "Cargo.toml"),
                    "--target-dir", str(package / "target")],
                   cwd=ROOT / "rust", env=env, check=True)
    return package / "target" / "release" / "drive"


def run(module: Path, maps: list[Path], fault=0, section="all") -> list[str]:
    argv = ["node", str(module)] if module.suffix == ".js" else [str(module)]
    r = subprocess.run([*argv, str(fault), section, *map(str, maps)],
                       capture_output=True, text=True)
    if r.returncode:
        raise SystemExit(f"{module.name} failed:\n{r.stdout[-500:]}{r.stderr[-2000:]}")
    return r.stdout.splitlines()


def differences(expected: list[str], got: list[str]) -> tuple[int, list[str]]:
    found = []
    count = 0
    for a, b in zip(expected, got):
        if a != b:
            count += 1
            if len(found) < 10:
                found.append(f"{a[:160]}  !=  {b[:160]}")
    if len(expected) != len(got):
        count += 1
        found.append(f"{len(expected)} lines != {len(got)} lines")
    return count, found


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path, default=ROOT / "dist-debug")
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/view-pvs")
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, dist = args.out.resolve(), args.dist.resolve()
    out.mkdir(parents=True, exist_ok=True)
    shutil.rmtree(out / "maps", ignore_errors=True)
    maps = extract_maps(dist, out / "maps")
    env = environment()

    with ThreadPoolExecutor(2) as pool:
        c = pool.submit(build, out, env)
        rust = pool.submit(build_rust, out, env)
        c, rust = c.result(), rust.result()

        expected, got = pool.map(lambda module: run(module, maps), (c, rust))
        count, found = differences(expected, got)
        totals = [line for line in expected if " total " in line]
        print(f"{len(expected)} lines, {len(maps)} real map(s)")
        print("".join(f"  {line}\n" for line in totals), end="")
        print(f"C against Rust: {count} differences")
        for line in found:
            print("  ", line)
        ok = count == 0
        if not maps:
            print("no real .bsp maps were found in dist/baseoa/*.pk3")
            ok = False

        if args.negative_test:
            reference = run(c, maps)
            nothing = run(rust, maps, STUB_FAULT)
            caught = differences(reference, nothing)[0] > 0
            ok &= caught
            print("negative test, library that does nothing:", "caught" if caught else "MISSED")
            results = pool.map(lambda fault: run(rust, maps, fault), FAULTS)
            missed = [f for f, r in zip(FAULTS, results) if differences(reference, r)[0] == 0]
            print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("VIEW-PVS CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
