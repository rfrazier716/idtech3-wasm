//! Unit tests for material compilation, implicit materials, catalog handles,
//! draw sorting, and remapping.
use render::material::catalog::{Catalog, Handle};
use render::material::compile::{
    AssetFound, AssetQuery, AtlasLayout, DrawPath, FinishSettings, FogPass, ImageFlags, ImageKind,
    ImageMeta, LightSource, Lighting, PassProgram, TextureRef,
};
use render::material::{Color, Factor, FogFade, Mapping, Motion, sort};
use render::{MaterialLibrary, ScriptSet};

fn library(script: &[u8]) -> MaterialLibrary {
    let mut set = ScriptSet::default();
    if !script.is_empty() {
        set.add(script).unwrap();
    }
    set.into_library()
}

fn ok_lookup(mut next_id: u32) -> impl FnMut(AssetQuery<'_>) -> Option<AssetFound> {
    move |query| match query {
        AssetQuery::Image { name, kind, flags } => {
            if name.windows(7).any(|w| w == b"missing") {
                return None;
            }
            if kind == ImageKind::NormalHeight && name.ends_with(b"_nh") {
                return name
                    .windows(5)
                    .any(|w| w == b"hasnh" || w == b"bothn")
                    .then(|| {
                        let id = next_id;
                        next_id += 1;
                        AssetFound::Image(ImageMeta {
                            id,
                            name: name.to_vec(),
                            flags,
                        })
                    });
            }
            if kind == ImageKind::Normal && name.ends_with(b"_n") {
                return name
                    .windows(4)
                    .any(|w| w == b"hasn")
                    .or_else(|| name.windows(5).any(|w| w == b"bothn"))
                    .then(|| {
                        let id = next_id;
                        next_id += 1;
                        AssetFound::Image(ImageMeta {
                            id,
                            name: name.to_vec(),
                            flags,
                        })
                    });
            }
            if kind == ImageKind::ColorAlpha && flags.contains(ImageFlags::NO_LIGHT_SCALE) {
                return name.windows(4).any(|w| w == b"hass").then(|| {
                    let id = next_id;
                    next_id += 1;
                    AssetFound::Image(ImageMeta {
                        id,
                        name: name.to_vec(),
                        flags,
                    })
                });
            }
            let id = next_id;
            next_id += 1;
            Some(AssetFound::Image(ImageMeta {
                id,
                name: name.to_vec(),
                flags,
            }))
        }
        AssetQuery::Video { name } => {
            if name.windows(7).any(|w| w == b"missing") {
                return None;
            }
            let id = next_id;
            next_id += 1;
            Some(AssetFound::Video(id))
        }
    }
}

trait BoolOr {
    fn or_else(self, f: impl FnOnce() -> bool) -> bool;
}

impl BoolOr for bool {
    fn or_else(self, f: impl FnOnce() -> bool) -> bool {
        self || f()
    }
}

#[test]
fn builtins_stencil_shadow_and_sunflare_fallback() {
    let scripts = library(
        b"flareShader {\n\
            { map textures/flare.tga\n blendFunc add }\n\
          }\n",
    );
    let settings = FinishSettings::default();
    let atlas = AtlasLayout::default();
    let mut lookup = |q: AssetQuery<'_>| match q {
        AssetQuery::Image {
            name: b"gfx/2d/sunflare",
            ..
        } => None,
        other => ok_lookup(10)(other),
    };
    let (cat, _notes) = Catalog::open(&scripts, &settings, &atlas, &mut lookup).unwrap();
    let b = cat.builtins();

    assert_eq!(b.default, Handle::DEFAULT);
    assert_eq!(b.stencil_shadow.raw(), 1);
    let shadow = cat.entry(b.stencil_shadow);
    assert_eq!(shadow.material.sort, sort::STENCIL_SHADOW);
    assert_eq!(shadow.material.fog_pass, FogPass::None);
    assert_eq!(shadow.material.passes.len(), 1);

    // flareShader clears fog_fade and disables depth test
    let flare = cat.entry(b.flare);
    assert!(!flare.defaulted);
    assert_eq!(flare.material.passes[0].fog_fade, FogFade::Nothing);
    assert!(!flare.material.passes[0].depth_test);

    // Missing sunflare borrows flareShader's diffuse image
    let sf = cat.entry(b.sun_flare);
    assert!(!sf.defaulted);
    assert_eq!(
        sf.material.passes[0].diffuse.pictures,
        flare.material.passes[0].diffuse.pictures
    );
}

#[test]
fn collapse_swaps_leading_lightmap_and_discovers_companions() {
    let scripts = library(
        b"wall/brick {\n\
            { map $lightmap }\n\
            { map textures/wall/bothn_hass.tga\n blendFunc filter }\n\
          }\n",
    );
    let mut settings = FinishSettings::default();
    settings.parse.parallax = true;
    let atlas = AtlasLayout {
        lightmap_count: 2,
        has_deluxemaps: true,
        cols: 0,
        rows: 0,
    };
    let (mut cat, _) = Catalog::open(&scripts, &settings, &atlas, ok_lookup(1)).unwrap();

    let res = cat
        .find(
            b"wall/brick",
            0,
            true,
            &scripts,
            &settings,
            &atlas,
            ok_lookup(100),
        )
        .unwrap();
    let entry = cat.entry(res.handle);
    assert_eq!(entry.material.passes.len(), 1);
    let pass = &entry.material.passes[0];
    let PassProgram::Lit(lit) = &pass.program else {
        panic!("expected lightall pass");
    };
    assert_eq!(lit.source, Some(LightSource::Lightmap));
    assert!(lit.uses_parallax);
    assert!(lit.lightmap.is_some());
    assert!(lit.deluxemap.is_some());
    assert!(lit.normal.is_some());
    assert!(lit.specular.is_some());
    assert!(entry.material.vertex_needs.tangent);
    assert!(entry.material.vertex_needs.light_direction);
    assert!(entry.material.vertex_needs.lightcoord);
}

#[test]
fn diffuse_lit_second_pass_overrides_lightall_flags() {
    let scripts = library(
        b"weird/lit {\n\
            { map textures/hasnh.tga\n rgbGen lightingDiffuse\n tcGen environment }\n\
            { map $lightmap\n blendFunc filter }\n\
          }\n",
    );
    let mut settings = FinishSettings::default();
    settings.parse.parallax = true;
    let atlas = AtlasLayout {
        lightmap_count: 1,
        has_deluxemaps: false,
        cols: 0,
        rows: 0,
    };
    let (mut cat, _) = Catalog::open(&scripts, &settings, &atlas, ok_lookup(1)).unwrap();

    let res = cat
        .find(
            b"weird/lit",
            0,
            true,
            &scripts,
            &settings,
            &atlas,
            ok_lookup(100),
        )
        .unwrap();
    let pass = &cat.entry(res.handle).material.passes[0];
    let PassProgram::Lit(lit) = &pass.program else {
        panic!("expected lightall pass");
    };
    // Quirk: C's final lightingDiffuse loop overwrites LIGHTDEF_USE_LIGHTMAP
    // and LIGHTDEF_USE_PARALLAXMAP with LIGHTDEF_USE_LIGHT_VECTOR | TCGEN_AND_TCMOD
    assert_eq!(lit.source, Some(LightSource::LightVector));
    assert!(lit.uses_texcoords);
    assert!(!lit.uses_parallax);
    assert!(lit.lightmap.is_some());
    assert!(lit.normal.is_some());
}

#[test]
fn vertex_lighting_collapse_respects_ui_fullscreen_and_warns_missing_lightmap() {
    let scripts = library(
        b"wall/vl {\n\
            { map $lightmap }\n\
            { map textures/vl.tga\n blendFunc filter }\n\
          }\n",
    );
    let atlas = AtlasLayout {
        lightmap_count: 2,
        has_deluxemaps: false,
        cols: 0,
        rows: 0,
    };

    let mut settings = FinishSettings {
        vertex_light: true,
        ..Default::default()
    };
    let (mut cat, _) = Catalog::open(&scripts, &settings, &atlas, ok_lookup(1)).unwrap();
    let res = cat
        .find(
            b"wall/vl",
            0,
            true,
            &scripts,
            &settings,
            &atlas,
            ok_lookup(100),
        )
        .unwrap();
    let pass = &cat.entry(res.handle).material.passes[0];
    assert_eq!(pass.color, Color::VertexExact);
    assert!(
        res.notes
            .iter()
            .any(|n| n.developer && n.text.windows(18).any(|w| w == b"no lightmap stage!"))
    );

    // When ui_fullscreen is on, vertex_light is suppressed
    settings.ui_fullscreen = true;
    let (mut cat2, _) = Catalog::open(&scripts, &settings, &atlas, ok_lookup(1)).unwrap();
    let res2 = cat2
        .find(
            b"wall/vl",
            0,
            true,
            &scripts,
            &settings,
            &atlas,
            ok_lookup(100),
        )
        .unwrap();
    let pass2 = &cat2.entry(res2.handle).material.passes[0];
    assert_ne!(pass2.color, Color::VertexExact);
    assert!(res2.notes.is_empty());
}

#[test]
fn atlas_texcoords_scale_append_and_prepend_transforms() {
    let scripts = library(
        b"atlas/env {\n\
            { map $lightmap\n tcGen environment }\n\
          }\n\
          atlas/ext {\n\
            { map textures/ext.tga\n tcGen lightmap\n tcMod scale 2 3 }\n\
          }\n",
    );
    let settings = FinishSettings {
        merge_lightmaps: true,
        sunlight_mode: false,
        ..Default::default()
    };
    let atlas = AtlasLayout {
        lightmap_count: 2,
        has_deluxemaps: false,
        cols: 4,
        rows: 2,
    };
    let (mut cat, _) = Catalog::open(&scripts, &settings, &atlas, ok_lookup(1)).unwrap();

    let env = cat
        .find_with_atlas(
            b"atlas/env",
            0,
            true,
            5,
            &scripts,
            &settings,
            &atlas,
            ok_lookup(100),
        )
        .unwrap();
    let env_motions = &cat.entry(env.handle).material.passes[0].diffuse.motions;
    assert_eq!(
        env_motions,
        &[Motion::Transform {
            matrix: [[0.25, 0.0], [0.0, 0.5]],
            shift: [0.25, 0.5]
        }]
    );

    let ext = cat
        .find_with_atlas(
            b"atlas/ext",
            0,
            true,
            5,
            &scripts,
            &settings,
            &atlas,
            ok_lookup(200),
        )
        .unwrap();
    let ext_motions = &cat.entry(ext.handle).material.passes[0].diffuse.motions;
    assert_eq!(ext_motions.len(), 2);
    assert_eq!(
        ext_motions[0],
        Motion::Transform {
            matrix: [[4.0, 0.0], [0.0, 2.0]],
            shift: [-1.0, -1.0]
        }
    );
}

#[test]
fn implicit_2d_and_font_registration_and_remapping() {
    let scripts = library(
        b"sky/test {\n skyparms env/a 256 -\n }\n\
          mat/target {\n { map textures/t.tga }\n }\n",
    );
    let settings = FinishSettings::default();
    let atlas = AtlasLayout {
        lightmap_count: 2,
        has_deluxemaps: false,
        cols: 0,
        rows: 0,
    };
    let (mut cat, _) = Catalog::open(&scripts, &settings, &atlas, ok_lookup(1)).unwrap();

    // 2D implicit shader gets BLENDED sort, no depth test, src_alpha/one_minus_src_alpha
    let ui = cat
        .register_2d_nomip(
            b"gfx/hud/icon.tga",
            &scripts,
            &settings,
            &atlas,
            ok_lookup(100),
        )
        .unwrap();
    let ui_entry = cat.entry(ui.handle);
    assert_eq!(ui_entry.material.sort, sort::BLENDED);
    assert!(!ui_entry.material.passes[0].depth_test);
    assert_eq!(
        ui_entry.material.passes[0].blend,
        [Some(Factor::SourceAlpha), Some(Factor::OneMinusSourceAlpha)]
    );

    // Font page keeps `.tga` extension and deduplicates on second call
    let font_meta = ImageMeta {
        id: 500,
        name: b"fonts/fontImage_0_24.tga".to_vec(),
        flags: ImageFlags::CLAMP,
    };
    let f1 = cat.register_from_image(
        b"fonts/fontImage_0_24.tga",
        Lighting::TwoD.to_raw(),
        font_meta.clone(),
        &settings,
        &atlas,
        ok_lookup(600),
    );
    let f2 = cat.register_from_image(
        b"fonts/fontImage_0_24.tga",
        Lighting::TwoD.to_raw(),
        font_meta,
        &settings,
        &atlas,
        ok_lookup(700),
    );
    assert_eq!(f1.handle, f2.handle);
    assert_eq!(cat.entry(f1.handle).name, b"fonts/fontImage_0_24.tga");
    assert_eq!(
        cat.entry(f1.handle).material.passes[0].diffuse.pictures,
        vec![TextureRef::Image(500)]
    );

    // Sky uses DrawPath::Sky
    let sky = cat
        .find(
            b"sky/test",
            -1,
            true,
            &scripts,
            &settings,
            &atlas,
            ok_lookup(800),
        )
        .unwrap();
    assert_eq!(cat.entry(sky.handle).material.draw_path, DrawPath::Sky);

    // Remapping redirects all lightmap variants of a name and sets time_offset
    let s0 = cat
        .find(
            b"textures/wall.tga",
            0,
            true,
            &scripts,
            &settings,
            &atlas,
            ok_lookup(900),
        )
        .unwrap()
        .handle;
    let s1 = cat
        .find(
            b"textures/wall.tga",
            1,
            true,
            &scripts,
            &settings,
            &atlas,
            ok_lookup(950),
        )
        .unwrap()
        .handle;
    assert_ne!(s0, s1);

    let (notes, _, _) = cat
        .remap(
            b"textures/wall",
            b"mat/target",
            Some(b"4.5"),
            &scripts,
            &settings,
            &atlas,
            ok_lookup(1000),
        )
        .unwrap();
    // Lazy registration inside remap uses lightmap 0, so a script without
    // $lightmap emits the developer warning.
    assert_eq!(notes.len(), 1);
    assert!(notes[0].developer);
    assert!(
        notes[0]
            .text
            .windows(18)
            .any(|w| w == b"no lightmap stage!")
    );
    let target = cat.find_loaded(b"mat/target");
    assert_eq!(cat.effective(s0), target);
    assert_eq!(cat.effective(s1), target);
    assert_eq!(cat.entry(target).time_offset, 4.5);

    // Remapping to self clears the remap on the target handle
    let _ = cat
        .remap(
            b"mat/target",
            b"mat/target",
            None,
            &scripts,
            &settings,
            &atlas,
            ok_lookup(1100),
        )
        .unwrap();
    assert_eq!(cat.entry(target).remapped, None);

    // Capacity limit returns Handle::DEFAULT with a warning
    let (mut small, _) =
        Catalog::open_with_capacity(8, &scripts, &settings, &atlas, ok_lookup(1200)).unwrap();
    let mut hit_warning = false;
    for i in 0..5 {
        let name = format!("textures/fill_{i}.tga");
        let res = small
            .find(
                name.as_bytes(),
                -1,
                true,
                &scripts,
                &settings,
                &atlas,
                ok_lookup(1300 + i),
            )
            .unwrap();
        if res
            .notes
            .iter()
            .any(|n| n.text.windows(11).any(|w| w == b"MAX_SHADERS"))
        {
            assert_eq!(res.handle, Handle::DEFAULT);
            hit_warning = true;
        }
    }
    assert!(hit_warning);
}

#[test]
fn only_normal_stage_becomes_fog_sort_and_draw_order_is_stable() {
    let scripts = library(
        b"only/norm {\n\
            { stage normalMap\n map textures/n.tga }\n\
          }\n\
          ord/a { sort 6\n { map textures/a.tga } }\n\
          ord/b { sort 6\n { map textures/b.tga } }\n",
    );
    let settings = FinishSettings::default();
    let atlas = AtlasLayout::default();
    let (mut cat, _) = Catalog::open(&scripts, &settings, &atlas, ok_lookup(1)).unwrap();

    let norm = cat
        .find(
            b"only/norm",
            -1,
            true,
            &scripts,
            &settings,
            &atlas,
            ok_lookup(100),
        )
        .unwrap();
    assert!(cat.entry(norm.handle).material.passes.is_empty());
    assert_eq!(cat.entry(norm.handle).material.sort, sort::FOG);
    assert_eq!(cat.entry(norm.handle).material.fog_pass, FogPass::None);

    let a = cat
        .find(
            b"ord/a",
            -1,
            true,
            &scripts,
            &settings,
            &atlas,
            ok_lookup(200),
        )
        .unwrap();
    let b = cat
        .find(
            b"ord/b",
            -1,
            true,
            &scripts,
            &settings,
            &atlas,
            ok_lookup(300),
        )
        .unwrap();
    assert!(cat.entry(a.handle).sorted_index < cat.entry(b.handle).sorted_index);
    assert_eq!(
        cat.entry(b.handle).sorted_index,
        cat.entry(a.handle).sorted_index + 1
    );
    assert_eq!(cat.draw_order()[cat.entry(a.handle).sorted_index], a.handle);
    assert_eq!(cat.draw_order()[cat.entry(b.handle).sorted_index], b.handle);
    // Implicit diffuse mapping defaults to Surface
    assert_eq!(
        cat.entry(a.handle).material.passes[0].diffuse.mapping,
        Mapping::Surface
    );
}
