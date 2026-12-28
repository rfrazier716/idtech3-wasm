#!/usr/bin/env python3
"""Material catalog check: rust/render::material::{catalog, compile} against
the unchanged engine/code/renderergl2/tr_shader.c.

Runs scripted sessions across pack shaders, multiple cvar configurations, and
targeted torture suites for stage collapsing (lightall + _nh/_n/_s discovery),
vertex-lighting reduction, lightmap atlas texcoords, implicit raw-image and
font materials, built-in internal/external shaders, handle limits, draw
sorting, remapping, and listing. --negative-test verifies 30 targeted faults
plus a do-nothing catalog stub are all caught.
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

REQUIRED_MESSAGES = [
    "too many tcmods to fix lightmap texcoords for r_mergeLightmaps",
    "has lightmap but no lightmap stage!",
    "has invalid lightmap index of",
    "Couldn't find image file for shader",
    "Shader name exceeds MAX_QPATH",
    "R_GetShaderByHandle: out of range hShader",
    "R_RemapShader: shader",
    "R_RemapShader: new shader",
    "GeneratePermanentShader - MAX_SHADERS hit",
    "*SHADER*",
]


def environment() -> dict[str, str]:
    """Ensure cargo and emcc are on PATH even when the gate did not source emsdk."""
    candidates = [
        Path.home() / ".cargo" / "bin",
        Path.home() / ".emsdk",
        Path.home() / ".emsdk" / "upstream" / "emscripten",
        Path.home() / "workspace" / "emsdk",
        Path.home() / "workspace" / "emsdk" / "upstream" / "emscripten",
    ]
    extra = [str(p) for p in candidates if p.is_dir()]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*extra, env.get("PATH", "")])
    return env


def build_c(out: Path, env: dict[str, str]) -> list[str]:
    module = out / "driver.js"
    subprocess.run(
        [
            "emcc", "-O2", "-DNDEBUG", "-w", "-I", str(CODE), "-sUSE_SDL=2",
            str(HERE / "driver.c"),
            str(CODE / "qcommon" / "q_shared.c"),
            str(CODE / "qcommon" / "q_math.c"),
            "-o", str(module),
            "-sSTACK_SIZE=5MB", "-sALLOW_MEMORY_GROWTH", "-sENVIRONMENT=node",
            "-sNODERAWFS", "-sERROR_ON_UNDEFINED_SYMBOLS=0", "-sWARN_ON_UNDEFINED_SYMBOLS=0",
        ],
        env=env,
        check=True,
    )
    return ["node", str(module)]


def build_rust(out: Path, env: dict[str, str]) -> list[str]:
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
    shutil.copyfile(ROOT / "rust" / "Cargo.lock", package / "Cargo.lock")
    subprocess.run(
        [
            "cargo", "build", "--release", "--quiet",
            "--manifest-path", str(package / "Cargo.toml"),
            "--target-dir", str(package / "target"),
        ],
        cwd=ROOT / "rust",
        env=env,
        check=True,
    )
    return [str(package / "target" / "release" / "dump")]


def run_driver(program: list[str], scenarios: Path, fault: int = 0) -> list[str]:
    cmd = [*program, str(scenarios)] + ([str(fault)] if fault else [])
    r = subprocess.run(cmd, capture_output=True)
    text = r.stdout.decode("latin-1")
    if r.returncode or not text.endswith("done\n"):
        raise SystemExit(
            f"{program} fault {fault} failed (rc={r.returncode}):\n"
            f"{text[-600:]}\n{r.stderr.decode('latin-1', errors='replace')[-2000:]}"
        )
    return text.split("\n")


def by_session(lines: list[str]) -> list[list[str]]:
    sessions: list[list[str]] = []
    for line in lines:
        if line.startswith("session ") or not sessions:
            sessions.append([])
        sessions[-1].append(line)
    return sessions


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path, default=ROOT / "dist-debug")
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/material-catalog")
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()

    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    env = environment()
    scenarios = out / "scenarios.txt"
    stats = corpus.generate(scenarios, args.dist.resolve())

    with ThreadPoolExecutor(2) as pool:
        c_fut = pool.submit(build_c, out, env)
        r_fut = pool.submit(build_rust, out, env)
        c_cmd, r_cmd = c_fut.result(), r_fut.result()
        expected, got = pool.map(lambda prog: run_driver(prog, scenarios), (c_cmd, r_cmd))

    (out / "expected.txt").write_text("\n".join(expected), encoding="latin-1")
    (out / "got.txt").write_text("\n".join(got), encoding="latin-1")

    ok = True
    exp_sessions, got_sessions = by_session(expected), by_session(got)
    if len(exp_sessions) != len(got_sessions):
        print(f"session count differs: C={len(exp_sessions)} Rust={len(got_sessions)}")
        ok = False
    else:
        wrong = 0
        for cs, rs in zip(exp_sessions, got_sessions):
            if cs != rs:
                wrong += 1
                print(f"  DIFF in {cs[0]} (C={len(cs)} lines, Rust={len(rs)} lines):")
                shown = 0
                for idx, (a, b) in enumerate(zip(cs, rs)):
                    if a != b:
                        print(f"    line {idx}:\n      C    {a}\n      Rust {b}")
                        shown += 1
                        if shown >= 8:
                            break
                if shown == 0:
                    print(f"    trailing mismatch: C={cs[len(rs):len(rs)+3]} Rust={rs[len(cs):len(cs)+3]}")
        print(f"{stats}: {len(expected)} lines across {len(exp_sessions)} sessions, {wrong} sessions differ")
        ok &= wrong == 0

    joined = "\n".join(expected)
    missing_msgs = [m for m in REQUIRED_MESSAGES if m not in joined]
    entries = len(re.findall(r"^entry ", joined, re.M))
    lit_passes = len(re.findall(r"^ pass lit:", joined, re.M))
    gen_passes = len(re.findall(r"^ pass gen ", joined, re.M))
    print(f"coverage: {entries} dumped entries, {lit_passes} lightall passes, {gen_passes} generic passes")
    if missing_msgs or stats["pack_shaders"] < 300 or entries < 1500 or lit_passes < 500 or gen_passes < 100:
        print(f"insufficient coverage: missing messages={missing_msgs}")
        ok = False

    if args.negative_test:
        faults = int(subprocess.run([*r_cmd, "--faults"], capture_output=True, check=True).stdout)
        with ThreadPoolExecutor(2) as pool:
            caught = list(pool.map(lambda f: run_driver(r_cmd, scenarios, f) != got, range(1, faults + 1)))
        missed = [f for f, seen in enumerate(caught, 1) if not seen]
        print("negative test, do-nothing catalog:", "caught" if caught[-1] else "MISSED")
        print(
            f"negative test, faults: {sum(caught[:-1])} of {faults - 1} caught"
            + (f", missed {missed}" if missed else "")
        )
        ok &= not missed

    print("MATERIAL CATALOG CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
