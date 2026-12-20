"""Generate deterministic synthetic .bsp maps for the collision oracle."""
import math
import struct
from pathlib import Path


class BspBuilder:
    def __init__(self, entities=b'{"classname" "worldspawn"}\n\0'):
        self.entities = entities
        self.shaders = []
        self.planes = []
        self.nodes = []
        self.leaves = []
        self.leaf_surfaces = []
        self.leaf_brushes = []
        self.models = []
        self.brushes = []
        self.brush_sides = []
        self.vertices = []
        self.surfaces = []
        self.visibility = b""
        self.version = 46

    def add_shader(self, name: str, surface_flags: int, contents: int) -> int:
        idx = len(self.shaders)
        self.shaders.append((name.encode("ascii")[:63], surface_flags, contents))
        return idx

    def add_plane(self, nx: float, ny: float, nz: float, dist: float) -> int:
        idx = len(self.planes)
        self.planes.append((nx, ny, nz, dist))
        return idx

    def add_box_brush(self, mins, maxs, shader: int, extra_planes=()) -> int:
        first_side = len(self.brush_sides)
        axial = [
            (-1.0, 0.0, 0.0, -mins[0]),
            (1.0, 0.0, 0.0, maxs[0]),
            (0.0, -1.0, 0.0, -mins[1]),
            (0.0, 1.0, 0.0, maxs[1]),
            (0.0, 0.0, -1.0, -mins[2]),
            (0.0, 0.0, 1.0, maxs[2]),
        ]
        for nx, ny, nz, d in axial:
            p = self.add_plane(nx, ny, nz, d)
            self.brush_sides.append((p, shader))
        for nx, ny, nz, d, s in extra_planes:
            length = math.sqrt(nx * nx + ny * ny + nz * nz)
            p = self.add_plane(nx / length, ny / length, nz / length, d)
            self.brush_sides.append((p, s))
        idx = len(self.brushes)
        self.brushes.append((first_side, 6 + len(extra_planes), shader))
        return idx

    def add_patch(self, width: int, height: int, points, shader: int) -> int:
        first_vert = len(self.vertices)
        self.vertices.extend(points)
        idx = len(self.surfaces)
        self.surfaces.append((shader, 2, first_vert, width, height))
        return idx

    def build(self) -> bytes:
        lumps = [b""] * 17
        lumps[0] = self.entities
        lumps[1] = b"".join(
            name.ljust(64, b"\0") + struct.pack("<ii", sf, cf)
            for name, sf, cf in self.shaders
        )
        lumps[2] = b"".join(struct.pack("<4f", *p) for p in self.planes)
        lumps[3] = b"".join(
            struct.pack("<iii", plane, c0, c1) + b"\0" * 24
            for plane, c0, c1 in self.nodes
        )
        lumps[4] = b"".join(
            struct.pack("<ii", cl, ar) + b"\0" * 24 + struct.pack("<iiii", fs, ns, fb, nb)
            for cl, ar, fs, ns, fb, nb in self.leaves
        )
        lumps[5] = b"".join(struct.pack("<i", s) for s in self.leaf_surfaces)
        lumps[6] = b"".join(struct.pack("<i", b) for b in self.leaf_brushes)
        lumps[7] = b"".join(
            struct.pack("<6f4i", *mins, *maxs, fs, ns, fb, nb)
            for mins, maxs, fs, ns, fb, nb in self.models
        )
        lumps[8] = b"".join(struct.pack("<3i", fs, ns, sh) for fs, ns, sh in self.brushes)
        lumps[9] = b"".join(struct.pack("<2i", p, sh) for p, sh in self.brush_sides)
        lumps[10] = b"".join(struct.pack("<3f", *v) + b"\0" * 32 for v in self.vertices)
        lumps[13] = b"".join(
            struct.pack("<4i", sh, -1, kind, fv) + b"\0" * 80 + struct.pack("<2i", pw, ph)
            for sh, kind, fv, pw, ph in self.surfaces
        )
        lumps[16] = self.visibility

        header = bytearray(struct.pack("<4si", b"IBSP", self.version))
        offset = 8 + 17 * 8
        for data in lumps:
            header += struct.pack("<ii", offset, len(data))
            offset += len(data)
        return bytes(header) + b"".join(lumps)


def make_synth_world() -> bytes:
    b = BspBuilder(
        b'{\n"classname" "worldspawn"\n"message" "collision oracle"\n}\n'
        b'{\n"classname" "func_door"\n"model" "*1"\n}\n\0'
    )
    solid = b.add_shader("textures/solid", 0x01, 0x01)
    bevel_sh = b.add_shader("textures/bevel", 0x40, 0x01)
    water = b.add_shader("textures/water", 0x04, 0x20)
    patch_sh = b.add_shader("textures/curve", 0x80, 0x01)

    # 3 splitting planes -> 4 leaves (areas 0, 1, 2, 3; clusters 0, 1, 2, -1)
    px = b.add_plane(1.0, 0.0, 0.0, 0.0)
    py = b.add_plane(0.0, 1.0, 0.0, 0.0)
    # Non-axial split plane too (tests non-axial 2048 offset quirk!)
    inv_s2 = 1.0 / math.sqrt(2.0)
    pdiag = b.add_plane(inv_s2, inv_s2, 0.0, 128.0)

    # Beveled wedge brush in quadrant (+x, +y)
    wedge = b.add_box_brush(
        (32.0, 32.0, -32.0),
        (128.0, 128.0, 64.0),
        solid,
        extra_planes=[
            (1.0, 1.0, 0.5, 110.0, bevel_sh),
            (-1.0, 0.5, 1.0, 30.0, bevel_sh),
        ],
    )
    # Water brush in (-x, +y)
    pool = b.add_box_brush((-128.0, 32.0, -64.0), (-32.0, 128.0, 16.0), water)
    # Submodel 1: beveled box
    sub1_brush = b.add_box_brush(
        (-24.0, -16.0, -20.0),
        (24.0, 16.0, 20.0),
        solid,
        extra_planes=[(1.0, 0.0, 1.0, 24.0, bevel_sh)],
    )
    # Curved dome patch (5x5 so subdivision triggers!)
    dome_pts = []
    for row in range(5):
        y = -128.0 + row * 64.0
        for col in range(5):
            x = -128.0 + col * 64.0
            z = 48.0 * math.cos(x / 128.0) * math.cos(y / 128.0) - 24.0
            dome_pts.append((x, y, z))
    dome = b.add_patch(5, 5, dome_pts, patch_sh)

    # Wrapped cylindrical column patch (9x3, first and last col match!)
    cyl_pts = []
    for row in range(3):
        z = -48.0 + row * 48.0
        for col in range(9):
            ang = (col % 8) * (math.pi / 4.0)
            r = 40.0 if (col % 2 == 0) else 56.0
            cyl_pts.append((-96.0 + r * math.cos(ang), -96.0 + r * math.sin(ang), z))
    cyl = b.add_patch(9, 3, cyl_pts, patch_sh)

    # Submodel 2: curved patch submodel
    sub2_pts = [
        (-32.0, -32.0, 0.0), (0.0, -32.0, 24.0), (32.0, -32.0, 0.0),
        (-32.0, 0.0, 12.0), (0.0, 0.0, 36.0), (32.0, 0.0, 12.0),
        (-32.0, 32.0, 0.0), (0.0, 32.0, 24.0), (32.0, 32.0, 0.0),
    ]
    sub2_patch = b.add_patch(3, 3, sub2_pts, patch_sh)

    b.leaf_brushes = [wedge, pool]
    b.leaf_surfaces = [dome, cyl]

    # Leaves:
    # 0: (+x, +y, front of diag) cluster 0, area 0, wedge + dome
    # 1: (+x, +y, back of diag)  cluster 1, area 1, wedge + dome
    # 2: (+x, -y)                cluster 2, area 2, dome
    # 3: (-x, +y)                cluster 3, area 3, pool + dome
    # 4: (-x, -y)                cluster -1, area 0, cyl
    b.leaves = [
        (0, 0, 0, 1, 0, 1),
        (1, 1, 0, 1, 0, 1),
        (2, 2, 0, 1, 0, 0),
        (3, 3, 0, 1, 1, 1),
        (-1, 0, 1, 1, 0, 0),
    ]
    # Nodes:
    # 0: px -> node 1 (front), node 2 (back)
    # 1: py -> node 3 (front), leaf 2 (back = -3)
    # 2: py -> leaf 3 (front = -4), leaf 4 (back = -5)
    # 3: pdiag -> leaf 0 (-1), leaf 1 (-2)
    b.nodes = [
        (px, 1, 2),
        (py, 3, -3),
        (py, -4, -5),
        (pdiag, -1, -2),
    ]

    b.models = [
        ((-256.0, -256.0, -128.0), (256.0, 256.0, 128.0), 0, 0, 0, 0),
        ((-24.0, -16.0, -20.0), (24.0, 16.0, 20.0), 0, 0, sub1_brush, 1),
        ((-32.0, -32.0, 0.0), (32.0, 32.0, 36.0), sub2_patch, 1, 0, 0),
    ]

    # 4 clusters, 4 bytes/row
    b.visibility = struct.pack("<ii", 4, 4) + bytes([
        0b0011, 0, 0, 0,
        0b0111, 0, 0, 0,
        0b1101, 0, 0, 0,
        0b1001, 0, 0, 0,
    ])
    return b.build()


def make_unvised() -> bytes:
    b = BspBuilder(b'{"classname" "worldspawn"}\0')
    sh = b.add_shader("textures/solid", 0, 1)
    p = b.add_plane(1.0, 0.0, 0.0, 0.0)
    br = b.add_box_brush((10.0, -10.0, -10.0), (30.0, 10.0, 10.0), sh)
    b.leaf_brushes = [br]
    b.leaves = [(0, 0, 0, 0, 0, 1), (3, 1, 0, 0, 0, 0)]
    b.nodes = [(p, -1, -2)]
    b.models = [((-64.0, -64.0, -64.0), (64.0, 64.0, 64.0), 0, 0, 0, 0)]
    b.visibility = b""
    return b.build()


def make_capsule_255() -> bytes:
    """255 submodels so handle 254 (CAPSULE_MODEL_HANDLE) resolves in C."""
    b = BspBuilder(b'{"classname" "worldspawn"}\0')
    sh = b.add_shader("textures/solid", 0, 1)
    p = b.add_plane(1.0, 0.0, 0.0, 0.0)
    br = b.add_box_brush((-16.0, -16.0, -32.0), (16.0, 16.0, 32.0), sh)
    b.leaf_brushes = [br]
    b.leaves = [(0, 0, 0, 0, 0, 1), (0, 0, 0, 0, 0, 0)]
    b.nodes = [(p, -1, -2)]
    # Model 0..253 dummy, model 254 (CAPSULE_MODEL_HANDLE) has a tall player capsule box
    for i in range(255):
        if i == 254:
            # Note C expands submodel bounds by +/- 1.0, so input [-14,-14,-29]..[14,14,29]
            # becomes [-15,-15,-30]..[15,15,30].
            b.models.append(((-14.0, -14.0, -29.0), (14.0, 14.0, 29.0), 0, 0, br, 1))
        else:
            b.models.append(((-16.0, -16.0, -16.0), (16.0, 16.0, 16.0), 0, 0, 0, 0))
    return b.build()


def generate(out_dir: Path) -> None:
    out_dir.mkdir(parents=True, exist_ok=True)
    (out_dir / "synth_world.bsp").write_bytes(make_synth_world())
    (out_dir / "unvised.bsp").write_bytes(make_unvised())
    (out_dir / "capsule_255.bsp").write_bytes(make_capsule_255())

    # Malformed BSPs for error-path parity
    bad_ver = bytearray(make_unvised())
    struct.pack_into("<i", bad_ver, 4, 45)
    (out_dir / "bad_version.bsp").write_bytes(bytes(bad_ver))

    b = BspBuilder()
    (out_dir / "bad_no_shaders.bsp").write_bytes(b.build())

    b = BspBuilder()
    sh = b.add_shader("s", 0, 1)
    p = b.add_plane(1.0, 0.0, 0.0, 0.0)
    b.leaves = [(0, 0, 0, 0, 0, 0)]
    b.nodes = [(p, -1, -1)]
    b.models = [((-1.0, -1.0, -1.0), (1.0, 1.0, 1.0), 0, 0, 0, 0)]
    b.brushes = [(0, 0, 99)]
    (out_dir / "bad_brush_shader.bsp").write_bytes(b.build())

    b = BspBuilder()
    sh = b.add_shader("s", 0, 1)
    p = b.add_plane(1.0, 0.0, 0.0, 0.0)
    b.leaves = [(0, 0, 0, 0, 0, 0)]
    b.nodes = [(p, -1, -1)]
    b.models = [((-1.0, -1.0, -1.0), (1.0, 1.0, 1.0), 0, 0, 0, 0)]
    b.add_patch(4, 4, [(float(i), 0.0, 0.0) for i in range(16)], sh)
    (out_dir / "bad_even_patch.bsp").write_bytes(b.build())

    b = BspBuilder()
    b.add_shader("s", 0, 1)
    p = b.add_plane(1.0, 0.0, 0.0, 0.0)
    b.leaves = [(0, 0, 0, 0, 0, 0)]
    b.nodes = [(p, -1, -1)]
    b.models = [((-1.0, -1.0, -1.0), (1.0, 1.0, 1.0), 0, 0, 0, 0)] * 257
    (out_dir / "bad_max_submodels.bsp").write_bytes(b.build())
