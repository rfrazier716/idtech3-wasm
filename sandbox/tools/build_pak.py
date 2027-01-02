#!/usr/bin/env python3
"""Build dist-sandbox/sandbox/pak0.pk3 from committed text sources.

Pure stdlib. Stages each map (range, course) plus the text
shaders, bakes maps/<name>.bsp with q3map2 (bsp/vis/light; fails
on a leak or a degenerate BSP with leaves <= 1), procedurally
generates the bitmap font, crosshair, and sound cues, and packs
everything into a deterministic pk3: fixed member order, fixed
zip timestamps, so running twice produces identical bytes.

No binary asset is committed to the repo; every byte in the
pack is either baked from a map source, a shipped text script, or
synthesized here.

q3map2 is not in this repo and not in apt. It is built from
pinned NetRadiant-custom source cached outside git at
~/workspace/e2e-maps-tools/bin/q3map2 ($Q3MAP2 overrides).
"""
import math
import re
import os
import shutil
import struct
import subprocess
import sys
import wave
import zipfile
from io import BytesIO
from pathlib import Path

HERE = Path(__file__).resolve().parent          # sandbox/tools
SANDBOX = HERE.parent                            # sandbox/
REPO = SANDBOX.parent
# The maps the pack carries: each has <name>/<name>.map (baked) and
# <name>/<name>.script.json (shipped as text, read by the server).
MAPS = ("range", "course")
SHADER_SRC = SANDBOX / "assets" / "scripts" / "sandbox.shader"
BAKE_COMMON_SRC = SANDBOX / "assets" / "scripts" / "bake-common.shader"
DIST = REPO / "dist-sandbox"
STAGE = DIST / ".build-stage"
PAK = DIST / "sandbox" / "pak0.pk3"
ZIP_DATE = (1980, 1, 1, 0, 0, 0)


# ANCHOR: find_q3map2
def find_q3map2():
    cand = os.environ.get("Q3MAP2") or str(
        Path.home() / "workspace" / "e2e-maps-tools" / "bin" / "q3map2")
    if Path(cand).exists():
        return cand
    found = shutil.which("q3map2")
    if found:
        return found
    sys.exit(f"q3map2 not found (looked at $Q3MAP2={cand}, PATH); "
             "it is built from pinned NetRadiant-custom source "
             "outside git, see sandbox/README.md")
# ANCHOR_END: find_q3map2


def bsp_stats(path):
    """(nodes, leaves, clusters) from the IBSP v46 lump directory."""
    data = Path(path).read_bytes()
    magic, version = struct.unpack_from("<4si", data, 0)
    if magic != b"IBSP" or version != 46:
        raise RuntimeError(f"{path}: not IBSP v46 ({magic} {version})")

    def lump(i):
        return struct.unpack_from("<ii", data, 8 + i * 8)

    _, nodes_len = lump(3)
    _, leafs_len = lump(4)
    vis_off, vis_len = lump(16)
    clusters = struct.unpack_from("<i", data, vis_off)[0] if vis_len >= 8 else 0
    return nodes_len // 36, leafs_len // 48, clusters


def run(cmd):
    print("+", " ".join(str(c) for c in cmd))
    proc = subprocess.run(cmd, capture_output=True, text=True,
                          errors="replace")
    tail = "\n".join((proc.stdout + proc.stderr).splitlines()[-15:])
    print(tail)
    if proc.returncode != 0:
        raise RuntimeError(f"command failed ({proc.returncode}): {cmd[0]}")
    return proc.stdout + proc.stderr


def bake_bsp(q3map2, name):
    """Stage sources, bake maps/<name>.bsp, return its bytes."""
    if STAGE.exists():
        shutil.rmtree(STAGE)
    game = STAGE / "sandbox"
    (game / "maps").mkdir(parents=True)
    (game / "scripts").mkdir(parents=True)
    shutil.copy(SANDBOX / "maps" / name / f"{name}.map",
                game / "maps" / f"{name}.map")
    shutil.copy(SHADER_SRC, game / "scripts" / "sandbox.shader")
    # Bake-only: common/trigger must be defined or trigger
    # brushes bake solid. Never packaged into the pk3.
    shutil.copy(BAKE_COMMON_SRC, game / "scripts" / "common.shader")
    (game / "scripts" / "shaderlist.txt").write_text("common\nsandbox\n")
    # -threads 1: threaded light sampling races on the lightgrid
    # lump and makes the BSP differ run to run; the pack must be
    # byte-identical across builds.
    common = ["-threads", "1", "-game", "quake3",
              "-fs_basepath", str(STAGE), "-fs_basegame", "sandbox"]
    target = str(game / "maps" / f"{name}.map")
    run([q3map2, "-bsp", *common, target])
    leak = game / "maps" / f"{name}.lin"
    if leak.exists():
        raise RuntimeError(f"q3map2 leaked ({leak}); map is not sealed")
    run([q3map2, "-vis", *common, target])
    run([q3map2, "-light", "-fast", *common, target])
    bsp = game / "maps" / f"{name}.bsp"
    nodes, leaves, clusters = bsp_stats(bsp)
    print(f"{name}.bsp: {bsp.stat().st_size} bytes, nodes={nodes} "
          f"leaves={leaves} clusters={clusters}")
    if leaves <= 1:
        raise RuntimeError(f"degenerate BSP, leaves={leaves}")
    data = bsp.read_bytes()
    # q3map2 stamps its compile time into the padding after the
    # BSP header ("I LOVE MY Q3MAP2 <ver> on <date>"), which
    # would make the pack differ every second. Pin the date;
    # the banner is outside every lump, so nothing reads it.
    data, n = re.subn(rb"(I LOVE MY Q3MAP2 [^ ]+ on ).{24}",
                      rb"\g<1>Thu Jan  1 00:00:00 1970", data, count=1)
    if n != 1:
        raise RuntimeError("q3map2 banner not found in BSP padding")
    return data


# ----------------------------------------------------------------
# Procedural assets. Everything below is synthesized from code in
# this file: original glyphs, original sounds, zero copied bytes.
# ----------------------------------------------------------------

def tga_rgba(width, height, pixels):
    """Uncompressed 32-bit RGBA TGA, bottom-left origin.

    pixels: row-major list of (r, g, b, a) tuples, top row first.
    The engine decodes TGAs bottom-up and ignores the top-down
    origin bit (matching the C reference), so rows are written
    bottom row first with header byte 17 = 0x08 (8 alpha bits,
    bottom-left origin) for the decoded buffer to come back
    top row first.
    """
    header = struct.pack("<BBBHHBHHHHBB", 0, 0, 2, 0, 0, 0, 0, 0,
                         width, height, 32, 0x08)
    body = bytearray()
    for row in range(height - 1, -1, -1):
        for r, g, b, a in pixels[row * width:(row + 1) * width]:
            body += bytes((b, g, r, a))
    return header + bytes(body)


# 5x7 glyphs for printable ASCII, drawn for this project. Each
# glyph is 7 rows of 5 pixels, '#' set, '.' clear, top row first.
# Lowercase uses small-cap forms at x-height where that reads
# better at 8px; the atlas cell is 8x8 with the glyph at offset
# (1, 0) so text drawn cell-to-cell has 3px of tracking.
FONT = {
    " ": "...../...../...../...../...../...../.....",
    "!": "..#../..#../..#../..#../..#../...../..#..",
    '"': ".#.#./.#.#./.#.#./...../...../...../.....",
    "#": ".#.#./.#.#./#####/.#.#./#####/.#.#./.#.#.",
    "$": "..#../.####/#.#../.###./..#.#/####./..#..",
    "%": "##.../##.#./...#./..#../.#.../#.##./...##",
    "&": ".##../#..#./#.#../.#.../#.#.#/#..#./.##.#",
    "'": "..#../..#../.#.../...../...../...../.....",
    "(": "...#./..#../.#.../.#.../.#.../..#../...#.",
    ")": ".#.../..#../...#./...#./...#./..#../.#...",
    "*": "...../.#.#./.###./#####/.###./.#.#./.....",
    "+": "...../..#../..#../#####/..#../..#../.....",
    ",": "...../...../...../...../..#../..#../.#...",
    "-": "...../...../...../#####/...../...../.....",
    ".": "...../...../...../...../...../...../..#..",
    "/": "....#/....#/...#./..#../.#.../#..../#....",
    "0": ".###./#..##/#.#.#/##..#/##..#/#...#/.###.",
    "1": "..#../.##../#.#../..#../..#../..#../#####",
    "2": ".###./#...#/....#/..##./.#.../#..../#####",
    "3": "#####/...#./..#../...#./....#/#...#/.###.",
    "4": "...#./..##./.#.#./#..#./#####/...#./...#.",
    "5": "#####/#..../####./....#/....#/#...#/.###.",
    "6": "..##./.#.../#..../####./#...#/#...#/.###.",
    "7": "#####/....#/...#./..#../..#../..#../..#..",
    "8": ".###./#...#/#...#/.###./#...#/#...#/.###.",
    "9": ".###./#...#/#...#/.####/....#/...#./.##..",
    ":": "...../..#../...../...../...../..#../.....",
    ";": "...../..#../...../...../..#../..#../.#...",
    "<": "...#./..#../.#.../#..../.#.../..#../...#.",
    "=": "...../...../#####/...../#####/...../.....",
    ">": ".#.../..#../...#./....#/...#./..#../.#...",
    "?": ".###./#...#/....#/..##./..#../...../..#..",
    "@": ".###./#...#/#.###/#.#.#/#.###/#..../.###.",
    "A": ".###./#...#/#...#/#####/#...#/#...#/#...#",
    "B": "####./#...#/#...#/####./#...#/#...#/####.",
    "C": ".###./#...#/#..../#..../#..../#...#/.###.",
    "D": "###../#..#./#...#/#...#/#...#/#..#./###..",
    "E": "#####/#..../#..../####./#..../#..../#####",
    "F": "#####/#..../#..../####./#..../#..../#....",
    "G": ".###./#...#/#..../#.###/#...#/#...#/.###.",
    "H": "#...#/#...#/#...#/#####/#...#/#...#/#...#",
    "I": ".###./..#../..#../..#../..#../..#../.###.",
    "J": "..###/...#./...#./...#./...#./#..#./.##..",
    "K": "#...#/#..#./#.#../##.../#.#../#..#./#...#",
    "L": "#..../#..../#..../#..../#..../#..../#####",
    "M": "#...#/##.##/#.#.#/#.#.#/#...#/#...#/#...#",
    "N": "#...#/##..#/#.#.#/#..##/#...#/#...#/#...#",
    "O": ".###./#...#/#...#/#...#/#...#/#...#/.###.",
    "P": "####./#...#/#...#/####./#..../#..../#....",
    "Q": ".###./#...#/#...#/#...#/#.#.#/#..#./.##.#",
    "R": "####./#...#/#...#/####./#.#../#..#./#...#",
    "S": ".####/#..../#..../.###./....#/....#/####.",
    "T": "#####/..#../..#../..#../..#../..#../..#..",
    "U": "#...#/#...#/#...#/#...#/#...#/#...#/.###.",
    "V": "#...#/#...#/#...#/#...#/#...#/.#.#./..#..",
    "W": "#...#/#...#/#...#/#.#.#/#.#.#/##.##/#...#",
    "X": "#...#/.#.#./..#../..#../..#../.#.#./#...#",
    "Y": "#...#/#...#/.#.#./..#../..#../..#../..#..",
    "Z": "#####/....#/...#./..#../.#.../#..../#####",
    "[": "..###/..#../..#../..#../..#../..#../..###",
    "\\": "#..../#..../.#.../..#../...#./....#/....#",
    "]": ".###./..#../..#../..#../..#../..#../.###.",
    "^": "..#../.#.#./...../...../...../...../.....",
    "_": "...../...../...../...../...../...../#####",
    "`": ".#.../.#.../..#../...../...../...../.....",
    "a": "...../...../.###./....#/.####/#...#/.####",
    "b": "#..../#..../####./#...#/#...#/#...#/####.",
    "c": "...../...../.###./#..../#..../#..../.###.",
    "d": "....#/....#/.####/#...#/#...#/#...#/.####",
    "e": "...../...../.###./#...#/#####/#..../.###.",
    "f": "..##./.#..#/.#.../####./.#.../.#.../.#...",
    "g": "...../.####/#...#/#...#/.####/....#/.###.",
    "h": "#..../#..../####./#...#/#...#/#...#/#...#",
    "i": "..#../...../.##../..#../..#../..#../.###.",
    "j": "...#./...../..##./...#./...#./#..#./.##..",
    "k": "#..../#..../#..#./#.#../##.../#.#../#..#.",
    "l": ".##../..#../..#../..#../..#../..#../.###.",
    "m": "...../...../##.#./#.#.#/#.#.#/#.#.#/#.#.#",
    "n": "...../...../####./#...#/#...#/#...#/#...#",
    "o": "...../...../.###./#...#/#...#/#...#/.###.",
    "p": "...../...../####./#...#/####./#..../#....",
    "q": "...../...../.####/#...#/.####/....#/....#",
    "r": "...../...../#.##./##..#/#..../#..../#....",
    "s": "...../...../.####/#..../.###./....#/####.",
    "t": ".#.../.#.../####./.#.../.#.../.#..#/.##..",
    "u": "...../...../#...#/#...#/#...#/#..##/.##.#",
    "v": "...../...../#...#/#...#/#...#/.#.#./..#..",
    "w": "...../...../#...#/#.#.#/#.#.#/#.#.#/.#.#.",
    "x": "...../...../#...#/.#.#./..#../.#.#./#...#",
    "y": "...../...../#...#/#...#/.####/....#/.###.",
    "z": "...../...../#####/...#./..#../.#.../#####",
    "{": "...##/..#../..#../.#.../..#../..#../...##",
    "|": "..#../..#../..#../..#../..#../..#../..#..",
    "}": ".##../..#../..#../...#./..#../..#../.##..",
    "~": "...../...../.##.#/#.##./...../...../.....",
}


def font_tga():
    """128x128 atlas: 16x16 cells of 8x8, cell = ASCII code."""
    px = [(0, 0, 0, 0)] * (128 * 128)
    for code in range(32, 127):
        glyph = FONT[chr(code)].split("/")
        cx, cy = (code % 16) * 8, (code // 16) * 8
        for row, line in enumerate(glyph):
            for col, ch in enumerate(line):
                if ch == "#":
                    px[(cy + row) * 128 + cx + 1 + col] = (255, 255, 255, 255)
    return tga_rgba(128, 128, px)


def crosshair_tga():
    """32x32 reticle: green cross with center gap, dark outline."""
    px = [(0, 0, 0, 0)] * (32 * 32)

    def set_px(x, y, rgba):
        if 0 <= x < 32 and 0 <= y < 32:
            px[y * 32 + x] = rgba

    # Two-pixel-thick arms (rows/cols 15-16) with a center gap,
    # plus a 2x2 center dot; outline is every neighbor of a
    # green pixel, so the dark edge is symmetric on all sides.
    green = set()
    for x in list(range(2, 12)) + list(range(20, 30)):
        green |= {(x, 15), (x, 16)}
    for y in list(range(2, 12)) + list(range(20, 30)):
        green |= {(15, y), (16, y)}
    green |= {(15, 15), (16, 15), (15, 16), (16, 16)}
    for x, y in green:
        for dx in (-1, 0, 1):
            for dy in (-1, 0, 1):
                if (x + dx, y + dy) not in green:
                    set_px(x + dx, y + dy, (0, 0, 0, 200))
    for x, y in green:
        set_px(x, y, (64, 255, 96, 255))
    return tga_rgba(32, 32, px)


def wav_pcm(samples, rate=22050):
    """Mono 16-bit PCM WAV bytes from float samples in [-1, 1]."""
    buf = BytesIO()
    with wave.open(buf, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(rate)
        frames = b"".join(
            struct.pack("<h", max(-32767, min(32767, int(s * 32767))))
            for s in samples)
        w.writeframes(frames)
    return buf.getvalue()


def tone(freq0, freq1, seconds, decay, rate=22050, noise=0.0, seed=1):
    """Sine sweep with exponential decay; optional deterministic
    noise mixed in (LCG, so bytes are reproducible)."""
    n = int(seconds * rate)
    out = []
    phase = 0.0
    state = seed
    for i in range(n):
        t = i / rate
        freq = freq0 + (freq1 - freq0) * (i / max(1, n - 1))
        phase += 2 * math.pi * freq / rate
        state = (state * 1103515245 + 12345) & 0x7FFFFFFF
        nz = (state / 0x40000000) - 1.0
        env = math.exp(-decay * t)
        out.append(env * ((1 - noise) * math.sin(phase) + noise * nz))
    return out


# ANCHOR: movement_cues
def movement_cues():
    """The cues the client plays for the player's own movement. Each
    is a sine sweep with an exponential decay, as the other cues
    are; the numbers are what makes them sound like a hop, a thud
    and a warp, and all of them are placeholders a sound designer
    would replace."""
    return {
        # A short upward chirp: the body leaving the floor.
        "sound/jump.wav": wav_pcm(
            [0.6 * s for s in tone(260, 520, 0.14, 16)]),
        # A low thump with a little noise: the body meeting it.
        "sound/land.wav": wav_pcm(
            [0.8 * s for s in tone(140, 60, 0.16, 20, noise=0.3, seed=21)]),
        # A two-part warble that rises and falls. The client plays it
        # when the server teleports the player.
        "sound/teleport.wav": wav_pcm(
            [0.6 * s for s in tone(300, 1200, 0.18, 6)]
            + [0.6 * s for s in tone(1200, 400, 0.22, 9)]),
    }
# ANCHOR_END: movement_cues


def sounds():
    return {
        **movement_cues(),
        # Short noise crack over a falling body tone.
        "sound/fire.wav": wav_pcm(
            [0.9 * s for s in tone(900, 120, 0.18, 28, noise=0.65, seed=7)]),
        # Bright metallic ping.
        "sound/hit.wav": wav_pcm(
            [0.7 * s for s in tone(2400, 2100, 0.12, 30)]),
        # Dummy defeated: two falling notes.
        "sound/dummy_down.wav": wav_pcm(
            [0.8 * s for s in tone(660, 660, 0.10, 10)]
            + [0.8 * s for s in tone(330, 220, 0.22, 12)]),
        # Door slide: low filtered-noise rumble.
        "sound/door.wav": wav_pcm(
            [0.6 * s for s in tone(90, 70, 0.45, 5, noise=0.8, seed=13)]),
        # Respawn: rising chirp.
        "sound/respawn.wav": wav_pcm(
            [0.7 * s for s in tone(440, 880, 0.20, 8)]),
    }


def main():
    sources = [SHADER_SRC, BAKE_COMMON_SRC]
    for name in MAPS:
        sources += [SANDBOX / "maps" / name / f"{name}.map",
                    SANDBOX / "maps" / name / f"{name}.script.json"]
    for src in sources:
        if not src.exists():
            sys.exit(f"missing source: {src}")
    q3map2 = find_q3map2()
    members = []
    for name in MAPS:
        members.append((f"maps/{name}.bsp", bake_bsp(q3map2, name)))
        members.append((f"maps/{name}.script.json",
                        (SANDBOX / "maps" / name
                         / f"{name}.script.json").read_bytes()))
    members += [
        ("scripts/sandbox.shader", SHADER_SRC.read_bytes()),
        # The engine draws console and notify text from
        # gfx/2d/bigchars; the game menu uses the same atlas.
        ("gfx/2d/bigchars.tga", font_tga()),
        ("gfx/2d/crosshair.tga", crosshair_tga()),
    ]
    members += sorted(sounds().items())
    PAK.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(PAK, "w", zipfile.ZIP_DEFLATED,
                         compresslevel=9) as z:
        for name, data in members:
            info = zipfile.ZipInfo(name, date_time=ZIP_DATE)
            info.compress_type = zipfile.ZIP_DEFLATED
            info.external_attr = 0o644 << 16
            z.writestr(info, data)
            print(f"  {name}: {len(data)} bytes")
    shutil.rmtree(STAGE)
    print(f"wrote {PAK} ({PAK.stat().st_size} bytes)")


if __name__ == "__main__":
    main()
