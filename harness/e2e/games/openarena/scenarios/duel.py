"""#161 and #162: frag a bot, then end the match.

The bot is paused (a cheat cvar that zeroes its input) as soon as
it has joined, so it stands at its spawn and the shot is the same
every run. A bot cannot join a game that is already paused."""

from framework import pictures

from .. import GAME
from ..tables import INTERMISSION, NORMAL, ROCKET, SCORE

DUEL = ("+set cg_autoswitch 1",)


def join_and_arm(player):
    """A bot joins; walk forward to the launcher between the
    two spawns, which face each other."""
    player.console("addbot sarge 1", 2)
    player.console("set bot_pause 1", 100)
    facing_east = abs(player.live()["player"]["angles"][1]) < 90
    player.hold("w", until=lambda: (player.position()[0] >= -30) == facing_east
                and abs(player.position()[0]) <= 40)
    player.wait(20)


def shoot(player):
    player.hold("Control", frames=4)
    player.wait(30)


@GAME.scenario("frag", map="t_duel", command="devmap", startup=DUEL)
def frag(run):
    player = run.player
    with player.recording() as take:
        join_and_arm(player)
        for _ in range(3):
            shoot(player)
        before = pictures.load(player.screenshot("before-tab"))
        player.page.keyboard.down("Tab")
        player.wait(20)
        board = pictures.load(player.screenshot("scoreboard"))
        player.page.keyboard.up("Tab")
        player.wait(10)

    timeline = take.timeline
    scores = timeline.values(lambda s: s.persistant[SCORE])
    run.check("the launcher is in hand",
              ROCKET in timeline.values(lambda s: s.weapon))
    run.check("a frag raises the score", max(scores) >= 1, str(scores))
    moved = pictures.changed(before, board)
    run.check("Tab draws the scoreboard", moved > 0.05, f"changed {moved:.3f}")


@GAME.scenario("match-end", map="t_duel", command="devmap", also=("t_move",),
               startup=(*DUEL, "+set fraglimit 1",
                        '+set nextmap "map t_move"'))
def match_end(run):
    player = run.player
    state = lambda: player.live()["player"]["pm_type"]
    with player.recording() as take:
        join_and_arm(player)
        for _ in range(5):
            if state() == INTERMISSION:
                break
            shoot(player)
        player.wait_until(lambda: state() == INTERMISSION, 200)
        player.wait(20)
    run.check("the frag limit starts the intermission",
              take.timeline.snapshots[-1].pm_type == INTERMISSION,
              str(take.timeline.values(lambda s: s.pm_type)))

    # Ready up; the game leaves once its wait is over.
    player.wait(140)
    player.hold("Control", frames=4)
    player.wait_until(lambda: player.live()["map"].endswith("t_move")
                      and player.live()["state"] == "active"
                      and player.live()["snap"]["valid"], 1500)
    player.wait(40)
    with player.recording() as take:
        player.hold("w", frames=20)
    after = take.timeline
    mapname = after.config_strings.get(0, "")
    run.check("the next map loads", "\\mapname\\t_move" in mapname,
              mapname[:80])
    run.check("play resumes with a fresh score",
              after.snapshots[-1].pm_type == NORMAL
              and after.snapshots[-1].persistant[SCORE] == 0
              and after.snapshots[-1].origin[0]
              != after.snapshots[0].origin[0])
