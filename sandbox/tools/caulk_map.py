#!/usr/bin/env python3
"""Caulk authoring helper for the sandbox maps.

Self-contained copy of the harness E2E map helper pattern, owned
inside sandbox/ so deleting harness/ leaves sandbox/ intact.
Each map's make-map.py drives caulk-mcp over stdio (MCP JSON-RPC)
through this helper: axis-aligned box brushes only, flat palette
materials from assets/scripts/sandbox.shader, entities placed by
classname.

Caulk's entity pack does not declare the sandbox_* classnames.
Undeclared classnames place and export correctly; caulk check
flags them T0_UNKNOWN_ENTITY. finish() therefore takes an
explicit allow_unknown set per map and fails on any other
finding, so DRC noise cannot hide a real error. Because caulk
cannot validate props or brush-vs-point shape for undeclared
entities, callers specify those explicitly and finish() verifies
the exported entity census.
"""
import json
import os
import re
import subprocess
import sys
import time
from collections import Counter
from pathlib import Path

DEFAULT_MCP = Path.home() / "workspace" / "caulk" / "target" / "debug" / "caulk-mcp"
COLORS = ("blue", "green", "orange", "purple", "yellow", "gray")


def vec(x, y, z):
    return {"x": x, "y": y, "z": z}


class CaulkMap:
    """One caulk-mcp session authoring one map document."""

    def __init__(self, name, doc_path, gametype="ffa",
                 material_prefix="sandbox"):
        self.material_prefix = material_prefix
        mcp_bin = Path(os.environ.get("CAULK_MCP", DEFAULT_MCP)).expanduser()
        if not mcp_bin.exists():
            sys.exit(
                f"caulk-mcp not found at {mcp_bin}\n"
                "Build it: cd ~/workspace/caulk && cargo build -p caulk-mcp\n"
                "(or point CAULK_MCP at the binary)")
        self.name = name
        self.doc_path = Path(doc_path)
        self.started = time.time()
        self.calls = 0
        self.next_id = 1
        self.brushes = 0
        self.revision = 0
        self.proc = subprocess.Popen(
            [str(mcp_bin), "--name", name, "--pack", "openarena",
             "--gametype", gametype, "--out", str(self.doc_path)],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.PIPE, text=True, bufsize=1)
        self._request("initialize", {
            "protocolVersion": "2024-11-05", "capabilities": {},
            "clientInfo": {"name": f"{name}-make-map", "version": "0.1.0"}})
        self._notify("notifications/initialized")
        tools = [t["name"] for t in self._request("tools/list").get("tools", [])]
        for needed in ("add_box", "place_entity", "check", "export_map"):
            if needed not in tools:
                raise RuntimeError(f"caulk-mcp lacks tool {needed!r}; has {tools}")

    # -- MCP plumbing -------------------------------------------------
    def _send(self, payload):
        self.proc.stdin.write(json.dumps(payload, separators=(",", ":")) + "\n")
        self.proc.stdin.flush()

    def _request(self, method, params=None):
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

    def _notify(self, method):
        self._send({"jsonrpc": "2.0", "method": method})

    def call(self, tool, arguments=None):
        self.calls += 1
        result = self._request("tools/call",
                               {"name": tool, "arguments": arguments or {}})
        content = result.get("content") or []
        text = content[0].get("text", "") if content else ""
        if result.get("isError"):
            raise RuntimeError(f"tool {tool} error: {text}")
        return text

    def call_json(self, tool, arguments=None):
        result = json.loads(self.call(tool, arguments))
        if isinstance(result, dict) and "revision" in result:
            self.revision = result["revision"]
        return result

    # -- Authoring primitives ----------------------------------------
    def box(self, bid, lo, hi, material, contents="solid"):
        self.brushes += 1
        return self.call_json("add_box", {
            "id": bid, "name": bid,
            "bounds": {"min": vec(*lo), "max": vec(*hi)},
            "contents": contents, "material": material})

    def slab(self, bid, rect, z0, z1, color, band):
        """Horizontal box over rect=(x0,y0,x1,y1) between z0 and z1."""
        x0, y0, x1, y1 = rect
        return self.box(bid, (x0, y0, z0), (x1, y1, z1), f"{self.material_prefix}/{color}_{band}")

    def wall(self, bid, lo, hi, color):
        """Vertical wall box in two bands: wall 0..128, upper above.

        lo/hi are the full (x,y,z) bounds; the band split is at
        z=128 absolute, matching the stress map's wall bands.
        """
        x0, y0, z0 = lo
        x1, y1, z1 = hi
        if z0 < 128 < z1:
            self.box(f"{bid}_lo", (x0, y0, z0), (x1, y1, 128),
                     f"{self.material_prefix}/{color}_wall")
            self.box(f"{bid}_hi", (x0, y0, 128), (x1, y1, z1),
                     f"{self.material_prefix}/{color}_upper")
        else:
            band = "wall" if z1 <= 128 else "upper"
            self.box(bid, lo, hi, f"{self.material_prefix}/{color}_{band}")

    def room(self, prefix, rect, color, z_floor=0, z_ceil=256, wall_t=16):
        """Sealed rectangular room: floor, ceiling, four walls.

        rect is the interior (x0,y0,x1,y1); walls sit outside it.
        Openings are the caller's job: build such rooms from slab()
        and wall() pieces instead, or cut with extra geometry.
        """
        x0, y0, x1, y1 = rect
        self.slab(f"{prefix}_floor", rect, z_floor - 16, z_floor, color, "floor")
        self.slab(f"{prefix}_ceiling", rect, z_ceil, z_ceil + 16, color, "ceiling")
        self.wall(f"{prefix}_wall_s",
                  (x0 - wall_t, y0 - wall_t, z_floor), (x1 + wall_t, y0, z_ceil), color)
        self.wall(f"{prefix}_wall_n",
                  (x0 - wall_t, y1, z_floor), (x1 + wall_t, y1 + wall_t, z_ceil), color)
        self.wall(f"{prefix}_wall_w",
                  (x0 - wall_t, y0, z_floor), (x0, y1, z_ceil), color)
        self.wall(f"{prefix}_wall_e",
                  (x1, y0, z_floor), (x1 + wall_t, y1, z_ceil), color)

    def entity(self, eid, classname, origin=None, bounds=None,
               properties=None, contents=None, material=None):
        args = {"id": eid, "classname": classname}
        if origin is not None:
            args["origin"] = vec(*origin)
        if bounds is not None:
            lo, hi = bounds
            args["bounds"] = {"min": vec(*lo), "max": vec(*hi)}
            self.brushes += 1
        if properties:
            args["properties"] = {k: str(v) for k, v in properties.items()}
        if contents is not None:
            args["contents"] = contents
        if material is not None:
            args["material"] = material
        return self.call_json("place_entity", args)

    def light(self, eid, origin, intensity=300, color=None):
        props = {"light": intensity}
        if color is not None:
            props["_color"] = color
        return self.entity(eid, "light", origin=origin, properties=props)

    def worldspawn_prop(self, key, value):
        """Set one worldspawn key/value via a raw transaction."""
        result = self.call_json("apply_transaction", {
            "base_revision": self.revision,
            "summary": f"worldspawn {key}",
            "ops": [{"op": "set_worldspawn_prop",
                     "key": key, "value": value}]})
        # The receipt's revision field lags the compare-and-swap
        # counter by one on this path; the transaction itself
        # advanced the document exactly one revision.
        self.revision += 1
        return result

    # -- Finish: check with allowlist, export, census -----------------
    def finish(self, map_path, allow_unknown=(), expect_census=None,
               allow_codes=()):
        """Check, export .map, verify census. Returns census Counter.

        allow_unknown: classnames caulk's pack does not declare that
        this map intentionally uses. allow_codes: finding codes
        that are artifacts of authoring a non-pack game through
        caulk's pack (e.g. T0_OA_NO_SPAWN when the map's spawn is
        a sandbox_* classname). Any other caulk finding fails.
        expect_census: optional dict classname -> count that the
        exported .map must match exactly (worldspawn included).
        """
        report = self.call_json("check")
        findings = report.get("findings", [])
        unexpected = []
        n_unknown = n_codes = 0
        for f in findings:
            if (f.get("code") == "T0_UNKNOWN_ENTITY"
                    and f.get("details", {}).get("classname") in allow_unknown):
                n_unknown += 1
                continue
            if f.get("code") in allow_codes:
                n_codes += 1
                continue
            unexpected.append(f)
        print(f"caulk check: errors={report.get('error_count')} "
              f"warnings={report.get('warning_count')} "
              f"allowlisted_unknown={n_unknown} "
              f"allowlisted_codes={n_codes}")
        if unexpected:
            for f in unexpected[:10]:
                print(f"  finding: {json.dumps(f)[:300]}")
            raise RuntimeError(
                f"caulk check has {len(unexpected)} unexpected finding(s)")
        map_text = self.call("export_map")
        census = Counter(re.findall(r'"classname"\s+"([^"]+)"', map_text))
        print(f"entity census: {dict(sorted(census.items()))}")
        if expect_census is not None and dict(census) != expect_census:
            raise RuntimeError(
                f"census mismatch: got {dict(sorted(census.items()))}, "
                f"expected {dict(sorted(expect_census.items()))}")
        Path(map_path).write_text(map_text, encoding="utf-8")
        print(f"wrote {map_path} ({len(map_text)} bytes)")
        self._close()
        # Compact the caulk document; make-map.py is the source.
        doc = json.loads(self.doc_path.read_text(encoding="utf-8"))
        self.doc_path.write_text(
            json.dumps(doc, separators=(",", ":")) + "\n", encoding="utf-8")
        print(f"wrote {self.doc_path} ({self.doc_path.stat().st_size} bytes)")
        print(f"caulk: {self.brushes} brushes, {self.calls} tool calls, "
              f"{time.time() - self.started:.2f}s wall")
        return census

    def _close(self):
        if self.proc.stdin:
            self.proc.stdin.close()
        self.proc.wait(timeout=60)
        if self.proc.returncode != 0:
            raise RuntimeError(
                f"caulk-mcp exited {self.proc.returncode}: "
                f"{self.proc.stderr.read()}")
        if not self.doc_path.exists():
            raise RuntimeError(f"caulk-mcp did not write {self.doc_path}")
