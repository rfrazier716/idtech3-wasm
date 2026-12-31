"""Golden pictures: recorded from the reference engine build,
compared with the candidate. Both run the same commands, frame
waits and keys, so a difference is the renderer's."""

from __future__ import annotations

import io
import json
import tempfile
from pathlib import Path

from . import engine, pictures, reference

SIZE = (640, 480)
VIEWPORT = {"width": SIZE[0], "height": SIZE[1]}
RESOLUTION = ("+set r_mode -1", f"+set r_customwidth {SIZE[0]}",
              f"+set r_customheight {SIZE[1]}")

# Renderer features off, as the reference comparisons run, and
# no console notices over the picture.
COMMON = ("+set sv_pure 0", "+set con_notifytime 0", "+set r_postProcess 0",
          "+set r_hdr 0", "+set r_normalMapping 0",
          "+set r_specularMapping 0", "+set r_deluxeMapping 0",
          "+set r_shadows 0", "+set fixedtime 50",
          "+set harness_seed 1337")


def _maps(game, goldens) -> list[tuple[str, Path]]:
    if goldens.map is None:
        return []
    pk3 = game.paths["maps"] / goldens.map / f"{goldens.map}.pk3"
    if not pk3.exists():
        raise FileNotFoundError(f"map not built: {pk3}")
    return [(pk3.name, pk3)]


def _capture_world(dist: Path, game, goldens, args, video_dir=None) -> dict[str, bytes]:
    startup = [*COMMON, *RESOLUTION, *goldens.startup]
    # One script for both engines, so both take each picture on
    # the same game frame. A script, because the engine drops
    # startup commands past 32.
    lines = [f"devmap {goldens.map}", "wait 200"]
    for view in goldens.views:
        for kind, value in view.steps:
            lines.append(value if kind == "cmd" else f"wait {value}")
        lines += [f"screenshotJPEG {view.name}", "wait 20"]
    count = len(goldens.views)
    with tempfile.TemporaryDirectory() as work:
        script = Path(work) / "golden.cfg"
        script.write_text("\n".join(lines) + "\n")
        startup.append("+exec golden.cfg")
        extra = [*_maps(game, goldens), ("golden.cfg", script)]
        if engine.is_raw(dist):
            _, shots = engine.run(
                dist, game.data, startup, extra=extra, viewport=VIEWPORT,
                timeout=args.timeout, video_dir=video_dir,
                stop_when=lambda names: len(names) >= count)
        else:
            shots = reference.screenshots(dist, game.data, startup, extra,
                                          VIEWPORT, count, args.timeout)
    return {Path(n).stem: b for n, b in shots.items()}


MENU_SIZE = ("+set r_fullscreen 0", "+set con_notifytime 0", *RESOLUTION)


def _capture_menu(dist: Path, game, goldens, args, video_dir=None) -> dict[str, bytes]:
    """A fresh engine per view: boot, press the keys, look."""
    extra = _maps(game, goldens)
    startup = ["+set sv_pure 0", *MENU_SIZE, *goldens.startup]
    taken: dict[str, bytes] = {}
    for view in goldens.views:
        if not engine.is_raw(dist):
            devmap = [f"+devmap {goldens.map}"] if goldens.map else []
            taken[view.name] = reference.menu(
                dist, game.data, startup + devmap, extra, VIEWPORT, view.keys)
            continue

        def drive(manual, view=view):
            if goldens.map:
                manual.exec(f"devmap {goldens.map}")
                manual.step_until(lambda p: p["state"] == "active"
                                  and p["snap"]["valid"], 1200)
            manual.step(100)
            for key in view.keys:
                manual.press(key)
                manual.step(10)
            manual.step(40)
            taken[view.name] = manual.page.locator("canvas").screenshot()

        view_video = None
        if video_dir is not None:
            view_video = Path(video_dir) / view.name
        console, _ = engine.run(dist, game.data, startup, extra=extra,
                                viewport=VIEWPORT, drive=drive,
                                timeout=args.timeout,
                                video_dir=view_video)
        for line in console:
            if line.startswith("DRIVE FAILED"):
                raise RuntimeError(line)
    return taken


def _capture(dist, game, goldens, args, video_dir=None):
    capture = _capture_world if goldens.kind == "world" else _capture_menu
    return capture(Path(dist), game, goldens, args, video_dir)


def path_of(game, goldens, view) -> Path:
    return game.paths["goldens"] / f"{goldens.name}-{view.name}.jpg"


def _stored(shot: bytes) -> bytes:
    """A shot as a golden file holds it. The engine's JPEGs stay
    as they are; a browser's PNG is encoded."""
    if shot.startswith(b"\xff\xd8"):
        return shot
    out = io.BytesIO()
    pictures.load(shot).save(out, "JPEG", quality=85)
    return out.getvalue()


def _store(game, goldens, shots):
    game.paths["goldens"].mkdir(parents=True, exist_ok=True)
    for view in goldens.views:
        out = path_of(game, goldens, view)
        out.write_bytes(_stored(shots[view.name]))
        print(f"  wrote {out} ({out.stat().st_size} bytes)")


def record(game, goldens, args):
    """Store what the reference build draws."""
    packs = game.paths["product"] / game.data["base_dir"]
    with reference.beside(game.paths["reference"], packs) as dist:
        _store(game, goldens, _capture(dist, game, goldens, args))


def update(game, goldens, args):
    """Store what the build under test draws, for a game with no
    reference build or a change meant to look different."""
    _store(game, goldens,
           _capture(game.paths["debug"], game, goldens, args))


def verify(game, goldens, args, out: Path, video_dir=None) -> list[dict]:
    shots = _capture(game.paths["debug"], game, goldens, args, video_dir)
    results = []
    for view in goldens.views:
        golden = path_of(game, goldens, view)
        if not golden.exists() or view.name not in shots:
            results.append({"check": view.name, "ok": False,
                            "detail": "no golden or no capture"})
            print(f"  {view.name}: FAIL no golden or no capture")
            continue
        want = pictures.load(golden.read_bytes())
        # Encoded as the golden was, or the codec's noise counts
        # as a difference.
        got = pictures.load(_stored(shots[view.name]))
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
