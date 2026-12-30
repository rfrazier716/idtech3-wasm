"""#155: a weapon hangs above the pad. Walking under it misses;
jumping takes it. The pad is back and right of the spawn."""

from idt3e2e import scenario

PAD = -215  # release here: friction carries on to about -250


@scenario("jump", map="t_move")
def jump(run):
    player = run.player
    with player.recording() as take:
        player.hold("s", "d", until=lambda: player.position()[0] <= PAD
                    and player.position()[1] <= PAD)
        player.wait(30)
        player.mark("under")
        player.hold(" ", frames=6)
        player.wait(40)

    timeline = take.timeline
    under = player.marks["under"]
    walked = run.game.names(timeline.between(0, under))
    jumped = run.game.names(timeline.between(under, 2**31))
    at = timeline.between(0, under).snapshots[-1].origin
    run.check("stands under the weapon",
              abs(at[0] + 256) < 44 and abs(at[1] + 256) < 36,
              f"at {at[0]:.0f},{at[1]:.0f}")
    run.check("walking under it takes nothing",
              not any(name.startswith("pickup") for name in walked),
              str(walked))
    run.check("jumping takes the shotgun",
              jumped[:1] == ["jump"] and "pickup weapon_shotgun" in jumped,
              str(jumped))
