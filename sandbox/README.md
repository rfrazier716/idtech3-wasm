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

- `shared/`, `server/`, `client/`, `app/` — the game's four crates
  (`idt3-sandbox-*`), workspace members as `../sandbox/*`, registered
  in `rust/guardrails.toml`. Server and client depend on `contracts`
  and `shared` only; `app` wires them to the engine and is named only
  by the web host's optional `sandbox` feature.
- `e2e/` — shipped-build browser scenarios (`idt3-e2e sandbox/e2e`).
- `guide/` — the mdBook guide; `AGENTS.md` carries its writing rules.
- `index.html` — the landing page `tools/build.sh --sandbox` puts in
  `dist-sandbox/`.
- `maps/range/` and `maps/course/` — the firing range and the
  obstacle course. Each `make-map.py` is the source of its map; it
  drives Caulk and regenerates the committed `<map>.map` and
  `<map>.caulk.json` byte-identically. Each map also has a
  `<map>.script.json`, the text of the sequences its `on_touch` and
  `on_use` keys name, shipped in the pack as `maps/<map>.script.json`
  and read by the server.
- `assets/scripts/` — text shaders: `sandbox.shader` (the zone
  palette and lightmapped surfaces, shipped in the pack) and
  `bake-common.shader` (bake-time definitions for
  `common/trigger`, `common/caulk`, `common/clip`, and
  `common/nodraw`, staged as `scripts/common.shader` for the
  q3map2 bake and never packaged).
- `tools/` — `caulk_map.py`, the self-contained Caulk authoring
  helper, and `build_pak.py`, the pack builder.

## Commands

Build the game into `dist-sandbox/` (legacy QVM support off, no
OpenArena packs, the pack baked by `build_pak.py`), then serve it:

```sh
./tools/build.sh --sandbox
python3 -m http.server -d dist-sandbox 8000
```

Open <http://localhost:8000>, click the page, and press Enter for the
firing range or **C** for the obstacle course: cross the yellow start
line and the course timer runs; it stops on the finish ledge and shows
the session's best (kept in the server, not saved), and the purple
teleporter at the ledge sends you back for another run.

Run the browser scenarios, and build the guide:

```sh
.venv/bin/idt3-e2e sandbox/e2e boot start-stop
mdbook build sandbox/guide
```

Regenerate the map source:

```sh
python3 sandbox/maps/range/make-map.py
python3 sandbox/maps/course/make-map.py
```

Build the pack into `dist-sandbox/sandbox/pak0.pk3`:

```sh
python3 sandbox/tools/build_pak.py
```

`build_pak.py` is pure stdlib Python. It bakes `maps/range.bsp` and `maps/course.bsp`
with q3map2 (bsp/vis/light, failing on a leak or a degenerate
BSP), synthesizes the bitmap font, crosshair, and sound cues,
and writes a deterministic pack: running it twice produces
identical bytes. q3map2 is not in this repo and not in apt; it
is built from pinned NetRadiant-custom source cached outside
git at `~/workspace/e2e-maps-tools/bin/q3map2`, and `$Q3MAP2`
overrides the location. Caulk (`caulk-mcp`, `$CAULK_MCP`
overrides) is likewise an external authoring tool; only its
text output is committed.

One authoring workaround to know about: Caulk only ships other
games' entity packs, so `make-map.py` authors through
`caulk-mcp --pack openarena` purely as a document format. That
stamps a `caulk:pack openarena` header into the committed text
sources and makes Caulk's check demand that pack's spawn
classname; each generator allowlists exactly the
`sandbox_*` classnames it places plus that one
`T0_OA_NO_SPAWN` finding, and fails on anything else. No
OpenArena classname, shader, or asset reaches the map, the
BSP, or the pack; the workaround dies the day Caulk learns a
sandbox pack.
