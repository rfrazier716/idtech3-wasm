# spike-worker-opfs

Throwaway spike for #168 slice 0; slice 3 replaces or deletes it. It checks
four things in a dedicated worker:

- A WebGL2 context on a transferred OffscreenCanvas renders a fixed frame,
  and `readPixels` returns the expected colours.
- An OPFS `FileSystemSyncAccessHandle` writes known bytes, and synchronous
  range reads into a `WebAssembly.Memory` view return the expected contents.
- A Playwright screenshot of the canvas shows the rendered frame (compositor
  presentation).
- The worker has `requestAnimationFrame`. If not, the report names the
  timer fallback.

Run (needs the repo venv or any Python with `playwright` and `Pillow`):

    python3 tools/spike-worker-opfs/run.py --browser firefox
    CHROME_HEADLESS_SHELL=/path/to/chrome-headless-shell \
      python3 tools/spike-worker-opfs/run.py --browser chromium

Browser flags are copied from `harness/smoke.py` `_launch_browser`. The page is
served by a plain static server with no COOP/COEP headers. The report is JSON
on stdout, and the screenshot goes to `harness/out/spike-worker-opfs/`.
