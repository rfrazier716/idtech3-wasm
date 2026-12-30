#!/usr/bin/env python3
"""Build a minimal harness content pack from fetched OpenArena pk3s.

Extracts only what the harness needs (QVMs, one map + dependency
closure of shaders/textures, menu/gfx basics, demo file) into a
single small pk3 under dist/baseoa/. The pack is a build artifact:
gitignored, never committed. Source assets come from
tools/fetch-assets.sh (OpenArena 0.8.8, checksum-verified).

Usage: tools/make-harness-pack.py [--map aggressor] [--out dist/baseoa/harness.pk3]
"""
import argparse
import re
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# Load order: later pk3s override earlier ones (patch088 wins).
PK3_ORDER = [
    "pak0.pk3", "pak1-maps.pk3", "pak2-players.pk3", "pak4-textures.pk3",
    "pak5-TA.pk3", "pak6-misc.pk3", "pak6-patch085.pk3", "pak6-patch088.pk3",
]
IMG_EXTS = (".jpg", ".tga", ".png")


def index_pk3s(baseoa: Path) -> dict[str, tuple[Path, zipfile.ZipInfo]]:
    idx: dict[str, tuple[Path, zipfile.ZipInfo]] = {}
    for name in PK3_ORDER:
        path = baseoa / name
        if not path.exists():
            sys.exit(f"missing {path}; run ./tools/fetch-assets.sh first")
        with zipfile.ZipFile(path) as z:
            for info in z.infolist():
                if not info.is_dir():
                    idx[info.filename.lower()] = (path, info)
    return idx


def read(idx, name: str) -> bytes | None:
    hit = idx.get(name.lower())
    if not hit:
        return None
    path, info = hit
    with zipfile.ZipFile(path) as z:
        return z.read(info.filename)


def write_pack(out: Path, entries) -> int:
    """Write (name, data) entries as a deterministic pk3.

    Fixed timestamp: writestr(name, ...) stamps entries with the
    current time, so the pack hash could never match goldens.lock
    pack_sha256 on rebuild and the corpus gate refused every
    locally built pack. Callers pass entries sorted by name;
    content comes from pinned, checksum-verified assets.
    """
    total = 0
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
        for name, data in entries:
            info = zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            info.external_attr = 0o600 << 16
            z.writestr(info, data)
            total += len(data)
    return total


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--map", action="append", dest="maps",
                    help="map to include (repeatable); default aggressor + oa_shouse (demo088-test1 map) + ps37ctf2 (CTF check)")
    ap.add_argument("--baseoa", default=str(ROOT / "dist" / "baseoa"))
    ap.add_argument("--out", default=str(ROOT / "dist" / "baseoa" / "harness.pk3"))
    args = ap.parse_args()
    baseoa = Path(args.baseoa)
    idx = index_pk3s(baseoa)
    keep: set[str] = set()

    def add(name: str) -> bool:
        name = name.lower().strip()
        if name in idx:
            keep.add(name)
            return True
        # texture references omit or mismatch the extension (.tga ref,
        # .jpg file); the engine tries both, so do we
        stem = name
        for ext in IMG_EXTS:
            if stem.endswith(ext):
                stem = stem[: -len(ext)]
        for ext in IMG_EXTS:
            if stem + ext in idx:
                keep.add(stem + ext)
                return True
        return False

    def add_prefix(prefix: str) -> None:
        for name in idx:
            if name.startswith(prefix):
                keep.add(name)

    # Core: game modules, demo, map, scripts, botfiles, menu/gfx basics.
    for name in list(idx):
        if name.startswith(("vm/", "scripts/", "botfiles/", "gfx/", "icons/",
                            "ui/", "menu/")) and not name.startswith("menu/art/"):
            keep.add(name)
        if "/" not in name and name.endswith(".cfg"):
            keep.add(name)
    maps = args.maps or ["aggressor", "oa_shouse", "ps37ctf2"]
    add("demos/demo088-test1.dm_71")
    for m in maps:
        add(f"maps/{m}.bsp")
        add(f"maps/{m}.aas")
        add(f"levelshots/{m}.jpg")
    add_prefix("menu/art/")
    add_prefix("sound/feedback/")
    add_prefix("sound/misc/")
    # One player model + weapons view models keep map loads quiet.
    add_prefix("models/players/sarge/")
    add_prefix("models/weapons2/")
    add_prefix("models/powerups/")
    add_prefix("models/flags/")
    add_prefix("sprites/")
    add_prefix("textures/sfx/")
    add("sound/weapons/change.wav")
    # Player sounds are named by format string (sound/player/<model>/...),
    # so no closure seed below can see them; sarge is the one player model.
    add_prefix("sound/player/sarge/")
    add_prefix("sound/player/footsteps/")  # also format-constructed

    # Dependency closure. Seeds are every name the kept content can ask
    # the engine for: BSP strings (map shaders/entities), names embedded
    # in kept models and skins, and strings in the game modules and menu
    # files (the cgame registers item/effect shaders and sounds by name;
    # none of those are in any BSP, which is how the health-bubble
    # textures stayed out and rendered as white discs in both renderers).
    # Shader blocks for seeded names contribute their texture refs, and
    # newly kept models contribute their embedded names, to a fixpoint.
    shader_blocks: dict[str, list[str]] = {}
    for name in sorted(idx):
        if name.startswith("scripts/") and name.endswith(".shader"):
            data = read(idx, name)
            if not data:
                continue
            text = data.decode("latin-1").lower()
            for block in re.split(r"\n(?=[a-z0-9_/.-]+\s*\{)", text):
                m = re.match(r"([a-z0-9_/.-]+)\s*\{", block)
                if m:
                    shader_blocks.setdefault(m.group(1), []).append(block)

    def seeds_of(name: str) -> set[str]:
        data = read(idx, name) or b""
        if name.endswith(".skin"):
            out = set()
            for line in data.decode("latin-1").lower().splitlines():
                parts = [x.strip() for x in line.split(",")]
                if len(parts) == 2:
                    out.add(parts[1])
            return out
        return {x.decode("latin-1")
                for x in re.findall(rb"[a-z0-9_/.-]{3,}", data.lower())}

    seeds: set[str] = set()
    # t_gallery's sky bay uses stock OA industrysky; no included
    # map names it, so seed it or its cloud texture stays out and
    # the sky renders missing-texture in harness screenshots.
    seeds.add("textures/skies/industrysky")
    for m in maps:
        seeds |= seeds_of(f"maps/{m}.bsp")
    # Shaders named after kept model/sprite/shell/icon prefixes are
    # registered by path convention even when nothing names them.
    seeds |= {name for name in shader_blocks if name.startswith(
        ("models/powerups/", "models/weapons2/", "models/flags/",
         "models/players/sarge/", "sprites/", "powerups/", "icons/", "gfx/"))}
    scanned: set[str] = set()
    wanted: set[str] = set()
    while True:
        for name in sorted(keep - scanned):
            scanned.add(name)
            if name.endswith((".md3", ".skin", ".cfg", ".menu", ".txt")) \
                    or name.startswith("vm/"):
                seeds |= seeds_of(name)
        for seed in seeds:
            for block in shader_blocks.get(seed, []):
                for line in block.splitlines():
                    parts = line.split()
                    if not parts:
                        continue
                    if parts[0] in ("map", "clampmap") and len(parts) > 1:
                        wanted.add(parts[1])
                    elif parts[0] == "animmap" and len(parts) > 2:
                        wanted |= set(parts[2:])
                wanted = {w for w in wanted if not w.startswith("$")}
            seed = seed.lstrip("/")
            if seed.startswith(("textures/", "models/", "sound/", "env/",
                                "sprites/", "gfx/", "icons/")):
                wanted.add(seed)
        before = len(keep)
        for ref in sorted(wanted):
            add(ref)
        if len(keep) == before:
            break
    missing = [t for t in sorted(wanted)
               if t not in shader_blocks and not add(t)]

    out = Path(args.out)
    entries = [(name, data) for name in sorted(keep)
               if (data := read(idx, name)) is not None]
    total = write_pack(out, entries)
    print(f"harness pack: {out} {out.stat().st_size/1048576:.1f}MB "
          f"({len(keep)} files, {total/1048576:.1f}MB uncompressed)")
    if missing:
        print(f"unresolved refs ({len(missing)}): " + ", ".join(missing))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
