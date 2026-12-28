#!/usr/bin/env python3
"""Material definition check: rust/render against ParseShader in tr_shader.c.

Both read the same definitions, print the material, what it requests and every
message, and the lines have to be equal. The parser is not in the product yet,
so no build of it is tested. --negative-test also shows that a parser that does
nothing is caught, and each of a list of faults (dump.rs).
"""
import argparse
import os
import re
import shutil
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import corpus

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
CODE = ROOT / "engine" / "code"

# Every kind of outcome and message has to occur, or not enough was tested.
# Commands and choices are covered by corpus.each_form.
MESSAGES = """
    missing parenthesis|missing vector element|invalid alphaFunc|unknown blend mode|invalid genfunc
    missing waveform parm|missing tcMod turb parms|missing tcMod turb in|missing scale parms
    missing scale scroll parms|missing stretch parms|missing transform parms|missing tcMod rotate|unknown tcMod
    no matching '}'|for 'map'|deluxe map|R_FindImageFile could not find|for 'clampmap'|for 'animMap' keyword
    ignoring excess images|for 'videoMap' keyword in|could not load|for 'alphaFunc'|for 'depthfunc'
    unknown depthfunc|missing parm for blendFunc|missing parameters for stage|unknown stage parameter
    for specular reflectance|for specular exponent|for gloss|for roughness|for parallaxDepth|for normalScale
    for specularScale|missing parameters for rgbGen|unknown rgbGen|missing parameters for alphaGen
    missing range parameter|unknown alphaGen|missing texgen parm|unknown texgen parm|unknown parameter
    missing deform parm|MAX_SHADER_DEFORMS|missing deformVertexes bulge|missing deformVertexes parm|illegal div
    unknown deformVertexes|'skyParms' missing|missing sort parameter|expecting '{'|no concluding '}'
    too many stages|for 'fogParms'|missing cull parms|invalid cull parm|unknown general shader parameter
    stage with no image|no lightmap stage|Com_sprintf: Output length""".replace("\n", "|").split("|")


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for checks."""
    emsdk = Path.home() / "workspace" / "emsdk"
    extra = [Path.home() / ".cargo" / "bin", emsdk, emsdk / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


def build_c(out: Path, env) -> list:
    module = out / "driver.js"
    # Symbols nobody calls here, such as those that draw, may be missing.
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", "-I", str(CODE), "-sUSE_SDL=2",
         str(HERE / "driver.c"), str(CODE / "qcommon" / "q_shared.c"), str(CODE / "qcommon" / "q_math.c"),
         "-o", str(module), "-sSTACK_SIZE=5MB", "-sALLOW_MEMORY_GROWTH", "-sENVIRONMENT=node",
         "-sNODERAWFS", "-sERROR_ON_UNDEFINED_SYMBOLS=0", "-sWARN_ON_UNDEFINED_SYMBOLS=0"],
        env=env, check=True)
    return ["node", str(module)]


def build_rust(out: Path, env) -> list:
    """The package is written here because it is no part of the engine, and
    tools/check-rust-guardrails.py wants to know every one that is."""
    package = out / "dump"
    package.mkdir(exist_ok=True)
    (package / "Cargo.toml").write_text(f"""
[package]
name = "dump"
version = "0.0.0"
edition = "2024"
[[bin]]
name = "dump"
path = "{HERE / 'dump.rs'}"
[dependencies]
formats = {{ package = "idt3-formats", path = "{ROOT / 'rust' / 'formats'}" }}
render = {{ package = "idt3-render", path = "{ROOT / 'rust' / 'render'}" }}
[workspace]
""")
    # The versions of the engine, and its compiler (by working directory)
    shutil.copyfile(ROOT / "rust" / "Cargo.lock", package / "Cargo.lock")
    subprocess.run(["cargo", "build", "--release", "--quiet", "--manifest-path", str(package / "Cargo.toml"),
                    "--target-dir", str(package / "target")], cwd=ROOT / "rust", env=env, check=True)
    return [str(package / "target" / "release" / "dump")]


def run(program: list, cases: Path, fault=0) -> list[str]:
    r = subprocess.run([*program, str(cases), str(fault)], capture_output=True)
    text = r.stdout.decode("latin-1")
    if r.returncode or not text.endswith("done\n"):
        raise SystemExit(f"{program} fault {fault} failed:\n{text[-500:]}{r.stderr.decode()[-2000:]}")
    return text.split("\n")


def by_case(lines: list[str]) -> list[list[str]]:
    cases = []
    for line in lines:
        if line.startswith("case ") or not cases:
            cases.append([])
        cases[-1].append(line)
    return cases


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path, default=ROOT / "dist-debug")
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/material-parse")
    ap.add_argument("--seed", type=int, default=66)
    ap.add_argument("--cases", type=int, default=30000, help="random definitions")
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)
    cases = out / "cases"
    kinds = corpus.generate(cases, args.dist.resolve(), args.seed, args.cases)

    with ThreadPoolExecutor(2) as pool:
        c, rust = pool.submit(build_c, out, env), pool.submit(build_rust, out, env)
        c, rust = c.result(), rust.result()
        expected, got = pool.map(lambda program: run(program, cases), (c, rust))
    (out / "expected.txt").write_text("\n".join(expected), encoding="latin-1")
    (out / "got.txt").write_text("\n".join(got), encoding="latin-1")

    pairs = list(zip(by_case(expected), by_case(got), strict=True))
    wrong = [(a, b) for a, b in pairs if a != b]
    print(f"{kinds}: {len(expected)} lines, {len(wrong)} of {len(pairs)} definitions differ")
    for a, b in wrong[:10]:
        print(f"  {a[0]}")
        print("".join(f"    C    {x}\n    Rust {y}\n" for x, y in zip(a, b) if x != y)
              or f"    {len(a)} lines, {len(b)} lines\n", end="")
    ok = not wrong

    text = "\n".join(expected)
    usable = len(re.findall(r"^usable 1", text, re.M))
    unusable = len(re.findall(r"^usable 0", text, re.M))
    fatal = len(re.findall(r"^fatal ", text, re.M))
    print(f"{usable} usable, {unusable} unusable, {fatal} fatal")
    notes = set(re.findall(r"^note \d (.*)$", text, re.M))
    absent = [m.strip() for m in MESSAGES if m.strip() and not any(m.strip() in note for note in notes)]
    if absent or min(usable, unusable) < 5000 or fatal < 10 or kinds["pack"] < 300:
        print(f"not enough was tested: no message with {absent}, or too few cases")
        ok = False

    if args.negative_test:
        faults = int(subprocess.run([*rust, "--faults"], capture_output=True, check=True).stdout)
        with ThreadPoolExecutor(2) as pool:
            caught = list(pool.map(lambda fault: run(rust, cases, fault) != got, range(1, faults + 1)))
        missed = [fault for fault, seen in enumerate(caught, 1) if not seen]
        print("negative test, parser that does nothing:", "caught" if caught[-1] else "MISSED")
        print(f"negative test, faults: {sum(caught[:-1])} of {faults - 1} caught"
              + (f", missed {missed}" if missed else ""))
        ok &= not missed
    print("MATERIAL PARSE CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
