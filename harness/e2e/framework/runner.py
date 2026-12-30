"""Run a game's scenarios, each on a fresh page."""

from __future__ import annotations

import argparse
import importlib
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

from . import goldens as golden
from .browser import run_shipped
from .session import Failed, Player

ROOT = Path(__file__).resolve().parents[3]
OUT = ROOT / "harness" / "out" / "e2e-framework"
sys.path.insert(0, str(ROOT / "harness"))


HEAP_LIMIT_MB = 1024


class Run:
    """What a scenario gets: the player and somewhere to report."""

    def __init__(self, player):
        self.player = player
        self.results: list[dict] = []

    def check(self, what: str, ok: bool, detail: str = ""):
        self.results.append({"check": what, "ok": bool(ok), "detail": detail})
        print(f"  {what}: {'pass' if ok else 'FAIL'} {detail}")


def fresh(path: Path) -> Path:
    shutil.rmtree(path, ignore_errors=True)
    path.mkdir(parents=True)
    return path


def run_scenario(game, scenario, args) -> list[dict]:
    out = Path(args.out) / f"{game.name}-{scenario.name}"
    if scenario.build == "shipped":
        results = []
        for viewport in scenario.viewports:
            where = out if len(scenario.viewports) == 1 else \
                out / "{}x{}@{}".format(*viewport)
            results += run_shipped(scenario, viewport, fresh(where),
                                   Path(args.product), Run)
        (out / "results.json").write_text(json.dumps(results, indent=1))
        return results
    return run_debug(game, scenario, args, fresh(out))


def run_debug(game, scenario, args, out: Path) -> list[dict]:
    import smoke

    map_dir = Path(args.map_dir) if args.map_dir else game.map_dir
    packs = [map_dir / name / f"{name}.pk3"
             for name in (scenario.map, *scenario.also)]
    for pk3 in packs:
        if not pk3.exists():
            return [{"check": "map built", "ok": False, "detail": str(pk3)}]
    results: list[dict] = []

    def drive(manual):
        run = Run(Player(manual, out, game.keys))
        errors: list[str] = []
        manual.page.on("pageerror", lambda e: errors.append(str(e)[:300]))
        try:
            run.player.console(f"{scenario.command} {scenario.map}")
            run.player.wait_until(
                lambda: run.player.live()["state"] == "active"
                and run.player.live()["snap"]["valid"], 1200)
            run.player.wait(60)  # spawn and settle
            scenario.run(run)
            heap = run.player.live()["heap_bytes"] / 2**20
            if heap > HEAP_LIMIT_MB:
                run.check(f"heap under {HEAP_LIMIT_MB} MB", False,
                          f"{heap:.0f} MB")
        except Failed as exc:
            run.check("scenario ran to its end", False, str(exc))
        if errors:
            run.check("no page errors", False, errors[0])
        results.extend(run.results)

    engine_args = argparse.Namespace(
        browser="firefox", full=True, timeout=args.timeout,
        viewport=(800, 600), context_options={})
    cmds = ["+set fixedtime 50", f"+set harness_seed {args.seed}",
            *game.startup, *scenario.startup]
    console, _ = smoke.run_engine(
        engine_args, cmds, Path(args.dist), drive=drive,
        extra_files=[(pk3.name, "baseoa", str(pk3)) for pk3 in packs])
    (out / "console.log").write_text("\n".join(console))
    for line in console:
        if line.startswith("DRIVE FAILED"):
            results.append({"check": "driver ran", "ok": False, "detail": line})
    (out / "results.json").write_text(json.dumps(results, indent=1))
    return results


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(prog="run.py")
    ap.add_argument("game", help="plugin under harness/e2e/games/")
    ap.add_argument("scenario", nargs="*", help="default: all of them")
    ap.add_argument("--dist", default=str(ROOT / "dist-debug"))
    ap.add_argument("--product", default=str(ROOT / "dist"),
                    help="the shipped build")
    ap.add_argument("--record-goldens", action="store_true",
                    help="capture the goldens from the reference build")
    ap.add_argument("--reference",
                    default=str(ROOT / "loop/.gate-cache/reference-dist"),
                    help="the frozen all-C build (loop/reference.json)")
    ap.add_argument("--map-dir", help="where the baked maps are")
    ap.add_argument("--out", default=str(OUT))
    ap.add_argument("--seed", type=int, default=1337)
    ap.add_argument("--timeout", type=int, default=600)
    args = ap.parse_args(argv)

    if (not os.environ.get("HARNESS_XVFB") and shutil.which("xvfb-run")):
        env = {**os.environ, "HARNESS_XVFB": "1"}
        return subprocess.call(
            ["xvfb-run", "-a", "-s", "-screen 0 1920x1080x24",
             sys.executable, sys.argv[0], *sys.argv[1:]], env=env)

    game = importlib.import_module(f"games.{args.game}").GAME
    if args.record_goldens:
        for name in args.scenario or sorted(game.goldens):
            print(f"=== record {game.name} {name} ===")
            golden.record(game, game.goldens[name], args)
        return 0
    names = args.scenario or sorted([*game.scenarios, *game.goldens])
    ok = bool(names)
    for name in names:
        print(f"=== {game.name} {name} ===")
        if name in game.goldens:
            results = golden.verify(game, game.goldens[name], args,
                                    fresh(Path(args.out) / f"{game.name}-{name}"))
        else:
            results = run_scenario(game, game.scenarios[name], args)
        for r in results:
            if not r["ok"] and r["check"] in ("map built", "driver ran"):
                print(f"  {r['check']}: FAIL {r['detail']}")
        ok &= bool(results) and all(r["ok"] for r in results)
    print("E2E:", "pass" if ok else "FAIL")
    return 0 if ok else 1
