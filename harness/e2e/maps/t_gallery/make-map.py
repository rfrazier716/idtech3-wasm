#!/usr/bin/env python3
"""Generate t_gallery.map + t_gallery.caulk.json via caulk-mcp.

Covers #166: separate bays seen from fixed viewpoints, covering
textured walls, lighting, sky, a row of items and weapons, a
player model, and one HUD view with known health, armor and ammo.
The known HUD state is scenario-side (set health/armor/ammo, then
screenshot from the spawn viewpoint); it needs no geometry.

Layout (axis-aligned boxes, stress palette): one hall, interior
x[-768,1344] y[-256,256], floor z=0, ceiling z=320, five bays
384 wide along +X, each a palette color, exhibits against the
north wall (y=256), viewpoint marker slab (64x64 gray trim, top
z=4) at (bay_center, -160). Spawn at (-672,0,24), angle 0,
facing +X into bay 1; that spawn view is also the HUD viewpoint.

Fixed viewpoints (stand at origin z=24, yaw in degrees):
  spawn/HUD  (-672, 0)    yaw 0    hall vista into bay 1
  bay 1      (-384, -160) yaw 90   textured walls (blue)
  bay 2      (0, -160)    yaw 90   lighting (green)
  bay 3      (384, -160)  yaw 90   sky opening overhead (yellow);
             also (384, 0) yaw 0 pitched up for the sky itself
  bay 4      (768, -160)  yaw 90   items/weapons row (orange)
  bay 5      (1152, -160) yaw 90   player model (purple)

Bay contents:
  1 textured: palette wall bands, trim stripe boxes on the north
    wall at z=64/160/256, three trim pillars, a three-step
    platform. Flat $whiteimage shaders are our texture.
  2 lighting: shadow-casting blocks under four lights of varied
    intensity/color (white 600, red _color, blue _color, dim 60)
    and no fill light, so falloff and shadows read.
  3 sky: ceiling opening x[256,512] y[-128,128] with a shaft to
    a sky brush at z=384, plus a sky window panel in the north
    wall (x[256,512] z[192,320]) so the sky surface reads from
    the level viewpoint (textures/e2e/sky: surfaceparm sky,
    q3map_sun, skyparms); no light entities, sun only.
  4 items: eight pedestals (top z=32) along the north wall, row
    suspended (spawnflags 1) at z=56 so a viewpoint walk cannot
    consume the golden row: item_health_large, item_armor_body,
    item_health_mega, weapon_rocketlauncher, weapon_railgun,
    weapon_plasmagun, ammo_rockets, ammo_cells.
  5 player model: OpenArena sarge assembled from three misc_model
    parts (lower/upper/head.md3) on a pedestal (top z=32) at
    (1152,128), facing the viewpoint (angle 270). q3map2 bakes
    MD3 frame 0 only (the frame key is range-checked but geometry
    is frame 0; verified by identical BSP bounds), and frame 0 of
    a Q3 player model is BOTH_DEATH1, so the figure is in the
    death-start pose, not standing. Part origins use the frame-0
    tag offsets (tag_torso, tag_head) rotated by the yaw. Bake
    needs the model+skin files staged; see bake-assets.txt.
"""
import math
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from caulk_map import CaulkMap  # noqa: E402

X0, X1 = -768, 1344          # hall interior x span
Y0, Y1 = -256, 256           # hall interior y span
CEIL = 320
T = 16                       # wall thickness
BAY_W = 384
BAYS = [("blue", -384), ("green", 0), ("yellow", 384),
        ("orange", 768), ("purple", 1152)]   # (color, center x)
SKY_HOLE = (256, -128, 512, 128)             # bay 3 ceiling opening
SKY_Z = 384                                  # sky brush underside


def bay_rect(center):
    return (center - BAY_W // 2, Y0, center + BAY_W // 2, Y1)


def build(m):
    # Floors, ceilings, long walls: one color segment per bay.
    # The westmost 192 units (spawn vestibule) are gray.
    m.slab("vestibule_floor", (X0, Y0, -576, Y1), -16, 0, "gray", "floor")
    m.slab("vestibule_ceiling", (X0, Y0, -576, Y1), CEIL, CEIL + 16,
           "gray", "ceiling")
    m.wall("vestibule_wall_s", (X0, Y0 - T, 0), (-576, Y0, CEIL), "gray")
    m.wall("vestibule_wall_n", (X0, Y1, 0), (-576, Y1 + T, CEIL), "gray")
    for i, (color, center) in enumerate(BAYS):
        rect = bay_rect(center)
        m.slab(f"bay{i}_floor", rect, -16, 0, color, "floor")
        m.wall(f"bay{i}_wall_s",
               (rect[0], Y0 - T, 0), (rect[2], Y0, CEIL), color)
        if color == "yellow":
            # North wall with sky window x[256,512] z[192,320].
            m.wall(f"bay{i}_wall_n_w", (rect[0], Y1, 0),
                   (256, Y1 + T, CEIL), color)
            m.wall(f"bay{i}_wall_n_e", (512, Y1, 0),
                   (rect[2], Y1 + T, CEIL), color)
            m.wall(f"bay{i}_wall_n_lo", (256, Y1, 0),
                   (512, Y1 + T, 192), color)
            m.box("sky_window", (256, Y1, 192), (512, Y1 + T, CEIL),
                  "e2e/sky")
        else:
            m.wall(f"bay{i}_wall_n",
                   (rect[0], Y1, 0), (rect[2], Y1 + T, CEIL), color)
        if color == "yellow":
            hx0, hy0, hx1, hy1 = SKY_HOLE
            # Ceiling in four slabs around the sky opening, shaft
            # walls up to the sky brush, sky brush sealing the top.
            m.slab("bay2_ceiling_w", (rect[0], Y0, hx0, Y1),
                   CEIL, CEIL + 16, color, "ceiling")
            m.slab("bay2_ceiling_e", (hx1, Y0, rect[2], Y1),
                   CEIL, CEIL + 16, color, "ceiling")
            m.slab("bay2_ceiling_s", (hx0, Y0, hx1, hy0),
                   CEIL, CEIL + 16, color, "ceiling")
            m.slab("bay2_ceiling_n", (hx0, hy1, hx1, Y1),
                   CEIL, CEIL + 16, color, "ceiling")
            m.box("sky_shaft_w", (hx0 - T, hy0 - T, CEIL),
                  (hx0, hy1 + T, SKY_Z), "e2e/yellow_upper")
            m.box("sky_shaft_e", (hx1, hy0 - T, CEIL),
                  (hx1 + T, hy1 + T, SKY_Z), "e2e/yellow_upper")
            m.box("sky_shaft_s", (hx0, hy0 - T, CEIL),
                  (hx1, hy0, SKY_Z), "e2e/yellow_upper")
            m.box("sky_shaft_n", (hx0, hy1, CEIL),
                  (hx1, hy1 + T, SKY_Z), "e2e/yellow_upper")
            m.box("sky_brush", (hx0 - T, hy0 - T, SKY_Z),
                  (hx1 + T, hy1 + T, SKY_Z + 16), "e2e/sky")
        else:
            m.slab(f"bay{i}_ceiling", rect, CEIL, CEIL + 16,
                   color, "ceiling")
        # Viewpoint marker slab.
        m.slab(f"bay{i}_viewpoint",
               (center - 32, -192, center + 32, -128), 0, 4,
               "gray", "trim")

    # End walls.
    m.wall("hall_wall_w", (X0 - T, Y0 - T, 0), (X0, Y1 + T, CEIL), "gray")
    m.wall("hall_wall_e", (X1, Y0 - T, 0), (X1 + T, Y1 + T, CEIL), "purple")

    # Divider arches at bay boundaries: pillar pair + lintel in
    # the east bay's trim color, framing each viewpoint vista.
    for i, (color, center) in enumerate(BAYS):
        bx = center - BAY_W // 2
        for side, py in (("s", Y0 + 32), ("n", Y1 - 32)):
            m.box(f"arch{i}_pillar_{side}",
                  (bx - 16, py - 16, 0), (bx + 16, py + 16, CEIL),
                  f"e2e/{color}_trim")
        m.box(f"arch{i}_lintel", (bx - 16, Y0, 256), (bx + 16, Y1, CEIL),
              f"e2e/{color}_trim")

    # Bay 1 (blue, center -384): textured walls exhibit.
    for i, px in enumerate((-512, -384, -256)):
        m.box(f"tex_pillar_{i}", (px - 16, 192, 0), (px + 16, 224, CEIL),
              "e2e/blue_trim")
    for i, z in enumerate((64, 160, 256)):
        m.box(f"tex_stripe_{i}", (-560, 240, z - 8), (-208, 256, z + 8),
              "e2e/blue_trim")
    for i, (sy, sz) in enumerate(((64, 16), (96, 32), (128, 48))):
        m.box(f"tex_step_{i}", (-448, sy, 0), (-320, sy + 32, sz),
              "e2e/blue_wall" if i % 2 == 0 else "e2e/blue_trim")

    # Bay 2 (green, center 0): lighting exhibit. Shadow blocks at
    # varied heights; lights placed in the entity section.
    for i, (bx, by, bz) in enumerate(((-96, 128, 192), (0, 64, 128),
                                      (96, 160, 256), (-32, -32, 64))):
        m.box(f"light_block_{i}", (bx - 24, by - 24, 0),
              (bx + 24, by + 24, bz), "e2e/gray_wall")

    # Bay 4 (orange, center 768): item/weapon row pedestals.
    row = ("item_health_large", "item_armor_body", "item_health_mega",
           "weapon_rocketlauncher", "weapon_railgun",
           "weapon_plasmagun", "ammo_rockets", "ammo_cells")
    for i, classname in enumerate(row):
        px = 768 - 168 + i * 48
        m.box(f"row_pedestal_{i}", (px - 16, 176, 0), (px + 16, 208, 32),
              "e2e/orange_trim")
        m.entity(f"row_{i}", classname, origin=(px, 192, 56),
                 properties={"spawnflags": 1})

    # Bay 5 (purple, center 1152): player model pedestal + sarge.
    m.box("player_pedestal", (1120, 96, 0), (1184, 160, 32),
          "e2e/purple_trim")
    yaw = math.radians(270)          # face -Y, toward viewpoint
    def rot(dx, dy):
        return (dx * math.cos(yaw) - dy * math.sin(yaw),
                dx * math.sin(yaw) + dy * math.cos(yaw))
    # Frame-0 tag offsets measured from the MD3s: lower tag_torso
    # (5.5,0,6.33), upper tag_head (-8.48,0.65,14.05). Lower frame
    # 0 spans z[-13.9,10.4]; origin z=42 puts its lowest vertex
    # 4 units into the pedestal top so the figure reads grounded.
    base = (1152, 128, 42)
    tx, ty = rot(5.5, 0)
    upper = (base[0] + tx, base[1] + ty, base[2] + 6.33)
    hx, hy = rot(-8.48, 0.65)
    head = (upper[0] + hx, upper[1] + hy, upper[2] + 14.05)
    for part, origin in (("lower", base), ("upper", upper),
                         ("head", head)):
        m.entity(f"player_{part}", "misc_model",
                 origin=tuple(round(v, 2) for v in origin),
                 properties={
                     "model": f"models/players/sarge/{part}.md3",
                     "angle": 270})

    # Entities: spawn + lights.
    m.spawn("spawn", (-672, 0, 24), angle=0)
    m.light("light_vestibule", (-672, 0, 288), intensity=300)
    for i, (color, center) in enumerate(BAYS):
        if color in ("green", "yellow"):
            continue    # lighting bay is hand-lit; sky bay is sun-lit
        m.light(f"light_bay{i}_a", (center - 96, 0, 288), intensity=300)
        m.light(f"light_bay{i}_b", (center + 96, 0, 288), intensity=300)
    # Row light so weapon models do not render as silhouettes.
    m.light("light_row", (768, 160, 128), intensity=400)
    # Lighting bay: bright white, red, blue, dim.
    m.entity("light_bay2_white", "light", origin=(-128, 128, 288),
             properties={"light": 350})
    m.entity("light_bay2_red", "light", origin=(160, 0, 160),
             properties={"light": 500, "_color": "1 0.15 0.15"})
    m.entity("light_bay2_blue", "light", origin=(-160, -128, 160),
             properties={"light": 500, "_color": "0.15 0.3 1"})
    m.entity("light_bay2_dim", "light", origin=(-128, -192, 128),
             properties={"light": 60})


def main():
    m = CaulkMap("t_gallery", HERE / "t_gallery.caulk.json")
    build(m)
    m.finish(
        HERE / "t_gallery.map",
        # Caulk's openarena pack does not declare these.
        allow_unknown={"weapon_plasmagun", "ammo_cells",
                       "misc_model"},
        expect_census={
            "worldspawn": 1,
            "info_player_deathmatch": 1,
            "item_health_large": 1,
            "item_armor_body": 1,
            "item_health_mega": 1,
            "weapon_rocketlauncher": 1,
            "weapon_railgun": 1,
            "weapon_plasmagun": 1,
            "ammo_rockets": 1,
            "ammo_cells": 1,
            "misc_model": 3,
            "light": 12,
        })


if __name__ == "__main__":
    main()
