#!/usr/bin/env python3
"""Generate t_gallery.map + t_gallery.caulk.json via caulk-mcp.

Covers #166: separate bays seen from fixed viewpoints, covering
textured walls, lighting, sky, a row of items and weapons, a
player model, and one HUD view with known health, armor and ammo.
The known HUD state is scenario-side (set health/armor/ammo, then
screenshot from the spawn viewpoint); it needs no geometry.

Layout (axis-aligned boxes, stress palette): five sealed
chambers along +X (interior x[-768,1344] y[-256,256], floor
z=0, ceiling z=320), full divider walls between them so vis and
light stay isolated per chamber (no shared openings; q3map2
light does not pass sealed brush geometry). Each chamber is a
palette color, exhibit against the north wall (y=256), viewpoint
marker slab (64x64 gray trim, top z=4) at (bay_center, -160)
facing the exhibit (yaw 90). Tour is hold-forward: between
viewpoint and exhibit the floor drops into a trim-edged pit
(y[-96,0], floor z=-64) holding a trigger_teleport; falling in
drops the player at the next chamber's viewpoint (dest origin z=36, angle 90, small landing drop) facing its exhibit. Chamber
5's pit falls back to chamber 1. No turning or strafing needed:
spawn view is chamber 1's golden, hold forward + fall is the
next golden, repeat. Spawn at (-384,-160,24), angle 90 (also
the HUD viewpoint).

Fixed viewpoints (stand at origin z=24, yaw in degrees):
  spawn/HUD  (-384, -160) yaw 90   bay 1 viewpoint (textured)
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
  2 lighting: three tall gray monoliths and a low center block;
    red and blue lights low at the west/east sides so the color
    split, falloff, and shadows read from the viewpoint in one
    frame, white high behind the center monolith, dim 60 in the
    south-west corner, no fill light.
  3 sky: ceiling opening x[256,512] y[-128,128] with a shaft to
    a sky brush at z=384, plus a sky window panel in the north
    wall (x[256,512] z[192,320]) so the sky surface reads from
    the level viewpoint; sky surface is stock OpenArena
    textures/skies/industrysky (scripts/oasky.shader: surfaceparm
    sky, q3map_sun, scrolling cloud stages), so the golden covers
    the real sky path; no light entities, sun only. The bake
    stages a vendored copy of that one shader definition in
    scripts/bake-common.shader; runtime resolves it from OA.
  4 items: eight pedestals (top z=32) along the north wall, row
    suspended (spawnflags 1) at z=56 so a viewpoint walk cannot
    consume the golden row: item_health_large, item_armor_body,
    item_health_mega, weapon_rocketlauncher, weapon_railgun,
    weapon_plasmagun, ammo_rockets, ammo_cells.
  5 player model: empty pedestal (top z=32) at (1152,128) with a
    bot-only info_player_deathmatch spawn on it, facing the
    viewpoint (angle 270). The exhibit is a real bot, not baked
    geometry: misc_model would inline MD3 frame 0 (BOTH_DEATH1)
    into BSP surfaces, exercising static geometry instead of the
    cgame player-model path a golden should cover. Scenario
    recipe: devmap t_gallery (cheats), bot_pause 1, addbot
    <name>. Spawnflags route the spawns: player spawn 3
    (initial|nobots), pedestal spawn 4 (nohumans), so the bot
    can only spawn on the pedestal. OpenArena's qagame reads
    these spawnflag bits; the ioquake3 nobots/nohumans entity
    keys (g_client.c) hang OA map load, verified by bisect. bot_pause zeroes its user
    commands every frame in BotAIStartFrame (ai_main.c), so it
    stands in idle animation through the real player-model
    rendering path. Bake with --aas; botlib needs the .aas.
"""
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
        # Floor split by the drop pit y[-96,0] on the forward
        # path from viewpoint to exhibit; pit floor z=-64, trim
        # lips on both edges, trigger_teleport inside (below).
        m.slab(f"bay{i}_floor_s", (rect[0], Y0, rect[2], -96),
               -16, 0, color, "floor")
        m.slab(f"bay{i}_floor_n", (rect[0], 0, rect[2], Y1),
               -16, 0, color, "floor")
        m.slab(f"bay{i}_pit_floor", (center - 192, -96, center + 192, 0),
               -80, -64, color, "ceiling")
        m.box(f"bay{i}_pit_wall_s", (center - 192, -104, -64),
              (center + 192, -96, 0), f"e2e/{color}_wall")
        m.box(f"bay{i}_pit_wall_n", (center - 192, 0, -64),
              (center + 192, 8, 0), f"e2e/{color}_wall")
        m.box(f"bay{i}_pit_lip_s", (center - 192, -104, 0),
              (center + 192, -96, 4), f"e2e/{color}_trim")
        m.box(f"bay{i}_pit_lip_n", (center - 192, 0, 0),
              (center + 192, 8, 4), f"e2e/{color}_trim")
        m.box(f"bay{i}_pit_wall_w", (center - 192, -96, -64),
              (center - 184, 0, 0), f"e2e/{color}_wall")
        m.box(f"bay{i}_pit_wall_e", (center + 184, -96, -64),
              (center + 192, 0, 0), f"e2e/{color}_wall")
        m.wall(f"bay{i}_wall_s",
               (rect[0], Y0 - T, 0), (rect[2], Y0, CEIL), color)
        if color == "yellow":
            # North wall with sky window x[256,512] z[128,320].
            m.wall(f"bay{i}_wall_n_w", (rect[0], Y1, 0),
                   (256, Y1 + T, CEIL), color)
            m.wall(f"bay{i}_wall_n_e", (512, Y1, 0),
                   (rect[2], Y1 + T, CEIL), color)
            m.wall(f"bay{i}_wall_n_lo", (256, Y1, 0),
                   (512, Y1 + T, 128), color)
            m.box("sky_window", (256, Y1, 128), (512, Y1 + T, CEIL),
                  "skies/industrysky")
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
                  (hx1 + T, hy1 + T, SKY_Z + 16), "skies/industrysky")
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

    # Sealed divider walls at chamber boundaries (bay 1's west
    # boundary is the vestibule, part of chamber 1): full-height
    # gray walls, no openings, so light/vis cannot bleed between
    # chambers. Teleporters below are the only way through.
    for i, (color, center) in enumerate(BAYS[1:], start=1):
        bx = center - BAY_W // 2
        m.box(f"divider{i}", (bx - 8, Y0, 0), (bx + 8, Y1, CEIL),
              "e2e/gray_wall")
    # Fall-through chain: trigger in each chamber's drop pit,
    # dest above the next chamber's viewpoint facing its exhibit.
    for i, (color, center) in enumerate(BAYS):
        m.entity(f"tele_trigger{i}", "trigger_teleport",
                 bounds=((center - 184, -96, -64),
                         (center + 184, 0, 0)),
                 properties={"target": f"tele_dest{(i + 1) % len(BAYS)}"},
                 contents="trigger", material="common/trigger")
        m.entity(f"tele_dest{i}", "misc_teleporter_dest",
                 origin=(center, -160, 36),
                 properties={"targetname": f"tele_dest{i}", "angle": 90})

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

    # Bay 2 (green, center 0): lighting exhibit. Tall monoliths
    # the red/blue side lights can split across, plus a low center
    # block catching both colors; lights in the entity section.
    for i, (bx, by, hw, hd, bz) in enumerate((
            (-96, 160, 24, 24, 192), (0, 192, 32, 24, 256),
            (96, 160, 24, 24, 192), (0, 96, 40, 24, 48))):
        m.box(f"light_block_{i}", (bx - hw, by - hd, 0),
              (bx + hw, by + hd, bz), "e2e/gray_lit")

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

    # Bay 5 (purple, center 1152): player-model pedestal with a
    # bot-only spawn on top (origin z = pedestal top 32 + 24).
    m.box("player_pedestal", (1120, 96, 0), (1184, 160, 32),
          "e2e/purple_trim")
    m.entity("bot_spawn", "info_player_deathmatch",
             origin=(1152, 128, 56),
             properties={"angle": 270, "spawnflags": 4})

    # Entities: spawn + lights.
    m.entity("spawn", "info_player_deathmatch",
             origin=(-384, -160, 28),
             properties={"angle": 90, "spawnflags": 3})
    m.light("light_vestibule", (-672, 0, 288), intensity=300)
    for i, (color, center) in enumerate(BAYS):
        if color in ("green", "yellow"):
            continue    # lighting bay is hand-lit; sky bay is sun-lit
        m.light(f"light_bay{i}_a", (center - 96, 0, 288), intensity=300)
        m.light(f"light_bay{i}_b", (center + 96, 0, 288), intensity=300)
    # Row light so weapon models do not render as silhouettes.
    m.light("light_row", (768, 160, 128), intensity=400)
    # Lighting bay: red low west, blue low east (split across the
    # monoliths from the viewpoint), white high behind center,
    # dim south-west corner. No fill.
    m.entity("light_bay2_white", "light", origin=(0, 224, 288),
             properties={"light": 350})
    m.entity("light_bay2_red", "light", origin=(-160, -32, 96),
             properties={"light": 700, "_color": "1 0.15 0.15"})
    m.entity("light_bay2_blue", "light", origin=(160, -32, 96),
             properties={"light": 700, "_color": "0.15 0.3 1"})
    m.entity("light_bay2_dim", "light", origin=(-128, -192, 96),
             properties={"light": 60})


def main():
    m = CaulkMap("t_gallery", HERE / "t_gallery.caulk.json")
    build(m)
    m.finish(
        HERE / "t_gallery.map",
        # Caulk's openarena pack does not declare these.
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
            "light": 12,
            "trigger_teleport": 5,
            "misc_teleporter_dest": 5,
        })


if __name__ == "__main__":
    main()
