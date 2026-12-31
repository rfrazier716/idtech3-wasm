#!/usr/bin/env python3
"""Cold and warm boot, as the pack store sees them (debug build).

A first visit downloads every pack into OPFS and mounts it by
its central directory. A reload over the same storage must make
no pack request at all and read no more than the first visit
did. Both boots stay under the resident-memory and read bounds
of the repeatable journey: no archive in the heap, no archive
bytes as a value, directories only, no whole-pack read.

Usage:
  warm_boot.py [--dist dist-debug] [--out harness/out/e2e-warm]
Exit 0 when every check passes, 1 otherwise.
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.path.insert(0, str(ROOT / "harness"))
import smoke  # noqa: E402

MB = 1 << 20
PACKS = 9
# Budgets: measured on the debug build, then given room.
MAX_HEAP_MB = 48
MAX_DIR_MB = 1
MAX_BOOT_READ_MB = 3
MAX_SINGLE_READ_MB = 1
MAX_PACK_FRACTION = 0.25


def boot_report(probe: dict) -> str:
    io = probe["io"]
    return (f"heap {probe['heap_bytes'] / MB:.1f} MB, {probe['packs']} packs, "
            f"directories {probe['pack_dir_bytes'] / MB:.2f} MB, "
            f"{io['packDownloads']} pack downloads "
            f"({io['packDownloadBytes'] / MB:.0f} MB), boot reads "
            f"{io['bootReads']['reads']} / {io['bootReads']['bytes'] / MB:.2f} MB")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--dist", default=str(ROOT / "dist-debug"))
    ap.add_argument("--out", default=str(ROOT / "harness" / "out" / "e2e-warm"))
    ap.add_argument("--timeout", type=int, default=600)
    ap.add_argument("--browser", choices=["firefox", "chromium"], default="firefox")
    args = ap.parse_args()
    if (args.browser == "firefox" and not os.environ.get("DISPLAY")
            and not os.environ.get("HARNESS_XVFB") and shutil.which("xvfb-run")):
        # Firefox needs a display for software WebGL.
        return subprocess.call(
            ["xvfb-run", "-a", "-s", "-screen 0 1024x768x24",
             sys.executable, *sys.argv],
            env={**os.environ, "HARNESS_XVFB": "1"})
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    results: list[dict] = []

    def check(name: str, ok: bool, detail: str):
        results.append({"check": name, "ok": ok, "detail": detail})
        print(f"  {name}: {'pass' if ok else 'FAIL'} {detail}", flush=True)

    def settled(manual) -> dict:
        manual.page.wait_for_function("() => window.__rawHost?.manual === true")
        manual.page.evaluate("() => window.__rawHost.booted()")
        manual.step(60)
        return manual.probe()

    def bounds(label: str, probe: dict):
        io = probe["io"]
        pack_sizes = {n: p for n, p in io["byPack"].items() if p.get("size")}
        whole = sorted(n for n, p in pack_sizes.items()
                       if p["longest"] >= p["size"]
                       or p["bytes"] > p["size"] * MAX_PACK_FRACTION)
        check(f"{label}: heap under {MAX_HEAP_MB} MB",
              probe["heap_bytes"] <= MAX_HEAP_MB * MB, boot_report(probe))
        check(f"{label}: all {PACKS} packs mounted from handles",
              probe["packs"] == PACKS and io["packCompletions"] >= PACKS,
              f"{probe['packs']} mounted, {io['packCompletions']} handle answers")
        check(f"{label}: no archive bytes crossed the shell as a value",
              io["packBytesResident"] == 0, f"{io['packBytesResident']} bytes")
        check(f"{label}: directories are the pack-derived state",
              0 < probe["pack_dir_bytes"] <= MAX_DIR_MB * MB,
              f"{probe['pack_dir_bytes'] / MB:.2f} MB")
        check(f"{label}: boot read under {MAX_BOOT_READ_MB} MB, in ranges",
              io["bootReads"]["bytes"] <= MAX_BOOT_READ_MB * MB
              and io["longest"] <= MAX_SINGLE_READ_MB * MB and not whole
              and io["failed"] == 0,
              f"{io['bootReads']['bytes'] / MB:.2f} MB, longest "
              f"{io['longest'] / MB:.2f} MB, failed {io['failed']}"
              + (f", whole: {whole}" if whole else ""))

    def drive(manual):
        cold = settled(manual)
        print("cold boot:", boot_report(cold), flush=True)
        bounds("cold", cold)
        check("cold: every pack came over the network once",
              cold["io"]["packDownloads"] == PACKS,
              f"{cold['io']['packDownloads']} downloads")
        manual.page.reload()
        warm = settled(manual)
        print("warm boot:", boot_report(warm), flush=True)
        bounds("warm", warm)
        check("warm: no pack was requested over the network",
              warm["io"]["packDownloads"] == 0,
              f"{warm['io']['packDownloads']} downloads")
        check("warm: boot reads no more than the cold boot did (+25%)",
              warm["io"]["bootReads"]["bytes"]
              <= cold["io"]["bootReads"]["bytes"] * 1.25,
              f"{warm['io']['bootReads']['bytes']} vs "
              f"{cold['io']['bootReads']['bytes']} bytes")
        (out / "probes.json").write_text(json.dumps(
            {"cold": cold, "warm": warm}, indent=1))

    run_args = argparse.Namespace(browser=args.browser, full=True,
                                  timeout=args.timeout, viewport=(800, 600))
    console, _ = smoke.run_engine(
        run_args, ["+set fixedtime 50", "+set harness_seed 1337"],
        Path(args.dist), drive=drive)
    (out / "console.log").write_text("\n".join(console))
    failed = [l for l in console if l.startswith("DRIVE FAILED")]
    if failed:
        check("driver ran", False, failed[0])
    bad = [r for r in results if not r["ok"]]
    print(f"WARM BOOT: {'FAIL' if bad or not results else 'pass'} "
          f"({len(results) - len(bad)} pass, {len(bad)} fail)")
    return 1 if bad or not results else 0


if __name__ == "__main__":
    sys.exit(main())
