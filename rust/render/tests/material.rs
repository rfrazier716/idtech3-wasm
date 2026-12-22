//! Reading definitions: what packs depend on although it looks like a mistake.
//! harness/oracles/material-parse compares everything with C.
use render::material::*;
use render::{Definition, Outcome, Settings, Surroundings};

fn read(text: &str) -> Definition {
    Definition::read(
        text.as_bytes(),
        b"m",
        &Settings::default(),
        &Surroundings::default(),
    )
}

fn stage(lines: &str) -> Stage {
    let definition = read(&format!("{{ {{\nmap a\n{lines}\n}} }}"));
    definition.material.stages.into_iter().next().unwrap()
}

fn notes(definition: &Definition) -> Vec<&str> {
    definition
        .notes
        .iter()
        .map(|note| std::str::from_utf8(&note.text).unwrap())
        .collect()
}

#[test]
fn an_ordinary_material() {
    let definition = read(
        "{\nqer_editorimage x\nsurfaceparm nomarks\ncull none\n\
         {\nmap a.tga\nrgbGen const ( 1 0.5 0 )\n}\n\
         {\nclampmap b.tga\nblendFunc add\ntcMod scroll 1 -2\n}\n}",
    );
    let material = &definition.material;
    assert_eq!(definition.outcome, Outcome::Usable);
    assert_eq!(definition.notes, []);
    assert_eq!(
        (material.sides, material.surface_flags, material.sort),
        (Sides::Both, 0x20, sort::OPAQUE)
    );
    let [first, second] = &material.stages[..] else {
        panic!()
    };
    assert_eq!(
        (first.color, first.writes_depth),
        (Color::Constant([255, 127, 0]), true)
    );
    assert_eq!(
        (second.blend, second.writes_depth),
        ([Some(Factor::One); 2], false)
    );
    assert_eq!(second.motions, [Motion::Scroll([1.0, -2.0])]);
    assert_eq!(second.pictures, [Picture::File(1)]);
    assert!(
        matches!(&definition.requests[1], Request::Picture { name, clamp: true, .. } if name == b"b.tga")
    );
}

#[test]
fn a_mistake_in_a_line_is_noted_and_the_rest_goes_on() {
    let definition = read("{\ncull sideways\nsort\n{\nmap a\nrgbGen what\ntcGen\n}\n}");
    assert_eq!(definition.outcome, Outcome::Usable);
    assert_eq!(
        notes(&definition),
        [
            "WARNING: invalid cull parm 'sideways' in shader 'm'\n",
            "WARNING: missing sort parameter in shader 'm'\n",
            "WARNING: unknown rgbGen parameter 'what' in shader 'm'\n",
            "WARNING: missing texgen parm in shader 'm'\n",
        ]
    );
}

#[test]
fn an_unusable_material_keeps_what_was_read() {
    // Skins draw it nevertheless
    let definition =
        read("{\nq3map_sun 0 0 2 3 0 90\ncull none\n{\nmap a\nblendfunc add\nwhat\n}\n}");
    assert_eq!(definition.outcome, Outcome::Unusable);
    assert_eq!(
        notes(&definition),
        ["WARNING: unknown parameter 'what' in shader 'm'\n"]
    );
    let material = &definition.material;
    assert_eq!((material.sides, material.sort), (Sides::Both, sort::OPAQUE));
    // Blending is decided at the end of the stage
    assert_eq!(
        (material.stages[0].blend, material.stages[0].color),
        ([None; 2], Color::Unset)
    );
    assert_eq!(definition.changes.sun.unwrap().light, [0.0, 0.0, 3.0]);
}

#[test]
fn without_stages_only_skies_and_fog_are_usable() {
    assert_eq!(read("{ }").outcome, Outcome::Unusable);
    assert_eq!(read("{ }").notes, []);
    let fog = read("{ surfaceparm fog\n}");
    assert_eq!(
        (fog.outcome, fog.material.sort),
        (Outcome::Usable, sort::FOG)
    );
    let sky = read("{ skyparms env/x 0 -\n}");
    assert_eq!(
        (sky.outcome, sky.material.sort),
        (Outcome::Usable, sort::SKY)
    );
    let sky = sky.material.sky.unwrap();
    assert_eq!((sky.cloud_height, sky.near_box), (512.0, None));
    assert_eq!(sky.far_box.unwrap()[5], Picture::File(5));
    // Not complete, so no sky
    assert_eq!(read("{ skyparms env/x 0\n}").outcome, Outcome::Unusable);
}

#[test]
fn a_short_line_takes_the_next_with_it() {
    let definition = read("{ q3gl2_tonemap 1 2\ncull none\nsort 8\n{ map a\n} }");
    assert_eq!(
        (definition.material.sides, definition.material.sort),
        (Sides::Front, sort::UNDERWATER)
    );
}

#[test]
fn words_that_are_missing_leave_the_values_of_the_line_before() {
    let wave = stage("rgbGen wave square 1 2 3 4\nrgbGen entity\nrgbGen wave noise 9").color;
    let expected = Wave {
        shape: Some(WaveShape::Noise),
        base: 9.0,
        amplitude: 2.0,
        phase: 3.0,
        frequency: 4.0,
    };
    assert_eq!(wave, Color::Wave(expected));
    assert_eq!(
        stage("blendfunc blend\nblendfunc GL_ZERO").blend,
        [Some(Factor::Zero), Some(Factor::OneMinusSourceAlpha)]
    );
    assert_eq!(stage("rgbGen wave").color, Color::Wave(Wave::default()));
}

#[test]
fn motions_and_deforms_with_a_mistake_take_up_a_place() {
    assert_eq!(
        stage("tcMod what\ntcMod scale 1").motions,
        [Motion::Nothing; 2]
    );
    let text = "{ deformVertexes what\ndeformVertexes text9\ndeformVertexes move 1\ndeformVertexes autosprite\n}";
    let definition = read(text);
    assert_eq!(
        definition.material.deforms,
        [Deform::Nothing, Deform::Text(0), Deform::Nothing]
    );
    assert_eq!(
        *notes(&definition).last().unwrap(),
        "WARNING: MAX_SHADER_DEFORMS in 'm'\n"
    );
}

#[test]
fn a_fifth_motion_ends_the_session() {
    let definition = read(&format!(
        "{{ {{ map a\n{}}} }}",
        "tcMod rotate 1\n".repeat(5)
    ));
    assert_eq!(
        definition.outcome,
        Outcome::Fatal(b"ERROR: too many tcMod stages in shader 'm'".to_vec())
    );
}

#[test]
fn texture_motions_are_read_twice() {
    assert_eq!(
        stage("tcMod \"scroll 1\" \"2 3\"").motions,
        [Motion::Scroll([1.0, 2.0])]
    );
}

#[test]
fn blending_decides_about_depth_color_and_order() {
    // One and zero is no blending at all
    let opaque = stage("blendfunc GL_ONE GL_ZERO");
    assert_eq!((opaque.blend, opaque.writes_depth), ([None; 2], true));
    assert_eq!(stage("").color, Color::FullLighting);
    assert_eq!(stage("blendfunc filter").color, Color::Full);
    assert_eq!(stage("rgbGen identity").alpha, Alpha::Implied);
    let sort = |lines: &str| read(&format!("{{ {{ map a\n{lines}\n}} }}")).material.sort;
    assert_eq!(sort("blendfunc add"), sort::BLENDED);
    assert_eq!(sort("depthwrite\nblendfunc add"), sort::SEE_THROUGH);
    // A stage without a picture is not drawn, but its blending counts
    let definition = read("{ { blendfunc add\n} { map b\nblendfunc add\n} }");
    assert_eq!(
        (definition.material.stages.len(), definition.material.sort),
        (1, sort::BLENDED)
    );
}

#[test]
fn what_is_missing_is_found_by_reading_twice() {
    let text = b"{ sort 6\n{ map a\nanimMap 5 b c\nmap d\n}\nsort 8\n}";
    let read = |missing| {
        let around = Surroundings {
            missing,
            ..Surroundings::default()
        };
        Definition::read(text, b"m", &Settings::default(), &around)
    };
    let whole = read(&[]);
    assert_eq!(whole.requests.len(), 4);
    assert_eq!(
        whole.material.stages[0].pictures,
        [Picture::File(3), Picture::File(2)]
    );
    let broken = read(&[2]);
    assert_eq!(broken.outcome, Outcome::Unusable);
    assert_eq!(broken.requests, whole.requests[..3]);
    assert_eq!(broken.material.sort, sort::BANNER);
    // The first picture is gone, and with it the stage
    assert_eq!(read(&[1]).material.stages, []);
}

#[test]
fn bytes_start_over_but_do_not_go_below_zero() {
    assert_eq!(
        stage("rgbGen const ( -1 2 0.5 )").color,
        Color::Constant([0, 254, 127])
    );
    assert_eq!(stage("alphaGen const 1.5").alpha, Alpha::Constant(126));
}

#[test]
fn names_of_sky_pictures_are_cut_off() {
    let definition = read(&format!("{{ skyparms {} 1 -\n}}", "s".repeat(57)));
    let Request::Picture { name, .. } = &definition.requests[0] else {
        panic!()
    };
    assert_eq!(name.len(), 63);
    assert_eq!(
        notes(&definition)[0],
        "Com_sprintf: Output length 64 too short, require 65 bytes.\n"
    );
}

#[test]
fn settings_count() {
    let text = b"{ fogparms ( 1 0 0 ) 5\n{ map a\nblendfunc GL_DST_ALPHA GL_ZERO\ndetail\n} \
                 { map b\nstage bumpParallaxMap\nclampmap c\nspecularExponent 6\n} }";
    let read = |settings: &Settings| {
        Definition::read(text, b"m", settings, &Surroundings::default()).material
    };
    let stock = read(&Settings::default());
    assert_eq!(stock.stages[0].blend, [None; 2]);
    assert_eq!(stock.stages[1].holds, Content::Normals);
    assert_eq!(stock.stages[1].reflectance[3], Shine::GlossOfExponent(6.0));
    assert_eq!(stock.fog.color, [1.0, 0.0, 0.0]);
    let other = read(&Settings {
        ignore_screen_alpha: false,
        parallax: true,
        metallic: true,
        greyscale: 1.0,
        ..Settings::default()
    });
    assert_eq!(
        other.stages[0].blend,
        [Some(Factor::DestinationAlpha), Some(Factor::Zero)]
    );
    assert_eq!(other.stages[1].holds, Content::NormalsAndHeight);
    assert_eq!(
        other.stages[1].reflectance[0],
        Shine::SmoothnessOfExponent(6.0)
    );
    assert_eq!(other.fog.color, [0.2126; 3]);
    assert_eq!(
        read(&Settings {
            details: false,
            ..Settings::default()
        })
        .stages
        .len(),
        1
    );
}
