"""#160: walk into the pit, then press attack to respawn."""

from idt3e2e import scenario


@scenario("death", map="t_hazard")
def death(run):
    player = run.player
    pm, stats_ = run.game.numbers["pm_type"], run.game.numbers["stats"]
    weapon = run.game.numbers["weapon"]
    spawn_weapons = (1 << weapon["gauntlet"]) | (1 << weapon["machinegun"])
    with player.recording() as take:
        player.hold("w", until=lambda: player.live()["player"]["health"] <= 0)
        player.wait(60)  # a corpse cannot respawn at once
        player.mark("attack")
        player.hold("Control", frames=4)
        player.wait(40)

    timeline = take.timeline
    states = timeline.values(lambda s: s.pm_type)
    run.check("alive, dead, alive again", states == [pm["normal"], pm["dead"], pm["normal"]],
              str(states))
    lowest = min(s.stats[stats_["health"]] for s in timeline.snapshots)
    run.check("health reaches zero", lowest <= 0, f"lowest {lowest}")
    back = timeline.snapshots[-1]
    run.check("respawned at the spawn",
              abs(back.origin[0]) < 8 and abs(back.origin[1]) < 8,
              f"at {back.origin[0]:.0f},{back.origin[1]:.0f}")
    run.check("respawned with 125 health or counting down from it",
              100 <= back.stats[stats_["health"]] <= 125, str(back.stats[stats_["health"]]))
    run.check("respawned with the starting weapons",
              back.stats[stats_["weapons"]] == spawn_weapons, str(back.stats[stats_["weapons"]]))
