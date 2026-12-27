#!/usr/bin/env bash
# Build the push-cube example end to end and package it as a pk3.
#
#   ./build.sh            build pk3 into build/pushcube/pak0.pk3
#   ./build.sh --serve    ... then serve the engine dist and print the URL
#
# Pieces: map (caulk-authored .map -> our minimal map2bsp.py), game and
# cgame QVMs (code/build-qvms.sh, using the project's q3lcc/q3asm).
# The pk3 is a game directory overlay: run it over OpenArena assets with
# fs_game=pushcube, exactly like any other mod. Assets are never bundled;
# fetch OpenArena first with ../../tools/fetch-assets.sh.
set -euo pipefail
cd "$(dirname "$0")"
ROOT="$(cd ../.. && pwd)"
BUILD=build
GAME="$BUILD/pushcube"
mkdir -p "$GAME/maps" "$GAME/vm"

echo "== map: map/pushcube.map -> $GAME/maps/pushcube.bsp"
python3 tools/map2bsp.py map/pushcube.map "$GAME/maps/pushcube.bsp"

echo "== qvms: code/ -> $GAME/vm/"
code/build-qvms.sh "$GAME"

echo "== package: $GAME/pak0.pk3"
python3 - "$GAME" <<'PY'
import pathlib, sys, zipfile
game = pathlib.Path(sys.argv[1])
out = game / "pak0.pk3"
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
    z.write(game / "maps/pushcube.bsp", "maps/pushcube.bsp")
    z.write(game / "vm/qagame.qvm", "vm/qagame.qvm")
    z.write(game / "vm/cgame.qvm", "vm/cgame.qvm")
print(f"   {out} ({out.stat().st_size} bytes)")
PY

# Stage into the engine dist if one exists, so the browser shell finds
# the game directory next to baseoa/.
if [ -d "$ROOT/dist/baseoa" ]; then
  mkdir -p "$ROOT/dist/pushcube"
  cp "$GAME/pak0.pk3" "$ROOT/dist/pushcube/"
  # The browser shell only loads game dirs listed in the dist config.
  python3 - "$ROOT/dist/ioquake3-config.json" <<'PY'
import json, pathlib, sys
p = pathlib.Path(sys.argv[1])
cfg = json.loads(p.read_text()) if p.exists() else {}
cfg["pushcube"] = {"files": [{"src": "pushcube/pak0.pk3", "dst": "/pushcube"}]}
p.write_text(json.dumps(cfg))
PY
  echo "== staged: dist/pushcube/pak0.pk3 (+ config entry)"
fi

cat <<EOF

Run it (after ./tools/build.sh and ./tools/fetch-assets.sh at repo root):
  python3 -m http.server -d dist 8000
  open http://localhost:8000/ for the engine; the pushcube pk3 is a
  game-directory overlay (fs_game=pushcube over the OpenArena assets).
  The raw host takes no fs_game URL parameter, so there is no direct
  link into the example.
EOF

if [ "${1:-}" = "--serve" ]; then
  exec python3 -m http.server -d "$ROOT/dist" 8000
fi
