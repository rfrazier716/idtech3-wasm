#!/usr/bin/env python3
"""Generate t_gallery.map + t_gallery.caulk.json via caulk-mcp.

Covers #166: separate bays seen from fixed viewpoints, covering
textured walls, lighting, sky, a row of items and weapons, a
player model, and one HUD view with known health, armor and ammo.
The known HUD state is scenario-side (set health/armor/ammo, then
screenshot from the spawn viewpoint); it needs no geometry.

Layout (axis-aligned boxes, stress palette): five chambers
stacked like a staircase, chamber i offset y +96*i and floor
z -384*i, each interior x[-192,192] y[-352,256] relative to its
origin, ceiling z=320 relative, exhibit against the north wall
(y=256), viewpoint marker slab (64x64 gray trim, top z=4) at
(0,-160) facing the exhibit (yaw 90).

Tour is hold-forward and falls through, no teleporters between
chambers: between viewpoint and exhibit the floor drops into a
trim-edged pit (y[-144,-32], wide
  enough that walking speed cannot bridge it, with a 32-unit
  curb on its north edge the falling player bumps into) that is the mouth of a shaft down
to the chamber below. The shaft's north wall (inner face y=-32)
stops the player's walking momentum, so the fall is straight
down the shaft, through the arrival hole in the lower
chamber's ceiling (y[-240,-128] relative to it), landing at
its viewpoint facing its exhibit. Horizontal velocity is only
walking speed and the shaft wall zeroes it, so there is no
teleporter exit spit to fly with: release forward after a
fall and ground friction stops the player at the viewpoint;
hold it and the tour continues walk, fall, land, walk, fall.
Chamber 5's pit holds the one teleporter, back to the rear of
chamber 1 (dest (0,-288,24)); its exit spit plus friction
stops at chamber 1's viewpoint, closing the loop.

Isolation tradeoff: chambers are sealed except the shaft, so
some light bleeds through the pit/arrival hole between
neighbors. The shaft walls baffle most of it; exhibits are far
from the hole.

Spawn at (0,-160,28) angle 90 (chamber 1 viewpoint, also the
HUD viewpoint).

Fixed viewpoints (stand at origin z=24 relative, yaw 90):
  bay 1  (0, -160)   z=24     textured walls (blue)
  bay 2  (0, -64)    z=-360   lighting (green)
  bay 3  (0, 32)     z=-744   sky (yellow)
  bay 4  (0, 128)    z=-1128  items/weapons row (orange)
  bay 5  (0, 224)    z=-1512  player model (purple)

Bay contents:
  1 textured: palette wall bands, trim stripe boxes on the north
    wall at z=64/160/256, three trim pillars, a three-step
    platform. Flat $whiteimage shaders are our texture.
  2 lighting: three tall gray monoliths and a low center block;
    red and blue lights low at the west/east sides so the color
    split, falloff, and shadows read from the viewpoint in one
    frame, white high behind the center monolith, dim 60 in the
    south-west corner, no fill light. Monoliths use lightmapped
    e2e/gray_lit; palette shaders are unlit rgbGen const.
  3 sky: ceiling opening x[-128,128] y[-128,128] with a shaft to
    a sky brush at z=384 relative, plus a sky window panel in
    the north wall (x[-128,128] z[128,320]) so the sky surface
    reads from the level viewpoint; sky surface is stock
    OpenArena textures/skies/industrysky (scripts/oasky.shader:
    surfaceparm sky, q3map_sun, scrolling cloud stages), so the
    golden covers the real sky path; no light entities, sun
    only. The bake stages a vendored copy of that one shader
    definition in scripts/bake-common.shader; runtime resolves
    it from OA.
  4 items: eight pedestals (top z=32) along the north wall, row
    suspended (spawnflags 1) at z=56 so a viewpoint walk cannot
    consume the golden row: item_health_large, item_armor_body,
    item_health_mega, weapon_rocketlauncher, weapon_railgun,
    weapon_plasmagun, ammo_rockets, ammo_cells.
  5 player model: empty pedestal (top z=32) at (0,128) relative
    with a bot-only info_player_deathmatch spawn on it, facing
    the viewpoint (angle 270). The exhibit is a real bot, not
    baked geometry: misc_model would inline MD3 frame 0
    (BOTH_DEATH1) into BSP surfaces, exercising static geometry
    instead of the cgame player-model path a golden should
    cover. Scenario recipe: devmap t_gallery (cheats),
    bot_pause 1, addbot <name>. Spawnflags route the spawns:
    player spawn 3 (initial|nobots), pedestal spawn 4
    (nohumans), so the bot can only spawn on the pedestal.
    OpenArena's qagame reads these spawnflag bits; the
    ioquake3 nobots/nohumans entity keys (g_client.c) hang OA
    map load, verified by bisect. bot_pause zeroes its user
    commands every frame in BotAIStartFrame (ai_main.c), so it
    stands in idle animation through the real player-model
    rendering path. Bake with --aas; botlib needs the .aas.
"""
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from caulk_map import CaulkMap  # noqa: E402

X0, X1 = -192, 192           # chamber interior x span
Y0, Y1 = -352, 256           # chamber interior y span (relative)
CEIL = 320
T = 16                       # wall thickness
DY, DZ = 96, -384            # per-chamber staircase offset
BAYS = ["blue", "green", "yellow", "orange", "purple"]
PIT = (-144, -32)             # pit/shaft y span (relative)
ARRIVE = (-240, -128)        # ceiling arrival hole y span (relative)


def origin(i):
    return i * DY, i * DZ


def wall(m, bid, lo, hi, color, oz):
    """Wall box with palette bands split at z=128 relative.

    caulk_map.wall splits at absolute z=128, wrong for stacked
    chambers below z=0, so gallery splits relative to oz.
    """
    x0, y0, z0 = lo
    x1, y1, z1 = hi
    split = oz + 128
    if z0 < split < z1:
        m.box(f"{bid}_lo", (x0, y0, z0), (x1, y1, split),
              f"e2e/{color}_wall")
        m.box(f"{bid}_hi", (x0, y0, split), (x1, y1, z1),
              f"e2e/{color}_upper")
    else:
        band = "wall" if z1 <= split else "upper"
        m.box(bid, lo, hi, f"e2e/{color}_{band}")


def chamber(m, i, color):
    oy, oz = origin(i)
    y0, y1 = Y0 + oy, Y1 + oy
    ceil = oz + CEIL
    # Floor split by the drop pit; north floor resumes at pit edge.
    m.slab(f"bay{i}_floor_s", (X0, y0, X1, PIT[0] + oy),
           oz - 16, oz, color, "floor")
    m.slab(f"bay{i}_floor_n", (X0, PIT[1] + oy, X1, y1),
           oz - 16, oz, color, "floor")
    # Trim lips on both pit edges.
    m.box(f"bay{i}_pit_lip_s", (X0, PIT[0] - 8 + oy, oz),
          (X1, PIT[0] + oy, oz + 4), f"e2e/{color}_trim")
    # North curb, 32 tall: too high to step up from the fall,
    # so the player bumps it and slides down the shaft.
    m.box(f"bay{i}_pit_lip_n", (X0, PIT[1] + oy, oz),
          (X1, PIT[1] + 16 + oy, oz + 32), f"e2e/{color}_trim")
    if i < len(BAYS) - 1:
        # Shaft walls from this floor down to the ceiling of the
        # chamber below (its top is oz-64). The north wall's
        # inner face at y=-32 stops walking momentum; the fall
        # is straight down through the arrival hole below.
        m.box(f"bay{i}_shaft_n", (X0, PIT[1] + oy, oz - 64),
              (X1, PIT[1] + 16 + oy, oz), f"e2e/{color}_wall")
        m.box(f"bay{i}_shaft_s", (X0, PIT[0] - 16 + oy, oz - 64),
              (X1, PIT[0] + oy, oz), f"e2e/{color}_wall")
        m.box(f"bay{i}_shaft_w", (X0 - T, PIT[0] - 16 + oy, oz - 64),
              (X0, PIT[1] + 16 + oy, oz), f"e2e/{color}_wall")
        m.box(f"bay{i}_shaft_e", (X1, PIT[0] - 16 + oy, oz - 64),
              (X1 + T, PIT[1] + 16 + oy, oz), f"e2e/{color}_wall")
    else:
        # Last chamber: pit floor + walls, teleporter inside.
        m.slab(f"bay{i}_pit_floor", (X0, PIT[0] + oy, X1, PIT[1] + oy),
               oz - 80, oz - 64, color, "ceiling")
        m.box(f"bay{i}_pit_wall_s", (X0, PIT[0] - 8 + oy, oz - 64),
              (X1, PIT[0] + oy, oz), f"e2e/{color}_wall")
        m.box(f"bay{i}_pit_wall_n", (X0, PIT[1] + oy, oz - 64),
              (X1, PIT[1] + 8 + oy, oz), f"e2e/{color}_wall")
        m.box(f"bay{i}_pit_wall_w", (X0 - T, PIT[0] + oy, oz - 64),
              (X0, PIT[1] + oy, oz), f"e2e/{color}_wall")
        m.box(f"bay{i}_pit_wall_e", (X1, PIT[0] + oy, oz - 64),
              (X1 + T, PIT[1] + oy, oz), f"e2e/{color}_wall")
    # Ceiling: chamber 0 sealed (sky chamber handled below);
    # others have the arrival hole from the shaft above.
    if color == "yellow":
        # Arrival hole y[-192,-128], sky opening x[-128,128]
        # y[-128,128], shaft walls up to the sky brush.
        m.slab(f"bay{i}_ceiling_s", (X0, y0, X1, ARRIVE[0] + oy),
               ceil, ceil + 16, color, "ceiling")
        m.slab(f"bay{i}_ceiling_w", (X0, ARRIVE[1] + oy, -128, y1),
               ceil, ceil + 16, color, "ceiling")
        m.slab(f"bay{i}_ceiling_e", (128, ARRIVE[1] + oy, X1, y1),
               ceil, ceil + 16, color, "ceiling")
        m.slab(f"bay{i}_ceiling_n", (-128, 128 + oy, 128, y1),
               ceil, ceil + 16, color, "ceiling")
        sky_z = oz + 384
        m.box("sky_shaft_w", (-128 - T, -128 - T + oy, ceil),
              (-128, 128 + T + oy, sky_z), "e2e/yellow_upper")
        m.box("sky_shaft_e", (128, -128 - T + oy, ceil),
              (128 + T, 128 + T + oy, sky_z), "e2e/yellow_upper")
        m.box("sky_shaft_s", (-128, -128 - T + oy, ceil),
              (128, -128 + oy, sky_z), "e2e/yellow_upper")
        m.box("sky_shaft_n", (-128, 128 + oy, ceil),
              (128, 128 + T + oy, sky_z), "e2e/yellow_upper")
        m.box("sky_brush", (-128 - T, -128 - T + oy, sky_z),
              (128 + T, 128 + T + oy, sky_z + 16), "skies/industrysky")
    elif i == 0:
        m.slab(f"bay{i}_ceiling", (X0, y0, X1, y1),
               ceil, ceil + 16, color, "ceiling")
    else:
        m.slab(f"bay{i}_ceiling_s", (X0, y0, X1, ARRIVE[0] + oy),
               ceil, ceil + 16, color, "ceiling")
        m.slab(f"bay{i}_ceiling_n", (X0, ARRIVE[1] + oy, X1, y1),
               ceil, ceil + 16, color, "ceiling")
    # Walls. North wall of the sky chamber carries the sky window.
    wall(m, f"bay{i}_wall_s", (X0 - T, y0 - T, oz), (X1 + T, y0, ceil),
         color, oz)
    if color == "yellow":
        wall(m, f"bay{i}_wall_n_w", (X0 - T, y1, oz), (-128, y1 + T, ceil),
             color, oz)
        wall(m, f"bay{i}_wall_n_e", (128, y1, oz), (X1 + T, y1 + T, ceil),
             color, oz)
        wall(m, f"bay{i}_wall_n_lo", (-128, y1, oz),
             (128, y1 + T, oz + 128), color, oz)
        m.box("sky_window", (-128, y1, oz + 128), (128, y1 + T, ceil),
              "skies/industrysky")
    else:
        wall(m, f"bay{i}_wall_n", (X0 - T, y1, oz), (X1 + T, y1 + T, ceil),
             color, oz)
    wall(m, f"bay{i}_wall_w", (X0 - T, y0, oz), (X0, y1, ceil), color, oz)
    wall(m, f"bay{i}_wall_e", (X1, y0, oz), (X1 + T, y1, ceil), color, oz)
    # Viewpoint marker slab.
    m.slab(f"bay{i}_viewpoint", (-32, -192 + oy, 32, -128 + oy),
           oz, oz + 4, "gray", "trim")


def build(m):
    for i, color in enumerate(BAYS):
        chamber(m, i, color)

    # Return teleporter: chamber 5 pit -> rear of chamber 1.
    oy, oz = origin(len(BAYS) - 1)
    m.entity("tele_trigger", "trigger_teleport",
             bounds=((X0, PIT[0] + oy, oz - 64), (X1, PIT[1] + oy, oz)),
             properties={"target": "tele_dest"},
             contents="trigger", material="common/trigger")
    m.entity("tele_dest", "misc_teleporter_dest",
             origin=(0, -288, 24),
             properties={"targetname": "tele_dest", "angle": 90})

    # Bay 1 (blue): textured walls exhibit.
    oy, oz = origin(0)
    for i, px in enumerate((-128, 0, 128)):
        m.box(f"tex_pillar_{i}", (px - 16, 192 + oy, oz),
              (px + 16, 224 + oy, oz + CEIL), "e2e/blue_trim")
    for i, z in enumerate((64, 160, 256)):
        m.box(f"tex_stripe_{i}", (-176, 240 + oy, oz + z - 8),
              (176, 256 + oy, oz + z + 8), "e2e/blue_trim")
    for i, (sy, sz) in enumerate(((64, 16), (96, 32), (128, 48))):
        m.box(f"tex_step_{i}", (-64, sy + oy, oz),
              (64, sy + 32 + oy, oz + sz),
              "e2e/blue_wall" if i % 2 == 0 else "e2e/blue_trim")

    # Bay 2 (green): lighting exhibit monoliths.
    oy, oz = origin(1)
    for i, (bx, by, hw, hd, bz) in enumerate((
            (-96, 160, 24, 24, 192), (0, 192, 32, 24, 256),
            (96, 160, 24, 24, 192), (0, 96, 40, 24, 48))):
        m.box(f"light_block_{i}", (bx - hw, by - hd + oy, oz),
              (bx + hw, by + hd + oy, oz + bz), "e2e/gray_lit")

    # Bay 4 (orange): item/weapon row pedestals.
    oy, oz = origin(3)
    row = ("item_health_large", "item_armor_body", "item_health_mega",
           "weapon_rocketlauncher", "weapon_railgun",
           "weapon_plasmagun", "ammo_rockets", "ammo_cells")
    for i, classname in enumerate(row):
        px = -168 + i * 48
        m.box(f"row_pedestal_{i}", (px - 16, 176 + oy, oz),
              (px + 16, 208 + oy, oz + 32), "e2e/orange_trim")
        m.entity(f"row_{i}", classname, origin=(px, 192 + oy, oz + 56),
                 properties={"spawnflags": 1})

    # Bay 5 (purple): player-model pedestal, bot-only spawn.
    oy, oz = origin(4)
    m.box("player_pedestal", (-32, 96 + oy, oz), (32, 160 + oy, oz + 32),
          "e2e/purple_trim")
    m.entity("bot_spawn", "info_player_deathmatch",
             origin=(0, 128 + oy, oz + 56),
             properties={"angle": 270, "spawnflags": 4})

    # Entities: spawn + lights.
    m.entity("spawn", "info_player_deathmatch",
             origin=(0, -160, 28),
             properties={"angle": 90, "spawnflags": 3})
    for i, color in enumerate(BAYS):
        if color in ("green", "yellow"):
            continue    # lighting bay hand-lit; sky bay sun-lit
        oy, oz = origin(i)
        m.light(f"light_bay{i}_a", (-96, oy, oz + 288), intensity=300)
        m.light(f"light_bay{i}_b", (96, oy, oz + 288), intensity=300)
    oy, oz = origin(3)
    m.light("light_row", (0, 160 + oy, oz + 128), intensity=400)
    # Lighting bay lights.
    oy, oz = origin(1)
    m.entity("light_bay2_white", "light", origin=(0, 224 + oy, oz + 288),
             properties={"light": 350})
    m.entity("light_bay2_red", "light", origin=(-160, -32 + oy, oz + 96),
             properties={"light": 700, "_color": "1 0.15 0.15"})
    m.entity("light_bay2_blue", "light", origin=(160, -32 + oy, oz + 96),
             properties={"light": 700, "_color": "0.15 0.3 1"})
    m.entity("light_bay2_dim", "light", origin=(-128, -192 + oy, oz + 96),
             properties={"light": 60})


def main():
    m = CaulkMap("t_gallery", HERE / "t_gallery.caulk.json")
    build(m)
    m.finish(
        HERE / "t_gallery.map",
        allow_unknown={"weapon_plasmagun", "ammo_cells"},
        expect_census={
            "worldspawn": 1,
            "info_player_deathmatch": 2,
            "item_health_large": 1,
            "item_armor_body": 1,
            "item_health_mega": 1,
            "weapon_rocketlauncher": 1,
            "weapon_railgun": 1,
            "weapon_plasmagun": 1,
            "ammo_rockets": 1,
            "ammo_cells": 1,
            "light": 11,
            "trigger_teleport": 1,
            "misc_teleporter_dest": 1,
        })


if __name__ == "__main__":
    main()
