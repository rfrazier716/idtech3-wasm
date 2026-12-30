"""#161 and #162: frag a bot, then end the match.

The bot is paused (a cheat cvar that zeroes its input) as soon as
it has joined, so it stands at its spawn and the shot is the same
every run. A bot cannot join a game that is already paused."""

from idt3e2e import pictures, scenario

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


@scenario("frag", map="t_duel", command="devmap", startup=DUEL)
def frag(run):
    player = run.player
    score = run.game.numbers["persistant"]["score"]
    rocket = run.game.numbers["weapon"]["rocket"]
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
    scores = timeline.values(lambda s: s.persistant[score])
    run.check("the launcher is in hand",
              rocket in timeline.values(lambda s: s.weapon))
    run.check("a frag raises the score", max(scores) >= 1, str(scores))
    moved = pictures.changed(before, board)
    run.check("Tab draws the scoreboard", moved > 0.05, f"changed {moved:.3f}")


@scenario("match-end", map="t_duel", command="devmap", also=("t_move",),
               startup=(*DUEL, "+set fraglimit 1",
                        '+set nextmap "map t_move"'))
def match_end(run):
    player = run.player
    pm = run.game.numbers["pm_type"]
    score = run.game.numbers["persistant"]["score"]
    state = lambda: player.live()["player"]["pm_type"]
    with player.recording() as take:
        join_and_arm(player)
        for _ in range(5):
            if state() == pm["intermission"]:
                break
            shoot(player)
        player.wait_until(lambda: state() == pm["intermission"], 200)
        player.wait(20)
    run.check("the frag limit starts the intermission",
              take.timeline.snapshots[-1].pm_type == pm["intermission"],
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
              after.snapshots[-1].pm_type == pm["normal"]
              and after.snapshots[-1].persistant[score] == 0
              and after.snapshots[-1].origin[0]
              != after.snapshots[0].origin[0])
