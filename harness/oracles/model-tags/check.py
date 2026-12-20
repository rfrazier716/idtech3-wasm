#!/usr/bin/env python3
"""Model oracle: rust/render against tr_model.c.

Links driver.c and the renderer's model loader with each of the two, asks for
the size of models and the place of their tags, and compares the answers.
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
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
CODE = ROOT / "engine" / "code"
GL2 = CODE / "renderergl2"
FAULTS = range(1, 18)
KINDS = ("file size", "file tag", "made size", "made tag", "mdr tag", "iqm tag")


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for oracles."""
    emsdk = Path.home() / "workspace" / "emsdk"
    extra = [Path.home() / ".cargo" / "bin", emsdk, emsdk / "upstream" / "emscripten"]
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


def build(out: Path, name: str, sources, env, flags=()) -> Path:
    module = out / f"{name}.js"
    # Symbols nobody calls here, such as OpenGL's, may be missing.
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", "-I", str(CODE), "-sUSE_SDL=2",
         *map(str, [HERE / "driver.c", GL2 / "tr_model_iqm.c", GL2 / "tr_animation.c",
                    CODE / "qcommon" / "q_math.c", CODE / "qcommon" / "q_shared.c", *sources]),
         *flags, "-o", str(module), "-sSTACK_SIZE=5MB", "-sALLOW_MEMORY_GROWTH",
         "-sMAXIMUM_MEMORY=2GB", "-sENVIRONMENT=node", "-sNODERAWFS",
         "-sERROR_ON_UNDEFINED_SYMBOLS=0", "-sWARN_ON_UNDEFINED_SYMBOLS=0"],
        env=env, check=True)
    return module


def run(module: Path, models: Path, names: list[str], queries: int, fault=0) -> list[str]:
    r = subprocess.run(["node", str(module), str(fault), str(queries), str(models), *names],
                       capture_output=True, text=True)
    if not fault and (r.returncode or not r.stdout.endswith("done\n")):
        raise SystemExit(f"{module.name} failed:\n{r.stdout[-500:]}{r.stderr[-2000:]}")
    return r.stdout.splitlines()


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path, default=ROOT / "dist")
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

    subprocess.run([str(ROOT / "binder" / "build.sh"), str(out / "rust")], env=env, check=True)
    wraps = [f"-Wl,--wrap={name}" for name in
             re.findall(r"WRAP\( .*?, (idt3_\w+),", (HERE / "faults.c").read_text())]
    assert len(wraps) == 3
    with ThreadPoolExecutor(3) as pool:
        c = pool.submit(build, out, "c", [], env, ["-DIDT3_C_TAGS"])
        rust = pool.submit(build, out, "rust_tags",
                           [HERE / "faults.c", out / "rust" / "libidt3_binder.a"], env, wraps)
        stub = pool.submit(build, out, "stub", [HERE / "stub.c"], env)
        c, rust, stub = c.result(), rust.result(), stub.result()

        expected, got = pool.map(lambda module: run(module, models, names, args.queries), (c, rust))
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

        if args.negative_test:
            nothing = run(stub, models, names, args.queries)
            ok &= nothing != expected
            print("negative test, library that does nothing:", "caught" if nothing != expected else "MISSED")
            results = pool.map(lambda fault: run(rust, models, names, args.queries, fault), FAULTS)
            missed = [f for f, result in zip(FAULTS, results) if result == expected]
            print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("MODEL ORACLE:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
