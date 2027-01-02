#!/usr/bin/env python3
"""Generate course.map + course.caulk.json via caulk-mcp.

The sandbox obstacle course (guide S5). One long sealed hall,
+X forward, y[-128,128], main floor z=0, ceiling 256, walls 16
thick. Six stretches in order, each one a thing the guide built:

  Start bay      x[-256,0]     spawn (-192,0,24) facing +X; the
                               start line at x[-64,-48] begins a run
  Double-jump    x[128,400]    a 272-wide pit; a jump from the edge
  gap                          does not reach the far side, a jump
                               and a jump in the air do
  Landing and    x[400,768]    checkpoint one; a 48-clear crouch
  crouch arch                  arch at x[520,648]; a button on the
                               south wall at x[672,768]
  Platform gap   x[768,1120]   a 352-wide pit; the platform waits at
                               the near edge, carries the player 224
                               units across when the button is
                               pressed, and waits before going back
  Far side and   x[1120,1280]  checkpoint two; a door at x[1264,1280]
  door                         opened by a button at x[1216,1248]
  Pad and ledge  x[1280,1572]  a jump pad throws the player onto a
                               96-high ledge; the finish volume and
                               the teleporter that loops the run
                               back to the start are on the ledge

Both pits have a hazard volume on their floor. What any volume,
button, door or platform does is named by an on_* key and written
in maps/course.script.json; nothing here says what "touch" means.
Entity vocabulary is sandbox-defined, allowlisted below like
range's.
"""
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent.parent / "tools"))
from caulk_map import CaulkMap  # noqa: E402

T = 16
CEIL = 256
HALF = 128                   # hall half-width
X0, X1 = -256, 1572          # hall interior, west and east ends
PIT = -144                   # pit floor top is PIT + 16

# Floor blocks (solid from the pit floor up to z=0) and the pits
# between them. (name, x0, x1, color)
FLOORS = (
    ("floor_start", -256, 128, "blue"),
    ("floor_landing", 400, 768, "green"),
    ("floor_far", 1120, 1572, "orange"),
)
PITS = (("pit_one", 128, 400), ("pit_two", 768, 1120))


def build(m):
    for name, x0, x1, color in FLOORS:
        m.box(name, (x0, -HALF, PIT), (x1, HALF, 0),
              f"sandbox/{color}_floor")
    for name, x0, x1 in PITS:
        m.box(f"{name}_floor", (x0, -HALF, PIT), (x1, HALF, PIT + 16),
              "sandbox/purple_floor")

    # Side walls, ceiling, end walls: one piece per stretch.
    stretches = (
        ("start", -256, 128, "blue"),
        ("pit_one", 128, 400, "gray"),
        ("landing", 400, 768, "green"),
        ("pit_two", 768, 1120, "gray"),
        ("far", 1120, 1572, "orange"),
    )
    for name, x0, x1, color in stretches:
        m.wall(f"wall_s_{name}", (x0, -HALF - T, PIT), (x1, -HALF, CEIL), color)
        m.wall(f"wall_n_{name}", (x0, HALF, PIT), (x1, HALF + T, CEIL), color)
        m.slab(f"ceiling_{name}", (x0, -HALF, x1, HALF), CEIL, CEIL + T,
               color, "ceiling")
    m.wall("wall_west", (X0 - T, -HALF - T, PIT), (X0, HALF + T, CEIL), "blue")
    m.wall("wall_east", (X1, -HALF - T, PIT), (X1 + T, HALF + T, CEIL), "orange")

    # Start line, checkpoint and finish markers on the floor.
    m.slab("start_marker", (-64, -HALF, -48, HALF), 0, 2, "yellow", "trim")
    m.slab("cp1_marker", (416, -HALF, 440, HALF), 0, 2, "yellow", "trim")
    m.slab("cp2_marker", (1152, -HALF, 1168, HALF), 0, 2, "yellow", "trim")

    # Crouch arch: the same 48 units of clearance as the range's. No
    # floor marker under it: a 2-unit lip makes the body try a step
    # up, and at 18 units it meets the lintel.
    m.box("crouch_lintel", (520, -HALF, 48), (648, HALF, CEIL),
          "sandbox/gray_upper")

    # The door's wall: a doorway 96 wide and 112 clear, filled by
    # the sandbox_door brush, with a lintel above.
    m.box("door_wall_s", (1264, -HALF, 0), (1280, -48, CEIL),
          "sandbox/orange_wall")
    m.box("door_wall_n", (1264, 48, 0), (1280, HALF, CEIL),
          "sandbox/orange_wall")
    m.box("door_lintel", (1264, -48, 112), (1280, 48, CEIL),
          "sandbox/orange_upper")

    # Jump pad marker, and the ledge the pad aims at. The numbers
    # are the range's pad, moved east: the apex is 176 above the
    # launch point and 80 ahead of it, and the ledge starts 4 units
    # past the apex.
    m.slab("pad_marker", (1332, -32, 1396, 32), 0, 4, "yellow", "trim")
    m.box("ledge", (1448, -70, 0), (1572, 70, 96), "sandbox/gray_floor")
    m.slab("ledge_marker", (1448, -70, 1572, 70), 96, 98, "purple", "trim")

    m.worldspawn_prop("sandbox_schema_version", "1")
    m.worldspawn_prop("message", "Sandbox Obstacle Course")

    # ANCHOR: course_spawn
    m.entity("spawn", "sandbox_spawn", origin=(-192, 0, 24),
             properties={"angle": 0})
    # Where a run begins, and where a fall sends the player back to:
    # three named points, used by the script's send_to.
    m.entity("start_point", "sandbox_teleport_dest", origin=(-192, 0, 30),
             properties={"angle": 0, "targetname": "course_start_point"})
    m.entity("cp1_point", "sandbox_teleport_dest", origin=(424, 0, 30),
             properties={"angle": 0, "targetname": "checkpoint_one"})
    m.entity("cp2_point", "sandbox_teleport_dest", origin=(1184, 0, 30),
             properties={"angle": 0, "targetname": "checkpoint_two"})
    # ANCHOR_END: course_spawn

    # ANCHOR: course_triggers
    # Volumes: each names a sequence. Heights cover a standing
    # player's origin (24 up) so the body is inside when it stands.
    m.entity("start_line", "sandbox_trigger_touch",
             bounds=((-64, -HALF, 0), (-48, HALF, 64)),
             contents="trigger", material="common/trigger",
             properties={"on_touch": "start_run"})
    m.entity("checkpoint_1", "sandbox_trigger_touch",
             bounds=((416, -HALF, 0), (440, HALF, 64)),
             contents="trigger", material="common/trigger",
             properties={"on_touch": "checkpoint_one"})
    m.entity("checkpoint_2", "sandbox_trigger_touch",
             bounds=((1152, -HALF, 0), (1168, HALF, 64)),
             contents="trigger", material="common/trigger",
             properties={"on_touch": "checkpoint_two"})
    m.entity("finish_line", "sandbox_trigger_touch",
             bounds=((1468, -70, 96), (1572, 70, 160)),
             contents="trigger", material="common/trigger",
             properties={"on_touch": "finish_run"})
    m.entity("pit_one_hazard", "sandbox_hazard",
             bounds=((128, -HALF, PIT + 16), (400, HALF, PIT + 64)),
             contents="trigger", material="common/trigger",
             properties={"on_touch": "hazard"})
    m.entity("pit_two_hazard", "sandbox_hazard",
             bounds=((768, -HALF, PIT + 16), (1120, HALF, PIT + 64)),
             contents="trigger", material="common/trigger",
             properties={"on_touch": "hazard"})
    # ANCHOR_END: course_triggers

    # ANCHOR: course_movers
    # Buttons: solid bricks proud of the south wall. The platform's
    # button calls it; the door's button opens the door.
    m.entity("platform_button", "sandbox_button",
             bounds=((672, -HALF, 32), (768, -HALF + 8, 80)),
             contents="solid", material="sandbox/yellow_trim",
             properties={"target": "lift", "on_touch": "call_platform"})
    m.entity("door_button", "sandbox_button",
             bounds=((1184, -HALF, 32), (1248, -HALF + 8, 80)),
             contents="solid", material="sandbox/yellow_trim",
             properties={"target": "gate", "on_touch": "press"})
    # The platform waits flush with the near edge of the second pit.
    # "move" is how far it travels from where the map built it: 224
    # units puts its far edge flush with the far floor.
    m.entity("lift", "sandbox_platform",
             bounds=((768, -112, -16), (896, 112, 0)),
             contents="solid", material="sandbox/orange_trim",
             properties={"targetname": "lift", "move": "224 0 0",
                         "speed": 80, "wait_ms": 6000,
                         "on_use": "use_mover"})
    # angle -1 is the id Tech 3 mover convention for "up".
    m.entity("gate", "sandbox_door",
             bounds=((1264, -48, 0), (1280, 48, 112)),
             contents="solid", material="sandbox/orange_trim",
             properties={"targetname": "gate", "angle": -1, "lip": 8,
                         "speed": 160, "wait_ms": 5000,
                         "on_use": "use_mover"})
    # ANCHOR_END: course_movers

    # ANCHOR: course_pad_and_loop
    m.entity("jump_pad", "sandbox_jump_pad",
             bounds=((1332, -32, 0), (1396, 32, 48)),
             contents="trigger", material="common/trigger",
             properties={"target": "pad_apex"})
    m.entity("pad_apex", "sandbox_target", origin=(1444, 0, 190),
             properties={"targetname": "pad_apex"})
    # The loop: the teleporter on the ledge sends the player back to
    # the start bay, where the start line begins the next run.
    m.entity("loop_teleporter", "sandbox_teleporter",
             bounds=((1522, -70, 96), (1572, 70, 160)),
             contents="trigger", material="common/trigger",
             properties={"target": "course_start_point"})
    # ANCHOR_END: course_pad_and_loop

    for i, x in enumerate((-128, 64, 256, 512, 704, 944, 1200, 1376, 1520)):
        m.light(f"light_{i}", (x, 0, 224), intensity=300)
    # The pits are dark without their own light.
    m.light("light_pit_one", (256, 0, -64), intensity=300)
    m.light("light_pit_two", (944, 0, -64), intensity=300)


def main():
    m = CaulkMap("course", HERE / "course.caulk.json")
    build(m)
    m.finish(
        HERE / "course.map",
        allow_unknown={"sandbox_spawn", "sandbox_door", "sandbox_platform",
                       "sandbox_trigger_touch", "sandbox_button",
                       "sandbox_hazard", "sandbox_jump_pad",
                       "sandbox_target", "sandbox_teleporter",
                       "sandbox_teleport_dest"},
        allow_codes={"T0_OA_NO_SPAWN"},
        expect_census={
            "worldspawn": 1,
            "sandbox_spawn": 1,
            "sandbox_door": 1,
            "sandbox_platform": 1,
            "sandbox_trigger_touch": 4,
            "sandbox_button": 2,
            "sandbox_hazard": 2,
            "sandbox_jump_pad": 1,
            "sandbox_target": 1,
            "sandbox_teleporter": 1,
            "sandbox_teleport_dest": 3,
            "light": 11,
        })
    text = (HERE / "course.map").read_text(encoding="utf-8")
    for needle in ('"sandbox_schema_version" "1"',
                   '"message" "Sandbox Obstacle Course"'):
        if needle not in text:
            raise RuntimeError(f"course.map missing {needle}")


if __name__ == "__main__":
    main()
