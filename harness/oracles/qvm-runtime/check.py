#!/usr/bin/env python3
"""QVM runtime oracle: the Rust runtime against the C interpreter.

Builds one test module from the engine's vm_interpreted.c (no longer in the
product) and the Rust runtime, then
  1. compares both on synthetic guests (differential.mjs);
  2. records game, cgame and ui transcripts from the given build and replays
     each into the C interpreter and into the Rust runtime (replay.mjs).
--negative-test also shows that a runtime that does nothing, a wrong trap
argument, and any exchanged opcode are caught.
"""
import argparse
import os
import re
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
CODE = ROOT / "engine" / "code"
GUESTS = {"ui": "vm/ui.qvm", "cgame": "vm/cgame.qvm", "game": "vm/qagame.qvm"}


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for oracles."""
    emsdk = Path.home() / "workspace" / "emsdk"
    extra = [Path.home() / ".cargo" / "bin", emsdk, emsdk / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


def function(source: str, name: str) -> str:
    """The definition of a C function, up to its closing brace in column 0."""
    text = (CODE / source).read_text()
    m = re.search(rf"^[\w \t*]+\b{name}\([^;{{]*\)\s*\{{.*?^\}}", text, re.M | re.S)
    if not m:
        raise SystemExit(f"{name} not found in {source}")
    return m[0] + "\n"


def build(out: Path, env) -> Path:
    subprocess.run([str(ROOT / "binder" / "build.sh"), str(out / "rust")],
                   env=env, check=True)
    (out / "from_engine.inc").write_text(
        function("qcommon/vm.c", "VM_BlockCopy")
        + function("qcommon/vm.c", "VM_Forced_Unload_Done")
        + function("qcommon/vm_transcript.c", "HashMix64")
        + function("qcommon/vm_transcript.c", "HashSlice64")
        + function("qcommon/vm_transcript.c", "VM_HashFull"))
    module = out / "host.mjs"
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", "-I", str(CODE), "-I", str(out), str(HERE / "host.c"),
         str(CODE / "qcommon/vm_interpreted.c"), str(CODE / "qcommon/vm_rust.c"),
         str(out / "rust" / "libidt3_binder.a"), "-o", str(module),
         "-sALLOW_MEMORY_GROWTH", "-sENVIRONMENT=node",
         "-sEXPORTED_FUNCTIONS=_malloc,_free",
         "-sEXPORTED_RUNTIME_METHODS=UTF8ToString,HEAP32,HEAPU8,stackSave,stackRestore"],
        env=env, check=True)
    return module


def node(script, *args, expect_failure=False) -> bool:
    r = subprocess.run(["node", str(HERE / script), *map(str, args)],
                       capture_output=True, text=True)
    output = (r.stdout + r.stderr).strip()
    print("  " + "\n  ".join(output.splitlines()[-25:]), flush=True)
    if expect_failure:
        # Only a reported difference counts, not a crash of the script.
        caught = r.returncode == 1 and ": event " in output
        print("  " + ("caught" if caught else "NOT CAUGHT"))
        return caught
    return r.returncode == 0


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path, default=ROOT / "dist")
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/qvm-runtime")
    ap.add_argument("--negative-test", action="store_true")
    ap.add_argument("--transcripts", type=Path,
                    help="replay these instead of recording from --dist")
    args = ap.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    env = environment()
    if not shutil.which("node"):
        raise SystemExit("node not found")
    module = build(out, env)

    print("differential:", flush=True)
    ok = node("differential.mjs", module, *(["--mutants"] if args.negative_test else []))

    transcripts = args.transcripts or out / "transcripts"
    if not args.transcripts:
        r = subprocess.run([sys.executable, str(HERE.parent / "qvm-traps" / "record.py"),
                            "--all", "--dist", str(args.dist.resolve()),
                            "--out", str(transcripts)])
        ok &= r.returncode == 0
    with zipfile.ZipFile(args.dist / "baseoa" / "harness.pk3") as pack:
        for guest, path in GUESTS.items():
            (out / f"{guest}.qvm").write_bytes(pack.read(path))
    for guest in GUESTS:
        print(f"replay {guest}:", flush=True)
        replay = (module, out / f"{guest}.qvm", transcripts / f"{guest}.jsonl")
        for impl in (0, 1):
            ok &= node("replay.mjs", *replay, impl)
    if args.negative_test:
        replay = (module, out / "ui.qvm", transcripts / "ui.jsonl")
        print("negative test, runtime that does nothing:")
        ok &= node("replay.mjs", *replay, 2, expect_failure=True)
        print("negative test, one wrong trap argument:")
        ok &= node("replay.mjs", *replay, 1, "--corrupt", expect_failure=True)
    print("QVM RUNTIME ORACLE:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
