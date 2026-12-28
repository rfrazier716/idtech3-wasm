#!/usr/bin/env python3
"""Snapshot codec check: the Rust codec against msg.c and huffman.c.

Links driver.c with each of the two and compares what they print, case by
case. The Rust arm is msg_rust.c (reference) over the check-local shim
in shim/, which calls the rust/netcode domain API directly: the
idt3_rs_msg_* binder crossings left the product at M7.3, and this
re-root keeps case volume and fault count unchanged, and this check
never links the binder. The cases are generated messages, states, commands, texts and connect
packets, intact and damaged, and every message of the demos in the build's
packs, decoded and encoded again.
--negative-test also shows that a codec that does nothing is caught, and one
flipped bit in any word of a decoded state or in an encoded message.
"""
import argparse
import os
import re
import subprocess
import sys
import zipfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
CODE = ROOT / "engine" / "code"
QCOMMON = CODE / "qcommon"
# Words of an entity state, player state and command, as driver.c numbers them
# (`flip`), and the four other places.
FAULTS = [*range(1, 53), *range(101, 218), *range(301, 307), *range(401, 405)]


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for checks."""
    emsdk = Path.home() / "workspace" / "emsdk"
    extra = [Path.home() / ".cargo" / "bin", emsdk, emsdk / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


def build(out: Path, name: str, sources, env) -> Path:
    module = out / f"{name}.js"
    # C sends stack bytes that it never wrote; both sides get zeros there.
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", "-ftrivial-auto-var-init=zero", "-I", str(CODE),
         str(HERE / "driver.c"), *map(str, sources), "-o", str(module),
         "-sSTACK_SIZE=2MB", "-sALLOW_MEMORY_GROWTH", "-sENVIRONMENT=node", "-sNODERAWFS"],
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
    lib = target_dir / "wasm32-unknown-emscripten" / "release" / "libidt3_snapshot_codec_shim.a"
    # Strip compiler_builtins: both languages use Emscripten's
    # memcpy and friends.
    members = subprocess.run(["emar", "t", str(lib)], env=env,
                             capture_output=True, text=True, check=True).stdout.split()
    builtins = [m for m in members if m.startswith("compiler_builtins-")]
    if builtins:
        subprocess.run(["emar", "d", str(lib), *builtins], env=env, check=True)
    return lib


def run(module: Path, fault=0, part=1, demos=()) -> list[str]:
    r = subprocess.run(["node", str(module), str(fault), str(part), *map(str, demos)],
                       capture_output=True, text=True)
    if r.returncode:
        raise SystemExit(f"{module.name} failed:\n{r.stdout[-500:]}{r.stderr[-2000:]}")
    return r.stdout.splitlines()


def differences(a: list[str], b: list[str]) -> list[str]:
    found = [f"{x}  |  {y}" for x, y in zip(a, b) if x != y]
    if len(a) != len(b):
        found.append(f"{len(a)} lines  |  {len(b)} lines")
    return found


def extract_demos(dist: Path, out: Path) -> list[Path]:
    demos = {}
    for pack in sorted((dist / "baseoa").glob("*.pk3")):
        with zipfile.ZipFile(pack) as z:
            for name in z.namelist():
                if re.search(r"\.dm_\d+$", name):
                    demos[Path(name).name] = z.read(name)
    for name, content in demos.items():
        (out / name).write_bytes(content)
    return [out / name for name in sorted(demos)]


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path, default=ROOT / "dist-debug")
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/snapshot-codec")
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    env = environment()

    shim = build_shim(out, env)
    c = build(out, "c", [QCOMMON / "msg.c", QCOMMON / "huffman.c"], env)
    rust = build(out, "rust_codec", [QCOMMON / "msg_rust.c", shim], env)

    demos = extract_demos(args.dist, out)
    expected, got = run(c, demos=demos), run(rust, demos=demos)
    found = differences(expected, got)
    print(f"{len(expected)} cases, {len(demos)} demos, {expected[-1]}")
    print(f"C against Rust: {len(found)} differences")
    print("".join(f"  {line}\n" for line in found[:20]), end="")
    ok = not found
    if not re.search(r"total: [1-9]\d* snapshots, .* 0 illegible", expected[-1]):
        print("the demos were not read")
        ok = False

    if args.negative_test:
        expected = run(c)
        stub = differences(expected, run(build(out, "stub", [HERE / "stub.c"], env)))
        print(f"negative test, codec that does nothing: {len(stub)} differences")
        sections = {line.split()[0] for line in stub}
        ok &= sections >= {"values", "corrupt", "text", "commands", "entities", "players",
                           "packets"}
        expected = run(c, part=20)
        with ThreadPoolExecutor(2) as pool:
            results = pool.map(
                lambda fault: differences(expected, run(rust, fault, part=20)), FAULTS)
            missed = [fault for fault, found in zip(FAULTS, results) if not found]
        print(f"negative test, one flipped bit: {len(FAULTS) - len(missed)} of "
              f"{len(FAULTS)} places caught" + (f", missed {missed}" if missed else ""))
        ok &= not missed
    print("SNAPSHOT CODEC CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
