"""#149 to #153 and #164: what a player does with the shipped
build, judged by the screen and the console."""

import time

from framework import pictures

from .. import GAME, ui

VIEWPORTS = ((800, 600, 1), (1600, 900, 1), (1280, 720, 2))


def drawn(run, what, image):
    lit, white = pictures.lit(image), pictures.white(image)
    run.check(f"{what} is drawn", lit >= 0.05 and white <= 0.10,
              f"lit {lit:.3f}, white {white:.3f}")


def status_bar(run, player, image):
    hud = ui.hud()
    health, ammo = hud.read(image, "health"), hud.read(image, "ammo")
    run.check("the status bar shows a fresh spawn",
              health is not None and 100 <= health <= 125 and ammo == 100,
              f"health {health}, ammo {ammo}")
    like = hud.lag_graph(image)
    run.check("no network lag graph", like < 0.5, f"likeness {like:.2f}")


@GAME.scenario("boot", build="shipped", viewports=VIEWPORTS)
def boot(run):
    player = run.player
    player.wait_log("main menu active", 180)
    player.wait(300)
    menu = player.screenshot("boot-menu")
    drawn(run, "the main menu", menu)
    missing = ui.missing_images(player.logs)
    run.check("no missing images", not missing, ", ".join(missing[:5]))
    b = player.box()
    player.page.mouse.move(b["x"] + b["width"] / 2, b["y"] + b["height"] / 2)
    player.wait(2)
    cursor = player.page.evaluate(
        "() => getComputedStyle(document.getElementById('game')).cursor")
    run.check("the system cursor is hidden", cursor == "none", cursor)
    player.click_canvas()
    run.check("a click takes the mouse", player.pointer_locked())
    ui.click(player, ui.SETUP)
    moved = pictures.changed(ui.part(menu), ui.part(player.screenshot("setup")))
    run.check("a menu click opens the submenu", moved >= 0.15,
              f"changed {moved:.3f}")
    run.check("the mouse stays taken", player.pointer_locked())


@GAME.scenario("start-match", build="shipped")
def start_match(run):
    player = run.player
    menu = ui.boot(player)
    match = ui.fight(player)
    drawn(run, "the match", match)
    moved = pictures.changed(menu, match)
    run.check("it is not the menu", moved >= 0.3, f"changed {moved:.3f}")
    status_bar(run, player, match)
    seen = ui.respawn_if_dead(player, 0)
    before = player.screenshot("before-walk")
    player.hold("w", 60)  # spawns face into the room
    moved = pictures.changed(before, player.screenshot("after-walk"))
    run.check("walking moves the view", moved >= 0.1, f"changed {moved:.3f}")
    ui.respawn_if_dead(player, seen)
    hud = ui.hud()
    ammo = hud.read(player.screenshot("before-fire"), "ammo")
    player.hold("Control", 60)
    left = hud.read(player.screenshot("after-fire"), "ammo")
    run.check("firing spends ammunition",
              None not in (ammo, left) and left < ammo, f"{ammo} -> {left}")


@GAME.scenario("leave-and-replay", build="shipped")
def leave_and_replay(run):
    player = run.player
    menu = ui.boot(player)
    ui.fight(player)
    player.key("Escape", 60)
    ui.click(player, ui.LEAVE_ARENA, 150)
    player.wait_log("Server Shutdown", 60)
    left = player.screenshot("left")
    moved = pictures.changed(ui.part(menu), ui.part(left))
    run.check("Leave Arena returns to the main menu", moved <= 0.15,
              f"changed {moved:.3f}")
    again = ui.fight(player, "second-match")
    drawn(run, "the second match", again)
    status_bar(run, player, again)


@GAME.scenario("preferences", build="shipped")
def preferences(run):
    player = run.player
    # Setup, Game Options; one option's value at the right.
    value = ((380, 207), (440, 221))

    def options():
        ui.click(player, ui.SETUP)
        ui.click(player, (320, 236))

    ui.boot(player)
    options()
    default = ui.part(player.screenshot("default"), value)
    ui.click(player, (392, 214), 60)
    ui.click(player, (80, 448))  # back
    ui.click(player, (320, 236))
    changed = ui.part(player.screenshot("changed"), value)
    moved = pictures.changed(default, changed)
    run.check("the option changes", moved >= 0.02, f"changed {moved:.3f}")
    player.page.reload()
    player.page.bring_to_front()
    del player.logs[:]
    ui.boot(player)
    options()
    kept = ui.part(player.screenshot("after-reload"), value)
    moved = pictures.changed(changed, kept)
    run.check("it is still set after a reload", moved <= 0.01,
              f"changed {moved:.3f}")


@GAME.scenario("game-speed", build="shipped")
def game_speed(run):
    """Hold a turn key and compare the angle the picture turned
    with cl_yawspeed (140 degrees a second)."""
    player = run.player
    ui.boot(player)
    ui.fight(player)
    seen = 0
    for _ in range(3):
        seen = ui.respawn_if_dead(player, seen)
        before = player.screenshot("before-turn")
        start = time.monotonic()
        player.page.keyboard.down("ArrowLeft")
        player.page.wait_for_timeout(250)
        player.page.keyboard.up("ArrowLeft")
        held = time.monotonic() - start
        player.wait(30)
        after = player.screenshot("after-turn")
        if ui.deaths(player) == seen:
            break
    turned, match = pictures.left_turn_degrees(before, after)
    want = 140 * held
    run.check("game time matches real time",
              match >= 0.6 and abs(turned - want) <= 0.25 * want,
              f"turned {turned} degrees (match {match:.2f}) in "
              f"{held * 1000:.0f} ms, want {want:.0f}")


@GAME.scenario("chat", build="shipped")
def chat(run):
    player = run.player
    ui.boot(player)
    ui.fight(player)
    player.key("t", 10)
    player.type("journeychat")
    player.screenshot("typing")
    player.key("Enter", 90)
    player.wait_log("journeychat", 30)
    said = sum(line.count('say "journeychat"') for line in player.logs)
    run.check("the chat line is sent once", said == 1, f"seen {said} times")
    player.screenshot("sent")
