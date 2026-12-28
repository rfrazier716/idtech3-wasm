#!/usr/bin/env python3
"""Image check: rust/formats (formats::image::Picture, driven natively
through drive.rs, never the binder; E5 re-root) against the C readers
of PNG, TGA, PCX and BMP.

Builds the C arm with emcc as before; the Rust arm is a native binary
over the same corpus list, mirroring driver.c lines and the reporting
of tr_image_rust.c. Loads the pictures of the packs and generated
ones, whole and damaged, and compares messages, sizes and pixels.
--negative-test also shows that a library that does nothing (fault 22,
stub.c semantics) is caught, and each fault 1-21 (faults.c semantics
in drive.rs), against a fresh C run on the same generated files.
No case or fault removed.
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
    """PATH with emcc and cargo; the gate does not source emsdk for checks."""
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
formats = {{ package = "idt3-formats", path = "{ROOT / 'rust' / 'formats'}" }}
[workspace]
""")
    shutil.copyfile(ROOT / "rust" / "Cargo.lock", package / "Cargo.lock")
    subprocess.run(["cargo", "build", "--release", "--quiet",
                    "--manifest-path", str(package / "Cargo.toml"),
                    "--target-dir", str(package / "target")],
                   cwd=ROOT / "rust", env=env, check=True)
    return package / "target" / "release" / "drive"


def run(module: Path, files: Path, fault=0) -> list[str]:
    argv = ["node", str(module)] if module.suffix == ".js" else [str(module)]
    r = subprocess.run([*argv, str(fault), str(files)],
                       capture_output=True, text=True, errors="replace")
    if not fault and (r.returncode or not r.stdout.endswith("done\n")):
        raise SystemExit(f"{module.name} failed:\n{r.stdout[-500:]}{r.stderr[-2000:]}")
    return r.stdout.splitlines()


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path, default=ROOT / "dist-debug")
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

    readers = [COMMON / f"{name}.c" for name in
               ("tr_image_png", "tr_image_tga", "tr_image_pcx", "tr_image_bmp", "puff")]
    with ThreadPoolExecutor(2) as pool:
        c = pool.submit(build, out, "c", readers, env)
        rust = pool.submit(build_rust, out, env)
        c, rust = c.result(), rust.result()
        stub = rust  # fault 22: does-nothing library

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
            reference = run(c, small)
            nothing = run(stub, small, 22)
            ok &= nothing != reference
            print("negative test, library that does nothing:", "caught" if nothing != reference else "MISSED")
            results = pool.map(lambda fault: run(rust, small, fault), FAULTS)
            missed = [f for f, result in zip(FAULTS, results) if result == reference]
            print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("IMAGE CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
