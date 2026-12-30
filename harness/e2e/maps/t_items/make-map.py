#!/usr/bin/env python3
"""Generate t_items.map + t_items.caulk.json via caulk-mcp.

Covers #156 (health pickup ladder) and #159 (quad alcove).

Layout (axis-aligned boxes, stress palette): one straight
corridor along +X, interior x[-128,2240] y[-96,96], floor z=0,
ceiling z=256. Spawn at origin, angle 0 (facing +X), origin
z=24 so feet rest on the floor. Holding forward is the route.
Color zones mark the legs: gray spawn leg x[-128,768], orange
hurt zone x[768,1024], green health ladder x[1024,2240], purple
quad alcove off the north wall.

Route entities, in order, all at y=0 z=24, 256 apart:
  item_health        x=512   refusal at full health
  trigger_hurt strip x[832,960]
  item_health_small  x=1216  +5
  item_health        x=1472  +25
  item_health_large  x=1728  +50
  item_health_mega   x=1984  +100
Quad alcove interior x[1568,1824] y[96,352] (ceiling z=192),
opening x[1632,1760] in the corridor north wall, item_quad at
(1696,256,24); the straight y=0 route never enters it.

Health arithmetic (engine/code/game): spawn health is
maxHealth+25 = 125 (g_client.c), counting down 1/sec to 100
(g_active.c ClientTimerActions), so the refusal check at the
first item_health needs ~25s of scenario-side waiting; the
512-unit first leg is the room for that wait, and at 100 the
+25 item is refused (BG_CanItemBeGrabbed: quantity 25/50 cap
at maxHealth, small 5 and mega 100 cap at 2*maxHealth,
g_items.c Pickup_Health).

Hurt arithmetic (g_trigger.c hurt_touch): trigger_hurt does
"dmg" per touch, gated by a timestamp: FRAMETIME (100ms)
normally, 1000ms with spawnflags 16 (SLOW). This strip uses
SLOW with dmg=70, plus NO_PROTECTION (spawnflags 8, total
24): the spawn screenshot shows OA spawns with armor (120
on the HUD), and CheckArmor (g_combat.c) would absorb
ceil(70*0.66)=47 of a plain hit, leaving health at 77.
NO_PROTECTION sets DAMAGE_NO_PROTECTION, bypassing armor.
Crossing the 128-wide strip at run speed 320 u/s, contact
lasts (128 + 30 player width)/320 = 0.49s, under the 1s
gate, so exactly one 70-damage hit lands: 100 -> 30, well
below 50 and alive, independent of touch phase. (Without
SLOW the same crossing would take ~5 hits of dmg and the
total would vary by phase.) Standing in the strip takes
another 70 after 1s and dies; the route holds forward.
"""
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from caulk_map import CaulkMap  # noqa: E402

Y0, Y1 = -96, 96                    # corridor interior span
CEIL = 256
ALCOVE_CEIL = 192
T = 16                              # wall thickness
# (x0, x1, color) corridor zones along +X.
ZONES = [(-128, 768, "gray"), (768, 1024, "orange"),
         (1024, 2240, "green")]
HURT = (832, 960)                   # trigger strip x span
ALCOVE = (1568, 96, 1824, 352)      # interior rect, north
OPENING = (1632, 1760)              # opening x span in north wall


def build(m):
    ax0, ay0, ax1, ay1 = ALCOVE
    ox0, ox1 = OPENING

    # Corridor floors, ceilings, side walls per color zone. The
    # green zone's north wall is split around the alcove opening.
    for x0, x1, color in ZONES:
        m.slab(f"{color}_floor", (x0, Y0, x1, Y1), -16, 0, color, "floor")
        m.slab(f"{color}_ceiling", (x0, Y0, x1, Y1), CEIL, CEIL + 16,
               color, "ceiling")
        m.wall(f"{color}_wall_s", (x0, Y0 - T, 0), (x1, Y0, CEIL), color)
        if color == "green":
            m.wall("green_wall_n_w", (x0, Y1, 0), (ox0, Y1 + T, CEIL), color)
            m.wall("green_wall_n_e", (ox1, Y1, 0), (x1, Y1 + T, CEIL), color)
            # Lintel above the opening, down to the alcove ceiling.
            m.box("alcove_lintel", (ox0, Y1, ALCOVE_CEIL),
                  (ox1, Y1 + T, CEIL), "e2e/purple_upper")
        else:
            m.wall(f"{color}_wall_n", (x0, Y1, 0), (x1, Y1 + T, CEIL), color)

    # Corridor end walls.
    m.wall("wall_w", (-128 - T, Y0 - T, 0), (-128, Y1 + T, CEIL), "gray")
    m.wall("wall_e", (2240, Y0 - T, 0), (2240 + T, Y1 + T, CEIL), "green")

    # Hurt strip marking: orange trim stripes at both edges of
    # the trigger volume (the orange zone floor is the field).
    for i, ex in enumerate(HURT):
        m.slab(f"hurt_edge_{i}", (ex - 8, Y0, ex + 8, Y1), 0, 4,
               "orange", "trim")

    # Quad alcove: floor, ceiling, walls. South side is the
    # corridor north wall; fill beside the opening so the
    # alcove is sealed outside it.
    m.slab("alcove_floor", ALCOVE, -16, 0, "purple", "floor")
    m.slab("alcove_ceiling", ALCOVE, ALCOVE_CEIL, ALCOVE_CEIL + 16,
           "purple", "ceiling")
    m.wall("alcove_wall_n", (ax0 - T, ay1, 0), (ax1 + T, ay1 + T, ALCOVE_CEIL),
           "purple")
    m.wall("alcove_wall_w", (ax0 - T, ay0, 0), (ax0, ay1, ALCOVE_CEIL),
           "purple")
    m.wall("alcove_wall_e", (ax1, ay0, 0), (ax1 + T, ay1, ALCOVE_CEIL),
           "purple")
    m.wall("alcove_wall_s_w", (ax0, ay0, 0), (ox0, ay0 + T, ALCOVE_CEIL),
           "purple")
    m.wall("alcove_wall_s_e", (ox1, ay0, 0), (ax1, ay0 + T, ALCOVE_CEIL),
           "purple")

    # Entities: the route, in order.
    m.spawn("spawn", (0, 0, 24), angle=0)
    m.entity("health_refusal", "item_health", origin=(512, 0, 24))
    m.entity("hurt_strip", "trigger_hurt",
             bounds=((HURT[0], Y0, 0), (HURT[1], Y1, 128)),
             contents="trigger", material="common/trigger",
             properties={"dmg": 70, "spawnflags": 24})
    m.entity("health_small", "item_health_small", origin=(1216, 0, 24))
    m.entity("health_medium", "item_health", origin=(1472, 0, 24))
    m.entity("health_large", "item_health_large", origin=(1728, 0, 24))
    m.entity("health_mega", "item_health_mega", origin=(1984, 0, 24))
    m.entity("quad", "item_quad", origin=(1696, 256, 24))

    for i, lx in enumerate((0, 512, 896, 1216, 1728, 1984)):
        m.light(f"light_{i}", (lx, 0, 224), intensity=300)
    m.light("light_alcove", (1696, 256, 160), intensity=300)


def main():
    m = CaulkMap("t_items", HERE / "t_items.caulk.json")
    build(m)
    m.finish(
        HERE / "t_items.map",
        # Caulk's openarena pack declares item_health,
        # item_health_large and item_health_mega but not these.
        allow_unknown={"item_health_small", "item_quad", "trigger_hurt"},
        expect_census={
            "worldspawn": 1,
            "info_player_deathmatch": 1,
            "item_health": 2,
            "item_health_small": 1,
            "item_health_large": 1,
            "item_health_mega": 1,
            "item_quad": 1,
            "trigger_hurt": 1,
            "light": 7,
        })


if __name__ == "__main__":
    main()
