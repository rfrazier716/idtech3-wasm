#!/usr/bin/env python3
"""Minimal Quake III .map -> .bsp (IBSP version 46) compiler, stdlib only.

Scope: axis-aligned box brushes only -- exactly the class of map caulk's
Tier-2 builders (add_room_shell / add_box / place_entity bounds) produce.
Anything else (non-axial planes, brushes without exactly one face per axis
direction, patches) is rejected with a clear error instead of being
silently miscompiled. This is not a q3map2 replacement: no CSG, no BSP
splitting, no real vis or lighting.

How the output is laid out (cross-checked against engine/code/qcommon/
qfiles.h, cm_load.c, renderergl1/tr_bsp.c, and the working synthetic BSP
generator harness/checks/renderer-scenes/genmap.py):

  * Model 0 is worldspawn; each brush entity gets the next inline model
    and a "model" "*N" key in the entities lump. Brush-entity geometry is
    stored relative to the entity origin (the engine transforms inline
    models by the entity origin for both collision and rendering, and
    SV_SetBrushModel takes mins/maxs straight from the model bounds), so
    the compiler subtracts the origin from that entity's brushes/surfaces.
    A brush entity without an origin key gets origin "0 0 0".
  * Collision: one node whose both children are the single leaf, and that
    leaf references every world brush. Traces therefore test all world
    brushes; inline models get their brush list from the model lump
    (CMod_LoadSubmodels). Brush sides are emitted in -x,+x,-y,+y,-z,+z
    order because CM_BoundBrush assumes the first six sides are axial in
    exactly that order. Planes are stored in opposite pairs (index^1).
  * Rendering: one planar surface per brush face (hidden faces included;
    depth testing sorts it out in a sealed room), shader name
    "textures/<material>", one constant-color lightmap page (plus a spare
    page, avoiding the renderer's single-lightmap fullbright hack), and
    lightmapVecs[2] set to the face normal because ParseFace reads the
    surface plane from there.
  * Vis: a single cluster that sees itself. Lightgrid: sized from the
    world bounds exactly as R_LoadLightGrid computes it (64x64x128 grid
    unless worldspawn sets _gridsize), constant ambient/directed light.

Texture coordinates use a nominal 128-unit repeat (s = u / (128*scale)),
honoring the .map shift/scale/rotation fields; the real texture size is
not consulted.

Usage:
    map2bsp.py pushcube.map [pushcube.bsp]
    map2bsp.py --check pushcube.bsp     # structural validation + summary
"""

import math
import re
import struct
import sys
from pathlib import Path

CONTENTS = {
    "solid": 1,            # CONTENTS_SOLID
    "mover": 1,            # solid; the game moves it
    "trigger": 0x40000000,  # CONTENTS_TRIGGER
    "clip": 0x10000 | 0x20000,  # PLAYERCLIP | MONSTERCLIP
    "player_clip": 0x10000,
    "water": 32,           # CONTENTS_WATER
}
SURF_NODRAW = 0x80
LIGHTMAP_SIZE = 128
TEX_REPEAT = 128.0

LUMP_NAMES = [
    "entities", "shaders", "planes", "nodes", "leafs", "leafsurfaces",
    "leafbrushes", "models", "brushes", "brushsides", "drawverts",
    "drawindexes", "fogs", "surfaces", "lightmaps", "lightgrid",
    "visibility",
]
# Record sizes from qfiles.h; 0 = variable.
LUMP_RECORD = [0, 72, 16, 36, 48, 4, 4, 40, 12, 8, 44, 4, 72, 104, 0, 8, 0]


class MapError(Exception):
    pass


# --------------------------------------------------------------------------
# .map parsing
# --------------------------------------------------------------------------

class Face:
    __slots__ = ("normal", "dist", "material", "shift", "rotation", "scale")

    def __init__(self, normal, dist, material, shift, rotation, scale):
        self.normal = normal
        self.dist = dist
        self.material = material
        self.shift = shift
        self.rotation = rotation
        self.scale = scale


class Brush:
    """An axis-aligned box: bounds plus one Face per direction."""

    def __init__(self, mins, maxs, faces, contents):
        self.mins = mins    # [x, y, z]
        self.maxs = maxs
        self.faces = faces  # dict (axis, sign) -> Face, sign in (-1, +1)
        self.contents = contents


class Entity:
    def __init__(self):
        self.kv = []        # list of (key, value), order preserved
        self.brushes = []

    def get(self, key, default=None):
        for k, v in self.kv:
            if k == key:
                return v
        return default

    @property
    def classname(self):
        return self.get("classname", "")


PLANE_RE = re.compile(
    r"^\(\s*([-\d.]+)\s+([-\d.]+)\s+([-\d.]+)\s*\)\s*"
    r"\(\s*([-\d.]+)\s+([-\d.]+)\s+([-\d.]+)\s*\)\s*"
    r"\(\s*([-\d.]+)\s+([-\d.]+)\s+([-\d.]+)\s*\)\s+"
    r"(\S+)\s+([-\d.]+)\s+([-\d.]+)\s+([-\d.]+)\s+([-\d.]+)\s+([-\d.]+)"
    r"(?:\s+([-\d.]+)\s+([-\d.]+)\s+([-\d.]+))?\s*$"
)
KV_RE = re.compile(r'^"([^"]*)"\s+"([^"]*)"$')
CAULK_BRUSH_RE = re.compile(r"^//\s*caulk:brush\s+\S+\s+(\S+)")


def parse_plane_line(line, where):
    m = PLANE_RE.match(line)
    if not m:
        raise MapError(f"{where}: cannot parse brush plane line: {line!r}")
    nums = [float(m.group(i)) for i in range(1, 10)]
    p1, p2, p3 = nums[0:3], nums[3:6], nums[6:9]
    # Caulk (and Radiant) winding: the outward normal is
    # normalize(cross(p3-p1, p2-p1)); dist = dot(normal, p1).
    a = [p3[i] - p1[i] for i in range(3)]
    b = [p2[i] - p1[i] for i in range(3)]
    n = [a[1] * b[2] - a[2] * b[1],
         a[2] * b[0] - a[0] * b[2],
         a[0] * b[1] - a[1] * b[0]]
    length = math.sqrt(sum(x * x for x in n))
    if length == 0:
        raise MapError(f"{where}: degenerate brush plane: {line!r}")
    n = [x / length for x in n]
    dist = sum(n[i] * p1[i] for i in range(3))
    material = m.group(10)
    shift = (float(m.group(11)), float(m.group(12)))
    rotation = float(m.group(13))
    scale = (float(m.group(14)), float(m.group(15)))
    if scale[0] == 0 or scale[1] == 0:
        raise MapError(f"{where}: zero texture scale in: {line!r}")
    return Face(n, dist, material, shift, rotation, scale)


def brush_from_faces(faces, contents, where):
    if len(faces) != 6:
        raise MapError(
            f"{where}: brush has {len(faces)} faces; only 6-face "
            "axis-aligned box brushes are supported"
        )
    by_dir = {}
    for face in faces:
        axis = max(range(3), key=lambda i: abs(face.normal[i]))
        if abs(abs(face.normal[axis]) - 1.0) > 1e-6:
            raise MapError(
                f"{where}: non-axis-aligned brush plane with normal "
                f"{face.normal}; only axis-aligned box brushes are supported"
            )
        sign = 1 if face.normal[axis] > 0 else -1
        if (axis, sign) in by_dir:
            raise MapError(
                f"{where}: duplicate brush face for axis {axis} sign {sign}"
            )
        by_dir[(axis, sign)] = face
    mins, maxs = [], []
    for axis in range(3):
        if (axis, -1) not in by_dir or (axis, 1) not in by_dir:
            raise MapError(f"{where}: brush is missing a face on axis {axis}")
        mins.append(-by_dir[(axis, -1)].dist)
        maxs.append(by_dir[(axis, 1)].dist)
        if not mins[axis] < maxs[axis]:
            raise MapError(
                f"{where}: brush bounds inverted on axis {axis} "
                f"({mins[axis]} .. {maxs[axis]}); check plane winding "
                "(outward normal = cross(p3-p1, p2-p1))"
            )
    return Brush(mins, maxs, by_dir, contents)


def parse_map(text):
    entities = []
    ent = None
    brush_faces = None
    brush_contents = CONTENTS["solid"]
    pending_contents = None
    for lineno, raw in enumerate(text.splitlines(), 1):
        line = raw.strip()
        if not line:
            continue
        if line.startswith("//"):
            m = CAULK_BRUSH_RE.match(line)
            if m:
                name = m.group(1)
                if name not in CONTENTS:
                    raise MapError(
                        f"line {lineno}: unknown caulk brush contents {name!r}"
                    )
                pending_contents = CONTENTS[name]
            continue
        # Strip trailing comment (caulk appends "// face:<id>").
        if "//" in line and not line.startswith('"'):
            line = line[: line.index("//")].strip()
        where = f"line {lineno}"
        if line == "{":
            if ent is None:
                ent = Entity()
            elif brush_faces is None:
                brush_faces = []
                brush_contents = (
                    pending_contents
                    if pending_contents is not None
                    else CONTENTS["solid"]
                )
                pending_contents = None
            else:
                raise MapError(f"{where}: nested brush (patches unsupported)")
        elif line == "}":
            if brush_faces is not None:
                ent.brushes.append(
                    brush_from_faces(brush_faces, brush_contents, where)
                )
                brush_faces = None
            elif ent is not None:
                entities.append(ent)
                ent = None
            else:
                raise MapError(f"{where}: unmatched '}}'")
        elif brush_faces is not None:
            brush_faces.append(parse_plane_line(line, where))
        elif ent is not None:
            m = KV_RE.match(line)
            if not m:
                raise MapError(f"{where}: cannot parse entity line: {line!r}")
            ent.kv.append((m.group(1), m.group(2)))
        else:
            raise MapError(f"{where}: content outside entity: {line!r}")
    if ent is not None or brush_faces is not None:
        raise MapError("unexpected end of file inside entity/brush")
    if not entities:
        raise MapError("map has no entities")
    return entities


# --------------------------------------------------------------------------
# BSP building
# --------------------------------------------------------------------------

class BspBuilder:
    def __init__(self):
        self.shaders = []       # (name, surface_flags, content_flags)
        self.planes = []        # (nx, ny, nz, dist), opposite pairs
        self.brushes = []       # (first_side, num_sides, shader_num)
        self.brushsides = []    # (plane_num, shader_num)
        self.verts = []         # packed drawVert_t
        self.indexes = []
        self.surfaces = []      # packed dsurface_t

    def shader(self, material, contents):
        if material in ("common/caulk", "common/nodraw"):
            surface_flags = SURF_NODRAW
        else:
            surface_flags = 0
        name = material if material.startswith("textures/") else "textures/" + material
        if len(name) >= 64:
            raise MapError(f"shader name too long for BSP: {name!r}")
        key = (name, surface_flags, contents)
        if key not in self.shaders:
            self.shaders.append(key)
        return self.shaders.index(key)

    def plane(self, normal, dist):
        key = tuple(round(v, 4) for v in (*normal, dist))
        for i, p in enumerate(self.planes):
            if tuple(round(v, 4) for v in p) == key:
                return i
        # Planes come in opposite pairs: index^1 is the flipped plane.
        self.planes.append((*normal, dist))
        self.planes.append((tuple(-v for v in normal) + (-dist,)))
        return len(self.planes) - 2

    def add_brush(self, brush, offset):
        """Append collision brush + one surface per face. Returns
        (brush_index, first_surface, num_surfaces)."""
        mins = [brush.mins[i] - offset[i] for i in range(3)]
        maxs = [brush.maxs[i] - offset[i] for i in range(3)]
        first_side = len(self.brushsides)
        # CM_BoundBrush assumes sides[0..5] are -x,+x,-y,+y,-z,+z.
        for axis in range(3):
            for sign in (-1, 1):
                face = brush.faces[(axis, sign)]
                normal = [0.0, 0.0, 0.0]
                normal[axis] = float(sign)
                dist = maxs[axis] if sign > 0 else -mins[axis]
                self.brushsides.append((
                    self.plane(normal, dist),
                    self.shader(face.material, brush.contents),
                ))
        brush_index = len(self.brushes)
        any_face = brush.faces[(0, -1)]
        self.brushes.append((
            first_side, 6, self.shader(any_face.material, brush.contents)
        ))
        first_surface = len(self.surfaces)
        for axis in range(3):
            for sign in (-1, 1):
                self.add_face_surface(brush, mins, maxs, axis, sign)
        return brush_index, first_surface, len(self.surfaces) - first_surface

    def add_face_surface(self, brush, mins, maxs, axis, sign):
        face = brush.faces[(axis, sign)]
        d = [maxs[i] - mins[i] for i in range(3)]
        # corner/right/up with cross(right, up) == outward normal.
        if axis == 0:
            corner = [maxs[0] if sign > 0 else mins[0],
                      mins[1] if sign > 0 else maxs[1], mins[2]]
            right = [0, sign * d[1], 0]
            up = [0, 0, d[2]]
            uv_axes = (1, 2)
        elif axis == 1:
            corner = [maxs[0] if sign > 0 else mins[0],
                      maxs[1] if sign > 0 else mins[1], mins[2]]
            right = [-sign * d[0], 0, 0]
            up = [0, 0, d[2]]
            uv_axes = (0, 2)
        else:
            corner = [mins[0], mins[1] if sign > 0 else maxs[1],
                      maxs[2] if sign > 0 else mins[2]]
            right = [d[0], 0, 0]
            up = [0, sign * d[1], 0]
            uv_axes = (0, 1)
        normal = [0.0, 0.0, 0.0]
        normal[axis] = float(sign)
        corners = [
            corner,
            [corner[i] + right[i] for i in range(3)],
            [corner[i] + right[i] + up[i] for i in range(3)],
            [corner[i] + up[i] for i in range(3)],
        ]
        first_vert = len(self.verts)
        rot = math.radians(face.rotation)
        for p in corners:
            s = (p[uv_axes[0]] + face.shift[0]) / (TEX_REPEAT * face.scale[0])
            t = -(p[uv_axes[1]] + face.shift[1]) / (TEX_REPEAT * face.scale[1])
            if rot:
                s, t = (s * math.cos(rot) - t * math.sin(rot),
                        s * math.sin(rot) + t * math.cos(rot))
            self.verts.append(struct.pack(
                "<10f4B", *p, s, t, 0.5, 0.5, *normal, 255, 255, 255, 255
            ))
        first_index = len(self.indexes)
        # Clockwise seen from the front, as the renderer expects.
        self.indexes += [0, 3, 1, 1, 3, 2]
        center = [(mins[i] + maxs[i]) / 2 for i in range(3)]
        center[axis] = maxs[axis] if sign > 0 else mins[axis]
        rlen = math.sqrt(sum(v * v for v in right)) or 1.0
        ulen = math.sqrt(sum(v * v for v in up)) or 1.0
        self.surfaces.append(struct.pack(
            "<12i12f2i",
            self.shader(face.material, brush.contents),
            -1,              # fogNum
            1,               # MST_PLANAR
            first_vert, 4,
            first_index, 6,
            0,               # lightmapNum (constant page 0)
            0, 0, 0, 0,      # lightmap X/Y/width/height
            *center,                       # lightmapOrigin
            *[v / rlen for v in right],    # lightmapVecs[0]
            *[v / ulen for v in up],       # lightmapVecs[1]
            *normal,                       # lightmapVecs[2]: surface plane
            0, 0,            # patchWidth/Height
        ))


def parse_origin(ent):
    raw = ent.get("origin")
    if raw is None:
        return [0.0, 0.0, 0.0]
    parts = raw.split()
    if len(parts) != 3:
        raise MapError(f"{ent.classname}: bad origin {raw!r}")
    return [float(p) for p in parts]


def fmt_num(v):
    return str(int(v)) if v == int(v) else repr(v)


def compile_map(entities):
    world = [e for e in entities if e.classname == "worldspawn"]
    if len(world) != 1:
        raise MapError(f"expected exactly one worldspawn, found {len(world)}")
    world = world[0]
    if not world.brushes:
        raise MapError("worldspawn has no brushes")
    ordered = [world] + [e for e in entities if e is not world]

    b = BspBuilder()
    models = []          # (mins, maxs, first_surface, num_surfaces, first_brush, num_brushes)
    entity_text = []
    world_bounds = None
    world_surfaces = []
    world_brushes = []

    for ent in ordered:
        is_world = ent is world
        if ent.brushes or is_world:
            offset = [0.0, 0.0, 0.0] if is_world else parse_origin(ent)
            first_brush = len(b.brushes)
            first_surface = len(b.surfaces)
            mins = [math.inf] * 3
            maxs = [-math.inf] * 3
            for brush in ent.brushes:
                brush_index, surf0, nsurf = b.add_brush(brush, offset)
                for i in range(3):
                    mins[i] = min(mins[i], brush.mins[i] - offset[i])
                    maxs[i] = max(maxs[i], brush.maxs[i] - offset[i])
                if is_world:
                    world_brushes.append(brush_index)
                    world_surfaces += range(surf0, surf0 + nsurf)
            model_index = len(models)
            models.append((mins, maxs, first_surface,
                           len(b.surfaces) - first_surface,
                           first_brush, len(b.brushes) - first_brush))
            if is_world:
                world_bounds = (mins, maxs)
        else:
            model_index = None
            offset = None

        lines = ["{"]
        wrote_model = False
        for key, value in ent.kv:
            if key == "model" and model_index is not None:
                continue  # replaced below
            lines.append(f'"{key}" "{value}"')
            if key == "classname" and model_index is not None and not is_world:
                lines.append(f'"model" "*{model_index}"')
                wrote_model = True
        if model_index is not None and not is_world:
            if not wrote_model:
                lines.insert(1, f'"model" "*{model_index}"')
            if ent.get("origin") is None:
                lines.append('"origin" "0 0 0"')
        lines.append("}")
        entity_text.append("\n".join(lines))

    wmins, wmaxs = world_bounds
    imins = [math.floor(v) for v in wmins]
    imaxs = [math.ceil(v) for v in wmaxs]

    # One node, both children the single leaf (child -1 == -(leaf 0 + 1)).
    node_plane = b.plane((1.0, 0.0, 0.0), (wmins[0] + wmaxs[0]) / 2)
    nodes = [struct.pack("<9i", node_plane, -1, -1, *imins, *imaxs)]
    leafs = [struct.pack(
        "<12i", 0, 0, *imins, *imaxs,
        0, len(world_surfaces), 0, len(world_brushes),
    )]

    # Lightgrid sized exactly as R_LoadLightGrid computes it.
    grid_size = [64.0, 64.0, 128.0]
    raw_grid = world.get("_gridsize")
    if raw_grid:
        parts = [float(p) for p in raw_grid.split()]
        if len(parts) == 3:
            grid_size = parts
    grid_counts = []
    for i in range(3):
        origin = grid_size[i] * math.ceil(wmins[i] / grid_size[i])
        top = grid_size[i] * math.floor(wmaxs[i] / grid_size[i])
        grid_counts.append(int((top - origin) / grid_size[i]) + 1)
    num_grid = grid_counts[0] * grid_counts[1] * grid_counts[2]
    # ambient rgb, directed rgb, direction lat/long bytes.
    lightgrid = bytes((170, 165, 155, 110, 105, 95, 128, 64)) * num_grid

    # Two constant lightmap pages (page 0 used; a single page trips the
    # renderer's "maps with only one lightmap turn up fullbright" hack).
    lightmaps = bytes((215, 208, 195)) * (LIGHTMAP_SIZE * LIGHTMAP_SIZE * 2)

    # One vis cluster that sees itself; clusterBytes is 8-byte rounded.
    vis = struct.pack("<2i", 1, 8) + bytes((1,)) + b"\0" * 7

    entities_lump = ("\n".join(entity_text) + "\n").encode() + b"\0"
    lumps = [
        entities_lump,
        b"".join(struct.pack("<64s2i", name.encode(), sf, cf)
                 for name, sf, cf in b.shaders),
        b"".join(struct.pack("<4f", *p) for p in b.planes),
        b"".join(nodes),
        b"".join(leafs),
        struct.pack(f"<{len(world_surfaces)}i", *world_surfaces),
        struct.pack(f"<{len(world_brushes)}i", *world_brushes),
        b"".join(struct.pack("<6f4i", *m[0], *m[1], m[2], m[3], m[4], m[5])
                 for m in models),
        b"".join(struct.pack("<3i", *br) for br in b.brushes),
        b"".join(struct.pack("<2i", *s) for s in b.brushsides),
        b"".join(b.verts),
        struct.pack(f"<{len(b.indexes)}i", *b.indexes),
        b"",  # fogs
        b"".join(b.surfaces),
        lightmaps,
        lightgrid,
        vis,
    ]
    header = struct.pack("<4si", b"IBSP", 46)
    body = []
    offset = 8 + 8 * len(lumps)
    for lump in lumps:
        header += struct.pack("<2i", offset, len(lump))
        padded = lump + b"\0" * (-len(lump) % 4)
        body.append(padded)
        offset += len(padded)
    summary = {
        "models": models,
        "brushes": len(b.brushes),
        "surfaces": len(b.surfaces),
        "shaders": [s[0] for s in b.shaders],
        "grid_counts": grid_counts,
    }
    return header + b"".join(body), summary


# --------------------------------------------------------------------------
# Structural check
# --------------------------------------------------------------------------

def check_bsp(data):
    problems = []

    def fail(msg):
        problems.append(msg)

    if len(data) < 8 + 8 * 17:
        return [f"file too small: {len(data)} bytes"], {}
    ident, version = struct.unpack_from("<4si", data, 0)
    if ident != b"IBSP":
        fail(f"bad ident {ident!r}")
    if version != 46:
        fail(f"bad version {version}, expected 46")
    lumps = {}
    counts = {}
    for i, name in enumerate(LUMP_NAMES):
        off, length = struct.unpack_from("<2i", data, 8 + 8 * i)
        lumps[name] = data[off:off + length]
        if off < 0 or length < 0 or off + length > len(data):
            fail(f"lump {name} out of range: off={off} len={length}")
        rec = LUMP_RECORD[i]
        if rec:
            if length % rec:
                fail(f"lump {name} length {length} not a multiple of {rec}")
            counts[name] = length // rec
        else:
            counts[name] = length

    def ints(name, fmt):
        size = struct.calcsize(fmt)
        return [struct.unpack_from(fmt, lumps[name], i)
                for i in range(0, len(lumps[name]) - size + 1, size)]

    planes = ints("planes", "<4f")
    if len(planes) % 2:
        fail("odd plane count; planes must come in opposite pairs")
    for i in range(0, len(planes) - 1, 2):
        p, q = planes[i], planes[i + 1]
        if any(abs(p[j] + q[j]) > 1e-4 for j in range(4)):
            fail(f"planes {i}/{i+1} are not opposites: {p} vs {q}")

    brushes = ints("brushes", "<3i")
    sides = ints("brushsides", "<2i")
    shaders = ints("shaders", "<64s2i")
    for bi, (first, num, shader_num) in enumerate(brushes):
        if not (0 <= shader_num < len(shaders)):
            fail(f"brush {bi} bad shaderNum {shader_num}")
        if num < 6 or first + num > len(sides):
            fail(f"brush {bi} bad side range first={first} num={num}")
            continue
        # CM_BoundBrush order: -x,+x,-y,+y,-z,+z with outward normals.
        for j in range(6):
            plane_num, side_shader = sides[first + j]
            if not (0 <= plane_num < len(planes)):
                fail(f"brush {bi} side {j} bad planeNum {plane_num}")
                continue
            if not (0 <= side_shader < len(shaders)):
                fail(f"brush {bi} side {j} bad shaderNum {side_shader}")
            axis, sign = j // 2, -1 if j % 2 == 0 else 1
            normal = planes[plane_num][:3]
            if abs(normal[axis] - sign) > 1e-4 or any(
                abs(normal[k]) > 1e-4 for k in range(3) if k != axis
            ):
                fail(f"brush {bi} side {j} normal {normal}, expected "
                     f"axis {axis} sign {sign} (CM_BoundBrush order)")

    models = ints("models", "<6f4i")
    surfaces = ints("surfaces", "<12i12f2i")
    num_verts = counts["drawverts"]
    num_indexes = counts["drawindexes"]
    for mi, m in enumerate(models):
        mins, maxs = m[0:3], m[3:6]
        if any(mins[i] > maxs[i] for i in range(3)):
            fail(f"model {mi} inverted bounds {mins}..{maxs}")
        if m[6] + m[7] > len(surfaces) or m[8] + m[9] > len(brushes):
            fail(f"model {mi} surface/brush range out of bounds: {m[6:]}")
    for si, s in enumerate(surfaces):
        if not (0 <= s[0] < len(shaders)):
            fail(f"surface {si} bad shaderNum {s[0]}")
        if s[3] + s[4] > num_verts:
            fail(f"surface {si} vert range out of bounds")
        if s[5] + s[6] > num_indexes:
            fail(f"surface {si} index range out of bounds")
    indexes = ints("drawindexes", "<i")
    # Indexes are relative to each surface's firstVert; bound by max verts.
    max_surf_verts = max((s[4] for s in surfaces), default=0)
    if indexes and (min(i[0] for i in indexes) < 0
                    or max(i[0] for i in indexes) >= max_surf_verts):
        fail("draw index out of range for its surface")

    leafs = ints("leafs", "<12i")
    leafsurfaces = [i[0] for i in ints("leafsurfaces", "<i")]
    leafbrushes = [i[0] for i in ints("leafbrushes", "<i")]
    if any(not (0 <= v < len(surfaces)) for v in leafsurfaces):
        fail("leafsurface index out of range")
    if any(not (0 <= v < len(brushes)) for v in leafbrushes):
        fail("leafbrush index out of range")
    for li, leaf in enumerate(leafs):
        if leaf[8] + leaf[9] > len(leafsurfaces):
            fail(f"leaf {li} leafsurface range out of bounds")
        if leaf[10] + leaf[11] > len(leafbrushes):
            fail(f"leaf {li} leafbrush range out of bounds")
    nodes = ints("nodes", "<9i")
    if not nodes:
        fail("no nodes (CMod_LoadNodes errors)")
    for ni, node in enumerate(nodes):
        if not (0 <= node[0] < len(planes)):
            fail(f"node {ni} bad planeNum {node[0]}")
        for child in node[1:3]:
            if child >= 0 and child >= len(nodes):
                fail(f"node {ni} bad child node {child}")
            if child < 0 and -child - 1 >= len(leafs):
                fail(f"node {ni} bad child leaf {child}")

    vis = lumps["visibility"]
    if len(vis) < 8:
        fail("visibility lump too small")
    else:
        num_clusters, cluster_bytes = struct.unpack_from("<2i", vis, 0)
        if len(vis) != 8 + num_clusters * cluster_bytes:
            fail(f"vis size {len(vis)} != 8 + {num_clusters}*{cluster_bytes}")
        counts["vis_clusters"] = num_clusters
    if len(lumps["lightmaps"]) % (LIGHTMAP_SIZE * LIGHTMAP_SIZE * 3):
        fail("lightmaps lump not a whole number of 128x128x3 pages")
    counts["lightmap_pages"] = (
        len(lumps["lightmaps"]) // (LIGHTMAP_SIZE * LIGHTMAP_SIZE * 3)
    )
    # Lightgrid must match R_LoadLightGrid's expectation from world bounds.
    if models:
        wmins, wmaxs = models[0][0:3], models[0][3:6]
        grid_size = (64.0, 64.0, 128.0)
        expect = 1
        for i in range(3):
            origin = grid_size[i] * math.ceil(wmins[i] / grid_size[i])
            top = grid_size[i] * math.floor(wmaxs[i] / grid_size[i])
            expect *= int((top - origin) / grid_size[i]) + 1
        counts["lightgrid_points"] = len(lumps["lightgrid"]) // 8
        if len(lumps["lightgrid"]) != expect * 8:
            fail(f"lightgrid {len(lumps['lightgrid'])} bytes, "
                 f"R_LoadLightGrid expects {expect * 8} for world bounds "
                 f"{wmins}..{wmaxs} (assuming default _gridsize)")

    info = {
        "counts": counts,
        "models": models,
        "shaders": [(s[0].split(b"\0")[0].decode(), s[1], s[2])
                    for s in shaders],
        "entities": lumps["entities"].rstrip(b"\0").decode("latin-1"),
    }
    return problems, info


def main(argv):
    if len(argv) >= 2 and argv[1] == "--check":
        if len(argv) != 3:
            sys.exit(__doc__.split("Usage:")[1].strip())
        path = Path(argv[2])
        data = path.read_bytes()
        problems, info = check_bsp(data)
        print(f"{path}: {len(data)} bytes, IBSP v46")
        for name in LUMP_NAMES:
            print(f"  {name}: {info['counts'][name]}")
        for extra in ("vis_clusters", "lightmap_pages", "lightgrid_points"):
            if extra in info["counts"]:
                print(f"  {extra}: {info['counts'][extra]}")
        print("  shaders:")
        for name, sf, cf in info["shaders"]:
            print(f"    {name} surfaceFlags={sf} contentFlags={cf}")
        print("  models:")
        for i, m in enumerate(info["models"]):
            print(f"    *{i} mins={m[0:3]} maxs={m[3:6]} "
                  f"surfaces={m[6]}+{m[7]} brushes={m[8]}+{m[9]}")
        print("  entities lump:")
        for line in info["entities"].splitlines():
            print(f"    {line}")
        if problems:
            for p in problems:
                print(f"  PROBLEM: {p}")
            return 1
        print("  structural check: OK")
        return 0

    if len(argv) not in (2, 3):
        sys.exit("usage: map2bsp.py <in.map> [out.bsp] | map2bsp.py --check <in.bsp>")
    in_path = Path(argv[1])
    out_path = Path(argv[2]) if len(argv) == 3 else in_path.with_suffix(".bsp")
    try:
        entities = parse_map(in_path.read_text(encoding="utf-8"))
        data, summary = compile_map(entities)
    except MapError as e:
        sys.exit(f"map2bsp: {e}")
    problems, _ = check_bsp(data)
    if problems:
        sys.exit("map2bsp: internal structural check failed: "
                 + "; ".join(problems))
    out_path.write_bytes(data)
    print(f"{in_path} -> {out_path} ({len(data)} bytes)")
    for i, m in enumerate(summary["models"]):
        print(f"  model *{i}: mins={m[0]} maxs={m[1]} "
              f"surfaces={m[3]} brushes={m[5]}")
    print(f"  brushes={summary['brushes']} surfaces={summary['surfaces']} "
          f"shaders={summary['shaders']} lightgrid={summary['grid_counts']}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
