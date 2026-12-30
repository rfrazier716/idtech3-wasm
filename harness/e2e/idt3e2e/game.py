"""A game binding: game.json plus its scenario files.

Everything that knows a particular game is data in game.json.
Paths in it are relative to the file."""

from __future__ import annotations

import importlib.util
import json
from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable


@dataclass(frozen=True)
class Scenario:
    name: str
    map: str | None
    run: Callable
    startup: tuple = ()  # after the game's own startup commands
    command: str = "map"  # "devmap" allows cheat commands
    also: tuple = ()  # further maps to have loaded
    # "debug" drives the debug build on fixed frames and records
    # demos; "shipped" is the product as a player gets it.
    build: str = "debug"
    viewports: tuple = ((800, 600, 1),)


@dataclass(frozen=True)
class View:
    """One golden picture: how to get there, and how far the
    candidate may differ (fraction of pixels)."""
    name: str
    tolerance: float
    # World views: ("cmd", line), ("wait", frames) run in order
    # before the capture. Menu views: keys pressed after boot.
    steps: tuple = ()
    keys: tuple = ()
    # Further (name, box, tolerance) parts, box in 0..1.
    regions: tuple = ()
    # Boxes left out of the comparison: what moves with wall time.
    masked: tuple = ()


@dataclass(frozen=True)
class Goldens:
    """A set of views captured from one running engine."""
    name: str
    kind: str  # "world" or "menu"
    views: tuple
    map: str | None = None
    startup: tuple = ()


# Filled by @scenario while load_game imports a game's files.
_REGISTRY: list[Scenario] = []


def scenario(name: str, map: str | None = None, **options):
    """Register a scenario function of the game being loaded."""
    def register(run):
        _REGISTRY.append(Scenario(name, map, run, **options))
        return run
    return register


@dataclass
class Game:
    name: str
    root: Path  # the directory of game.json
    data: dict
    scenarios: dict = field(default_factory=dict)
    goldens: dict = field(default_factory=dict)
    paths: dict = field(default_factory=dict)

    @property
    def startup(self) -> tuple:
        return tuple(self.data.get("startup", ()))

    @property
    def keys(self) -> dict:
        return self.data.get("keys", {"forward": "w", "back": "s",
                                      "left": "a", "right": "d"})

    @property
    def numbers(self) -> dict:
        """The game's own numbers: numbers["weapon"]["rocket"]."""
        return self.data["numbers"]

    def happened(self, timeline) -> list[tuple[int, str]]:
        """The player's events this game names, in order. An
        event whose parameter indexes a list (a pickup, the item
        list) reads "pickup weapon_shotgun"."""
        events, lost = timeline.player_events()
        if lost:
            raise AssertionError(
                f"{lost} player events lost between snapshots")
        table = self.data["events"]
        out = []
        for e in events:
            entry = table["names"].get(str(e.code & ~table["mask"]))
            if entry is None:
                continue
            if isinstance(entry, dict):
                values = self.data[entry["parm"]]
                what = values[e.parm] if 0 <= e.parm < len(values) else None
                entry = f"{entry['name']} {what or e.parm}"
            out.append((e.time, entry))
        return out

    def names(self, timeline) -> list[str]:
        return [name for _, name in self.happened(timeline)]


def _goldens(data: dict) -> dict:
    def view(v: dict) -> View:
        return View(
            v["name"], v["tolerance"],
            steps=tuple(tuple(s) for s in v.get("steps", ())),
            keys=tuple(v.get("keys", ())),
            regions=tuple((r[0], tuple(r[1]), r[2])
                          for r in v.get("regions", ())),
            masked=tuple(tuple(box) for box in v.get("masked", ())))

    return {name: Goldens(name, g["kind"],
                          tuple(view(v) for v in g["views"]),
                          map=g.get("map"),
                          startup=tuple(g.get("startup", ())))
            for name, g in data.get("goldens", {}).items()}


def _paths(root: Path, data: dict, overrides: dict) -> dict:
    """Where this game's run finds things. `engine` names an
    engine checkout and supplies the builds and tools; any of them
    can be given on its own instead."""
    given = {**data.get("paths", {}),
             **{k: v for k, v in overrides.items() if v}}

    def resolve(value, base=root):
        return (base / Path(value).expanduser()).resolve()

    paths = {}
    if "engine" in given:
        engine = resolve(given["engine"])
        paths = {"engine": engine,
                 "debug": engine / "dist-debug",
                 "product": engine / "dist",
                 "reference": engine / "loop/.gate-cache/reference-dist"}
    defaults = {"maps": "maps", "scenarios": "scenarios",
                "goldens": "goldens", "out": "e2e-out"}
    for key, value in {**defaults, **given}.items():
        # Command-line paths are relative to the caller.
        base = Path.cwd() if overrides.get(key) else root
        paths[key] = resolve(value, base)
    return paths


def load_game(where: Path, **overrides) -> Game:
    """Load game.json (or the directory holding it)."""
    where = Path(where).resolve()
    file = where / "game.json" if where.is_dir() else where
    data = json.loads(file.read_text())
    game = Game(data["name"], file.parent, data, goldens=_goldens(data))
    game.paths = _paths(file.parent, data, overrides)
    _REGISTRY.clear()
    for source in sorted(game.paths["scenarios"].glob("*.py")):
        spec = importlib.util.spec_from_file_location(
            f"idt3e2e_game_{game.name}_{source.stem}", source)
        spec.loader.exec_module(importlib.util.module_from_spec(spec))
    game.scenarios = {s.name: s for s in _REGISTRY}
    return game
