#!/usr/bin/env python3
"""Flare sight check: rust/render (render::sight, driven natively
through drive.rs; E5 re-root) against the C R_FlareSighting in
renderergl2/tr_flares.c (IDT3_C_FLARE).

Cuts the C function and its two transform helpers out of the sources
and builds that arm with emcc; the Rust arm is a native binary whose
case generation mirrors driver.c exactly. Both print the answer and
the four numbers bit for bit (NaN as "nan") for 200,000 random cases
(infinity, NaN). Same cases, same faults 1-8 (faults.c semantics in
drive.rs), same does-nothing negative (fault 9, stub.c semantics).
No case or fault removed.
"""
import argparse
import os
import re
import shutil
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
CODE = ROOT / "engine" / "code"
FAULTS = range(1, 9)
STUB_FAULT = 9
FAULT_CASES = 20000


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for checks."""
    extra = [Path.home() / ".cargo" / "bin"]
    for emsdk in (Path.home() / ".emsdk", Path.home() / "workspace" / "emsdk"):
        extra += [emsdk, emsdk / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


def extract() -> str:
    src = (CODE / "renderergl2" / "tr_flares.c").read_text()
    main = (CODE / "renderergl2" / "tr_main.c").read_text()
    func = re.search(r"static qboolean R_FlareSighting\(.*?\n}\n", src, re.S)
    if not func:
        sys.exit("R_FlareSighting not found in tr_flares.c")
    helpers = [re.search(r"void R_Transform%s\(.*?\n}\n" % n, main, re.S) for n in ("ModelToClip", "ClipToWindow")]
    if not all(helpers):
        sys.exit("R_TransformModelToClip or R_TransformClipToWindow not found in tr_main.c")
    body = func.group(0)
    if "IDT3_C_FLARE" not in body:
        sys.exit("R_FlareSighting does not ask Rust")
    return "\n".join([
        *(h.group(0) for h in helpers),
        "#define IDT3_C_FLARE", body.replace("R_FlareSighting", "c_R_FlareSighting", 1)])


def build(out: Path, env) -> Path:
    module = out / "c.js"
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", "-I", str(CODE), "-I", str(out), "-sUSE_SDL=2",
         *map(str, [HERE / "driver.c", CODE / "qcommon" / "q_math.c",
                    CODE / "qcommon" / "q_shared.c", CODE / "renderergl2" / "tr_extramath.c"]),
         "-o", str(module), "-sALLOW_MEMORY_GROWTH", "-sENVIRONMENT=node", "-sNODERAWFS",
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
[workspace]
""")
    shutil.copyfile(ROOT / "rust" / "Cargo.lock", package / "Cargo.lock")
    subprocess.run(["cargo", "build", "--release", "--quiet",
                    "--manifest-path", str(package / "Cargo.toml"),
                    "--target-dir", str(package / "target")],
                   cwd=ROOT / "rust", env=env, check=True)
    return package / "target" / "release" / "drive"


def run(module: Path, cases: int, fault=0) -> list[str]:
    argv = ["node", str(module)] if module.suffix == ".js" else [str(module)]
    r = subprocess.run([*argv, str(fault), str(cases)], capture_output=True, text=True)
    if r.returncode or not r.stdout.endswith("done\n"):
        raise SystemExit(f"{module.name} failed:\n{r.stdout[-500:]}{r.stderr[-2000:]}")
    return r.stdout.splitlines()


def differences(expected: list[str], got: list[str]) -> list[str]:
    found = [f"{a}  !=  {b}" for a, b in zip(expected, got) if a != b]
    if len(expected) != len(got):
        found.append(f"{len(expected)} lines != {len(got)} lines")
    return found


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path, default=ROOT / "dist-debug")  # unused: no maps needed
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/flare-sight")
    ap.add_argument("--cases", type=int, default=200000)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)
    (out / "sight.inc").write_text(extract())

    with ThreadPoolExecutor(2) as pool:
        c = pool.submit(build, out, env)
        rust = pool.submit(build_rust, out, env)
        c, rust = c.result(), rust.result()

        expected, got = pool.map(lambda module: run(module, args.cases), (c, rust))
        found = differences(expected, got)
        print(f"{args.cases} cases, {len(found)} differences")
        for line in found[:10]:
            print("  ", line)
        print(expected[-3])
        print(expected[-2])
        ok = not found
        seen = int(re.search(r"seen: (\d+)", expected[-2]).group(1))
        if not int(re.search(r"odd values: (\d+)", expected[-3]).group(1)) or seen < 1000 or seen > args.cases - 1000:
            print("not enough was tested")
            ok = False

        if args.negative_test:
            reference = run(c, FAULT_CASES)
            nothing = run(rust, FAULT_CASES, STUB_FAULT)
            caught = bool(differences(reference, nothing))
            ok &= caught
            print("negative test, library that always says no:", "caught" if caught else "MISSED")
            results = pool.map(lambda fault: run(rust, FAULT_CASES, fault), FAULTS)
            missed = [f for f, r in zip(FAULTS, results) if not differences(reference, r)]
            print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("FLARE SIGHT CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
