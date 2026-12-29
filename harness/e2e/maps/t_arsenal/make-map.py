#!/usr/bin/env python3
"""Generate t_arsenal.map + t_arsenal.caulk.json via caulk-mcp.

Covers #157 (weapon pickup / cg_autoswitch) and #158 (fire every
weapon, ammo). Classnames verified in engine/code/game/bg_misc.c.

Layout (axis-aligned boxes, stress palette):
  Hall interior x[-128,2560] y[-384,384], floor z=0, ceiling
  z=256, gray shell. Spawn at origin, angle 0 (facing +X), origin
  z=24 so feet rest on the floor.
  Weapon line on y=0, spaced 256 apart, so holding forward from
  spawn crosses every weapon in turn:
    x=256  weapon_shotgun        (blue)
    x=512  weapon_machinegun     (gray; the machinegun pickup,
                                  after the shotgun: with
                                  cg_autoswitch 1 every newly
                                  picked weapon becomes current
                                  except this one)
    x=768  weapon_grenadelauncher (green)
    x=1024 weapon_rocketlauncher  (orange)
    x=1280 weapon_lightning       (purple)
    x=1536 weapon_railgun         (yellow)
    x=1792 weapon_plasmagun       (blue)
    x=2048 weapon_bfg             (green)
  Each weapon sits on a 128x128 trim floor pad (top z=4) in its
  color, with matching trim pilasters on both side walls, so
  position along the line reads in screenshots and recordings.
  Ammo row near the target wall at x=2304, off the weapon line
  (y = -320,-224,-128,-64,64,128,224,320, none on y=0, nearest
  64 from the center line) so the autoswitch run crosses no ammo
  first: ammo_shells, ammo_bullets, ammo_grenades, ammo_rockets,
  ammo_lightning, ammo_slugs, ammo_cells, ammo_bfg in weapon
  order, each on a 64x64 pad in its weapon's color.
  Target wall at the east end: solid orange trim panel
  x[2496,2560] y[-160,160] full height, with a yellow trim
  bullseye block x[2480,2496] y[-64,64] z[64,192] proud of it.
"""
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from caulk_map import CaulkMap  # noqa: E402

HALL = (-128, -384, 2560, 384)      # interior rect
CEIL = 256
# (classname, x, pad color) in pickup order along +X.
WEAPONS = (
    ("weapon_shotgun", 256, "blue"),
    ("weapon_machinegun", 512, "gray"),
    ("weapon_grenadelauncher", 768, "green"),
    ("weapon_rocketlauncher", 1024, "orange"),
    ("weapon_lightning", 1280, "purple"),
    ("weapon_railgun", 1536, "yellow"),
    ("weapon_plasmagun", 1792, "blue"),
    ("weapon_bfg", 2048, "green"),
)
# Ammo for each weapon above, same order, row at AMMO_X.
AMMO = ("ammo_shells", "ammo_bullets", "ammo_grenades",
        "ammo_rockets", "ammo_lightning", "ammo_slugs",
        "ammo_cells", "ammo_bfg")
AMMO_X = 2304
AMMO_Y = (-320, -224, -128, -64, 64, 128, 224, 320)


def build(m):
    x0, y0, x1, y1 = HALL
    m.room("hall", HALL, "gray", z_ceil=CEIL)

    # Per-weapon floor pad + side-wall pilasters in weapon color.
    for classname, wx, color in WEAPONS:
        tag = classname.removeprefix("weapon_")
        m.slab(f"pad_{tag}", (wx - 64, -64, wx + 64, 64), 0, 4,
               color, "trim")
        for side, py in (("s", y0), ("n", y1 - 16)):
            m.box(f"pilaster_{tag}_{side}",
                  (wx - 16, py, 0), (wx + 16, py + 16, CEIL),
                  f"e2e/{color}_trim")

    # Ammo pads near the target wall, off the weapon line.
    for classname, ay, (_, _, color) in zip(AMMO, AMMO_Y, WEAPONS):
        tag = classname.removeprefix("ammo_")
        m.slab(f"ammo_pad_{tag}",
               (AMMO_X - 32, ay - 32, AMMO_X + 32, ay + 32), 0, 4,
               color, "floor")

    # Target wall: orange trim panel + yellow bullseye, solid.
    m.box("target_panel", (2496, -160, 0), (x1, 160, CEIL),
          "e2e/orange_trim")
    m.box("target_bullseye", (2480, -64, 64), (2496, 64, 192),
          "e2e/yellow_trim")

    # Entities.
    m.spawn("spawn", (0, 0, 24), angle=0)
    for classname, wx, _ in WEAPONS:
        tag = classname.removeprefix("weapon_")
        m.entity(f"weapon_{tag}", classname, origin=(wx, 0, 24))
    for classname, ay in zip(AMMO, AMMO_Y):
        tag = classname.removeprefix("ammo_")
        m.entity(f"ammo_{tag}", classname, origin=(AMMO_X, ay, 24))
    for i, lx in enumerate((0, 512, 1024, 1536, 2048, 2432)):
        m.light(f"light_{i}", (lx, 0, 224), intensity=300)


def main():
    m = CaulkMap("t_arsenal", HERE / "t_arsenal.caulk.json")
    build(m)
    census = {"worldspawn": 1, "info_player_deathmatch": 1, "light": 6}
    for classname, _, _ in WEAPONS:
        census[classname] = 1
    for classname in AMMO:
        census[classname] = 1
    m.finish(
        HERE / "t_arsenal.map",
        # Caulk's openarena pack declares weapon_shotgun,
        # weapon_rocketlauncher, weapon_lightning, weapon_railgun,
        # ammo_rockets and ammo_slugs, but not these ten.
        allow_unknown={
            "weapon_machinegun", "weapon_grenadelauncher",
            "weapon_plasmagun", "weapon_bfg",
            "ammo_shells", "ammo_bullets", "ammo_grenades",
            "ammo_lightning", "ammo_cells", "ammo_bfg",
        },
        expect_census=census)


if __name__ == "__main__":
    main()
