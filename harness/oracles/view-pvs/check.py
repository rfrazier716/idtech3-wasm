#!/usr/bin/env python3
"""View-PVS oracle: cgame's trap_R_inPVS, Rust (rust/collision through
cm_rust.c) against the C rule of tr_world.c R_inPVS on the cm_*.c tree.

Builds driver.c twice with emcc (C: cm_*.c + reference.c; Rust: cm_rust.c +
libidt3_binder.a) and compares every line on the real .bsp maps of the build's
packs. --negative-test also proves that a do-nothing stub and each fault in
faults.c change the output.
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


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for oracles."""
    emsdk = Path.home() / "workspace" / "emsdk"
    extra = [Path.home() / ".cargo" / "bin", emsdk, emsdk / "upstream" / "emscripten",
             Path.home() / ".emsdk", Path.home() / ".emsdk" / "upstream" / "emscripten"]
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


def run(module: Path, maps: list[Path], fault=0, section="all") -> list[str]:
    r = subprocess.run(["node", str(module), str(fault), section, *map(str, maps)],
                       capture_output=True, text=True)
    if r.returncode and not fault:
        raise SystemExit(f"{module.name} failed:\n{r.stdout[-500:]}{r.stderr[-2000:]}")
    return r.stdout.splitlines()


def differences(a: list[str], b: list[str]) -> list[str]:
    found = [f"{x}\n    {y}" for x, y in zip(a, b) if x != y]
    if len(a) != len(b):
        found.append(f"{len(a)} lines\n    {len(b)} lines")
    return found


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path, default=ROOT / "dist")
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/view-pvs")
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, dist = args.out.resolve(), args.dist.resolve()
    shutil.rmtree(out / "maps", ignore_errors=True)
    maps = extract_maps(dist, out / "maps")
    env = environment()

    subprocess.run([str(ROOT / "binder" / "build.sh"), str(out / "rust")], env=env, check=True)
    c_sources = [*(QCOMMON / f"cm_{part}.c" for part in ("load", "patch", "polylib", "test", "trace")),
                 HERE / "reference.c"]
    c_mod = build(out, "c", c_sources, env)
    rust_mod = build(out, "rust_pvs",
                     [QCOMMON / "cm_rust.c", HERE / "faults.c", out / "rust" / "libidt3_binder.a"],
                     env, ["-Wl,--wrap=idt3_rs_cm_sees"])

    with ThreadPoolExecutor(2) as pool:
        expected, got = pool.map(lambda m: run(m, maps), (c_mod, rust_mod))
    (out / "expected.txt").write_text("\n".join(expected))
    (out / "got.txt").write_text("\n".join(got))
    found = differences(expected, got)
    totals = [line for line in expected if " total " in line]
    print(f"{len(expected)} lines, {len(maps)} real map(s)")
    print("".join(f"  {line}\n" for line in totals), end="")
    print(f"C against Rust: {len(found)} differences")
    print("".join(f"  {line}\n" for line in found[:20]), end="")
    ok = not found
    if not maps:
        print("no real .bsp maps were found in dist/baseoa/*.pk3")
        ok = False

    if args.negative_test:
        stub = run(build(out, "stub", [HERE / "stub.c"], env), maps)
        stub_caught = stub != expected
        print(f"negative test, stub that does nothing: {'caught' if stub_caught else 'MISSED'}")
        ok &= stub_caught

        with ThreadPoolExecutor(2) as pool:
            outputs = list(pool.map(lambda f: run(rust_mod, maps, f), FAULTS))
        missed = [f for f, lines in zip(FAULTS, outputs) if lines == expected]
        print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
              + (f", missed {missed}" if missed else ""))
        ok &= not missed

    print("VIEW-PVS ORACLE:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
