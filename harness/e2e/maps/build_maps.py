#!/usr/bin/env python3
"""Bake E2E test maps: .map -> .bsp (q3map2) -> pk3 for staging.

Usage: build_maps.py MAP [MAP ...] [--aas]
  MAP is a map name (t_move) or path to a .map file.

For each map: stage build/<map>/baseoa/{maps,scripts} with the
.map, scripts/e2e.shader, and bake-common.shader as
scripts/common.shader; run q3map2 bsp/vis/light; verify the BSP
(IBSP v46, leaves > 1, no leak file); package
build/<map>/<map>.pk3 with maps/<map>.bsp + scripts/e2e.shader
(+ maps/<map>.aas with --aas, via bspc -bsp2aas). The pk3 is a
build product for harness staging, never committed.

Binaries: $Q3MAP2 / $BSPC, else ~/workspace/e2e-maps-tools/bin/,
else PATH. q3map2/bspc are built from pinned NetRadiant-custom
source outside git; see README.md.

A map directory may carry bake-assets.txt: asset-pack-internal
paths (one per line, # comments) that q3map2 needs staged into
the bake tree, e.g. misc_model MD3/skin files. They are extracted
from the harness pack ($E2E_ASSET_PK3, else dist/baseoa/
harness.pk3, else dist-debug/baseoa/harness.pk3, else
~/workspace/idtech3-raw-menu/dist/baseoa/harness.pk3) and are
bake inputs only, never packaged into the map pk3.
"""
import argparse
import os
import shutil
import struct
import subprocess
import sys
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
TOOLS_BIN = Path.home() / "workspace" / "e2e-maps-tools" / "bin"


def find_tool(env, name):
    cand = os.environ.get(env) or str(TOOLS_BIN / name)
    if Path(cand).exists():
        return cand
    found = shutil.which(name)
    if found:
        return found
    sys.exit(f"{name} not found (looked at ${env}, {TOOLS_BIN}, PATH); "
             "see harness/e2e/maps/README.md")


def bsp_stats(path):
    """(nodes, leaves, clusters) from IBSP v46 lump directory."""
    data = Path(path).read_bytes()
    magic, version = struct.unpack_from("<4si", data, 0)
    if magic != b"IBSP" or version != 46:
        raise RuntimeError(f"{path}: not IBSP v46 ({magic} {version})")
    # Lump order: entities, shaders, planes, nodes, leafs, ...
    def lump(i):
        off, length = struct.unpack_from("<ii", data, 8 + i * 8)
        return off, length
    _, nodes_len = lump(3)
    _, leafs_len = lump(4)
    vis_off, vis_len = lump(16)
    clusters = 0
    if vis_len >= 8:
        clusters = struct.unpack_from("<i", data, vis_off)[0]
    return nodes_len // 36, leafs_len // 48, clusters


def run(cmd):
    print("+", " ".join(str(c) for c in cmd))
    proc = subprocess.run(cmd, capture_output=True, text=True)
    tail = "\n".join((proc.stdout + proc.stderr).splitlines()[-25:])
    print(tail)
    if proc.returncode != 0:
        raise RuntimeError(f"command failed ({proc.returncode}): {cmd[0]}")
    return proc.stdout + proc.stderr


def stage_bake_assets(map_dir, baseoa):
    """Extract bake-assets.txt entries from the harness pack."""
    listing = map_dir / "bake-assets.txt"
    if not listing.exists():
        return
    wanted = [line.strip() for line in listing.read_text().splitlines()
              if line.strip() and not line.strip().startswith("#")]
    if not wanted:
        return
    repo = HERE.parent.parent.parent
    candidates = [os.environ.get("E2E_ASSET_PK3"),
                  repo / "dist" / "baseoa" / "harness.pk3",
                  repo / "dist-debug" / "baseoa" / "harness.pk3",
                  Path.home() / "workspace" / "idtech3-raw-menu"
                  / "dist" / "baseoa" / "harness.pk3"]
    pack = next((Path(c) for c in candidates
                 if c and Path(c).exists()), None)
    if pack is None:
        sys.exit("bake-assets.txt needs the harness pack; set "
                 "$E2E_ASSET_PK3 (see harness/e2e/maps/README.md)")
    with zipfile.ZipFile(pack) as z:
        names = set(z.namelist())
        for rel in wanted:
            if rel not in names:
                sys.exit(f"{rel} not in {pack}")
            dest = baseoa / rel
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(z.read(rel))
    print(f"staged {len(wanted)} bake assets from {pack}")


def bake(map_arg, q3map2, bspc, want_aas):
    map_path = Path(map_arg)
    if not map_path.suffix == ".map":
        map_path = HERE / map_arg / f"{map_arg}.map"
    name = map_path.stem
    stage = HERE / "build" / name
    baseoa = stage / "baseoa"
    if stage.exists():
        shutil.rmtree(stage)
    (baseoa / "maps").mkdir(parents=True)
    (baseoa / "scripts").mkdir(parents=True)
    shutil.copy(map_path, baseoa / "maps" / f"{name}.map")
    shutil.copy(HERE / "scripts" / "e2e.shader",
                baseoa / "scripts" / "e2e.shader")
    shutil.copy(HERE / "scripts" / "bake-common.shader",
                baseoa / "scripts" / "common.shader")
    (baseoa / "scripts" / "shaderlist.txt").write_text("common\ne2e\n")
    stage_bake_assets(map_path.parent, baseoa)
    common = ["-game", "quake3", "-fs_basepath", str(stage),
              "-fs_basegame", "baseoa"]
    target = str(baseoa / "maps" / f"{name}.map")
    run([q3map2, "-bsp", *common, target])
    leak = baseoa / "maps" / f"{name}.lin"
    if leak.exists():
        raise RuntimeError(f"{name}: q3map2 leaked ({leak}); map is not sealed")
    run([q3map2, "-vis", *common, target])
    run([q3map2, "-light", "-fast", *common, target])
    bsp = baseoa / "maps" / f"{name}.bsp"
    nodes, leaves, clusters = bsp_stats(bsp)
    print(f"{name}.bsp: {bsp.stat().st_size} bytes, nodes={nodes} "
          f"leaves={leaves} clusters={clusters}")
    if leaves <= 1:
        raise RuntimeError(f"{name}: degenerate BSP, leaves={leaves}")
    aas = None
    if want_aas:
        run([bspc, "-bsp2aas", str(bsp), "-output", str(baseoa / "maps")])
        aas = baseoa / "maps" / f"{name}.aas"
        if not aas.exists():
            raise RuntimeError(f"{name}: bspc produced no {aas}")
        print(f"{name}.aas: {aas.stat().st_size} bytes")
    pk3 = stage / f"{name}.pk3"
    with zipfile.ZipFile(pk3, "w", zipfile.ZIP_DEFLATED) as z:
        z.write(bsp, f"maps/{name}.bsp")
        z.write(HERE / "scripts" / "e2e.shader", "scripts/e2e.shader")
        if aas:
            z.write(aas, f"maps/{name}.aas")
    print(f"wrote {pk3} ({pk3.stat().st_size} bytes)")
    return pk3


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("maps", nargs="+")
    ap.add_argument("--aas", action="store_true",
                    help="also build bot navigation (.aas) via bspc")
    args = ap.parse_args()
    q3map2 = find_tool("Q3MAP2", "q3map2")
    bspc = find_tool("BSPC", "bspc") if args.aas else None
    for m in args.maps:
        bake(m, q3map2, bspc, args.aas)


if __name__ == "__main__":
    main()
