#!/usr/bin/env python3
"""Cinematics check: the Rust RoQ decoder (rust/formats/src/roq.rs, driven
natively through drive.rs, never the binder) against the C decoder region
extracted from engine/code/client/cl_cin.c (driver.c), on synthetic RoQ
fixtures generated here. Coverage is UNKNOWN and the harness pack has no
.roq, so the fixtures are the coverage: solid and patterned codebooks,
2x2/4x4/8x8 blits, motion compensation, skip codes across the alternating
buffers, mono and stereo DPCM audio, packet/hang/jpeg chunk skipping, and
a seeded random 32x32 stream. Frame RGBA and PCM compare exactly.

Fault fixtures (truncated header and payload, oversize chunk, short
codebook, odd stereo payload, bad dimensions, unknown chunk id) run the
Rust arm only and must return the named error value; the C decoder reads
past its buffer on those, which is the behavior being replaced.

--negative-test spoils the first pixel of the Rust arm's first frame and
fails unless the comparison catches it.
"""
import argparse
import os
import random
import shutil
import struct
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
CL_CIN = ROOT / "engine" / "code" / "client" / "cl_cin.c"

QUAD_INFO = 0x1001
CODEBOOK = 0x1002
QUAD_VQ = 0x1011
QUAD_JPEG = 0x1012
QUAD_HANG = 0x1013
PACKET = 0x1030
SOUND_MONO = 0x1020
SOUND_STEREO = 0x1021
SIGNATURE = 0x1084


def environment():
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([str(Path.home() / ".cargo" / "bin"), env["PATH"]])
    return env


def extract(out: Path) -> None:
    """The C decoder region of cl_cin.c, in one include file."""
    text = CL_CIN.read_text()
    defines = text[text.index("#define MAXSIZE"):text.index("#define MAX_VIDEO_HANDLES")]
    defines += "#define MAX_VIDEO_HANDLES\t16\n"
    types = text[text.index("static\tlong\t\t\t\tROQ_YY_tab"):
                 text.index("static int\t\t\t\tCL_handle = -1;") + len("static int\t\t\t\tCL_handle = -1;")]
    start = text.index("static void RllSetupTable")
    init = text.index("static void initRoQ")
    end = text.index("\n}\n", init) + 3
    decoder = text[start:end]
    (out / "cin_extract.c").write_text(defines + "\n" + types + "\n" + decoder)


def build_c(out: Path, env) -> list:
    extract(out)
    binary = out / "c"
    subprocess.run(
        ["cc", "-O2", "-DNDEBUG", "-w", "-I", str(out), str(HERE / "driver.c"),
         "-o", str(binary)],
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


# Synthetic RoQ encoder. Chunk: u16 id, u32 size (C reads 24
# bits), u16 flags, payload.
def chunk(chunk_id, flags, payload):
    return struct.pack("<HIH", chunk_id, len(payload), flags) + payload


def stream(*chunks):
    return chunk(SIGNATURE, 30, b"") + b"".join(chunks)


def info(width, height):
    return chunk(QUAD_INFO, 0, struct.pack("<HHHH", width, height, 8, 4))


def codebook(entries2, entries4):
    """entries2: (y0,y1,y2,y3,cr,cb) tuples; entries4: four
    2x2 indices each. Flags carry the counts."""
    payload = b"".join(bytes(e) for e in entries2)
    payload += b"".join(bytes(e) for e in entries4)
    flags = (len(entries2) % 256) << 8 | (len(entries4) % 256)
    if len(entries2) == 256 and len(entries4) == 256:
        flags = 0
    return chunk(CODEBOOK, flags, payload)


def vq_payload(events):
    """Events in consumption order: ("code", code, arg|None)
    and ("args", [bytes]) for 2x2 index runs. Code words are
    emitted when the reader needs one, holding the next
    eight codes; argument bytes emit as demanded."""
    out = bytearray()
    codes_left = 0
    for i, event in enumerate(events):
        if event[0] == "args":
            out += bytes(event[1])
            continue
        _, code, arg = event
        if codes_left == 0:
            upcoming = [e[1] for e in events[i:] if e[0] == "code"][:8]
            word = 0
            for j, c in enumerate(upcoming):
                word |= c << (14 - 2 * j)
            out += struct.pack("<H", word)
            codes_left = 8
        codes_left -= 1
        if arg is not None:
            out.append(arg)
    return bytes(out)


def vq(events, flags=0):
    return chunk(QUAD_VQ, flags, vq_payload(events))


def solid_events(index=0):
    return [("code", 2, index)] * 4


def fixtures():
    gray = codebook([(128, 128, 128, 128, 128, 128)], [(0, 0, 0, 0)])
    white = codebook([(255, 255, 255, 255, 128, 128)], [(0, 0, 0, 0)])
    black_white = codebook(
        [(0, 0, 0, 0, 128, 128), (255, 255, 255, 255, 128, 128)],
        [(0, 1, 1, 0)])
    pattern_events = [
        ("code", 3, None), ("code", 2, 0), ("code", 3, None),
        ("args", [1, 0, 0, 1]),
        ("code", 0, None), ("code", 0, None),
        ("code", 2, 0), ("code", 2, 0), ("code", 2, 0),
    ]
    motion_events = [("code", 1, 0x88)] + [("code", 2, 0)] * 3
    skip_events = [("code", 0, None)] * 4
    return {
        "solid": stream(info(16, 16), gray, vq(solid_events())),
        "pattern": stream(info(16, 16), black_white, vq(pattern_events)),
        "motion-skip": stream(
            info(16, 16), gray, vq(solid_events()), white,
            vq(motion_events), vq(skip_events)),
        "audio": stream(
            info(16, 16), gray,
            chunk(SOUND_MONO, 0, bytes([10, 133, 0, 200, 40])),
            chunk(SOUND_STEREO, 0x0102, bytes([2, 131, 0, 0, 90, 170])),
            vq(solid_events()),
            chunk(SOUND_MONO, 0x4000, bytes([5, 5, 5])),
            vq(solid_events())),
        "packet-hang-jpeg": stream(
            info(16, 16),
            chunk(PACKET, 2, gray + chunk(QUAD_HANG, 0, b"")),
            chunk(QUAD_JPEG, 0, b"\x00" * 12),
            vq(solid_events())),
        "random": random_stream(),
    }


def random_stream():
    rng = random.Random(20261225)
    width = height = 32
    chunks = [info(width, height)]
    for _frame in range(4):
        entries2 = [tuple(rng.randrange(256) for _ in range(6)) for _ in range(64)]
        entries4 = [tuple(rng.randrange(64) for _ in range(4)) for _ in range(64)]
        chunks.append(codebook(entries2, entries4))
        if rng.random() < 0.8:
            mono = bytes(rng.randrange(256) for _ in range(rng.randrange(1, 200)))
            chunks.append(chunk(SOUND_MONO, rng.randrange(65536), mono))
        stereo = bytes(rng.randrange(256) for _ in range(2 * rng.randrange(1, 100)))
        chunks.append(chunk(SOUND_STEREO, rng.randrange(65536), stereo))
        events = []
        for block_y in range(0, height, 16):
            for block_x in range(0, width, 16):
                for qx, qy in [(0, 0), (8, 0), (0, 8), (8, 8)]:
                    events += random_block(rng, block_x + qx, block_y + qy, 8,
                                           width, height)
        chunks.append(vq(events))
    return stream(*chunks)


def random_block(rng, x, y, size, width, height):
    """One 8x8 block's events: blit, motion, skip, or
    subdivide into 4x4s. Motion sources stay in frame, where
    C and Rust agree; out-of-frame motion reads adjacent
    buffer memory in C."""
    choice = rng.random()
    if choice < 0.35:
        return [("code", 2, rng.randrange(64))]
    if choice < 0.5:
        return [("code", 1, motion_arg(rng, x, y, size, width, height))]
    if choice < 0.6:
        return [("code", 0, None)]
    events = [("code", 3, None)]
    for sx, sy in [(0, 0), (4, 0), (0, 4), (4, 4)]:
        sub = rng.random()
        if sub < 0.4:
            events.append(("code", 2, rng.randrange(64)))
        elif sub < 0.55:
            events.append(("code", 1, motion_arg(rng, x + sx, y + sy, 4, width, height)))
        elif sub < 0.7:
            events.append(("code", 0, None))
        else:
            events.append(("code", 3, None))
            events.append(("args", [rng.randrange(64) for _ in range(4)]))
    return events


def motion_arg(rng, x, y, size, width, height):
    # Source = dest - (nibble - 8) per axis (mean offsets 0).
    # Pick a source inside the frame with nibbles in range.
    lo_x = max(0, x - 7)
    hi_x = min(width - size, x + 8)
    lo_y = max(0, y - 7)
    hi_y = min(height - size, y + 8)
    src_x = rng.randint(lo_x, hi_x)
    src_y = rng.randint(lo_y, hi_y)
    nib_x = 8 - (src_x - x)
    nib_y = 8 - (src_y - y)
    return (nib_x << 4) | nib_y


def fault_fixtures():
    gray = codebook([(128, 128, 128, 128, 128, 128)], [(0, 0, 0, 0)])
    oversize = struct.pack("<HIH", CODEBOOK, 70000, 0)
    short_payload = struct.pack("<HIH", CODEBOOK, 100, 0) + b"\x00" * 4
    return {
        "truncated-header": (stream(info(16, 16)) + b"\x11\x10\x04", "Truncated"),
        "truncated-payload": (stream() + short_payload, "Truncated"),
        "oversize-chunk": (stream() + oversize, "BadChunk"),
        "short-codebook": (stream(chunk(CODEBOOK, 0, b"\x00" * 10)), "BadChunk"),
        "odd-stereo": (stream(chunk(SOUND_STEREO, 0, b"\x01\x02\x03")), "BadChunk"),
        "bad-dimensions": (stream(info(24, 16)), "BadDimensions"),
        "zero-dimensions": (stream(info(0, 16)), "BadDimensions"),
        "unknown-chunk": (stream(chunk(0x9999, 0, b"")), "BadMagic"),
        "vq-before-info": (stream(gray, vq(solid_events())), "BadDimensions"),
        "bad-signature": (b"not a roq file at all", "BadMagic"),
    }


def run(program, fixture):
    r = subprocess.run([*program, str(fixture)], capture_output=True)
    text = r.stdout.decode("latin-1")
    if r.returncode:
        raise SystemExit(f"{program[0]} {fixture} failed:\n{text[-800:]}"
                         f"{r.stderr.decode('latin-1')[-2000:]}")
    return text.splitlines()


def differences(expected, got):
    found = []
    for a, b in zip(expected, got):
        if a != b:
            # Frame hex lines are long; name the first
            # differing byte instead of dumping both.
            at = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), 0)
            found.append(f"line differs at char {at}: {a[max(0, at-20):at+20]}"
                         f" != {b[max(0, at-20):at+20]}")
    if len(expected) != len(got):
        found.append(f"{len(expected)} lines != {len(got)} lines")
    return found


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/cinematics")
    ap.add_argument("--negative-test", action="store_true")
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)

    with ThreadPoolExecutor(2) as pool:
        c = pool.submit(build_c, out, env)
        rust = pool.submit(build_rust, out, env)
        c, rust = c.result(), rust.result()

    ok = True
    total_frames = 0
    for name, data in fixtures().items():
        fixture = out / f"{name}.roq"
        fixture.write_bytes(data)
        expected = run(c, fixture)
        got = run(rust, fixture)
        found = differences(expected, got)
        frames = sum(line.startswith("frame ") for line in expected)
        total_frames += frames
        print(f"{name}: {frames} frames, {len(found)} differences")
        for line in found[:5]:
            print("  ", line)
        ok &= not found

    for name, (data, error) in fault_fixtures().items():
        fixture = out / f"fault-{name}.roq"
        fixture.write_bytes(data)
        got = run(rust, fixture)
        caught = got == [f"error {error}"]
        print(f"fault {name}: {'caught' if caught else f'MISSED, got {got}'}")
        ok &= caught

    if args.negative_test:
        fixture = out / "solid.roq"
        expected = run(c, fixture)
        spoiled = run([*rust, "--flip"], fixture)
        caught = bool(differences(expected, spoiled))
        print("negative test, wrong first pixel:", "caught" if caught else "MISSED")
        ok &= caught

    print(f"{total_frames} frames compared exactly")
    print("CINEMATICS CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
