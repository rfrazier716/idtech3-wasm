"""Run a game's scenarios, each on a fresh page."""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
import time
import zipfile
from pathlib import Path

from . import demo, engine
from . import goldens as golden
from .browser import run_shipped
from .game import Game, load_game
from .session import Failed, Player
from .ui import Ui

HEAP_LIMIT_MB = 1024


class Run:
    """What a scenario gets: the player, the game binding and its
    screens, and somewhere to report."""

    def __init__(self, game: Game, player=None):
        self.game = game
        self.player = player
        self.t0 = time.monotonic()
        self.results: list[dict] = []
        self._ui = None

    @property
    def ui(self) -> Ui:
        if self._ui is None:
            packs = self.game.paths["product"] / self.game.data["base_dir"]
            self._ui = Ui(self.game.data, packs)
        return self._ui

    def check(self, what: str, ok: bool, detail: str = ""):
        self.results.append({"check": what, "ok": bool(ok),
                             "detail": detail,
                             "t": round(time.monotonic() - self.t0, 2)})
        print(f"  {what}: {'pass' if ok else 'FAIL'} {detail}")


def fresh(path: Path) -> Path:
    shutil.rmtree(path, ignore_errors=True)
    path.mkdir(parents=True)
    return path


def run_scenario(game, scenario, args) -> list[dict]:
    out = fresh(game.paths["out"] / f"{game.name}-{scenario.name}")
    if scenario.build == "shipped":
        results = []
        for viewport in scenario.viewports:
            where = out if len(scenario.viewports) == 1 else \
                fresh(out / "{}x{}@{}".format(*viewport))
            run = Run(game)
            video = None
            if getattr(args, "video", None):
                video = Path(args.video) / f"{game.name}-{scenario.name}"
                if len(scenario.viewports) > 1:
                    video = video / "{}x{}@{}".format(*viewport)
            run_shipped(scenario, viewport, where, game.paths["product"],
                        run, video_dir=video)
            results += run.results
        (out / "results.json").write_text(json.dumps(results, indent=1))
        return results
    return run_debug(game, scenario, args, out)


def _dumper(game) -> Path:
    given = game.paths.get("demo_dump")
    return given or demo.build(game.paths["engine"])


def stock_map(game, name: str) -> bool:
    """Whether one of the game's own packs in the debug build
    holds the map."""
    base = game.paths["debug"] / game.data["base_dir"]
    for pack in game.data["packs"]:
        if (base / pack).is_file():
            with zipfile.ZipFile(base / pack) as z:
                if f"maps/{name}.bsp" in z.namelist():
                    return True
    return False


def run_debug(game, scenario, args, out: Path) -> list[dict]:
    packs = []
    for name in (scenario.map, *scenario.also):
        pk3 = game.paths["maps"] / name / f"{name}.pk3"
        if pk3.exists():
            packs.append(pk3)
        elif not stock_map(game, name):
            return [{"check": "map built", "ok": False, "detail": str(pk3)}]
    results: list[dict] = []
    dumper = _dumper(game)

    def drive(manual):
        player = Player(manual, out, game.keys, dumper)
        run = Run(game, player)
        errors: list[str] = []
        manual.page.on("pageerror", lambda e: errors.append(str(e)[:300]))
        try:
            player.console(f"{scenario.command} {scenario.map}")
            player.wait_until(
                lambda: player.live()["state"] == "active"
                and player.live()["snap"]["valid"], 1200)
            player.wait(60)  # spawn and settle
            scenario.run(run)
            heap = player.live()["heap_bytes"] / 2**20
            if heap > HEAP_LIMIT_MB:
                run.check(f"heap under {HEAP_LIMIT_MB} MB", False,
                          f"{heap:.0f} MB")
        except Failed as exc:
            run.check("scenario ran to its end", False, str(exc))
        if errors:
            run.check("no page errors", False, errors[0])
        results.extend(run.results)

    startup = ["+set fixedtime 50", f"+set harness_seed {args.seed}",
               *game.startup, *scenario.startup]
    video = None
    if getattr(args, "video", None):
        video = Path(args.video) / f"{game.name}-{scenario.name}"
    console, _ = engine.run(
        game.paths["debug"], game.data, startup, full=True,
        viewport={"width": 800, "height": 600}, drive=drive,
        timeout=args.timeout, extra=[(p.name, p) for p in packs],
        video_dir=video)
    (out / "console.log").write_text("\n".join(console))
    for line in console:
        if line.startswith("DRIVE FAILED"):
            results.append({"check": "driver ran", "ok": False, "detail": line})
    (out / "results.json").write_text(json.dumps(results, indent=1))
    return results


PATHS = {
    "engine": "engine checkout, for builds and tools not given below",
    "debug": "the debug build", "product": "the shipped build",
    "reference": "the build goldens are recorded from",
    "demo_dump": "the demo decoder binary", "maps": "the baked test maps",
    "out": "where results go",
}


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(prog="idt3-e2e")
    ap.add_argument("game", help="a game.json, or the directory holding it")
    ap.add_argument("scenario", nargs="*", help="default: all of them")
    store = ap.add_mutually_exclusive_group()
    store.add_argument("--record-goldens", action="store_true",
                       help="store goldens drawn by the reference build")
    store.add_argument("--update-goldens", action="store_true",
                       help="store goldens drawn by the build under test;"
                       " look at them before committing")
    for key, text in PATHS.items():
        ap.add_argument(f"--{key.replace('_', '-')}", help=text)
    ap.add_argument("--seed", type=int, default=1337)
    ap.add_argument("--video", metavar="DIR",
                    help="record each scenario to a webm under DIR, "
                         "one subdirectory per scenario")
    ap.add_argument("--timeout", type=int, default=600)
    args = ap.parse_args(argv)
    argv = sys.argv[1:] if argv is None else argv

    if not os.environ.get("IDT3_XVFB") and shutil.which("xvfb-run"):
        return subprocess.call(
            ["xvfb-run", "-a", "-s", "-screen 0 1920x1080x24",
             sys.executable, "-m", "idt3e2e", *argv],
            env={**os.environ, "IDT3_XVFB": "1"})

    game = load_game(args.game, **{k: getattr(args, k) for k in PATHS})
    if args.record_goldens or args.update_goldens:
        store = golden.record if args.record_goldens else golden.update
        unknown = set(args.scenario) - set(game.goldens)
        if unknown:
            ap.error(f"not golden sets: {', '.join(sorted(unknown))}")
        for name in args.scenario or sorted(game.goldens):
            print(f"=== store {game.name} {name} ===")
            store(game, game.goldens[name], args)
        return 0
    names = args.scenario or sorted([*game.scenarios, *game.goldens])
    ok = bool(names)
    for name in names:
        print(f"=== {game.name} {name} ===")
        if name in game.goldens:
            out = fresh(game.paths["out"] / f"{game.name}-{name}")
            video = None
            if args.video:
                video = Path(args.video) / f"{game.name}-{name}"
            results = golden.verify(game, game.goldens[name], args, out,
                                    video_dir=video)
        else:
            results = run_scenario(game, game.scenarios[name], args)
        for r in results:
            if not r["ok"] and r["check"] in ("map built", "driver ran"):
                print(f"  {r['check']}: FAIL {r['detail']}")
        ok &= bool(results) and all(r["ok"] for r in results)
    print("E2E:", "pass" if ok else "FAIL")
    return 0 if ok else 1
