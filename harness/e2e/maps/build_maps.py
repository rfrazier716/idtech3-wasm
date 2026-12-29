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


def run(cmd, cwd=None):
    print("+", " ".join(str(c) for c in cmd))
    # errors="replace": bspc prints non-UTF8 garbage bytes in its
    # output-path log line; that must not crash the bake.
    proc = subprocess.run(cmd, capture_output=True, text=True,
                          errors="replace", cwd=cwd)
    tail = "\n".join((proc.stdout + proc.stderr).splitlines()[-25:])
    print(tail)
    if proc.returncode != 0:
        raise RuntimeError(f"command failed ({proc.returncode}): {cmd[0]}")
    return proc.stdout + proc.stderr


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
        # Relative path, no -output: this bspc build corrupts
        # absolute output paths (writes "baseo<garbage>maps/..."
        # and fails); run from the stage dir with a relative
        # path it writes the .aas beside the .bsp.
        run([bspc, "-bsp2aas", f"baseoa/maps/{name}.bsp"], cwd=stage)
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
