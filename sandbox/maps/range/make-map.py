#!/usr/bin/env python3
"""Generate range.map + range.caulk.json via caulk-mcp.

The sandbox firing range: one closed, axis-aligned interior, no
skybox, no liquids, no curved patches. Quake units, +X forward
from spawn, +Y left, +Z up, main floor z=0, wall thickness 16.

Layout (interior bounds):
  West spawn bay (blue)   x[-256,0],    y[-256,256], ceiling 256
  Center lane (gray)      x[0,384],     y[-256,256], ceiling 256
  East dummy bay (green)  x[384,640],   y[-256,256], ceiling 256
  North mover room        x[128,512],   y[272,576],  ceiling 192
  (orange), behind a 128-wide, 128-clear doorway at x[192,320]
  in the y[256,272] wall, filled by the sandbox_door brush.
  The room interior starts at y=272, behind that wall; its
  floor, ceiling, and side walls start there too, so no brush
  overlaps the wall band.

Spawn at (-128,0,24) facing +X sees the whole range in one
frame: yellow firing line at x=128, primary dummy at (448,0)
against the lightmapped backstop and yellow bullseye panel,
south movement terrace (three 16u steps to a z=48 platform,
then a 48u-clearance crouch arch) in the lower right, and the
orange doorway, trigger pad, and shootable button on the north
wall to the left. Inside the north room: a lightmapped monolith
under a warm point light and a purple-framed hazard pad.

Jump pad and teleporter (guide S4): a yellow pad in the spawn bay,
directly to the right of the spawn, throws the player in an arc
onto a 96-high ledge that no jump, double jump or crouch jump
reaches; a purple teleporter in the east bay's south-east corner
returns the player to the spawn bay's north-west, facing +X.

Entity vocabulary is sandbox-defined (worldspawn carries
sandbox_schema_version="1"); caulk's pack declares none of the
sandbox_* classnames, so they are allowlisted exactly below and
the exported census is verified.
"""
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent.parent / "tools"))
from caulk_map import CaulkMap  # noqa: E402

T = 16          # wall thickness
CEIL = 256      # main hall ceiling
NORTH_CEIL = 192


def build(m):
    # Floors and ceilings, one slab per color zone.
    m.slab("spawn_floor", (-256, -256, 0, 256), -16, 0, "blue", "floor")
    m.slab("lane_floor", (0, -256, 384, 256), -16, 0, "gray", "floor")
    m.slab("bay_floor", (384, -256, 640, 256), -16, 0, "green", "floor")
    m.slab("north_floor", (128, 272, 512, 576), -16, 0, "orange", "floor")
    m.slab("door_floor", (192, 256, 320, 272), -16, 0, "orange", "floor")
    m.slab("spawn_ceiling", (-256, -256, 0, 256), CEIL, CEIL + 16,
           "blue", "ceiling")
    m.slab("lane_ceiling", (0, -256, 384, 256), CEIL, CEIL + 16,
           "gray", "ceiling")
    m.slab("bay_ceiling", (384, -256, 640, 256), CEIL, CEIL + 16,
           "green", "ceiling")
    m.slab("north_ceiling", (128, 272, 512, 576),
           NORTH_CEIL, NORTH_CEIL + 16, "orange", "ceiling")

    # West and south walls, split at zone boundaries.
    m.wall("wall_w", (-256 - T, -256 - T, 0), (-256, 256 + T, CEIL), "blue")
    m.wall("wall_s_blue", (-256, -256 - T, 0), (0, -256, CEIL), "blue")
    m.wall("wall_s_gray", (0, -256 - T, 0), (384, -256, CEIL), "gray")
    m.wall("wall_s_green", (384, -256 - T, 0), (640, -256, CEIL), "green")

    # East backstop wall: lightmapped so impact flashes read on
    # it, with a proud yellow bullseye panel for world misses.
    m.box("backstop", (640, -256 - T, 0), (640 + T, 256 + T, CEIL),
          "sandbox/backstop_lit")
    m.box("bullseye", (624, -64, 64), (640, 64, 192),
          "sandbox/yellow_trim")

    # North hall wall y[256,272], split around the doorway
    # opening x[192,320] (clear height 128, lintel above). The
    # segments beside the north room run to the hall ceiling;
    # the door brush entity fills the opening itself.
    m.wall("wall_n_blue", (-256, 256, 0), (0, 256 + T, CEIL), "blue")
    m.wall("wall_n_gray", (0, 256, 0), (128, 256 + T, CEIL), "gray")
    m.wall("wall_n_orange_w", (128, 256, 0), (192, 256 + T, CEIL), "orange")
    m.wall("wall_n_orange_e", (320, 256, 0), (512, 256 + T, CEIL), "orange")
    m.box("door_lintel", (192, 256, 128), (320, 256 + T, CEIL),
          "sandbox/orange_upper")
    m.wall("wall_n_green", (512, 256, 0), (640, 256 + T, CEIL), "green")

    # North mover room walls (west/east/north; south is the hall
    # north wall above).
    m.wall("north_wall_w", (128 - T, 272, 0), (128, 576, NORTH_CEIL),
           "orange")
    m.wall("north_wall_e", (512, 272, 0), (512 + T, 576, NORTH_CEIL),
           "orange")
    m.wall("north_wall_n", (128 - T, 576, 0), (512 + T, 576 + T, NORTH_CEIL),
           "orange")

    # Firing line strip across the lane at x=128.
    m.slab("firing_line", (120, -160, 136, 160), 0, 2, "yellow", "trim")

    # South movement terrace y[-256,-160]: three 16u steps up to
    # a z=48 platform (step-up check), then a crouch arch whose
    # lintel leaves exactly 48u of clearance (blocks the 56u
    # standing hull, admits the 40u crouched hull).
    m.box("step_1", (64, -256, 0), (80, -160, 16), "sandbox/gray_trim")
    m.box("step_2", (80, -256, 0), (96, -160, 32), "sandbox/gray_trim")
    m.box("step_3", (96, -256, 0), (112, -160, 48), "sandbox/gray_trim")
    m.box("terrace", (112, -256, 0), (320, -160, 48), "sandbox/gray_floor")
    m.box("crouch_lintel", (368, -256, 48), (432, -160, CEIL),
          "sandbox/gray_upper")

    # Trigger pad marker under the touch volume, and the purple
    # trim frame around the hazard pad in the north room.
    m.slab("pad_marker", (208, 176, 304, 256), 0, 2, "yellow", "trim")
    m.slab("hazard_frame_s", (376, 376, 488, 384), 0, 4, "purple", "trim")
    m.slab("hazard_frame_n", (376, 480, 488, 488), 0, 4, "purple", "trim")
    m.slab("hazard_frame_w", (376, 384, 384, 480), 0, 4, "purple", "trim")
    m.slab("hazard_frame_e", (480, 384, 488, 480), 0, 4, "purple", "trim")

    # Jump pad (guide S4): a marker on the floor to the right of the
    # spawn, and a 96-high ledge on the far side of the apex the pad
    # aims at. The ledge is out of reach of a jump (origin rises
    # 45.6), a jump in the air (+33) and a crouch in the air (+16).
    m.slab("jump_pad_marker", (-160, -172, -96, -108), 0, 4, "yellow", "trim")
    m.box("pad_ledge", (-44, -200, 0), (48, -60, 96), "sandbox/gray_floor")

    # Teleporter (guide S4): a purple marker at the east bay's
    # south-east corner, and another where the exit puts you down.
    m.slab("teleporter_marker", (552, -232, 616, -168), 0, 4, "purple", "trim")
    m.slab("teleport_exit_marker", (-224, 96, -160, 160), 0, 4, "purple", "trim")

    # Lightmapped monolith in the north room.
    m.box("monolith", (192, 384, 0), (256, 448, 128), "sandbox/gray_lit")

    # Worldspawn schema handshake.
    m.worldspawn_prop("sandbox_schema_version", "1")
    m.worldspawn_prop("message", "Sandbox Range")

    # Entities. Brush entities specify bounds/contents/material
    # explicitly because caulk cannot validate undeclared shapes.
    m.entity("spawn", "sandbox_spawn", origin=(-128, 0, 24),
             properties={"angle": 0})
    m.entity("dummy_main", "sandbox_dummy", origin=(448, 0, 24),
             properties={"angle": 180, "targetname": "dummy_main",
                         "health": 100, "respawn_ms": 2000})
    m.entity("dummy_flank", "sandbox_dummy", origin=(448, 128, 24),
             properties={"angle": 180, "targetname": "dummy_flank",
                         "health": 100, "respawn_ms": 2000})
    # angle -1 is the id Tech 3 mover convention for "up"
    # (-2 is down); the world-entities angle-to-movedir
    # conversion consumes it directly.
    m.entity("range_door", "sandbox_door",
             bounds=((192, 256, 0), (320, 272, 128)),
             contents="solid", material="sandbox/orange_trim",
             properties={"targetname": "range_door", "angle": -1,
                         "lip": 8, "speed": 160, "wait_ms": 3000,
                         "on_use": "use_mover"})
    # ANCHOR: script_entities
    # What these do is named, not written: each on_* key names a
    # sequence in maps/range.script.json.
    m.entity("door_pad", "sandbox_trigger_touch",
             bounds=((208, 176, 0), (304, 256, 32)),
             contents="trigger", material="common/trigger",
             properties={"target": "range_door", "on_touch": "press"})
    m.entity("door_button", "sandbox_button",
             bounds=((144, 248, 32), (176, 256, 80)),
             contents="solid", material="sandbox/yellow_trim",
             properties={"target": "door_relay", "on_touch": "press"})
    m.entity("door_relay", "sandbox_relay", origin=(160, 288, 96),
             properties={"targetname": "door_relay",
                         "target": "range_door", "on_use": "relay"})
    m.entity("hazard", "sandbox_hazard",
             bounds=((384, 384, 0), (480, 480, 24)),
             contents="trigger", material="common/trigger",
             properties={"on_touch": "hazard"})
    m.entity("range_home", "sandbox_teleport_dest", origin=(-128, 0, 30),
             properties={"angle": 0, "targetname": "range_home"})
    # ANCHOR_END: script_entities

    # ANCHOR: pad_and_teleporter
    # Jump pad: the trigger volume is the pad's footprint up to the
    # height of a standing player's origin, so its middle is where the
    # player's origin is when they stand on it. The target is the apex
    # of the leap (the game solves the launch velocity from it).
    m.entity("jump_pad", "sandbox_jump_pad",
             bounds=((-160, -172, 0), (-96, -108, 48)),
             contents="trigger", material="common/trigger",
             properties={"target": "pad_apex"})
    m.entity("pad_apex", "sandbox_target", origin=(-48, -140, 190),
             properties={"targetname": "pad_apex"})
    # Teleporter: touching the volume puts the player at the
    # destination, facing its angle. The exit stands 4 units up
    # because its marker is 4 thick.
    m.entity("teleporter", "sandbox_teleporter",
             bounds=((552, -232, 0), (616, -168, 48)),
             contents="trigger", material="common/trigger",
             properties={"target": "tele_exit"})
    m.entity("tele_exit", "sandbox_teleport_dest", origin=(-192, 128, 30),
             properties={"angle": 0, "targetname": "tele_exit"})
    # ANCHOR_END: pad_and_teleporter

    # Compile-time lights: spawn bay, lane, dummy bay, north
    # room, plus one warm light beside the monolith. The
    # backstop gets two wide flanking lights instead of one
    # centered light: the bullseye panel shadows the wall
    # center from anything near the lane axis, while rays from
    # (600, +-192) clear its edge; the wall texels directly
    # behind the panel stay dark, but the panel hides them.
    # The monolith gets south-west and north-west fills for
    # its west, south, and north faces (the warm light covers
    # the east face), so no side reads black.
    m.light("light_spawn", (-128, 0, 224), intensity=300)
    m.light("light_lane", (160, 0, 224), intensity=300)
    m.light("light_lane_s", (320, -128, 224), intensity=300)
    m.light("light_bay", (512, 0, 224), intensity=300)
    m.light("light_backstop_s", (600, -192, 192), intensity=600)
    m.light("light_backstop_n", (600, 192, 192), intensity=600)
    m.light("light_north", (384, 512, 160), intensity=300)
    m.light("light_monolith_fill_s", (160, 320, 160), intensity=600)
    m.light("light_monolith_fill_n", (160, 512, 160), intensity=600)
    m.light("light_monolith", (288, 416, 128), intensity=500,
            color="1 0.6 0.25")


def main():
    m = CaulkMap("range", HERE / "range.caulk.json")
    build(m)
    m.finish(
        HERE / "range.map",
        # Caulk's pack declares none of the eleven sandbox_*
        # classnames this map places.
        allow_unknown={"sandbox_spawn", "sandbox_dummy", "sandbox_door",
                       "sandbox_trigger_touch", "sandbox_button",
                       "sandbox_relay", "sandbox_hazard",
                       "sandbox_jump_pad", "sandbox_target",
                       "sandbox_teleporter", "sandbox_teleport_dest"},
        # Caulk only ships other games' entity packs; its check
        # demands that pack's spawn classname. sandbox_spawn is
        # this map's spawn, so exactly that finding is expected.
        allow_codes={"T0_OA_NO_SPAWN"},
        expect_census={
            "worldspawn": 1,
            "sandbox_spawn": 1,
            "sandbox_dummy": 2,
            "sandbox_door": 1,
            "sandbox_trigger_touch": 1,
            "sandbox_button": 1,
            "sandbox_relay": 1,
            "sandbox_hazard": 1,
            "sandbox_jump_pad": 1,
            "sandbox_target": 1,
            "sandbox_teleporter": 1,
            "sandbox_teleport_dest": 2,
            "light": 10,
        })
    # The schema handshake must survive export verbatim.
    text = (HERE / "range.map").read_text(encoding="utf-8")
    for needle in ('"sandbox_schema_version" "1"',
                   '"message" "Sandbox Range"'):
        if needle not in text:
            raise RuntimeError(f"range.map missing {needle}")


if __name__ == "__main__":
    main()
