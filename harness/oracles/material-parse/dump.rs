//! Reads definitions of materials with rust/render and prints what came out,
//! in the numbers of the C renderer. Counterpart of driver.c, where the
//! arguments and the format of CASES are described; check.py builds both.
//!
//! usage: dump CASES [FAULT]
//! A fault spoils one thing on the way in or out, to show that the comparison
//! notices. 0 changes nothing. The last one is a parser that does nothing.
use std::fmt::Write;

use formats::script::condense;
use render::material::*;
use render::{Definition, Outcome, Settings, Surroundings};

fn numbers(out: &mut String, values: &[f32]) {
    for value in values {
        match value.is_nan() {
            true => out.push_str(" nan"),
            false => write!(out, " {:08x}", value.to_bits()).unwrap(),
        }
    }
}

fn wave(out: &mut String, wave: &Wave, shape: bool) {
    if shape {
        let number = match wave.shape {
            None => 0,
            Some(WaveShape::Sine) => 1,
            Some(WaveShape::Square) => 2,
            Some(WaveShape::Triangle) => 3,
            Some(WaveShape::Sawtooth) => 4,
            Some(WaveShape::InverseSawtooth) => 5,
            Some(WaveShape::Noise) => 6,
        };
        write!(out, " shape{number}").unwrap();
    }
    numbers(out, &[wave.base, wave.amplitude, wave.phase, wave.frequency]);
}

fn picture(out: &mut String, picture: &Picture) {
    match picture {
        Picture::Substitute => out.push_str(" substitute"),
        Picture::White => out.push_str(" white"),
        Picture::Lightmap => out.push_str(" lightmap"),
        Picture::Deluxemap => out.push_str(" deluxemap"),
        Picture::File(number) => write!(out, " file{number}").unwrap(),
        Picture::Video(number) => write!(out, " video{number}").unwrap(),
    }
}

/// The formulas of `Shine`.
fn shine(shine: &Shine) -> f32 {
    match *shine {
        Shine::Plain(value) => value,
        Shine::GlossOfExponent(e) => ((e + 2.0).log2() - 1.0) / 12.0,
        Shine::GlossOfRoughness(r) => (1.0 / r).log2() / 3.0,
        Shine::SmoothnessOfExponent(e) => 1.0 - ((2.0 / (f64::from(e) + 2.0)) as f32).powf(0.25),
        Shine::SmoothnessOfGloss(g) => 1.0 - (-3.0 * g).exp2(),
    }
}

fn factor(factor: Option<Factor>) -> u32 {
    match factor {
        None => 0,
        Some(Factor::Zero) => 1,
        Some(Factor::One) => 2,
        Some(Factor::OtherColor) => 3,
        Some(Factor::OneMinusOtherColor) => 4,
        Some(Factor::SourceAlpha) => 5,
        Some(Factor::OneMinusSourceAlpha) => 6,
        Some(Factor::DestinationAlpha) => 7,
        Some(Factor::OneMinusDestinationAlpha) => 8,
        Some(Factor::SourceAlphaSaturate) => 9,
    }
}

fn content(content: Content) -> u32 {
    match content {
        Content::Color => 0,
        Content::Normals => 1,
        Content::NormalsAndHeight => 2,
        Content::Reflectance => 3,
    }
}

fn stage(out: &mut String, stage: &Stage) {
    out.push_str("stage pictures");
    stage.pictures.iter().for_each(|shown| picture(out, shown));
    out.push_str("\n speed");
    numbers(out, &[stage.pictures_per_second]);
    if let Some(video) = stage.video {
        write!(out, "\n video {video}").unwrap();
    }
    let (light, detail) = (u8::from(stage.is_light), u8::from(stage.detail));
    write!(out, "\n light {light} holds {} detail {detail}", content(stage.holds)).unwrap();
    let color = match stage.color {
        Color::Unset => 0,
        Color::FullLighting => 1,
        Color::Full => 2,
        Color::Entity => 3,
        Color::EntityInverse => 4,
        Color::VertexExact => 5,
        Color::Vertex => 6,
        Color::VertexExactLit => 7,
        Color::VertexLit => 8,
        Color::VertexInverse => 9,
        Color::Wave(_) => 10,
        Color::LitByGrid => 11,
        Color::Constant(_) => 13,
    };
    write!(out, "\n color {color}").unwrap();
    match &stage.color {
        Color::Wave(color) => wave(out, color, true),
        Color::Constant([r, g, b]) => write!(out, " {r} {g} {b}").unwrap(),
        _ => {}
    }
    let alpha = match stage.alpha {
        Alpha::Full => 0,
        Alpha::Implied => 1,
        Alpha::Entity => 2,
        Alpha::EntityInverse => 3,
        Alpha::Vertex => 4,
        Alpha::VertexInverse => 5,
        Alpha::Highlight => 6,
        Alpha::Wave(_) => 7,
        Alpha::Portal => 8,
        Alpha::Constant(_) => 9,
    };
    write!(out, "\n alpha {alpha}").unwrap();
    match &stage.alpha {
        Alpha::Wave(alpha) => wave(out, alpha, true),
        Alpha::Constant(alpha) => write!(out, " {alpha}").unwrap(),
        _ => {}
    }
    out.push_str("\n mapping ");
    match stage.mapping {
        Mapping::Lightmap => out.push('2'),
        Mapping::Surface => out.push('3'),
        Mapping::Reflection => out.push('4'),
        Mapping::World(directions) => {
            out.push('6');
            numbers(out, directions.as_flattened());
        }
    }
    for motion in &stage.motions {
        out.push_str("\n motion ");
        match motion {
            Motion::Nothing => out.push('0'),
            Motion::Transform { matrix, shift } => {
                out.push('1');
                numbers(out, matrix.as_flattened());
                numbers(out, shift);
            }
            Motion::Turbulence(turbulence) => {
                out.push('2');
                wave(out, turbulence, false);
            }
            Motion::Scroll(speed) => {
                out.push('3');
                numbers(out, speed);
            }
            Motion::Scale(scale) => {
                out.push('4');
                numbers(out, scale);
            }
            Motion::Stretch(stretch) => {
                out.push('5');
                wave(out, stretch, true);
            }
            Motion::Rotate(speed) => {
                out.push('6');
                numbers(out, &[*speed]);
            }
            Motion::Entity => out.push('7'),
        }
    }
    let test = match stage.alpha_test {
        None => 0,
        Some(AlphaTest::AboveZero) => 0x1000_0000,
        Some(AlphaTest::BelowHalf) => 0x2000_0000,
        Some(AlphaTest::HalfAndUp) => 0x4000_0000,
    };
    // Both factors have the numbers of the first; the second has no
    // "saturate", and its colors and alphas are in the same order
    let bits = factor(stage.blend[0])
        | second_factor(stage.blend[1]) << 4
        | u32::from(stage.writes_depth) << 8
        | u32::from(stage.equal_depth) << 17
        | test;
    let fade = match stage.fog_fade {
        FogFade::Nothing => 0,
        FogFade::Color => 1,
        FogFade::Both => 2,
        FogFade::Alpha => 3,
    };
    write!(out, "\n bits {bits:08x} fade {fade}\n normal").unwrap();
    numbers(out, &stage.normal_scale);
    out.push_str("\n reflectance");
    numbers(out, &stage.reflectance.each_ref().map(shine));
    out.push('\n');
}

fn second_factor(second: Option<Factor>) -> u32 {
    assert_ne!(second, Some(Factor::SourceAlphaSaturate));
    factor(second)
}

fn material(out: &mut String, material: &Material, usable: bool) {
    let usable = u8::from(usable);
    write!(out, "usable {usable} explicit {usable} portal {}", u8::from(material.portal)).unwrap();
    numbers(out, &[material.portal_range]);
    let sides = match material.sides {
        Sides::Front => 0,
        Sides::Back => 1,
        Sides::Both => 2,
    };
    writeln!(
        out,
        " cull {sides} raised {} mergeable {} nomip {} nopicmip {} surface {:x} contents {:x} time {:016x}",
        u8::from(material.raised),
        u8::from(material.mergeable),
        u8::from(material.single_size),
        u8::from(material.full_detail),
        material.surface_flags,
        material.content_flags,
        if material.last_moment.is_nan() { 0x7ff8 << 48 } else { material.last_moment.to_bits() }
    )
    .unwrap();
    out.push_str("fog");
    numbers(out, &material.fog.color);
    numbers(out, &[material.fog.opaque_at]);
    out.push('\n');
    if let Some(sky) = &material.sky {
        out.push_str("sky");
        numbers(out, &[sky.cloud_height]);
        for sides in [&sky.far_box, &sky.near_box] {
            match sides {
                Some(sides) => sides.iter().for_each(|side| picture(out, side)),
                None => out.push_str(&" none".repeat(6)),
            }
        }
        out.push('\n');
    }
    for deform in &material.deforms {
        out.push_str("deform ");
        match deform {
            Deform::Nothing => out.push('0'),
            Deform::Wave { spread, wave: moved } => {
                out.push('1');
                numbers(out, &[*spread]);
                wave(out, moved, true);
            }
            Deform::Normals { amplitude, frequency } => {
                out.push('2');
                numbers(out, &[*amplitude, *frequency]);
            }
            Deform::Bulge { width, height, speed } => {
                out.push('3');
                numbers(out, &[*width, *height, *speed]);
            }
            Deform::Move { by, wave: moved } => {
                out.push('4');
                numbers(out, by);
                wave(out, moved, true);
            }
            Deform::Shadow => out.push('5'),
            Deform::Sprite => out.push('6'),
            Deform::LongSprite => out.push('7'),
            Deform::Text(line) => write!(out, "{}", 8 + line).unwrap(),
        }
        out.push('\n');
    }
    material.stages.iter().for_each(|one| stage(out, one));
    out.push_str("sort");
    numbers(out, &[material.sort]);
    out.push('\n');
}

/// Bytes as characters, so that any name can be printed.
fn latin(bytes: &[u8]) -> String {
    bytes.iter().map(|&byte| char::from(byte)).collect()
}

fn print(out: &mut String, definition: &Definition) {
    match &definition.outcome {
        Outcome::Fatal(text) => writeln!(out, "fatal 1 {}", latin(text)).unwrap(),
        outcome => material(out, &definition.material, *outcome == Outcome::Usable),
    }
    let WorldChanges { sun, sun_shadow, exposure, cloud_height } = &definition.changes;
    if let Some(Sun { light, angles }) = sun {
        let [around, up] = angles.map(f64::from);
        let direction = [around.cos() * up.cos(), around.sin() * up.cos(), up.sin()];
        out.push_str("sun");
        numbers(out, light);
        numbers(out, &direction.map(|part| part as f32));
        out.push('\n');
    }
    if let Some(shadow) = sun_shadow {
        out.push_str("sun shadow");
        numbers(out, &[*shadow]);
        out.push('\n');
    }
    if let Some(Exposure { levels, automatic }) = exposure {
        out.push_str("exposure");
        numbers(out, levels);
        numbers(out, automatic);
        out.push('\n');
    }
    if let Some(height) = cloud_height {
        out.push_str("clouds");
        numbers(out, &[*height]);
        out.push('\n');
    }
    for (number, request) in definition.requests.iter().enumerate() {
        match request {
            Request::Video { name } => writeln!(out, "request {number} video <{}>", latin(name)).unwrap(),
            Request::Picture { name, holds, mipmaps, reducible, clamp, derive_normals } => writeln!(
                out,
                "request {number} picture <{}> type {} mip {} picmip {} clamp {} light {} normals {}",
                latin(name),
                content(*holds),
                u8::from(*mipmaps),
                u8::from(*reducible),
                u8::from(*clamp),
                u8::from(*holds == Content::Color),
                u8::from(*derive_normals)
            )
            .unwrap(),
        }
    }
    for note in &definition.notes {
        write!(out, "note {} {}", u8::from(note.developer), latin(&note.text)).unwrap();
    }
}

fn missing(definition: &Definition) -> Vec<usize> {
    let is_missing = |request: &Request| {
        let (Request::Video { name } | Request::Picture { name, .. }) = request;
        name.windows(7).any(|part| part == b"missing")
    };
    (0..definition.requests.len()).filter(|&number| is_missing(&definition.requests[number])).collect()
}

// ---------------------------------------------------------------- faults

/// Words a parser could fail to know, and what it would take them for.
const FORGOTTEN: [(&str, &str); 24] = [
    ("clampmap", "map"),
    ("clamptime", "q3mapped"),
    ("texgen", "unknown"),
    ("base", "unknown"),
    ("bumpmap", "diffusemap"),
    ("backsided", "unknown"),
    ("disable", "unknown"),
    ("q3map_sunext", "q3mapped"),
    ("q3gl2_sun", "q3map_sun"),
    ("tesssize", "unknown"),
    ("autosprite2", "autosprite"),
    ("exactvertexlit", "exactvertex"),
    ("inversesawtooth", "sawtooth"),
    ("seethrough", "opaque"),
    ("gl_src_alpha_saturate", "gl_one"),
    ("lightingspecular", "identity"),
    ("entitytranslate", "unknown"),
    ("dust", "unknown"),
    ("clusterportal", "unknown"),
    ("gloss", "parallaxdepth"),
    ("$whiteimage", "white.tga"),
    ("lt128", "ge128"),
    ("nopicmip", "nomipmaps"),
    ("equal", "lequal"),
];

fn forget(text: &[u8], word: &str, instead: &str) -> Vec<u8> {
    let separates = |byte: &u8| *byte <= b' ';
    let mut out = Vec::new();
    for piece in text.split_inclusive(separates) {
        let end = piece.len() - usize::from(piece.last().is_some_and(separates));
        let same = piece[..end].eq_ignore_ascii_case(word.as_bytes());
        out.extend_from_slice(if same { instead.as_bytes() } else { &piece[..end] });
        out.extend_from_slice(&piece[end..]);
    }
    out
}

type Spoil = fn(&mut Definition);

fn each_stage(definition: &mut Definition, change: impl FnMut(&mut Stage)) {
    definition.material.stages.iter_mut().for_each(change);
}

const SPOILS: [Spoil; 32] = [
    // what follows from the whole stage
    |d| each_stage(d, |s| if s.color == Color::FullLighting { s.color = Color::Full }),
    |d| each_stage(d, |s| if s.alpha == Alpha::Implied { s.alpha = Alpha::Full }),
    |d| each_stage(d, |s| if s.blend != [None; 2] { s.writes_depth = false }),
    |d| each_stage(d, |s| if s.blend[1].is_none() { s.blend = [None; 2] }),
    |d| each_stage(d, |s| if s.fog_fade == FogFade::Both { s.fog_fade = FogFade::Alpha }),
    |d| each_stage(d, |s| s.fog_fade = FogFade::Nothing),
    |d| each_stage(d, |s| if s.mapping == Mapping::Lightmap { s.mapping = Mapping::Surface }),
    |d| each_stage(d, |s| s.equal_depth = false),
    // what mistakes leave behind
    |d| each_stage(d, |s| s.motions.retain(|motion| *motion != Motion::Nothing)),
    |d| d.material.deforms.retain(|deform| *deform != Deform::Nothing),
    |d| each_stage(d, |s| if matches!(s.color, Color::Wave(Wave { shape: None, .. })) { s.color = Color::Full }),
    |d| if d.outcome == Outcome::Unusable { d.material = Material::default() },
    |d| if d.outcome == Outcome::Unusable && d.notes.is_empty() { d.outcome = Outcome::Usable },
    |d| if matches!(d.outcome, Outcome::Fatal(_)) { d.outcome = Outcome::Unusable },
    |d| if d.outcome == Outcome::Unusable { d.changes = WorldChanges::default() },
    // messages
    |d| drop(d.notes.pop()),
    |d| d.notes.reverse(),
    |d| d.notes.iter_mut().for_each(|note| note.developer = false),
    // order
    |d| if d.material.sort == sort::SEE_THROUGH { d.material.sort = sort::BLENDED },
    |d| if d.material.sort == sort::FOG { d.material.sort = sort::OPAQUE },
    |d| if d.material.raised && d.material.sort == sort::DECAL { d.material.sort = sort::OPAQUE },
    |d| d.material.sort = d.material.sort.trunc(),
    // values
    |d| each_stage(d, |s| if let Color::Constant(c) = &mut s.color { c[2] = c[2].saturating_add(1) }),
    |d| each_stage(d, |s| if let Alpha::Constant(a) = &mut s.alpha { *a |= 1 }),
    |d| each_stage(d, |s| for motion in &mut s.motions {
        if let Motion::Transform { matrix, .. } = motion { (matrix[0][1], matrix[1][0]) = (matrix[1][0], matrix[0][1]) }
    }),
    |d| each_stage(d, |s| if s.pictures.len() == 8 { s.pictures.truncate(7) }),
    |d| each_stage(d, |s| s.video = None),
    |d| each_stage(d, |s| s.normal_scale[2] = 0.0),
    |d| if let Some(sun) = &mut d.changes.sun { sun.angles[1] = -sun.angles[1] },
    |d| if let Some(exposure) = &mut d.changes.exposure { exposure.automatic[1] = 0.0 },
    |d| if let Some(sky) = &mut d.material.sky { sky.near_box = None },
    |d| for request in &mut d.requests { if let Request::Picture { clamp, .. } = request { *clamp = false } },
];

/// A parser that ignores one setting, or one thing around the material.
const IGNORED: usize = 11;

fn ignore(fault: usize, settings: &mut Settings, around: &mut Surroundings) {
    let stock = Settings::default();
    match fault {
        0 => settings.ignore_screen_alpha = stock.ignore_screen_alpha,
        1 => settings.derive_normals = stock.derive_normals,
        2 => settings.parallax = stock.parallax,
        3 => settings.normal_scale = stock.normal_scale,
        4 => settings.parallax_depth = stock.parallax_depth,
        5 => settings.reflectance = stock.reflectance,
        6 => settings.metallic = stock.metallic,
        7 => settings.sun_shadows = stock.sun_shadows,
        8 => settings.greyscale = stock.greyscale,
        9 => settings.details = stock.details,
        _ => around.light_directions = false,
    }
}

const FAULTS: usize = FORGOTTEN.len() + SPOILS.len() + IGNORED + 3;

fn main() {
    let arguments: Vec<String> = std::env::args().collect();
    if arguments[1] == "--faults" {
        return println!("{FAULTS}");
    }
    let fault: usize = arguments.get(2).map_or(0, |fault| fault.parse().unwrap());
    let cases = std::fs::read(&arguments[1]).unwrap();
    let mut rest = &cases[..];
    let mut out = String::new();
    while !rest.is_empty() {
        let line = rest.iter().position(|&byte| byte == b'\n').unwrap();
        let header = std::str::from_utf8(&rest[..line]).unwrap();
        let mut fields = header.split(' ');
        let name = fields.next().unwrap();
        let length: usize = fields.next().unwrap().parse().unwrap();
        let mut value = || fields.next().unwrap().parse::<f32>().unwrap();
        let mut settings = Settings {
            ignore_screen_alpha: value() != 0.0,
            derive_normals: value() != 0.0,
            parallax: value() != 0.0,
            normal_scale: [value(), value()],
            parallax_depth: value(),
            reflectance: value(),
            gloss: value(),
            metallic: value() != 0.0,
            sun_shadows: value() != 0.0,
            greyscale: value(),
            details: value() != 0.0,
        };
        let mut around = Surroundings { lightmap: value() != 0.0, light_directions: value() != 0.0, missing: &[] };
        let mut text = condense(&rest[line + 1..][..length]);
        rest = &rest[line + 1 + length..];

        let first_spoil = FORGOTTEN.len() + 1;
        let first_ignored = first_spoil + SPOILS.len();
        let first_special = first_ignored + IGNORED;
        if (1..first_spoil).contains(&fault) {
            let (word, instead) = FORGOTTEN[fault - 1];
            text = forget(&text, word, instead);
        }
        if (first_ignored..first_special).contains(&fault) {
            ignore(fault - first_ignored, &mut settings, &mut around);
        }
        let mut definition = Definition::read(&text, name.as_bytes(), &settings, &around);
        let missing = missing(&definition);
        // The first special fault never hears that something is missing
        if !missing.is_empty() && fault != first_special {
            around.missing = &missing;
            definition = Definition::read(&text, name.as_bytes(), &settings, &around);
        }
        if (first_spoil..first_ignored).contains(&fault) {
            SPOILS[fault - first_spoil](&mut definition);
        }
        if fault == first_special + 1 {
            // Line breaks do not matter
            let flat: Vec<u8> = text.iter().map(|&byte| if byte == b'\n' { b' ' } else { byte }).collect();
            definition = Definition::read(&flat, name.as_bytes(), &settings, &around);
        }
        if fault == FAULTS {
            definition = Definition {
                material: Material::default(),
                outcome: Outcome::Usable,
                notes: vec![],
                requests: vec![],
                changes: WorldChanges::default(),
            };
        }
        writeln!(out, "case {name}").unwrap();
        print(&mut out, &definition);
    }
    out.push_str("done\n");
    let bytes: Vec<u8> = out.chars().map(|character| character as u8).collect();
    std::io::Write::write_all(&mut std::io::stdout(), &bytes).unwrap();
}
