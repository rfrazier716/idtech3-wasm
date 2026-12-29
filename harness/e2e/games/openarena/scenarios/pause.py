"""#163: the in-game menu stops a solo match."""

from framework import pictures

from .. import GAME

PAUSED = 60  # frames with the menu open
FRAME_MS = 50  # fixedtime of the debug runs


@GAME.scenario("pause", map="t_move")
def pause(run):
    player = run.player
    shots = {}

    def take_of(pausing: bool):
        """The same frames, with or without the menu in them."""
        with player.recording() as take:
            player.hold("w", frames=10)
            shots["playing"] = pictures.load(player.screenshot("playing"))
            if pausing:
                player.page.keyboard.press("Escape")
            player.wait(10)
            if pausing:
                shots["menu"] = pictures.load(player.screenshot("menu"))
            player.wait(PAUSED - 10)
            if pausing:
                player.page.keyboard.press("Escape")
            player.wait(20)
            player.hold("s", frames=10)
        return take.timeline

    unpaused, paused = take_of(False), take_of(True)
    moved = pictures.changed(shots["playing"], shots["menu"])
    run.check("the menu is drawn", moved > 0.1, f"changed {moved:.3f}")
    lost = (unpaused.duration - paused.duration) / FRAME_MS
    run.check("the match stands still while the menu is open",
              abs(lost - PAUSED) <= 2,
              f"{lost:.0f} frames of game time missing, menu open {PAUSED}")
