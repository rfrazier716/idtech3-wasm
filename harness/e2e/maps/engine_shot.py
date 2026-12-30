#!/usr/bin/env python3
"""In-game spawn screenshot of a test-map pk3 in the engine.

Usage: engine_shot.py MAP.pk3 MAP_NAME DIST OUT.jpg

Stages the pk3 into baseoa through harness/smoke.py run_engine
(extra_files takes a free pak slot; sv_pure 0), loads the map on
fixed frames, and captures the in-engine screenshotJPEG bytes
(page screenshots of the WebGL canvas are black; never use them).
Run headed under xvfb-run when no DISPLAY. DIST is a built dist/
or dist-debug/ whose baseoa carries the harness pack.
"""
import argparse
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
sys.path.insert(0, str(ROOT / "harness"))
import smoke  # noqa: E402


def main():
    pk3, map_name, dist, out = sys.argv[1:5]
    args = argparse.Namespace(full=False, browser="firefox",
                              timeout=180, viewport=(1280, 720))
    cmds = ["+set r_mode -1", "+set r_customwidth 1280",
            "+set r_customheight 720",
            "+set r_postProcess 0", "+set r_hdr 0",
            "+set r_normalMapping 0", "+set r_specularMapping 0",
            "+set r_deluxeMapping 0", "+set r_shadows 0",
            "+set r_picmip 2",
            "+set fixedtime 50", "+set harness_seed 1337",
            "+set sv_pure 0", "+set g_gametype 0",
            "+set g_doWarmup 0",
            f"+map {map_name}", "+wait 240",
            f"+screenshotJPEG {map_name}-spawn"]
    console, shots = smoke.run_engine(
        args, cmds, Path(dist),
        extra_files=[(Path(pk3).name, "baseoa", pk3)])
    log = HERE / "out" / f"{map_name}-console.log"
    log.parent.mkdir(parents=True, exist_ok=True)
    log.write_text("\n".join(console))
    for line in console:
        if any(k in line for k in ("ERROR", "Couldn't", "couldn't")):
            print(line)
    if not shots:
        raise SystemExit(f"no screenshot captured; see {log}")
    name = sorted(shots)[0]
    Path(out).parent.mkdir(parents=True, exist_ok=True)
    Path(out).write_bytes(shots[name])
    frac = smoke.nonblack_fraction(Path(out))
    print(f"wrote {out} ({len(shots[name])} bytes, "
          f"nonblack {frac:.3f})")
    if frac < 0.5:
        raise SystemExit("screenshot is mostly black; map did not render")


if __name__ == "__main__":
    main()
