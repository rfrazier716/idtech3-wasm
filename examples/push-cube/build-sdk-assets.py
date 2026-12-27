#!/usr/bin/env python3
"""Package the push-cube asset-only pk3 for the SDK app.

The single-binary SDK game (`rust/apps/pushcube`) links its
game, cgame, and UI modules into the binary; the pack it
names through the composition asset overlay carries assets
only. This script builds that pack: the map BSP, and no
`vm/*.qvm` module code. Run the engine over OpenArena
assets with the pushcube overlay, as with the QVM example.

Output: build/sdk/pushcube/pak0.pk3 (override with --out).
Zip entries carry a fixed timestamp so the pack bytes are
deterministic for a given map.
"""
import argparse
import pathlib
import subprocess
import sys
import zipfile

HERE = pathlib.Path(__file__).resolve().parent
FIXED_DATE = (1980, 1, 1, 0, 0, 0)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--out",
        type=pathlib.Path,
        default=HERE / "build" / "sdk" / "pushcube" / "pak0.pk3",
        help="asset-only pk3 to write",
    )
    args = parser.parse_args()

    staging = args.out.parent / "staging"
    (staging / "maps").mkdir(parents=True, exist_ok=True)
    bsp = staging / "maps" / "pushcube.bsp"
    print(f"== map: map/pushcube.map -> {bsp}")
    subprocess.run(
        [sys.executable, HERE / "tools" / "map2bsp.py",
         HERE / "map" / "pushcube.map", bsp],
        check=True,
    )

    args.out.parent.mkdir(parents=True, exist_ok=True)
    print(f"== package asset-only: {args.out}")
    with zipfile.ZipFile(args.out, "w", zipfile.ZIP_DEFLATED) as pack:
        info = zipfile.ZipInfo("maps/pushcube.bsp", date_time=FIXED_DATE)
        info.compress_type = zipfile.ZIP_DEFLATED
        pack.writestr(info, bsp.read_bytes())
    print(f"   {args.out} ({args.out.stat().st_size} bytes, asset-only)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
