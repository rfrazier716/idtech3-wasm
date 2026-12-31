"""#174: the captured mouse. Losing it opens the menu, which
leaves it free; a match that does not hold it shows the cursor
and does not turn."""

from idt3e2e import pictures, scenario

# cl sensitivity 5 * m_yaw 0.022 is 0.11 degrees a pixel, so a
# full turn is 3273 pixels; this is about 374 degrees.
FULL_TURN = 3400


def shot(player, name: str):
    return pictures.load(player.screenshot(name))


def cursor(player) -> str:
    return player.page.evaluate(
        "() => getComputedStyle(document.getElementById('game')).cursor")


def refuse_lock(player, refuse: bool):
    player.page.evaluate("""refuse => {
        const canvas = document.getElementById("game");
        if (refuse) canvas.requestPointerLock = () => Promise.reject();
        else delete canvas.requestPointerLock;
    }""", refuse)


def take_mouse(run, player, what: str):
    # Under xvfb Firefox sometimes refuses a lock a click asked
    # for, so press again.
    for _ in range(3):
        player.capture_mouse()
        if player.mouse_captured():
            break
    run.check(what, player.mouse_captured())


def turned(player) -> float:
    """Degrees the view turns right while the mouse goes FULL_TURN."""
    with player.recording() as take:
        player.mouse_right(FULL_TURN)
    yaws = [s.view_angles[1] for s in take.timeline.snapshots]
    return sum((a - b + 180) % 360 - 180 for a, b in zip(yaws, yaws[1:]))


@scenario("menu-capture", map="t_move")
def menu_capture(run):
    player = run.player
    take_mouse(run, player, "a click in the match takes the mouse")
    before = shot(player, "playing")
    player.press_escape()  # the browser lets the mouse go
    moved = pictures.changed(before, shot(player, "menu"))
    run.check("one Escape opens the menu", moved > 0.1, f"changed {moved:.3f}")
    player.capture_mouse()  # a click on the menu's title
    run.check("a click in the menu leaves the mouse free",
              not player.mouse_captured())
    run.check("the menu draws its own cursor", cursor(player) == "none",
              cursor(player))
    player.press_escape()
    moved = pictures.changed(before, shot(player, "closed"))
    run.check("one Escape closes the menu", moved <= 0.1,
              f"changed {moved:.3f}")


@scenario("free-mouse", map="t_move")
def free_mouse(run):
    player = run.player
    take_mouse(run, player, "a click in the match takes the mouse")
    degrees = turned(player)
    run.check("a captured mouse turns all the way round", degrees >= 360,
              f"{degrees:.0f} degrees")
    # Out of the match and back, with the browser refusing the
    # mouse, as it does when no click asked for it.
    refuse_lock(player, True)
    player.press_escape()  # to the menu
    player.press_escape()  # back to the match
    refuse_lock(player, False)
    run.check("the cursor shows that the mouse is free",
              cursor(player) != "none", cursor(player))
    degrees = turned(player)
    run.check("a free mouse does not turn the view", abs(degrees) < 1,
              f"{degrees:.0f} degrees")
    take_mouse(run, player, "a click takes the mouse back")
    degrees = turned(player)
    run.check("and it turns all the way round again", degrees >= 360,
              f"{degrees:.0f} degrees")
