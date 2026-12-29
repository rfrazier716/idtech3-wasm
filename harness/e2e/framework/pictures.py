"""Screenshot statistics and comparison (Pillow)."""

from __future__ import annotations

import io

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
