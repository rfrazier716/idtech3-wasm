"""What a game plugin gives the framework."""

from __future__ import annotations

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


@dataclass
class Game:
    """A plugin module under games/ exposes one of these as GAME."""
    name: str
    map_dir: Path  # holds <map>/<map>.pk3
    # Engine cvars every scenario of this game starts with.
    startup: tuple = ()
    # The keys a player of this game moves with.
    keys: dict = field(default_factory=lambda: {
        "forward": "w", "back": "s", "left": "a", "right": "d"})
    scenarios: dict = field(default_factory=dict)
    goldens: dict = field(default_factory=dict)
    golden_dir: Path | None = None

    def scenario(self, name: str, map: str | None = None, **options):
        def register(run):
            self.scenarios[name] = Scenario(name, map, run, **options)
            return run
        return register
