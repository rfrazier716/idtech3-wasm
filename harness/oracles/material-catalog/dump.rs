//! Material catalog oracle (Rust side): runs rust/render::material::{catalog,
//! compile} on the same scripted sessions as driver.c and prints the identical
//! output format. Supports `--faults` and fault injection (1..=FAULTS) to prove
//! every feature and a do-nothing catalog stub are caught.
use std::fmt::Write;

use render::material::catalog::{Catalog, Entry, Handle};
use render::material::compile::{
    AssetFound, AssetQuery, AtlasLayout, DrawPath, FinishSettings, FogPass, ImageFlags, ImageKind,
    ImageMeta, LightSource, Lighting, Pass, PassProgram, TextureRef, TextureSlot, VertexNeeds,
};
use render::material::*;
use render::{Note, ScriptSet, Settings};

const FAULTS: usize = 31;

struct Scanner<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Scanner<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.data.len() && self.data[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn next_word(&mut self) -> Option<&'a str> {
        self.skip_ws();
        if self.pos >= self.data.len() {
            return None;
        }
        let start = self.pos;
        while self.pos < self.data.len() && !self.data[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
        Some(std::str::from_utf8(&self.data[start..self.pos]).unwrap())
    }

    fn next_f32(&mut self) -> f32 {
        self.next_word().unwrap().parse().unwrap()
    }

    fn next_i32(&mut self) -> i32 {
        self.next_word().unwrap().parse().unwrap()
    }

    fn next_usize(&mut self) -> usize {
        self.next_word().unwrap().parse().unwrap()
    }

    fn next_hex(&mut self) -> u32 {
        u32::from_str_radix(self.next_word().unwrap(), 16).unwrap()
    }

    fn next_bytes(&mut self) -> &'a [u8] {
        let len = self.next_usize();
        // Single separating space or newline after the length.
        assert!(self.pos < self.data.len());
        self.pos += 1;
        let slice = &self.data[self.pos..self.pos + len];
        self.pos += len;
        slice
    }
}

fn latin(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}

fn floats(out: &mut String, values: &[f32]) {
    for value in values {
        if value.is_nan() {
            out.push_str(" nan");
        } else {
            write!(out, " {:08x}", value.to_bits()).unwrap();
        }
    }
}

fn double_bits(out: &mut String, value: f64) {
    let bits = if value.is_nan() { 0x7ff8_0000_0000_0000u64 } else { value.to_bits() };
    write!(out, " {bits:016x}").unwrap();
}

fn wave(out: &mut String, w: &Wave, with_shape: bool) {
    if with_shape {
        let shape = match w.shape {
            None => 0,
            Some(WaveShape::Sine) => 1,
            Some(WaveShape::Square) => 2,
            Some(WaveShape::Triangle) => 3,
            Some(WaveShape::Sawtooth) => 4,
            Some(WaveShape::InverseSawtooth) => 5,
            Some(WaveShape::Noise) => 6,
        };
        write!(out, " s{shape}").unwrap();
    }
    floats(out, &[w.base, w.amplitude, w.phase, w.frequency]);
}

fn shine(s: &Shine) -> f32 {
    match *s {
        Shine::Plain(v) => v,
        Shine::GlossOfExponent(e) => ((e + 2.0).log2() - 1.0) / 12.0,
        Shine::GlossOfRoughness(r) => (1.0 / r).log2() / 3.0,
        Shine::SmoothnessOfExponent(e) => 1.0 - ((2.0 / (f64::from(e) + 2.0)) as f32).powf(0.25),
        Shine::SmoothnessOfGloss(g) => 1.0 - (-3.0 * g).exp2(),
    }
}

fn tex_ref(out: &mut String, t: TextureRef) {
    match t {
        TextureRef::Default => out.push_str(" default"),
        TextureRef::White => out.push_str(" white"),
        TextureRef::Dlight => out.push_str(" dlight"),
        TextureRef::Lightmap(n) => write!(out, " lm{n}").unwrap(),
        TextureRef::Deluxemap(n) => write!(out, " dl{n}").unwrap(),
        TextureRef::Image(n) => write!(out, " img{n}").unwrap(),
        TextureRef::Video(n) => write!(out, " vid{n}").unwrap(),
    }
}

fn bundle(out: &mut String, idx: usize, slot: &TextureSlot) {
    write!(out, "  b{idx} pics").unwrap();
    if slot.pictures.is_empty() {
        out.push_str(" none");
    } else {
        for &t in &slot.pictures {
            tex_ref(out, t);
        }
    }
    out.push_str(" spd");
    floats(out, &[slot.pictures_per_second]);
    if let Some(vid) = slot.video {
        write!(out, " vid {vid}").unwrap();
    }
    write!(out, " lm {} map ", u8::from(slot.is_light)).unwrap();
    match slot.mapping {
        Mapping::Lightmap => out.push('2'),
        Mapping::Surface => out.push('3'),
        Mapping::Reflection => out.push('4'),
        Mapping::World(dirs) => {
            out.push('6');
            floats(out, dirs.as_flattened());
        }
    }
    for motion in &slot.motions {
        out.push_str(" mod ");
        match motion {
            Motion::Nothing => out.push('0'),
            Motion::Transform { matrix, shift } => {
                out.push('1');
                floats(out, matrix.as_flattened());
                floats(out, shift);
            }
            Motion::Turbulence(w) => {
                out.push('2');
                wave(out, w, false);
            }
            Motion::Scroll(s) => {
                out.push('3');
                floats(out, s);
            }
            Motion::Scale(s) => {
                out.push('4');
                floats(out, s);
            }
            Motion::Stretch(w) => {
                out.push('5');
                wave(out, w, true);
            }
            Motion::Rotate(r) => {
                out.push('6');
                floats(out, &[*r]);
            }
            Motion::Entity => out.push('7'),
        }
    }
    out.push('\n');
}

fn factor_bits(f: Option<Factor>) -> u32 {
    match f {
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

fn pass_bits(p: &Pass, fault: usize) -> u32 {
    let test = match p.alpha_test {
        None => 0,
        Some(AlphaTest::AboveZero) => 0x1000_0000,
        Some(AlphaTest::BelowHalf) => 0x2000_0000,
        Some(AlphaTest::HalfAndUp) => 0x4000_0000,
    };
    let depth_test = if fault == 21 { true } else { p.depth_test };
    factor_bits(p.blend[0])
        | (factor_bits(p.blend[1]) << 4)
        | (u32::from(p.writes_depth) << 8)
        | (u32::from(!depth_test) << 16)
        | (u32::from(p.equal_depth) << 17)
        | test
}

fn attr_bits(v: VertexNeeds, fault: usize) -> u32 {
    let mut bits = 0u32;
    if v.position { bits |= 1 << 0; }
    if v.texcoord { bits |= 1 << 1; }
    if v.lightcoord && fault != 19 { bits |= 1 << 2; }
    if v.tangent && fault != 17 { bits |= 1 << 3; }
    if v.normal { bits |= 1 << 4; }
    if v.color && fault != 20 { bits |= 1 << 5; }
    if v.light_direction && fault != 18 { bits |= 1 << 7; }
    bits
}

fn print_entry(out: &mut String, entry: &Entry, fault: usize) {
    let m = &entry.material;
    let fogp = match m.fog_pass {
        FogPass::None => 0,
        FogPass::Equal => if fault == 14 { 0 } else { 1 },
        FogPass::LessOrEqual => if fault == 15 { 0 } else { 2 },
    };
    let path = match m.draw_path {
        DrawPath::Sky if fault != 16 => "sky",
        _ => "gen",
    };
    let remap = entry.remapped.map_or(-1i32, |h| h.raw() as i32);
    write!(
        out,
        "entry {} sorted {} name <{}> lm {} def {} exp {} sort",
        entry.handle.raw(),
        entry.sorted_index,
        latin(&entry.name),
        entry.lighting.to_raw(),
        u8::from(entry.defaulted),
        u8::from(entry.explicit)
    )
    .unwrap();
    floats(out, &[m.sort]);
    write!(
        out,
        " fogp {fogp} path {path} attr {:x} remap {remap} toff",
        attr_bits(m.vertex_needs, fault)
    )
    .unwrap();
    double_bits(out, entry.time_offset);
    out.push('\n');

    let sides = match m.sides {
        Sides::Front => 0,
        Sides::Back => 1,
        Sides::Both => 2,
    };
    write!(out, " flags portal {} prange", u8::from(m.portal)).unwrap();
    floats(out, &[m.portal_range]);
    write!(
        out,
        " cull {sides} raised {} merge {} nomip {} nopicmip {} surf {:x} cont {:x} clamp",
        u8::from(m.raised),
        u8::from(m.mergeable),
        u8::from(m.single_size),
        u8::from(m.full_detail),
        m.surface_flags,
        m.content_flags
    )
    .unwrap();
    double_bits(out, m.last_moment);
    out.push('\n');

    out.push_str(" fog");
    floats(out, &m.fog.color);
    floats(out, &[m.fog.opaque_at]);
    out.push('\n');

    if let Some(sky) = &m.sky {
        out.push_str(" sky");
        floats(out, &[sky.cloud_height]);
        for box_faces in [&sky.far_box, &sky.near_box] {
            match box_faces {
                Some(faces) => faces.iter().for_each(|&f| tex_ref(out, f)),
                None => out.push_str(&" none".repeat(6)),
            }
        }
        out.push('\n');
    }

    for deform in &m.deforms {
        out.push_str(" deform ");
        match deform {
            Deform::Nothing => out.push('0'),
            Deform::Wave { spread, wave: w } => {
                out.push('1');
                floats(out, &[*spread]);
                wave(out, w, true);
            }
            Deform::Normals { amplitude, frequency } => {
                out.push('2');
                floats(out, &[*amplitude, *frequency]);
            }
            Deform::Bulge { width, height, speed } => {
                out.push('3');
                floats(out, &[*width, *height, *speed]);
            }
            Deform::Move { by, wave: w } => {
                out.push('4');
                floats(out, by);
                wave(out, w, true);
            }
            Deform::Shadow => out.push('5'),
            Deform::Sprite => out.push('6'),
            Deform::LongSprite => out.push('7'),
            Deform::Text(line) => write!(out, "{}", 8 + line).unwrap(),
        }
        out.push('\n');
    }

    for pass in &m.passes {
        out.push_str(" pass");
        match &pass.program {
            PassProgram::Generic => out.push_str(" gen"),
            PassProgram::Lit(lit) => {
                if fault == 22 && lit.source == Some(LightSource::Lightmap) {
                    out.push_str(" gen");
                } else {
                    let mut idx = match lit.source {
                        None => 0u32,
                        Some(LightSource::Lightmap) => 1,
                        Some(LightSource::LightVector) => 2,
                        Some(LightSource::LightVertex) => 3,
                    };
                    if lit.uses_texcoords && fault != 23 {
                        idx |= 0x08;
                    }
                    if lit.uses_parallax && fault != 24 {
                        idx |= 0x10;
                    }
                    write!(out, " lit:{idx:x}").unwrap();
                }
            }
        }
        let fade = match pass.fog_fade {
            FogFade::Nothing => 0,
            FogFade::Color => 1,
            FogFade::Both => 2,
            FogFade::Alpha => 3,
        };
        write!(
            out,
            " bits {:08x} fade {fade} detail {}",
            pass_bits(pass, fault),
            u8::from(pass.detail)
        )
        .unwrap();
        let c = match pass.color {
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
        write!(out, " c {c}").unwrap();
        match &pass.color {
            Color::Wave(w) => wave(out, w, true),
            Color::Constant([r, g, b]) => write!(out, " {r} {g} {b}").unwrap(),
            _ => {}
        }
        let a = match pass.alpha {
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
        write!(out, " a {a}").unwrap();
        match &pass.alpha {
            Alpha::Wave(w) => wave(out, w, true),
            Alpha::Constant(v) => write!(out, " {v}").unwrap(),
            _ => {}
        }
        out.push_str(" nrm");
        floats(out, &pass.normal_scale);
        out.push_str(" ref");
        floats(out, &pass.reflectance.each_ref().map(shine));
        out.push('\n');

        bundle(out, 0, &pass.diffuse);
        if let PassProgram::Lit(lit) = &pass.program {
            if let Some(lm) = &lit.lightmap {
                bundle(out, 1, lm);
            }
            if let Some(nrm) = &lit.normal {
                bundle(out, 2, nrm);
            }
            if let Some(dl) = &lit.deluxemap {
                bundle(out, 3, dl);
            }
            if let Some(sp) = &lit.specular {
                bundle(out, 4, sp);
            }
        }
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

fn image_missing(name: &[u8], kind: ImageKind, flags: ImageFlags, ext_mode: i32) -> bool {
    if contains(name, b"missing") {
        return true;
    }
    if ext_mode == 1
        && matches!(
            name,
            b"projectionShadow" | b"flareShader" | b"sun" | b"gfx/2d/sunflare"
        )
    {
        return true;
    }
    if ext_mode == 2 && name == b"gfx/2d/sunflare" {
        return true;
    }
    if kind == ImageKind::NormalHeight
        && (name.ends_with(b"_nh") || contains(name, b"trunc_nh"))
    {
        return !(contains(name, b"hasnh") || contains(name, b"bothn"));
    }
    if kind == ImageKind::Normal
        && (name.ends_with(b"_n") || contains(name, b"trunc_n"))
    {
        return !(contains(name, b"hasn") || contains(name, b"bothn"));
    }
    if kind == ImageKind::ColorAlpha && flags.contains(ImageFlags::NO_LIGHT_SCALE) {
        return !contains(name, b"hass");
    }
    false
}

struct MockAssets {
    ext_mode: i32,
    next_img: u32,
    next_vid: u32,
    req_log: String,
}

impl MockAssets {
    fn lookup(&mut self, query: AssetQuery<'_>) -> Option<AssetFound> {
        match query {
            AssetQuery::Image { name, kind, flags } => {
                let kind_num = match kind {
                    ImageKind::ColorAlpha => 0,
                    ImageKind::Normal => 1,
                    ImageKind::NormalHeight => 2,
                    ImageKind::Deluxe => 3,
                };
                if image_missing(name, kind, flags, self.ext_mode) {
                    writeln!(
                        self.req_log,
                        "req img miss <{}> type {kind_num} flags {:02x}",
                        latin(name),
                        flags.bits()
                    )
                    .unwrap();
                    return None;
                }
                let id = self.next_img;
                self.next_img += 1;
                writeln!(
                    self.req_log,
                    "req img {id} <{}> type {kind_num} flags {:02x}",
                    latin(name),
                    flags.bits()
                )
                .unwrap();
                let stored = name[..name.len().min(63)].to_vec();
                Some(AssetFound::Image(ImageMeta { id, name: stored, flags }))
            }
            AssetQuery::Video { name } => {
                if contains(name, b"missing") {
                    writeln!(self.req_log, "req vid miss <{}>", latin(name)).unwrap();
                    return None;
                }
                let slot = self.next_vid & 31;
                self.next_vid += 1;
                writeln!(self.req_log, "req vid {slot} <{}>", latin(name)).unwrap();
                Some(AssetFound::Video(slot))
            }
        }
    }

    fn flush_reqs(&mut self, out: &mut String) {
        out.push_str(&self.req_log);
        self.req_log.clear();
    }
}

fn print_notes(out: &mut String, notes: &[Note]) {
    for note in notes {
        write!(out, "note {} {}", u8::from(note.developer), latin(&note.text)).unwrap();
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--faults") {
        println!("{FAULTS}");
        return;
    }
    let fault: usize = args.get(2).map_or(0, |s| s.parse().unwrap());
    let data = std::fs::read(&args[1]).unwrap();
    let mut scan = Scanner::new(&data);
    let mut out = String::new();

    while let Some(tok) = scan.next_word() {
        if tok == "END" {
            break;
        }
        assert_eq!(tok, "SESSION");
        let label = scan.next_word().unwrap();
        let ext_mode = scan.next_i32();

        assert_eq!(scan.next_word().unwrap(), "SETTINGS");
        let mut settings = FinishSettings {
            parse: Settings {
                ignore_screen_alpha: scan.next_f32() != 0.0,
                derive_normals: scan.next_f32() != 0.0,
                parallax: scan.next_f32() != 0.0,
                normal_scale: [scan.next_f32(), scan.next_f32()],
                parallax_depth: scan.next_f32(),
                reflectance: scan.next_f32(),
                gloss: scan.next_f32(),
                metallic: scan.next_f32() != 0.0,
                sun_shadows: scan.next_f32() != 0.0,
                greyscale: scan.next_f32(),
                details: scan.next_f32() != 0.0,
            },
            normal_mapping: scan.next_i32() != 0,
            specular_mapping: scan.next_i32() != 0,
            deluxe_mapping: scan.next_i32() != 0,
            vertex_light: scan.next_i32() != 0,
            ui_fullscreen: scan.next_i32() != 0,
            merge_lightmaps: scan.next_i32() != 0,
            sunlight_mode: scan.next_i32() != 0,
            print_shaders: scan.next_i32() != 0,
            permedia2: scan.next_i32() != 0,
        };

        assert_eq!(scan.next_word().unwrap(), "ATLAS");
        let mut atlas = AtlasLayout {
            lightmap_count: scan.next_i32() as u32,
            has_deluxemaps: scan.next_i32() != 0,
            cols: scan.next_i32(),
            rows: scan.next_i32(),
        };

        // Inject setting faults (1..=13, 30)
        match fault {
            1 => settings.normal_mapping = false,
            2 => settings.specular_mapping = false,
            3 => settings.deluxe_mapping = false,
            4 => settings.parse.parallax = false,
            5 => settings.vertex_light = false,
            6 => settings.ui_fullscreen = false,
            7 => settings.merge_lightmaps = false,
            8 => settings.sunlight_mode = false,
            9 => settings.print_shaders = false,
            10 => settings.permedia2 = false,
            11 => atlas.has_deluxemaps = false,
            12 => settings.parse.metallic = false,
            13 => settings.parse.details = true,
            30 => atlas.cols = (atlas.cols / 2).max(1),
            _ => {}
        }

        assert_eq!(scan.next_word().unwrap(), "FILES");
        let nfiles = scan.next_usize();
        let mut script_set = ScriptSet::default();
        for _ in 0..nfiles {
            assert_eq!(scan.next_word().unwrap(), "FILE");
            let _fname = scan.next_word().unwrap();
            let contents = scan.next_bytes();
            let _ = script_set.add(contents);
        }
        let scripts = script_set.into_library();

        writeln!(out, "session {label}").unwrap();
        let mut assets = MockAssets { ext_mode, next_img: 0, next_vid: 0, req_log: String::new() };
        let mut catalog: Option<Catalog> = None;

        assert_eq!(scan.next_word().unwrap(), "OPS");
        let nops = scan.next_usize();
        for _ in 0..nops {
            let op = scan.next_word().unwrap();
            if fault == FAULTS {
                // Do-nothing stub: consume inputs and print dummy responses.
                match op {
                    "INIT" => writeln!(out, "op init def 0 shad 0 proj 0 flare 0 sun 0 sunflare 0").unwrap(),
                    "FIND" => {
                        let _ = scan.next_bytes();
                        let (_, _, _) = (scan.next_i32(), scan.next_i32(), scan.next_i32());
                        writeln!(out, "op find h 0 ins -1").unwrap();
                    }
                    "REG" | "REG_NOMIP" => {
                        let _ = scan.next_bytes();
                        writeln!(out, "op {} h 0 ins -1", op.to_ascii_lowercase()).unwrap();
                    }
                    "REG_LM" => {
                        let _ = scan.next_bytes();
                        let _ = scan.next_i32();
                        writeln!(out, "op reg_lm h 0 ins -1").unwrap();
                    }
                    "REG_IMG" => {
                        let _ = scan.next_bytes();
                        let _ = scan.next_i32();
                        let _ = scan.next_bytes();
                        let _ = scan.next_hex();
                        writeln!(out, "op reg_img h 0 ins -1").unwrap();
                    }
                    "FIND_LOADED" => {
                        let _ = scan.next_bytes();
                        writeln!(out, "op find_loaded h 0").unwrap();
                    }
                    "HANDLE" => {
                        let _ = scan.next_i32();
                        writeln!(out, "op handle h 0").unwrap();
                    }
                    "REMAP" => {
                        let _ = scan.next_bytes();
                        let _ = scan.next_bytes();
                        if scan.next_i32() != 0 {
                            let _ = scan.next_bytes();
                        }
                        writeln!(out, "op remap ok").unwrap();
                    }
                    "LIST" => {
                        let sorted = scan.next_i32();
                        writeln!(out, "op list {sorted}").unwrap();
                    }
                    "DUMP_ALL" => {
                        writeln!(out, "dump count 0\norder").unwrap();
                    }
                    other => panic!("unknown op {other}"),
                }
                continue;
            }

            match op {
                "INIT" => {
                    let (cat, notes) = Catalog::open(&scripts, &settings, &atlas, |q| assets.lookup(q))
                        .unwrap();
                    let b = cat.builtins();
                    writeln!(
                        out,
                        "op init def {} shad {} proj {} flare {} sun {} sunflare {}",
                        b.default.raw(),
                        b.stencil_shadow.raw(),
                        b.projection_shadow.raw(),
                        b.flare.raw(),
                        b.sun.raw(),
                        b.sun_flare.raw()
                    )
                    .unwrap();
                    assets.flush_reqs(&mut out);
                    print_notes(&mut out, &notes);
                    catalog = Some(cat);
                }
                "FIND" => {
                    let name = scan.next_bytes();
                    let lm = scan.next_i32();
                    let mip = scan.next_i32() != 0;
                    let real_lm = scan.next_i32();
                    let cat = catalog.as_mut().unwrap();
                    match cat.find_with_atlas(name, lm, mip, real_lm, &scripts, &settings, &atlas, |q| {
                        assets.lookup(q)
                    }) {
                        Ok(res) => {
                            let ins = res.inserted_sorted_at.map_or(-1i32, |i| i as i32);
                            writeln!(out, "op find h {} ins {ins}", res.handle.raw()).unwrap();
                            assets.flush_reqs(&mut out);
                            print_notes(&mut out, &res.notes);
                        }
                        Err(fatal) => {
                            writeln!(out, "op find fatal").unwrap();
                            assets.flush_reqs(&mut out);
                            print_notes(&mut out, &fatal.notes);
                            writeln!(out, "fatal 1 {}", latin(&fatal.message)).unwrap();
                        }
                    }
                }
                "REG" | "REG_NOMIP" => {
                    let name = scan.next_bytes();
                    let cat = catalog.as_mut().unwrap();
                    let tag = if op == "REG" { "reg" } else { "reg_nomip" };
                    let res = if fault == 28 {
                        cat.find(name, Lighting::TwoD.to_raw(), op == "REG", &scripts, &settings, &atlas, |q| {
                            assets.lookup(q)
                        })
                    } else if op == "REG" {
                        cat.register_2d(name, &scripts, &settings, &atlas, |q| assets.lookup(q))
                    } else {
                        cat.register_2d_nomip(name, &scripts, &settings, &atlas, |q| assets.lookup(q))
                    };
                    match res {
                        Ok(res) => {
                            let ins = res.inserted_sorted_at.map_or(-1i32, |i| i as i32);
                            writeln!(out, "op {tag} h {} ins {ins}", res.handle.raw()).unwrap();
                            assets.flush_reqs(&mut out);
                            print_notes(&mut out, &res.notes);
                        }
                        Err(fatal) => {
                            writeln!(out, "op {tag} fatal").unwrap();
                            assets.flush_reqs(&mut out);
                            print_notes(&mut out, &fatal.notes);
                            writeln!(out, "fatal 1 {}", latin(&fatal.message)).unwrap();
                        }
                    }
                }
                "REG_LM" => {
                    let name = scan.next_bytes();
                    let lm = scan.next_i32();
                    let cat = catalog.as_mut().unwrap();
                    let res = if fault == 28 {
                        cat.find(name, lm, true, &scripts, &settings, &atlas, |q| assets.lookup(q))
                    } else {
                        cat.register_lightmap(name, lm, &scripts, &settings, &atlas, |q| assets.lookup(q))
                    };
                    match res {
                        Ok(res) => {
                            let ins = res.inserted_sorted_at.map_or(-1i32, |i| i as i32);
                            writeln!(out, "op reg_lm h {} ins {ins}", res.handle.raw()).unwrap();
                            assets.flush_reqs(&mut out);
                            print_notes(&mut out, &res.notes);
                        }
                        Err(fatal) => {
                            writeln!(out, "op reg_lm fatal").unwrap();
                            assets.flush_reqs(&mut out);
                            print_notes(&mut out, &fatal.notes);
                            writeln!(out, "fatal 1 {}", latin(&fatal.message)).unwrap();
                        }
                    }
                }
                "REG_IMG" => {
                    let name = scan.next_bytes();
                    let lm = scan.next_i32();
                    let img_name = scan.next_bytes();
                    let img_flags = ImageFlags::from_bits(scan.next_hex());
                    let id = assets.next_img;
                    assets.next_img += 1;
                    let meta = ImageMeta {
                        id,
                        name: img_name[..img_name.len().min(63)].to_vec(),
                        flags: img_flags,
                    };
                    let cat = catalog.as_mut().unwrap();
                    let use_name = if fault == 29 {
                        match name.iter().rposition(|&b| b == b'.') {
                            Some(dot) => &name[..dot],
                            None => name,
                        }
                    } else {
                        name
                    };
                    let res = cat.register_from_image(use_name, lm, meta, &settings, &atlas, |q| {
                        assets.lookup(q)
                    });
                    let ins = res.inserted_sorted_at.map_or(-1i32, |i| i as i32);
                    writeln!(out, "op reg_img h {} ins {ins}", res.handle.raw()).unwrap();
                    assets.flush_reqs(&mut out);
                    print_notes(&mut out, &res.notes);
                }
                "FIND_LOADED" => {
                    let name = scan.next_bytes();
                    let cat = catalog.as_ref().unwrap();
                    let h = cat.find_loaded(name);
                    writeln!(out, "op find_loaded h {}", h.raw()).unwrap();
                }
                "HANDLE" => {
                    let raw = scan.next_i32();
                    let cat = catalog.as_ref().unwrap();
                    let (h, warn) = cat.checked_handle(raw);
                    writeln!(out, "op handle h {}", h.raw()).unwrap();
                    if let Some(note) = warn {
                        print_notes(&mut out, &[note]);
                    }
                }
                "REMAP" => {
                    let from = scan.next_bytes();
                    let to = scan.next_bytes();
                    let has_off = scan.next_i32() != 0;
                    let off = if has_off { Some(scan.next_bytes()) } else { None };
                    let use_off = if fault == 26 { None } else { off };
                    let cat = catalog.as_mut().unwrap();
                    if fault == 25 {
                        writeln!(out, "op remap ok").unwrap();
                    } else {
                        match cat.remap(from, to, use_off, &scripts, &settings, &atlas, |q| {
                            assets.lookup(q)
                        }) {
                            Ok((notes, _, _)) => {
                                writeln!(out, "op remap ok").unwrap();
                                assets.flush_reqs(&mut out);
                                print_notes(&mut out, &notes);
                            }
                            Err(fatal) => {
                                writeln!(out, "op remap fatal").unwrap();
                                assets.flush_reqs(&mut out);
                                print_notes(&mut out, &fatal.notes);
                                writeln!(out, "fatal 1 {}", latin(&fatal.message)).unwrap();
                            }
                        }
                    }
                }
                "LIST" => {
                    let sorted = scan.next_i32() != 0;
                    let cat = catalog.as_ref().unwrap();
                    writeln!(out, "op list {}", u8::from(sorted)).unwrap();
                    for line in cat.format_listing(sorted) {
                        out.push_str(&latin(&line));
                    }
                }
                "DUMP_ALL" => {
                    let cat = catalog.as_ref().unwrap();
                    writeln!(out, "dump count {}", cat.entries().len()).unwrap();
                    for entry in cat.entries() {
                        print_entry(&mut out, entry, fault);
                    }
                    out.push_str("order");
                    let order: Vec<Handle> = if fault == 27 {
                        cat.draw_order().iter().copied().rev().collect()
                    } else {
                        cat.draw_order().to_vec()
                    };
                    for h in order {
                        write!(out, " {}", h.raw()).unwrap();
                    }
                    out.push('\n');
                }
                other => panic!("unknown op {other}"),
            }
        }
        assert_eq!(scan.next_word().unwrap(), "END_SESSION");
    }

    out.push_str("done\n");
    let bytes: Vec<u8> = out.chars().map(|c| c as u8).collect();
    std::io::Write::write_all(&mut std::io::stdout(), &bytes).unwrap();
}
