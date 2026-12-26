#!/usr/bin/env python3
"""Build a Rust guest crate into a .qvm.

Pipeline: cargo (wasm32-unknown-unknown, invisible intermediate) ->
census verification -> wasm2qvm translation to q3asm assembly ->
q3asm with the module family's syscall equ table.

The guest memory layout this establishes is the contract documented in
guest/README.md:
  [0, 1024)              reserved null region
  [1024, __data_end)     static data + BSS (allocator arena lives here)
  [__data_end, +64 KiB)  shadow stack, grows down from __heap_base
  [__heap_base, +R)      translator reserved region (BSS, wrapper-init)
  [__heap_base+R, end-64 KiB)  unused heap headroom
  [end-64 KiB, end)      QVM program stack (q3asm)

Only stable target-feature names are pinned. Features without a stable
name (atomics, gc, exceptions) are verified absent by the census step:
the translator rejects their opcodes loudly by name, and this driver
fails the build if the census shows them, so a future rustc that
enables one by default breaks the build here rather than silently
changing the guest.
"""
import argparse
import os
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.path.insert(0, str(HERE))

MEMORY_BYTES = 2 * 1024 * 1024
SHADOW_STACK_BYTES = 64 * 1024
GLOBAL_BASE = 1024

# Opcodes that must never appear in a guest: each names a wasm feature
# QVM cannot express. The translator also rejects them; checking here
# gives the author the feature name instead of an opcode.
FORBIDDEN_PREFIXES = (
    ("f64.", "f64 (QVM has no 64-bit float)"),
    ("v128.", "SIMD (simd128)"),
    ("i32.atomic", "atomics"),
    ("i64.atomic", "atomics"),
    ("memory.atomic", "atomics"),
    ("ref.", "reference types beyond funcref tables"),
    ("table.", "reference types beyond funcref tables"),
    ("memory.grow", "memory.grow (guest memory is fixed at load)"),
)


def run(cmd, env=None, cwd=None):
    print("+", " ".join(str(c) for c in cmd))
    subprocess.run([str(c) for c in cmd], env=env, cwd=cwd, check=True)


def cargo_env():
    env = dict(os.environ)
    cargo_bin = Path.home() / ".cargo" / "bin"
    env["PATH"] = os.pathsep.join([str(cargo_bin), env["PATH"]])
    return env


def build_wasm(crate: Path, out_wasm: Path, features: str, env) -> Path:
    link_args = [
        "--no-entry",
        "--export=vmMain",
        "--export=__heap_base",
        "--export=__data_end",
        "--allow-undefined",
        f"--initial-memory={MEMORY_BYTES}",
        f"--global-base={GLOBAL_BASE}",
        "--no-stack-first",
        "-z",
        f"stack-size={SHADOW_STACK_BYTES}",
    ]
    rustflags = "-C target-feature=-simd128,-reference-types " + " ".join(
        f"-C link-arg={a}" for a in link_args
    )
    env = dict(env, RUSTFLAGS=rustflags)
    cmd = ["cargo", "build", "--release", "--target", "wasm32-unknown-unknown"]
    if features:
        cmd += ["--features", features]
    run(cmd, env=env, cwd=crate)
    wasms = sorted((crate / "target/wasm32-unknown-unknown/release").glob("*.wasm"))
    if len(wasms) != 1:
        raise SystemExit(f"expected one guest wasm in {crate}, found {wasms}")
    out_wasm.parent.mkdir(parents=True, exist_ok=True)
    out_wasm.write_bytes(wasms[0].read_bytes())
    return out_wasm


def verify_census(wasm: Path):
    from wasmparse import parse

    module = parse(wasm.read_bytes())
    counts = {}
    for _locals, body in module.codes:
        for op in body:
            counts[op[0]] = counts.get(op[0], 0) + 1
    problems = []
    for name, count in sorted(counts.items()):
        for prefix, feature in FORBIDDEN_PREFIXES:
            if name.startswith(prefix):
                problems.append(f"{name} x{count}: {feature}")
    if problems:
        raise SystemExit(
            "guest census contains unsupported wasm features:\n  "
            + "\n  ".join(problems)
        )
    return counts


def build_q3asm(out_dir: Path, env) -> Path:
    """Build vendored q3asm (and q3lcc chain for C fixtures) once."""
    tools = out_dir / "q3tools"
    q3asm = tools / "q3asm"
    if q3asm.exists() and (tools / "q3lcc").exists():
        return q3asm
    tools.mkdir(parents=True, exist_ok=True)
    src = ROOT / "engine/code/tools"
    cc = os.environ.get("CC", "cc")
    cflags = ["-O2", "-fno-strict-aliasing", "-w"]
    run([cc, *cflags, "-o", tools / "lburg",
         src / "lcc/lburg/lburg.c", src / "lcc/lburg/gram.c"], env=env)
    run([tools / "lburg", src / "lcc/src/dagcheck.md", tools / "dagcheck.c"],
        env=env)
    lcc_src = src / "lcc/src"
    run([cc, *cflags, f"-I{lcc_src}", "-o", tools / "q3rcc",
         *[lcc_src / f"{n}.c" for n in (
             "alloc", "bind", "bytecode", "dag", "decl", "enode", "error",
             "event", "expr", "gen", "init", "inits", "input", "lex",
             "list", "main", "null", "output", "prof", "profio", "simp",
             "stmt", "string", "sym", "symbolic", "trace", "tree",
             "types")],
         tools / "dagcheck.c"], env=env)
    cpp = src / "lcc/cpp"
    run([cc, *cflags, "-o", tools / "q3cpp",
         *[cpp / f"{n}.c" for n in (
             "cpp", "lex", "nlist", "tokens", "macro", "eval", "include",
             "hideset", "getopt", "unix")]], env=env)
    run([cc, *cflags, "-o", tools / "q3lcc",
         src / "lcc/etc/lcc.c", src / "lcc/etc/bytecode.c"], env=env)
    run([cc, *cflags, "-o", q3asm,
         src / "asm/q3asm.c", src / "asm/cmdlib.c"], env=env)
    return q3asm


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("crate", type=Path, help="guest crate directory")
    ap.add_argument("--out", type=Path, required=True, help="output .qvm path")
    ap.add_argument("--syscalls", type=Path,
                    default=ROOT / "engine/code/game/g_syscalls.asm",
                    help="syscall equ table for the module family")
    ap.add_argument("--features", default="", help="cargo features")
    ap.add_argument("--extra-asm", type=Path, action="append", default=[],
                    help="extra q3asm inputs (equ tables)")
    ap.add_argument("--keep-wasm", type=Path, default=None)
    ap.add_argument("--keep-asm", type=Path, default=None)
    args = ap.parse_args()

    env = cargo_env()
    work = args.out.parent
    work.mkdir(parents=True, exist_ok=True)
    wasm = args.keep_wasm or work / (args.out.stem + ".wasm")
    asm = args.keep_asm or work / (args.out.stem + ".asm")

    build_wasm(args.crate.resolve(), wasm, args.features, env)
    counts = verify_census(wasm)
    total = sum(counts.values())
    print(f"census: {total} ops, {len(counts)} distinct, "
          f"wasm {wasm.stat().st_size} bytes")

    run([sys.executable, HERE / "wasm2qvm.py", wasm, asm], env=env)
    q3asm = build_q3asm(work, env)
    run([q3asm, "-o", args.out, asm, args.syscalls, *args.extra_asm], env=env)
    print(f"wrote {args.out}: {args.out.stat().st_size} bytes")


if __name__ == "__main__":
    main()
