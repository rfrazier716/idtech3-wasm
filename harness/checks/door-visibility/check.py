#!/usr/bin/env python3
"""Door and platform visibility check: rust/render
(render::world::Map, driven natively through drive.rs; E5
re-root) against the C code in renderergl2/tr_world.c (kept
under IDT3_C_WORLD).

Builds the C arm with emcc; the Rust arm is a native binary
whose view generation mirrors driver.c exactly, with the map
loading and the shim glue around the crate made as the C glue
made them. Both print a hash of each view, as before. Same
views, same required faults (faults.c semantics in drive.rs,
in the door entry point they sat in), same sees-nothing
negative (fault 16, stub.c semantics). No view or fault
removed."""
import argparse
import os
import re
import shutil
import subprocess
import sys
import zipfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
CODE = ROOT / "engine" / "code"
GL2 = CODE / "renderergl2"
# Faults 1 (eye), 2 (axes), 3 (origin), 6 (far plane) and 8 (r_nocurves) are in faults.c but
# these views never make them change a door's answer, so they are not required to be caught.
FAULTS = [4, 5, 7, *range(9, 16)]
STUB_FAULT = 16
FAULT_VIEWS = 6000  # enough to notice each fault
FLAGS = re.compile(r" flags ([0-9a-f]+) ")
KINDS = {  # what the views have to have done at least once
    "drawn": lambda line: re.search(r" drawn [1-9]", line),
    "lights": lambda line: re.search(r" glowing [1-9]", line),
    "shadow view": lambda line: (m := FLAGS.search(line)) and int(m[1], 16) & 0x06,
    "orthographic": lambda line: (m := FLAGS.search(line)) and int(m[1], 16) & 0x10,
    "no world": lambda line: " world 0 " in line,
    "cluster entered": lambda line: line.startswith("cluster:"),
    "cluster found again": lambda line: line.startswith("found cluster:"),
    "brush model surfaces skipped": lambda line: re.search(r" beyond (?!cbf29ce484222325)", line),
    "door": lambda line: " door " in line,
    "door drawn": lambda line: re.search(r" door .* drawn [1-9]", line),
    "door lit": lambda line: re.search(r" door \d+\+\d+ lit 1 drawn [1-9]\d* \w+ glowing [1-9]", line),
}

def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for checks."""
    extra = [Path.home() / ".cargo" / "bin"]
    for emsdk in (Path.home() / ".emsdk", Path.home() / "workspace" / "emsdk"):
        extra += [emsdk, emsdk / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


def extract_maps(dist: Path, out: Path, everything: bool) -> list[Path]:
    """The maps of the harness pack, or of all packs."""
    packs = sorted((dist / "baseoa").glob("*.pk3"))
    if not everything:
        packs = [p for p in packs if p.name == "harness.pk3"] or packs
    maps = []
    for pack in packs:
        with zipfile.ZipFile(pack) as archive:
            for name in sorted(archive.namelist()):
                if name.lower().endswith(".bsp"):
                    maps.append(out / f"{pack.stem}-{Path(name).name}")
                    maps[-1].write_bytes(archive.read(name))
    return maps


def build(out: Path, env) -> Path:
    module = out / "c.js"
    # Symbols nobody calls here, such as OpenGL's, may be missing.
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", "-I", str(CODE), "-sUSE_SDL=2",
         *map(str, [HERE / "driver.c", GL2 / "tr_world.c", GL2 / "tr_main.c", GL2 / "tr_curve.c",
                    GL2 / "tr_extramath.c", CODE / "qcommon" / "q_math.c",
                    CODE / "qcommon" / "q_shared.c"]),
         "-DIDT3_C_WORLD", "-o", str(module), "-sSTACK_SIZE=5MB",
         "-sALLOW_MEMORY_GROWTH", "-sMAXIMUM_MEMORY=2GB", "-sENVIRONMENT=node",
         "-sNODERAWFS", "-sERROR_ON_UNDEFINED_SYMBOLS=0",
         "-sWARN_ON_UNDEFINED_SYMBOLS=0"],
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
render = {{ package = "idt3-render", path = "{ROOT / 'rust' / 'render'}" }}
formats = {{ package = "idt3-formats", path = "{ROOT / 'rust' / 'formats'}" }}
[workspace]
""")
    shutil.copyfile(ROOT / "rust" / "Cargo.lock", package / "Cargo.lock")
    subprocess.run(["cargo", "build", "--release", "--quiet",
                    "--manifest-path", str(package / "Cargo.toml"),
                    "--target-dir", str(package / "target")],
                   cwd=ROOT / "rust", env=env, check=True)
    return package / "target" / "release" / "drive"


def run(module: Path, maps: list[Path], views: int, fault=0) -> list[str]:
    argv = ["node", str(module)] if module.suffix == ".js" else [str(module)]
    r = subprocess.run([*argv, str(fault), str(views), *map(str, maps)],
                       capture_output=True, text=True)
    if not fault and (r.returncode or not r.stdout.endswith("done\n")):
        raise SystemExit(f"{module.name} failed:\n{r.stdout[-500:]}{r.stderr[-2000:]}")
    return [line.split(": ", 1)[-1] if line.startswith("map ") else line
            for line in r.stdout.splitlines()]

def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path, default=ROOT / "dist-debug")
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/door-visibility")
    ap.add_argument("--views", type=int, default=20000, help="per map")
    ap.add_argument("--all-maps", action="store_true", help="also those outside the harness pack")
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    shutil.rmtree(out / "maps", ignore_errors=True)
    (out / "maps").mkdir(parents=True)
    maps = extract_maps(args.dist.resolve(), out / "maps", args.all_maps)

    with ThreadPoolExecutor(2) as pool:
        c = pool.submit(build, out, env)
        rust = pool.submit(build_rust, out, env)
        c, rust = c.result(), rust.result()

        tested = dict.fromkeys(KINDS, 0)
        ok = bool(maps)
        for world in maps:
            expected, got = pool.map(lambda module: run(module, [world], args.views), (c, rust))
            (out / f"{world.stem}.expected.txt").write_text("\n".join(expected))
            (out / f"{world.stem}.got.txt").write_text("\n".join(got))
            found = [f"{a}\n    {b}" for a, b in zip(expected, got) if a != b]
            if len(expected) != len(got):
                found.append(f"{len(expected)} lines\n    {len(got)} lines")
            ok &= not found
            for kind, seen in KINDS.items():
                tested[kind] += sum(bool(seen(line)) for line in expected)
            print(f"{world.stem}: {len(expected)} lines, {len(found)} differences", flush=True)
            print("".join(f"  {line}\n" for line in found[:10]), end="")
        print(f"compared: {tested}")
        if not all(tested.values()):
            print("not enough was tested: no maps, or not every kind of view")
            ok = False

        if args.negative_test and maps:
            reference = run(c, maps, FAULT_VIEWS)
            sound, nothing = pool.map(
                lambda fault: run(rust, maps, FAULT_VIEWS, fault), (0, STUB_FAULT))
            ok &= sound == reference and nothing != reference
            print("negative test, library that sees nothing:",
                  "caught" if nothing != reference else "MISSED")
            with ThreadPoolExecutor(2) as pool:
                results = pool.map(lambda fault: run(rust, maps, FAULT_VIEWS, fault), FAULTS)
            missed = [f for f, result in zip(FAULTS, results) if result == reference]
            print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("DOOR VISIBILITY CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1

if __name__ == "__main__":
    sys.exit(main())
