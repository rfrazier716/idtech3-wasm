#!/usr/bin/env python3
"""Author pushcube.map by driving caulk-mcp over stdio (MCP JSON-RPC).

The map is a single sealed room (512x512 floor, 256 high, 16-thick walls)
with a 64x64x64 cube brush owned by a `func_pushcube` brush entity, one
info_player_deathmatch spawn, and one light.

Caulk notes (verified against caulk-core/caulk-mcp source):
  * Brush entities are first-class: `place_entity` with `bounds` creates the
    entity plus an attached brush (Brush.entity_id), and `export_map` emits
    that brush inside the entity's braces in the .map. `add_box` can also
    attach extra brushes to an existing brush entity via `entity_id`.
  * `func_pushcube` is not declared in caulk's OpenArena pack, but
    `place_entity` does not reject unknown classnames; with explicit
    `contents: "solid"` the attached brush is solid. Caulk's `check` may
    flag the unknown classname -- that is expected for this example, whose
    game code defines the classname.
  * The caulk document is saved by caulk-mcp itself via `--out` on clean
    stdin EOF; there is no MCP "save" tool.

Outputs (next to this script): pushcube.map, pushcube.caulk.json.
Environment: CAULK_MCP overrides the caulk-mcp binary path
(default ~/workspace/caulk/target/debug/caulk-mcp).
"""

import json
import os
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
DEFAULT_MCP = Path.home() / "workspace" / "caulk" / "target" / "debug" / "caulk-mcp"

# Materials verified present as textures/<name>.jpg in the OpenArena pk3s
# (dist/baseoa/pak4-textures.pk3). Note the caulk trial's base_floor/tile
# and base_ceil/panel do NOT exist in OpenArena.
MAT_WALL = "base_wall/concrete"
MAT_FLOOR = "base_floor/concrete"
MAT_CEILING = "base_wall/concrete_dark"
MAT_CUBE = "base_trim/xred1_2"  # distinct red trim so the cube reads clearly


class Mcp:
    def __init__(self, proc):
        self.proc = proc
        self.next_id = 1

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
                + (self.proc.stderr.read() if self.proc.stderr else "")
            )
        resp = json.loads(line)
        if "error" in resp:
            raise RuntimeError(f"{method} failed: {resp['error']}")
        return resp["result"]

    def notify(self, method):
        self._send({"jsonrpc": "2.0", "method": method})

    def call(self, tool, arguments=None):
        result = self.request(
            "tools/call", {"name": tool, "arguments": arguments or {}}
        )
        content = result.get("content") or []
        text = content[0].get("text", "") if content else ""
        if result.get("isError"):
            raise RuntimeError(f"tool {tool} error: {text}")
        return text

    def call_json(self, tool, arguments=None):
        return json.loads(self.call(tool, arguments))


def vec(x, y, z):
    return {"x": x, "y": y, "z": z}


def main():
    mcp_bin = Path(os.environ.get("CAULK_MCP", DEFAULT_MCP)).expanduser()
    if not mcp_bin.exists():
        sys.exit(
            f"caulk-mcp not found at {mcp_bin}\n"
            "Build it: cd ~/workspace/caulk && cargo build -p caulk-mcp -p caulk-cli\n"
            "(or point CAULK_MCP at the binary)"
        )
    map_path = HERE / "pushcube.map"
    doc_path = HERE / "pushcube.caulk.json"

    proc = subprocess.Popen(
        [
            str(mcp_bin),
            "--name", "pushcube",
            "--pack", "openarena",
            "--gametype", "tourney",
            "--out", str(doc_path),
        ],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        bufsize=1,
    )
    mcp = Mcp(proc)
    try:
        mcp.request(
            "initialize",
            {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "pushcube-make-map", "version": "0.1.0"},
            },
        )
        mcp.notify("notifications/initialized")
        tools = [t["name"] for t in mcp.request("tools/list").get("tools", [])]
        for needed in ("get_pack_info", "add_room_shell", "place_entity",
                       "check", "export_map"):
            if needed not in tools:
                raise RuntimeError(f"caulk-mcp lacks tool {needed!r}; has {tools}")
        print(f"caulk-mcp tools: {', '.join(tools)}")

        pack = mcp.call_json("get_pack_info")
        entities = pack.get("manifest", {}).get("entities", {})
        for classname in ("info_player_deathmatch", "light"):
            if classname not in entities:
                raise RuntimeError(f"openarena pack lacks {classname!r}")
        print(
            "pack entities include info_player_deathmatch and light; "
            f"func_pushcube declared in pack: {'func_pushcube' in entities}"
        )

        # Sealed room: interior cavity 512x512x256, walls outside it.
        room = mcp.call_json("add_room_shell", {
            "id": "room",
            "name": "Push Cube Room",
            "bounds": {"min": vec(-256, -256, 0), "max": vec(256, 256, 256)},
            "wall_thickness": 16,
            "materials": {
                "wall": MAT_WALL,
                "floor": MAT_FLOOR,
                "ceiling": MAT_CEILING,
            },
        })
        print(f"add_room_shell: {json.dumps(room)[:300]}")

        # The cube: brush entity. `bounds` attaches a solid brush to the
        # entity; `origin` is the cube center, which map2bsp.py uses as the
        # brush-model origin (geometry is stored relative to it in the BSP).
        cube = mcp.call_json("place_entity", {
            "id": "pushcube",
            "classname": "func_pushcube",
            "origin": vec(0, 0, 32),
            "bounds": {"min": vec(-32, -32, 0), "max": vec(32, 32, 64)},
            "brush_id": "cube_brush",
            "contents": "solid",
            "material": MAT_CUBE,
            "properties": {"targetname": "pushcube"},
        })
        print(f"place_entity func_pushcube: {json.dumps(cube)[:300]}")

        spawn = mcp.call_json("place_entity", {
            "id": "spawn",
            "classname": "info_player_deathmatch",
            "origin": vec(-160, 0, 24),  # standing origin: floor z=0 + 24
            "properties": {"angle": "0"},  # face +x, toward the cube
        })
        print(f"place_entity spawn: {json.dumps(spawn)[:200]}")

        light = mcp.call_json("place_entity", {
            "id": "light_main",
            "classname": "light",
            "origin": vec(0, 0, 200),
            "properties": {"light": "300"},
        })
        print(f"place_entity light: {json.dumps(light)[:200]}")

        report = mcp.call_json("check")
        print(
            "caulk check: passed={passed} errors={e} warnings={w}".format(
                passed=report.get("passed"),
                e=report.get("error_count"),
                w=report.get("warning_count"),
            )
        )
        for finding in report.get("findings", []):
            print(f"  finding: {json.dumps(finding)[:300]}")

        map_text = mcp.call("export_map")
        if '"classname" "func_pushcube"' not in map_text:
            raise RuntimeError("export_map output has no func_pushcube entity")
        map_path.write_text(map_text, encoding="utf-8")
        print(f"wrote {map_path} ({len(map_text)} bytes)")
    finally:
        if proc.stdin:
            proc.stdin.close()  # clean EOF: caulk-mcp writes --out document
        proc.wait(timeout=30)

    if proc.returncode != 0:
        sys.exit(f"caulk-mcp exited {proc.returncode}: {proc.stderr.read()}")
    if not doc_path.exists():
        sys.exit(f"caulk-mcp did not write {doc_path}")
    print(f"wrote {doc_path} ({doc_path.stat().st_size} bytes)")


if __name__ == "__main__":
    main()
