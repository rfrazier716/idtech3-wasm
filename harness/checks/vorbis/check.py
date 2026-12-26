#!/usr/bin/env python3
"""Vorbis check: the Rust Ogg demux and Vorbis decoder
(rust/formats/src/ogg.rs and vorbis.rs, driven natively
through drive.rs, never the binder) against the in-tree
libvorbis through vorbisfile (driver.c), on encoder-made
fixtures committed under fixtures/ (ffmpeg libvorbis:
mono and stereo tones at two rates and block shapes, pink
noise, chirp, silence). PCM compares within 8 LSB: the
Rust decoder is float with approximated trig and exp, and
sample rounding differs from vorbisfile by design; the
observed maximum difference at landing was 3 LSB.

Fault fixtures (bad magic, truncated page, bad CRC,
truncated setup) run the Rust arm only and must return a
named error value, never panic.

--negative-test spoils the first Rust sample and fails
unless the comparison catches it.
"""
import argparse
import base64
import os
import shutil
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
THIRD = ROOT / "engine" / "code" / "thirdparty"
TOLERANCE = 8


def environment():
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([str(Path.home() / ".cargo" / "bin"), env["PATH"]])
    return env


def build_c(out: Path, env) -> list:
    ogg = THIRD / "libogg-1.3.6"
    vorbis = THIRD / "libvorbis-1.3.7"
    sources = [str(p) for p in sorted((ogg / "src").glob("*.c"))]
    sources += [str(p) for p in sorted((vorbis / "lib").glob("*.c"))]
    binary = out / "c"
    subprocess.run(
        ["cc", "-O2", "-DNDEBUG", "-w",
         "-I", str(ogg / "include"), "-I", str(vorbis / "include"),
         "-I", str(vorbis / "lib"),
         str(HERE / "driver.c")] + sources + ["-o", str(binary), "-lm"],
        env=env, check=True)
    return [str(binary)]


def build_rust(out: Path, env) -> list:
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
    return [str(package / "target" / "release" / "drive")]


def run(command, path, extra=()):
    result = subprocess.run(command + [str(path), *extra],
                            capture_output=True, text=True, check=True)
    return result.stdout.strip().splitlines()


def parse(lines):
    if not lines or lines[0].startswith("error"):
        return None, lines[0] if lines else "error Empty"
    info = lines[0]
    samples = [int(line) for line in lines[1:] if line != "done"]
    return (info, samples), None


def compare(name, rust_lines, c_lines):
    rust, rust_error = parse(rust_lines)
    c, c_error = parse(c_lines)
    if rust_error or c_error:
        return f"{name}: rust {rust_error} c {c_error}"
    if rust[0] != c[0]:
        return f"{name}: info {rust[0]} vs {c[0]}"
    # vorbisfile may return trailing padding frames past the
    # granule total; compare the common prefix and require
    # length agreement within one block.
    count = min(len(rust[1]), len(c[1]))
    if abs(len(rust[1]) - len(c[1])) > 4096:
        return f"{name}: length {len(rust[1])} vs {len(c[1])}"
    worst = max((abs(rust[1][i] - c[1][i]) for i in range(count)), default=0)
    if worst > TOLERANCE:
        return f"{name}: max sample difference {worst} over {count} samples"
    print(f"{name}: {count} samples, max difference {worst}")
    return None


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", default="/tmp/vorbis-check")
    parser.add_argument("--negative-test", action="store_true")
    args = parser.parse_args()
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    env = environment()
    c_command = build_c(out, env)
    rust_command = build_rust(out, env)
    failures = []
    # Fixtures are committed base64 text: asset suffixes are
    # never committed in this repo.
    fixture_files = sorted((HERE / "fixtures").glob("*.ogg.b64"))
    if not fixture_files:
        failures.append("no fixtures")
    decoded = {}
    for fixture_file in fixture_files:
        name = fixture_file.name.removesuffix(".ogg.b64")
        path = out / f"{name}.ogg"
        path.write_bytes(base64.b64decode(fixture_file.read_text()))
        decoded[name] = path
        problem = compare(name,
                          run(rust_command, path),
                          run(c_command, path))
        if problem:
            failures.append(problem)
    # Fault fixtures, Rust arm only.
    mono = decoded["mono"].read_bytes()
    faults = {
        "bad-magic": b"not an ogg stream at all, padded........",
        "truncated-page": mono[:40],
        "bad-crc": mono[:-1] + bytes([mono[-1] ^ 0xFF]),
        "truncated-setup": mono[:200],
    }
    for name, data in faults.items():
        path = out / f"{name}.ogg"
        path.write_bytes(data)
        lines = run(rust_command, path)
        if lines and lines[0].startswith("error"):
            print(f"fault {name}: caught ({lines[0]})")
        else:
            failures.append(f"fault {name}: not caught")
    if args.negative_test:
        fixture = decoded["mono"]
        problem = compare("negative",
                          run(rust_command, fixture, ["--flip"]),
                          run(c_command, fixture))
        if problem:
            print("negative test, spoiled first sample: caught")
        else:
            failures.append("negative test not caught")
    if failures:
        for failure in failures:
            print(f"FAIL {failure}")
        print("VORBIS CHECK: FAIL")
        return 1
    print("VORBIS CHECK: PASS")
    return 0


if __name__ == "__main__":
    sys.exit(main())
