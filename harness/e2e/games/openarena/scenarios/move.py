"""#154: walk to a pickup on each side of the spawn, turn, and
pass a gap only a crouched player fits."""

from idt3e2e import scenario


@scenario("move", map="t_move")
def move(run):
    player = run.player
    with player.recording() as take:
        for spot in ((250, 0), (-250, 0), (0, 0), (0, 250), (0, -250),
                     (0, 0), (300, 0)):
            player.walk_to(*spot)
        player.mark("standing")
        player.hold("w", frames=30)
        player.mark("blocked")
        player.hold("c", "w", until=lambda: player.position()[0] >= 530)
        player.wait(10)
        player.mark("through")
        player.hold("ArrowLeft", frames=10)
        player.mark("left")
        player.hold("ArrowRight", frames=20)

    timeline = take.timeline
    marks = player.marks
    picked = [n.removeprefix("pickup ") for n in run.game.names(timeline)
              if n.startswith("pickup")]
    run.check("forward, back, left and right reach their pickups",
              picked[:4] == ["ammo_bullets", "ammo_shells", "ammo_cells",
                             "ammo_grenades"], str(picked))
    stood = timeline.between(marks["standing"], marks["blocked"])
    run.check("the gap stops a standing player",
              max(s.origin[0] for s in stood.snapshots) < 380,
              f"x {stood.snapshots[-1].origin[0]:.0f}")
    run.check("a crouched player gets through",
              picked[4:] == ["ammo_rockets"]
              and timeline.between(0, marks["through"])
              .snapshots[-1].origin[0] > 448, str(picked[4:]))

    def yaw_at(t):
        return timeline.between(0, t).snapshots[-1].view_angles[1]

    end = timeline.snapshots[-1].view_angles[1]
    turned = (yaw_at(marks["left"]) - yaw_at(marks["through"])) % 360
    back = (end - yaw_at(marks["left"])) % 360
    run.check("left turns left", 20 < turned < 180, f"{turned:.0f} degrees")
    run.check("right turns right", 180 < back < 340, f"{back:.0f} degrees")
