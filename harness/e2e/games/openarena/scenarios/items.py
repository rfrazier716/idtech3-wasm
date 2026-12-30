"""#156 and #159: the health corridor and the quad alcove."""

from idt3e2e import scenario


@scenario("health", map="t_items")
def health(run):
    player = run.player
    slot = run.game.numbers["stats"]["health"]
    # A spawn starts at 125 and counts down to 100.
    player.wait_until(lambda: player.live()["player"]["health"] <= 100, 800)
    with player.recording() as take:
        player.hold("w", until=lambda: player.position()[0] >= 2000,
                    limit=300)
        player.wait(100)

    timeline = take.timeline
    taken = [n.removeprefix("pickup item_") for n in run.game.names(timeline)
             if n.startswith("pickup")]
    values = timeline.values(lambda s: s.stats[slot])
    run.check("refused at full health, then the other four are taken",
              taken == ["health_small", "health", "health_large",
                        "health_mega"], str(taken))
    run.check("damage then each pickup changes health by its amount",
              values[:6] == [100, 30, 35, 60, 100, 200], str(values[:8]))
    run.check("health above the maximum counts down",
              values[6:8] == [199, 198], str(values[6:9]))


@scenario("quad", map="t_items")
def quad(run):
    player = run.player
    slot = run.game.numbers["powerups"]["quad"]
    # A powerup first appears 30 to 60 seconds into a map.
    player.wait(1200)
    with player.recording() as take:
        player.walk_to(1696, 0, tolerance=24)
        player.hold("a", until=lambda: player.position()[1] >= 250)
        player.wait(700)  # the quad lasts 30 seconds

    timeline = take.timeline
    run.check("the quad is picked up", "pickup item_quad" in run.game.names(timeline),
              str(run.game.names(timeline)))
    held = timeline.values(lambda s: s.powerups[slot] != 0)
    run.check("the powerup starts and ends", held == [False, True, False],
              str(held))
    on = [s for s in timeline.snapshots if s.powerups[slot]]
    lasted = (on[-1].time - on[0].time) / 1000 if on else 0
    run.check("it lasts about 30 seconds", 28 <= lasted <= 32,
              f"{lasted:.1f} s")
