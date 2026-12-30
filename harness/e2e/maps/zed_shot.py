#!/usr/bin/env python3
"""Caulk layout screenshot (default: Top preset, looking down -Z).

Usage: zed_shot.py DOC.caulk.json SLICE_Z OUT.jpg [SELECT_ENTITY_ID]
       zed_shot.py DOC.caulk.json off OUT.jpg --preset side \
           --slice-axis x --slice-coord 0

Serves the document with caulk-host, drives the web UI with
Playwright Firefox (headed; wrap in xvfb-run when no DISPLAY --
headless Firefox never brings WebGL up here), sets the Z slice
below the ceiling, snaps the view preset, and screenshots the page.
--preset side/front changes the 3D preset; --slice-axis/--slice-coord
additionally open the 2D Slice tab at that cross-section (the 3D
slice plane only clips Z, so a profile section needs the 2D tab).
SLICE_Z may be "off" to leave the Z slice disabled.
Entity markers are hover-only in Caulk, so the ambient shot shows
geometry, trigger volumes, and the scene-graph classname census;
SELECT_ENTITY_ID adds one entity's x-ray marker and label.
Output is JPG (quality 80) for the docs/images 256KB budget.
Env: CAULK_HOST, CAULK_WEB override binary/web dir locations.
"""
import io
import os
import re
import subprocess
import sys
from pathlib import Path

from PIL import Image
from playwright.sync_api import sync_playwright

WIDTH, HEIGHT = 1280, 800


def main():
    args = sys.argv[1:]
    preset, slice_axis, slice_coord = "top", None, None
    positional = []
    i = 0
    while i < len(args):
        if args[i] == "--preset":
            preset = args[i + 1]; i += 2
        elif args[i] == "--slice-axis":
            slice_axis = args[i + 1]; i += 2
        elif args[i] == "--slice-coord":
            slice_coord = float(args[i + 1]); i += 2
        else:
            positional.append(args[i]); i += 1
    doc, out = positional[0], Path(positional[2])
    slice_z = None if positional[1] == "off" else float(positional[1])
    select_id = positional[3] if len(positional) > 3 else None
    home = Path.home()
    host_bin = os.environ.get(
        "CAULK_HOST", str(home / "workspace/caulk/target/debug/caulk-host"))
    web_dir = os.environ.get(
        "CAULK_WEB", str(home / "workspace/caulk/web"))
    host = subprocess.Popen(
        [host_bin, "--doc", doc, "--bind", "127.0.0.1:0",
         "--web-dir", web_dir],
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        text=True, bufsize=1)
    try:
        line = host.stdout.readline()
        m = re.search(r"http://([\d.]+:\d+)", line)
        if not m:
            raise RuntimeError(f"caulk-host did not announce a URL: {line}")
        with sync_playwright() as p:
            browser = p.firefox.launch(headless=False)
            page = browser.new_page(
                viewport={"width": WIDTH, "height": HEIGHT})
            errors = []
            page.on("pageerror", lambda e: errors.append(str(e)))
            page.goto(f"http://{m.group(1)}/")
            page.wait_for_function(
                "() => window.__caulkReview && "
                "document.getElementById('doc-title')"
                ".textContent !== 'loading...'")
            page.wait_for_timeout(800)
            page.evaluate(
                """([z, sel, preset]) => {
                    window.__caulkReview.setSliceHeight(z);
                    window.__caulkReview.setViewPreset(preset);
                    if (sel) window.__caulkReview.select('entity', sel);
                }""", [slice_z, select_id, preset])
            if slice_axis is not None:
                page.evaluate(
                    """([axis, coord]) => {
                        [...document.querySelectorAll('button')]
                            .find(b => b.textContent.includes('2D Slice'))
                            ?.click();
                        const ax = document.getElementById('slice-axis');
                        ax.value = axis;
                        ax.dispatchEvent(new Event('change'));
                        const co = document.getElementById('slice-coord');
                        co.min = Math.min(co.min, coord);
                        co.max = Math.max(co.max, coord);
                        co.value = coord;
                        co.dispatchEvent(new Event('input'));
                        co.dispatchEvent(new Event('change'));
                    }""", [slice_axis, slice_coord])
                page.wait_for_timeout(1200)
            page.wait_for_timeout(500)
            png = page.screenshot()
            browser.close()
        if errors:
            raise RuntimeError(f"page errors: {errors}")
        img = Image.open(io.BytesIO(png)).convert("RGB")
        out.parent.mkdir(parents=True, exist_ok=True)
        img.save(out, "JPEG", quality=80)
        print(f"wrote {out} ({out.stat().st_size} bytes)")
    finally:
        host.terminate()
        try:
            host.wait(timeout=5)
        except subprocess.TimeoutExpired:
            host.kill()


if __name__ == "__main__":
    main()
