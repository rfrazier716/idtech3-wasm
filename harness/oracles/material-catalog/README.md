# Material catalog: Rust against tr_shader.c

Fix-plan 6.8 (unlinked renderer slice 2: completing materials). Both sides run
the same scripted catalog sessions across the pack's `.shader` files and
targeted torture suites, printing every asset request, console message, handle,
sorted insertion position, compiled material pass (`generic` vs `lightall` and
all texture bundles), vertex attributes, fog pass, draw path, remap link, time
offset, and `shaderlist` output. Every line has to be equal.

```sh
.venv/bin/python harness/oracles/material-catalog/check.py --negative-test
```

- **C:** `driver.c` includes the unchanged `engine/code/renderergl2/tr_shader.c`
  and runs `CreateInternalShaders`, `CreateExternalShaders`, `R_FindShaderEx`,
  `RE_RegisterShader`, `RE_RegisterShaderNoMip`, `RE_RegisterShaderLightMap`,
  `RE_RegisterShaderFromImage`, `R_FindShaderByName`, `R_GetShaderByHandle`,
  `R_RemapShader`, and `R_ShaderList_f`. Built with `emcc` to Wasm and run in
  `node`.
- **Rust:** `dump.rs` runs `render::material::catalog::Catalog` and
  `render::material::compile` natively (the renderer is not cut over yet, so
  this oracle checks the Rust source against C, not the shipped Wasm build).
  `check.py` writes its temporary `Cargo.toml` into `--out`.

## Sessions

| Session | What it covers |
|---|---|
| `pack_stock` | All `.shader` scripts in the pack under stock Rend2 settings (`r_normalMapping`, `r_specularMapping`, `r_deluxeMapping`, `r_mergeLightmaps`, `r_parallaxMapping`), queried across `LIGHTMAP_NONE`, `LIGHTMAP_2D`, `LIGHTMAP_BY_VERTEX`, `LIGHTMAP_WHITEIMAGE`, valid lightmap pages, out-of-range positive lightmap, and invalid negative lightmap (`-5`); `shaderlist` unsorted and sorted |
| `pack_vertex_light` | Pack scripts with `r_vertexLight 1`, `r_uiFullScreen 0`, `worldDeluxeMapping 1`, `r_sunlightMode 1`, `r_pbr 1`, `r_detailTextures 0`, `r_printShaders 1` |
| `pack_ui_fullscreen` | Pack scripts with `r_vertexLight 1` and `r_uiFullScreen 1` (disables vertex-light collapse), with `r_normalMapping`/`r_specularMapping`/`r_deluxeMapping` off |
| `pack_permedia2` | Pack scripts with `GLHW_PERMEDIA2` (triggers vertex-light collapse even when `r_vertexLight 0`) |
| `collapse_full`, `collapse_noparallax`, `collapse_nonorm_nospec` | `CollapseStagesToGLSL` and `CollapseStagesToLightall`: leading lightmap swap for both filter blend orders, explicit `normalMap`/`normalParallaxMap`/`specularMap`, automatic `_nh`/`_n`/`_s` companion lookup and 63-byte path truncation, multi-diffuse `usedLightmap`, deformed/fog-fade/specular-alpha/portal-alpha skip, normal-only collapsing to `SS_FOG`, `r_sunlightMode`, `rgbGen lightingDiffuse` second-pass override, `ComputeVertexAttribs`, `fogPass`, `DrawPath::Sky` |
| `vertex_light_torture` | `VertexLightingCollapse`: opaque stage ranking penalties and ties, `LIGHTMAP_NONE` vs lightmap `rgbGen`, non-opaque stage-0 lightmap swap, `oneMinusEntity` and sawtooth/inverse-sawtooth cross-fades, empty stage-0 slots, normalMap stage-0 + diffuse stage-1, detail-culled single stage, missing-lightmap warning after collapse |
| `atlas_nodeluxe`, `atlas_deluxe` | `FixFatLightmapTexCoords`: `TMOD_TRANSFORM` shift scaling, `TCGEN_ENVIRONMENT_MAPPED` append and 4-tcMod overflow warning, external `TCGEN_LIGHTMAP` prepend and 4-tcMod overflow warning, deluxe-map page halving, negative `lightmapIndex` no-op |
| `externals_missing`, `catalog_full` | Internal `<default>` and `<stencil shadow>`, external `projectionShadow`/`flareShader`/`sun`/`gfx/2d/sunflare` (with `flareShader` fog-fade clear and depth-test disable, and `sunflare` fallback to `flareShader` or `*dlight`), implicit raw-image materials for all 5 lighting modes, missing-image caching, `RE_RegisterShader*` returning `0` on defaulted entries, `MAX_QPATH` rejection, `RE_RegisterShaderFromImage` (font pages keeping `.tga` extension and `lm >= numLightmaps -> LIGHTMAP_WHITEIMAGE`), `R_FindShaderByName` newest-first lookup, `R_GetShaderByHandle` bounds check, `R_RemapShader` multi-lightmap remap / lazy registration / self-remap / `timeOffset` / warnings, `SortNewShader` stability and insertion index, fatal `5 tcMods` leaving catalog clean |
| `max_shaders_cap` | Filling the catalog to `MAX_SHADERS` (16,384) and verifying the 16,385th entry warns and returns handle `0` |

## Negative test

`--negative-test` runs `dump.rs` with 31 injected faults and requires every one
to change the output:

- 13 ignored configuration settings (`r_normalMapping`, `r_specularMapping`,
  `r_deluxeMapping`, `r_parallaxMapping`, `r_vertexLight`, `r_uiFullScreen`,
  `r_mergeLightmaps`, `r_sunlightMode`, `r_printShaders`, `permedia2`,
  `worldDeluxeMapping`, `r_pbr`, `r_detailTextures`) plus halved atlas columns;
- 16 spoiled compilation/catalog behaviors (`fogPass` equal / less-or-equal,
  `DrawPath::Sky`, `ATTR_TANGENT`, `ATTR_LIGHTDIRECTION`, `ATTR_LIGHTCOORD`,
  `ATTR_COLOR`, `GLS_DEPTHTEST_DISABLE`, `lightall` lightmap pass,
  `LIGHTDEF_USE_TCGEN_AND_TCMOD`, `LIGHTDEF_USE_PARALLAXMAP`, `R_RemapShader`,
  `timeOffset`, `sortedShaders` draw order, `RE_RegisterShader*` returning
  defaulted handle instead of `0`, `RE_RegisterShaderFromImage` stripping
  extensions);
- a do-nothing catalog stub returning handle `0` and an empty catalog for every
  operation.
