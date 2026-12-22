//! Finalizing a material into draw passes ready for the renderer.
//!
//! Takes parsed stages (from [`Definition`](crate::Definition)) or implicit
//! stages (from a raw picture) and applies vertex-lighting reduction, lightmap
//! atlas coordinate transforms, GLSL `lightall` stage merging with companion
//! normal/specular picture discovery, sunlight/diffuse promotion, vertex
//! attribute requirements, and fog-pass selection.
use alloc::format;
use alloc::vec;
use alloc::vec::Vec;

use crate::definition::{
    CONTENTS_FOG, LONGEST_PATH, MOST_MOTIONS, Note, ParsedSlot, Settings, fill,
};
use crate::material::{
    Alpha, AlphaTest, Color, Content, Deform, Factor, FogFade, FogVolume, Mapping, Material,
    Motion, Picture, Shine, Sides, Sky, Stage, Wave, WaveShape, sort,
};

/// Flags governing how a picture is uploaded and sampled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImageFlags(u32);

impl ImageFlags {
    pub const NONE: Self = Self(0x0000);
    pub const MIPMAP: Self = Self(0x0001);
    pub const PICMIP: Self = Self(0x0002);
    pub const CUBEMAP: Self = Self(0x0004);
    pub const NO_COMPRESSION: Self = Self(0x0010);
    pub const NO_LIGHT_SCALE: Self = Self(0x0020);
    pub const CLAMP: Self = Self(0x0040);
    pub const DERIVE_NORMALS: Self = Self(0x0080);

    pub const fn from_bits(bits: u32) -> Self {
        Self(bits)
    }

    pub const fn bits(self) -> u32 {
        self.0
    }

    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    pub const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }
}

/// Semantic pixel format requested for an image lookup.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImageKind {
    #[default]
    ColorAlpha,
    Normal,
    NormalHeight,
    Deluxe,
}

/// Metadata for a loaded external image, needed to derive companion `_nh`,
/// `_n`, and `_s` lookups without keeping raw image pointers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageMeta {
    pub id: u32,
    pub name: Vec<u8>,
    pub flags: ImageFlags,
}

/// Asset request issued while compiling or registering a material.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssetQuery<'a> {
    Image {
        name: &'a [u8],
        kind: ImageKind,
        flags: ImageFlags,
    },
    Video {
        name: &'a [u8],
    },
}

/// Result returned by the caller's asset lookup callback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssetFound {
    Image(ImageMeta),
    Video(u32),
}

/// Reference to a texture bound to a pass slot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextureRef {
    #[default]
    Default,
    White,
    Dlight,
    Lightmap(u32),
    Deluxemap(u32),
    Image(u32),
    Video(u32),
}

/// One texture bundle bound to a compiled pass.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextureSlot {
    pub pictures: Vec<TextureRef>,
    /// Zero for a static picture; `1..=8` for `animMap`.
    pub anim_count: u8,
    pub pictures_per_second: f32,
    pub video: Option<u32>,
    pub is_light: bool,
    pub mapping: Mapping,
    pub motions: Vec<Motion>,
}

/// Lighting input selected for a collapsed `lightall` pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LightSource {
    Lightmap,
    LightVector,
    LightVertex,
}

/// Companion bundles and program flags for a `lightall` pass.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LitProgram {
    pub source: Option<LightSource>,
    pub uses_texcoords: bool,
    pub uses_parallax: bool,
    pub lightmap: Option<TextureSlot>,
    pub deluxemap: Option<TextureSlot>,
    pub normal: Option<TextureSlot>,
    pub specular: Option<TextureSlot>,
}

/// Which shader program executes a compiled pass.
#[derive(Clone, Debug, Default, PartialEq)]
#[allow(clippy::large_enum_variant)] // boxing Lit would allocate per lit pass
pub enum PassProgram {
    #[default]
    Generic,
    Lit(LitProgram),
}

/// One finalized render pass of a compiled material.
#[derive(Clone, Debug, PartialEq)]
pub struct Pass {
    pub diffuse: TextureSlot,
    pub program: PassProgram,
    pub color: Color,
    pub alpha: Alpha,
    pub blend: [Option<Factor>; 2],
    pub alpha_test: Option<AlphaTest>,
    pub equal_depth: bool,
    pub writes_depth: bool,
    pub depth_test: bool,
    pub fog_fade: FogFade,
    pub detail: bool,
    pub normal_scale: [f32; 4],
    pub reflectance: [Shine; 4],
}

impl Default for Pass {
    fn default() -> Self {
        Self {
            diffuse: TextureSlot::default(),
            program: PassProgram::Generic,
            color: Color::Unset,
            alpha: Alpha::Full,
            blend: [None; 2],
            alpha_test: None,
            equal_depth: false,
            writes_depth: false,
            depth_test: true,
            fog_fade: FogFade::Nothing,
            detail: false,
            normal_scale: [0.0; 4],
            reflectance: [Shine::Plain(0.0); 4],
        }
    }
}

/// Whether and how a fog overlay pass is drawn over a surface.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FogPass {
    #[default]
    None,
    Equal,
    LessOrEqual,
}

/// Top-level draw path for a material.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DrawPath {
    #[default]
    Generic,
    Sky,
}

/// Vertex attributes required by a compiled material.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VertexNeeds {
    pub position: bool,
    pub texcoord: bool,
    pub lightcoord: bool,
    pub tangent: bool,
    pub normal: bool,
    pub color: bool,
    pub light_direction: bool,
}

/// How a surface is lit when looking up or creating a material.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lighting {
    TwoD,
    ByVertex,
    WhiteImage,
    None,
    Lightmap(u32),
}

impl Lighting {
    pub fn from_raw(raw: i32) -> Option<Self> {
        match raw {
            -4 => Some(Self::TwoD),
            -3 => Some(Self::ByVertex),
            -2 => Some(Self::WhiteImage),
            -1 => Some(Self::None),
            n if n >= 0 => Some(Self::Lightmap(n as u32)),
            _ => None,
        }
    }

    pub const fn to_raw(self) -> i32 {
        match self {
            Self::TwoD => -4,
            Self::ByVertex => -3,
            Self::WhiteImage => -2,
            Self::None => -1,
            Self::Lightmap(n) => n as i32,
        }
    }

    pub const fn lightmap_page(self) -> Option<u32> {
        match self {
            Self::Lightmap(n) => Some(n),
            _ => None,
        }
    }
}

/// All configuration values read while parsing and finalizing materials.
#[derive(Clone, Copy, Debug)]
pub struct FinishSettings {
    pub parse: Settings,
    pub normal_mapping: bool,
    pub specular_mapping: bool,
    pub deluxe_mapping: bool,
    pub vertex_light: bool,
    pub ui_fullscreen: bool,
    pub merge_lightmaps: bool,
    pub sunlight_mode: bool,
    pub print_shaders: bool,
    pub permedia2: bool,
}

impl Default for FinishSettings {
    fn default() -> Self {
        Self {
            parse: Settings::default(),
            normal_mapping: true,
            specular_mapping: true,
            deluxe_mapping: true,
            vertex_light: false,
            ui_fullscreen: false,
            merge_lightmaps: true,
            sunlight_mode: false,
            print_shaders: false,
            permedia2: false,
        }
    }
}

/// Lightmap atlas geometry of the loaded map.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AtlasLayout {
    pub lightmap_count: u32,
    pub has_deluxemaps: bool,
    pub cols: i32,
    pub rows: i32,
}

/// Resolved skybox faces and cloud height.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CompiledSky {
    pub far_box: Option<[TextureRef; 6]>,
    pub cloud_height: f32,
    pub near_box: Option<[TextureRef; 6]>,
}

/// A finalized material ready for draw submission and sorting.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CompiledMaterial {
    pub passes: Vec<Pass>,
    pub deforms: Vec<Deform>,
    pub sort: f32,
    pub fog_pass: FogPass,
    pub draw_path: DrawPath,
    pub vertex_needs: VertexNeeds,
    pub portal: bool,
    pub portal_range: f32,
    pub sides: Sides,
    pub raised: bool,
    pub mergeable: bool,
    pub single_size: bool,
    pub full_detail: bool,
    pub sky: Option<CompiledSky>,
    pub fog: FogVolume,
    pub surface_flags: u32,
    pub content_flags: u32,
    pub last_moment: f64,
}

/// Working stage slot kept during the finishing pipeline.
#[derive(Clone)]
pub(crate) struct WorkSlot {
    pub active: bool,
    pub holds: Content,
    pub already_lit: bool,
    pub pass: Pass,
}

/// Strip the trailing `.ext` behind the last `/`, truncated to `LONGEST_PATH`.
pub(crate) fn strip_extension(path: &[u8]) -> Vec<u8> {
    let dot = path.iter().rposition(|&b| b == b'.');
    let slash = path.iter().rposition(|&b| b == b'/');
    let end = match (dot, slash) {
        (Some(d), Some(s)) if s < d => d,
        (Some(d), None) => d,
        _ => path.len(),
    };
    path[..end.min(LONGEST_PATH)].to_vec()
}

/// Append `suffix` within the 63-byte path limit, matching `Q_strcat(..., 64, ...)`.
fn append_qpath(base: &[u8], suffix: &[u8]) -> Vec<u8> {
    let mut joined = Vec::with_capacity((base.len() + suffix.len()).min(LONGEST_PATH));
    joined.extend_from_slice(&base[..base.len().min(LONGEST_PATH)]);
    let room = LONGEST_PATH.saturating_sub(joined.len());
    joined.extend_from_slice(&suffix[..suffix.len().min(room)]);
    joined
}

pub(crate) fn default_reflectance(settings: &Settings) -> [Shine; 4] {
    if settings.metallic {
        [
            Shine::Plain(settings.gloss),
            Shine::Plain(0.0),
            Shine::Plain(0.0),
            Shine::Plain(0.0),
        ]
    } else {
        [
            Shine::Plain(settings.reflectance),
            Shine::Plain(settings.reflectance),
            Shine::Plain(settings.reflectance),
            Shine::Plain(settings.gloss),
        ]
    }
}

pub(crate) fn resolve_picture(
    picture: Picture,
    lighting: Lighting,
    resolved: &[Option<AssetFound>],
) -> TextureRef {
    match picture {
        Picture::Substitute => TextureRef::Default,
        Picture::White => TextureRef::White,
        Picture::Lightmap => match lighting.lightmap_page() {
            Some(page) => TextureRef::Lightmap(page),
            None => TextureRef::White,
        },
        Picture::Deluxemap => match lighting.lightmap_page() {
            Some(page) => TextureRef::Deluxemap(page),
            None => TextureRef::White,
        },
        Picture::File(idx) => match resolved.get(idx).and_then(Option::as_ref) {
            Some(AssetFound::Image(meta)) => TextureRef::Image(meta.id),
            _ => TextureRef::Default,
        },
        Picture::Video(idx) => match resolved.get(idx).and_then(Option::as_ref) {
            Some(AssetFound::Video(handle)) => TextureRef::Video(*handle),
            _ => TextureRef::Default,
        },
    }
}

pub(crate) fn resolve_sky(
    sky: Option<Sky>,
    lighting: Lighting,
    resolved: &[Option<AssetFound>],
) -> Option<CompiledSky> {
    sky.map(|sky| CompiledSky {
        far_box: sky
            .far_box
            .map(|faces| faces.map(|p| resolve_picture(p, lighting, resolved))),
        cloud_height: sky.cloud_height,
        near_box: sky
            .near_box
            .map(|faces| faces.map(|p| resolve_picture(p, lighting, resolved))),
    })
}

pub(crate) fn slot_from_parsed(
    slot: ParsedSlot,
    lighting: Lighting,
    resolved: &[Option<AssetFound>],
) -> WorkSlot {
    let Stage {
        pictures,
        pictures_per_second,
        video,
        is_light,
        holds,
        color,
        alpha,
        mapping,
        motions,
        blend,
        alpha_test,
        equal_depth,
        writes_depth,
        fog_fade,
        detail,
        normal_scale,
        reflectance,
    } = slot.stage;

    let resolved_video = video.and_then(|idx| match resolved.get(idx).and_then(Option::as_ref) {
        Some(AssetFound::Video(handle)) => Some(*handle),
        _ => None,
    });
    let resolved_pictures: Vec<TextureRef> = pictures
        .into_iter()
        .map(|p| resolve_picture(p, lighting, resolved))
        .collect();
    let anim_count = if resolved_pictures.len() > 1 || pictures_per_second != 0.0 {
        resolved_pictures.len() as u8
    } else {
        0
    };

    WorkSlot {
        active: slot.active,
        holds,
        already_lit: false,
        pass: Pass {
            diffuse: TextureSlot {
                pictures: resolved_pictures,
                anim_count,
                pictures_per_second,
                video: resolved_video,
                is_light,
                mapping,
                motions,
            },
            program: PassProgram::Generic,
            color,
            alpha,
            blend,
            alpha_test,
            equal_depth,
            writes_depth,
            depth_test: true,
            fog_fade,
            detail,
            normal_scale,
            reflectance,
        },
    }
}

/// Build the initial stage slots for an implicit material created directly from
/// one image (no `.shader` definition).
pub(crate) fn implicit_slots(
    lighting: Lighting,
    image: TextureRef,
    settings: &Settings,
) -> (Vec<WorkSlot>, bool) {
    let reflectance = default_reflectance(settings);
    let make = |tex: TextureRef,
                is_light: bool,
                color: Color,
                alpha: Alpha,
                blend: [Option<Factor>; 2],
                writes_depth: bool,
                depth_test: bool| {
        let mapping = if is_light {
            Mapping::Lightmap
        } else {
            Mapping::Surface
        };
        WorkSlot {
            active: true,
            holds: Content::Color,
            already_lit: false,
            pass: Pass {
                diffuse: TextureSlot {
                    pictures: vec![tex],
                    anim_count: 0,
                    pictures_per_second: 0.0,
                    video: None,
                    is_light,
                    mapping,
                    motions: Vec::new(),
                },
                program: PassProgram::Generic,
                color,
                alpha,
                blend,
                alpha_test: None,
                equal_depth: false,
                writes_depth,
                depth_test,
                fog_fade: FogFade::Nothing,
                detail: false,
                normal_scale: [0.0; 4],
                reflectance,
            },
        }
    };

    match lighting {
        Lighting::None => (
            vec![make(
                image,
                false,
                Color::LitByGrid,
                Alpha::Full,
                [None; 2],
                true,
                true,
            )],
            false,
        ),
        Lighting::ByVertex => (
            vec![make(
                image,
                false,
                Color::VertexExact,
                Alpha::Implied,
                [None; 2],
                true,
                true,
            )],
            false,
        ),
        Lighting::TwoD => {
            let mut slot = make(
                image,
                false,
                Color::Vertex,
                Alpha::Vertex,
                [Some(Factor::SourceAlpha), Some(Factor::OneMinusSourceAlpha)],
                false,
                false,
            );
            slot.pass.fog_fade = FogFade::Alpha;
            (vec![slot], false)
        }
        Lighting::WhiteImage => (
            vec![
                make(
                    TextureRef::White,
                    false,
                    Color::FullLighting,
                    Alpha::Full,
                    [None; 2],
                    true,
                    true,
                ),
                make(
                    image,
                    false,
                    Color::Full,
                    Alpha::Full,
                    [Some(Factor::OtherColor), Some(Factor::Zero)],
                    false,
                    true,
                ),
            ],
            false,
        ),
        Lighting::Lightmap(page) => (
            vec![
                make(
                    TextureRef::Lightmap(page),
                    true,
                    Color::Full,
                    Alpha::Full,
                    [None; 2],
                    true,
                    true,
                ),
                make(
                    image,
                    false,
                    Color::Full,
                    Alpha::Full,
                    [Some(Factor::OtherColor), Some(Factor::Zero)],
                    false,
                    true,
                ),
            ],
            true,
        ),
    }
}

/// Build the single stage slot used for `<default>` and fallback `sunflare`.
pub(crate) fn single_plain_slot(image: TextureRef, settings: &Settings) -> WorkSlot {
    WorkSlot {
        active: true,
        holds: Content::Color,
        already_lit: false,
        pass: Pass {
            diffuse: TextureSlot {
                pictures: vec![image],
                anim_count: 0,
                pictures_per_second: 0.0,
                video: None,
                is_light: false,
                mapping: Mapping::Surface,
                motions: Vec::new(),
            },
            program: PassProgram::Generic,
            color: Color::Unset,
            alpha: Alpha::Full,
            blend: [None; 2],
            alpha_test: None,
            equal_depth: false,
            writes_depth: true,
            depth_test: true,
            fog_fade: FogFade::Nothing,
            detail: false,
            normal_scale: [0.0; 4],
            reflectance: default_reflectance(settings),
        },
    }
}

fn is_filter_blend(blend: [Option<Factor>; 2]) -> bool {
    matches!(
        blend,
        [Some(Factor::Zero), Some(Factor::OtherColor)]
            | [Some(Factor::OtherColor), Some(Factor::Zero)]
    )
}

fn builtin_meta(tex: TextureRef, merge_lightmaps: bool) -> Option<(Vec<u8>, ImageFlags)> {
    let lm_flags = ImageFlags::NO_LIGHT_SCALE
        .with(ImageFlags::NO_COMPRESSION)
        .with(ImageFlags::CLAMP);
    match tex {
        TextureRef::Default => Some((b"*default".to_vec(), ImageFlags::MIPMAP)),
        TextureRef::White => Some((b"*white".to_vec(), ImageFlags::NONE)),
        TextureRef::Dlight => Some((b"*dlight".to_vec(), ImageFlags::CLAMP)),
        TextureRef::Video(_) => Some((
            b"*scratch".to_vec(),
            ImageFlags::PICMIP.with(ImageFlags::CLAMP),
        )),
        TextureRef::Lightmap(page) => {
            let name = if merge_lightmaps {
                format!("_fatlightmap{page}")
            } else {
                format!("*lightmap{page}")
            };
            Some((name.into_bytes(), lm_flags))
        }
        TextureRef::Deluxemap(page) => {
            let name = if merge_lightmaps {
                format!("_fatdeluxemap{page}")
            } else {
                format!("*deluxemap{page}")
            };
            Some((name.into_bytes(), lm_flags))
        }
        TextureRef::Image(_) => None,
    }
}

struct Pipeline<'a> {
    name: &'a [u8],
    lighting: Lighting,
    slots: Vec<WorkSlot>,
    notes: Vec<Note>,
}

impl<'a> Pipeline<'a> {
    fn reduce_for_vertex_light(&mut self, sort_key: f32) {
        let slots = &mut self.slots;
        if sort_key == sort::OPAQUE {
            let mut best_idx = 0usize;
            let mut best_rank = -999_999i32;
            for (idx, slot) in slots.iter().enumerate() {
                if !slot.active {
                    break;
                }
                let mut rank = 0i32;
                if slot.pass.diffuse.is_light {
                    rank -= 100;
                }
                if slot.pass.diffuse.mapping != Mapping::Surface {
                    rank -= 5;
                }
                if !slot.pass.diffuse.motions.is_empty() {
                    rank -= 5;
                }
                if !matches!(slot.pass.color, Color::Full | Color::FullLighting) {
                    rank -= 3;
                }
                if rank > best_rank {
                    best_rank = rank;
                    best_idx = idx;
                }
            }
            let chosen = slots[best_idx].pass.diffuse.clone();
            let first = &mut slots[0].pass;
            first.diffuse = chosen;
            first.blend = [None; 2];
            first.writes_depth = true;
            first.color = if self.lighting == Lighting::None {
                Color::LitByGrid
            } else {
                Color::VertexExact
            };
            first.alpha = Alpha::Implied;
        } else {
            if slots[0].pass.diffuse.is_light {
                slots[0] = slots[1].clone();
            }
            let cross_fade = slots[0].pass.color == Color::EntityInverse
                || slots[1].pass.color == Color::EntityInverse
                || matches!(
                    (slots[0].pass.color, slots[1].pass.color),
                    (
                        Color::Wave(Wave {
                            shape: Some(WaveShape::Sawtooth),
                            ..
                        }),
                        Color::Wave(Wave {
                            shape: Some(WaveShape::InverseSawtooth),
                            ..
                        })
                    ) | (
                        Color::Wave(Wave {
                            shape: Some(WaveShape::InverseSawtooth),
                            ..
                        }),
                        Color::Wave(Wave {
                            shape: Some(WaveShape::Sawtooth),
                            ..
                        })
                    )
                );
            if cross_fade {
                slots[0].pass.color = Color::FullLighting;
            }
        }

        for slot in &mut slots[1..] {
            if !slot.active {
                break;
            }
            slot.active = false;
        }
    }

    fn rewrite_atlas_coords(&mut self, real_lightmap: i32, atlas: &AtlasLayout) {
        let per_page = atlas.cols * atlas.rows;
        if per_page <= 0 {
            return;
        }
        let mut cell = real_lightmap;
        if atlas.has_deluxemaps {
            cell >>= 1;
        }
        cell %= per_page;

        let cols = atlas.cols as f32;
        let rows = atlas.rows as f32;
        let col_i = cell % atlas.cols;
        let row_i = cell / atlas.cols;
        let warn_form =
            "WARNING: too many tcmods to fix lightmap texcoords for r_mergeLightmaps in shader '$'";

        for slot in &mut self.slots {
            if !slot.active {
                break;
            }
            let diffuse = &mut slot.pass.diffuse;
            if diffuse.is_light {
                if diffuse.mapping == Mapping::Lightmap {
                    for motion in &mut diffuse.motions {
                        if let Motion::Transform { shift, .. } = motion {
                            shift[0] /= cols;
                            shift[1] /= rows;
                        }
                    }
                }
                if diffuse.mapping == Mapping::Reflection {
                    if diffuse.motions.len() == MOST_MOTIONS {
                        self.notes.push(Note {
                            developer: true,
                            text: fill(warn_form, self.name, &[]),
                        });
                    } else {
                        diffuse.motions.push(Motion::Transform {
                            matrix: [[1.0 / cols, 0.0], [0.0, 1.0 / rows]],
                            shift: [col_i as f32 / cols, row_i as f32 / rows],
                        });
                    }
                }
            } else if diffuse.mapping == Mapping::Lightmap {
                if diffuse.motions.len() == MOST_MOTIONS {
                    self.notes.push(Note {
                        developer: true,
                        text: fill(warn_form, self.name, &[]),
                    });
                } else {
                    diffuse.motions.insert(
                        0,
                        Motion::Transform {
                            matrix: [[cols, 0.0], [0.0, rows]],
                            shift: [(-col_i) as f32, (-row_i) as f32],
                        },
                    );
                }
            }
        }
    }

    fn swap_leading_lightmap(&mut self) {
        let slots = &mut self.slots;
        if slots.len() < 2
            || !slots[0].active
            || slots[0].pass.diffuse.mapping != Mapping::Lightmap
            || !slots[1].active
            || !is_filter_blend(slots[1].pass.blend)
        {
            return;
        }
        let state0 = (
            slots[0].pass.blend,
            slots[0].pass.writes_depth,
            slots[0].pass.equal_depth,
            slots[0].pass.depth_test,
            slots[0].pass.alpha_test,
        );
        let state1 = (
            slots[1].pass.blend,
            slots[1].pass.writes_depth,
            slots[1].pass.equal_depth,
            slots[1].pass.depth_test,
            slots[1].pass.alpha_test,
        );
        slots.swap(0, 1);
        (
            slots[0].pass.blend,
            slots[0].pass.writes_depth,
            slots[0].pass.equal_depth,
            slots[0].pass.depth_test,
            slots[0].pass.alpha_test,
        ) = state0;
        (
            slots[1].pass.blend,
            slots[1].pass.writes_depth,
            slots[1].pass.equal_depth,
            slots[1].pass.depth_test,
            slots[1].pass.alpha_test,
        ) = state1;
    }

    fn collapse_passes(
        mut self,
        has_deforms: bool,
        settings: &FinishSettings,
        atlas: &AtlasLayout,
        resolve_meta: &impl Fn(u32) -> Option<(Vec<u8>, ImageFlags)>,
        register_meta: &mut impl FnMut(ImageMeta),
        lookup: &mut impl FnMut(AssetQuery<'_>) -> Option<AssetFound>,
    ) -> (Vec<Pass>, Vec<Note>) {
        let mut skip = has_deforms;
        if !skip {
            self.swap_leading_lightmap();
            if !can_collapse(&self.slots) {
                skip = true;
            }
        }

        let Self {
            lighting,
            mut slots,
            notes,
            ..
        } = self;
        if !skip {
            let mut used_lightmap = false;
            for i in 0..slots.len() {
                if !slots[i].active
                    || slots[i].already_lit
                    || slots[i].holds != Content::Color
                    || slots[i].pass.diffuse.mapping == Mapping::Lightmap
                {
                    continue;
                }

                let mut normal: Option<(usize, bool)> = None;
                let mut specular: Option<usize> = None;
                let mut lightmap: Option<usize> = None;
                let diffuse_blend = slots[i].pass.blend;

                for (j, other) in slots.iter().enumerate().skip(i + 1) {
                    if !other.active || other.already_lit {
                        continue;
                    }
                    match other.holds {
                        Content::Normals if normal.is_none() => normal = Some((j, false)),
                        Content::NormalsAndHeight if normal.is_none() => normal = Some((j, true)),
                        Content::Reflectance if specular.is_none() => specular = Some(j),
                        Content::Color
                            if other.pass.diffuse.mapping == Mapping::Lightmap
                                && (!used_lightmap || !is_filter_blend(diffuse_blend)) =>
                        {
                            lightmap = Some(j);
                            used_lightmap = true;
                        }
                        _ => {}
                    }
                }

                let diffuse_slot = slots[i].pass.diffuse.clone();
                let tcgen = matches!(
                    diffuse_slot.mapping,
                    Mapping::Reflection | Mapping::Lightmap | Mapping::World(_)
                );
                let diffuse_lit = slots[i].pass.color == Color::LitByGrid;
                let vertex_lit = matches!(
                    slots[i].pass.color,
                    Color::VertexLit | Color::VertexExactLit
                );

                let source = if lightmap.is_some() {
                    Some(LightSource::Lightmap)
                } else if diffuse_lit {
                    Some(LightSource::LightVector)
                } else if vertex_lit {
                    Some(LightSource::LightVertex)
                } else {
                    None
                };

                let lm_slot = lightmap.map(|j| slots[j].pass.diffuse.clone());
                let dl_slot = if settings.deluxe_mapping && atlas.has_deluxemaps {
                    match (lm_slot.as_ref(), lighting.lightmap_page()) {
                        (Some(lm), Some(page)) => {
                            let mut deluxe = lm.clone();
                            if let Some(first) = deluxe.pictures.first_mut() {
                                *first = TextureRef::Deluxemap(page);
                            } else {
                                deluxe.pictures.push(TextureRef::Deluxemap(page));
                            }
                            Some(deluxe)
                        }
                        _ => None,
                    }
                } else {
                    None
                };

                let diffuse_img_meta =
                    diffuse_slot
                        .pictures
                        .first()
                        .copied()
                        .and_then(|tex| match tex {
                            TextureRef::Image(id) => resolve_meta(id),
                            other => builtin_meta(other, settings.merge_lightmaps),
                        });

                let mut normal_slot = None;
                let mut uses_parallax = false;
                if settings.normal_mapping {
                    if let Some((j, parallax)) = normal {
                        normal_slot = Some(slots[j].pass.diffuse.clone());
                        if parallax && settings.parse.parallax {
                            uses_parallax = true;
                        }
                        slots[i].pass.normal_scale = slots[j].pass.normal_scale;
                    } else if source.is_some()
                        && let Some((ref img_name, img_flags)) = diffuse_img_meta
                    {
                        let flags = img_flags
                            .without(ImageFlags::DERIVE_NORMALS)
                            .with(ImageFlags::NO_LIGHT_SCALE);
                        let base = strip_extension(img_name);
                        let mut candidate = append_qpath(&base, b"_nh");
                        let mut parallax = false;
                        let mut found = match lookup(AssetQuery::Image {
                            name: &candidate,
                            kind: ImageKind::NormalHeight,
                            flags,
                        }) {
                            Some(AssetFound::Image(meta)) => {
                                parallax = true;
                                Some(meta)
                            }
                            _ => None,
                        };
                        if found.is_none() {
                            candidate.pop();
                            if let Some(AssetFound::Image(meta)) = lookup(AssetQuery::Image {
                                name: &candidate,
                                kind: ImageKind::Normal,
                                flags,
                            }) {
                                found = Some(meta);
                            }
                        }
                        if let Some(meta) = found {
                            let id = meta.id;
                            register_meta(meta);
                            normal_slot =
                                Some(single_companion_slot(&diffuse_slot, TextureRef::Image(id)));
                            if parallax && settings.parse.parallax {
                                uses_parallax = true;
                            }
                            slots[i].pass.normal_scale = [
                                settings.parse.normal_scale[0],
                                settings.parse.normal_scale[1],
                                1.0,
                                settings.parse.parallax_depth,
                            ];
                        }
                    }
                }

                let mut specular_slot = None;
                if settings.specular_mapping {
                    if let Some(j) = specular {
                        specular_slot = Some(slots[j].pass.diffuse.clone());
                        slots[i].pass.reflectance = slots[j].pass.reflectance;
                    } else if source.is_some()
                        && let Some((ref img_name, img_flags)) = diffuse_img_meta
                    {
                        let flags = img_flags
                            .without(ImageFlags::DERIVE_NORMALS)
                            .with(ImageFlags::NO_LIGHT_SCALE);
                        let base = strip_extension(img_name);
                        let candidate = append_qpath(&base, b"_s");
                        if let Some(AssetFound::Image(meta)) = lookup(AssetQuery::Image {
                            name: &candidate,
                            kind: ImageKind::ColorAlpha,
                            flags,
                        }) {
                            let id = meta.id;
                            register_meta(meta);
                            specular_slot =
                                Some(single_companion_slot(&diffuse_slot, TextureRef::Image(id)));
                            slots[i].pass.reflectance = [Shine::Plain(1.0); 4];
                        }
                    }
                }

                let uses_texcoords = tcgen || !diffuse_slot.motions.is_empty();
                slots[i].already_lit = true;
                slots[i].pass.program = PassProgram::Lit(LitProgram {
                    source,
                    uses_texcoords,
                    uses_parallax,
                    lightmap: lm_slot,
                    deluxemap: dl_slot,
                    normal: normal_slot,
                    specular: specular_slot,
                });
            }

            for slot in &mut slots {
                if slot.active && slot.pass.diffuse.mapping == Mapping::Lightmap {
                    slot.active = false;
                }
            }
        }

        for slot in &mut slots {
            if slot.active && !slot.already_lit && slot.holds != Content::Color {
                slot.active = false;
            }
        }

        let mut passes: Vec<Pass> = slots
            .into_iter()
            .filter(|s| s.active)
            .map(|s| s.pass)
            .collect();

        if settings.sunlight_mode && !has_deforms {
            for pass in &mut passes {
                if pass.fog_fade != FogFade::Nothing || pass.diffuse.mapping != Mapping::Lightmap {
                    continue;
                }
                if pass.blend != [None; 2] && !is_filter_blend(pass.blend) {
                    continue;
                }
                let lightmap_slot = pass.diffuse.clone();
                if let Some(first) = pass.diffuse.pictures.first_mut() {
                    *first = TextureRef::White;
                } else {
                    pass.diffuse.pictures.push(TextureRef::White);
                }
                pass.diffuse.is_light = false;
                pass.diffuse.mapping = Mapping::Surface;

                let (deluxemap, normal, specular) = match &mut pass.program {
                    PassProgram::Lit(lit) => {
                        (lit.deluxemap.take(), lit.normal.take(), lit.specular.take())
                    }
                    PassProgram::Generic => (None, None, None),
                };
                pass.program = PassProgram::Lit(LitProgram {
                    source: Some(LightSource::Lightmap),
                    uses_texcoords: false,
                    uses_parallax: false,
                    lightmap: Some(lightmap_slot),
                    deluxemap,
                    normal,
                    specular,
                });
            }
        }

        if !has_deforms {
            for pass in &mut passes {
                if pass.fog_fade != FogFade::Nothing || pass.color != Color::LitByGrid {
                    continue;
                }
                let uses_texcoords =
                    pass.diffuse.mapping != Mapping::Surface || !pass.diffuse.motions.is_empty();
                let (lightmap, deluxemap, normal, specular) = match &mut pass.program {
                    PassProgram::Lit(lit) => (
                        lit.lightmap.take(),
                        lit.deluxemap.take(),
                        lit.normal.take(),
                        lit.specular.take(),
                    ),
                    PassProgram::Generic => (None, None, None, None),
                };
                pass.program = PassProgram::Lit(LitProgram {
                    source: Some(LightSource::LightVector),
                    uses_texcoords,
                    uses_parallax: false,
                    lightmap,
                    deluxemap,
                    normal,
                    specular,
                });
            }
        }

        (passes, notes)
    }
}

fn can_collapse(slots: &[WorkSlot]) -> bool {
    for slot in slots.iter().filter(|s| s.active) {
        if slot.pass.fog_fade != FogFade::Nothing {
            return false;
        }
        if slot.pass.diffuse.mapping == Mapping::Lightmap && !is_filter_blend(slot.pass.blend) {
            return false;
        }
        if matches!(slot.pass.alpha, Alpha::Highlight | Alpha::Portal) {
            return false;
        }
    }
    true
}

fn single_companion_slot(template: &TextureSlot, tex: TextureRef) -> TextureSlot {
    let mut slot = template.clone();
    slot.pictures = vec![tex];
    slot.anim_count = 0;
    slot
}

fn vertex_needs(
    defaulted: bool,
    deforms: &[Deform],
    passes: &[Pass],
    settings: &FinishSettings,
) -> VertexNeeds {
    let mut needs = VertexNeeds {
        position: true,
        normal: true,
        ..VertexNeeds::default()
    };
    if defaulted {
        needs.texcoord = true;
        return needs;
    }

    for deform in deforms {
        match deform {
            Deform::Bulge { .. } => {
                needs.normal = true;
                needs.texcoord = true;
            }
            Deform::Sprite => {
                needs.normal = true;
                needs.color = true;
            }
            Deform::Wave { .. } | Deform::Normals { .. } | Deform::Text(_) => {
                needs.normal = true;
            }
            Deform::Nothing | Deform::Move { .. } | Deform::Shadow | Deform::LongSprite => {}
        }
    }

    let apply_slot = |slot: &TextureSlot, needs: &mut VertexNeeds| {
        if slot.pictures.is_empty() {
            return;
        }
        match slot.mapping {
            Mapping::Surface => needs.texcoord = true,
            Mapping::Lightmap => needs.lightcoord = true,
            Mapping::Reflection => needs.normal = true,
            Mapping::World(_) => {}
        }
    };

    for pass in passes {
        if let PassProgram::Lit(lit) = &pass.program {
            needs.normal = true;
            if lit.source.is_some() && (settings.normal_mapping || settings.specular_mapping) {
                needs.tangent = true;
            }
            if matches!(
                lit.source,
                Some(LightSource::Lightmap | LightSource::LightVertex)
            ) {
                needs.light_direction = true;
            }
            for slot in [&lit.lightmap, &lit.normal, &lit.deluxemap, &lit.specular]
                .into_iter()
                .flatten()
            {
                apply_slot(slot, &mut needs);
            }
        }
        apply_slot(&pass.diffuse, &mut needs);

        match pass.color {
            Color::VertexExact
            | Color::Vertex
            | Color::VertexExactLit
            | Color::VertexLit
            | Color::VertexInverse => needs.color = true,
            Color::LitByGrid => needs.normal = true,
            _ => {}
        }
        match pass.alpha {
            Alpha::Highlight => needs.normal = true,
            Alpha::Vertex | Alpha::VertexInverse => needs.color = true,
            _ => {}
        }
    }

    needs
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn finalize_material(
    name: &[u8],
    lighting: Lighting,
    real_lightmap: i32,
    defaulted: bool,
    mut material: Material,
    sky: Option<CompiledSky>,
    slots: Vec<WorkSlot>,
    mut had_lightmap: bool,
    settings: &FinishSettings,
    atlas: &AtlasLayout,
    resolve_meta: &impl Fn(u32) -> Option<(Vec<u8>, ImageFlags)>,
    register_meta: &mut impl FnMut(ImageMeta),
    lookup: &mut impl FnMut(AssetQuery<'_>) -> Option<AssetFound>,
) -> (CompiledMaterial, Vec<Note>) {
    if material.sort == 0.0 {
        material.sort = sort::OPAQUE;
    }

    let mut pipeline = Pipeline {
        name,
        lighting,
        slots,
        notes: Vec::new(),
    };

    if pipeline.slots.len() > 1
        && ((settings.vertex_light && !settings.ui_fullscreen) || settings.permedia2)
    {
        pipeline.reduce_for_vertex_light(material.sort);
        had_lightmap = false;
    }

    if settings.merge_lightmaps && atlas.cols > 0 && lighting.lightmap_page().is_some() {
        pipeline.rewrite_atlas_coords(real_lightmap, atlas);
    }

    let has_deforms = !material.deforms.is_empty();
    let (passes, mut notes) = pipeline.collapse_passes(
        has_deforms,
        settings,
        atlas,
        resolve_meta,
        register_meta,
        lookup,
    );

    if lighting.lightmap_page().is_some() && !had_lightmap {
        let text = fill(
            "WARNING: shader '$' has lightmap but no lightmap stage!\n",
            name,
            &[],
        );
        notes.push(Note {
            developer: true,
            text,
        });
    }

    if passes.is_empty() && sky.is_none() {
        material.sort = sort::FOG;
    }

    let draw_path = if sky.is_some() {
        DrawPath::Sky
    } else {
        DrawPath::Generic
    };
    let needs = vertex_needs(defaulted, &material.deforms, &passes, settings);
    let fog_pass = if material.sort <= sort::OPAQUE {
        FogPass::Equal
    } else if material.content_flags & CONTENTS_FOG != 0 {
        FogPass::LessOrEqual
    } else {
        FogPass::None
    };

    let compiled = CompiledMaterial {
        passes,
        deforms: material.deforms,
        sort: material.sort,
        fog_pass,
        draw_path,
        vertex_needs: needs,
        portal: material.portal,
        portal_range: material.portal_range,
        sides: material.sides,
        raised: material.raised,
        mergeable: material.mergeable,
        single_size: material.single_size,
        full_detail: material.full_detail,
        sky,
        fog: material.fog,
        surface_flags: material.surface_flags,
        content_flags: material.content_flags,
        last_moment: material.last_moment,
    };
    (compiled, notes)
}
