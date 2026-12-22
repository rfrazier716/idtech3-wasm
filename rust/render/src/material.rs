//! What a material is made of, as its definition says.
//!
//! Pictures, videos and lightmaps are only named here: whoever owns the device
//! finds them. Values that need more than arithmetic ([`Shine`], the angles of
//! [`Sun`]) are kept as they were written.
use alloc::vec::Vec;

use crate::vector::Vec3;

pub mod catalog;
pub mod compile;

/// When a material is drawn: the lowest first. Definitions may also give any
/// number, so fractions occur.
pub mod sort {
    pub const PORTAL: f32 = 1.0;
    pub const SKY: f32 = 2.0;
    pub const OPAQUE: f32 = 3.0;
    pub const DECAL: f32 = 4.0;
    pub const SEE_THROUGH: f32 = 5.0;
    pub const BANNER: f32 = 6.0;
    pub const FOG: f32 = 7.0;
    pub const UNDERWATER: f32 = 8.0;
    pub const BLENDED: f32 = 9.0;
    pub const ADDITIVE: f32 = 10.0;
    pub const STENCIL_SHADOW: f32 = 14.0;
    pub const ALMOST_NEAREST: f32 = 15.0;
    pub const NEAREST: f32 = 16.0;
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Material {
    pub stages: Vec<Stage>,
    /// Applied in this order.
    pub deforms: Vec<Deform>,
    /// See [`sort`].
    pub sort: f32,
    /// A mirror or a view of another place.
    pub portal: bool,
    /// Where `alphaGen portal` has faded out.
    pub portal_range: f32,
    pub sides: Sides,
    /// Drawn slightly in front of what it lies on.
    pub raised: bool,
    /// Sprites of several entities may go into one batch.
    pub mergeable: bool,
    /// Pictures have no smaller versions for far away.
    pub single_size: bool,
    /// The picture detail setting does not apply.
    pub full_detail: bool,
    pub sky: Option<Sky>,
    /// What it looks like to be inside.
    pub fog: FogVolume,
    /// `SURF_*` and `CONTENTS_*`, as in maps.
    pub surface_flags: u32,
    pub content_flags: u32,
    /// Time stops here for this material, in seconds. 0 if it does not.
    pub last_moment: f64,
}

/// Which sides of a surface are visible.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sides {
    #[default]
    Front,
    Back,
    Both,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FogVolume {
    pub color: Vec3,
    pub opaque_at: f32,
}

/// Sides in the order right, back, left, front, up, down.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sky {
    pub far_box: Option<[Picture; 6]>,
    pub cloud_height: f32,
    pub near_box: Option<[Picture; 6]>,
}

/// Numbers are positions in [`Definition::requests`](crate::Definition).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Picture {
    /// What is shown for a picture that cannot be had.
    #[default]
    Substitute,
    White,
    /// The lightmap of the surface, or the light directions that go with it.
    Lightmap,
    Deluxemap,
    File(usize),
    /// The current picture of a video.
    Video(usize),
}

/// Something to load for a material.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Picture {
        name: Vec<u8>,
        holds: Content,
        mipmaps: bool,
        reducible: bool,
        clamp: bool,
        derive_normals: bool,
    },
    Video {
        name: Vec<u8>,
    },
}

/// What the colors of a picture stand for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Content {
    #[default]
    Color,
    Normals,
    NormalsAndHeight,
    Reflectance,
}

/// One pass over the surface.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stage {
    /// More than one: shown in turn.
    pub pictures: Vec<Picture>,
    pub pictures_per_second: f32,
    /// Shown instead of the pictures.
    pub video: Option<usize>,
    /// Shows light, not a surface, whatever picture was named last.
    pub is_light: bool,
    pub holds: Content,
    pub color: Color,
    pub alpha: Alpha,
    pub mapping: Mapping,
    /// Applied in this order.
    pub motions: Vec<Motion>,
    /// Factors for what is drawn and for what is there. A definition can leave
    /// out one of them.
    pub blend: [Option<Factor>; 2],
    pub alpha_test: Option<AlphaTest>,
    pub equal_depth: bool,
    pub writes_depth: bool,
    pub fog_fade: FogFade,
    pub detail: bool,
    /// X, y, unused, height.
    pub normal_scale: [f32; 4],
    /// Red, green, blue, gloss; or smoothness, metallic with [`Settings::metallic`](crate::Settings).
    pub reflectance: [Shine; 4],
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Color {
    /// Only in a stage that was not read to its end.
    #[default]
    Unset,
    Full,
    /// As bright as the display settings leave room for.
    FullLighting,
    Constant([u8; 3]),
    Wave(Wave),
    Entity,
    EntityInverse,
    Vertex,
    VertexExact,
    VertexLit,
    VertexExactLit,
    VertexInverse,
    LitByGrid,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Alpha {
    #[default]
    Full,
    /// Full, and the color already sees to it.
    Implied,
    Constant(u8),
    Wave(Wave),
    Entity,
    EntityInverse,
    Vertex,
    VertexInverse,
    Highlight,
    /// By distance, see [`Material::portal_range`].
    Portal,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Mapping {
    #[default]
    Surface,
    Lightmap,
    Reflection,
    /// Place in the world along two directions.
    World([Vec3; 2]),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Motion {
    /// Not understood, or not complete. Does nothing.
    Nothing,
    /// The shape of the wave is not used.
    Turbulence(Wave),
    Scale([f32; 2]),
    Scroll([f32; 2]),
    Stretch(Wave),
    Transform {
        matrix: [[f32; 2]; 2],
        shift: [f32; 2],
    },
    /// Degrees per second.
    Rotate(f32),
    /// The entity says how far.
    Entity,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Deform {
    /// Not understood, or not complete. Moves nothing, but is still there:
    /// deformed materials take another path.
    Nothing,
    Wave {
        spread: f32,
        wave: Wave,
    },
    Normals {
        amplitude: f32,
        frequency: f32,
    },
    Bulge {
        width: f32,
        height: f32,
        speed: f32,
    },
    Move {
        by: Vec3,
        wave: Wave,
    },
    Shadow,
    /// Faces the viewer, or only turns around its long axis.
    Sprite,
    LongSprite,
    /// Shows this line of the scene's text.
    Text(u8),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wave {
    /// `None` if nothing was given. Drawing that is an error.
    pub shape: Option<WaveShape>,
    pub base: f32,
    pub amplitude: f32,
    pub phase: f32,
    pub frequency: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaveShape {
    Sine,
    Square,
    Triangle,
    Sawtooth,
    InverseSawtooth,
    Noise,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Factor {
    Zero,
    One,
    /// The color of the other side: what is there for the first factor, what
    /// is drawn for the second.
    OtherColor,
    OneMinusOtherColor,
    SourceAlpha,
    OneMinusSourceAlpha,
    DestinationAlpha,
    OneMinusDestinationAlpha,
    SourceAlphaSaturate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlphaTest {
    AboveZero,
    BelowHalf,
    HalfAndUp,
}

/// What has to get weaker in fog.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FogFade {
    #[default]
    Nothing,
    Color,
    Alpha,
    Both,
}

/// A part of [`Stage::reflectance`]. `core` has no logarithms; the formulas
/// are for whoever hands the value to the device.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shine {
    Plain(f32),
    /// `(log2(e + 2) - 1) / 12`
    GlossOfExponent(f32),
    /// `log2(1 / r) / 3`
    GlossOfRoughness(f32),
    /// `1 - (2 / (e + 2)) ^ 0.25`
    SmoothnessOfExponent(f32),
    /// `1 - 2 ^ (-3 * g)`
    SmoothnessOfGloss(f32),
}

impl Default for Shine {
    fn default() -> Self {
        Self::Plain(0.0)
    }
}

/// What a definition changes outside its material. The last one to say
/// something counts, also if its material turns out to be unusable.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WorldChanges {
    pub sun: Option<Sun>,
    /// The sun casts shadows; how bright those are.
    pub sun_shadow: Option<f32>,
    pub exposure: Option<Exposure>,
    /// Clouds are laid out for this height, in all skies.
    pub cloud_height: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sun {
    pub light: Vec3,
    /// Around, and up from the horizon, in radians.
    pub angles: [f32; 2],
}

/// Levels are darkest, average, brightest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Exposure {
    pub levels: Vec3,
    pub automatic: [f32; 2],
}
