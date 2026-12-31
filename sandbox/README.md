# Sandbox

A small, completely decoupled native Rust game: its own
firing-range map, its own procedurally generated assets, its own
E2E scenarios, and a step-by-step developer guide built from its
live source. It is the real consumer that pulls the SDK-tier
crates into existence, and it proves two-way deletability:
deleting `sandbox/` leaves the engine and the legacy game
building and passing unchanged, and compiling out the legacy
adapter leaves `sandbox/` building and playing while fetching
zero packs from any other game.

Everything here is original. Code is GPL-2.0-or-later, matching
the engine's lineage. The map, shaders, font, crosshair, and
sounds are authored or synthesized in this directory; no
OpenArena assets are used, and no Enemy Territory code or assets
are copied. No binary asset is committed: the pack is baked and
generated at build time from the text sources below.

## Layout

- `maps/range/` — the firing range. `make-map.py` is the source;
  it drives Caulk and regenerates the committed `range.map` and
  `range.caulk.json` byte-identically.
- `assets/scripts/` — text shaders: `sandbox.shader` (the zone
  palette and lightmapped surfaces, shipped in the pack) and
  `bake-common.shader` (bake-time `common/trigger` definitions,
  never packaged).
- `tools/` — `caulk_map.py`, the self-contained Caulk authoring
  helper, and `build_pak.py`, the pack builder.

## Commands

Regenerate the map source:

```sh
python3 sandbox/maps/range/make-map.py
```

Build the pack into `dist-sandbox/sandbox/pak0.pk3`:

```sh
python3 sandbox/tools/build_pak.py
```

`build_pak.py` is pure stdlib Python. It bakes `maps/range.bsp`
with q3map2 (bsp/vis/light, failing on a leak or a degenerate
BSP), synthesizes the bitmap font, crosshair, and sound cues,
and writes a deterministic pack: running it twice produces
identical bytes. q3map2 is not in this repo and not in apt; it
is built from pinned NetRadiant-custom source cached outside
git at `~/workspace/e2e-maps-tools/bin/q3map2`, and `$Q3MAP2`
overrides the location. Caulk (`caulk-mcp`, `$CAULK_MCP`
overrides) is likewise an external authoring tool; only its
text output is committed.
