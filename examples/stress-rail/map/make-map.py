#!/usr/bin/env python3
"""Author stressrail.map by driving caulk-mcp over stdio (MCP JSON-RPC).

Layout (spec.md S5 pin): five zone rooms in a right-angle
staircase, directions E/N/E/N/E, centers (0,0), (512,512),
(1024,1024), (1536,1536), (2048,2048); each room interior is
1024 along its rail direction by 768 across, z in [0, 384].
Consecutive rooms overlap in a 384x384 corner square at each
turn; floors/ceilings give the overlap to the earlier zone and
walls are emitted only on the union perimeter, so the corner is
open and the rail turns 90 degrees at each zone boundary.
Each zone is color-coded (scripts/stressrail.shader): floor,
lower wall band, pillars/portal trim, ceiling in zone shades.
Axis-aligned box
brushes only, so examples/push-cube/tools/map2bsp.py compiles it.

Outputs (next to this script): stressrail.map, stressrail.caulk.json.
Environment: CAULK_MCP overrides the caulk-mcp binary path
(default ~/workspace/caulk/target/debug/caulk-mcp).
"""
import json
import os
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
DEFAULT_MCP = Path.home() / "workspace" / "caulk" / "target" / "debug" / "caulk-mcp"

# Zone colors are shader definitions shipped in the pk3
# (scripts/stressrail.shader, $whiteimage + rgbGen const, no
# binary assets). S6: upper walls are a zone shade too; the
# S5 OpenArena concrete upper band read as broken beige.
ZONE_CENTERS = [(832 * i, 832 * i) for i in range(5)]
ZONE_NAMES = ["movers", "grenades", "rockets", "turrets", "stress"]
# Rail direction per zone: even zones east (+X), odd zones north
# (+Y). Local frame: u along rail, v left of rail (CCW), so
# world = center + u*U + v*V with U/V axis unit vectors.
ZONE_DIRS = [(1, 0), (0, 1), (1, 0), (0, 1), (1, 0)]
TURN_POINTS = [(832, 0), (832, 1664), (2496, 1664), (2496, 3328)]


def zone_rect(i):
    cx, cy = ZONE_CENTERS[i]
    if ZONE_DIRS[i] == (1, 0):
        return (cx - 512, cy - 384, cx + 512, cy + 384)
    return (cx - 384, cy - 512, cx + 384, cy + 512)


def corridor_rects():
    """L corridor legs per turn: (rect, turn index).

    Incoming leg runs along the incoming lane from the exited
    room's far edge (320 before the turn point) to 128 past
    it; outgoing leg from 128 before the turn point to the
    entered room's near edge (320 past it). Width 256 centered
    on the lane. Legs touch rooms only at the doorway edge.
    """
    out = []
    for i, (tx, ty) in enumerate(TURN_POINTS):
        for (dx, dy), a, b in ((ZONE_DIRS[i], -320, 128),
                               (ZONE_DIRS[i + 1], -128, 320)):
            px, py = -dy, dx
            xs = [tx + dx * a + px * s for s in (-128, 128)] + \
                 [tx + dx * b + px * s for s in (-128, 128)]
            ys = [ty + dy * a + py * s for s in (-128, 128)] + \
                 [ty + dy * b + py * s for s in (-128, 128)]
            out.append(((min(xs), min(ys), max(xs), max(ys)), i))
    return out


def local_box(i, u0, v0, u1, v1):
    """Local (u, v) rectangle -> world (x0, y0, x1, y1)."""
    cx, cy = ZONE_CENTERS[i]
    if ZONE_DIRS[i] == (1, 0):
        return (cx + u0, cy + v0, cx + u1, cy + v1)
    return (cx - v1, cy + u0, cx - v0, cy + u1)


def local_point(i, u, v):
    cx, cy = ZONE_CENTERS[i]
    if ZONE_DIRS[i] == (1, 0):
        return (cx + u, cy + v)
    return (cx - v, cy + u)


def rect_subtract(rect, cut):
    """rect minus cut as up to 4 rectangles (axis-aligned)."""
    x0, y0, x1, y1 = rect
    cx0, cy0, cx1, cy1 = cut
    ix0, iy0 = max(x0, cx0), max(y0, cy0)
    ix1, iy1 = min(x1, cx1), min(y1, cy1)
    if ix0 >= ix1 or iy0 >= iy1:
        return [rect]
    out = []
    if x0 < ix0:
        out.append((x0, y0, ix0, y1))
    if ix1 < x1:
        out.append((ix1, y0, x1, y1))
    if y0 < iy0:
        out.append((ix0, y0, ix1, iy0))
    if iy1 < y1:
        out.append((ix0, iy1, ix1, y1))
    return out


class Mcp:
    def __init__(self, proc):
        self.proc = proc
        self.next_id = 1
        self.calls = 0

    def _send(self, payload):
        self.proc.stdin.write(json.dumps(payload, separators=(",", ":")) + "\n")
        self.proc.stdin.flush()

    def request(self, method, params=None):
        req_id = self.next_id
        self.next_id += 1
        payload = {"jsonrpc": "2.0", "id": req_id, "method": method}
        if params is not None:
            payload["params"] = params
        self._send(payload)
        line = self.proc.stdout.readline()
        if not line:
            raise RuntimeError(
                "unexpected EOF from caulk-mcp; stderr: "
                + (self.proc.stderr.read() if self.proc.stderr else ""))
        resp = json.loads(line)
        if "error" in resp:
            raise RuntimeError(f"{method} failed: {resp['error']}")
        return resp["result"]

    def notify(self, method):
        self._send({"jsonrpc": "2.0", "method": method})

    def call(self, tool, arguments=None):
        self.calls += 1
        result = self.request("tools/call",
                              {"name": tool, "arguments": arguments or {}})
        content = result.get("content") or []
        text = content[0].get("text", "") if content else ""
        if result.get("isError"):
            raise RuntimeError(f"tool {tool} error: {text}")
        return text

    def call_json(self, tool, arguments=None):
        return json.loads(self.call(tool, arguments))


def vec(x, y, z):
    return {"x": x, "y": y, "z": z}


def box(mcp, bid, lo, hi, material):
    return mcp.call_json("add_box", {
        "id": bid, "name": bid,
        "bounds": {"min": vec(*lo), "max": vec(*hi)},
        "contents": "solid", "material": material,
    })


def emit_walls(mcp, prefix, rect, bands, classify, all_rects):
    """Perimeter walls for rect, segmented at every other
    rect's edge lines. classify(ox, oy) on the outward point:
    'open' omits the segment, 'doorway' emits only a header
    (z 224..384, bands[2] material), None emits all bands.
    Returns brush count."""
    x0, y0, x1, y1 = rect
    edges = [(y0, x0, x1, -1, True), (y1, x0, x1, 1, True),
             (x0, y0, y1, -1, False), (x1, y0, y1, 1, False)]
    count = 0
    for ei, (fixed, lo, hi, sign, horiz) in enumerate(edges):
        cuts = sorted({lo, hi} | {
            c for r in all_rects for c in
            ((r[0], r[2]) if horiz else (r[1], r[3]))
            if lo < c < hi})
        for a, b in zip(cuts, cuts[1:]):
            mid = (a + b) / 2
            ox, oy = ((mid, fixed + sign) if horiz
                      else (fixed + sign, mid))
            kind = classify(ox, oy)
            if kind == "open":
                continue
            use = ((224, 384, bands[2]),) if kind == "doorway" else bands[:2]
            for band, (za, zb, mat) in enumerate(use):
                if horiz:
                    lo3 = (a, fixed - 16 if sign < 0 else fixed, za)
                    hi3 = (b, fixed if sign < 0 else fixed + 16, zb)
                else:
                    lo3 = (fixed - 16 if sign < 0 else fixed, a, za)
                    hi3 = (fixed if sign < 0 else fixed + 16, b, zb)
                box(mcp, f"{prefix}_wall_{ei}_{a}_{band}", lo3, hi3, mat)
                count += 1
    return count


def inside(rects, x, y):
    return any(r[0] < x < r[2] and r[1] < y < r[3] for r in rects)


def main():
    mcp_bin = Path(os.environ.get("CAULK_MCP", DEFAULT_MCP)).expanduser()
    if not mcp_bin.exists():
        sys.exit(f"caulk-mcp not found at {mcp_bin}\n"
                 "Build it: cd ~/workspace/caulk && cargo build -p caulk-mcp\n"
                 "(or point CAULK_MCP at the binary)")
    map_path = HERE / "stressrail.map"
    doc_path = HERE / "stressrail.caulk.json"
    started = time.time()

    proc = subprocess.Popen(
        [str(mcp_bin), "--name", "stressrail", "--pack", "openarena",
         "--gametype", "tourney", "--out", str(doc_path)],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        stderr=subprocess.PIPE, text=True, bufsize=1)
    mcp = Mcp(proc)
    brushes = 0
    try:
        mcp.request("initialize", {
            "protocolVersion": "2024-11-05", "capabilities": {},
            "clientInfo": {"name": "stressrail-make-map", "version": "0.1.0"}})
        mcp.notify("notifications/initialized")
        tools = [t["name"] for t in mcp.request("tools/list").get("tools", [])]
        for needed in ("add_box", "place_entity", "check", "export_map"):
            if needed not in tools:
                raise RuntimeError(f"caulk-mcp lacks tool {needed!r}; has {tools}")

        rects = [zone_rect(i) for i in range(5)]
        corridors = corridor_rects()
        for i in range(5):
            z = ZONE_NAMES[i]
            cx, cy = ZONE_CENTERS[i]
            # Floor/ceiling: room rect minus earlier rooms (the
            # corner overlap belongs to the zone being left, so
            # the color change sits past the turn point).
            pieces = [rects[i]]
            for j in range(i):
                pieces = [q for r in pieces
                          for q in rect_subtract(r, rects[j])]
            for n, (x0, y0, x1, y1) in enumerate(pieces):
                box(mcp, f"{z}_floor_{n}", (x0, y0, -16), (x1, y1, 0),
                    f"stressrail/zone{i}_floor")
                box(mcp, f"{z}_ceiling_{n}", (x0, y0, 384),
                    (x1, y1, 400), f"stressrail/zone{i}_ceiling")
                brushes += 2
            # Perimeter walls (S6): every edge is walled, even
            # the sealed 64x64 corner overlap, except doorway
            # segments facing a corridor leg, which get a trim
            # header above z=224. Lower band 0.8x, upper 0.6x.
            brushes += emit_walls(
                mcp, z, rects[i],
                ((0, 128, f"stressrail/zone{i}_wall"),
                 (128, 384, f"stressrail/zone{i}_upper"),
                 f"stressrail/zone{i}_trim"),
                lambda ox, oy: "doorway" if inside(
                    [r for r, _ in corridors], ox, oy) else None,
                rects + [r for r, _ in corridors])
            # Pillar grid: trace targets and visual scale, local
            # frame, kept off the rail lane (|v| >= 192). Pillars
            # or cover falling inside another room (the corner
            # overlap) are omitted: they intrude visually into
            # the neighboring zone and cross its trace paths.
            def intrudes(bx0, by0, bx1, by1):
                return any(k != i and bx0 < r[2] and bx1 > r[0]
                           and by0 < r[3] and by1 > r[1]
                           for k, r in enumerate(rects))
            for pu in (-384, -128, 128, 384):
                for pv in (-256, 256):
                    bx0, by0, bx1, by1 = local_box(
                        i, pu - 32, pv - 32, pu + 32, pv + 32)
                    if intrudes(bx0, by0, bx1, by1):
                        continue
                    box(mcp, f"{z}_pillar_{pu}_{pv}",
                        (bx0, by0, 0), (bx1, by1, 256),
                        f"stressrail/zone{i}_trim"
                        if (pu // 128) % 2
                        else f"stressrail/zone{i}_wall")
                    brushes += 1
            # Low cover blocks flanking the rail.
            for pu in (-256, 0, 256):
                for pv in (-160, 160):
                    bx0, by0, bx1, by1 = local_box(
                        i, pu - 64, pv - 16, pu + 64, pv + 16)
                    if intrudes(bx0, by0, bx1, by1):
                        continue
                    box(mcp, f"{z}_cover_{pu}_{pv}",
                        (bx0, by0, 0), (bx1, by1, 64),
                        f"stressrail/zone{i}_wall")
                    brushes += 1
            # Zone marker: the game anchors this zone's spawns here.
            mcp.call_json("place_entity", {
                "id": f"zone_{i}", "classname": "info_stress_zone",
                "origin": vec(cx, cy, 64),
                "properties": {"zone": str(i), "zone_name": z}})
            for lu in (-256, 256):
                lx, ly = local_point(i, lu, 0)
                mcp.call_json("place_entity", {
                    "id": f"light_{z}_{lu}", "classname": "light",
                    "origin": vec(lx, ly, 320),
                    "properties": {"light": "400"}})

        # Corridor floors/ceilings/walls (S6): neutral gray,
        # walls omitted where the outward side is a room or
        # another corridor leg (doorways and the L joint).
        for n, (rect, turn) in enumerate(corridors):
            pieces = [rect]
            for r in rects + [q for q, _ in corridors[:n]]:
                pieces = [q for piece in pieces
                          for q in rect_subtract(piece, r)]
            for m, (x0, y0, x1, y1) in enumerate(pieces):
                box(mcp, f"corridor_{n}_floor_{m}",
                    (x0, y0, -16), (x1, y1, 0),
                    "stressrail/corridor_floor")
                box(mcp, f"corridor_{n}_ceiling_{m}",
                    (x0, y0, 384), (x1, y1, 400),
                    "stressrail/corridor_ceiling")
                brushes += 2
            brushes += emit_walls(
                mcp, f"corridor_{n}", rect,
                ((0, 128, "stressrail/corridor_wall"),
                 (128, 384, "stressrail/corridor_upper"),
                 "stressrail/corridor_upper"),
                lambda ox, oy: "open" if inside(
                    rects + [r for r, _ in corridors], ox, oy)
                else None,
                rects + [r for r, _ in corridors])

        # Portal trim at each turn, in the entered zone's color:
        # two posts flanking the outgoing lane plus a lintel, so
        # the boundary reads before the turn completes.
        for i, (tx, ty) in enumerate(TURN_POINTS):
            ox, oy = ZONE_DIRS[i + 1]      # outgoing direction
            px, py = -oy, ox               # left perpendicular
            for side in (-128, 128):
                ccx = tx + ox * 64 + px * side
                ccy = ty + oy * 64 + py * side
                box(mcp, f"portal_{i}_post_{side}",
                    (ccx - 16, ccy - 16, 0), (ccx + 16, ccy + 16, 192),
                    f"stressrail/zone{i + 1}_trim")
                brushes += 1
            lx0 = tx + ox * 48 + px * -144
            ly0 = ty + oy * 48 + py * -144
            lx1 = tx + ox * 80 + px * 144
            ly1 = ty + oy * 80 + py * 144
            box(mcp, f"portal_{i}_lintel",
                (min(lx0, lx1), min(ly0, ly1), 192),
                (max(lx0, lx1), max(ly0, ly1), 224),
                f"stressrail/zone{i + 1}_trim")
            brushes += 1

        mcp.call_json("place_entity", {
            "id": "spawn", "classname": "info_player_deathmatch",
            "origin": vec(-384, 0, 24), "properties": {"angle": "0"}})

        report = mcp.call_json("check")
        print("caulk check: passed={passed} errors={e} warnings={w}".format(
            passed=report.get("passed"), e=report.get("error_count"),
            w=report.get("warning_count")))
        for finding in report.get("findings", [])[:10]:
            print(f"  finding: {json.dumps(finding)[:300]}")

        map_text = mcp.call("export_map")
        for needle in ('"classname" "info_stress_zone"',
                       '"classname" "info_player_deathmatch"'):
            if needle not in map_text:
                raise RuntimeError(f"export_map output lacks {needle}")
        map_path.write_text(map_text, encoding="utf-8")
        print(f"wrote {map_path} ({len(map_text)} bytes)")
    finally:
        if proc.stdin:
            proc.stdin.close()
        proc.wait(timeout=60)

    if proc.returncode != 0:
        sys.exit(f"caulk-mcp exited {proc.returncode}: {proc.stderr.read()}")
    if not doc_path.exists():
        sys.exit(f"caulk-mcp did not write {doc_path}")
    # Compact the caulk document: pretty-printed it crosses the
    # repo's 1 MB committed-file limit at S6 brush counts. The
    # document is generated state; make-map.py is the source.
    doc = json.loads(doc_path.read_text(encoding="utf-8"))
    doc_path.write_text(json.dumps(doc, separators=(",", ":")) + "\n",
                        encoding="utf-8")
    print(f"wrote {doc_path} ({doc_path.stat().st_size} bytes)")
    print(f"caulk: {brushes} add_box brushes, {mcp.calls} tool calls, "
          f"{time.time() - started:.2f}s wall")


if __name__ == "__main__":
    main()
