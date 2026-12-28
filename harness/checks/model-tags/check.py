#!/usr/bin/env python3
"""Model tags check: rust/render (render::Rig, with
formats::model::Model opening the file, driven natively
through drive.rs; E5 re-root) against the C R_LerpTag and
R_ModelBounds in renderergl2/tr_model.c (kept under
IDT3_C_TAGS).

Builds the C arm with emcc; the Rust arm is a native binary
whose case generation mirrors driver.c exactly, with the
registry, loaders and shim glue around the crate made as
the C glue made them, warnings included. Both print a hash
of each answer, as before. Same cases, same faults 1-17
(faults.c semantics in drive.rs, each in the entry point it
sat in), same does-nothing negative (fault 18, stub.c
semantics). No case or fault removed.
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
FAULTS = range(1, 18)
STUB_FAULT = 18
KINDS = ("file size", "file tag", "made size", "made tag", "mdr tag", "iqm tag")


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for checks."""
    extra = [Path.home() / ".cargo" / "bin"]
    for emsdk in (Path.home() / ".emsdk", Path.home() / "workspace" / "emsdk"):
        extra += [emsdk, emsdk / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


def extract_models(dist: Path, out: Path, everything: bool) -> list[str]:
    """Names of the models of the harness pack, or of all packs."""
    packs = sorted((dist / "baseoa").glob("*.pk3"))
    if not everything:
        packs = [p for p in packs if p.name == "harness.pk3"] or packs
    models = set()
    for pack in packs:
        with zipfile.ZipFile(pack) as archive:
            for entry in archive.infolist():
                name = entry.filename.lower()
                # The renderer knows no longer names; levels of detail are
                # found through the best one.
                if name.endswith((".md3", ".mdr")) and ".." not in name and len(name) < 64:
                    target = out / name
                    target.parent.mkdir(parents=True, exist_ok=True)
                    target.write_bytes(archive.read(entry))
                    if not re.search(r"_[12]\.md3$", name):
                        models.add(name)
    return sorted(models)


def build(out: Path, env) -> Path:
    module = out / "c.js"
    # Symbols nobody calls here, such as OpenGL's, may be missing.
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", "-I", str(CODE), "-sUSE_SDL=2",
         *map(str, [HERE / "driver.c", GL2 / "tr_model_iqm.c", GL2 / "tr_animation.c",
                    CODE / "qcommon" / "q_math.c", CODE / "qcommon" / "q_shared.c"]),
         "-DIDT3_C_TAGS", "-o", str(module), "-sSTACK_SIZE=5MB", "-sALLOW_MEMORY_GROWTH",
         "-sMAXIMUM_MEMORY=2GB", "-sENVIRONMENT=node", "-sNODERAWFS",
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


def run(module: Path, models: Path, names: list[str], queries: int, fault=0) -> list[str]:
    argv = ["node", str(module)] if module.suffix == ".js" else [str(module)]
    r = subprocess.run([*argv, str(fault), str(queries), str(models), *names],
                       capture_output=True, text=True)
    if not fault and (r.returncode or not r.stdout.endswith("done\n")):
        raise SystemExit(f"{module.name} failed:\n{r.stdout[-500:]}{r.stderr[-2000:]}")
    return r.stdout.splitlines()


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path, default=ROOT / "dist-debug")
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/model-tags")
    ap.add_argument("--queries", type=int, default=200, help="per model; ten times as many per generated group")
    ap.add_argument("--all-models", action="store_true", help="also those outside the harness pack")
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    models = out / "models"
    shutil.rmtree(models, ignore_errors=True)
    models.mkdir(parents=True)
    names = extract_models(args.dist.resolve(), models, args.all_models)

    with ThreadPoolExecutor(2) as pool:
        c = pool.submit(build, out, env)
        rust = pool.submit(build_rust, out, env)
        c, rust = c.result(), rust.result()

        expected, got = pool.map(
            lambda module: run(module, models, names, args.queries), (c, rust))
        (out / "expected.txt").write_text("\n".join(expected))
        (out / "got.txt").write_text("\n".join(got))
        found = [f"{a}\n    {b}" for a, b in zip(expected, got) if a != b]
        if len(expected) != len(got):
            found.append(f"{len(expected)} lines\n    {len(got)} lines")
        print(f"{len(names)} models of the packs, {len(expected)} lines, {len(found)} differences")
        print("".join(f"  {line}\n" for line in found[:10]), end="")
        tested = {kind: sum(line.startswith(kind) for line in expected) for kind in KINDS}
        tags_found = sum(" found " in line for line in expected)
        print(f"compared: {tested}, {tags_found} tags found")
        ok = bool(names) and not found
        if not (all(tested.values()) and tags_found):
            print("not enough was tested: no models, or not every kind of question")
            ok = False

        if args.negative_test and names:
            reference = run(c, models, names, args.queries)
            sound, nothing = pool.map(
                lambda fault: run(rust, models, names, args.queries, fault), (0, STUB_FAULT))
            ok &= sound == reference and nothing != reference
            print("negative test, library that does nothing:",
                  "caught" if nothing != reference else "MISSED")
            with ThreadPoolExecutor(2) as pool:
                results = pool.map(
                    lambda fault: run(rust, models, names, args.queries, fault), FAULTS)
            missed = [f for f, result in zip(FAULTS, results) if result == reference]
            print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("MODEL CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
