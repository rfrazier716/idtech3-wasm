#!/usr/bin/env python3
"""Sound check: Rust mixer & WAV decoder against the C software mixer.

Links driver.c + host.c with:
  1. C reference software mixer (snd_main.c, snd_dma.c, snd_mix.c, snd_mem.c,
     snd_adpcm.c, snd_wavelet.c, snd_codec.c, snd_codec_wav.c + c_tap.c
     wrapping S_PaintChannels);
  2. Rust arm (snd_rust.c reference + rust_tap.c + faults.c + the
     check-local shim in shim/ over rust/audio and rust/formats; the E5
     re-root keeps sections, faults, and the stub unchanged, and this
     check never links the binder);
  3. Silent-mixer stub (stub.c, under --negative-test).

Compares below-API tap entries (resolved channel slots, gains, sample positions,
Doppler scales) and mixed PCM output across synthetic WAVs and real OpenArena
WAVs from the build's packs.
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

import corpus

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
CODE = ROOT / "engine" / "code"
CLIENT = CODE / "client"
QCOMMON = CODE / "qcommon"

SECTIONS = (
    "register",
    "spatial",
    "voices",
    "loops",
    "streams",
    "fmt_f32",
    "fmt_mono16",
    "fmt_u8",
    "fmt_wrap_avi",
    "fmt_real",
)
FAULTS = range(1, 21)
# One section takes well under a second. A run that does not end is a failure of
# the check, never a caught fault.
SECTION_LIMIT_S = 60


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for checks."""
    emsdk = Path.home() / "workspace" / "emsdk"
    extra = [Path.home() / ".cargo" / "bin", emsdk, emsdk / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


def extract_real_wavs(dist: Path, out_dir: Path) -> list[str]:
    """Extract real .wav assets from the build's pk3 packs, returning sorted relative paths."""
    wavs: dict[str, bytes] = {}
    for pack in sorted((dist / "baseoa").glob("*.pk3")):
        with zipfile.ZipFile(pack) as z:
            for name in z.namelist():
                if name.lower().endswith(".wav"):
                    wavs[name] = z.read(name)
    out_dir.mkdir(parents=True, exist_ok=True)
    # The first 60 by name, so that the full asset set does not take longer.
    selected = sorted(wavs)[:60]
    for rel in selected:
        dest = out_dir / rel
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_bytes(wavs[rel])
    return selected

def build_shim(out: Path, env) -> Path:
    """The check-local domain shim (shim/), wasm32 staticlib."""
    target_dir = out / "shim-target"
    subprocess.run(
        ["cargo", "build", "--release", "--locked",
         "--target", "wasm32-unknown-emscripten",
         "--target-dir", str(target_dir),
         "--manifest-path", str(HERE / "shim" / "Cargo.toml")],
        env=env, check=True)
    lib = target_dir / "wasm32-unknown-emscripten" / "release" / "libidt3_sound_shim.a"
    # Same compiler_builtins strip as the snapshot-codec shim: both
    # languages use Emscripten's memcpy and friends.
    members = subprocess.run(["emar", "t", str(lib)], env=env,
                             capture_output=True, text=True, check=True).stdout.split()
    builtins = [m for m in members if m.startswith("compiler_builtins-")]
    if builtins:
        subprocess.run(["emar", "d", str(lib), *builtins], env=env, check=True)
    return lib


def build(out: Path, name: str, sources, env, flags=()) -> Path:
    module = out / f"{name}.js"
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", "-ftrivial-auto-var-init=zero",
         "-I", str(CODE), "-I", str(CLIENT), "-I", str(HERE),
         str(HERE / "driver.c"), str(HERE / "host.c"),
         str(QCOMMON / "q_math.c"), str(QCOMMON / "q_shared.c"),
         *map(str, sources), *flags,
         "-o", str(module), "-sSTACK_SIZE=5MB", "-sALLOW_MEMORY_GROWTH",
         "-sENVIRONMENT=node", "-sNODERAWFS"],
        env=env, check=True)
    return module


def run_section(module: Path, corpus_dir: Path, real_dir: Path, section: str,
                real_wavs: list[str], fault: int = 0) -> list[str]:
    extra = real_wavs if section == "fmt_real" else []
    cmd = ["node", str(module), str(fault), str(corpus_dir), str(real_dir), section, *extra]
    try:
        r = subprocess.run(cmd, capture_output=True, text=True, timeout=SECTION_LIMIT_S)
    except subprocess.TimeoutExpired:
        raise SystemExit(f"{module.name} ({section}, fault {fault}) did not finish "
                         f"in {SECTION_LIMIT_S} s")
    if r.returncode and not fault:
        raise SystemExit(f"{module.name} ({section}) failed:\n{r.stdout[-500:]}{r.stderr[-2000:]}")
    return r.stdout.splitlines()


def run_all(module: Path, corpus_dir: Path, real_dir: Path,
            real_wavs: list[str], fault: int = 0) -> dict[str, list[str]]:
    with ThreadPoolExecutor(4) as pool:
        results = list(pool.map(
            lambda sec: (sec, run_section(module, corpus_dir, real_dir, sec, real_wavs, fault)),
            SECTIONS))
    return dict(results)


def differences(a: list[str], b: list[str]) -> list[str]:
    found = [f"{x}\n    {y}" for x, y in zip(a, b) if x != y]
    if len(a) != len(b):
        found.append(f"{len(a)} lines\n    {len(b)} lines")
    return found


def unplayable_music_ok(module: Path, corpus_dir: Path, real_dir: Path) -> bool:
    """Music that adds no samples: each update returns silent and sounds still play."""
    lines = run_section(module, corpus_dir, real_dir, "unplayable_music", [])
    mixes = [line for line in lines if " taps=" in line]
    silent = [" taps=0 nz=0 peak=0 " in line for line in mixes]
    return silent == [True, False] * 3


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", type=Path, default=ROOT / "dist-debug")
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/sound")
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, dist = args.out.resolve(), args.dist.resolve()

    shutil.rmtree(out / "corpus", ignore_errors=True)
    shutil.rmtree(out / "real_wavs", ignore_errors=True)
    corpus_dir = out / "corpus"
    real_dir = out / "real_wavs"
    corpus.generate(corpus_dir)
    real_wavs = extract_real_wavs(dist, real_dir)
    env = environment()

    shim = build_shim(out, env)

    faults_text = (HERE / "faults.c").read_text()
    header_text = (CLIENT / "snd_rust.h").read_text()
    wraps = [f"-Wl,--wrap={name}"
             for name in re.findall(r"^WRAP\(\s*[^,]+,\s*(idt3_rs_snd_\w+)\s*,", faults_text, re.M)]
    assert wraps and all(w.split("=")[1] in header_text for w in wraps)

    c_sources = [
        CLIENT / "snd_main.c",
        CLIENT / "snd_dma.c",
        CLIENT / "snd_mix.c",
        CLIENT / "snd_mem.c",
        CLIENT / "snd_adpcm.c",
        CLIENT / "snd_wavelet.c",
        CLIENT / "snd_codec.c",
        CLIENT / "snd_codec_wav.c",
        HERE / "c_tap.c",
    ]
    c_mod = build(out, "c_snd", c_sources, env, ["-Wl,--wrap=S_PaintChannels"])
    rust_mod = build(
        out, "rust_snd",
        [CLIENT / "snd_rust.c", HERE / "rust_tap.c", HERE / "faults.c",
         shim],
        env, wraps)

    expected_by_sec = run_all(c_mod, corpus_dir, real_dir, real_wavs)
    got_by_sec = run_all(rust_mod, corpus_dir, real_dir, real_wavs)

    expected = [line for sec in SECTIONS for line in expected_by_sec[sec]]
    got = [line for sec in SECTIONS for line in got_by_sec[sec]]
    (out / "expected.txt").write_text("\n".join(expected))
    (out / "got.txt").write_text("\n".join(got))

    found = differences(expected, got)
    real_summary = next((l for l in expected if l.startswith("fmt_real total:")), "")
    print(f"{len(expected)} lines across {len(SECTIONS)} sections, {real_summary}")
    print(f"C against Rust: {len(found)} differences")
    print("".join(f"  {line}\n" for line in found[:24]), end="")
    ok = not found
    if not real_wavs:
        print("no real .wav files were found in dist/baseoa/*.pk3")
        ok = False

    music_ok = unplayable_music_ok(rust_mod, corpus_dir, real_dir)
    print("unplayable music (Rust only, C never returns):", "ok" if music_ok else "FAILED")
    ok &= music_ok

    if args.negative_test:
        stub_mod = build(out, "stub_snd", [HERE / "stub.c"], env)
        stub_by_sec = run_all(stub_mod, corpus_dir, real_dir, real_wavs)
        caught_sections = {s for s in SECTIONS if stub_by_sec[s] != expected_by_sec[s]}
        print(f"negative test, silent-mixer stub: caught in {len(caught_sections)} of "
              f"{len(SECTIONS)} sections")
        if caught_sections != set(SECTIONS):
            print("  missed sections:", sorted(set(SECTIONS) - caught_sections))
        ok &= caught_sections == set(SECTIONS)

        def caught(fault: int) -> bool:
            for sec in ("register", "spatial", "voices", "loops", "streams", "fmt_wrap_avi", "fmt_f32"):
                if run_section(rust_mod, corpus_dir, real_dir, sec, real_wavs, fault) != expected_by_sec[sec]:
                    return True
            return False

        with ThreadPoolExecutor(4) as pool:
            missed = [f for f, seen in zip(FAULTS, pool.map(caught, FAULTS)) if not seen]
        print(f"negative test, faults: {len(FAULTS) - len(missed)} of {len(FAULTS)} caught"
              + (f", missed {missed}" if missed else ""))
        ok &= not missed

    print("SOUND CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
