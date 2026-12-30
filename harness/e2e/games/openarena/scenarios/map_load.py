"""A skirmish started from the menus: nothing on the way to the
match may be drawn with missing or wrong pictures."""

import base64
import io
import re
import statistics
import time
import zipfile

from PIL import Image

from idt3e2e import pictures, scenario

MISSED = re.compile(r"(?:Couldn't find image file for shader|"
                    r"R_FindImageFile could not find|"
                    r"Failed to load model file)\s+'?([^'\s]+)")

# Copies every frame the page draws, in the task that drew it:
# a screenshot between frames can miss one. Still only pixels.
RECORD = """() => {
  const game = document.getElementById('game');
  const copy = document.createElement('canvas');
  copy.width = game.width; copy.height = game.height;
  const context = copy.getContext('2d');
  const draw = window.requestAnimationFrame.bind(window);
  window.__frames = [];
  window.requestAnimationFrame = callback => draw(time => {
    callback(time);
    if (window.__frames.length < 300) {
      context.drawImage(game, 0, 0);
      window.__frames.push(copy.toDataURL('image/png'));
    }
  });
}"""


def recorded(player):
    for data in dict.fromkeys(player.page.evaluate("() => window.__frames")):
        yield base64.b64decode(data.split(",", 1)[1])


def levelshot(packs, name):
    """The map's preview picture, which the loading screen is
    drawn over."""
    for pack in sorted(packs.glob("pak*.pk3"), reverse=True):
        with zipfile.ZipFile(pack) as z:
            for entry in z.namelist():
                if entry.lower() == f"levelshots/{name}.jpg":
                    return Image.open(io.BytesIO(z.read(entry))).convert("RGB")
    raise FileNotFoundError(f"no levelshot for {name}")


def likeness(a, b) -> float:
    """Correlation of two pictures, shrunk until text and fine
    detail drop out."""
    x, y = (list(i.convert("L").resize((16, 12), Image.BOX).getdata())
            for i in (a, b))
    if len(set(x)) < 2 or len(set(y)) < 2:
        return 0.0
    return statistics.correlation(x, y)


@scenario("map-load", build="shipped")
def map_load(run):
    player = run.player
    run.ui.boot(player)
    run.ui.click(player, "single_player")
    run.ui.click(player, "skirmish", 200)
    run.ui.click(player, "fight", 200)  # "next", same spot
    before = player.screenshot("skirmish-setup")
    mark = len(player.logs)
    run.ui.point(player, run.ui.at("fight"))
    player.page.evaluate(RECORD)
    player.wait(10)  # the loop is now the recording one
    player.click_button(10)
    arrived, deadline = False, time.time() + 90
    while not arrived and time.time() < deadline:
        player.wait(30)
        image = player.screenshot("in-match")
        arrived = run.ui.hud.read(image, "health") is not None
    # Every frame up to the match is the setup screen, a dark
    # screen, or the loading screen of the chosen map.
    shot = levelshot(run.ui.packs, "oa_rpg3dm2")
    broken, seen = [], 0
    for png in recorded(player):
        image = pictures.load(png)
        if run.ui.hud.read(image, "health") is not None:
            break
        seen += 1
        if (pictures.changed(before, image) > 0.15
                and pictures.lit(image) > 0.05
                and likeness(shot, image) < 0.6):
            name = f"broken-{len(broken):02d}.png"
            (player.out / name).write_bytes(png)
            broken.append(name)
    run.check("the match is reached", arrived)
    run.check("no broken picture while loading", bool(seen) and not broken,
              f"{len(broken)} of {seen} frames; {', '.join(broken[:3])}")
    player.wait(200)
    # Named by the game's own files, shipped in none of its packs.
    unshipped = re.compile("|".join(run.ui.data["unshipped"]))
    missing = sorted({m.group(1) for line in player.logs[mark:]
                      for m in [MISSED.search(line)] if m
                      if not unshipped.fullmatch(m.group(1))})
    run.check("nothing is missing from the packs", not missing,
              ", ".join(missing[:8]))
