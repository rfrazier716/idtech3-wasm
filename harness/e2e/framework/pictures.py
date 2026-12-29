"""Screenshot statistics and comparison (Pillow)."""

from __future__ import annotations

import io
import math

from PIL import Image, ImageChops

# A channel step a viewer would not notice, and above the noise
# of the software rasterizer.
NOTICEABLE = 24


def load(png: bytes) -> Image.Image:
    return Image.open(io.BytesIO(png)).convert("RGB")


def fraction(image: Image.Image, test) -> float:
    data = image.getdata()
    return sum(1 for px in data if test(px)) / len(data)


def lit(image: Image.Image) -> float:
    return fraction(image, lambda p: max(p) > NOTICEABLE)


def white(image: Image.Image) -> float:
    return fraction(image, lambda p: min(p) > 230)


def changed(a: Image.Image, b: Image.Image) -> float:
    """Fraction of pixels that differ noticeably."""
    if a.size != b.size:
        return 1.0
    return fraction(ImageChops.difference(a, b),
                    lambda p: max(p) > NOTICEABLE)


def difference(a: Image.Image, b: Image.Image) -> Image.Image:
    """The difference, brightened so a person can find it."""
    return ImageChops.difference(a, b.resize(a.size)).point(
        lambda v: min(255, v * 4))


def left_turn_degrees(before, after) -> tuple[int, float]:
    """How far the view turned left between two pictures of a
    standing player, and how well that angle explains them
    (correlation, 1 is exact). A pure yaw moves every pixel by
    a known perspective mapping, so each whole angle is tried.
    Only the band above the weapon and HUD is compared. The
    focal length is half the width (cg_fov 90), or two thirds
    of the height where a wide screen keeps the vertical view."""
    w = 200
    h = round(w * before.height / before.width)
    old = before.convert("L").resize((w, h)).tobytes()
    new = after.convert("L").resize((w, h)).tobytes()
    cx, cy = (w - 1) / 2, (h - 1) / 2
    best = (0, -1.0)
    for f in {w / 2, max(w / 2, h * 2 / 3)}:
        for deg in range(0, 76):
            sin, cos = math.sin(math.radians(deg)), math.cos(math.radians(deg))
            columns = []
            for x in range(w):
                u = x - cx
                ahead = u * sin + f * cos
                if ahead > 0:
                    ox = f * (u * cos - f * sin) / ahead + cx
                    if -0.5 < ox < w - 0.5:
                        columns.append((x, round(ox), f / ahead))
            pairs = [(new[y * w + x], old[round((y - cy) * k + cy) * w + ox])
                     for x, ox, k in columns
                     for y in range(int(h * 0.15), int(h * 0.55))
                     if -0.5 < (y - cy) * k + cy < h - 0.5]
            if len(pairs) < w * h * 0.08:
                continue
            a, b = zip(*pairs)
            ma, mb = sum(a) / len(a), sum(b) / len(b)
            cov = sum((p - ma) * (q - mb) for p, q in pairs)
            var = sum((p - ma) ** 2 for p in a) * sum((q - mb) ** 2 for q in b)
            match = cov / math.sqrt(var) if var else 0.0
            if match > best[1]:
                best = (deg, match)
    return best
