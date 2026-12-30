"""The pause menu's cursor, moved as a player moves it after
Escape, when the browser has let the pointer go."""

from idt3e2e import scenario

VIEWPORTS = ((800, 600, 1), (1600, 900, 1), (1280, 720, 2))
# Far apart in turn, so the cursor's arrival is new in the
# picture. Corners are CSS pixels in from the canvas edges; item
# rows are menu units.
CORNERS = [(0, 0), (1, 1), (1, 0), (0, 1)]
INSET = 8
ITEM_ROWS = [101, 296, 156, 352, 184, 380]
NEAR = 24  # CSS pixels around the mouse to look for the arrow


def arrow(image, spot, near) -> set:
    """Pixels of the cursor's orange around a spot."""
    x, y = spot
    w, h = image.size
    return {(i, j)
            for i in range(max(0, x - near), min(w, x + near))
            for j in range(max(0, y - near), min(h, y + near))
            for r, g, b in [image.getpixel((i, j))]
            if r > 150 and 90 < g < 220 and b < 80}


@scenario("menu-mouse", build="shipped", viewports=VIEWPORTS)
def menu_mouse(run):
    player = run.player
    run.ui.boot(player)
    run.ui.follow(player, "fight", "in-map")
    player.key("Escape", 90)
    if player.pointer_locked():  # a browser releases it on Escape
        player.page.evaluate("() => document.exitPointerLock()")
        player.wait(10)
    box = player.box()
    width, height = box["width"], box["height"]
    corners = [(INSET + x * (width - 2 * INSET), INSET + y * (height - 2 * INSET))
               for x, y in CORNERS]
    items = [run.ui.to_canvas(320, row, width, height) for row in ITEM_ROWS]

    def move(spot):
        player.page.mouse.move(box["x"] + spot[0], box["y"] + spot[1], steps=8)
        player.wait(10)
        return player.screenshot(f"at-{spot[0]:.0f}x{spot[1]:.0f}")

    before = move((width / 2, height / 2))
    ratio = before.width / width
    for what, spots in (("into each corner", corners),
                        ("over the menu items", items)):
        lost = []
        for spot in spots:
            after = move(spot)
            at = (round(spot[0] * ratio), round(spot[1] * ratio))
            near = round(NEAR * ratio)
            if len(arrow(after, at, near) - arrow(before, at, near)) < 8:
                lost.append(f"{spot[0]:.0f},{spot[1]:.0f}")
            before = after
        run.check(f"the menu cursor follows the mouse {what}", not lost,
                  f"not there at {'; '.join(lost)}" if lost else "")
