#!/usr/bin/env python3
"""PVR oracle: rust/formats against tr_image_pvr.c.

Links driver.c with each of the two, loads generated PVR files, whole and
damaged, and compares messages, sizes and pixels. The packs have no PVR files,
so every file is generated. --negative-test also shows that a library that does
nothing is caught, and each of a list of faults (faults.c).
"""
import argparse
import os
import random
import re
import shutil
import struct
import subprocess
import sys
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
CODE = ROOT / "engine" / "code"
COMMON = CODE / "renderercommon"
FAULTS = range(1, 12)
# Twiddled sides, other sides, and ones nothing can be laid out with.
SIDES = (8, 16, 32, 64, 1, 2, 4, 3, 12, 0, 6)
COLORS = (0, 1, 2)
ARRANGEMENTS = (1, 2, 3, 4, 9, 10)


def noise(r, size):
    kind = r.randrange(3)
    if kind == 0:
        return r.randbytes(size)
    if kind == 1:
        return bytes(r.choice((0, 255, 0x80, 0x7f)) for _ in range(size))
    part = r.randbytes(r.randrange(1, 9))
    return (part * (size // len(part) + 1))[:size]


def whole(r):
    color = r.choice(COLORS * 4 + (3, r.randrange(256)))
    arrangement = r.choice(ARRANGEMENTS * 4 + (5, r.randrange(256)))
    width = r.choice(SIDES + (r.randrange(1, 40),))
    height = r.choice(SIDES + (r.randrange(1, 40),))
    # Room for the color book, the smaller levels of a 64 wide picture, and the
    # picture.
    body = noise(r, 2048 + 0xAB0 + 2 * width * height)
    pvr = b"PVRT" + struct.pack("<IIHH", 8 + len(body), color | arrangement << 8 | r.randrange(2) << 16,
                                width, height) + body
    if r.randrange(4) == 0:
        skip = r.choice((0, 4, 16, 64))
        pvr = b"GBIX" + struct.pack("<i", skip) + noise(r, skip) + pvr
    return pvr


def damaged(r, data):
    kind = r.randrange(5)
    data = bytearray(data)
    if kind == 0:
        del data[len(data) - r.randrange(1, min(len(data), 2048)):]
    elif kind == 1:
        data[data.find(b"PVRT") + r.randrange(4)] ^= 1 << r.randrange(8)
    elif kind == 2:
        data[:4] = b"GBIX"
        data[4:8] = struct.pack("<i", r.choice((-8, -4, 0, 4, 100)))
    elif kind == 3:
        data = data[:r.randrange(20)]
    else:
        data[r.randrange(len(data))] = r.randrange(256)
    return bytes(data)


def corpus(seed, count):
    r = random.Random(seed)
    files = []
    for i in range(count):
        data = whole(r)
        files.append((f"whole/{i}.pvr", data))
        files.append((f"damaged/{i}.pvr", damaged(r, data)))
    return files


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for oracles."""
    emsdk = Path.home() / "workspace" / "emsdk"
    extra = [Path.home() / ".cargo" / "bin", emsdk, emsdk / "upstream" / "emscripten",
             Path.home() / ".emsdk", Path.home() / ".emsdk" / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


def build(out: Path, name: str, sources, env, flags=()) -> Path:
    module = out / f"{name}.js"
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", "-I", str(CODE), "-sUSE_SDL=2",
         *map(str, [HERE / "driver.c", CODE / "qcommon" / "q_shared.c", CODE / "qcommon" / "q_math.c", *sources]),
         *flags, "-o", str(module), "-sSTACK_SIZE=5MB", "-sALLOW_MEMORY_GROWTH",
         "-sENVIRONMENT=node", "-sNODERAWFS",
         "-sERROR_ON_UNDEFINED_SYMBOLS=0", "-sWARN_ON_UNDEFINED_SYMBOLS=0"],
        env=env, check=True)
    return module


def run(module: Path, files: Path, fault=0) -> list[str]:
    r = subprocess.run(["node", str(module), str(fault), str(files)],
                       capture_output=True, text=True, errors="replace")
    if not fault and (r.returncode or not r.stdout.endswith("done\n")):
        raise SystemExit(f"{module.name} failed:\n{r.stdout[-500:]}{r.stderr[-2000:]}")
    return r.stdout.splitlines()


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path, default=ROOT / "dist", help="unused: the packs have no PVR files")
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/image-pvr")
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--count", type=int, default=1500, help="whole files, each also damaged")
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    files = out / "files"
    shutil.rmtree(files, ignore_errors=True)
    (files / "whole").mkdir(parents=True)
    (files / "damaged").mkdir()
    generated = corpus(args.seed, args.count)
    for name, data in generated:
        (files / name).write_bytes(data)
    names = [name for name, _ in generated] + ["missing.pvr"]
    listing = files / "all.txt"
    listing.write_text("".join(f"{name}\n" for name in names))

    subprocess.run([str(ROOT / "binder" / "build.sh"), str(out / "rust")], env=env, check=True)
    wraps = [f"-Wl,--wrap={name}" for name in
             re.findall(r"WRAP\( .*?, (idt3_\w+),", (HERE / "faults.c").read_text())]
    assert len(wraps) == 2
    shim = COMMON / "tr_image_rust.c"
    with ThreadPoolExecutor(3) as pool:
        c = pool.submit(build, out, "c", [COMMON / "tr_image_pvr.c"], env)
        rust = pool.submit(build, out, "rust_pvr",
                           [shim, HERE / "faults.c", out / "rust" / "libidt3_binder.a"], env, wraps)
        stub = pool.submit(build, out, "stub", [shim, HERE / "stub.c"], env)
        c, rust, stub = c.result(), rust.result(), stub.result()

        expected, got = pool.map(lambda module: run(module, listing), (c, rust))
        (out / "expected.txt").write_text("\n".join(expected))
        (out / "got.txt").write_text("\n".join(got))
        found = [f"{a}\n    {b}" for a, b in zip(expected, got) if a != b]
        if len(expected) != len(got):
            found.append(f"{len(expected)} lines\n    {len(got)} lines")
        print(f"{len(names)} PVR files, {len(found)} differences")
        print("".join(f"  {line}\n" for line in found[:10]), end="")
        outcomes = Counter(
            "picture" if re.search(r" \d+x\d+ [0-9a-f]{16}$", line)
            else "no picture" if line.endswith("no picture")
            else re.sub(r" (0x..)? ?\(.*", "", line.partition(": ")[2])
            for line in expected[:-1])
        print("outcomes:", dict(outcomes))
        ok = not found
        wanted = ("picture", "no picture", "error 1 LoadPVR: unsupported pixel type",
                  "error 1 LoadPVR: unsupported image type", "error 1 LoadPVR: magic identifier does not match expected")
        if not all(outcomes[kind] for kind in wanted):
            print("not enough was tested")
            ok = False

        if args.negative_test:
            nothing = run(stub, listing)
            ok &= nothing != expected
            print("negative test, library that does nothing:", "caught" if nothing != expected else "MISSED")
            results = pool.map(lambda fault: run(rust, listing, fault), FAULTS)
            missed = [f for f, result in zip(FAULTS, results) if result == expected]
            print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("PVR ORACLE:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
