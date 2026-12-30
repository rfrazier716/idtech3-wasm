"""Golden pictures: recorded from the reference engine build,
compared with the candidate. Both run the same commands, frame
waits and keys, so a difference is the renderer's."""

from __future__ import annotations

import argparse
import json
import shutil
import tempfile
from contextlib import contextmanager
from pathlib import Path

from . import pictures
from .browser import serve

ROOT = Path(__file__).resolve().parents[3]
SIZE = (640, 480)
# Settle time of a menu screen, real milliseconds.
BOOT_MS, KEY_MS, SETTLE_MS = 20000, 700, 2500

# Renderer features off, as the reference comparisons run, and
# no console notices over the picture.
COMMON = ("+set sv_pure 0", "+set con_notifytime 0", "+set r_postProcess 0",
          "+set r_hdr 0", "+set r_normalMapping 0",
          "+set r_specularMapping 0", "+set r_deluxeMapping 0",
          "+set r_shadows 0", "+set fixedtime 50",
          "+set harness_seed 1337")


def _engine_args(timeout):
    return argparse.Namespace(browser="firefox", full=False, timeout=timeout,
                              viewport=SIZE, context_options={},
                              # The C build prints "ERROR: couldn't open
                              # crashlog.txt" on every start.
                              fatal_markers=("CONTEXT_LOST",))


def _pack(args, game, goldens):
    if goldens.map is None:
        return []
    map_dir = Path(args.map_dir) if args.map_dir else game.map_dir
    pk3 = map_dir / goldens.map / f"{goldens.map}.pk3"
    if not pk3.exists():
        raise FileNotFoundError(f"map not built: {pk3}")
    return [(pk3.name, "baseoa", str(pk3))]


@contextmanager
def _reference(path: Path):
    """The reference build beside this checkout's packs."""
    with tempfile.TemporaryDirectory() as work:
        work = Path(work)
        for item in path.glob("ioquake3*"):
            shutil.copy(item, work / item.name)
        (work / "baseoa").symlink_to(ROOT / "dist" / "baseoa")
        yield work


def _capture_world(dist: Path, game, goldens, args) -> dict[str, bytes]:
    import smoke
    size = ("+set r_mode -1", f"+set r_customwidth {SIZE[0]}",
            f"+set r_customheight {SIZE[1]}")
    startup = [*COMMON, *size, *goldens.startup]
    packs = _pack(args, game, goldens)
    steps = []  # (kind, value)
    for view in goldens.views:
        steps += [*view.steps, ("shot", view.name)]

    # One script for both engines, so both take each picture on
    # the same game frame. A script, because the engine drops
    # startup commands past 32.
    lines = [f"devmap {goldens.map}", "wait 200"]
    for kind, value in steps:
        if kind == "cmd":
            lines.append(value)
        elif kind == "wait":
            lines.append(f"wait {value}")
        else:
            lines += [f"screenshotJPEG {value}", "wait 20"]
    with tempfile.TemporaryDirectory() as work:
        script = Path(work) / "golden.cfg"
        script.write_text("\n".join(lines) + "\n")
        _, shots = smoke.run_engine(
            _engine_args(args.timeout), [*startup, "+exec golden.cfg"], dist,
            extra_files=[*packs, ("golden.cfg", "/baseoa", str(script))],
            stop_when=lambda _c, names: len(names) >= len(goldens.views))
    return {Path(n).stem: b for n, b in shots.items()}


MENU_SIZE = ("+set r_fullscreen 0", "+set con_notifytime 0",
             "+set r_mode -1", f"+set r_customwidth {SIZE[0]}",
             f"+set r_customheight {SIZE[1]}")


def _capture_menu(dist: Path, game, goldens, args) -> dict[str, bytes]:
    """A fresh engine per view: boot, press the keys, look."""
    import smoke

    packs = _pack(args, game, goldens)
    startup = ["+set sv_pure 0", *MENU_SIZE, *goldens.startup]
    taken: dict[str, bytes] = {}

    for view in goldens.views:
        if not smoke.is_raw_dist(dist):
            taken[view.name] = _reference_menu(dist, args, goldens, view,
                                               startup, packs)
            continue

        def drive(manual, view=view):
            if goldens.map:
                manual.exec(f"devmap {goldens.map}")
                manual.step_until(lambda p, _: p["state"] == "active"
                                  and p["snap"]["valid"], 1200)
            manual.step(100)
            for key in view.keys:
                manual.press(key)
                manual.step(10)
            manual.step(40)
            taken[view.name] = manual.page.locator("canvas").screenshot()

        console, _ = smoke.run_engine(_engine_args(args.timeout), startup,
                                      dist, drive=drive, extra_files=packs)
        for line in console:
            if line.startswith("DRIVE FAILED"):
                raise RuntimeError(line)
    return taken


def _reference_menu(dist, args, goldens, view, startup, packs) -> bytes:
    """The Emscripten page runs in real time: wait, then press."""
    from urllib.parse import quote

    from playwright.sync_api import sync_playwright
    import smoke

    if goldens.map:
        startup = [*startup, f"+devmap {goldens.map}"]
    files = [{"src": "baseoa/harness.pk3", "dst": "/baseoa"}]
    files += [{"src": src, "dst": dst} for src, dst, _ in packs]
    config = json.dumps({"baseoa": {"files": files}})
    server = serve(dist)
    try:
        with sync_playwright() as p:
            browser = smoke._launch_browser(p, _engine_args(args.timeout))
            page = browser.new_page(
                viewport={"width": SIZE[0], "height": SIZE[1]})
            # The page goes full screen on a key press.
            page.add_init_script("Element.prototype.requestFullscreen ="
                                 " () => Promise.resolve();")
            page.route("**/ioquake3-config.json", lambda r: r.fulfill(
                content_type="application/json", body=config))
            for src, _, local in packs:
                page.route(f"**/{src}",
                           lambda r, _, local=local: r.fulfill(path=local))
            cmds = "%20".join(quote(c) for c in startup)
            page.goto(f"http://127.0.0.1:{server.server_address[1]}"
                      f"/ioquake3.html?com_basegame=baseoa&args={cmds}")
            page.wait_for_timeout(BOOT_MS)
            canvas = page.locator("canvas").first
            canvas.focus()
            for key in view.keys:
                page.keyboard.press(key)
                page.wait_for_timeout(KEY_MS)
            page.wait_for_timeout(SETTLE_MS)
            shot = canvas.screenshot()
            browser.close()
    finally:
        server.shutdown()
    return shot


def _capture(dist, game, goldens, args):
    capture = _capture_world if goldens.kind == "world" else _capture_menu
    return capture(Path(dist), game, goldens, args)


def path_of(game, goldens, view) -> Path:
    return game.golden_dir / f"{goldens.name}-{view.name}.jpg"


def record(game, goldens, args):
    with _reference(Path(args.reference)) as dist:
        shots = _capture(dist, game, goldens, args)
    game.golden_dir.mkdir(parents=True, exist_ok=True)
    for view in goldens.views:
        out = path_of(game, goldens, view)
        shot = shots[view.name]
        if shot.startswith(b"\xff\xd8"):
            out.write_bytes(shot)  # the engine's JPEG, encoded once
        else:
            pictures.load(shot).save(out, "JPEG", quality=85)
        print(f"  wrote {out.relative_to(ROOT)} ({out.stat().st_size} bytes)")


def verify(game, goldens, args, out: Path) -> list[dict]:
    shots = _capture(args.dist, game, goldens, args)
    results = []
    for view in goldens.views:
        golden = path_of(game, goldens, view)
        if not golden.exists() or view.name not in shots:
            results.append({"check": view.name, "ok": False,
                            "detail": "no golden or no capture"})
            print(f"  {view.name}: FAIL no golden or no capture")
            continue
        want = pictures.load(golden.read_bytes())
        got = pictures.load(shots[view.name])
        for box in view.masked:
            for image in (want, got):
                w, h = image.size
                image.paste((0, 0, 0), (int(box[0] * w), int(box[1] * h),
                                        int(box[2] * w), int(box[3] * h)))
        got.save(out / f"{view.name}-actual.png")
        parts = (("", (0, 0, 1, 1), view.tolerance), *view.regions)
        for part, box, tolerance in parts:
            def crop(image):
                w, h = image.size
                return image.crop((int(box[0] * w), int(box[1] * h),
                                   int(box[2] * w), int(box[3] * h)))
            differs = pictures.changed(crop(want), crop(got))
            ok = differs <= tolerance
            what = " ".join(filter(None, (view.name, part)))
            results.append({"check": what, "ok": ok,
                            "detail": f"{differs:.4f} of {tolerance}"})
            print(f"  {what}: {'pass' if ok else 'FAIL'} "
                  f"{differs:.4f} (limit {tolerance})")
            if not ok:
                want.save(out / f"{view.name}-golden.png")
                pictures.difference(want, got).save(
                    out / f"{view.name}-difference.png")
    (out / "results.json").write_text(json.dumps(results, indent=1))
    return results
