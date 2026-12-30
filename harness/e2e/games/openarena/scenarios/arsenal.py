"""#157 and #158: the weapon line, then firing each weapon."""

from idt3e2e import scenario

# In the order the line is walked.
FIRING = ("machinegun", "shotgun", "grenade", "rocket", "lightning",
          "railgun", "plasma", "bfg")


def weapons(run) -> list[int]:
    return [run.game.numbers["weapon"][name] for name in FIRING]


def walk_line(player, to=2100):
    player.hold("w", until=lambda: player.position()[0] >= to, limit=300)
    player.wait(20)


@scenario("pickup", map="t_arsenal",
               startup=("+set cg_autoswitch 1",))
def pickup(run):
    player = run.player
    with player.recording() as take:
        walk_line(player)

    timeline = take.timeline
    taken = [n for n in run.game.names(timeline)
             if n.startswith("pickup weapon_")]
    run.check("all eight weapons are picked up", len(taken) == 8, str(taken))
    held = timeline.values(lambda s: s.weapon)
    run.check("each new weapon is selected, except the machinegun",
              held == weapons(run), str(held))


@scenario("fire", map="t_arsenal",
               startup=("+set cg_autoswitch 0",))
def fire(run):
    player = run.player
    walk_line(player)
    takes = {}
    for weapon in weapons(run):
        with player.recording() as take:
            player.console(f"weapon {weapon}", 20)
            player.mark("attack")
            player.hold("Control", frames=30)
            player.wait(30)
            player.mark("released")
            player.wait(20)
        takes[weapon] = (take, player.marks["released"])
    for weapon, (take, released) in takes.items():
        timeline = take.timeline
        fired = run.game.names(timeline).count("fire")
        after = run.game.names(timeline.between(released, 2**31)).count("fire")
        ammo = [s.ammo[weapon] for s in timeline.snapshots
                if s.weapon == weapon]
        run.check(f"weapon {weapon} fires while attack is held and spends ammo",
                  fired > 0 and after == 0 and ammo and ammo[-1] < ammo[0],
                  f"{fired} shots, {after} after, ammo "
                  f"{ammo[:1]} -> {ammo[-1:]}")

    # The ammo row runs across the hall past the weapons.
    with player.recording() as take:
        for spot in ((2300, 0), (2304, -340), (2304, 340)):
            player.walk_to(*spot, tolerance=24)
    got = {n for n in run.game.names(take.timeline)
           if n.startswith("pickup ammo_")}
    run.check("all eight ammo boxes raise ammo", len(got) == 8,
              str(sorted(got)))
    raised = sum(1 for w in weapons(run) if take.timeline.snapshots[-1].ammo[w]
                 > take.timeline.snapshots[0].ammo[w])
    run.check("every weapon's ammo went up", raised == 8, f"{raised} of 8")
