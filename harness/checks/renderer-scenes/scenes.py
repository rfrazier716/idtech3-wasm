"""The scenes: what is submitted to the renderer, and from where it is seen.

Written as files for engine/code/client/cl_harness.c, which makes the calls.
"""
import math
import struct

import genmap
from genmap import at

RT = {name: i for i, name in enumerate(
    "MODEL POLY SPRITE BEAM RAIL_CORE RAIL_RINGS LIGHTNING PORTALSURFACE".split())}
FIRST_PERSON, DEPTHHACK, MINLIGHT = 4, 8, 1
NOWORLD = 1
MODEL, SKIN, SHADER = 1, 2, 3         # records of cl_harness.c
SIZE = (640, 480)
IDENTITY = ((1., 0., 0.), (0., 1., 0.), (0., 0., 1.))


def angles(yaw=0., pitch=0., roll=0.):
    """Forward, left, up. Pitch is positive downwards."""
    (sy, cy), (sp, cp), (sr, cr) = ((math.sin(math.radians(a)), math.cos(math.radians(a)))
                                    for a in (yaw, pitch, roll))
    right = (-sr * sp * cy + cr * sy, -sr * sp * sy - cr * cy, -sr * cp)
    up = (cr * sp * cy + sr * sy, cr * sp * sy - sr * cy, cr * cp)
    return (cp * cy, cp * sy, -sp), tuple(-v for v in right), up


def multiply(a, b):
    return tuple(tuple(sum(a[i][k] * b[k][j] for k in range(3)) for j in range(3))
                 for i in range(3))


class Tags:
    """Where models are put together; from the .md3 files of the pack."""

    def __init__(self, pack):
        self.pack, self.files = pack, {}

    def place(self, model, frame, name, origin, axis):
        data = self.files.setdefault(model, self.pack.read(model))
        count, offset = struct.unpack_from("<i", data, 80)[0], struct.unpack_from("<i", data, 96)[0]
        for i in range(count):
            raw = struct.unpack_from("<64s12f", data, offset + (frame * count + i) * 112)
            if raw[0].split(b"\0")[0].decode() == name:
                spot = tuple(origin[k] + sum(raw[1 + j] * axis[j][k] for j in range(3))
                             for k in range(3))
                return spot, multiply((raw[4:7], raw[7:10], raw[10:13]), axis)
        raise KeyError(f"{model}: no {name}")


class Scene:
    def __init__(self, name: str, map_name: str, frames=3, cvars=None):
        self.name, self.map, self.frames = name, map_name, frames
        self.cvars = cvars or {}
        self.media, self.names, self.calls = [], {}, []

    def _record(self, op, data):
        self.calls.append(struct.pack("<2i", op, len(data)) + data)

    def _name(self, op, name) -> int:
        if not name:
            return 0
        if (op, name) not in self.names:
            self.names[op, name] = len(self.names) + 1
            self.media.append(struct.pack("<2i64s", op, 64, name.encode()))
        return self.names[op, name]

    def entity(self, kind="MODEL", model="", origin=(0, 0, 0), axis=IDENTITY, to=None,
               frame=0, oldframe=0, backlerp=0., skin="", shader="", color=(255,) * 4,
               fx=0, radius=0., rotation=0., time=0., light=None, skin_num=0, scale=1.):
        self._record(4, struct.pack(
            "<3i3f f9fi 3fi3fi f3i 4B2f3f", RT[kind], fx | (0x80 if light else 0),
            self._name(MODEL, model), *(light or origin), 0.,
            *(v * scale for row in axis for v in row), scale != 1, *origin, frame,
            *(to or origin), oldframe, backlerp, skin_num, self._name(SKIN, skin),
            self._name(SHADER, shader), *color, 0., 0., time, radius, rotation))

    def poly(self, shader, points, color=(255,) * 4, coords=((0, 1), (0, 0), (1, 0), (1, 1))):
        """points: clockwise from the lower left"""
        self._record(5, struct.pack("<i", self._name(SHADER, shader)) + b"".join(
            struct.pack("<5f4B", *p, *st, *color) for p, st in zip(points, coords)))

    def light(self, origin, radius, color):
        self._record(6, struct.pack("<7f", *origin, *color, radius))

    def mark(self, shader, origin, direction, radius, color=(255,) * 4, turn=0.):
        """As CG_ImpactMark does it."""
        n = genmap.unit(direction)
        a = genmap.unit(genmap.cross(n, (0, 0, 1) if abs(n[2]) < .9 else (1, 0, 0)))
        b = genmap.cross(a, n)
        c, s = math.cos(math.radians(turn)), math.sin(math.radians(turn))
        a, b = (tuple(c * x + s * y for x, y in zip(a, b)),
                tuple(c * y - s * x for x, y in zip(a, b)))
        corners = [tuple(origin[k] + radius * (i * a[k] + j * b[k]) for k in range(3))
                   for i, j in ((-1, -1), (1, -1), (1, 1), (-1, 1))]
        self._record(7, struct.pack(
            "<i12f3f3f6ff4B", self._name(SHADER, shader), *(v for p in corners for v in p),
            *(-20 * v for v in n), *origin, *a, *b, .5 / radius, *color))

    def camera(self, origin, yaw=0., pitch=0., roll=0., fov=90., time=10000, flags=0,
               window=(0, 0, *SIZE), text=""):
        fov_y = 2 * math.degrees(math.atan(
            math.tan(math.radians(fov / 2)) * window[3] / window[2]))
        self._record(8, struct.pack("<4i2f3f9f2i32s256s", *window, fov, fov_y, *origin,
                                    *(v for row in angles(yaw, pitch, roll) for v in row),
                                    time, flags, b"", text.encode()))
        return self

    def file(self) -> bytes:
        return b"".join(self.media + self.calls)


P, W = "models/players/sarge/", "models/weapons2/"


def player(scene, tags, origin, yaw, skin="default", weapon="rocketl/rocketl", legs=234,
           torso=151, shell="", look=0., step=0., color=(255,) * 4):
    """A player as the cgame puts one together. Poses are frames of animation.cfg."""
    def part(model, where, axis, frame, following):
        for shader in ("", shell) if shell else ("",):
            scene.entity(model=model, origin=where, axis=axis, frame=frame,
                         oldframe=frame - following, backlerp=step if following else 0.,
                         skin=f"skins/{skin}.skin", shader=shader, light=origin, color=color)

    legs -= 153 - 90        # lower.md3 leaves out the frames of the torso
    moving = 1 if step else 0
    axis = angles(yaw)
    part(P + "lower.md3", origin, axis, legs, moving)
    spot, axis = tags.place(P + "lower.md3", legs, "tag_torso", origin, axis)
    part(P + "upper.md3", spot, axis, torso, 0)
    head, turned = tags.place(P + "upper.md3", torso, "tag_head", spot, axis)
    part(P + "head.md3", head, multiply(angles(look), turned), 0, 0)
    if weapon:
        hand, turned = tags.place(P + "upper.md3", torso, "tag_weapon", spot, axis)
        scene.entity(model=f"{W}{weapon}.md3", origin=hand, axis=turned, light=origin)
        if shell:
            scene.entity(model=f"{W}{weapon}.md3", origin=hand, axis=turned, light=origin,
                         shader=shell)


# One view per line: position, yaw, pitch. They look at the world alone.
VIEWS = {
    "aggressor": {
        "hall": ((-272, 976, 208), 270, 15),
        "gallery": ((-576, 192, 178), 45, 5),
        "lower": ((-640, 320, -14), 0, 0),
        "corner": ((608, 352, 178), 225, 10),
        "bridge": ((64, 64, 354), 120, 25),
        "ledge": ((200, -24, 178), 225, 0),
        "pit": ((-256, -336, -14), 60, 5),
        "roof": ((160, 80, 354), 270, -20),
        "passage": ((-272, 672, -6), 270, -10),
        "teleporter": ((-280, 128, -200), 330, 0),
    },
    "oa_shouse": {
        "overview": ((-1184, -1264, 960), 47, 12),
        "yard": ((-1248, -1184, 346), 90, 0),
        "lava": ((-472, 1280, 378), 225, 20),
        "inside": ((-480, 272, 698), 330, 5),
        "stairs": ((-416, -192, 378), 45, 0),
        "wall": ((800, -1504, 362), 90, -10),
        "east": ((1600, 256, 420), 200, 0),
        "top": ((0, -224, 690), 90, 10),
        "rocket": ((0, -1648, 420), 100, 0),
        "armor": ((0, 400, 380), 45, 5),
    },
}


def corpus(pack, fault=False) -> list[Scene]:
    """All scenes. With `fault`, one thing is wrong in each scene that FAULTS
    names (and the generated pack has its own faults, see genmap.py)."""
    tags, out = Tags(pack), []

    def scene(name, map_name="scenes", **kw):
        out.append(Scene(name, map_name, **kw))
        return out[-1], fault and name in FAULTS

    for map_name, views in VIEWS.items():
        for name, (origin, yaw, pitch) in views.items():
            s, bad = scene(f"{map_name}-{name}", map_name)
            if name == "stairs" and bad:
                continue                        # never draws anything
            s.camera(origin, yaw + (2 if bad else 0), pitch)
    s, bad = scene("aggressor-fight", "aggressor")
    player(s, tags, (-272, 600, -32), 60, "red", "railgun/railgun", 173, 130, step=.4)
    player(s, tags, (-200, 480, -32), 200, "blue", "shotgun/shotgun", 204, 151)
    s.entity("RAIL_CORE", origin=(-262, 610, 0), to=(-330, 860, 60), shader="railCore",
             color=(255, 90, 60, 255))
    s.entity("SPRITE", origin=(-200, 520, 10), radius=40, shader="rocketExplosion", time=9.8)
    s.light((-200, 520, 10), 300, (1, .75, 0))
    s.camera((-290, 800, 30), 285, 10)

    # Rooms of the generated map
    s, _ = scene("lightmap")
    s.camera(at("lit", -100, -330, 200), 90, 8)
    s, _ = scene("curve")
    s.camera(at("lit", 60, -120, 60), 70, -10)
    s, _ = scene("vertex-light")
    s.camera(at("lit", -180, 20, 180), 60, 10)

    s, _ = scene("fog-above")
    player(s, tags, at("fog", -20, 60, 24), 250)
    s.entity("SPRITE", origin=at("fog", 60, -40, 80), radius=40, shader="rocketExplosion", time=9.8)
    s.camera(at("fog", -250, -330, 280), 60, 25)
    s, _ = scene("fog-inside")
    player(s, tags, at("densefog", 0, -80, 24), 250)
    s.poly("textures/scene/leaf", [at("densefog", x, -60, z) for x, z in
                                   ((90, 40), (90, 120), (170, 120), (170, 40))])
    s.camera(at("densefog", -40, -360, 120), 85, 0)

    s, bad = scene("mirror")
    player(s, tags, at("mirror", -60, 120, 24), 80, "red")
    if not bad:
        s.entity("PORTALSURFACE", origin=at("mirror", 0, genmap.HALF_Y - 8, 160))
    s.camera(at("mirror", 60, -160, 130), 95, 0)
    target = at("lit", -100, -300, 180)     # in another cluster
    for name, distance, kw in (("portal-near", -60, {}),
                               ("portal-turned", -60, {"skin_num": 30}),
                               ("portal-spinning", -60, {"frame": 25, "oldframe": 1}),
                               ("portal-far", -330, {})):
        s, bad = scene(name)
        s.entity("PORTALSURFACE", origin=at("portal", 0, genmap.HALF_Y - 8, 160),
                 to=(target[0] + (24 if bad else 0), *target[1:]),
                 axis=angles(90, 5), **kw)
        s.camera(at("portal", 30, distance, 150), 92, 0)

    for name, time in (("deform", 10000), ("deform-later", 11300)):
        s, _ = scene(name)
        s.camera(at("deform", 0, -150, 192), 90, 0, time=time, text="SCENE 17")
    s, _ = scene("deform-aside")
    s.camera(at("deform", -350, 60, 250), 50, 12, text="ASIDE")
    for name, time in (("material", 10000), ("material-later", 12700)):
        s, _ = scene(name)
        s.camera(at("material", 0, -140, 192), 90, 0, time=time)

    s, _ = scene("sky-box")
    s.camera(at("skybox", 0, -200, 100), 80, -15)
    s, _ = scene("sky-box-up")
    s.camera(at("skybox", 0, 0, 100), 200, -70)
    s, bad = scene("sky-clouds")
    s.camera(at("terrain", 0, -300, 230), 100, -45, time=13000 if bad else 10000)
    s, _ = scene("terrain")
    s.camera(at("terrain", -380, -330, 330), 45, 25)

    # There are four, but WebGL cannot read depth, so the C renderer turns
    # r_flares off again. None may appear.
    s, _ = scene("flares", frames=12, cvars={"r_flares": 1})
    s.camera(at("flare", -60, -250, 150), 88, 0)

    stage = lambda x, y, z=0: at("stage", x, y, z)      # noqa: E731
    s, bad = scene("players")
    for i, (skin, weapon, legs, torso) in enumerate((
            ("default", "rocketl/rocketl", 234, 151), ("red", "machinegun/machinegun", 173, 130),
            ("blue", "railgun/railgun", 204, 140), ("classic", "plasma/plasma", 247, 152))):
        # the third one 6 units too far to the right
        player(s, tags, stage(-150 + 100 * i + (6 if bad and i == 2 else 0), 0, 24),
               250 + 10 * i, skin, weapon, legs, torso, look=20 * i - 30, step=.5 if i == 1 else 0)
    s.camera(stage(0, -210, 50), 90, 5)
    s, bad = scene("powerup-shells")
    for i, shell in enumerate(("quad", "regen", "battleSuit", "invisibility")):
        if not (bad and i == 1):
            player(s, tags, stage(-150 + 100 * i, 0, 24), 250, shell=f"powerups/{shell}")
    s.camera(stage(0, -210, 50), 90, 5)
    s, bad = scene("items")
    models = [W + x for x in (
        "rocketl/rocketl", "railgun/railgun", "shotgun/shotgun", "plasma/plasma",
        "lightning/lightning", "grenadel/grenadel", "machinegun/machinegun", "bfg/bfg",
        "gauntlet/gauntlet")] + ["models/powerups/" + x for x in (
            "armor/armor_red", "armor/armor_yel", "armor/shard", "health/large_cross",
            "health/large_sphere", "health/mega_cross", "instant/quad", "instant/quad_ring",
            "holdable/medkit", "ammo/rocketam", "instant/haste")] + ["models/flags/r_flag"]
    for i, model in enumerate(models):
        if not (bad and i == 10):
            s.entity(model=model + ".md3", origin=stage(-165 + 55 * (i % 7), 0, 135 - 50 * (i // 7)),
                     axis=angles(25 * i), fx=MINLIGHT, scale=1.5 if i == 11 else 1.)
    s.camera(stage(0, -200, 85), 90, 0)
    # Health bubbles large: cross inside sphere, all four sizes. These
    # rendered as flat white discs in both renderers when the harness
    # pack lacked textures/effects/*helth*, and no scene noticed because
    # the golden encoded the fallback. genmap substitutes must not fill
    # these in (see genmap.substitutes), so a missing texture fails here.
    s, bad = scene("health-bubbles")
    for i, size in enumerate(("small", "medium", "large", "mega")):
        if not (bad and i == 3):
            for part in ("cross", "sphere"):
                s.entity(model=f"models/powerups/health/{size}_{part}.md3",
                         origin=stage(-150 + 100 * i, 0, 60),
                         axis=angles(90), fx=MINLIGHT, scale=2.)
    s.camera(stage(0, -210, 60), 90, 0)
    s, bad = scene("detail-levels")
    for i in range(7):
        player(s, tags, stage(-40 + 40 * i, 130 * i - 270, 24), 225)
        s.entity(model=W + "railgun/railgun.md3", origin=stage(-90 + 12 * i, 130 * i - 270, 40),
                 axis=angles(90))
    s.camera(stage(-120, -375, 90), 72, 5, fov=70)
    s, _ = scene("view-weapon")
    eye = stage(0, -300, 60)
    hand, hand_axis = tags.place(W + "machinegun/machinegun_hand.md3", 0, "tag_weapon",
                                 tuple(a + b for a, b in zip(eye, (0, 0, 0))), angles(90, 5))
    for part in ("machinegun", "machinegun_flash"):
        spot, axis = (hand, hand_axis) if part == "machinegun" else tags.place(
            W + "machinegun/machinegun.md3", 0, "tag_flash", hand, hand_axis)
        s.entity(model=f"{W}machinegun/{part}.md3", origin=spot, axis=axis, light=eye,
                 fx=FIRST_PERSON | DEPTHHACK | MINLIGHT)
    s.light(hand, 200, (1, 1, 0))
    s.camera(eye, 90, 5)

    s, _ = scene("beams")
    for i, (kind, shader) in enumerate((("RAIL_CORE", "railCore"), ("RAIL_RINGS", "railDisc"),
                                        ("LIGHTNING", "lightningBoltNew"))):
        s.entity(kind, origin=at("dark", -150, -160, 60 + 50 * i),
                 to=at("dark", 130, 20, 80 + 50 * i), shader=shader, color=(60, 160, 255, 255))
    s.camera(at("dark", 0, -330, 150), 90, 0)
    s, bad = scene("rail-rings")                # along the rail: the rings face the camera
    s.entity("RAIL_RINGS", origin=at("dark", -60, 250, 190), to=at("dark", 4, -342, 147),
             shader="railDisc", color=(255, 90, 60, 255) if bad else (60, 160, 255, 255))
    s.camera(at("dark", 0, -330, 150), 90, 0)
    # The C build shows nothing for RT_BEAM, neither where it should be nor at
    # the origin of the world (both are in view here). Why is not known.
    s, _ = scene("beam")
    s.entity("BEAM", origin=at("lit", -200, 100, 50), to=at("lit", -100, 150, 250), frame=8)
    s.camera(at("lit", -20, -330, 150), 90, 0)
    s, bad = scene("explosions")
    sprites = ("rocketExplosion", "grenadeExplosion", "bulletExplosion", "plasmaExplosion",
               "railExplosion", "bfgExplosion", "bloodExplosion", "smokePuff", "shotgunSmokePuff",
               "hasteSmokePuff", "sprites/plasma1", "bloodTrail", "teleportEffect",
               "sprites/balloon3", "wake")
    for i, shader in enumerate(sprites):
        s.entity("SPRITE", origin=at("dark", -200 + 100 * (i % 5), 0, 50 + 95 * (i // 5)), radius=40,
                 shader=shader, rotation=24 * i, time=9.8 if not bad else 9.6)
    s.camera(at("dark", 0, -230, 150), 90, 0)
    s, bad = scene("marks")
    marks = (("bullet_mrk", 14), ("burn_med_mrk", 60), ("hole_lg_mrk", 40), ("plasma_mrk", 30))
    for i, (shader, radius) in enumerate(marks):
        if not (bad and i == 2):
            s.mark(f"gfx/damage/{shader}", at("lit", -420 + 90 * i, genmap.HALF_Y, 240), (0, -1, 0),
                   radius, turn=20 * i)
            s.mark(f"gfx/damage/{shader}", at("lit", -420 + 90 * i, 50, 0), (0, 0, 1), radius)
    s.mark("bloodMark", at("lit", -236, 100, 80), (0, -1, 0), 40)
    s.mark("gfx/damage/burn_med_mrk", at("lit", 180, 140, 170), (0, 0, -1), 50)
    s.mark("markShadow", at("lit", -100, 60, 0), (0, 0, 1), 24)
    s.camera(at("lit", -160, -190, 170), 100, 8)
    s, bad = scene("lights")
    player(s, tags, at("lit", 0, 0, 24), 250)
    if not bad:
        s.light(at("lit", -120, 40, 100), 220, (.2, .4, 1))
    s.light(at("lit", 300, 300, 100), 300, (1, .3, .2))
    s.camera(at("lit", -100, -330, 160), 80, 8)
    s, _ = scene("polys")
    for i in range(6):
        x = -250 + 100 * i
        s.poly("textures/scene/" + ("leaf", "glow", "letter")[i % 3],
               [stage(x + a, 20 * i, 60 + b) for a, b in ((0, 0), (0, 90), (90, 90), (90, 0))],
               (255, 255 - 40 * i, 40 * i, 255))
    s.camera(stage(0, -250, 110), 90, 0, roll=20, fov=100)
    # Neither defined nor a picture: a polygon gets a white grid, a custom
    # material is ignored, and a skin makes the model invisible (not its weapon).
    s, _ = scene("no-material")
    s.poly("textures/scene/nothere", [stage(x, 0, z) for x, z in
                                      ((-180, 60), (-180, 140), (-100, 140), (-100, 60))])
    s.entity(model=W + "bfg/bfg.md3", origin=stage(-40, -100, 100), shader="textures/scene/nothere")
    player(s, tags, stage(40, -80, 60), 250, "missing")
    s.entity(model="models/nothere.md3", origin=stage(120, -60, 100))
    s.camera(stage(0, -250, 110), 90, 0)
    s, _ = scene("menu-model")                  # a model without a world, in part of the screen
    s.camera(stage(0, -250, 110), 90, 0)
    player(s, tags, (110, 0, -5), 200)
    s.light((60, 60, 60), 400, (1, 1, 1))
    s.camera((0, 0, 0), flags=NOWORLD, fov=40, window=(340, 60, 260, 380))
    return out


# Scene -> what is wrong with it in the negative test. Those that are made in
# the generated pack are listed by the name genmap.py knows.
FAULTS = {
    "aggressor-gallery": "the camera is turned by 2 degrees",
    "oa_shouse-stairs": "nothing is drawn",
    "mirror": "the portal entity is missing",
    "portal-near": "the camera of the portal is 24 units off",
    "sky-clouds": "time is 3 seconds off",
    "players": "one of four players is 6 units off",
    "powerup-shells": "one of four players is missing",
    "items": "one of 21 items is missing",
    "health-bubbles": "the mega health bubble is missing",
    "rail-rings": "rail rings have another color",
    "explosions": "animations are 0.2 seconds off",
    "marks": "two marks are missing",
    "lights": "one of two lights is missing",
}
PACK_FAULTS = {
    "fog-depth": ({"fog-above"}, "fog is thinner: 420 units deep, not 300"),
    "fog-color": ({"fog-inside"}, "fog has another color"),
    "deform": ({"deform", "deform-later", "deform-aside"}, "one of eight deforms is weaker"),
    "blend": ({"material", "material-later"}, "one of 24 materials blends differently"),
    "terrain": ({"terrain"}, "the second layer ignores vertex alpha"),
    "lightmap": ({"sky-box"}, "a lightmap is 15% darker"),
}
