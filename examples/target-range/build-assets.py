#!/usr/bin/env python3
"""Package the target-range asset-only pk3 for the SDK app.

Same shape as examples/push-cube/build-sdk-assets.py: the map
BSP compiled by the push-cube example's map2bsp, no module code
(the range game and cgame are linked into the binary, built with
IDT3_SDK_APP=range). Output: build/range/pak0.pk3 (override with
--out); the compiled BSP stays beside it in build/range/staging/
for RANGE_BSP runs of the native tests and the frame-cost bench.
Zip entries carry a fixed timestamp so the bytes are
deterministic for a given map.
"""
import argparse
import pathlib
import subprocess
import sys
import zipfile

HERE = pathlib.Path(__file__).resolve().parent
MAP2BSP = HERE.parent / "push-cube" / "tools" / "map2bsp.py"
FIXED_DATE = (1980, 1, 1, 0, 0, 0)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=pathlib.Path,
                        default=HERE / "build" / "range" / "pak0.pk3")
    args = parser.parse_args()

    staging = args.out.parent / "staging"
    (staging / "maps").mkdir(parents=True, exist_ok=True)
    bsp = staging / "maps" / "range.bsp"
    print(f"== map: map/range.map -> {bsp}")
    subprocess.run([sys.executable, MAP2BSP, HERE / "map" / "range.map", bsp], check=True)

    print(f"== package asset-only: {args.out}")
    with zipfile.ZipFile(args.out, "w", zipfile.ZIP_DEFLATED) as pack:
        info = zipfile.ZipInfo("maps/range.bsp", date_time=FIXED_DATE)
        info.compress_type = zipfile.ZIP_DEFLATED
        pack.writestr(info, bsp.read_bytes())
    print(f"   {args.out} ({args.out.stat().st_size} bytes, asset-only)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
