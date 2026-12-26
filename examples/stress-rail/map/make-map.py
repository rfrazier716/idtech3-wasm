#!/usr/bin/env python3
"""Author stressrail.map by driving caulk-mcp over stdio (MCP JSON-RPC).

Layout (spec.md): five zone rooms along +X, zone i interior
x in [i*1024-512, i*1024+512], y in [-384, 384], z in [0, 384],
separated by divider walls with a central opening (y in [-96, 96],
z in [0, 192]) the rail rider passes through. Axis-aligned box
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

# Materials verified present as textures/<name>.jpg in the fetched
# OpenArena pk3s (see ../S0-REPORT.md asset spike). Same set push-cube uses.
MAT_WALL = "base_wall/concrete"
MAT_FLOOR = "base_floor/concrete"
MAT_CEILING = "base_wall/concrete_dark"
MAT_ACCENT = "base_trim/xred1_2"

ZONE_CENTERS = [0, 1024, 2048, 3072, 4096]
ZONE_NAMES = ["movers", "grenades", "rockets", "turrets", "stress"]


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

        for i, cx in enumerate(ZONE_CENTERS):
            x0, x1 = cx - 512, cx + 512
            z = ZONE_NAMES[i]
            # Floor, ceiling, side walls (16 thick, outside the interior).
            box(mcp, f"{z}_floor", (x0, -400, -16), (x1, 400, 0), MAT_FLOOR)
            box(mcp, f"{z}_ceiling", (x0, -400, 384), (x1, 400, 400), MAT_CEILING)
            box(mcp, f"{z}_wall_south", (x0, -400, 0), (x1, -384, 384), MAT_WALL)
            box(mcp, f"{z}_wall_north", (x0, 384, 0), (x1, 400, 384), MAT_WALL)
            brushes += 4
            # Pillar grid: trace targets and visual scale. 4 x-positions,
            # 2 y rows, kept off the rail lane (|y| >= 192).
            for px in (-384, -128, 128, 384):
                for py in (-256, 256):
                    box(mcp, f"{z}_pillar_{px}_{py}",
                        (cx + px - 32, py - 32, 0), (cx + px + 32, py + 32, 256),
                        MAT_ACCENT if (px // 128) % 2 else MAT_WALL)
                    brushes += 1
            # Low cover blocks flanking the rail.
            for px in (-256, 0, 256):
                for py in (-160, 160):
                    box(mcp, f"{z}_cover_{px}_{py}",
                        (cx + px - 64, py - 16, 0), (cx + px + 64, py + 16, 64),
                        MAT_WALL)
                    brushes += 1
            # Zone marker: the game anchors this zone's spawns here.
            mcp.call_json("place_entity", {
                "id": f"zone_{i}", "classname": "info_stress_zone",
                "origin": vec(cx, 0, 64),
                "properties": {"zone": str(i), "zone_name": z}})
            for lx in (-256, 256):
                mcp.call_json("place_entity", {
                    "id": f"light_{z}_{lx}", "classname": "light",
                    "origin": vec(cx + lx, 0, 320),
                    "properties": {"light": "400"}})

        # End walls.
        box(mcp, "end_wall_west", (-528, -400, 0), (-512, 400, 384), MAT_WALL)
        box(mcp, "end_wall_east", (4608, -400, 0), (4624, 400, 384), MAT_WALL)
        brushes += 2
        # Divider walls between zones, central opening for the rail.
        for i in range(4):
            dx = ZONE_CENTERS[i] + 512
            box(mcp, f"divider_{i}_south", (dx - 8, -400, 0), (dx + 8, -96, 384), MAT_WALL)
            box(mcp, f"divider_{i}_north", (dx - 8, 96, 0), (dx + 8, 400, 384), MAT_WALL)
            box(mcp, f"divider_{i}_lintel", (dx - 8, -96, 192), (dx + 8, 96, 384), MAT_WALL)
            brushes += 3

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
    print(f"wrote {doc_path} ({doc_path.stat().st_size} bytes)")
    print(f"caulk: {brushes} add_box brushes, {mcp.calls} tool calls, "
          f"{time.time() - started:.2f}s wall")


if __name__ == "__main__":
    main()
