//! Reading the definition of a material.
//!
//! Definitions are forgiving: most mistakes are noted and skipped, some make
//! the material unusable, one ends the session. Packs depend on which is
//! which, and on what a line with a mistake leaves behind.
use alloc::vec::Vec;

use formats::script::{Token, Tokens, number};

use crate::material::*;
use crate::vector::{Vec3, dot, times, unit};

const MOST_STAGES: usize = 8;
pub(crate) const MOST_MOTIONS: usize = 4;
const MOST_DEFORMS: usize = 3;
const MOST_PICTURES: usize = 8;
/// Longer words, and longer `tcMod` lines, are cut off.
const LONGEST_WORD: usize = 1023;
/// The same for names of pictures that are put together here.
pub(crate) const LONGEST_PATH: usize = 63;

/// What the player configured.
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    /// The screen has no alpha; it counts as 1.
    pub ignore_screen_alpha: bool,
    /// Derive normals from color pictures.
    pub derive_normals: bool,
    pub parallax: bool,
    pub normal_scale: [f32; 2],
    pub parallax_depth: f32,
    pub reflectance: f32,
    pub gloss: f32,
    /// Reflectance is given as smoothness and metallic.
    pub metallic: bool,
    pub sun_shadows: bool,
    /// How much color is taken out. From 1 on, all.
    pub greyscale: f32,
    /// Draw stages that only add detail.
    pub details: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            ignore_screen_alpha: true,
            derive_normals: false,
            parallax: false,
            normal_scale: [1.0; 2],
            parallax_depth: 0.05,
            reflectance: 0.04,
            gloss: 0.3,
            metallic: false,
            sun_shadows: true,
            greyscale: 0.0,
            details: true,
        }
    }
}

/// Where the material is used, and what is there for it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Surroundings<'a> {
    /// The surface has a lightmap. The same definition is read separately for
    /// surfaces with and without.
    pub lightmap: bool,
    /// The map has light directions with its lightmaps.
    pub light_directions: bool,
    /// Those of [`Definition::requests`] that cannot be had. Nothing is loaded
    /// here: read once with none missing, look for what is requested, and if
    /// something is missing read again. The requests up to the first that
    /// makes a difference are the same.
    pub missing: &'a [usize],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Definition {
    /// Also filled in, as far as it goes, if it is not usable.
    pub material: Material,
    pub outcome: Outcome,
    /// For the console, in order.
    pub notes: Vec<Note>,
    pub requests: Vec<Request>,
    pub changes: WorldChanges,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Usable,
    /// The default material is drawn instead.
    Unusable,
    /// The session ends with this message.
    Fatal(Vec<u8>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    /// Only of interest to developers.
    pub developer: bool,
    pub text: Vec<u8>,
}

type Text = Vec<u8>;

/// What a mistake leads to.
enum Trouble {
    /// The rest goes on behind what was read so far.
    Skip(Text),
    Refuse(Text),
    Abort(Text),
}

impl From<Text> for Trouble {
    fn from(text: Text) -> Self {
        Self::Skip(text)
    }
}

/// Puts the name of the material for `$`, and a word for `@`.
pub(crate) fn fill(form: &str, name: &[u8], word: &[u8]) -> Text {
    let mut text = Vec::with_capacity(form.len() + name.len() + word.len());
    for byte in form.bytes() {
        match byte {
            b'$' => text.extend_from_slice(name),
            b'@' => text.extend_from_slice(word),
            _ => text.push(byte),
        }
    }
    text
}

fn is(word: &[u8], keyword: &str) -> bool {
    word.eq_ignore_ascii_case(keyword.as_bytes())
}

/// As the reference build turns numbers into bytes: nothing is below 0, but
/// beyond 255 it starts over.
fn byte(value: f64) -> u8 {
    value as u32 as u8
}

/// A word that is there but empty (`""`) is the same as none.
struct Words<'a> {
    tokens: Tokens<'a>,
    name: &'a [u8],
    notes: Vec<Note>,
}

impl<'a> Words<'a> {
    fn cut(token: Option<Token<'a>>) -> &'a [u8] {
        token.map_or(&[], |token| {
            &token.text[..token.text.len().min(LONGEST_WORD)]
        })
    }

    /// The next one on this line, or an empty one. At the end of a line this
    /// moves on to the first word of the next.
    fn next(&mut self) -> &'a [u8] {
        Self::cut(self.tokens.next_on_line())
    }

    fn next_anywhere(&mut self) -> &'a [u8] {
        Self::cut(self.tokens.next())
    }

    fn message(&self, form: &str, word: &[u8]) -> Text {
        fill(form, self.name, word)
    }

    fn note(&mut self, text: Text) {
        self.notes.push(Note {
            developer: false,
            text,
        });
    }

    fn needed(&mut self, or_else: &str) -> Result<&'a [u8], Text> {
        match self.next() {
            [] => Err(self.message(or_else, &[])),
            word => Ok(word),
        }
    }

    fn value(&mut self, or_else: &str) -> Result<f32, Text> {
        self.needed(or_else).map(|word| number(word) as f32)
    }

    /// `( x y z )`. What could not be read stays as it was.
    fn vector(&mut self, mut vector: Vec3) -> (Vec3, Result<(), Text>) {
        let mut read = || {
            let parenthesis = "WARNING: missing parenthesis in shader '$'\n";
            if self.next() != b"(" {
                return Err(self.message(parenthesis, &[]));
            }
            for part in &mut vector {
                *part = self.value("WARNING: missing vector element in shader '$'\n")?;
            }
            if self.next() == b")" {
                Ok(())
            } else {
                Err(self.message(parenthesis, &[]))
            }
        };
        let result = read();
        (vector, result)
    }

    fn shape(&mut self, word: &[u8]) -> WaveShape {
        match word.to_ascii_lowercase().as_slice() {
            b"sin" => WaveShape::Sine,
            b"square" => WaveShape::Square,
            b"triangle" => WaveShape::Triangle,
            b"sawtooth" => WaveShape::Sawtooth,
            b"inversesawtooth" => WaveShape::InverseSawtooth,
            b"noise" => WaveShape::Noise,
            _ => {
                self.note(self.message("WARNING: invalid genfunc name '@' in shader '$'\n", word));
                WaveShape::Sine
            }
        }
    }

    /// What could not be read stays as it was.
    fn wave(&mut self, mut wave: Wave) -> Wave {
        let missing = "WARNING: missing waveform parm in shader '$'\n";
        let mut read = || -> Result<(), Text> {
            let shape = self.needed(missing)?;
            wave.shape = Some(self.shape(shape));
            for part in [
                &mut wave.base,
                &mut wave.amplitude,
                &mut wave.phase,
                &mut wave.frequency,
            ] {
                *part = self.value(missing)?;
            }
            Ok(())
        };
        if let Err(text) = read() {
            self.note(text);
        }
        wave
    }

    /// What follows `tcMod`.
    fn motion(&mut self) -> Result<Motion, Text> {
        let kind = self.next();
        Ok(match kind.to_ascii_lowercase().as_slice() {
            b"turb" => {
                let base = self.value("WARNING: missing tcMod turb parms in shader '$'\n")?;
                let mut part = || self.value("WARNING: missing tcMod turb in shader '$'\n");
                Motion::Turbulence(Wave {
                    shape: None,
                    base,
                    amplitude: part()?,
                    phase: part()?,
                    frequency: part()?,
                })
            }
            b"scale" => {
                let mut part = || self.value("WARNING: missing scale parms in shader '$'\n");
                Motion::Scale([part()?, part()?])
            }
            b"scroll" => {
                let mut part = || self.value("WARNING: missing scale scroll parms in shader '$'\n");
                Motion::Scroll([part()?, part()?])
            }
            b"stretch" => {
                let missing = "WARNING: missing stretch parms in shader '$'\n";
                let shape = self.needed(missing)?;
                let shape = Some(self.shape(shape));
                let mut part = || self.value(missing);
                Motion::Stretch(Wave {
                    shape,
                    base: part()?,
                    amplitude: part()?,
                    phase: part()?,
                    frequency: part()?,
                })
            }
            b"transform" => {
                let mut part = || self.value("WARNING: missing transform parms in shader '$'\n");
                Motion::Transform {
                    matrix: [[part()?, part()?], [part()?, part()?]],
                    shift: [part()?, part()?],
                }
            }
            b"rotate" => {
                Motion::Rotate(self.value("WARNING: missing tcMod rotate parms in shader '$'\n")?)
            }
            b"entitytranslate" => Motion::Entity,
            _ => return Err(self.message("WARNING: unknown tcMod '@' in shader '$'\n", kind)),
        })
    }

    /// What follows the first word behind `deformVertexes`.
    fn deform(&mut self, kind: &[u8]) -> Result<Deform, Text> {
        let missing = "WARNING: missing deformVertexes parm in shader '$'\n";
        Ok(match kind.to_ascii_lowercase().as_slice() {
            b"projectionshadow" => Deform::Shadow,
            b"autosprite" => Deform::Sprite,
            b"autosprite2" => Deform::LongSprite,
            [b't', b'e', b'x', b't', rest @ ..] => Deform::Text(match rest {
                [digit @ b'0'..=b'7', ..] => digit - b'0',
                _ => 0,
            }),
            b"bulge" => {
                let mut part =
                    || self.value("WARNING: missing deformVertexes bulge parm in shader '$'\n");
                Deform::Bulge {
                    width: part()?,
                    height: part()?,
                    speed: part()?,
                }
            }
            b"wave" => {
                let size = number(self.needed(missing)?);
                let spread = if size != 0.0 {
                    (1.0 / size) as f32
                } else {
                    let form = "WARNING: illegal div value of 0 in deformVertexes command for shader '$'\n";
                    self.note(self.message(form, &[]));
                    100.0
                };
                Deform::Wave {
                    spread,
                    wave: self.wave(Wave::default()),
                }
            }
            b"normal" => Deform::Normals {
                amplitude: self.value(missing)?,
                frequency: self.value(missing)?,
            },
            b"move" => {
                let by = [
                    self.value(missing)?,
                    self.value(missing)?,
                    self.value(missing)?,
                ];
                Deform::Move {
                    by,
                    wave: self.wave(Wave::default()),
                }
            }
            _ => {
                let form = "WARNING: unknown deformVertexes subtype '@' found in shader '$'\n";
                return Err(self.message(form, kind));
            }
        })
    }

    fn sun(&mut self, shadows: bool) -> (Sun, Option<f32>) {
        // Missing numbers are 0 here, without a word
        let light = [0; 3].map(|_| number(self.next()) as f32);
        // Too dark to measure stays as it is
        let light = if dot(light, light) == 0.0 {
            light
        } else {
            unit(light)
        };
        let light = times(light, number(self.next()) as f32);
        let mut last = &[][..];
        let angles = [0; 2].map(|_| {
            last = self.next();
            (f64::from(number(last) as f32 / 180.0) * core::f64::consts::PI) as f32
        });
        let mut shadow = None;
        if shadows {
            last = self.next();
            shadow = Some(number(last) as f32);
            // Older definitions have another number in front
            if !last.is_empty() {
                last = self.next();
                if !last.is_empty() {
                    shadow = Some(number(last) as f32);
                }
            }
        }
        if !last.is_empty() {
            self.tokens.skip_line();
        }
        (Sun { light, angles }, shadow)
    }
}

/// A stage while it is read.
#[derive(Default)]
struct Draft {
    /// What depends on several lines is only filled in at the end: a stage
    /// that breaks off draws without blending and does not write depth.
    stage: Stage,
    /// How many of the pictures are from `animMap`. They replace others.
    in_turn: usize,
    blend: [Option<Factor>; 2],
    /// `None`: depends on blending.
    writes_depth: Option<bool>,
    alpha_test: Option<AlphaTest>,
    equal_depth: bool,
    mapping: Option<Mapping>,
    // Words that are missing in a line leave the values of a line before
    color_wave: Wave,
    alpha_wave: Wave,
    directions: [Vec3; 2],
}

impl Draft {
    fn new(settings: &Settings) -> Self {
        let reflectance = match settings.metallic {
            true => [settings.gloss, 0.0, 0.0, 0.0],
            false => [
                settings.reflectance,
                settings.reflectance,
                settings.reflectance,
                settings.gloss,
            ],
        };
        let stage = Stage {
            reflectance: reflectance.map(Shine::Plain),
            ..Stage::default()
        };
        Self {
            stage,
            ..Self::default()
        }
    }

    fn set_picture(&mut self, place: usize, picture: Picture) {
        match self.stage.pictures.get_mut(place) {
            Some(old) => *old = picture,
            None => self.stage.pictures.push(picture),
        }
    }

    /// A picture that cannot be had still takes the place of the one before.
    /// Without its first picture, a stage has none.
    fn lose_picture(&mut self, place: usize) {
        if place == 0 {
            self.stage.pictures.clear();
        }
    }

    /// Fills in what depends on the stage as a whole.
    fn close(&mut self) {
        let Self { stage, blend, .. } = self;
        if stage.color == Color::Unset {
            stage.color = match blend[0] {
                None | Some(Factor::One | Factor::SourceAlpha) => Color::FullLighting,
                _ => Color::Full,
            };
        }
        let mut writes_depth = self.writes_depth.unwrap_or(true);
        if *blend == [Some(Factor::One), Some(Factor::Zero)] {
            *blend = [None; 2];
            writes_depth = true;
        }
        if stage.alpha == Alpha::Full && matches!(stage.color, Color::Full | Color::LitByGrid) {
            stage.alpha = Alpha::Implied;
        }
        stage.blend = *blend;
        stage.writes_depth = writes_depth;
        stage.alpha_test = self.alpha_test;
        stage.equal_depth = self.equal_depth;
    }
}

/// One slot produced by parsing a material definition before the final pass
/// collapses stages. Empty slots stay in place so later passes see the exact
/// stage positions and counts.
pub(crate) struct ParsedSlot {
    pub active: bool,
    pub stage: Stage,
}

/// The parsed material before stage collapsing, vertex-light reduction, or
/// lightmap atlas adjustment.
pub(crate) struct ParsedMaterial {
    pub material: Material,
    pub outcome: Outcome,
    pub notes: Vec<Note>,
    pub requests: Vec<Request>,
    pub changes: WorldChanges,
    pub slots: Vec<ParsedSlot>,
    pub had_lightmap: bool,
    pub has_sky: bool,
}

struct Reader<'a, F> {
    words: Words<'a>,
    settings: &'a Settings,
    lightmap: bool,
    light_directions: bool,
    accept: F,
    material: Material,
    /// Finished to become the stages of the material.
    drafts: Vec<Draft>,
    sky: Sky,
    has_sky: bool,
    requests: Vec<Request>,
    changes: WorldChanges,
}

impl Definition {
    /// `text` starts behind the name of the material and can go on behind its
    /// end, see [`MaterialLibrary::find`](crate::MaterialLibrary::find).
    pub fn read(
        text: &[u8],
        name: &[u8],
        settings: &Settings,
        surroundings: &Surroundings,
    ) -> Self {
        let mut parsed = Self::parse_with(
            text,
            name,
            settings,
            surroundings.lightmap,
            surroundings.light_directions,
            |number, _| !surroundings.missing.contains(&number),
        );
        if !matches!(parsed.outcome, Outcome::Fatal(_)) {
            for slot in parsed.slots {
                if slot.active {
                    parsed.material.stages.push(slot.stage);
                }
            }
            if parsed.material.stages.is_empty() && !parsed.has_sky {
                parsed.material.sort = sort::FOG;
            }
            if surroundings.lightmap && !parsed.had_lightmap {
                let text = fill(
                    "WARNING: shader '$' has lightmap but no lightmap stage!\n",
                    name,
                    &[],
                );
                parsed.notes.push(Note {
                    developer: true,
                    text,
                });
            }
        }
        Self {
            material: parsed.material,
            outcome: parsed.outcome,
            notes: parsed.notes,
            requests: parsed.requests,
            changes: parsed.changes,
        }
    }

    pub(crate) fn parse_with(
        text: &[u8],
        name: &[u8],
        settings: &Settings,
        lightmap: bool,
        light_directions: bool,
        accept: impl FnMut(usize, &Request) -> bool,
    ) -> ParsedMaterial {
        let mut reader = Reader {
            words: Words {
                tokens: Tokens::new(text),
                name,
                notes: Vec::new(),
            },
            settings,
            lightmap,
            light_directions,
            accept,
            material: Material::default(),
            drafts: Vec::new(),
            sky: Sky::default(),
            has_sky: false,
            requests: Vec::new(),
            changes: WorldChanges::default(),
        };
        let outcome = match reader.whole() {
            Ok(()) => {
                // Skies and fog need nothing to draw
                let fog = reader.material.content_flags & CONTENTS_FOG != 0;
                let empty = reader.drafts.is_empty() && !reader.has_sky && !fog;
                if empty {
                    Outcome::Unusable
                } else {
                    Outcome::Usable
                }
            }
            Err(Trouble::Skip(text) | Trouble::Refuse(text)) => {
                reader.words.note(text);
                Outcome::Unusable
            }
            Err(Trouble::Abort(text)) => Outcome::Fatal(text),
        };
        let (slots, had_lightmap) = if matches!(outcome, Outcome::Fatal(_)) {
            (Vec::new(), false)
        } else {
            reader.finish_slots()
        };
        let Reader {
            words,
            material,
            requests,
            changes,
            has_sky,
            ..
        } = reader;
        ParsedMaterial {
            material,
            outcome,
            notes: words.notes,
            requests,
            changes,
            slots,
            had_lightmap,
            has_sky,
        }
    }
}

impl<'a, F: FnMut(usize, &Request) -> bool> Reader<'a, F> {
    /// The number of a new request, unless it cannot be fulfilled.
    fn request(&mut self, request: Request) -> Option<usize> {
        let number = self.requests.len();
        let accepted = (self.accept)(number, &request);
        self.requests.push(request);
        accepted.then_some(number)
    }

    fn request_picture(
        &mut self,
        name: &[u8],
        holds: Content,
        clamp: bool,
        derive_normals: bool,
    ) -> Option<usize> {
        self.request(Request::Picture {
            name: name.to_vec(),
            holds,
            mipmaps: !self.material.single_size,
            reducible: !self.material.full_detail,
            clamp,
            derive_normals,
        })
    }

    fn whole(&mut self) -> Result<(), Trouble> {
        let brace = self.words.next_anywhere();
        // The first character decides here and below: `{map` opens a block
        if !brace.starts_with(b"{") {
            let form = "WARNING: expecting '{', found '@' instead in shader '$'\n";
            return Err(Trouble::Refuse(self.words.message(form, brace)));
        }
        loop {
            let word = self.words.next_anywhere();
            match word.first() {
                None => {
                    let form = "WARNING: no concluding '}' in shader $\n";
                    return Err(Trouble::Refuse(self.words.message(form, &[])));
                }
                Some(b'}') => return Ok(()),
                Some(b'{') => {
                    if self.drafts.len() == MOST_STAGES {
                        let form = "WARNING: too many stages in shader $ (max is 8)\n";
                        return Err(Trouble::Refuse(self.words.message(form, &[])));
                    }
                    let mut draft = Draft::new(self.settings);
                    let result = self.stage(&mut draft);
                    self.drafts.push(draft);
                    result?;
                }
                Some(_) => match self.general_line(word) {
                    Err(Trouble::Skip(text)) => self.words.note(text),
                    result => result?,
                },
            }
        }
    }

    fn general_line(&mut self, word: &[u8]) -> Result<(), Trouble> {
        let words = &mut self.words;
        let material = &mut self.material;
        match word.to_ascii_lowercase().as_slice() {
            // For editors and map compilers
            [b'q', b'e', b'r', ..] | b"tesssize" => words.tokens.skip_line(),
            b"light" => _ = words.next(),
            key @ (b"q3map_sun" | b"q3map_sunext" | b"q3gl2_sun") => {
                let (sun, shadow) = words.sun(key == b"q3gl2_sun" && self.settings.sun_shadows);
                self.changes.sun = Some(sun);
                self.changes.sun_shadow = shadow.or(self.changes.sun_shadow);
            }
            b"q3gl2_tonemap" => {
                let mut value = || number(words.next()) as f32;
                let levels = [value(), value(), value()];
                self.changes.exposure = Some(Exposure {
                    levels,
                    automatic: [value(), value()],
                });
                // Skips the next line if this one was too short
                words.tokens.skip_line();
            }
            b"deformvertexes" => {
                let kind = words.needed("WARNING: missing deform parm in shader '$'\n")?;
                if material.deforms.len() == MOST_DEFORMS {
                    return Err(words
                        .message("WARNING: MAX_SHADER_DEFORMS in '$'\n", &[])
                        .into());
                }
                let deform = words.deform(kind);
                material
                    .deforms
                    .push(*deform.as_ref().unwrap_or(&Deform::Nothing));
                deform?;
            }
            b"clamptime" => {
                let time = words.next();
                if !time.is_empty() {
                    material.last_moment = number(time);
                }
            }
            [b'q', b'3', b'm', b'a', b'p', ..] => words.tokens.skip_line(),
            b"surfaceparm" => {
                let property = words.next();
                if let Some((_, surface, contents)) =
                    PROPERTIES.iter().find(|(name, ..)| is(property, name))
                {
                    material.surface_flags |= surface;
                    material.content_flags |= contents;
                }
            }
            b"nomipmaps" => {
                material.single_size = true;
                material.full_detail = true;
            }
            b"nopicmip" => material.full_detail = true,
            b"polygonoffset" => material.raised = true,
            b"entitymergable" => material.mergeable = true,
            b"fogparms" => {
                let (color, result) = words.vector(material.fog.color);
                material.fog.color = color;
                result.map_err(Trouble::Refuse)?;
                material.fog.color = without_color(color, self.settings.greyscale);
                let missing = "WARNING: missing parm for 'fogParms' keyword in shader '$'\n";
                material.fog.opaque_at = words.value(missing)?;
                // Gradient directions of old maps
                words.tokens.skip_line();
            }
            b"portal" => {
                material.sort = sort::PORTAL;
                material.portal = true;
            }
            b"skyparms" => self.sky_line()?,
            b"cull" => {
                let sides = words.needed("WARNING: missing cull parms in shader '$'\n")?;
                material.sides = match sides.to_ascii_lowercase().as_slice() {
                    b"none" | b"twosided" | b"disable" => Sides::Both,
                    b"back" | b"backside" | b"backsided" => Sides::Back,
                    _ => {
                        let form = "WARNING: invalid cull parm '@' in shader '$'\n";
                        return Err(words.message(form, sides).into());
                    }
                };
            }
            b"sort" => {
                let order = words.needed("WARNING: missing sort parameter in shader '$'\n")?;
                material.sort = match order.to_ascii_lowercase().as_slice() {
                    b"portal" => sort::PORTAL,
                    b"sky" => sort::SKY,
                    b"opaque" => sort::OPAQUE,
                    b"decal" => sort::DECAL,
                    b"seethrough" => sort::SEE_THROUGH,
                    b"banner" => sort::BANNER,
                    b"additive" => sort::ADDITIVE,
                    b"nearest" => sort::NEAREST,
                    b"underwater" => sort::UNDERWATER,
                    _ => number(order) as f32,
                };
            }
            _ => {
                let form = "WARNING: unknown general shader parameter '@' in '$'\n";
                return Err(Trouble::Refuse(words.message(form, word)));
            }
        }
        Ok(())
    }

    /// Only a complete line makes the material a sky.
    fn sky_line(&mut self) -> Result<(), Text> {
        let missing = "WARNING: 'skyParms' missing parameter in shader '$'\n";
        let name = self.words.needed(missing)?;
        if name != b"-" {
            self.sky.far_box = Some(self.sky_box(name, true));
        }
        let height = self.words.value(missing)?;
        self.sky.cloud_height = if height == 0.0 { 512.0 } else { height };
        self.changes.cloud_height = Some(self.sky.cloud_height);
        let name = self.words.needed(missing)?;
        if name != b"-" {
            self.sky.near_box = Some(self.sky_box(name, false));
        }
        self.has_sky = true;
        Ok(())
    }

    fn sky_box(&mut self, name: &[u8], clamp: bool) -> [Picture; 6] {
        ["rt", "bk", "lf", "ft", "up", "dn"].map(|side| {
            let mut path = [name, b"_", side.as_bytes(), b".tga"].concat();
            if path.len() > LONGEST_PATH {
                let text = alloc::format!(
                    "Com_sprintf: Output length {} too short, require {} bytes.\n",
                    LONGEST_PATH + 1,
                    path.len() + 1
                );
                self.words.note(text.into_bytes());
                path.truncate(LONGEST_PATH);
            }
            // `nomipmaps` and `nopicmip` do not count for skies
            let request = Request::Picture {
                name: path,
                holds: Content::Color,
                mipmaps: true,
                reducible: true,
                clamp,
                derive_normals: false,
            };
            self.request(request)
                .map_or(Picture::Substitute, Picture::File)
        })
    }

    fn stage(&mut self, draft: &mut Draft) -> Result<(), Trouble> {
        loop {
            let word = self.words.next_anywhere();
            match word.first() {
                None => {
                    return Err(Trouble::Refuse(
                        b"WARNING: no matching '}' found\n".to_vec(),
                    ));
                }
                Some(b'}') => break,
                Some(_) => match self.stage_line(word, draft) {
                    Err(Trouble::Skip(text)) => self.words.note(text),
                    result => result?,
                },
            }
        }
        draft.close();
        Ok(())
    }

    fn stage_line(&mut self, word: &[u8], draft: &mut Draft) -> Result<(), Trouble> {
        let key = word.to_ascii_lowercase();
        match key.as_slice() {
            b"map" | b"clampmap" | b"animmap" | b"videomap" => {
                return self.picture_line(&key, draft);
            }
            b"specularreflectance"
            | b"specularexponent"
            | b"gloss"
            | b"roughness"
            | b"specularscale" => {
                return Ok(self.reflectance_line(&key, draft)?);
            }
            _ => {}
        }
        let words = &mut self.words;
        let stage = &mut draft.stage;
        match key.as_slice() {
            b"alphafunc" => {
                let missing = "WARNING: missing parameter for 'alphaFunc' keyword in shader '$'\n";
                let test = words.needed(missing).map_err(Trouble::Refuse)?;
                draft.alpha_test =
                    match test.to_ascii_lowercase().as_slice() {
                        b"gt0" => Some(AlphaTest::AboveZero),
                        b"lt128" => Some(AlphaTest::BelowHalf),
                        b"ge128" => Some(AlphaTest::HalfAndUp),
                        _ => {
                            words.note(words.message(
                                "WARNING: invalid alphaFunc name '@' in shader '$'\n",
                                test,
                            ));
                            None
                        }
                    };
            }
            b"depthfunc" => {
                let missing = "WARNING: missing parameter for 'depthfunc' keyword in shader '$'\n";
                let test = words.needed(missing).map_err(Trouble::Refuse)?;
                draft.equal_depth = if is(test, "equal") {
                    true
                } else if is(test, "lequal") {
                    false
                } else {
                    return Err(words
                        .message("WARNING: unknown depthfunc '@' in shader '$'\n", test)
                        .into());
                };
            }
            b"detail" => stage.detail = true,
            b"blendfunc" => {
                let missing = "WARNING: missing parm for blendFunc in shader '$'\n";
                let mode = words.needed(missing)?;
                draft.blend = match mode.to_ascii_lowercase().as_slice() {
                    b"add" => [Some(Factor::One); 2],
                    b"filter" => [Some(Factor::OtherColor), Some(Factor::Zero)],
                    b"blend" => [Some(Factor::SourceAlpha), Some(Factor::OneMinusSourceAlpha)],
                    _ => {
                        // The first one counts even if the second is missing
                        draft.blend[0] = Some(self.factor(mode, true));
                        let mode = self.words.needed(missing)?;
                        [draft.blend[0], Some(self.factor(mode, false))]
                    }
                };
                draft.writes_depth = draft.writes_depth.or(Some(false));
            }
            b"depthwrite" => draft.writes_depth = Some(true),
            b"stage" => {
                let role = words.needed("WARNING: missing parameters for stage in shader '$'\n")?;
                let settings = self.settings;
                stage.holds = match role.to_ascii_lowercase().as_slice() {
                    b"diffusemap" => Content::Color,
                    b"normalmap" | b"bumpmap" => Content::Normals,
                    b"normalparallaxmap" | b"bumpparallaxmap" if settings.parallax => {
                        Content::NormalsAndHeight
                    }
                    b"normalparallaxmap" | b"bumpparallaxmap" => Content::Normals,
                    b"specularmap" => Content::Reflectance,
                    _ => {
                        let form = "WARNING: unknown stage parameter '@' in shader '$'\n";
                        return Err(words.message(form, role).into());
                    }
                };
                match stage.holds {
                    Content::Color => {}
                    Content::Reflectance => stage.reflectance = [Shine::Plain(1.0); 4],
                    Content::Normals | Content::NormalsAndHeight => {
                        let [x, y] = settings.normal_scale;
                        stage.normal_scale = [x, y, 1.0, settings.parallax_depth];
                    }
                }
            }
            b"parallaxdepth" => {
                let missing = "WARNING: missing parameter for parallaxDepth in shader '$'\n";
                stage.normal_scale[3] = words.value(missing)?;
            }
            b"normalscale" => {
                let x =
                    words.value("WARNING: missing parameter for normalScale in shader '$'\n")?;
                let y = words.next();
                let y = if y.is_empty() {
                    None
                } else {
                    Some(number(y) as f32)
                };
                stage.normal_scale[0] = x;
                stage.normal_scale[1] = y.unwrap_or(x);
                if y.is_some() {
                    let height = words.next();
                    if !height.is_empty() {
                        stage.normal_scale[3] = number(height) as f32;
                    }
                }
            }
            b"rgbgen" => {
                let source =
                    words.needed("WARNING: missing parameters for rgbGen in shader '$'\n")?;
                stage.color = match source.to_ascii_lowercase().as_slice() {
                    b"wave" => {
                        draft.color_wave = words.wave(draft.color_wave);
                        Color::Wave(draft.color_wave)
                    }
                    b"const" => {
                        let (color, result) = words.vector([0.0; 3]);
                        result.unwrap_or_else(|text| words.note(text));
                        Color::Constant(color.map(|part| byte(f64::from(255.0 * part))))
                    }
                    b"identity" => Color::Full,
                    b"identitylighting" => Color::FullLighting,
                    b"entity" => Color::Entity,
                    b"oneminusentity" => Color::EntityInverse,
                    b"vertex" => Color::Vertex,
                    b"exactvertex" => Color::VertexExact,
                    b"vertexlit" => Color::VertexLit,
                    b"exactvertexlit" => Color::VertexExactLit,
                    b"lightingdiffuse" => Color::LitByGrid,
                    b"oneminusvertex" => Color::VertexInverse,
                    _ => {
                        let form = "WARNING: unknown rgbGen parameter '@' in shader '$'\n";
                        return Err(words.message(form, source).into());
                    }
                };
                if matches!(stage.color, Color::Vertex | Color::VertexLit)
                    && stage.alpha == Alpha::Full
                {
                    stage.alpha = Alpha::Vertex;
                }
            }
            b"alphagen" => {
                let source =
                    words.needed("WARNING: missing parameters for alphaGen in shader '$'\n")?;
                stage.alpha = match source.to_ascii_lowercase().as_slice() {
                    b"wave" => {
                        draft.alpha_wave = words.wave(draft.alpha_wave);
                        Alpha::Wave(draft.alpha_wave)
                    }
                    b"const" => Alpha::Constant(byte(255.0 * number(words.next()))),
                    b"identity" => Alpha::Full,
                    b"entity" => Alpha::Entity,
                    b"oneminusentity" => Alpha::EntityInverse,
                    b"vertex" => Alpha::Vertex,
                    b"lightingspecular" => Alpha::Highlight,
                    b"oneminusvertex" => Alpha::VertexInverse,
                    b"portal" => {
                        let form = "WARNING: missing range parameter for alphaGen portal in shader '$', \
                                    defaulting to 256\n";
                        let range = words.value(form);
                        self.material.portal_range = *range.as_ref().unwrap_or(&256.0);
                        stage.alpha = Alpha::Portal;
                        range?;
                        Alpha::Portal
                    }
                    _ => {
                        let form = "WARNING: unknown alphaGen parameter '@' in shader '$'\n";
                        return Err(words.message(form, source).into());
                    }
                };
            }
            b"tcgen" | b"texgen" => {
                let source = words.needed("WARNING: missing texgen parm in shader '$'\n")?;
                draft.mapping = Some(match source.to_ascii_lowercase().as_slice() {
                    b"environment" => Mapping::Reflection,
                    b"lightmap" => Mapping::Lightmap,
                    b"texture" | b"base" => Mapping::Surface,
                    b"vector" => {
                        for direction in &mut draft.directions {
                            let (read, result) = words.vector(*direction);
                            *direction = read;
                            result.unwrap_or_else(|text| words.note(text));
                        }
                        Mapping::World(draft.directions)
                    }
                    _ => {
                        return Err(words
                            .message("WARNING: unknown texgen parm in shader '$'\n", &[])
                            .into());
                    }
                });
            }
            b"tcmod" => {
                // Read once more without quotes, so `"scroll 1 2"` is three words
                let mut line = Vec::new();
                loop {
                    let word = words.next();
                    if word.is_empty() {
                        break;
                    }
                    line.extend_from_slice(word);
                    line.push(b' ');
                }
                line.truncate(LONGEST_WORD);
                if stage.motions.len() == MOST_MOTIONS {
                    let form = "ERROR: too many tcMod stages in shader '$'";
                    return Err(Trouble::Abort(words.message(form, &[])));
                }
                let mut line = Words {
                    tokens: Tokens::new(&line),
                    name: words.name,
                    notes: Vec::new(),
                };
                let motion = line.motion();
                words.notes.append(&mut line.notes);
                stage
                    .motions
                    .push(*motion.as_ref().unwrap_or(&Motion::Nothing));
                motion?;
            }
            _ => {
                let form = "WARNING: unknown parameter '@' in shader '$'\n";
                return Err(Trouble::Refuse(words.message(form, word)));
            }
        }
        Ok(())
    }

    /// One side of `blendFunc`.
    fn factor(&mut self, word: &[u8], first: bool) -> Factor {
        let opaque_screen = self.settings.ignore_screen_alpha;
        match (word.to_ascii_lowercase().as_slice(), first) {
            (b"gl_one", _) => Factor::One,
            (b"gl_zero", _) => Factor::Zero,
            (b"gl_dst_color", true) | (b"gl_src_color", false) => Factor::OtherColor,
            (b"gl_one_minus_dst_color", true) | (b"gl_one_minus_src_color", false) => {
                Factor::OneMinusOtherColor
            }
            (b"gl_src_alpha", _) => Factor::SourceAlpha,
            (b"gl_one_minus_src_alpha", _) => Factor::OneMinusSourceAlpha,
            (b"gl_dst_alpha", _) if opaque_screen => Factor::One,
            (b"gl_dst_alpha", _) => Factor::DestinationAlpha,
            (b"gl_one_minus_dst_alpha", _) if opaque_screen => Factor::Zero,
            (b"gl_one_minus_dst_alpha", _) => Factor::OneMinusDestinationAlpha,
            (b"gl_src_alpha_saturate", true) => Factor::SourceAlphaSaturate,
            _ => {
                let form = "WARNING: unknown blend mode '@' in shader '$', substituting GL_ONE\n";
                self.words.note(self.words.message(form, word));
                Factor::One
            }
        }
    }

    fn not_found(&self, word: &[u8]) -> Trouble {
        let form = "WARNING: R_FindImageFile could not find '@' in shader '$'\n";
        Trouble::Refuse(self.words.message(form, word))
    }

    fn picture_line(&mut self, key: &[u8], draft: &mut Draft) -> Result<(), Trouble> {
        let missing = match key {
            b"map" => "WARNING: missing parameter for 'map' keyword in shader '$'\n",
            b"clampmap" => "WARNING: missing parameter for 'clampmap' keyword in shader '$'\n",
            b"animmap" => "WARNING: missing parameter for 'animMap' keyword in shader '$'\n",
            _ => "WARNING: missing parameter for 'videoMap' keyword in shader '$'\n",
        };
        let word = self.words.needed(missing).map_err(Trouble::Refuse)?;
        match key {
            b"map" if is(word, "$whiteimage") => draft.set_picture(0, Picture::White),
            b"map" if is(word, "$lightmap") || is(word, "$deluxemap") => {
                let directions = is(word, "$deluxemap");
                if directions && !self.light_directions {
                    let form =
                        "WARNING: shader '$' wants a deluxe map in a map compiled without them\n";
                    return Err(Trouble::Refuse(self.words.message(form, &[])));
                }
                draft.stage.is_light = true;
                draft.set_picture(
                    0,
                    match self.lightmap {
                        false => Picture::White,
                        true if directions => Picture::Deluxemap,
                        true => Picture::Lightmap,
                    },
                );
            }
            b"map" | b"clampmap" => {
                // Pictures for `stage specularMap` count as color
                let holds = match draft.stage.holds {
                    Content::Reflectance => Content::Color,
                    holds => holds,
                };
                let derive = holds == Content::Color && self.settings.derive_normals;
                let picture = self.request_picture(word, holds, key == b"clampmap", derive);
                let Some(picture) = picture else {
                    draft.lose_picture(0);
                    return Err(self.not_found(word));
                };
                draft.set_picture(0, Picture::File(picture));
            }
            b"animmap" => {
                draft.stage.pictures_per_second = number(word) as f32;
                let mut found = 0;
                loop {
                    let word = self.words.next();
                    if word.is_empty() {
                        break;
                    }
                    found += 1;
                    if draft.in_turn < MOST_PICTURES {
                        let picture = self.request_picture(word, Content::Color, false, false);
                        let Some(picture) = picture else {
                            draft.lose_picture(draft.in_turn);
                            return Err(self.not_found(word));
                        };
                        draft.set_picture(draft.in_turn, Picture::File(picture));
                        draft.in_turn += 1;
                    }
                }
                if found > MOST_PICTURES {
                    let form = alloc::format!(
                        "WARNING: ignoring excess images for 'animMap' (found {found}, max is 8) in shader '$'\n"
                    );
                    self.words.note(self.words.message(&form, &[]));
                }
            }
            _ => {
                draft.stage.video = self.request(Request::Video {
                    name: word.to_vec(),
                });
                let Some(video) = draft.stage.video else {
                    let form = "WARNING: could not load '@' for 'videoMap' keyword in shader '$'\n";
                    return Err(self.words.message(form, word).into());
                };
                draft.set_picture(0, Picture::Video(video));
            }
        }
        Ok(())
    }

    fn reflectance_line(&mut self, key: &[u8], draft: &mut Draft) -> Result<(), Text> {
        use Shine::*;
        let words = &mut self.words;
        let metallic = self.settings.metallic;
        let parts = &mut draft.stage.reflectance;
        // Less than half a metal is none
        let metal = |value: f64| Plain(if value < 0.5 { 0.0 } else { 1.0 });
        let smoothness = if metallic { 0 } else { 3 };
        match key {
            b"specularreflectance" => {
                let missing = "WARNING: missing parameter for specular reflectance in shader '$'\n";
                let value = number(words.needed(missing)?);
                if metallic {
                    parts[1] = metal(value);
                } else {
                    parts[..3].fill(Plain(value as f32));
                }
            }
            b"specularexponent" => {
                let missing = "WARNING: missing parameter for specular exponent in shader '$'\n";
                let exponent = words.value(missing)?;
                parts[smoothness] = if metallic {
                    SmoothnessOfExponent(exponent)
                } else {
                    // max/min ignore NaN (yielding 0); clamp would propagate it.
                    #[allow(clippy::manual_clamp)]
                    GlossOfExponent(exponent.max(0.0).min(8190.0))
                };
            }
            b"gloss" => {
                let gloss = words.value("WARNING: missing parameter for gloss in shader '$'\n")?;
                parts[smoothness] = if metallic {
                    SmoothnessOfGloss(gloss)
                } else {
                    Plain(gloss)
                };
            }
            b"roughness" => {
                let roughness =
                    words.value("WARNING: missing parameter for roughness in shader '$'\n")?;
                parts[smoothness] = if metallic {
                    Plain((1.0 - f64::from(roughness)) as f32)
                } else if roughness >= 0.125 {
                    GlossOfRoughness(roughness)
                } else {
                    Plain(1.0)
                };
            }
            _ => {
                let missing = "WARNING: missing parameter for specularScale in shader '$'\n";
                let first = words.value(missing)?;
                parts[0] = Plain(first);
                let second = words.value(missing)?;
                parts[1] = Plain(second);
                let third = words.next();
                if third.is_empty() {
                    // Two numbers are the metal and how smooth it is, or a
                    // grey and its gloss
                    *parts = match metallic {
                        true => [Plain(second), metal(f64::from(first)), parts[2], parts[3]],
                        false => [Plain(first), Plain(first), Plain(first), Plain(second)],
                    };
                    return Ok(());
                }
                parts[2] = Plain(number(third) as f32);
                let fourth = words.next();
                if !fourth.is_empty() {
                    parts[3] = Plain(number(fourth) as f32);
                }
            }
        }
        Ok(())
    }

    /// What follows from the definition as a whole, before stage collapsing.
    fn finish_slots(&mut self) -> (Vec<ParsedSlot>, bool) {
        let Self {
            words, material, ..
        } = self;
        if self.has_sky {
            material.sky = Some(self.sky);
            material.sort = sort::SKY;
        }
        if material.raised && material.sort == 0.0 {
            material.sort = sort::DECAL;
        }

        // Whether the first stage lets shine through what is behind. Stages
        // without a picture are not drawn, but still count as the first.
        let mut first_blends = None;
        let mut lit = false;
        let mut slots = Vec::with_capacity(self.drafts.len());
        for Draft {
            mut stage, mapping, ..
        } in self.drafts.drain(..)
        {
            let empty = stage.pictures.is_empty();
            if !empty && stage.detail && !self.settings.details {
                continue;
            }
            let blends = stage.blend != [None; 2];
            let first_blends = *first_blends.get_or_insert(blends);
            if empty {
                words.note(words.message("Shader $ has a stage with no image\n", &[]));
                slots.push(ParsedSlot {
                    active: false,
                    stage,
                });
                continue;
            }
            lit |= stage.is_light;
            stage.mapping = mapping.unwrap_or(if stage.is_light {
                Mapping::Lightmap
            } else {
                Mapping::Surface
            });
            if blends && first_blends {
                use Factor::*;
                stage.fog_fade = match stage.blend {
                    [Some(One), Some(One)] | [Some(Zero), Some(OneMinusOtherColor)] => {
                        FogFade::Color
                    }
                    [Some(SourceAlpha), Some(OneMinusSourceAlpha)] => FogFade::Alpha,
                    [Some(One), Some(OneMinusSourceAlpha)] => FogFade::Both,
                    _ => FogFade::Nothing,
                };
                if material.sort == 0.0 {
                    material.sort = if stage.writes_depth {
                        sort::SEE_THROUGH
                    } else {
                        sort::BLENDED
                    };
                }
            }
            slots.push(ParsedSlot {
                active: true,
                stage,
            });
        }
        if material.sort == 0.0 {
            material.sort = sort::OPAQUE;
        }
        (slots, lit)
    }
}

/// Turns a color into the grey of the same brightness, `share` of the way.
fn without_color(color: Vec3, share: f32) -> Vec3 {
    let grey = 0.2126 * color[0] + 0.7152 * color[1] + 0.0722 * color[2];
    match share {
        _ if share as i32 != 0 => [grey; 3],
        0.0 => color,
        _ => color.map(|part| part * (1.0 - share) + grey * share),
    }
}

pub(crate) const CONTENTS_FOG: u32 = 0x40;

/// What `surfaceparm` can say: name, surface flags, content flags. Map
/// compilers have the same list. Other names are ignored.
const PROPERTIES: [(&str, u32, u32); 32] = [
    ("water", 0, 0x20),
    ("slime", 0, 0x10),
    ("lava", 0, 0x8),
    ("playerclip", 0, 0x1_0000),
    ("monsterclip", 0, 0x2_0000),
    ("nodrop", 0, 0x8000_0000),
    ("nonsolid", 0x4000, 0),
    ("origin", 0, 0x100_0000),
    ("trans", 0, 0x2000_0000),
    ("detail", 0, 0x800_0000),
    ("structural", 0, 0x1000_0000),
    ("areaportal", 0, 0x8000),
    ("clusterportal", 0, 0x10_0000),
    ("donotenter", 0, 0x20_0000),
    ("fog", 0, CONTENTS_FOG),
    ("sky", 0x4, 0),
    ("lightfilter", 0x8000, 0),
    ("alphashadow", 0x1_0000, 0),
    ("hint", 0x100, 0),
    ("slick", 0x2, 0),
    ("noimpact", 0x10, 0),
    ("nomarks", 0x20, 0),
    ("ladder", 0x8, 0),
    ("nodamage", 0x1, 0),
    ("metalsteps", 0x1000, 0),
    ("flesh", 0x40, 0),
    ("nosteps", 0x2000, 0),
    ("nodraw", 0x80, 0),
    ("pointlight", 0x800, 0),
    ("nolightmap", 0x400, 0),
    ("nodlight", 0x2_0000, 0),
    ("dust", 0x4_0000, 0),
];
