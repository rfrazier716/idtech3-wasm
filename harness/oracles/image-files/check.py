#!/usr/bin/env python3
"""Image oracle: rust/formats against the C readers of PNG, TGA, PCX and BMP.

Links driver.c with each of the two, loads the pictures of the packs and
generated ones, whole and damaged, and compares messages, sizes and pixels.
--negative-test also shows that a library that does nothing is caught, and each
of a list of faults (faults.c).
"""
import argparse
import os
import re
import shutil
import subprocess
import sys
import zipfile
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from corpus import corpus  # noqa: E402

ROOT = HERE.parent.parent.parent
CODE = ROOT / "engine" / "code"
COMMON = CODE / "renderercommon"
FAULTS = range(1, 22)
KINDS = ("png", "tga", "pcx", "bmp")


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for oracles."""
    emsdk = Path.home() / "workspace" / "emsdk"
    extra = [Path.home() / ".cargo" / "bin", emsdk, emsdk / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


def extract(dist: Path, out: Path, everything: bool) -> list[str]:
    """Pictures of the harness pack, or of all packs, named by number."""
    packs = sorted((dist / "baseoa").glob("*.pk3"))
    if not everything:
        packs = [p for p in packs if p.name == "harness.pk3"] or packs
    names = []
    (out / "pack").mkdir(parents=True)
    for pack in packs:
        with zipfile.ZipFile(pack) as archive:
            for entry in archive.infolist():
                kind = entry.filename.lower().rpartition(".")[2]
                if kind in KINDS:
                    names.append(f"pack/{len(names)}.{kind}")
                    (out / names[-1]).write_bytes(archive.read(entry))
    return names


def build(out: Path, name: str, sources, env, flags=()) -> Path:
    module = out / f"{name}.js"
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", "-I", str(CODE), "-sUSE_SDL=2",
         *map(str, [HERE / "driver.c", CODE / "qcommon" / "q_shared.c", CODE / "qcommon" / "q_math.c", *sources]),
         *flags, "-o", str(module), "-sSTACK_SIZE=5MB", "-sALLOW_MEMORY_GROWTH",
         "-sMAXIMUM_MEMORY=4GB", "-sENVIRONMENT=node", "-sNODERAWFS",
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
    ap.add_argument("--dist", type=Path, default=ROOT / "dist")
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/image-files")
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--rounds", type=int, default=20, help="of generated pictures")
    ap.add_argument("--all-packs", action="store_true", help="also pictures outside the harness pack")
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    files = out / "files"
    shutil.rmtree(files, ignore_errors=True)
    files.mkdir(parents=True)
    in_packs = extract(args.dist.resolve(), files, args.all_packs)
    (files / "whole").mkdir()
    (files / "damaged").mkdir()
    generated = corpus(args.seed, args.rounds)
    for name, data in generated:
        (files / name).write_bytes(data)
    made = [name for name, _ in generated]
    missing = [f"missing.{kind}" for kind in KINDS]
    everything, small = files / "all.txt", files / "made.txt"
    everything.write_text("".join(f"{name}\n" for name in [*in_packs, *made, *missing]))
    small.write_text("".join(f"{name}\n" for name in [*made, *missing]))

    subprocess.run([str(ROOT / "binder" / "build.sh"), str(out / "rust")], env=env, check=True)
    wraps = [f"-Wl,--wrap={name}" for name in
             re.findall(r"WRAP\( .*?, (idt3_\w+),", (HERE / "faults.c").read_text())]
    assert len(wraps) == 2
    shim = COMMON / "tr_image_rust.c"
    readers = [COMMON / f"{name}.c" for name in
               ("tr_image_png", "tr_image_tga", "tr_image_pcx", "tr_image_bmp", "puff")]
    with ThreadPoolExecutor(3) as pool:
        c = pool.submit(build, out, "c", readers, env)
        rust = pool.submit(build, out, "rust_images",
                           [shim, HERE / "faults.c", out / "rust" / "libidt3_binder.a"], env, wraps)
        stub = pool.submit(build, out, "stub", [shim, HERE / "stub.c"], env)
        c, rust, stub = c.result(), rust.result(), stub.result()

        expected, got = pool.map(lambda module: run(module, everything), (c, rust))
        (out / "expected.txt").write_text("\n".join(expected))
        (out / "got.txt").write_text("\n".join(got))
        found = [f"{a}\n    {b}" for a, b in zip(expected, got) if a != b]
        if len(expected) != len(got):
            found.append(f"{len(expected)} lines\n    {len(got)} lines")
        print(f"{len(in_packs)} pictures of the packs, {len(made)} generated, {len(found)} differences")
        print("".join(f"  {line}\n" for line in found[:10]), end="")
        decoded = Counter(line.split(":")[0].rpartition(".")[2] for line in expected
                          if re.search(r" \d+x\d+ [0-9a-f]{16}$", line))
        refused = Counter(line.split(":")[0].rpartition(".")[2] for line in expected
                          if "no picture" in line or ": error " in line or " truncated: " in line)
        print(f"decoded: {dict(decoded)}, refused: {dict(refused)}")
        ok = bool(in_packs) and not found
        if not all(decoded[kind] and refused[kind] for kind in KINDS):
            print("not enough was tested")
            ok = False

        if args.negative_test:
            reference = expected[len(in_packs):]
            nothing = run(stub, small)
            ok &= nothing != reference
            print("negative test, library that does nothing:", "caught" if nothing != reference else "MISSED")
            results = pool.map(lambda fault: run(rust, small, fault), FAULTS)
            missed = [f for f, result in zip(FAULTS, results) if result == reference]
            print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("IMAGE ORACLE:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
