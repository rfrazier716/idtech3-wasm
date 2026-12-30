"""The reference build: the frozen all-C engine in its Emscripten
page. Only goldens use it, and only to record. It runs in real
time and has no step hook."""

from __future__ import annotations

import base64
import json
import shutil
import tempfile
import time
import urllib.parse
from contextlib import contextmanager
from pathlib import Path

from .engine import launch_browser, serve

# Screenshots the engine wrote to its in-memory filesystem.
SHOTS_JS = """async () => {
  if (!window.__q3ready) return {};  // still loading
  const m = await window.__q3ready;
  const out = {};
  const walk = (d, depth) => {
    let es; try { es = m.FS.readdir(d); } catch (e) { return; }
    for (const e of es) {
      if (e === '.' || e === '..') continue;
      const p = (d === '/' ? '' : d) + '/' + e;
      let mode; try { mode = m.FS.stat(p).mode; } catch (e) { continue; }
      if (m.FS.isDir(mode)) {
        if (depth < 9) walk(p, depth + 1);
      } else if (/screenshots\\/.*\\.jpg$/i.test(p)) {
        const data = m.FS.readFile(p);
        let s = '';
        for (let i = 0; i < data.length; i += 8192)
          s += String.fromCharCode.apply(null, data.subarray(i, i + 8192));
        out[e] = btoa(s);
      }
    }
  };
  walk('/', 0);
  return out;
}"""
BOOT_MS, KEY_MS, SETTLE_MS = 20000, 700, 2500


@contextmanager
def beside(build: Path, packs: Path):
    """The reference build next to a set of base packs."""
    if not (build / "ioquake3.html").is_file():
        raise FileNotFoundError(f"no reference build in {build}; give one"
                                " with --reference")
    with tempfile.TemporaryDirectory(prefix="idt3-ref-") as work:
        work = Path(work)
        for item in build.glob("ioquake3*"):
            shutil.copy(item, work / item.name)
        (work / packs.name).symlink_to(packs)
        yield work


@contextmanager
def _page(dist, data: dict, startup, extra, viewport):
    from playwright.sync_api import sync_playwright

    base = data["base_dir"]
    files = [{"src": f"{base}/{data['small_pack']}", "dst": f"/{base}"}]
    files += [{"src": name, "dst": f"/{base}"} for name, _ in extra]
    config = json.dumps({base: {"files": files}})
    with serve(dist) as url, sync_playwright() as p:
        browser = launch_browser(p)
        page = browser.new_page(viewport=viewport)
        # The page goes full screen on a key press, and its
        # loader has to be caught to read the filesystem.
        page.add_init_script("Element.prototype.requestFullscreen ="
                             " () => Promise.resolve();")

        def shell(route):
            answer = route.fetch()
            route.fulfill(response=answer, body=answer.text().replace(
                "ioquake3({", "window.__q3ready = ioquake3({"))

        page.route("**/ioquake3.html*", shell)
        page.route("**/ioquake3-config.json", lambda r: r.fulfill(
            content_type="application/json", body=config))
        for name, file in extra:
            page.route(f"**/{name}",
                       lambda r, _, file=file: r.fulfill(path=file))
        args = "%20".join(urllib.parse.quote(c) for c in startup)
        page.goto(f"{url}/ioquake3.html?com_basegame={base}&args={args}")
        yield page
        browser.close()


def screenshots(dist, data, startup, extra, viewport, count: int,
                timeout: int) -> dict[str, bytes]:
    """Run startup commands until they have written `count` JPEGs."""
    with _page(dist, data, startup, extra, viewport) as page:
        deadline = time.time() + timeout
        shots = {}
        while len(shots) < count and time.time() < deadline:
            page.wait_for_timeout(1000)
            shots = page.evaluate(SHOTS_JS)
        return {n: base64.b64decode(d) for n, d in shots.items()}


def menu(dist, data, startup, extra, viewport, keys) -> bytes:
    """Boot, press the keys, return the canvas."""
    with _page(dist, data, startup, extra, viewport) as page:
        page.wait_for_timeout(BOOT_MS)
        canvas = page.locator("canvas").first
        canvas.focus()
        for key in keys:
            page.keyboard.press(key)
            page.wait_for_timeout(KEY_MS)
        page.wait_for_timeout(SETTLE_MS)
        return canvas.screenshot()
