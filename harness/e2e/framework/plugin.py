"""What a game plugin gives the framework."""

from __future__ import annotations

from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable


@dataclass(frozen=True)
class Scenario:
    name: str
    map: str
    run: Callable


@dataclass
class Game:
    """A plugin module under games/ exposes one of these as GAME."""
    name: str
    map_dir: Path  # holds <map>/<map>.pk3
    # Engine cvars every scenario of this game starts with.
    startup: tuple = ()
    scenarios: dict = field(default_factory=dict)

    def scenario(self, name: str, map: str):
        def register(run):
            self.scenarios[name] = Scenario(name, map, run)
            return run
        return register
