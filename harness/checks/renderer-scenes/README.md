# Renderer scenes: fixed cameras, whole pictures

The renderer is replaced in one cutover at the end of phase 6, and the seeded
demo gives ten pictures of one map to judge it by. This check draws 56 fixed
scenes with the product in the browser and compares the pictures.

```sh
.venv/bin/python harness/checks/renderer-scenes/check.py --negative-test
```

1. Draws all scenes twice, in two browsers. The pictures must agree (so far
   they are identical to the bit), and none may be blank.
2. Compares them with `golden.json`: each picture reduced to 64x48, and the
   number of pieces each impact mark was cut into. Recorded from the C
   renderer (`renderergl2`); material lookup, marks, light grid, tags and most
   picture files were Rust already, each compared with C by its own check.
3. `--negative-test`: see below.

`--baseline-dist DIR` draws with another build too and compares in full size,
640x480. **Use this at the cutover**: it sees far more than the small pictures.
The other build must have `cl_harness.c`. `--once --only NAME` draws some
scenes to look at; pictures are in `harness/out/renderer-scenes/`.

## How a scene gets on the screen

`engine/code/client/cl_harness.c` draws the file that the cvar `harness_scene`
names in place of the cgame's view. A file is a list of calls to `refexport_t`,
the interface at which the renderer will be replaced: register a model, add an
entity, light, polygon or mark, render from this camera. So the new renderer
gets exactly the same calls. No server, prediction or cgame is involved. In
normal play the cvar does not exist.

What is submitted is therefore fixed by `scenes.py` and need not be counted.
The exception is marks, where the renderer answers with pieces.

| Pinned | By |
|---|---|
| Time | In the file, plus 50 ms per frame the scene is shown; a picture is taken after a fixed number of frames |
| Random numbers, clock | `harness_seed`, `fixedtime` |
| Place | Camera, models and poses are numbers in `scenes.py` |
| Settings | As in the demo check, but full texture size (`r_picmip 0`) |

## Scenes

| | What |
|---|---|
| `aggressor-*` (11), `oa_shouse-*` (10) | Ten cameras in each map, and a small fight: lightmaps, curves, sky, lava, smoke, flames |
| `lightmap`, `curve`, `vertex-light`, `terrain`, `sky-*` | A generated map: three kinds of surface light, a Bezier arch, a height field whose layers blend by vertex alpha, a sky box with clouds, clouds alone |
| `fog-above`, `fog-inside` | Fog with a surface seen from outside; fog around the camera. Both with a model and blended surfaces in it |
| `mirror`, `portal-*` | A mirror; a portal into another room that is not visible from here: still, turned, spinning, and too far away |
| `deform*` | Wave (2), bulge, move, normal, autosprite, autosprite2, text; at two times and from the side |
| `material*` | 24 small materials: `tcMod`, `tcGen`, `rgbGen`, `alphaGen`, `alphaFunc`, blending, animation, `depthFunc equal`, culling; at two times |
| `players`, `powerup-shells`, `items`, `health-bubbles`, `detail-levels`, `view-weapon`, `menu-model`, `no-material` | Models: put together by tags, skins, animation between frames, shells, 21 items, the four health bubbles large, levels of detail, the weapon in hand, a model without a world |
| `beams`, `beam`, `rail-rings`, `explosions`, `polys`, `marks`, `lights` | Rail, lightning, 15 sprite effects, polygons, marks on walls, floor and curve, dynamic lights |
| `flares` | Four flares; see below |

`genmap.py` computes the map, its materials and pictures, and writes them to a
temporary pack next to the harness pack. Nothing of it is committed. Every room
is its own cluster and sees only itself.

The harness pack defines materials whose pictures it does not have: lava, most
explosions, lightning, shells, the player's skin. For these the pack gets
computed pictures, so that the material is really drawn. It does not look like
OpenArena. Health-bubble and envmap pictures are never substituted: they are
in the pack, and a computed stand-in would hide a missing asset again.

## Tolerance

A picture passes if the mean difference of every color channel is at most 1
(of 255) and at most 0.5% of the pixels are off by more than 16 (full size) or
8 (64x48, so 15 cells). Two runs of one build on one machine have no difference
at all. The room is for another graphics driver and for a renderer that rounds
differently; neither has been tried. If a new renderer needs more room in some
scene, look at the pictures and say why.

## What the C build does, kept as it is

- **Flares are never drawn.** WebGL cannot read depth, so the renderer sets
  `r_flares` back to 0. `flares` requires that none appear.
- **`RT_BEAM` shows nothing** (`beam`). Why is not known.
- **No material and no picture** (`no-material`): a polygon gets a white grid, a
  custom material is ignored, a skin makes the model invisible. The player
  model of the harness pack is such a case: in the demo pictures of the gate,
  players have no body.

## Negative test

A third run has 19 faults, and is compared with `golden.json`. Each
fault has to be noticed, in scenes that contain no other fault, and every scene
without a fault has to pass.

| Where | Fault |
|---|---|
| Camera | Turned by 2 degrees |
| Nothing drawn | A scene without any call: a black picture |
| Models | One of four players 6 units off; one of four missing; one of 21 items missing; the mega health bubble missing |
| Mirror, portal | Portal entity missing; portal camera 24 units off |
| Effects | Rail rings of another color; explosions 0.2 s off; two marks missing; a light missing |
| Sky | 3 seconds off |
| Fog | 420 units deep, not 300; another color |
| Materials | A weaker deform; one of 24 blends differently; terrain ignores vertex alpha |
| Lightmap | 15% darker |

The smallest of them, one missing item, changes 0.65% of the cells against a
limit of 0.5%. Smaller faults than that pass, for example a wrong small sprite.

## Not covered

See [docs/coverage.md](../../../docs/coverage.md), "Renderer". In short: IQM and
MDR models, HDR, shadows, normal and specular maps, SSAO, sun, `projectionShadow`,
cinematics on walls, resize and `vid_restart`, 2D drawing (the demo has the HUD),
and the pictures themselves of the materials listed above as missing.

## When golden.json changes

An intended change of the pictures or a new scene: `check.py --write-golden`,
which refuses if two runs differ. The gate accepts that only with
`--allow-gate-changes`.
