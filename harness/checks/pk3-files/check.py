#!/usr/bin/env python3
"""pk3 check: lookups and reads in rust/vfs (Mounts, Pack, PackedFile
and Listing, driven natively through drive.rs, never the binder; E5
re-root) against files.c, unzip.c and zlib.

Builds the C arm with emcc as before; the Rust arm is a native binary
over the same corpus, mirroring driver.c cases and the file-system
layer of files.c and files_rust.c. Compares what they print, case by
case: which file a name means, contents, seeks, lists, the rules and
proofs of pure servers, and damaged pk3 files. The game directories
are generated; the packs of the build are read as well.
--negative-test also shows that a file system that does nothing
(fault 32, stub.c semantics) is caught in every section, and each
fault 1-31 (faults.c semantics in drive.rs), against a fresh C run on
the same inputs. No case or fault removed.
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
QCOMMON = CODE / "qcommon"
ZLIB = CODE / "thirdparty" / "zlib-1.3.1"
SECTIONS = {"lookup", "games", "seek", "list", "pure", "damaged", "build"}
FAULTS = range(1, 32)
# Taken from the engine as they are: both builds use them.
BORROWED = {
    QCOMMON / "common.c": ["Com_StringContains", "Com_Filter", "Com_FilterPath"],
    CODE / "sys" / "sys_unix.c": ["Sys_FOpen", "Sys_ListFilteredFiles", "Sys_ListFiles",
                                  "Sys_FreeFileList"],
}


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for checks."""
    setup = Path(os.environ.get("EMSDK_DIR") or Path.home() / ".emsdk")
    extra = [Path.home() / ".cargo" / "bin"]
    for emsdk in (setup, Path.home() / "workspace" / "emsdk"):
        extra += [emsdk, emsdk / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


def borrowed() -> str:
    parts = ['#include <dirent.h>\n#include <sys/stat.h>\n#include "host.h"\n'
             "#define MAX_FOUND_FILES 0x1000\n"]
    for path, names in BORROWED.items():
        source = path.read_text(errors="replace")
        for name in names:
            found = re.search(rf"^[\w][\w *]*\b{name}\s*\([^;{{]*\)\s*\{{.*?^\}}", source,
                              re.M | re.S)
            if not found:
                raise SystemExit(f"{name} not found in {path}")
            parts.append(found[0] + "\n")
    return "\n".join(parts)


def build(out: Path, name: str, sources, env, flags=()) -> Path:
    module = out / f"{name}.js"
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", "-ftrivial-auto-var-init=zero", "-I", str(CODE),
         "-I", str(HERE), str(HERE / "driver.c"), str(HERE / "host.c"), str(out / "borrowed.c"),
         str(QCOMMON / "q_shared.c"), str(QCOMMON / "cmd.c"), *map(str, sources), *flags,
         "-o", str(module), "-sSTACK_SIZE=5MB", "-sALLOW_MEMORY_GROWTH", "-sENVIRONMENT=node",
         "-sNODERAWFS", "-sERROR_ON_UNDEFINED_SYMBOLS=0"],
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
vfs = {{ package = "idt3-vfs", path = "{ROOT / 'rust' / 'vfs'}" }}
[workspace]
""")
    shutil.copyfile(ROOT / "rust" / "Cargo.lock", package / "Cargo.lock")
    subprocess.run(["cargo", "build", "--release", "--quiet",
                    "--manifest-path", str(package / "Cargo.toml"),
                    "--target-dir", str(package / "target")],
                   cwd=ROOT / "rust", env=env, check=True)
    return package / "target" / "release" / "drive"


def run(module: Path, out: Path, dist: Path, fault=0, section=None) -> list[str]:
    argv = ["node", str(module)] if module.suffix == ".js" else [str(module)]
    command = [*argv, str(fault), str(out / "corpus"), str(dist)]
    r = subprocess.run(command + ([section] if section else []), capture_output=True)
    text = r.stdout.decode("latin-1")
    if r.returncode and not fault:
        raise SystemExit(f"{module.name} failed:\n{text[-500:]}{r.stderr.decode()[-2000:]}")
    return text.splitlines()


def differences(a: list[str], b: list[str]) -> list[str]:
    found = [f"{x}\n    {y}" for x, y in zip(a, b) if x != y]
    if len(a) != len(b):
        found.append(f"{len(a)} lines\n    {len(b)} lines")
    return found


def in_section(lines: list[str], section: str) -> list[str]:
    return [line for line in lines if line.startswith(section + " ")]


def pack_root(dist: Path) -> Path:
    """The directory whose baseoa/ is a real directory. The debug
    build links baseoa to the product's, and the C arm lists no
    packs through a link."""
    packs = (dist / "baseoa").resolve()
    return packs.parent if packs.name == "baseoa" else dist.resolve()


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path, default=ROOT / "dist-debug")
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/pk3-files")
    ap.add_argument("--seed", type=int, default=51)
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, dist = args.out.resolve(), pack_root(args.dist)
    shutil.rmtree(out / "corpus", ignore_errors=True)
    (out / "corpus").mkdir(parents=True)
    corpus.generate(out / "corpus", args.seed)
    env = environment()

    (out / "borrowed.c").write_text(borrowed())
    with ThreadPoolExecutor(2) as pool:
        c = pool.submit(build, out, "c",
                        [QCOMMON / "files.c", QCOMMON / "unzip.c", QCOMMON / "ioapi.c",
                         QCOMMON / "md4.c", *(ZLIB / f"{name}.c" for name in (
                             "adler32", "crc32", "inffast", "inflate", "inftrees", "zutil"))],
                        env, ["-DIDT3_C_VFS", "-DNO_GZIP", "-I", str(ZLIB)])
        rust = pool.submit(build_rust, out, env)
        c, rust = c.result(), rust.result()

    with ThreadPoolExecutor(2) as pool:
        expected, got = pool.map(lambda module: run(module, out, dist), (c, rust))
    (out / "expected.txt").write_text("\n".join(expected))
    (out / "got.txt").write_text("\n".join(got))
    found = differences(expected, got)
    print(f"{len(expected)} cases, {expected[-1]}")
    print(f"C against Rust: {len(found)} differences")
    print("".join(f"  {line}\n" for line in found[:20]), end="")
    ok = not found
    if not re.search(r"^build total: [1-9]\d{2,} files", expected[-1]):
        print("the packs of the build were not read")
        ok = False

    if args.negative_test:
        reference = run(c, out, dist)
        stub = run(rust, out, dist, 32)
        sections = {name for name in SECTIONS if in_section(stub, name) != in_section(reference, name)}
        print(f"negative test, file system that does nothing: caught in {len(sections)} of "
              f"{len(SECTIONS)} sections")
        ok &= sections == SECTIONS

        references = {section: run(c, out, dist, 0, section)
                      for section in ("pure", "lookup", "list", "seek", "damaged")}

        def caught(fault):
            for section in ("pure", "lookup", "list", "seek", "damaged"):
                if run(rust, out, dist, fault, section) != references[section]:
                    return True
            return False

        with ThreadPoolExecutor(2) as pool:
            missed = [f for f, seen in zip(FAULTS, pool.map(caught, FAULTS)) if not seen]
        print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
              + (f", missed {missed}" if missed else ""))
        ok &= not missed
    print("PK3 CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
