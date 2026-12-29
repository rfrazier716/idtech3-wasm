#!/usr/bin/env python3
"""Caulk zed-view (Top preset, looking down -Z) layout screenshot.

Usage: zed_shot.py DOC.caulk.json SLICE_Z OUT.jpg [SELECT_ENTITY_ID]

Serves the document with caulk-host, drives the web UI with
Playwright Firefox (headed; wrap in xvfb-run when no DISPLAY --
headless Firefox never brings WebGL up here), sets the Z slice
below the ceiling, snaps the Top preset, and screenshots the page.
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
    doc, slice_z, out = sys.argv[1], float(sys.argv[2]), Path(sys.argv[3])
    select_id = sys.argv[4] if len(sys.argv) > 4 else None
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
                """([z, sel]) => {
                    window.__caulkReview.setSliceHeight(z);
                    window.__caulkReview.setViewPreset('top');
                    if (sel) window.__caulkReview.select('entity', sel);
                }""", [slice_z, select_id])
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
