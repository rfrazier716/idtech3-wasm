# Renderer Cutover Progress (`render-cutover-neon`)

Campaign owner: Neon (outside eval loop, branch `render-cutover-neon`), M1–M2 and
M3 implementation; Neon hit its quota (429) mid-M3 on 2026-12-23 and Opus
continued from M3 verification onward.
Goal: Replace `engine/code/renderergl2/` (~40.7k lines) and `renderercommon/`
end-to-end with a Rust WebGL2 renderer behind `refexport_t`, deleting all 101
renderer transition seams in `binder/seams.toml`.

## Architecture & Key Reference Findings

### WebGL2 Reference Capabilities (`tr_extensions.c` & `smoke-console.log`)

Auditing `engine/code/renderergl2/tr_extensions.c` (line 161) and the baseline
Firefox/llvmpipe console log shows a critical fact about the C Wasm/WebGL2
reference build:

- On WebGL2 (`OpenGL ES 3.0 (WebGL 2.0)` / `GLSL ES 3.00`),
  `GLimp_InitExtraExtensions()` exits early via `goto done;` before checking
  desktop `GL_ARB_framebuffer_object`, `GL_ARB_vertex_array_object`,
  `GL_ARB_texture_float`, `GL_ARB_depth_clamp`, or compressed-texture
  extensions.
- Consequently, the C Wasm reference runs with:
  - `framebufferObject = false` (renders directly to the default WebGL2
    backbuffer; no HDR FBO, no `RB_PostProcess`, no SSAO, no depth prepass, no
    sun shadow maps, no pshadow maps, no dynamic cubemaps).
  - `readDepth = false` (`r_flares` forced off; `renderer-scenes` `flares`
    scene requires no flares drawn).
  - `r_vaoCache = 0` (dynamic vertex/index streaming).
  - CPU mipmap generation via `render::Halver` (`R_MipMapsRGB` /
    `R_MipMapNormalHeight`) and software gamma/overbright via
    `render::Brightness`.
  - Deferred screenshots: `screenshot` / `screenshotJPEG` console commands
    execute right before swap inside `EndFrame` after flushing draws, because
    WebGL2 clears the default drawing buffer after compositing.

### Rust Renderer Design

- `rust/render` (`#![no_std]`, `#![forbid(unsafe_code)]`, zero globals, zero
  new external dependencies):
  - `gpu.rs`: `Gpu` trait with typed WebGL2 handles + `MockGpu` for native unit
    tests.
  - `host.rs`: `Host` trait for VFS, logging, clock, cinematics, JPEG/AVI
    output, swap buffers, gamma ramp, and libm math + `MemoryHost` for tests.
    Errors return as values (`RenderFault`), never calling `ri.Error` across a
    Rust stack frame (Binder Rule 3).
  - `programs.rs`: GLSL ES 3.00 shader sources (`generic`, `lightall`,
    `fogpass`, `dlight`, `texturecolor`) with lazy per-variant compilation and
    per-program uniform caching.
  - `device.rs`: WebGL2 state cache (`StateBits`, cull, blend, depth, viewport,
    scissor, polygon offset, TMU bindings, matrices) and dynamic vertex/index
    streaming (`StreamVertex`).
  - `textures.rs`: `TextureStore` built on `formats::image`, `render::Brightness`,
    `render::Halver`, `render::stretch`, and `render::next_power_of_two`.
  - `typeface.rs`: Q3 `.dat` font loader & cache (`RegisterFont`).
  - `renderer.rs`: Top-level `Renderer<G>` owning device, textures, materials
    (`MaterialLibrary`, `Catalog`), wave/fog tables, fonts, 2D batcher, 3D
    world/scene/model/effect pipeline, and screenshot/video capture.
- Non-shipped preview build during Milestones 1–4:
  - `binder/src/preview/{mod.rs, gl.rs}` gated behind Cargo feature
    `rust-renderer` so the default product build (`./tools/build.sh`) and
    `./tools/sanity.py` stay clean while building up M1–M4.
  - `engine/code/renderergl2/tr_rust.c`: thin `GetRefAPI` + SDL glue shim.
  - At Milestone 5 (the flip), `preview/` promotes to `binder/src/{renderer.rs,
    gl.rs}`, `renderergl2/*.c` leaves the product build unconditionally, and
    all 101 old renderer seams are deleted.

## Milestone Log

### Baseline (2026-12-23)

- Environment verified: Emscripten 6.0.12, rustc 1.100.1, Playwright Firefox
  under xvfb, OpenArena 0.8.8 minimal harness pack (`dist/baseoa/harness.pk3`).
- Baseline C build saved to gitignored `harness/out/baseline-dist/` for
  full-size `renderer-scenes --baseline-dist` comparisons.
- Checks run on clean baseline:
  - `./tools/build.sh`: PASS
  - `./tools/sanity.py --quick`: PASS
  - `.venv/bin/python harness/smoke.py`: PASS (`booted: True`, non-black
    fraction `0.041`, `harness/out/smoke.jpg` 62,759 bytes).
- Seam delta: 0 (294 total seams in `binder/seams.toml`, 101 targeted for
  removal at Milestone 5).

### Milestone 1: Drawing Path Skeleton (Complete — 2026-12-23)

- **What works**:
  - `rust/render/src/gpu.rs`: typed WebGL2 `Gpu` trait + `MockGpu` for native unit tests.
  - `rust/render/src/host.rs`: `Host` trait (VFS, logging, clock, cinematics, JPEG/AVI, swap, gamma ramp, seeded `rand()`, libm math) + `MemoryHost`. Fatal errors return `RenderFault` so `longjmp` never crosses Rust frames.
  - `rust/render/src/programs.rs`: GLSL ES 3.00 shader programs (`generic`, `lightall`, `fogpass`, `dlight`, `texturecolor`) with lazy per-variant compilation and uniform location caching.
  - `rust/render/src/device.rs`: shadow GL state tracker (`PipelineState`, `CullState`, TMU bindings, bound program, polygon offset, depth range, ortho/MVP matrices) and dynamic vertex/index stream buffer (`StreamVertex`).
  - `rust/render/src/textures.rs`: `TextureStore` (built-in `*default`, `*white`, `*identityLight`, `*dlight`, `*fog`, 32 `*scratch` slots; PNG/TGA/JPEG/PCX/BMP/PVR probing via `formats::image`; power-of-two scaling, `r_picmip`, CPU mipmaps via `render::Halver`, brightness/gamma via `render::Brightness`).
  - `rust/render/src/typeface.rs`: pre-baked Q3 `.dat` font loader & 6-slot cache (`RegisterFont`).
  - `rust/render/src/renderer.rs`: `Renderer<G>` driving initialization, shader script loading (`MaterialLibrary` + `Catalog`), 2D quad batching (`DrawStretchPic`), multi-stage 2D shader evaluation (`tcMod`, `rgbGen`, `alphaGen`, `animMap`, `videoMap`, `alphaFunc`, `blendFunc`), `DrawStretchRaw`/`UploadCinematic`, deferred pre-swap TGA/JPEG screenshots, and AVI video frame capture.
  - Non-shipped preview build (`tools/build-rust-renderer.sh` -> `harness/out/rust-dist/`) linking `binder/src/preview/{mod.rs, gl.rs}` (`--features rust-renderer`) + thin `engine/code/renderergl2/tr_rust.c` (with ZERO `renderergl2/*.c` or stringified GLSL C files linked).
- **Checks run**:
  - `source ~/.emsdk/emsdk_env.sh && ./tools/build-rust-renderer.sh`: PASS (linked cleanly into `harness/out/rust-dist/ioquake3.wasm`).
  - `.venv/bin/python harness/smoke.py --dist harness/out/rust-dist`: **PASS** (`booted: True`, `harness/out/smoke.jpg` 62,557 bytes, non-black fraction `0.039`, visually inspected: full OpenArena animated menu background, buttons, fonts, copyright text, and cursor rendered cleanly with zero GL errors).
  - `./tools/sanity.py`: **PASS** (`sanity: clean`, including `cargo test` with 63 unit + integration tests in `idt3-render`, `cargo clippy -- -D warnings`, `check-rust-guardrails.py source`, `gen-rewrite-stats.py --check`, `check-no-assets.sh`).
- **Screenshots taken**: `harness/out/smoke.jpg` (gitignored, visually verified).
- **Seam delta**: 0 on default product (`binder/seams.toml` untouched at 294; preview bridge gated behind Cargo feature `rust-renderer`).
- **Next step**: Milestone 2 — BSP world loading, lightmaps/deluxemaps, Bezier patch grids, 3D projection/frustum/PVS/portal views, multi-stage `generic` & `lightall` world shading, sky, and fog volumes.
- **Blockers**: none.

### Milestone 2: World Surfaces, Materials, Sky, Fog, Portals & Marks (Complete — 2026-12-23T14:41Z)

- **What works**:
  - `rust/formats/src/{bsp.rs, fields.rs}`: full renderer BSP v46 lump readers (`DrawIndexes`, `Fogs`, `Lightmaps`, `LightGrid`, `ShaderInfo`, `NodeInfo`, `LeafInfo`, `DrawVert`, `FogRecord`, `FullSurface`).
  - `rust/render/src/level.rs`: BSP world loader (`Level::load_map`): worldspawn `gridsize`/`remapshader`/`vertexremapshader`, fat & separate lightmaps/deluxemaps (`Overbright`, `r_lightmap` modes 1–3), fog volumes with axial bounds & visible surface planes, planar faces + Bezier patches (`PatchGrid::subdivide` + shared border LOD error equalization) + triangle soups + tangent frames (`tangent::picture_axes`/`VertexFrame`), PVS visibility tree (`world::Map` + `Sightlines`), `light::LightGrid` + vertex light directions, impact mark structure (`decal::MarkedWorld`), inline brush submodel metadata (`bmodels`), and `GetEntityToken`.
  - `rust/render/src/scene3d.rs`: 3D scene & view pipeline (`render_scene`, `render_view`): camera/projection/frustum (`placement::Camera`, `projection::{set_sides, set_depth, far_clip}`, `frustum::bounding_planes`), PVS & area mask world selection, discrete scene polys (`AddPolyToScene` + `fog_holding`), stable draw sorting (`order::draw_order`), portal/mirror sub-views (`portal::{look_through, carried}` + oblique near-plane clipping), dynamic batching with Bezier patch LOD (`CurveView`, `lines_kept`), CPU vertex deformations (`deform::Deform::{Wave, Bulge, Move}`, `deform::Wiggle`, `sprite::Viewer::{face_all, pivot_all}`, `lettering::Lettering`), skybox + cloud dome (`SkyReach`, `SkyPoint`, `cloud_coords`, honoring Q3's shared-last-sky `WorldChanges::cloud_height` quirk) + `r_drawSun`, multi-stage `generic` and `lightall` passes (both `FAST_LIGHT` and normal/deluxe/specular, `GLOSS_IS_SMOOTHNESS`, `Shine` evaluation), dynamic light projection (`dlight` program), and fog modulation + `fogpass` overlay.
  - Wired `LoadWorld`, `SetWorldVisData`, `EndRegistration`, `ClearScene`, `AddRefEntityToScene`, `AddPolyToScene`, `LightForPoint`, `AddLightToScene`, `AddAdditiveLightToScene`, `RenderScene`, `MarkFragments`, `GetEntityToken` (plus temporary VFS-probing `RegisterModel`/`RegisterSkin` stubs for cgame init prior to Milestone 3) through `binder/src/preview/mod.rs` and `engine/code/renderergl2/tr_rust.c`.
  - Eliminated WebGL2 lazy-init warning on fat lightmap/deluxemap textures by zero-initializing empty RGBA atlas storage.
- **Checks run**:
  - `PATH="$HOME/.cargo/bin:$PATH" (cd rust && cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test -p idt3-render)`: **PASS** (63 unit + integration tests).
  - `source ~/.emsdk/emsdk_env.sh && ./tools/build-rust-renderer.sh`: **PASS**.
  - `.venv/bin/python harness/checks/renderer-scenes/check.py --dist harness/out/rust-dist --baseline-dist harness/out/baseline-dist --single-run --only <37 world scenes>`: **PASS** — **37/37** golden pictures match AND **37/37** full-size 640×480 C baseline pictures match (`aggressor` all 10 views, `oa_shouse` all 10 views, `lightmap`, `curve`, `vertex-light`, `portal-near`, `portal-turned`, `portal-spinning`, `deform`, `deform-later`, `deform-aside`, `material-later`, `sky-box`, `sky-box-up`, `sky-clouds`, `terrain`, `flares`, `marks`, `polys`). (Also verified `material` had 0 pixels off by >16 vs baseline.)
  - `.venv/bin/python harness/smoke.py --dist harness/out/rust-dist --map aggressor --wait-frames 300`: **PASS** (`booted: True`, `harness/out/smoke.jpg` 82,685 bytes, non-black fraction `0.862`, visually verified live gameplay + HUD).
  - `./tools/sanity.py`: **PASS** (`sanity: clean` — all 10 checks green).
- **Screenshots taken**: `harness/out/smoke.jpg` (live `aggressor` map), `harness/out/m2-world/run1/{aggressor-hall,oa_shouse-overview,deform,marks,sky-box,sky-box-up}.jpg` (gitignored, visually verified).
- **Seam delta**: 0 on default product (`binder/seams.toml` still 294; cutover happens in Milestone 5).
- **Decision for Ryan — upstream ioquake3 `SurfIsOffscreen` bug on `portal-far`**:
  - **Finding**: On `portal-far` (where the portal quad lies beyond `portalRange = 700` so no portal sub-view renders), the Rust renderer differs from `golden.json` / C baseline (`mean 0.55`, `1.14%` of pixels off by >16 vs `0.5%` limit; all 3 other portal scenes `portal-near`, `portal-turned`, `portal-spinning` have **0 pixels** off by >16).
  - **Root cause proven**: Upstream `engine/code/renderergl2/tr_main.c:1393` (`SurfIsOffscreen`) calls `RB_BeginSurface(shader, ...)` + `rb_surfaceTable[surf](surf)` to populate `tess` for clipping, then returns `qtrue` **without clearing `tess.numIndexes`**. When no sub-view runs, the very first check of `RB_DrawSurfs` (`tr_backend.c:901`, `if (tess.numIndexes) RB_EndSurface();`) accidentally flushes that stale `tess` portal quad onto the backbuffer using the previous frame's matrices, before `RB_BeginDrawingView()` clears depth (not color) and `RB_RenderDrawSurfList()` draws the portal quad a **second** time on top of it. Verified pixel-by-pixel across `x = 280..350`: C pixel values equal `rust * (2 - v)` (exact double alpha-blend of `glow.tga`) to within ±1/255 across all samples (e.g., center `243 -> 254`, `169 -> 226`, `71 -> 115`, `24 -> 44`).
  - **Options**:
    1. *(Recommended)* Keep the Rust renderer clean (draw the out-of-range portal quad once; do not emulate a dangling-`tess` double-draw from stale previous-frame matrices), and after review update `harness/checks/renderer-scenes/golden.json` for `portal-far` (and/or fix `tr_main.c:SurfIsOffscreen` if desired).
    2. Replicate the ioquake3 double-draw bug specifically when `SurfIsOffscreen` rejects a portal, solely to clear the unmodified `portal-far` golden without touching `harness/`.
  - **Current choice (reversible)**: Leaving Rust clean (Option 1) while continuing Milestone 3–5; will re-evaluate right before Milestone 6 verification and document clearly in the final report (without editing `harness/`).
- **Next step**: Milestone 3 — MD3/MDR/IQM model loading & skinning, tags (`LerpTag`), bounds (`ModelBounds`), skins (`RegisterSkin`), brush models (`*N`), sprites (`RT_SPRITE`), beams (`RT_RAIL_CORE`/`RT_RAIL_RINGS`/`RT_LIGHTNING`), entity dynamic lights, and shadows.
- **Blockers**: none (only the Ryan decision noted above for `portal-far` golden).

### Handover: Neon -> Opus (2026-12-23)

Read Neon's agy trajectory (conversation `f18164a2…`, 931 steps) and
`~/render-neon.log`. Taken from it, not redone:

- **Settled design kept**: `Gpu` trait + `MockGpu`; `Host` trait with errors
  as `RenderFault` values (no `longjmp` across Rust); lazy shader-variant
  compilation; dynamic stream buffers (C runs `r_vaoCache 0` on WebGL2);
  CPU mipmaps via `render::Halver`; deferred pre-swap screenshots (WebGL2
  clears the drawing buffer after compositing); preview behind Cargo feature
  `rust-renderer` so default product/sanity stay clean until the flip.
- **Dead ends Neon already paid for**: program-binding cache that skipped the
  bind on a cache hit (stale program, black frames); narrowing the dlight
  bitmask to one bit (dropped lights); catalog lookups of missing materials
  returning zero passes (fixed by `register_public` mapping defaulted
  entries to the default handle, like C).
- **What Neon verified vs assumed at M3**: clippy, workspace tests and the
  Wasm build were executed. Its single 55-scene run (never recorded in this
  file) gave 52/55: `fog-inside`, `explosions`, `portal-far`. Nothing else
  of M3 was verified (no smoke, no sanity).
- **Open M3 threads found in the trajectory**: those two scene failures;
  `re.inPVS` left NULL in `tr_rust.c` (Neon checked: no caller in the
  engine, cgame/game do not use it through `refexport_t`).

### Milestone 3: Models and Effects (Complete — 2026-12-23, verified by Opus)

- **What works** (Neon, commit b384984): MD3/MDR/IQM v2 parsers in
  `rust/formats/src/model.rs`; `ModelStore`/`SkinStore`, `LerpTag`,
  `ModelBounds` in `rust/render/src/models.rs`; entity submission in
  `scene3d.rs`: MD3/MDR/IQM drawing with frame lerp and bone skinning,
  brush models (`*N`) with door dlights, sprites, rail core/rings,
  lightning, entity lighting from the grid plus lamps, `RF_DEPTHHACK`,
  `RF_THIRD_PERSON`/`RF_FIRST_PERSON`, LOD, fog per entity, shells via
  `customShader`, mergeable entities.
- **Fixed in verification** (both found by root cause, not tolerance):
  - `explosions` (`railExplosion`, `rgbGen lightingDiffuse` on a sprite):
    C never lights sprites/beams (`R_AddEntitySurface` skips
    `R_SetupEntityLighting` for them) and `RE_AddRefEntityToScene` does not
    reset `ambientLight`, so the backend reads whatever the last *lit*
    entity in the same `backEndData->entities[i]` slot left, possibly from
    an earlier scene. Rust now keeps `Renderer::slot_lighting` per slot
    across frames and uses it for unlit entities. A quirk, kept as
    behavior; see "Decisions for Ryan".
  - `fog-inside`: C stores fog color as bytes cut from the 0..1 material
    values (`ColorBytes4`: 0.65 -> 165, not 165.75) and draws `colorInt/255`.
    Rust used the float. Now quantized the same way in `level.rs`.
- **Checks run** (all on the rebuilt preview `harness/out/rust-dist`):
  - `./tools/build-rust-renderer.sh`: PASS.
  - `renderer-scenes/check.py --dist harness/out/rust-dist --baseline-dist
    harness/out/baseline-dist --single-run`: **54/55 golden, 54/55 vs C
    baseline full size**; the one failure is `portal-far` (the upstream
    `SurfIsOffscreen` double-draw, Ryan decision: keep Rust single-draw;
    golden updated at the flip). The first attempt of the run died with a
    Playwright `TargetClosedError` (browser flake); the rerun completed.
  - `smoke.py --dist harness/out/rust-dist`: menu PASS (0.040 non-black),
    `--map aggressor --wait-frames 1200` PASS (0.822; compared by eye with
    the C build at the same frame: same picture, view weapon, HUD, smoke
    puffs), `--timedemo --wait-frames 600` PASS (0.754).
  - `./tools/sanity.py` (full): **clean** (10/10).
- **Seam delta**: 0 (preview still behind the feature).
- **Next step**: M4 decision record, then M5 flip.

### M3 addendum: projection shadows (2026-12-23, Opus)

- `cg_shadows 3`: C adds a `projectionShadow` copy of each opaque surface of
  `RF_SHADOW_PLANE` models outside fog, pressed onto `shadowPlane` along the
  entity light (`RB_ProjectionShadowDeform`), and lights the viewer's own
  model when `cg_shadows > 1`. Rust had neither. Now `deform::FlatShadow`
  (unit-tested) + `push_model_surface` in `scene3d.rs`.
- `cg_shadows 2` (stencil volumes): `RB_ShadowTessEnd`/`RB_ShadowFinish` are
  `#if 0` in renderergl2, so the C WebGL2 build draws nothing; Rust adds
  nothing. Equivalent.
- **Check run**: a scratch copy of `renderer-scenes` outside the repo
  (`/tmp/neontraj/root`, gate untouched) with one added scene `shadows`
  (`cg_shadows 3`, three players + a rocket launcher with `RF_SHADOW_PLANE`):
  Rust vs C baseline full size **match**; shadows visibly drawn in both. The
  other 55 scenes unchanged (54/55, portal-far). Not in the gate: the corpus
  cannot observe it (`docs/coverage.md` lists `projectionShadow` as not
  covered). Proposal for Ryan: add this scene to `renderer-scenes` (it needs
  a `shadow` field in `scenes.py`'s entity record, currently written as 0).

### Milestone 4: Post Chain and Framebuffers — decision record (2026-12-23, Opus)

**Finding (re-verified by Opus, not only taken from Neon):**
`tr_extensions.c` `GLimp_InitExtraExtensions` jumps to `done` for
`qglesMajorVersion >= 3` before it probes `GL_ARB_framebuffer_object`, so the
C WebGL2 reference runs with `glRefConfig.framebufferObject = qfalse`
(the baseline console log shows no FBO line; context is 24-bit color, 24
depth, 8 stencil). Every post-chain path in renderergl2 is gated on it:

| C feature (renderergl2) | Gate in C | C WebGL2 reference | Rust |
|---|---|---|---|
| HDR render target, tone map, auto exposure (`r_hdr`, `r_toneMap`, `r_autoExposure`) | `framebufferObject` (`tr_fbo.c`, `RB_PostProcess` returns at `tr_backend.c:1549`) | not drawn | not implemented — **dropped for parity** |
| Bloom / sun rays (`r_drawSunRays`) | `framebufferObject` (`tr_backend.c:1156`) | not drawn | not implemented — dropped |
| SSAO (`r_ssao`), depth prepass (`r_depthPrepass`) | `framebufferObject` (`tr_backend.c:920`) | not drawn | not implemented — dropped |
| Sun shadow maps (`r_sunlightMode`/`r_forceSun`), pshadows (`cg_shadows 4`) | `framebufferObject` (`tr_scene.c:492`, `tr_shade.c:1766`) | not drawn | not implemented — dropped |
| Cubemaps / reflections (`r_cubeMapping`) | `framebufferObject` (`tr_bsp.c:3031`, `tr_backend.c:1769`) | not drawn | not implemented — dropped |
| MSAA resolve (`r_ext_framebuffer_multisample`) | `framebufferObject` | not used | not implemented — dropped |
| Present blit (`RB_PresentToScreen`) | returns when no FBO | draws straight to the WebGL back buffer | same: straight to back buffer |
| Flares (`r_flares`) | `readDepth` (no depth readback on WebGL2) | forced off, none drawn | none drawn (`flares` scene matches) |
| Gamma / overbright | no hardware gamma in the browser | software: gamma table at upload, overbright bits | same (`render::Brightness`) |
| Stencil shadows (`cg_shadows 2`) | compiled out (`#if 0`) | nothing | nothing |
| Projection shadows (`cg_shadows 3`) | — | drawn | **implemented** (M3 addendum) |
| Anaglyph stereo (`r_anaglyphMode`), `RE_SetColorMask` | — | works (color mask per eye) | **not yet**: color mask command is a no-op; deferred, see below |
| Debug overlays `r_showtris`, `r_shownormals`, `r_showImages`, `r_speeds`, `r_measureOverdraw`, `r_debugSurface` | cheat/debug cvars | drawn | **not yet**: deferred, see below |

**Decision (reversible, Ryan can overturn):** the post chain is *dropped
for parity*, not deferred: the reference build the Rust renderer must equal
never runs it, and adding it would make Rust differ from the C build in
every picture. If Ryan wants HDR/SSAO/shadow maps in the browser, that is a
new feature on top of the Rust renderer (WebGL2 does support FBOs and
`EXT_color_buffer_float`, both reported by the baseline browser) with its own
golden pictures, not a part of the cutover. The Rust `Gpu` trait has no
framebuffer calls today; adding them is additive.

**Deferred, not dropped** (present in the C reference, unobserved by every
gate, not needed for play): anaglyph stereo and the debug overlays above.
They stay on the list until ported; the flip removes the C copy, so after M5
they are missing from the product. Ryan decision requested: accept the gap
at the flip (recommended: none is reachable without `cheats`/archive
cvars a player sets deliberately, and none is in the corpus), or hold the
flip until they are ported.

- **Checks run for M4**: none new (no code); the table rests on the cited C
  lines and the baseline console log.
- **Seam delta**: 0.

### Milestone 5: The Flip (2026-12-23, Opus)

**The product draws with Rust.** `tools/build.sh` now builds `renderergl2`
as `tr_rust.c` alone (refexport_t shim, SDL/WebGL2 context, JPEG writer
glue) over `binder/src/renderer.rs` + `binder/src/gl.rs` (the promoted
preview) and `rust/render`. Linker-map proof (`check-rust-guardrails.py
artifact`, `retired C is gone`): the product links nothing of
`renderergl2` but `tr_rust.c`, nothing of `renderercommon` but
`tr_image_jpg.c`, and none of the 32 stringified GLSL objects; 29 whole
`renderergl2` files + `tr_font.c` + `tr_noise.c` (36,891 C lines) added to
`binder/retired.toml` (per-symbol entries of those files folded), checked
against a freshly built all-C reference map (`tools/build-reference-map.sh`).

**Seams.** The 101 renderer seams are gone from the product and from
`binder/seams.toml`. 110 new crossings, all at natural boundaries: 32
`idt3_rs_ref_*` (refexport_t; `removed_by` 7.2, when the client host is
Rust), 18 `idt3_c_ref_*` engine callbacks (7.2), 56 GLES3/WebGL2 imports
and `tan`/`log2`/`exp2f`/`__multi3` (9, Emscripten removal). Net 294 -> 303
entries, but every one is a host/platform or engine-boundary seam, none
exists because of slice order. Host imports: +56 direct WebGL calls
(`rust/wasm-imports.txt`, accepted with `--write-imports`; nothing removed).
Size: `ioquake3.wasm` 2,568,814 of 2,750,000; `.js` 228,353 of 270,000.

**Decision for Ryan — where the 101 seams' code went (reversible choice
made):** the 33 binder modules behind them were not deleted but moved to
`binder/src/legacy/` behind Cargo feature `legacy-renderer`, listed in
`binder/legacy-seams.toml`. Reason: 40 gate checks under `harness/checks/`
(e.g. `impact-marks`, `quad-batch`, `view-frustum`) build the binder
without `IDT3_PRODUCT_BUILD` and link `renderergl2/*_rust.c` shims to compare
one slice with its C through exactly these symbols. Deleting them breaks
the gate, and retiring those checks is a gate edit I may not make.
`binder/build.sh` enables the feature only for non-product builds, so the
product carries none of it (proved by `seams declared`: 211 exported, 92
imported, all in `seams.toml`). To finish the deletion: retire those checks
into `renderer-scenes`/the corpus with `--allow-gate-changes`, then
`git rm -r binder/src/legacy binder/legacy-seams.toml
engine/code/renderergl2/*_rust.c renderercommon/tr_image_rust.c`, drop the
feature and `tools/build-c-renderer.sh`'s `legacy-renderer` flag.

**C renderer stays buildable as a baseline only:** `IDT3_C_RENDERER=ON`
(`tools/build-c-renderer.sh` -> `harness/out/c-dist/`), never the product;
`tools/build-rust-renderer.sh` (the preview script) is gone.

**portal-far (Ryan decision applied, with proof).** `tr_main.c`
`SurfIsOffscreen` corrected in the C reference (marked `idtech3-wasm:`):
it now empties `tess` after its check, so the out-of-range portal quad is
drawn once. Proof, all executed:
- Rust product vs corrected C build: **55/55 match at full size**;
  `portal-far` mean diff **0.000**, 0 pixels differ (bit-identical).
- Corrected C vs original C: only `portal-far` differs (mean 0.548, 3,499
  px = 1.14% off by >16) — exactly the Rust-vs-original delta.
- Original C = double blend of the single draw: at (300|315|330, 240)
  Rust/corrected 138, 206, 160 -> original 201, 246, 220 = `255·v(2-v)`.
- `harness/checks/renderer-scenes/golden.json`: only the `portal-far` line
  replaced, taken from `--write-golden` on the product (two runs, 55/55
  identical to the bit). Now `renderer-scenes` passes 55/55 against it.
- **Still for Ryan (operator-only):** corpus S7 compares with the
  gate-cache golden (`main-v2`, recorded from the C renderer), so S7 fails
  on `portal-far` until the corpus is bumped and re-recorded. That is the
  same correction; I did not touch `loop/` or the cache.

**Design re-evaluation after assembly:**
- Kept: one opaque `RendererHandle`, faults as values, C raising `ri.Error`
  after return; `Gpu` trait (`gl.rs` real, `MockGpu` for native tests).
- Fixed: Binder Rule 3 hole. `ri.FS_ReadFile` raises a fatal error on an
  empty name, which would `longjmp` across Rust; `idt3_c_ref_read_file`
  now answers "not found" for it (a material can name an empty map). The
  other callbacks (`FS_*`, `CIN_*`, AVI, swap, gamma) cannot raise for the
  arguments Rust gives them, short of the engine running out of memory.
- Binder-only types left in `rust/render` (dead in the product, alive only
  through the legacy seams and their gate checks): `batch::{MeshVertex,
  PolyVertex}`, `boxside`, `flare::Viewpoint`, `fog::Density`,
  `half::{to_half, from_half}`, `light::nearest_probe`,
  `patch::mesh_normals`, `projection::{cube_face, through_box}`,
  `sky::BatchFull`, and `#[repr(C)]` on `Light`, `GridVertex`, `Ribbon`,
  `Rings`, `CurveView`, `world::Drawn`, `batch::*`. They go with
  `binder/src/legacy/` (same gate retirement); removing them now would break
  the checks.
- Remaining C in the renderer path: `tr_image_jpg.c` + libjpeg (JPEG
  *writing* for screenshots and AVI; Rust has a decoder, no encoder) and
  `sdl_glimp.c`/`sdl_gamma.c` (context creation). Both platform-boundary;
  JPEG encoding to Rust is a candidate small slice.

### Milestone 6: Full Verification (2026-12-23, Opus)

All on the product build (`tools/build.sh` -> `dist/`, Rust renderer) at
commit 0fd2923 plus docs. Executed; nothing below is assumed.

| Check | Result |
|---|---|
| `./tools/sanity.py` (full, 10 steps) | **clean** |
| `check-rust-guardrails.py source` / `artifact` | **ok** (211 exported, 92 imported seams; 86 retired; size 2.57 of 2.75 MB; 445 host imports) |
| `python3 -m unittest discover tools/tests` | **ok** (116 tests, 6 skipped) |
| `renderer-scenes --negative-test` (two runs + faults vs committed golden) | **PASS**: 55/55 identical to the bit across runs, 55/55 golden, every fault caught |
| `renderer-scenes --baseline-dist harness/out/c-dist` (corrected C) | **55/55** at full size |
| Corpus S1 demo, S2 ffa, S3 ffa-shouse, S4 ctf, S5 lifecycle, S6 netsched (`harness/corpus/session.py run`, gate-cache goldens v2) | **pass** |
| Corpus S7 scenes | **fail, only `portal-far`** (gate-cache golden is the C double draw; corpus bump is the operator's) |
| Corpus S8 synthvm | qvm-opcodes pass; virtual-clock **fails one subcheck** ("normal play did not observe real wall-clock stall", max delta 18 ms < 130 ms). Identical failure on the C-renderer build and on Neon's untouched main-era C build: pre-existing on this host, not the renderer |
| Smoke menu / `--map aggressor` / `--timedemo` | **pass** (0.039 / 0.819 / 0.754 non-black) |
| Seeded playback, seed 1337, 20 samples | **pass**, 0 ledger differences, 20 screenshot pairs |
| 61 per-slice checks rooted in `idt3-render`/`idt3-formats` (run as the gate would, binder built without `IDT3_PRODUCT_BUILD`, i.e. with `legacy-renderer`) | **61/61 pass** |
| `check-review-triggers.py --range main` | 36 findings to review (mostly `&mut` draw state in `scene3d.rs`; 27% of `rust/render` names match some C name, mostly generic). Heuristic, not proof; not acted on |

Screenshots: `docs/images/rust-renderer-menu.jpg` (62 KB),
`docs/images/rust-renderer-aggressor.jpg` (95 KB), both from the product's
smoke runs, shown in `README.md`.

Not run: `python3 -m loop evaluate` / `gate-regress` (loop is paused and
must not be resumed; those write loop state). CI itself (needs a push to a
PR; the branch is pushed).

Harness note: Playwright `TargetClosedError` flakes hit about one in four
browser runs today (more under load); every flaky run was rerun and the
rerun is what is reported. `/tmp` (3.9 GB tmpfs, mostly other sessions'
files) filled once during the check sweep; the sweep was rerun with its
scratch under `harness/out/sweep/`.

## Decisions for Ryan (open)

1. **Retire the renderer slice checks** (40 reference the legacy seams by
   name) into `renderer-scenes`/the corpus with `--allow-gate-changes`, then
   delete `binder/src/legacy/`, `binder/legacy-seams.toml`, the
   `renderergl2/*_rust.c` shims, and the binder-only `rust/render` items
   listed under M5. Until then the legacy code builds only for those checks.
2. **Corpus S7 golden for `portal-far`**: bump the corpus and re-record so
   S7 takes the corrected single draw (proof under M5). Recording S7 from
   the frozen reference would bring the bug back; record it from a build
   with the corrected `tr_main.c` (or the Rust product, by your call).
3. **Deferred features** (M4): anaglyph stereo / `RE_SetColorMask` and the
   debug overlays (`r_showtris`, `r_shownormals`, `r_showImages`,
   `r_speeds`, `r_measureOverdraw`) are missing from the product after the
   flip. Recommended: accept for now, port later.
4. **Post chain dropped for parity** (M4): HDR/SSAO/shadow maps/cubemaps
   never ran on WebGL2 in the C build. A new feature if wanted.
5. **Sprite lighting quirk kept** (M3): `rgbGen lightingDiffuse` on sprites
   reads the stale lighting of the entity slot, as C does. Alternative:
   light sprites from the grid (changes `explosions`, a visible change).
6. **`cg_shadows 3` scene**: add the scratch `shadows` scene to
   `renderer-scenes` (needs the entity record's `shadowPlane` field).
7. S8 `virtual-clock` wall-clock subcheck fails on this host for every
   build, C included: worth a look at the check's timing assumption.

### Screenshot white discs: root cause + why tests passed (2026-12-23)

The three flat white circles in the aggressor screenshot are health
powerup bubbles, not smoke. Reproduced at `--map aggressor
--wait-frames 1200`: the C baseline build renders the identical white
discs at the same frame. With `--full` (complete OpenArena assets)
the Rust build renders green health crosses inside translucent
bubbles. Root cause is asset coverage, not the renderer: smoke
defaults to the minimal harness pack, which lacks the health-bubble
textures (`textures/effects/smallhelth`, `mediumhelth`, `megahelth`
and envmaps; console shows R_FindImageFile warnings), so both
renderers fall back to the white default texture. The product
screenshot has been regenerated with `--full`; left/right
comparisons are in `docs/images/compare-aggressor-*.jpg`.

Why the gate passed this but caught portal-far at 1.14%: portal-far
was a *difference* between Rust and the C golden/baseline in a
fixed-camera pixel comparison (tolerance 0.5% of pixels off by >16),
so it failed. The white discs are *identical* in Rust, C, and the
golden, because all three load the same harness pack; a differential
check cannot flag a defect present in its own reference. Coverage:
`explosions` scene covers smokePuff/shotgunSmokePuff/hasteSmokePuff
sprites and `items` covers health models, but with harness-pack
textures missing their goldens encode the white fallback as correct.
Smoke itself only asserts booted + non-black fraction; it has no
pixel compare, so the screenshot was never checked against anything.
Visual inspection missed it because the comparison made was Rust vs
C at the same frame ("same picture, smoke puffs") — true, and exactly
why it looked fine; nobody compared against full assets.

Gate improvement (proposed, exact spec; tolerances unchanged):
1. Add health/effect textures to the harness pack closure in
   `tools/make-harness-pack.py` (smallhelth/mediumhelth/megahelth,
   envmap* cross textures, oafx shells), then re-record goldens;
   `items`/`powerup-shells`/`explosions` then encode real textures.
2. Add renderer-scenes scene `health-bubbles`: three SPRITE/model
   health pickups (small/medium/mega) at fixed camera, fault =
   one missing; or extend `items` fault to drop a health model.
3. PR screenshots must be `--full` and ship left/right C-vs-Rust
   comparisons from checks for human review.

Gate improvement done (2026-12-23, same branch): closure seeds in
tools/make-harness-pack.py now include kept-model/skin embedded
names and game-module/menu strings, to a fixpoint; pack 29.6MB to
44.9MB, 330 files added, none removed, zero R_FindImageFile
warnings in renderer-scenes. health-bubbles scene added (56
scenes), genmap substitutes never fill health/envmap pictures, and
goldens re-recorded: 7 scenes changed (aggressor-fight, beams,
explosions, fog-above, items, marks, powerup-shells), each now
encoding real textures; Rust vs C baseline still differs only in
portal-far (uncorrected C double draw). Left/right comparison
screenshots in docs/images/compare-*.jpg.
