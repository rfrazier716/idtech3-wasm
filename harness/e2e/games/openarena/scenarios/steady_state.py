"""#254, #257: a long match costs no more per frame than a short one.

A bot match on a stock map. After a warmup the engine should have
made every GPU buffer it needs, hand WebGL views of its own memory,
skip state WebGL already holds, and neither grow its heap nor read
its packs. All are counts of work, the same on any machine."""

from idt3e2e import scenario

MATCH = ("+set bot_enable 1", "+set bot_minplayers 0",
         "+set sv_maxclients 8", "+set fraglimit 0", "+set timelimit 0")
BOTS = ("Angelyss 2", "Beret 3", "Sarge 4", "Penguin 5")
# Keys held for a stretch: run, turn, strafe, jump and fire, so
# the view keeps changing; letting go of fire respawns the dead.
MOVES = (("w", "Control"), ("w", "ArrowLeft"), ("a", "Control"),
         ("w", "Space"), ("ArrowRight", "Control"), ("w", "d"),
         ("s", "Control"), ("w", "ArrowRight", "Control"))
STRETCH = 25
WARMUP_STRETCHES = 16
MEASURED_STRETCHES = 24
HEAP_LIMIT_MB = 160
# Calls per draw on oa_dm1: 0.43 program binds and 1.87 uniform
# calls with #254 fixed, 1.00 and 4.42 without.
PROGRAMS_PER_DRAW = 0.55
UNIFORMS_PER_DRAW = 2.5


def play(player, stretches: int) -> float:
    """Play for that many stretches; how far the player got."""
    travelled = 0.0
    for i in range(stretches):
        start = player.position()
        player.hold(*MOVES[i % len(MOVES)], frames=STRETCH)
        end = player.position()
        travelled += sum((a - b) ** 2 for a, b in zip(start, end)) ** 0.5
    return travelled


@scenario("steady-state", map="oa_dm1", startup=MATCH)
def steady_state(run):
    player = run.player
    for bot in BOTS:
        player.console(f"addbot {bot}", 5)
    player.console("team free", 10)
    player.page.locator("#game").focus()

    play(player, WARMUP_STRETCHES)
    before = player.live()
    travelled = play(player, MEASURED_STRETCHES)
    after = player.live()
    player.screenshot("end")

    gl = {name: after["gl"][name] - before["gl"][name]
          for name in after["gl"]}
    draws = gl["drawElements"]
    frames = MEASURED_STRETCHES * (STRETCH + 1)
    run.check("the window was played and drawn",
              travelled > 1000 and draws > 20 * frames,
              f"travelled {travelled:.0f}, {draws / frames:.0f} draws/frame")
    run.check("no GPU buffer is made or deleted",
              gl["createBuffer"] == 0 and gl["deleteBuffer"] == 0,
              f"made {gl['createBuffer']}, deleted {gl['deleteBuffer']}")
    run.check("WebGL uploads are not copied", gl["copiedUploads"] == 0,
              f"{gl['copiedUploads']} copied")
    for what, count, limit in (
            ("program binds", gl["useProgram"], PROGRAMS_PER_DRAW),
            ("uniform calls", gl["uniforms"], UNIFORMS_PER_DRAW)):
        ratio = count / max(draws, 1)
        run.check(f"{what} per draw", ratio <= limit,
                  f"{ratio:.3f} ({count}/{draws}), limit {limit}")
    heap, was = after["heap_bytes"], before["heap_bytes"]
    run.check(f"the heap is flat and under {HEAP_LIMIT_MB} MB",
              heap == was and heap <= HEAP_LIMIT_MB * 2**20,
              f"{was / 2**20:.1f} -> {heap / 2**20:.1f} MB")
    reads = after["io"]["reads"] - before["io"]["reads"]
    run.check("no pack is read", reads == 0, f"{reads} reads")
