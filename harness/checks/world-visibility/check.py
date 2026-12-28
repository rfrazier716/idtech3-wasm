#!/usr/bin/env python3
"""World visibility check: rust/render against tr_world.c.

Links driver.c and the renderer's map loader with each of the two, renders many
views of the maps of the harness pack without drawing, and compares what each
view put on the draw list, with its light and shadow bits, bounds, counters and
r_showcluster lines. The Rust arm is tr_world_rust.c (reference) over the
check-local shim in shim/, which calls the rust/render world API directly:
the E5 re-root keeps case volume and fault count unchanged, and this
check never links the binder. --negative-test also shows that a library
that sees nothing is caught, and each of a list of faults (faults.c).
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
FAULTS = range(1, 27)
FAULT_VIEWS = 1500  # enough to notice each fault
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


def build(out: Path, name: str, sources, env, flags=()) -> Path:
    module = out / f"{name}.js"
    # Symbols nobody calls here, such as OpenGL's, may be missing.
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", "-I", str(CODE), "-sUSE_SDL=2",
         *map(str, [HERE / "driver.c", GL2 / "tr_world.c", GL2 / "tr_main.c", GL2 / "tr_curve.c",
                    GL2 / "tr_extramath.c", CODE / "qcommon" / "q_math.c",
                    CODE / "qcommon" / "q_shared.c", *sources]),
         *flags, "-o", str(module), "-sSTACK_SIZE=5MB", "-sALLOW_MEMORY_GROWTH",
         "-sMAXIMUM_MEMORY=2GB", "-sENVIRONMENT=node", "-sNODERAWFS",
         "-sERROR_ON_UNDEFINED_SYMBOLS=0", "-sWARN_ON_UNDEFINED_SYMBOLS=0"],
        env=env, check=True)
    return module

def build_shim(out: Path, env) -> Path:
    """The check-local domain shim (shim/), wasm32 staticlib."""
    target_dir = out / "shim-target"
    subprocess.run(
        ["cargo", "build", "--release", "--locked",
         "--target", "wasm32-unknown-emscripten",
         "--target-dir", str(target_dir),
         "--manifest-path", str(HERE / "shim" / "Cargo.toml")],
        env=env, check=True)
    lib = target_dir / "wasm32-unknown-emscripten" / "release" / "libidt3_world_visibility_shim.a"
    # Same compiler_builtins strip as the snapshot-codec shim: both
    # languages use Emscripten's memcpy and friends.
    members = subprocess.run(["emar", "t", str(lib)], env=env,
                             capture_output=True, text=True, check=True).stdout.split()
    builtins = [m for m in members if m.startswith("compiler_builtins-")]
    if builtins:
        subprocess.run(["emar", "d", str(lib), *builtins], env=env, check=True)
    return lib


def run(module: Path, maps: list[Path], views: int, fault=0) -> list[str]:
    r = subprocess.run(["node", str(module), str(fault), str(views), *map(str, maps)],
                       capture_output=True, text=True)
    if not fault and (r.returncode or not r.stdout.endswith("done\n")):
        raise SystemExit(f"{module.name} failed:\n{r.stdout[-500:]}{r.stderr[-2000:]}")
    return [line.split(": ", 1)[-1] if line.startswith("map ") else line
            for line in r.stdout.splitlines()]


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path, default=ROOT / "dist-debug")
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/world-visibility")
    ap.add_argument("--views", type=int, default=20000, help="per map")
    ap.add_argument("--all-maps", action="store_true", help="also those outside the harness pack")
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    shutil.rmtree(out / "maps", ignore_errors=True)
    (out / "maps").mkdir(parents=True)
    maps = extract_maps(args.dist.resolve(), out / "maps", args.all_maps)

    shim = build_shim(out, env)
    wraps = [f"-Wl,--wrap={name}" for name in
             re.findall(r"WRAP\( .*?, (idt3_\w+),", (HERE / "faults.c").read_text())]
    assert len(wraps) == 2
    with ThreadPoolExecutor(3) as pool:
        c = pool.submit(build, out, "c", [], env, ["-DIDT3_C_WORLD"])
        rust = pool.submit(build, out, "rust_world",
                           [HERE / "faults.c", shim], env, wraps)
        # The stub replaces only the sight library; culling is not under
        # test here, so build it from the C bodies. Without this any
        # future driver path that reaches R_CullLocalBox would abort on
        # the undefined idt3_rs_cull_local_box (the door-visibility stub
        # failed exactly that way).
        stub = pool.submit(build, out, "stub", [HERE / "stub.c"], env, ["-DIDT3_C_CULL"])
        c, rust, stub = c.result(), rust.result(), stub.result()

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
            sound, same, nothing = pool.map(lambda module: run(module, maps, FAULT_VIEWS), (c, rust, stub))
            ok &= same == sound and nothing != sound
            print("negative test, library that sees nothing:", "caught" if nothing != sound else "MISSED")
            results = pool.map(lambda fault: run(rust, maps, FAULT_VIEWS, fault), FAULTS)
            missed = [f for f, result in zip(FAULTS, results) if result == sound]
            print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("WORLD VISIBILITY CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
