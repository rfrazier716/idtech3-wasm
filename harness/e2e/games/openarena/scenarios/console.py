"""#272: the drop-down console opens and closes from a match
with the console key (Backquote)."""

from idt3e2e import pictures, scenario


def shot(player, name: str):
    return pictures.load(player.screenshot(name))


@scenario("console-toggle", map="t_move")
def console_toggle(run):
    player = run.player
    player.capture_mouse()
    before = shot(player, "closed-before")
    top_before = before.crop((0, 0, before.width, before.height // 2))

    player.page.locator("#game").focus()
    player.page.keyboard.press("Backquote")
    player.wait(30)
    opened = shot(player, "open")
    top_open = opened.crop((0, 0, opened.width, opened.height // 2))
    moved_open = pictures.changed(top_before, top_open)
    run.check("Backquote opens the drop-down console",
              moved_open > 0.2, f"top half changed {moved_open:.3f}")

    player.page.locator("#game").focus()
    player.page.keyboard.press("Backquote")
    player.wait(30)
    closed = shot(player, "closed-after")
    top_closed = closed.crop((0, 0, closed.width, closed.height // 2))
    moved_closed = pictures.changed(top_before, top_closed)
    run.check("Backquote closes the drop-down console",
              moved_closed <= 0.1, f"top half changed {moved_closed:.3f}")
