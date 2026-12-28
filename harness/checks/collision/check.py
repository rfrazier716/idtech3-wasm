#!/usr/bin/env python3
"""Collision check: Rust collision crate against cm_*.c.

Links driver.c with the five C collision files (cm_load.c, cm_patch.c,
cm_polylib.c, cm_test.c, cm_trace.c) and with cm_rust.c + the
check-local shim in shim/ over the rust/collision domain API (the
seven unlinked idt3_rs_cm_* binder crossings retired at M7.3; this
re-root keeps case volume and fault count unchanged),
then compares outputs across the build's real .bsp maps and generated
synthetic maps (bevels, curved/wrapped patches, capsules, rotated submodels,
zero-length traces, starts in solid, PVS, area portals, debug polygons, and
malformed BSP errors).
--negative-test also proves that a do-nothing stub fails every section and
that each of 23 targeted faults in faults.c is caught.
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

import corpus

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
CODE = ROOT / "engine" / "code"
QCOMMON = CODE / "qcommon"
SECTIONS = {"world", "synth", "unvised", "capsule", "errors"}
FAULTS = range(1, 24)


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for checks."""
    emsdk = Path.home() / "workspace" / "emsdk"
    extra = [Path.home() / ".cargo" / "bin", emsdk, emsdk / "upstream" / "emscripten"]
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


def build(out: Path, name: str, sources, env, flags=()) -> Path:
    module = out / f"{name}.js"
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", "-ftrivial-auto-var-init=zero",
         "-I", str(CODE), "-I", str(HERE),
         str(HERE / "driver.c"), str(HERE / "host.c"),
         str(QCOMMON / "q_math.c"), str(QCOMMON / "q_shared.c"), str(QCOMMON / "md4.c"),
         *map(str, sources), *flags,
         "-o", str(module), "-sSTACK_SIZE=5MB", "-sALLOW_MEMORY_GROWTH",
         "-sENVIRONMENT=node", "-sNODERAWFS"],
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
    lib = target_dir / "wasm32-unknown-emscripten" / "release" / "libidt3_collision_shim.a"
    members = subprocess.run(["emar", "t", str(lib)], env=env,
                             capture_output=True, text=True, check=True).stdout.split()
    builtins = [m for m in members if m.startswith("compiler_builtins-")]
    if builtins:
        subprocess.run(["emar", "d", str(lib), *builtins], env=env, check=True)
    return lib


def run(module: Path, corpus_dir: Path, maps: list[Path], fault=0, section="all") -> list[str]:
    cmd = ["node", str(module), str(fault), str(corpus_dir), section, *map(str, maps)]
    r = subprocess.run(cmd, capture_output=True, text=True)
    if r.returncode and not fault:
        raise SystemExit(f"{module.name} failed:\n{r.stdout[-500:]}{r.stderr[-2000:]}")
    return r.stdout.splitlines()


def differences(a: list[str], b: list[str]) -> list[str]:
    found = [f"{x}\n    {y}" for x, y in zip(a, b) if x != y]
    if len(a) != len(b):
        found.append(f"{len(a)} lines\n    {len(b)} lines")
    return found


def in_section(lines: list[str], section: str) -> list[str]:
    return [line for line in lines if line.startswith(section + " ")]


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path, default=ROOT / "dist-debug")
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/collision")
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, dist = args.out.resolve(), args.dist.resolve()
    shutil.rmtree(out / "corpus", ignore_errors=True)
    shutil.rmtree(out / "maps", ignore_errors=True)
    corpus_dir = out / "corpus"
    corpus.generate(corpus_dir)
    maps = extract_maps(dist, out / "maps")
    env = environment()

    shim = build_shim(out, env)

    faults_text = (HERE / "faults.c").read_text()
    header_text = (QCOMMON / "cm_rust.h").read_text()
    wraps = [f"-Wl,--wrap={name}"
             for name in re.findall(r"^WRAP\(\s*[^,]+,\s*(idt3_rs_cm_\w+)\s*,", faults_text, re.M)]
    assert wraps and all(w.split("=")[1] in header_text for w in wraps)

    c_sources = [QCOMMON / f"cm_{part}.c" for part in ("load", "patch", "polylib", "test", "trace")]
    c_mod = build(out, "c", c_sources, env)
    rust_mod = build(
        out, "rust_cm",
        [QCOMMON / "cm_rust.c", HERE / "faults.c", shim],
        env, [*wraps, "-DIDT3_CM_CHECK_ONLY"])

    with ThreadPoolExecutor(2) as pool:
        expected, got = pool.map(lambda m: run(m, corpus_dir, maps), (c_mod, rust_mod))
    (out / "expected.txt").write_text("\n".join(expected))
    (out / "got.txt").write_text("\n".join(got))
    found = differences(expected, got)
    world_summary = next((l for l in expected if l.startswith("world total:")), "")
    print(f"{len(expected)} cases, {len(maps)} real map(s), {world_summary}")
    print(f"C against Rust: {len(found)} differences")
    print("".join(f"  {line}\n" for line in found[:20]), end="")
    ok = not found
    if not maps:
        print("no real .bsp maps were found in dist/baseoa/*.pk3")
        ok = False

    if args.negative_test:
        stub = run(build(out, "stub", [HERE / "stub.c"], env), corpus_dir, maps)
        caught_sections = {s for s in SECTIONS if in_section(stub, s) != in_section(expected, s)}
        print(f"negative test, stub that does nothing: caught in {len(caught_sections)} of "
              f"{len(SECTIONS)} sections")
        ok &= caught_sections == SECTIONS

        def caught(fault):
            for section in ("synth", "capsule", "errors", "world"):
                if run(rust_mod, corpus_dir, maps, fault, section) != in_section(expected, section):
                    return True
            return False

        with ThreadPoolExecutor(2) as pool:
            missed = [f for f, seen in zip(FAULTS, pool.map(caught, FAULTS)) if not seen]
        print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
              + (f", missed {missed}" if missed else ""))
        ok &= not missed

    print("COLLISION CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
