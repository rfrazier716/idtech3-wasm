"""Engine end-to-end framework. Nothing here knows a game: names
for event codes, stat slots, items and maps come from a game
plugin (harness/e2e/games/<name>). See framework/README.md."""

from .plugin import Game, Scenario
from .timeline import Snapshot, Timeline

__all__ = ["Game", "Scenario", "Snapshot", "Timeline"]
