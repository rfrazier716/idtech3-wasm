#!/usr/bin/env python3
"""Impact mark oracle: rust/render against tr_marks.c.

Links driver.c and the renderer's map loader with each of the two, projects
polygons onto the maps of the build under test, and compares what a guest would
get. --negative-test also shows that a library that does nothing is caught, and
each of a list of faults (faults.c).
"""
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
FAULT_QUERIES = 4000  # enough to notice each fault


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for oracles."""
    emsdk = Path.home() / "workspace" / "emsdk"
    extra = [Path.home() / ".cargo" / "bin", emsdk, emsdk / "upstream" / "emscripten"]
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


def build(out: Path, name: str, sources, env, flags=()) -> Path:
    module = out / f"{name}.js"
    # Symbols nobody calls here, such as OpenGL's, may be missing.
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", "-I", str(CODE), "-sUSE_SDL=2",
         *map(str, [HERE / "driver.c", GL2 / "tr_bsp.c", GL2 / "tr_curve.c",
                    CODE / "qcommon" / "q_math.c", CODE / "qcommon" / "q_shared.c", *sources]),
         *flags, "-o", str(module), "-sSTACK_SIZE=5MB", "-sALLOW_MEMORY_GROWTH",
         "-sMAXIMUM_MEMORY=2GB", "-sENVIRONMENT=node", "-sNODERAWFS",
         "-sERROR_ON_UNDEFINED_SYMBOLS=0", "-sWARN_ON_UNDEFINED_SYMBOLS=0"],
        env=env, check=True)
    return module


def run(module: Path, world: Path, queries: int, fault=0) -> list[str]:
    r = subprocess.run(["node", str(module), str(fault), str(world), str(queries)],
                       capture_output=True, text=True)
    if not fault and (r.returncode or not r.stdout.endswith("done\n")):
        raise SystemExit(f"{module.name} {world.name} failed:\n{r.stdout[-500:]}{r.stderr[-2000:]}")
    return r.stdout.splitlines()


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path, default=ROOT / "dist")
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/impact-marks")
    ap.add_argument("--queries", type=int, default=20000, help="per map and version of it")
    ap.add_argument("--all-maps", action="store_true", help="also those outside the harness pack")
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    shutil.rmtree(out / "maps", ignore_errors=True)
    (out / "maps").mkdir(parents=True)
    maps = extract_maps(args.dist.resolve(), out / "maps", args.all_maps)

    subprocess.run([str(ROOT / "binder" / "build.sh"), str(out / "rust")], env=env, check=True)
    wraps = [f"-Wl,--wrap={name}" for name in
             re.findall(r"WRAP\( .*?, (idt3_\w+),", (HERE / "faults.c").read_text())]
    assert len(wraps) == 2
    with ThreadPoolExecutor(2) as pool:
        c = pool.submit(build, out, "c", [GL2 / "tr_marks.c"], env, ["-DIDT3_C_MARKS"])
        rust = pool.submit(build, out, "rust_marks",
                           [GL2 / "tr_marks_rust.c", HERE / "faults.c",
                            out / "rust" / "libidt3_binder.a"], env, wraps)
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
        sound = run(c, world, FAULT_QUERIES)
        ok &= run(rust, world, FAULT_QUERIES) == sound
        caught = run(build(out, "stub", [GL2 / "tr_marks_rust.c", HERE / "stub.c"], env),
                     world, FAULT_QUERIES) != sound
        print("negative test, library that does nothing:", "caught" if caught else "MISSED")
        ok &= caught
        with ThreadPoolExecutor(2) as pool:
            results = pool.map(lambda fault: run(rust, world, FAULT_QUERIES, fault), FAULTS)
            missed = [f for f, result in zip(FAULTS, results) if result == sound]
        print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
              + (f", missed {missed}" if missed else ""))
        ok &= not missed
    print("IMPACT MARK ORACLE:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
