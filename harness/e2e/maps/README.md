# E2E test maps

Purpose-built maps for the end-to-end journeys, one per theme.
Each map is KISS axis-aligned boxes, color-coded by area with the
stress-map palette (`scripts/e2e.shader`: blue, green, orange,
purple, yellow, gray; floor/wall/upper/trim/ceiling bands), with
one `info_player_deathmatch` spawn at a fixed angle (t_duel has
two facing spawns and bots), so a held key is a repeatable route.

| Map | Covers |
|---|---|
| `t_move` | walk/strafe/turn/crouch waypoints, jump pickup, pause |
| `t_items` | health pickup ladder, quad alcove |
| `t_arsenal` | every weapon in a line, ammo, target wall |
| `t_hazard` | pit with lethal `trigger_hurt`, death/respawn |
| `t_duel` | two spawns, one weapon, bot frag, match end |
| `t_gallery` | fixed viewpoints: textures, lighting, sky, items, player model, HUD |

## Source of truth

`make-map.py` in each map directory is the source. It drives
caulk-mcp through `caulk_map.py` and regenerates the committed
`<map>.map` and `<map>.caulk.json` byte-identically:

```sh
python3 harness/e2e/maps/t_move/make-map.py
```

Caulk's OpenArena pack does not declare every classname these
maps use (`item_quad`, `trigger_hurt`, most weapons/ammo).
Undeclared classnames place and export correctly; caulk check
flags them `T0_UNKNOWN_ENTITY`. Each make-map.py allowlists
exactly its expected unknowns and fails on any other finding.
Props and brush-vs-point shape for undeclared entities are
specified in make-map.py and verified by the entity census of
the exported `.map`.

## Baking

`.bsp` is a build product, baked with q3map2 (bsp/vis/light),
never committed, and never produced by
`examples/push-cube/tools/map2bsp.py` (single leaf node):

```sh
python3 harness/e2e/maps/build_maps.py t_move
python3 harness/e2e/maps/build_maps.py t_duel --aas   # + bot AAS
```

Output: `harness/e2e/maps/build/<map>/<map>.pk3` (gitignored),
containing `maps/<map>.bsp` and `scripts/e2e.shader` (plus
`maps/<map>.aas` for t_duel). The bake fails on a leak or a
degenerate BSP (leaves <= 1).

q3map2 and bspc are not in this repo and not in apt. They are
built from pinned NetRadiant-custom source
(`8216133984031afaa9a857b56ea66dd9c3d54b26`) cached outside git
at `~/workspace/e2e-maps-tools/`, binaries in
`~/workspace/e2e-maps-tools/bin/` (`$Q3MAP2`/`$BSPC` override).

## Screenshots

Each map carries two screenshots in `docs/images/` (JPG,
<=256KB): the in-game spawn view and the Caulk zed view (Top
preset looking down -Z, Z slice below the ceiling). t_gallery
adds lighting, sky, and paused-bot viewpoint shots, plus a
side view (Side preset with the X=0 2D slice) showing the
chamber stacking in profile.

| Map | Spawn view | Zed view |
|---|---|---|
| t_move | [e2e-t_move-spawn.jpg](../../../docs/images/e2e-t_move-spawn.jpg) | [e2e-t_move-zed.jpg](../../../docs/images/e2e-t_move-zed.jpg) |
| t_items | [e2e-t_items-spawn.jpg](../../../docs/images/e2e-t_items-spawn.jpg) | [e2e-t_items-zed.jpg](../../../docs/images/e2e-t_items-zed.jpg) |
| t_arsenal | [e2e-t_arsenal-spawn.jpg](../../../docs/images/e2e-t_arsenal-spawn.jpg) | [e2e-t_arsenal-zed.jpg](../../../docs/images/e2e-t_arsenal-zed.jpg) |
| t_hazard | [e2e-t_hazard-spawn.jpg](../../../docs/images/e2e-t_hazard-spawn.jpg) | [e2e-t_hazard-zed.jpg](../../../docs/images/e2e-t_hazard-zed.jpg) |
| t_duel | [e2e-t_duel-spawn.jpg](../../../docs/images/e2e-t_duel-spawn.jpg) | [e2e-t_duel-zed.jpg](../../../docs/images/e2e-t_duel-zed.jpg) |
| t_gallery | [e2e-t_gallery-spawn.jpg](../../../docs/images/e2e-t_gallery-spawn.jpg) | [e2e-t_gallery-zed.jpg](../../../docs/images/e2e-t_gallery-zed.jpg) |

t_gallery extras:
[e2e-t_gallery-lighting.jpg](../../../docs/images/e2e-t_gallery-lighting.jpg),
[e2e-t_gallery-sky.jpg](../../../docs/images/e2e-t_gallery-sky.jpg),
[e2e-t_gallery-bot.jpg](../../../docs/images/e2e-t_gallery-bot.jpg),
[e2e-t_gallery-side.jpg](../../../docs/images/e2e-t_gallery-side.jpg).

```sh
xvfb-run -a .venv/bin/python harness/e2e/maps/engine_shot.py \
  harness/e2e/maps/build/t_move/t_move.pk3 t_move dist-debug \
  docs/images/e2e-t_move-spawn.jpg
xvfb-run -a .venv/bin/python harness/e2e/maps/zed_shot.py \
  harness/e2e/maps/t_move/t_move.caulk.json 128 \
  docs/images/e2e-t_move-zed.jpg
```

`engine_shot.py` stages the pk3 into baseoa through
`harness/smoke.py` and captures in-engine `screenshotJPEG`
bytes; DIST needs the harness pack in `dist/baseoa`
(`./tools/fetch-assets.sh`, `python3 tools/make-harness-pack.py`).
`zed_shot.py` serves the document with caulk-host and drives
the web UI with Playwright Firefox; entity markers are
hover-only in Caulk, so the scene-graph classname census in
the sidebar is part of the layout evidence.

t_gallery's player-model bay is a real bot, not baked geometry:
the pedestal carries a bot-only spawn (spawnflags 4, nohumans)
and the player spawn is initial|nobots (spawnflags 3), so
`devmap t_gallery`, `bot_pause 1`, `addbot Angelyss 1` stands
the bot on the pedestal in idle animation through the real
player-model rendering path. Bake t_gallery with `--aas`;
botlib needs the `.aas` in the pk3.

t_gallery is five chambers stacked like a staircase (each
offset y +96, floor z -384 from the one above), sealed except
the fall shaft between neighbors, so light bleed is limited
to what passes the shaft. Tour is hold-forward and falls
through, no teleporters between chambers: spawn faces
chamber 1's exhibit from its viewpoint; walking forward, the
floor drops into a trim-edged pit whose north curb stops the
player's walking momentum, and the player falls straight down
the shaft into the next chamber, landing at its viewpoint
facing its exhibit. Release forward after a fall to stop at
the viewpoint; hold it to keep touring. Chamber 5's pit
holds the one teleporter, back to the rear of chamber 1,
where the exit spit plus friction stops at its viewpoint. The sky chamber's surface is
stock OpenArena `textures/skies/industrysky`
(`scripts/oasky.shader`, scrolling clouds); the bake stages a
vendored copy of that one definition in
`scripts/bake-common.shader` so q3map2 sees its sun, and
`tools/make-harness-pack.py` seeds the shader so the harness
pack carries its cloud texture. The lighting chamber's
monoliths use lightmapped `textures/e2e/gray_lit` (palette
shaders are unlit) under low red/blue side lights.

Bake flags are `-game quake3 -fs_basepath <stage> -fs_basegame
baseoa` (there is no `-game oa`). `common/trigger` must be
defined at bake time or trigger brushes bake solid;
`scripts/bake-common.shader` carries the trigger surfaceparms
and is staged as `scripts/common.shader` for the bake only.
`WARNING: Couldn't find image for shader textures/e2e/...` is
expected for the flat `$whiteimage` shaders and harmless.
