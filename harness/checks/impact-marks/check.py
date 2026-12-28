#!/usr/bin/env python3
"""Impact mark check: rust/render (render::MarkedWorld,
driven natively through drive.rs; E5 re-root) against the C
code in renderergl2/tr_marks.c (kept under IDT3_C_MARKS).

Builds the C arm with emcc; the Rust arm is a native binary
whose case generation mirrors driver.c exactly, Vary and
evaluation order included, with the map loading and the shim
glue around the crate made as the C glue made them. Both
print a hash of each answer, as before. Same cases, same
faults 1-19 (faults.c semantics in drive.rs, each in the
entry point it sat in), same does-nothing negative (fault
20, stub.c semantics). No case or fault removed."""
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
FAULTS = range(1, 20)
STUB_FAULT = 20
FAULT_QUERIES = 4000  # enough to notice each fault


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
         *map(str, [HERE / "driver.c", GL2 / "tr_bsp.c", GL2 / "tr_curve.c",
                    CODE / "qcommon" / "q_math.c", CODE / "qcommon" / "q_shared.c",
                    GL2 / "tr_marks.c"]),
         "-DIDT3_C_MARKS", "-o", str(module), "-sSTACK_SIZE=5MB",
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


def run(module: Path, world: Path, queries: int, fault=0) -> list[str]:
    argv = ["node", str(module)] if module.suffix == ".js" else [str(module)]
    r = subprocess.run([*argv, str(fault), str(world), str(queries)],
                       capture_output=True, text=True)
    if not fault and (r.returncode or not r.stdout.endswith("done\n")):
        raise SystemExit(f"{module.name} {world.name} failed:\n{r.stdout[-500:]}{r.stderr[-2000:]}")
    return r.stdout.splitlines()

def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path, default=ROOT / "dist-debug")
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/impact-marks")
    ap.add_argument("--queries", type=int, default=20000, help="per map and version of it")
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

        ok, pieces, seen = True, 0, {"flat": 0, "curved": 0, "mesh": 0}
        for world in maps:
            expected, got = pool.map(lambda module: run(module, world, args.queries), (c, rust))
            (out / f"{world.stem}.expected.txt").write_text("\n".join(expected))
            (out / f"{world.stem}.got.txt").write_text("\n".join(got))
            found = [f"{a}\n    {b}" for a, b in zip(expected, got) if a != b]
            if len(expected) != len(got):
                found.append(f"{len(expected)} lines\n    {len(got)} lines")
            ok &= not found
            here = sum(int(n) for n in re.findall(r" pieces (\d+) ", "\n".join(expected)))
            pieces += here
            for kind in seen:
                seen[kind] += sum(int(n) for n in re.findall(rf" {kind} (\d+)", "\n".join(expected)))
            print(f"{world.stem}: {len(expected)} lines, {here} fragments, {len(found)} differences",
                  flush=True)
            print("".join(f"  {line}\n" for line in found[:10]), end="")
    print(f"surfaces of each kind: {seen}")
    if pieces < 10000 or not all(seen.values()):
        print("not enough was tested: no maps, or not every kind of surface")
        ok = False

    if args.negative_test and maps:
        # the one with curves, if there is one
        world = max(maps, key=lambda m: int(re.search(
            r"curved (\d+)", (out / f"{m.stem}.expected.txt").read_text())[1]))
        reference = run(c, world, FAULT_QUERIES)
        with ThreadPoolExecutor(2) as pool:
            sound, nothing = pool.map(
                lambda fault: run(rust, world, FAULT_QUERIES, fault), (0, STUB_FAULT))
        ok &= sound == reference and nothing != reference
        print("negative test, library that does nothing:",
              "caught" if nothing != reference else "MISSED")
        with ThreadPoolExecutor(2) as pool:
            results = pool.map(lambda fault: run(rust, world, FAULT_QUERIES, fault), FAULTS)
        missed = [f for f, result in zip(FAULTS, results) if result == reference]
        print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
              + (f", missed {missed}" if missed else ""))
        ok &= not missed
    print("IMPACT MARK CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1

if __name__ == "__main__":
    sys.exit(main())
