"""Generates scripted sessions for the material-catalog oracle: pack shaders
across several configurations plus targeted torture suites for stage
collapsing, vertex lighting, lightmap atlas texcoords, implicit materials,
fonts, remapping, handle limits, and draw sorting."""
import re
import zipfile
from pathlib import Path


def bstr(text: str | bytes) -> str:
    raw = text.encode("latin-1") if isinstance(text, str) else text
    return f"{len(raw)} {raw.decode('latin-1')}"


# 12 parse floats: ignoreDstAlpha genNormalMaps parallaxMapping baseNormalX
# baseNormalY baseParallax baseSpecular baseGloss pbr sunShadows greyscale
# detailTextures
# 9 finish ints: normalMapping specularMapping deluxeMapping vertexLight
# uiFullScreen mergeLightmaps sunlightMode printShaders permedia2
STOCK_PARSE = "1 0 1 1 1 0.05 0.04 0.3 0 1 0 1"
STOCK_FINISH = "1 1 1 0 0 1 0 0 0"


def collect_pack_scripts(dist: Path) -> tuple[list[tuple[str, bytes]], list[str]]:
    """Read every scripts/*.shader from dist/baseoa/*.pk3 and extract top-level
    shader names in deterministic order. Nothing from packs is committed."""
    files: dict[str, bytes] = {}
    base = dist / "baseoa"
    for pk3 in sorted(base.glob("*.pk3")):
        with zipfile.ZipFile(pk3) as zf:
            for info in sorted(zf.infolist(), key=lambda i: i.filename.lower()):
                low = info.filename.lower()
                if low.startswith("scripts/") and low.endswith(".shader") and not info.is_dir():
                    name = info.filename.split("/", 1)[1]
                    if "/" not in name:
                        files[name] = zf.read(info)
    file_list = sorted(files.items(), key=lambda kv: kv[0].lower())

    names: list[str] = []
    seen: set[str] = set()
    # Simple brace-depth extractor for top-level shader names.
    tok_re = re.compile(r'//[^\n]*|/\*.*?\*/|"[^"]*"|\{|\}|[^\s{}"]+', re.S)
    for _, raw in file_list:
        text = raw.decode("latin-1")
        depth = 0
        pending = None
        for m in tok_re.finditer(text):
            t = m.group(0)
            if t.startswith("//") or t.startswith("/*"):
                continue
            if t == "{":
                if depth == 0 and pending:
                    key = pending.lower()
                    if key not in seen and len(pending) < 60:
                        seen.add(key)
                        names.append(pending)
                depth += 1
                pending = None
            elif t == "}":
                depth = max(0, depth - 1)
                pending = None
            elif depth == 0:
                pending = t.strip('"')
    return file_list, names


class Session:
    def __init__(self, label: str, ext_mode: int, settings: str, atlas: str):
        self.label = label
        self.ext_mode = ext_mode
        self.settings = settings
        self.atlas = atlas
        self.files: list[tuple[str, bytes]] = []
        self.ops: list[str] = []

    def add_file(self, name: str, text: str | bytes):
        raw = text.encode("latin-1") if isinstance(text, str) else text
        self.files.append((name, raw))

    def op(self, line: str):
        self.ops.append(line)

    def render(self) -> str:
        out = [
            f"SESSION {self.label} {self.ext_mode}",
            f"SETTINGS {self.settings}",
            f"ATLAS {self.atlas}",
            f"FILES {len(self.files)}",
        ]
        for fname, raw in self.files:
            out.append(f"FILE {fname} {len(raw)}\n{raw.decode('latin-1')}")
        out.append(f"OPS {len(self.ops)}")
        out.extend(self.ops)
        out.append("END_SESSION")
        return "\n".join(out) + "\n"


def collapse_script() -> str:
    long61 = "a" * 52 + "hasnh_x12"  # 61 chars -> +_nh = 63, pop -> 62
    long62 = "b" * 53 + "bothn_x12"  # 62 chars -> +_nh = 63 ("_"), pop -> 62
    long63 = "c" * 54 + "hass_1234"  # 63 chars -> +_s = 63 (clipped)
    return f"""
collapse/lm_first_src_dst {{
    {{ map $lightmap }}
    {{ map textures/wall/hasnh_hass.tga
       blendFunc GL_DST_COLOR GL_ZERO }}
}}
collapse/lm_first_zero_src {{
    {{ map $lightmap }}
    {{ map textures/wall/hasn_plain.tga
       blendFunc GL_ZERO GL_SRC_COLOR }}
}}
collapse/lm_first_nonfilter {{
    {{ map $lightmap }}
    {{ map textures/wall/bothn_hass.tga
       blendFunc add }}
}}
collapse/explicit_pbr {{
    {{ map textures/pbr/diff.tga
       tcMod scroll 0.5 0.25 }}
    {{ stage normalParallaxMap
       map textures/pbr/norm_exp.tga
       normalScale 0.7 1.3 0.08 }}
    {{ stage specularMap
       map textures/pbr/spec_exp.tga
       specularScale 0.8 0.6 0.4 0.9 }}
    {{ map $lightmap
       blendFunc filter }}
}}
collapse/explicit_normal_then_second {{
    {{ map textures/pbr/diff2.tga }}
    {{ stage normalMap
       map textures/pbr/n1.tga
       normalScale 2 3 }}
    {{ stage normalParallaxMap
       map textures/pbr/n2.tga
       normalScale 4 5 0.2 }}
    {{ stage specularMap
       map textures/pbr/s1.tga }}
    {{ stage specularMap
       map textures/pbr/s2.tga }}
    {{ map $lightmap
       blendFunc filter }}
    {{ map $lightmap
       blendFunc GL_ZERO GL_SRC_COLOR }}
}}
collapse/auto_nh_and_s {{
    {{ map textures/auto/hasnh_hass.tga
       rgbGen vertexLit }}
}}
collapse/auto_bothn_prefers_nh {{
    {{ map textures/auto/bothn.tga
       rgbGen exactVertexLit }}
}}
collapse/auto_n_only {{
    {{ map textures/auto/hasn.tga
       rgbGen lightingDiffuse }}
}}
collapse/auto_none {{
    {{ map textures/auto/plain.tga
       rgbGen lightingDiffuse }}
}}
collapse/auto_trunc_paths {{
    {{ map {long61}.tga
       rgbGen vertexLit }}
}}
collapse/auto_trunc_62 {{
    {{ map {long62}.tga
       rgbGen vertexLit }}
}}
collapse/auto_trunc_63 {{
    {{ map {long63}.tga
       rgbGen vertexLit }}
}}
collapse/multi_diffuse_lm {{
    {{ map textures/m/d1.tga }}
    {{ map textures/m/d2.tga
       blendFunc filter }}
    {{ map textures/m/d3.tga
       blendFunc add }}
    {{ map $lightmap
       blendFunc filter }}
}}
collapse/deformed_skips_collapse {{
    deformVertexes wave 100 sin 0 5 0 0.5
    {{ map textures/d/base.tga }}
    {{ stage normalMap
       map textures/d/n.tga }}
    {{ stage specularMap
       map textures/d/s.tga }}
    {{ map $lightmap
       blendFunc filter }}
}}
collapse/fog_fade_skips_collapse {{
    {{ map textures/f/a.tga
       blendFunc add }}
    {{ map textures/f/b.tga
       blendFunc add }}
    {{ map $lightmap
       blendFunc filter }}
}}
collapse/alpha_spec_skips {{
    {{ map textures/a/spec.tga
       alphaGen lightingSpecular }}
    {{ map $lightmap
       blendFunc filter }}
}}
collapse/alpha_portal_skips {{
    {{ map textures/a/port.tga
       alphaGen portal 512 }}
    {{ map $lightmap
       blendFunc filter }}
}}
collapse/only_normal_becomes_fog {{
    {{ stage normalMap
       map textures/only/n.tga }}
    {{ stage specularMap
       map textures/only/s.tga }}
}}
collapse/sunlight_lm_opaque {{
    {{ map $lightmap }}
}}
collapse/sunlight_lm_filter {{
    {{ map $lightmap
       blendFunc filter }}
}}
collapse/sunlight_lm_add {{
    {{ map $lightmap
       blendFunc add }}
}}
collapse/diffuse_lit_with_lm_and_parallax {{
    {{ map textures/over/hasnh.tga
       rgbGen lightingDiffuse
       tcGen environment }}
    {{ map $lightmap
       blendFunc filter }}
}}
collapse/diffuse_lit_tcmod {{
    {{ map textures/over/plain.tga
       rgbGen lightingDiffuse
       tcMod rotate 30 }}
}}
collapse/diffuse_lit_plain {{
    {{ map textures/over/plain2.tga
       rgbGen lightingDiffuse }}
}}
collapse/attribs_bulge {{
    deformVertexes bulge 2 3 4
    {{ map textures/v/b.tga }}
}}
collapse/attribs_sprite {{
    deformVertexes autoSprite
    {{ map textures/v/s.tga
       tcGen vector ( 1 0 0 ) ( 0 1 0 ) }}
}}
collapse/attribs_env_vertex_alpha {{
    {{ map textures/v/e.tga
       tcGen environment
       alphaGen vertex }}
}}
collapse/fog_surface {{
    surfaceparm fog
    fogparms ( 0.2 0.4 0.6 ) 256
}}
collapse/sky_surface {{
    skyparms env/test 256 -
}}
collapse/white_diffuse_lit {{
    {{ map $whiteimage
       rgbGen lightingDiffuse }}
}}
collapse/video_diffuse_lit {{
    {{ videoMap intro.roq
       rgbGen lightingDiffuse }}
}}
"""


def vertex_light_script() -> str:
    return """
vl/opaque_rank_lm_vs_tex {
    { map $lightmap }
    { map textures/vl/good.tga
      blendFunc filter }
}
vl/opaque_rank_penalties {
    { map textures/vl/env_mod.tga
      tcGen environment
      tcMod scroll 1 1
      rgbGen entity }
    { map textures/vl/clean.tga
      rgbGen identity }
}
vl/opaque_tie_keeps_first {
    { map textures/vl/first.tga
      rgbGen identity }
    { map textures/vl/second.tga
      rgbGen identityLighting }
}
vl/nonopaque_lm_first {
    sort blend
    { map $lightmap
      blendFunc add }
    { map textures/vl/coil.tga
      blendFunc add }
}
vl/nonopaque_crossfade_entity {
    { map textures/vl/cf1.tga
      blendFunc blend
      rgbGen oneMinusEntity }
    { map textures/vl/cf2.tga
      blendFunc blend
      rgbGen entity }
}
vl/nonopaque_crossfade_sawtooth {
    { map textures/vl/st1.tga
      blendFunc blend
      rgbGen wave sawtooth 0 1 0 1 }
    { map textures/vl/st2.tga
      blendFunc blend
      rgbGen wave inversesawtooth 0 1 0 1 }
}
vl/nonopaque_crossfade_inv_sawtooth {
    { map textures/vl/st3.tga
      blendFunc blend
      rgbGen wave inversesawtooth 0 1 0 1 }
    { map textures/vl/st4.tga
      blendFunc blend
      rgbGen wave sawtooth 0 1 0 1 }
}
vl/empty_stage0_active_stage1 {
    { blendFunc add }
    { map textures/vl/after_empty.tga
      blendFunc add }
}
vl/empty_stage0_opaque {
    { rgbGen identity }
    { map textures/vl/after_empty_op.tga }
}
vl/normal_stage0_diffuse_stage1 {
    { stage normalMap
      map textures/vl/n0.tga }
    { map textures/vl/d1.tga }
}
vl/detail_culled_to_one {
    { map textures/vl/base.tga }
    { map textures/vl/det.tga
      detail
      blendFunc filter }
}
"""


def atlas_script() -> str:
    return """
atlas/lm_transform {
    { map $lightmap
      tcMod transform 1 0 0 1 2 4 }
    { map textures/a/base.tga
      blendFunc filter }
}
atlas/lm_env_ok {
    { map $lightmap
      tcGen environment
      tcMod scroll 0.1 0.2 }
}
atlas/lm_env_full {
    { map $lightmap
      tcGen environment
      tcMod rotate 1
      tcMod rotate 2
      tcMod rotate 3
      tcMod rotate 4 }
}
atlas/ext_lm_prepend {
    { map textures/a/ext.tga
      tcGen lightmap
      tcMod scale 2 3 }
}
atlas/ext_lm_full {
    { map textures/a/extfull.tga
      tcGen lightmap
      tcMod scale 1 1
      tcMod scale 2 2
      tcMod scale 3 3
      tcMod scale 4 4 }
}
"""


def catalog_script() -> str:
    return """
flareShader {
    { map textures/flares/flare_tex.tga
      blendFunc add }
    { map textures/flares/flare_tex2.tga
      blendFunc blend }
}
cat/sort_portal {
    portal
    { map textures/c/p.tga }
}
cat/sort_frac_a {
    sort 5.5
    { map textures/c/fa.tga }
}
cat/sort_frac_b {
    sort 5.5
    { map textures/c/fb.tga }
}
cat/sort_nearest {
    sort nearest
    { map textures/c/n.tga }
}
cat/remap_src {
    { map textures/c/src.tga }
    { map $lightmap
      blendFunc filter }
}
cat/remap_dst {
    { map textures/c/dst.tga }
}
cat/fatal_shader {
    { map textures/c/bad.tga
      tcMod rotate 1
      tcMod rotate 2
      tcMod rotate 3
      tcMod rotate 4
      tcMod rotate 5 }
}
cat/unusable_shader {
    { map textures/c/missing_tex.tga }
}
"""


def generate(out_path: Path, dist: Path) -> dict[str, int]:
    pack_files, pack_names = collect_pack_scripts(dist)
    sessions: list[Session] = []

    # 1. Pack shaders under stock Rend2 settings
    s = Session("pack_stock", 0, f"{STOCK_PARSE} {STOCK_FINISH}", "4 0 4 4")
    for fname, raw in pack_files:
        s.add_file(fname, raw)
    s.op("INIT")
    for idx, name in enumerate(pack_names):
        lm = [-1, -4, -3, -2, 0, 1, 5, -5][idx % 8]
        real_lm = lm if lm < 0 else (idx % 16)
        s.op(f"FIND {bstr(name)} {lm} {idx % 2} {real_lm}")
    s.op("LIST 0")
    s.op("LIST 1")
    s.op("DUMP_ALL")
    sessions.append(s)

    # 2. Pack shaders under vertexLight + deluxe + sunlight + PBR + no detail + printShaders
    s = Session(
        "pack_vertex_light",
        0,
        "0 1 1 0.5 2 0.1 0.2 0.7 1 1 0.25 0 1 1 1 1 0 1 1 1 0",
        "4 1 4 4",
    )
    for fname, raw in pack_files:
        s.add_file(fname, raw)
    s.op("INIT")
    for idx, name in enumerate(pack_names):
        lm = [0, -1, -3, 1][idx % 4]
        s.op(f"FIND {bstr(name)} {lm} 1 {idx % 12}")
    s.op("DUMP_ALL")
    sessions.append(s)

    # 3. Pack shaders under vertexLight + uiFullScreen (disables VL) + no normal/spec/deluxe
    s = Session(
        "pack_ui_fullscreen",
        0,
        f"{STOCK_PARSE} 0 0 0 1 1 0 0 0 0",
        "2 1 0 0",
    )
    for fname, raw in pack_files:
        s.add_file(fname, raw)
    s.op("INIT")
    for idx, name in enumerate(pack_names[:160]):
        s.op(f"FIND {bstr(name)} {[-1, 0, -4][idx % 3]} 1 0")
    s.op("DUMP_ALL")
    sessions.append(s)

    # 4. Pack shaders under permedia2 (triggers VL even with vertexLight=0)
    s = Session(
        "pack_permedia2",
        0,
        f"{STOCK_PARSE} 1 1 0 0 0 0 0 0 1",
        "2 0 0 0",
    )
    for fname, raw in pack_files:
        s.add_file(fname, raw)
    s.op("INIT")
    for idx, name in enumerate(pack_names[:120]):
        s.op(f"FIND {bstr(name)} {[0, -1][idx % 2]} 1 0")
    s.op("DUMP_ALL")
    sessions.append(s)

    # 5. CollapseStagesToGLSL / Lightall torture suite (with sunlight & deluxe on, and off)
    collapse_names = [
        "collapse/lm_first_src_dst", "collapse/lm_first_zero_src", "collapse/lm_first_nonfilter",
        "collapse/explicit_pbr", "collapse/explicit_normal_then_second",
        "collapse/auto_nh_and_s", "collapse/auto_bothn_prefers_nh", "collapse/auto_n_only",
        "collapse/auto_none", "collapse/auto_trunc_paths", "collapse/auto_trunc_62",
        "collapse/auto_trunc_63", "collapse/multi_diffuse_lm", "collapse/deformed_skips_collapse",
        "collapse/fog_fade_skips_collapse", "collapse/alpha_spec_skips", "collapse/alpha_portal_skips",
        "collapse/only_normal_becomes_fog", "collapse/sunlight_lm_opaque", "collapse/sunlight_lm_filter",
        "collapse/sunlight_lm_add", "collapse/diffuse_lit_with_lm_and_parallax",
        "collapse/diffuse_lit_tcmod", "collapse/diffuse_lit_plain", "collapse/attribs_bulge",
        "collapse/attribs_sprite", "collapse/attribs_env_vertex_alpha", "collapse/fog_surface",
        "collapse/sky_surface", "collapse/white_diffuse_lit", "collapse/video_diffuse_lit",
    ]
    for label, parse, finish, atlas in [
        ("collapse_full", "1 1 1 0.8 1.2 0.07 0.05 0.4 0 1 0 1", "1 1 1 0 0 0 1 0 0", "4 1 0 0"),
        ("collapse_noparallax", "1 0 0 1 1 0.05 0.04 0.3 1 1 0 1", "1 1 0 0 0 0 0 0 0", "4 0 0 0"),
        ("collapse_nonorm_nospec", "1 0 1 1 1 0.05 0.04 0.3 0 1 0 1", "0 0 1 0 0 0 1 0 0", "4 1 0 0"),
    ]:
        s = Session(label, 0, f"{parse} {finish}", atlas)
        s.add_file("collapse.shader", collapse_script())
        s.op("INIT")
        for name in collapse_names:
            s.op(f"FIND {bstr(name)} 0 1 0")
            s.op(f"FIND {bstr(name)} -1 1 -1")
        s.op("DUMP_ALL")
        sessions.append(s)

    # 6. VertexLightingCollapse torture suite
    vl_names = [
        "vl/opaque_rank_lm_vs_tex", "vl/opaque_rank_penalties", "vl/opaque_tie_keeps_first",
        "vl/nonopaque_lm_first", "vl/nonopaque_crossfade_entity", "vl/nonopaque_crossfade_sawtooth",
        "vl/nonopaque_crossfade_inv_sawtooth", "vl/empty_stage0_active_stage1",
        "vl/empty_stage0_opaque", "vl/normal_stage0_diffuse_stage1", "vl/detail_culled_to_one",
    ]
    s = Session("vertex_light_torture", 0, "1 0 1 1 1 0.05 0.04 0.3 0 1 0 0 1 1 1 1 0 0 0 0 0", "2 0 0 0")
    s.add_file("vl.shader", vertex_light_script())
    s.op("INIT")
    for name in vl_names:
        s.op(f"FIND {bstr(name)} 0 1 0")
        s.op(f"FIND {bstr(name)} -1 1 -1")
    s.op("DUMP_ALL")
    sessions.append(s)

    # 7. FixFatLightmapTexCoords torture suite (deluxe off & on)
    atlas_names = ["atlas/lm_transform", "atlas/lm_env_ok", "atlas/lm_env_full", "atlas/ext_lm_prepend", "atlas/ext_lm_full"]
    for label, deluxe in [("atlas_nodeluxe", 0), ("atlas_deluxe", 1)]:
        s = Session(label, 0, f"{STOCK_PARSE} 1 1 1 0 0 1 0 0 0", f"4 {deluxe} 4 2")
        s.add_file("atlas.shader", atlas_script())
        s.op("INIT")
        for idx, real_lm in enumerate([0, 1, 2, 5, 11, 17]):
            lm = idx % 4
            for name in atlas_names:
                s.op(f"FIND {bstr(name)} {lm} 1 {real_lm}")
        for name in atlas_names:
            s.op(f"FIND {bstr(name)} -1 1 -1")
        s.op("DUMP_ALL")
        sessions.append(s)

    # 8. Implicit materials, fonts, externals, catalog ops, remap, sorting, errors
    # 8a: all external shaders missing -> sunflare falls back to dlightImage
    s = Session("externals_missing", 1, f"{STOCK_PARSE} 1 1 1 0 0 0 0 0 0", "2 0 0 0")
    s.op("INIT")
    s.op("DUMP_ALL")
    sessions.append(s)

    # 8b: flareShader defined, sunflare missing -> sunflare borrows flareShader image;
    #     plus full implicit/font/catalog/remap/sorting/limit tests!
    s = Session("catalog_full", 2, "1 1 1 1 1 0.05 0.04 0.3 0 1 0 1 1 1 1 0 0 0 0 1 0", "3 1 0 0")
    s.add_file("cat.shader", catalog_script())
    s.op("INIT")
    # Implicit raw images in all 5 lighting modes + missing caching + mip vs nomip
    for lm in [-1, -3, -4, -2, 0, 1, 9, -6]:
        s.op(f"FIND {bstr('textures/raw/hasnh_hass.tga')} {lm} 1 {lm}")
    s.op(f"FIND {bstr('textures/raw/nomip_pic.tga')} -4 0 -4")
    s.op(f"FIND {bstr('textures/raw/missing_raw.tga')} -1 1 -1")
    # Second lookup with different lm must hit cached defaulted entry without requesting image again!
    s.op(f"FIND {bstr('textures/raw/missing_raw.tga')} 0 1 0")
    # Empty name
    s.op(f"FIND {bstr('')} -1 1 -1")
    # Public registration APIs
    s.op(f"REG {bstr('textures/ui/btn.tga')}")
    s.op(f"REG_NOMIP {bstr('textures/ui/icon.tga')}")
    s.op(f"REG_LM {bstr('textures/raw/lm_reg.tga')} 0")
    s.op(f"REG {bstr('textures/ui/missing_ui.tga')}")
    s.op(f"REG_NOMIP {bstr('cat/unusable_shader')}")
    s.op(f"REG_LM {bstr('cat/unusable_shader')} 0")
    # Name >= MAX_QPATH (64 bytes)
    s.op(f"REG {bstr('x' * 64)}")
    s.op(f"REG_NOMIP {bstr('y' * 64)}")
    s.op(f"REG_LM {bstr('z' * 64)} 0")
    # Fonts / RegisterShaderFromImage (preserves extension, lm >= numLm -> WHITEIMAGE)
    s.op(f"REG_IMG {bstr('fonts/fontImage_0_24.tga')} -4 {bstr('fonts/fontImage_0_24.tga')} 40")
    s.op(f"REG_IMG {bstr('fonts/fontImage_0_24.tga')} -4 {bstr('fonts/fontImage_0_24.tga')} 40")
    s.op(f"REG_IMG {bstr('fonts/fontImage_1_24.tga')} 9 {bstr('fonts/hasn_font.tga')} 03")
    s.op(f"REG_IMG {bstr('fonts/lit_font.tga')} -1 {bstr('fonts/hasnh_hass.tga')} 03")
    # Sorting ties & fractional sorts
    for name in ["cat/sort_nearest", "cat/sort_frac_a", "cat/sort_portal", "cat/sort_frac_b"]:
        s.op(f"FIND {bstr(name)} -1 1 -1")
    # Fatal error leaves catalog clean
    s.op(f"FIND {bstr('cat/fatal_shader')} -1 1 -1")
    # Find loaded (newest-first, extension strip, case-insensitive, missing)
    s.op(f"FIND_LOADED {bstr('TEXTURES/RAW/HASNH_HASS.JPG')}")
    s.op(f"FIND_LOADED {bstr('fonts/fontImage_0_24.tga')}")
    s.op(f"FIND_LOADED {bstr('never/existed')}")
    s.op(f"FIND_LOADED {bstr('')}")
    # Handle range check
    s.op("HANDLE -1")
    s.op("HANDLE 0")
    s.op("HANDLE 3")
    s.op("HANDLE 9999")
    # Remapping: multi-lightmap, lazy register, timeOffset, self-remap, missing, defaulted
    s.op(f"FIND {bstr('cat/remap_src')} 0 1 0")
    s.op(f"FIND {bstr('cat/remap_src')} 1 1 1")
    s.op(f"REMAP {bstr('cat/remap_src.tga')} {bstr('cat/remap_dst')} 1 {bstr('12.5')}")
    s.op(f"REMAP {bstr('cat/remap_src')} {bstr('cat/remap_src')} 0")
    s.op(f"REMAP {bstr('cat/remap_src')} {bstr('cat/remap_dst')} 1 {bstr('-0x1.8p2')}")
    s.op(f"REMAP {bstr('textures/raw/lazy_from.tga')} {bstr('textures/raw/lazy_to.tga')} 1 {bstr('3.25')}")
    s.op(f"REMAP {bstr('textures/raw/missing_from')} {bstr('cat/remap_dst')} 0")
    s.op(f"REMAP {bstr('cat/remap_src')} {bstr('textures/raw/missing_to')} 0")
    s.op(f"REMAP {bstr('cat/unusable_shader')} {bstr('cat/remap_dst')} 0")
    s.op(f"REMAP {bstr('')} {bstr('cat/remap_dst')} 0")
    s.op(f"REMAP {bstr('a' * 65)} {bstr('cat/remap_dst')} 0")
    s.op("LIST 0")
    s.op("LIST 1")
    s.op("DUMP_ALL")
    sessions.append(s)

    # 9. MAX_SHADERS capacity boundary (16,384 entries -> 16,385th warns & returns 0)
    s = Session("max_shaders_cap", 1, f"{STOCK_PARSE} 0 0 0 0 0 0 0 0 0", "0 0 0 0")
    s.op("INIT")
    # INIT creates 7 entries: <default>, <stencil shadow>, projectionShadow,
    # flareShader, sun, defaulted gfx/2d/sunflare, fallback gfx/2d/sunflare.
    # Add 16,378 more missing shaders (all sort=SS_FOG=7.0 so SortNewShader is O(1)):
    # 16,377 succeed (reaching 16,384), 16,378th hits MAX_SHADERS!
    for i in range(16378):
        s.op(f"FIND {bstr(f'missing_cap_{i}')} -1 1 -1")
    s.op("HANDLE 16383")
    s.op("HANDLE 16384")
    sessions.append(s)

    text = "".join(sess.render() for sess in sessions) + "END\n"
    out_path.write_text(text, encoding="latin-1")
    return {
        "sessions": len(sessions),
        "pack_files": len(pack_files),
        "pack_shaders": len(pack_names),
        "ops": sum(len(sess.ops) for sess in sessions),
    }
