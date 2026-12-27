#!/usr/bin/env bash
# Build the C stress-rail variant: map + C guests -> pak0.pk3.
#
# Outputs:
#   examples/stress-rail/build/stressrail/maps/stressrail.bsp
#   examples/stress-rail/build/stressrail/vm/{qagame,cgame}.qvm
#   examples/stress-rail/build/stressrail/pak0.pk3
# Stages into dist/stressrail/ (and registers it in
# dist/ioquake3-config.json) when a dist with baseoa exists.
# Run shape: fs_game=stressrail, sv_maxclients 1, sv_fps 20,
# +map stressrail. See README.md.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
BUILD_DIR="$SCRIPT_DIR/build/stressrail"
PAK="$BUILD_DIR/pak0.pk3"

python3 "$SCRIPT_DIR/tools/gen_spec.py" --check

mkdir -p "$BUILD_DIR/maps"
echo "== building maps/stressrail.bsp (push-cube map2bsp)"
python3 "$REPO_ROOT/examples/push-cube/tools/map2bsp.py" \
  "$SCRIPT_DIR/map/stressrail.map" \
  "$BUILD_DIR/maps/stressrail.bsp"

"$SCRIPT_DIR/code/build-qvms.sh" "$BUILD_DIR"

echo "== packaging $PAK"
python3 - "$PAK" "$BUILD_DIR" "$SCRIPT_DIR" <<'PY'
import sys, zipfile
from pathlib import Path
pak, build, example = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3])
entries = [
    (build / "maps/stressrail.bsp", "maps/stressrail.bsp"),
    (build / "vm/qagame.qvm", "vm/qagame.qvm"),
    (build / "vm/cgame.qvm", "vm/cgame.qvm"),
    (example / "entities.json", "entities.json"),
    (example / "stress-verify.cfg", "stress-verify.cfg"),
    (example / "scripts/stressrail.shader",
     "scripts/stressrail.shader"),
]
with zipfile.ZipFile(pak, "w", zipfile.ZIP_DEFLATED) as z:
    for src, arc in entries:
        z.write(src, arc)
        print(f"   {arc} ({src.stat().st_size} bytes)")
print(f"wrote {pak}: {pak.stat().st_size} bytes")
PY

DIST="$REPO_ROOT/dist"
if [ -d "$DIST/baseoa" ]; then
  mkdir -p "$DIST/stressrail"
  cp "$PAK" "$DIST/stressrail/pak0.pk3"
  echo "== staged dist/stressrail/pak0.pk3"
  python3 - "$DIST/ioquake3-config.json" <<'PY'
import json, sys
from pathlib import Path
path = Path(sys.argv[1])
config = json.loads(path.read_text()) if path.exists() else {}
games = config.setdefault("games", [])
if "stressrail" not in games:
    games.append("stressrail")
path.write_text(json.dumps(config, indent=2) + "\n")
print(f"   {path}: games={games}")
PY
  echo "serve dist/ and open:"
  echo "  http://localhost:8000/ioquake3.html?fs_game=stressrail&arg=+set&arg=sv_maxclients&arg=1&arg=+set&arg=sv_fps&arg=20&arg=+map&arg=stressrail"
else
  echo "== no dist/baseoa; pk3 built, nothing staged"
fi
