"""Read the status bar numbers from a screenshot, as a player
reads them: no engine state, only pixels and the digit images in
the game's own packs (CG_DrawStatusBar: three 32x48 digit cells
on the 640x480 screen, right-aligned)."""

from __future__ import annotations

import io
import zipfile
from pathlib import Path

from PIL import Image, ImageStat

# Left edge of each field's first digit cell, in 640x480.
FIELDS = {"ammo": 2, "health": 187, "armor": 372}
TOP, CELL_W, CELL_H = 432, 32, 48
NAMES = ["zero", "one", "two", "three", "four", "five", "six",
         "seven", "eight", "nine"]
# Least correlation with a digit image for a cell to hold it.
MATCH = 0.6


def _templates(packs: Path) -> list[list[float]]:
    found: dict[str, bytes] = {}
    # Later packs override earlier ones, as in the engine.
    for pack in sorted(packs.glob("pak*.pk3")):
        with zipfile.ZipFile(pack) as z:
            for name in NAMES:
                entry = f"gfx/2d/numbers/{name}_32b.tga"
                if entry in z.namelist():
                    found[name] = z.read(entry)
    out = []
    for name in NAMES:
        image = Image.open(io.BytesIO(found[name])).convert("RGBA")
        image = image.resize((CELL_W, CELL_H))
        ground = Image.new("RGBA", image.size, (0, 0, 0, 255))
        flat = Image.alpha_composite(ground, image).convert("L")
        out.append(_normal(flat))
    return out


def _lag_graph(packs: Path) -> list[float]:
    """The picture behind the network lag graph, which the game
    draws at the bottom right for a server it takes as remote."""
    for pack in sorted(packs.glob("pak*.pk3"), reverse=True):
        with zipfile.ZipFile(pack) as z:
            if "gfx/2d/lag.tga" in z.namelist():
                image = Image.open(io.BytesIO(z.read("gfx/2d/lag.tga")))
                return _normal(image.convert("L").resize((48, 48)))
    raise FileNotFoundError("gfx/2d/lag.tga in no pack")


def _normal(cell: Image.Image) -> list[float]:
    stat = ImageStat.Stat(cell)
    mean, dev = stat.mean[0], stat.stddev[0]
    if dev < 8:
        return []
    return [(p - mean) / dev for p in cell.getdata()]


class Hud:
    def __init__(self, packs: Path):
        self.digits = _templates(packs)
        self.lag = _lag_graph(packs)

    def lag_graph(self, shot: Image.Image) -> float:
        """How alike the bottom right corner is to the lag
        graph, -1 to 1."""
        w, h = shot.size
        cell = shot.crop((int(592 * w / 640), int(432 * h / 480), w, h))
        seen = _normal(cell.convert("L").resize((48, 48)))
        if not seen:
            return 0.0
        return sum(a * b for a, b in zip(seen, self.lag)) / len(seen)

    def read(self, shot: Image.Image, field: str) -> int | None:
        """The number shown in the field, or None for none."""
        w, h = shot.size
        text = ""
        for i in range(3):
            x = FIELDS[field] + CELL_W * i
            box = (x * w / 640, TOP * h / 480,
                   (x + CELL_W) * w / 640, (TOP + CELL_H) * h / 480)
            # The brightest channel: the digits are drawn
            # yellow, white, grey or red.
            cell = shot.crop(tuple(int(v) for v in box)).resize(
                (CELL_W, CELL_H))
            r, g, b = cell.split()
            from PIL import ImageChops
            seen = _normal(ImageChops.lighter(ImageChops.lighter(r, g), b))
            if not seen:
                continue
            scores = [sum(a * t for a, t in zip(seen, d)) / len(seen)
                      for d in self.digits]
            best = max(range(10), key=scores.__getitem__)
            if scores[best] >= MATCH:
                text += str(best)
            elif text:
                return None  # a gap inside a number
        return int(text) if text else None
