# Renderer Cutover Progress (`render-cutover-neon`)

Campaign owner: Neon (outside eval loop, branch `render-cutover-neon`).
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
