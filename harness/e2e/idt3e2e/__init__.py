"""End-to-end tests for games on the engine.

A game is a directory with a game.json (numbers, menus, goldens,
paths) and Python scenario files. Scenario files use:

    from idt3e2e import scenario
"""

from .game import Game, load_game, scenario

__all__ = ["Game", "load_game", "scenario"]
