"""Read status bar numbers from a screenshot, as a player reads
them: no engine state, only pixels and the game's digit images."""

from __future__ import annotations

import io
import zipfile
from pathlib import Path

from PIL import Image, ImageChops, ImageStat


def _image(packs: Path, pattern: str, entry: str) -> Image.Image:
    """The picture as the engine would load it: the last pack
    holding it wins."""
    for pack in sorted(packs.glob(pattern), reverse=True):
        with zipfile.ZipFile(pack) as z:
            if entry in z.namelist():
                return Image.open(io.BytesIO(z.read(entry)))
    raise FileNotFoundError(f"{entry} in no pack of {packs}")


def _normal(cell: Image.Image) -> list[float]:
    stat = ImageStat.Stat(cell)
    mean, dev = stat.mean[0], stat.stddev[0]
    if dev < 8:
        return []
    return [(p - mean) / dev for p in cell.getdata()]


class Hud:
    """The status bar's numbers. `spec` is the game's "hud": where
    the fields are on the virtual screen and the digit images."""

    def __init__(self, spec: dict, packs: Path, screen=(640, 480)):
        self.spec = spec
        self.screen = screen
        self.cell = tuple(spec["cell"])
        self.digits = []
        for name in spec["digit_names"]:
            image = _image(packs, spec["pack_pattern"],
                           spec["digits"].format(name))
            image = image.convert("RGBA").resize(self.cell)
            ground = Image.new("RGBA", image.size, (0, 0, 0, 255))
            self.digits.append(
                _normal(Image.alpha_composite(ground, image).convert("L")))
        lag = _image(packs, spec["pack_pattern"], spec["lag_graph"]["image"])
        self.lag = _normal(lag.convert("L").resize((48, 48)))

    def _crop(self, shot: Image.Image, box) -> Image.Image:
        w, h = shot.size
        sw, sh = self.screen
        return shot.crop((int(box[0] * w / sw), int(box[1] * h / sh),
                          int(box[2] * w / sw), int(box[3] * h / sh)))

    def lag_graph(self, shot: Image.Image) -> float:
        """How alike the lag graph's corner is to it, -1 to 1."""
        cell = self._crop(shot, self.spec["lag_graph"]["box"])
        seen = _normal(cell.convert("L").resize((48, 48)))
        if not seen:
            return 0.0
        return sum(a * b for a, b in zip(seen, self.lag)) / len(seen)

    def read(self, shot: Image.Image, field: str) -> int | None:
        """The number shown in the field, or None for none."""
        width, height = self.cell
        top = self.spec["top"]
        text = ""
        for i in range(self.spec["digits_per_field"]):
            x = self.spec["fields"][field] + width * i
            cell = self._crop(shot, (x, top, x + width, top + height))
            # The brightest channel: digits come in several colors.
            r, g, b = cell.resize(self.cell).split()
            seen = _normal(ImageChops.lighter(ImageChops.lighter(r, g), b))
            if not seen:
                continue
            scores = [sum(a * t for a, t in zip(seen, d)) / len(seen)
                      for d in self.digits]
            best = max(range(len(scores)), key=scores.__getitem__)
            if scores[best] >= self.spec["match"]:
                text += str(best)
            elif text:
                return None  # a gap inside a number
        return int(text) if text else None
