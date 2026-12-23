"""A generated pack: one map of separate rooms, its materials and pictures.

The map has what the maps of the harness pack lack. Every room is a cell of
its own: one leaf, one cluster, and it sees only itself, so a room can be
changed without changing the picture of any other.
Nothing here comes from a game; everything is computed.
"""
import math
import re
import struct
import zlib

CELL = 1280              # rooms are this far apart on the x axis
HALF_X, HALF_Y, HEIGHT = 480, 384, 384
ROOMS = ["lit", "fog", "densefog", "mirror", "portal", "deform", "material",
         "skybox", "terrain", "flare", "stage", "dark"]
SOLID, FOG, SURF_SKY, SURF_NOLIGHT = 1, 64, 4, 0x400
PLANAR, PATCH, SOUP, FLARE = 1, 2, 3, 4
VERTEX_LIT = -3
GRID = (64, 64, 128)


def origin(room: str) -> tuple:
    return (ROOMS.index(room) * CELL, 0, 0)


def at(room: str, x, y, z) -> tuple:
    return (origin(room)[0] + x, y, z)


T = "textures/scene/"


# --- pictures ---------------------------------------------------------------

def tga(width, height, pixel) -> bytes:
    """32-bit TGA; pixel(x, y) gives (r, g, b, a), y counts downwards."""
    out = bytearray(struct.pack("<3B5x4H2B", 0, 0, 2, 0, 0, width, height, 32, 8))
    for y in reversed(range(height)):
        for x in range(width):
            r, g, b, a = (max(0, min(255, int(v))) for v in pixel(x, y))
            out += bytes((b, g, r, a))
    return bytes(out)


def noise(x, y, n, seed=0) -> float:
    """Smooth, repeats every n, 0 to 1."""
    total = 0.0
    for k, (fx, fy, weight) in enumerate(((1, 2, .4), (3, 1, .3), (2, 5, .2), (7, 4, .1))):
        total += weight * (0.5 + 0.5 * math.sin(
            2 * math.pi * (fx * x + fy * y) / n + k * 1.7 + seed))
    return total


def skins() -> dict[str, bytes]:
    """The pack has the player model but not its picture."""
    out = {}
    for skin, color in {"default": (200, 170, 130), "red": (220, 60, 50),
                        "blue": (60, 90, 230), "classic": (90, 180, 90)}.items():
        def cloth(x, y, c=color):
            v = (.6 + .4 * noise(x, y, 64)) * (.5 if x % 16 < 2 or y % 16 < 2 else 1)
            return (*(v * k for k in c), 255)
        out[f"{T}skin_{skin}.tga"] = tga(64, 64, cloth)
        out[f"skins/{skin}.skin"] = "".join(
            f"{part},{T}skin_{skin}.tga\n" for part in ("h_head", "u_torso", "l_legs")).encode()
    out["skins/missing.skin"] = out["skins/red.skin"].replace(b"skin_red", b"nothere")
    return out


def substitutes(pack, materials: set[str], models: set[str]) -> dict[str, bytes]:
    """Pictures for materials that the harness pack defines without having the
    pictures (lava, explosions): a bright spot, colored by the name. Without
    one the engine draws a white grid."""
    have = {n.lower() for n in pack.namelist()}
    text = "\n".join(pack.read(n).decode("latin-1") for n in sorted(have)
                     if n.startswith("scripts/") and n.endswith(".shader"))
    text = re.sub(r"//[^\n]*", "", text)
    wanted, defined = set(), set()
    for name, body in re.findall(r"(?m)^[ \t]*([\w/.-]+)\s*\{((?:[^{}]|\{[^{}]*\})*)\}", text):
        defined.add(name.lower())
        if name.lower() in materials:
            for line in re.findall(r"(?mi)^\s*(?:clamp|anim)?map\s+(.*)$", body):
                wanted |= {w.lower() for w in line.split() if "/" in w}
    # What models name is a picture unless it is defined.
    for model in sorted(models):
        data = pack.read(model)
        count, at_surface = struct.unpack_from("<i", data, 84)[0], \
            struct.unpack_from("<i", data, 100)[0]
        for _ in range(count):
            shaders, at_shaders = struct.unpack_from("<i", data, at_surface + 76)[0], \
                struct.unpack_from("<i", data, at_surface + 92)[0]
            for i in range(shaders):
                raw = data[at_surface + at_shaders + 68 * i:][:64]
                name = raw.split(b"\0")[0].decode("latin-1").lower()
                if name and re.sub(r"\.\w+$", "", name) not in defined:
                    wanted.add(name)
            at_surface += struct.unpack_from("<i", data, at_surface + 104)[0]
    out = {}
    for name in sorted(wanted):
        stem = re.sub(r"\.(tga|jpg|png)$", "", name)
        # Health-bubble and envmap pictures are in the harness pack now;
        # substituting a computed spot for them would mask exactly the
        # missing-asset failure the health-bubbles scene exists to catch.
        if stem.startswith("textures/effects/") and (
                "helth" in stem or "envmap" in stem):
            continue
        if any(stem + e in have for e in (".tga", ".jpg", ".png")):
            continue
        tint = zlib.crc32(stem.encode())
        color = [90 + (tint >> 8 * k & 255) * 165 // 255 for k in range(3)]

        def spot(x, y):
            v = max(0, 1.1 - math.hypot(x - 15.5, y - 15.5) / 16) * (.6 + .4 * noise(x, y, 32))
            return (*(v * c for c in color), 255 * min(1, v))
        out[stem + ".tga"] = tga(32, 32, spot)
    return out


def materials_of(map_file: bytes) -> set[str]:
    offset, length = struct.unpack_from("<2i", map_file, 16)
    return {map_file[i:i + 64].split(b"\0")[0].decode().lower()
            for i in range(offset, offset + length, 72)}


def pictures() -> dict[str, bytes]:
    def brick(x, y):
        row = y // 16
        edge = y % 16 < 2 or (x + row % 2 * 16) % 32 < 2
        shade = 40 * noise(x, y, 64)
        return (70, 66, 60, 255) if edge else (130 + shade, 80 + shade, 55 + shade, 255)

    def tile(x, y):
        on = (x // 16 + y // 16) % 2
        return (150, 155, 165, 255) if on else (60, 75, 95, 255)

    def letter(x, y):     # an F: shows mirrored, rotated and shifted pictures
        stroke = 12 <= x < 22 and 8 <= y < 56 or 12 <= x < 52 and 8 <= y < 18 \
            or 12 <= x < 40 and 28 <= y < 38
        return (250, 220, 60, 255) if stroke else (30, 60, 140 + x, 255)

    def leaf(x, y):       # hard and soft alpha
        d = math.hypot(x - 31.5, y - 31.5)
        return (80, 200, 90, 255 * max(0, min(1, (30 - d) / 20)))

    def glow(x, y):
        v = max(0, 1 - math.hypot(x - 31.5, y - 31.5) / 31) ** 2 * 255
        return (v, v, v, v)

    def cloud(x, y):
        v = max(0, noise(x, y, 64, 2) - .35) * 1.5
        return (255 * v, 235 * v, 215 * v, 255 * v)

    def grass(x, y):
        return (50 + 50 * noise(x, y, 64), 110 + 70 * noise(x, y, 64, 1), 40, 255)

    def rock(x, y):
        v = 90 + 110 * noise(x, y, 64, 3)
        return (v, v * .9, v * .75, 255)

    out = {f"textures/scene/{f.__name__}.tga": tga(64, 64, f)
           for f in (brick, tile, letter, leaf, glow, cloud, grass, rock)}
    for i, color in enumerate(((220, 60, 50), (60, 200, 70), (70, 90, 230))):
        out[f"textures/scene/anim{i}.tga"] = tga(8, 8, lambda x, y, c=color: (*c, 255))
    # Each side of the sky box has its own color and a pattern with an up side.
    sides = {"rt": (200, 90, 70), "lf": (80, 180, 90), "bk": (80, 110, 210),
             "ft": (210, 190, 80), "up": (60, 70, 130), "dn": (70, 50, 40)}
    for side, color in sides.items():
        def face(x, y, c=color):
            mark = abs(x - 64) < (y - 20) / 3 and 20 < y < 60
            return (*((255, 255, 255) if mark else
                      (v * (1.2 - y / 160) for v in c)), 255)
        out[f"textures/scene/env_{side}.tga"] = tga(128, 128, face)
    return out


# --- materials --------------------------------------------------------------

def stage(*lines) -> str:
    return "\t{\n" + "".join(f"\t\t{x}\n" for x in lines) + "\t}\n"


PLAIN = stage(f"map {T}letter.tga", "rgbGen vertex")

DEFORMS = {       # general lines, stages; shown in the room "deform"
    "wave": ("deformVertexes wave 64 sin 0 20 0 0.4\ncull disable", PLAIN),
    "waveflat": ("deformVertexes wave 32 triangle 8 14 0.3 0.7\ncull disable", PLAIN),
    "bulge": ("deformVertexes bulge 3 24 2", PLAIN),
    "move": ("deformVertexes move 20 0 24 sin 0 1 0.2 0.5", PLAIN),
    "normal": ("deformVertexes normal 0.6 3", stage(
        f"map {T}cloud.tga", "tcGen environment")),
    "autosprite": ("deformVertexes autoSprite\ncull disable", stage(
        f"map {T}glow.tga", "blendFunc add", "rgbGen vertex")),
    "autosprite2": ("deformVertexes autoSprite2\ncull disable", stage(
        f"map {T}letter.tga", "rgbGen vertex")),
    "text": ("deformVertexes text0\ncull disable", stage(
        "map gfx/2d/bigchars.tga", "blendFunc blend", "rgbGen identity")),
}
MATERIALS = {     # shown in the room "material"
    "scroll": ("", stage(f"map {T}letter.tga", "tcMod scroll 0.3 0.1")),
    "scale": ("", stage(f"map {T}letter.tga", "tcMod scale 2 3")),
    "rotate": ("", stage(f"map {T}letter.tga", "tcMod rotate 40")),
    "stretch": ("", stage(f"map {T}letter.tga", "tcMod stretch sin 1 0.4 0 0.3")),
    "turb": ("", stage(f"map {T}letter.tga", "tcMod turb 0 0.1 0 0.4")),
    "transform": ("", stage(f"map {T}letter.tga", "tcMod transform 1 0.4 -0.4 1 0.2 0")),
    "environment": ("", stage(f"map {T}letter.tga", "tcGen environment")),
    "vector": ("", stage(f"map {T}letter.tga", "tcGen vector ( 0.01 0 0.005 ) ( 0 0 0.01 )")),
    "clamp": ("", stage(f"clampMap {T}letter.tga", "tcMod scale 2 2")),
    "animation": ("", stage(f"animMap 2 {T}anim0.tga {T}anim1.tga {T}anim2.tga")),
    "wavecolor": ("", stage(f"map {T}tile.tga", "rgbGen wave sawtooth 0.2 0.8 0 0.3")),
    "constcolor": ("", stage(f"map {T}tile.tga", "rgbGen const ( 0.2 0.9 0.4 )")),
    "vertexcolor": ("", stage(f"map {T}tile.tga", "rgbGen exactVertex")),
    "gt0": ("cull disable", stage(f"map {T}leaf.tga", "alphaFunc GT0")),
    "lt128": ("cull disable", stage(f"map {T}leaf.tga", "alphaFunc LT128")),
    "ge128": ("cull disable", stage(f"map {T}leaf.tga", "alphaFunc GE128")),
    "blend": ("", stage(f"map {T}leaf.tga", "blendFunc blend")),
    "add": ("", stage(f"map {T}glow.tga", "blendFunc add")),
    "filter": ("", stage(f"map {T}letter.tga", "blendFunc filter")),
    "invert": ("", stage(f"map {T}cloud.tga",
                         "blendFunc GL_ONE_MINUS_DST_COLOR GL_ONE_MINUS_SRC_COLOR")),
    "layers": ("", stage(f"map {T}tile.tga")
               + stage(f"map {T}leaf.tga", "blendFunc blend", "tcMod scroll 0 0.2")
               + stage("map $lightmap", "blendFunc filter")),
    "equal": ("", stage(f"map {T}leaf.tga", "alphaFunc GE128", "depthWrite")
              + stage(f"map {T}cloud.tga", "blendFunc add", "depthFunc equal")),
    "alphawave": ("", stage(f"map {T}tile.tga", "blendFunc blend",
                            "alphaGen wave sin 0.5 0.4 0 0.3")),
    "backsides": ("cull back", stage(f"map {T}letter.tga")),    # seen from the front: nothing
}


def materials(fault=frozenset()) -> str:
    def fog(color, depth):
        return f"surfaceparm fog\nsurfaceparm trans\nsurfaceparm nonsolid\nfogparms ( {color} ) {depth}"

    deforms, flat = dict(DEFORMS), dict(MATERIALS)
    if "deform" in fault:
        deforms["wave"] = (deforms["wave"][0].replace(" 20 ", " 12 "), PLAIN)
    if "blend" in fault:
        flat["filter"] = ("", flat["filter"][1].replace("filter", "add"))
    terrain = stage(f"map {T}grass.tga") + stage(
        f"map {T}rock.tga", "blendFunc blend",
        "alphaGen " + ("identity" if "terrain" in fault else "vertex")) + stage(
        "map $lightmap", "blendFunc filter")
    defs = {
        "fog": (fog("0.6 0.35 0.15", 420 if "fog-depth" in fault else 300), stage(
            f"map {T}cloud.tga", "blendFunc add", "tcMod scale 0.5 0.5",
            "tcMod scroll 0.02 0.03", "rgbGen const ( 0.2 0.15 0.1 )")),
        "densefog": (fog("0.5 0.35 0.65" if "fog-color" in fault else "0.35 0.5 0.65", 500), ""),
        "mirror": ("portal\nsurfaceparm nolightmap", stage(
            f"map {T}cloud.tga", "blendFunc add", "rgbGen const ( 0.1 0.1 0.2 )", "depthWrite")),
        "portal": ("portal\nsurfaceparm nolightmap", stage(
            f"map {T}glow.tga", "blendFunc blend", "alphaGen portal 700",
            "rgbGen identity", "depthWrite")),
        "skybox": (f"surfaceparm sky\nsurfaceparm noimpact\nsurfaceparm nolightmap\n"
                   f"skyparms {T}env 512 -", stage(
                       f"map {T}cloud.tga", "blendFunc add",
                       "tcMod scale 3 3", "tcMod scroll 0.05 0.02")),
        "clouds": ("surfaceparm sky\nsurfaceparm noimpact\nsurfaceparm nolightmap\n"
                   "skyparms - 256 -", stage(
                       f"map {T}rock.tga", "rgbGen const ( 0.4 0.5 0.9 )")
                   + stage(f"map {T}cloud.tga", "blendFunc add",
                           "tcMod scale 2 2", "tcMod scroll 0.1 0.05")),
        "terrain": ("", terrain),
        "glass": ("surfaceparm trans\ncull disable", stage(
            f"map {T}leaf.tga", "blendFunc blend")),
    }
    defs |= {f"deform_{k}": v for k, v in deforms.items()}
    defs |= {f"material_{k}": v for k, v in flat.items()}
    return "".join(f"{T}{name}\n{{\n" + "".join(f"\t{x}\n" for x in general.split("\n") if x)
                   + stages + "}\n\n" for name, (general, stages) in defs.items())


# --- map --------------------------------------------------------------------

def cross(a, b):
    return (a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])


def unit(v):
    length = math.sqrt(sum(x * x for x in v)) or 1.0
    return tuple(x / length for x in v)


class Map:
    def __init__(self):
        self.shaders, self.flags = [], {}
        self.planes, self.brushes, self.sides = [], [], []
        self.verts, self.indexes, self.fogs = [], [], []
        self.surfaces = {r: [] for r in ROOMS}
        self.room_brushes = {r: [] for r in ROOMS}

    def shader(self, name, surface=0, contents=SOLID) -> int:
        key = (name, surface, contents)
        if key not in self.shaders:
            self.shaders.append(key)
        return self.shaders.index(key)

    def plane(self, normal, dist) -> int:
        self.planes += [(*normal, dist), (*(-n for n in normal), -dist)]
        return len(self.planes) - 2

    def brush(self, room, lo, hi, shader) -> int:
        lo, hi = at(room, *lo), at(room, *hi)
        first = len(self.sides)
        for axis in range(3):
            n = tuple(float(k == axis) for k in range(3))
            self.sides += [(self.plane(tuple(-v for v in n), -lo[axis]), shader),
                           (self.plane(n, hi[axis]), shader)]
        self.brushes.append((first, 6, shader))
        self.room_brushes[room].append(len(self.brushes) - 1)
        return len(self.brushes) - 1

    def surface(self, room, shader, kind, verts, indexes, normal, lightmap=1,
                fog=-1, size=(0, 0), place=(0, 0, 0), vectors=None):
        """verts: (position, (s, t), lightmap (s, t), normal, color)"""
        a, b = vectors or ((0, 0, 0), (0, 0, 0))
        self.surfaces[room].append(struct.pack(
            "<12i12f2i", shader, fog, kind, len(self.verts), len(verts),
            len(self.indexes), len(indexes), lightmap, 0, 0, 0, 0,
            *place, *a, *b, *normal, *size))
        self.verts += [struct.pack("<10f4B", *at(room, *p), *st, *lm, *n, *c)
                       for p, st, lm, n, c in verts]
        self.indexes += indexes

    def sheet(self, room, name, corner, right, up, steps=(1, 1), tiles=(1, 1),
              kind=PLANAR, lightmap=1, fog=-1, flags=0, color=None, height=None):
        """A flat grid that faces cross(right, up)."""
        normal = unit(cross(right, up))
        nx, ny = steps
        verts = []
        for j in range(ny + 1):
            for i in range(nx + 1):
                u, v = i / nx, j / ny
                p = tuple(corner[k] + right[k] * u + up[k] * v for k in range(3))
                n = normal
                if height:
                    p, n = height(u, v, p)
                verts.append((p, (u * tiles[0], (1 - v) * tiles[1]),
                              (.02 + .96 * u, .02 + .96 * v), n,
                              color(u, v) if color else (255, 255, 255, 255)))
        indexes = []
        for j in range(ny):      # clockwise seen from the front
            for i in range(nx):
                a = j * (nx + 1) + i
                indexes += [a, a + nx + 1, a + 1, a + 1, a + nx + 1, a + nx + 2]
        self.surface(room, self.shader(name, flags), kind, verts, indexes,
                     normal, lightmap, fog)

    def box(self, room, name, lo, hi, fog=-1, lightmap=1):
        """A block to look at from outside."""
        (x0, y0, z0), (x1, y1, z1) = lo, hi
        dx, dy, dz = x1 - x0, y1 - y0, z1 - z0
        t = dx / 64, dy / 64, dz / 64
        for corner, right, up, tiles in (
                ((x0, y0, z0), (dx, 0, 0), (0, 0, dz), (t[0], t[2])),
                ((x1, y1, z0), (-dx, 0, 0), (0, 0, dz), (t[0], t[2])),
                ((x0, y1, z0), (0, -dy, 0), (0, 0, dz), (t[1], t[2])),
                ((x1, y0, z0), (0, dy, 0), (0, 0, dz), (t[1], t[2])),
                ((x0, y0, z1), (dx, 0, 0), (0, dy, 0), (t[0], t[1]))):
            self.sheet(room, name, corner, right, up, tiles=tiles, fog=fog,
                       lightmap=lightmap)

    def room(self, room, wall=T + "brick", floor=T + "tile", roof=T + "rock",
             fog=-1, lightmap=1, without=(), flags=0):
        x, y, z = HALF_X, HALF_Y, HEIGHT
        faces = {
            "north": (wall, (-x, y, 0), (2 * x, 0, 0), (0, 0, z), (7, 3)),
            "south": (wall, (x, -y, 0), (-2 * x, 0, 0), (0, 0, z), (7, 3)),
            "east": (wall, (x, y, 0), (0, -2 * y, 0), (0, 0, z), (6, 3)),
            "west": (wall, (-x, -y, 0), (0, 2 * y, 0), (0, 0, z), (6, 3)),
            "floor": (floor, (-x, -y, 0), (2 * x, 0, 0), (0, 2 * y, 0), (7, 6)),
            "roof": (roof, (-x, y, z), (2 * x, 0, 0), (0, -2 * y, 0), (7, 6)),
        }
        for side, (name, corner, right, up, tiles) in faces.items():
            if side not in without:
                self.sheet(room, name, corner, right, up, tiles=tiles, fog=fog,
                           lightmap=lightmap, flags=SURF_SKY if "sky" in name
                           or "clouds" in name else flags)
        solid = self.shader(T + "brick")
        w = 32
        for lo, hi in (((-x, -y, -w), (x, y, 0)), ((-x, -y, z), (x, y, z + w)),
                       ((-x - w, -y, 0), (-x, y, z)), ((x, -y, 0), (x + w, y, z)),
                       ((-x, -y - w, 0), (x, -y, z)), ((-x, y, 0), (x, y + w, z))):
            self.brush(room, lo, hi, solid)

    def fog(self, room, name, lo, hi, visible_side) -> int:
        brush = self.brush(room, lo, hi, self.shader(name, 0, FOG))
        self.fogs.append(struct.pack("<64s2i", name.encode(), brush, visible_side))
        return len(self.fogs) - 1

    def patch(self, room, name, points, size, lightmap):
        """points: control points, row by row"""
        w, h = size
        verts = []
        for k, p in enumerate(points):
            i, j = k % w, k // w
            verts.append((p, (2 * i / (w - 1), 2 * j / (h - 1)),
                          (i / (w - 1), j / (h - 1)), (0, 0, 1), (255,) * 4))
        lo = tuple(min(p[k] for p in points) for k in range(3))
        hi = tuple(max(p[k] for p in points) for k in range(3))
        self.surface(room, self.shader(name), PATCH, verts, [], (0, 0, 0),
                     lightmap, size=size, vectors=(at(room, *lo), at(room, *hi)))


def build_rooms(m: Map, fault):
    m.room("lit", lightmap=0)
    m.box("lit", T + "letter", (-300, 100, 0), (-172, 228, 128), lightmap=0)
    # An arch of two curves, and a tower of triangles with colors of its own
    arch = [(x, y, z) for y in (40, 140, 240)
            for x, z in ((40, 0), (40, 200), (180, 200), (320, 200), (320, 0))]
    m.patch("lit", T + "rock", arch, (5, 3), 0)
    n = 24
    verts, indexes = [], []
    for j in range(5):
        for i in range(n + 1):
            a = 2 * math.pi * i / n
            r = 50 - 8 * j
            normal = (math.cos(a), math.sin(a), .2)
            verts.append(((-60 + r * normal[0], 180 + r * normal[1], 60 * j),
                          (4 * i / n, j), (0, 0), unit(normal),
                          (int(127 + 127 * normal[0]), 60 + 45 * j,
                           int(127 + 127 * normal[1]), 255)))
    for j in range(4):
        for i in range(n):
            a = j * (n + 1) + i
            indexes += [a, a + n + 1, a + 1, a + 1, a + n + 1, a + n + 2]
    m.surface("lit", m.shader(T + "tile"), SOUP, verts, indexes, (0, 0, 0), VERTEX_LIT)

    fog = m.fog("fog", T + "fog", (-HALF_X, -HALF_Y, 0), (HALF_X, HALF_Y, 140), 5)
    m.room("fog", fog=fog)
    for i, x in enumerate((-300, -100, 100, 300)):
        m.box("fog", T + "letter", (x - 30, i * 90 - 60, 0), (x + 30, i * 90, 110 + 40 * i), fog=fog)
    m.sheet("fog", T + "glass", (-60, -120, 20), (140, 0, 0), (0, 0, 140), fog=fog)
    m.sheet("fog", T + "fog", (-HALF_X, -HALF_Y, 140), (2 * HALF_X, 0, 0),
            (0, 2 * HALF_Y, 0), tiles=(4, 4))

    fog = m.fog("densefog", T + "densefog", (-HALF_X, -HALF_Y, 0), (HALF_X, HALF_Y, HEIGHT), -1)
    m.room("densefog", fog=fog)
    for i, x in enumerate((-300, -100, 100, 300)):
        m.box("densefog", T + "letter", (x - 30, i * 120 - 160, 0), (x + 30, i * 120 - 100, 220), fog=fog)

    for room, name in (("mirror", "mirror"), ("portal", "portal")):
        m.room(room)
        m.sheet(room, T + name, (-160, HALF_Y - 8, 40), (320, 0, 0), (0, 0, 240),
                lightmap=VERTEX_LIT, flags=SURF_NOLIGHT)
    m.box("mirror", T + "letter", (200, -60, 0), (280, 20, 80))

    def rainbow(u, v):
        return (int(255 * u), int(255 * v), 160, 255)

    def panels(room, names, columns, size, steps):
        rows = math.ceil(len(names) / columns)
        for k, name in enumerate(names):
            x = (k % columns - (columns - 1) / 2) * (2 * HALF_X - 40) / columns
            z = HEIGHT - (k // columns + .5) * HEIGHT / rows
            st = steps.get(name.split("_")[1], steps[""])
            w, h = (size, size) if "text" not in name else (size, size / 3)
            m.sheet(room, T + name, (x - w / 2, HALF_Y - 40, z - h / 2), (w, 0, 0),
                    (0, 0, h), steps=st, color=rainbow, lightmap=1 if "layers" in name
                    else VERTEX_LIT, kind=PLANAR if "layers" in name else SOUP)

    m.room("deform")
    one = {"": (8, 8), "autosprite": (1, 1), "autosprite2": (1, 1), "text": (1, 1)}
    panels("deform", [f"deform_{k}" for k in DEFORMS], 4, 130, one)
    m.room("material")
    panels("material", [f"material_{k}" for k in MATERIALS], 8, 92, {"": (2, 2)})

    m.room("skybox", wall=T + "skybox", roof=T + "skybox", lightmap=2)
    m.box("skybox", T + "brick", (-200, 100, 0), (-100, 200, 160), lightmap=2)
    m.box("skybox", T + "tile", (150, 150, 0), (220, 220, 240), lightmap=2)

    def ground(u, v):
        return 90 * math.sin(5 * u) * math.sin(4 * v + .5) + 60 * u * v + 95

    def hill(u, v, p):
        e = .01
        dx = (ground(u + e, v) - ground(u - e, v)) / (2 * e * 2 * HALF_X)
        dy = (ground(u, v + e) - ground(u, v - e)) / (2 * e * 2 * HALF_Y)
        return (p[0], p[1], ground(u, v)), unit((-dx, -dy, 1))

    def height_alpha(u, v):
        return (255, 255, 255, int(max(0, min(1, (ground(u, v) - 60) / 120)) * 255))

    m.room("terrain", wall=T + "clouds", roof=T + "clouds", without=("floor",))
    m.sheet("terrain", T + "terrain", (-HALF_X, -HALF_Y, 0), (2 * HALF_X, 0, 0),
            (0, 2 * HALF_Y, 0), steps=(20, 20), tiles=(10, 8), kind=SOUP,
            color=height_alpha, height=hill)

    m.room("flare")
    m.box("flare", T + "brick", (20, 100, 0), (120, 160, 260))
    for x, z, color in ((-250, 200, (1, .5, .3)), (-120, 120, (.4, 1, .5)),
                        (70, 150, (1, 1, 1)), (250, 220, (.4, .6, 1))):
        m.surface("flare", m.shader("flareShader", 0, 0), FLARE, [], [], (0, -1, 0),
                  -1, place=at("flare", x, HALF_Y - 4, z), vectors=(color, (0, 0, 0)))
    m.room("stage")
    m.room("dark", lightmap=3)


def lightmaps(fault) -> bytes:
    """0 for the room "lit", 2 for "skybox", 3 for "dark", 1 for the others."""
    def spots(x, y):
        v = .25 + sum(a * math.exp(-((x - cx) ** 2 + (y - cy) ** 2) / (2 * r * r))
                      for cx, cy, r, a in ((30, 90, 18, 1), (95, 60, 25, .8), (60, 20, 12, .6)))
        return 150 * v, 130 * v, 100 * v

    def slope(x, y):
        return 60 + .5 * y, 65 + .5 * y, 75 + .3 * y + .2 * x

    def evening(x, y):
        return (v * (.85 if "lightmap" in fault else 1) for v in slope(y, x))

    def dark(x, y):
        return 6 + x / 20, 6, 8 + y / 20
    return bytes(max(0, min(255, int(v))) for f in (spots, slope, evening, dark)
                 for y in range(128) for x in range(128) for v in f(x, y))


def bsp(fault=frozenset()) -> bytes:
    m = Map()
    build_rooms(m, fault)
    lo, hi = (-640, -512, -128), ((len(ROOMS) - 1) * CELL + 640, 512, 512)
    surfaces, leaf_surfaces, leaves, leaf_brushes = [], [], [], []
    for i, room in enumerate(ROOMS):
        box = ((i * CELL - 640, *lo[1:]), (i * CELL + 640, *hi[1:]))
        leaves.append(struct.pack("<12i", i, 0, *box[0], *box[1],
                                  len(surfaces), len(m.surfaces[room]),
                                  len(leaf_brushes), len(m.room_brushes[room])))
        leaf_brushes += m.room_brushes[room]
        surfaces += m.surfaces[room]
    leaf_surfaces = list(range(len(surfaces)))
    nodes = []
    for i in range(len(ROOMS) - 1):         # room i is behind plane i
        front = i + 1 if i + 2 < len(ROOMS) else -(i + 2)
        nodes.append(struct.pack("<9i", m.plane((1., 0., 0.), i * CELL + 640.),
                                 front, -(i + 1), i * CELL - 640, *lo[1:], *hi))
    row = (len(ROOMS) + 63) // 64 * 8
    vis = struct.pack("<2i", len(ROOMS), row) + b"".join(
        (1 << i).to_bytes(row, "little") for i in range(len(ROOMS)))
    first = [math.ceil(lo[k] / GRID[k]) for k in range(3)]
    last = [math.floor(hi[k] / GRID[k]) for k in range(3)]
    grid = bytearray()
    for z in range(first[2], last[2] + 1):
        for y in range(first[1], last[1] + 1):
            for x in range(first[0], last[0] + 1):
                s = 0.5 + 0.5 * math.sin(x * .7)
                grid += bytes((45, 45, 55, int(120 + 80 * s), int(140 + 20 * z), 130,
                               32, (y * 16) % 256))
    entities = ('{\n"classname" "worldspawn"\n"message" "renderer scenes"\n}\n'
                '{\n"classname" "info_player_deathmatch"\n"origin" "0 -200 40"\n}\n')
    model = struct.pack("<6f4i", *lo, *hi, 0, len(surfaces), 0, len(m.brushes))
    lumps = [
        entities.encode() + b"\0",
        b"".join(struct.pack("<64s2i", n.encode(), s, c) for n, s, c in m.shaders),
        b"".join(struct.pack("<4f", *p) for p in m.planes), b"".join(nodes), b"".join(leaves),
        struct.pack(f"<{len(leaf_surfaces)}i", *leaf_surfaces),
        struct.pack(f"<{len(leaf_brushes)}i", *leaf_brushes), model,
        b"".join(struct.pack("<3i", *b) for b in m.brushes),
        b"".join(struct.pack("<2i", *s) for s in m.sides), b"".join(m.verts),
        struct.pack(f"<{len(m.indexes)}i", *m.indexes), b"".join(m.fogs), b"".join(surfaces),
        lightmaps(fault), bytes(grid), vis]
    out, offset = [], 8 + 8 * len(lumps)
    header = struct.pack("<4si", b"IBSP", 46)
    for lump in lumps:
        header += struct.pack("<2i", offset, len(lump))
        lump += b"\0" * (-len(lump) % 4)
        out.append(lump)
        offset += len(lump)
    return header + b"".join(out)
