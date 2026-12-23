//! Maps: `.bsp` files, version 46.
use core::marker::PhantomData;

use crate::fields::Fields;

pub const VERSION: i32 = 46;

const HEADER: usize = 8 + LUMPS * 8;
const LUMPS: usize = 17;

/// The parts of a map, under their numbers in the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lump {
    Entities = 0,
    Shaders = 1,
    Planes = 2,
    Nodes = 3,
    Leaves = 4,
    LeafSurfaces = 5,
    LeafBrushes = 6,
    Models = 7,
    Brushes = 8,
    BrushSides = 9,
    Vertices = 10,
    DrawIndexes = 11,
    Fogs = 12,
    Surfaces = 13,
    Lightmaps = 14,
    LightGrid = 15,
    Visibility = 16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Version(i32),
    /// The file ends before this part does.
    CutOff,
    /// Not a whole number of records.
    UnevenSize(Lump),
}

/// A map file whose parts all lie inside it.
#[derive(Clone, Copy)]
pub struct Bsp<'a> {
    file: &'a [u8],
}

impl<'a> Bsp<'a> {
    pub fn open(file: &'a [u8]) -> Result<Self, Error> {
        if file.len() < HEADER {
            return Err(Error::CutOff);
        }
        let mut header = Fields(file);
        header.skip(4);
        match header.int() {
            VERSION => Ok(Self { file }),
            other => Err(Error::Version(other)),
        }
    }

    pub fn bytes(&self, lump: Lump) -> Result<&'a [u8], Error> {
        let mut entry = Fields(&self.file[8 + lump as usize * 8..]);
        let (offset, length) = (entry.int(), entry.int());
        let range = usize::try_from(offset)
            .ok()
            .zip(usize::try_from(length).ok());
        range
            .and_then(|(offset, length)| self.file.get(offset..)?.get(..length))
            .ok_or(Error::CutOff)
    }

    pub fn records<T: Record>(&self, lump: Lump) -> Result<Records<'a, T>, Error> {
        let bytes = self.bytes(lump)?;
        if !bytes.len().is_multiple_of(T::SIZE) {
            return Err(Error::UnevenSize(lump));
        }
        Ok(Records {
            bytes,
            kind: PhantomData,
        })
    }
}

/// Something a lump is an array of.
pub trait Record: Sized {
    const SIZE: usize;
    fn read(fields: Fields) -> Self;
}

#[derive(Clone, Copy)]
pub struct Records<'a, T> {
    bytes: &'a [u8],
    kind: PhantomData<T>,
}

impl<'a, T: Record> Records<'a, T> {
    pub fn len(&self) -> usize {
        self.bytes.len() / T::SIZE
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    pub fn get(&self, index: usize) -> Option<T> {
        let start = index.checked_mul(T::SIZE)?;
        Some(T::read(Fields(self.bytes.get(start..)?.get(..T::SIZE)?)))
    }

    pub fn iter(&self) -> impl Iterator<Item = T> + use<'a, T> {
        self.bytes
            .chunks_exact(T::SIZE)
            .map(|record| T::read(Fields(record)))
    }
}

impl Record for i32 {
    const SIZE: usize = 4;
    fn read(mut f: Fields) -> Self {
        f.int()
    }
}

/// What a material means to the game. Its name is left out.
pub struct Shader {
    pub surface_flags: i32,
    pub contents: i32,
}

impl Record for Shader {
    const SIZE: usize = 72;
    fn read(mut f: Fields) -> Self {
        f.skip(64);
        Self {
            surface_flags: f.int(),
            contents: f.int(),
        }
    }
}

pub struct Plane {
    pub normal: [f32; 3],
    pub dist: f32,
}

impl Record for Plane {
    const SIZE: usize = 16;
    fn read(mut f: Fields) -> Self {
        Self {
            normal: f.vector(),
            dist: f.float(),
        }
    }
}

pub struct Node {
    pub plane: i32,
    /// In front of the plane and behind it. Negative: leaf `-1 - child`.
    pub children: [i32; 2],
}

impl Record for Node {
    const SIZE: usize = 36;
    fn read(mut f: Fields) -> Self {
        Self {
            plane: f.int(),
            children: [f.int(), f.int()],
        }
    }
}

/// First entry and count.
pub type Span = (i32, i32);

pub struct Leaf {
    pub cluster: i32,
    pub area: i32,
    /// In [`Lump::LeafSurfaces`].
    pub surfaces: Span,
    /// In [`Lump::LeafBrushes`].
    pub brushes: Span,
}

impl Record for Leaf {
    const SIZE: usize = 48;
    fn read(mut f: Fields) -> Self {
        let (cluster, area) = (f.int(), f.int());
        f.skip(24);
        Self {
            cluster,
            area,
            surfaces: (f.int(), f.int()),
            brushes: (f.int(), f.int()),
        }
    }
}

pub struct Model {
    pub mins: [f32; 3],
    pub maxs: [f32; 3],
    /// In [`Lump::Surfaces`].
    pub surfaces: Span,
    /// In [`Lump::Brushes`].
    pub brushes: Span,
}

impl Record for Model {
    const SIZE: usize = 40;
    fn read(mut f: Fields) -> Self {
        Self {
            mins: f.vector(),
            maxs: f.vector(),
            surfaces: (f.int(), f.int()),
            brushes: (f.int(), f.int()),
        }
    }
}

pub struct Brush {
    /// In [`Lump::BrushSides`]. The first six face along the axes.
    pub sides: Span,
    pub shader: i32,
}

impl Record for Brush {
    const SIZE: usize = 12;
    fn read(mut f: Fields) -> Self {
        Self {
            sides: (f.int(), f.int()),
            shader: f.int(),
        }
    }
}

pub struct BrushSide {
    pub plane: i32,
    pub shader: i32,
}

impl Record for BrushSide {
    const SIZE: usize = 8;
    fn read(mut f: Fields) -> Self {
        Self {
            plane: f.int(),
            shader: f.int(),
        }
    }
}

pub struct Vertex {
    pub position: [f32; 3],
}

impl Record for Vertex {
    const SIZE: usize = 44;
    fn read(mut f: Fields) -> Self {
        Self {
            position: f.vector(),
        }
    }
}

pub struct Surface {
    pub shader: i32,
    pub kind: i32,
    pub first_vertex: i32,
    /// Control points, if this is a patch.
    pub patch_size: [i32; 2],
}

impl Surface {
    pub const PATCH: i32 = 2;
}

impl Record for Surface {
    const SIZE: usize = 104;
    fn read(mut f: Fields) -> Self {
        let shader = f.int();
        f.skip(4);
        let (kind, first_vertex) = (f.int(), f.int());
        f.skip(80);
        Self {
            shader,
            kind,
            first_vertex,
            patch_size: [f.int(), f.int()],
        }
    }
}

/// Full shader record (`dshader_t`) including the 64-byte shader path.
#[derive(Clone, Copy, Debug)]
pub struct ShaderInfo {
    pub name: [u8; 64],
    pub surface_flags: i32,
    pub contents: i32,
}

impl Record for ShaderInfo {
    const SIZE: usize = 72;
    fn read(mut f: Fields) -> Self {
        Self {
            name: f.bytes(),
            surface_flags: f.int(),
            contents: f.int(),
        }
    }
}

/// Full BSP node (`dnode_t`) including integer bounding box.
#[derive(Clone, Copy, Debug)]
pub struct NodeInfo {
    pub plane: i32,
    pub children: [i32; 2],
    pub mins: [i32; 3],
    pub maxs: [i32; 3],
}

impl Record for NodeInfo {
    const SIZE: usize = 36;
    fn read(mut f: Fields) -> Self {
        Self {
            plane: f.int(),
            children: [f.int(), f.int()],
            mins: f.ints3(),
            maxs: f.ints3(),
        }
    }
}

/// Full BSP leaf (`dleaf_t`) including integer bounding box.
#[derive(Clone, Copy, Debug)]
pub struct LeafInfo {
    pub cluster: i32,
    pub area: i32,
    pub mins: [i32; 3],
    pub maxs: [i32; 3],
    pub surfaces: Span,
    pub brushes: Span,
}

impl Record for LeafInfo {
    const SIZE: usize = 48;
    fn read(mut f: Fields) -> Self {
        Self {
            cluster: f.int(),
            area: f.int(),
            mins: f.ints3(),
            maxs: f.ints3(),
            surfaces: (f.int(), f.int()),
            brushes: (f.int(), f.int()),
        }
    }
}

/// Full BSP vertex (`drawVert_t`).
#[derive(Clone, Copy, Debug)]
pub struct DrawVert {
    pub xyz: [f32; 3],
    pub st: [f32; 2],
    pub lightmap: [f32; 2],
    pub normal: [f32; 3],
    pub color: [u8; 4],
}

impl Record for DrawVert {
    const SIZE: usize = 44;
    fn read(mut f: Fields) -> Self {
        Self {
            xyz: f.vector(),
            st: f.pair(),
            lightmap: f.pair(),
            normal: f.vector(),
            color: f.bytes(),
        }
    }
}

/// Fog brush record (`dfog_t`).
#[derive(Clone, Copy, Debug)]
pub struct FogRecord {
    pub shader: [u8; 64],
    pub brush_num: i32,
    pub visible_side: i32,
}

impl Record for FogRecord {
    const SIZE: usize = 72;
    fn read(mut f: Fields) -> Self {
        Self {
            shader: f.bytes(),
            brush_num: f.int(),
            visible_side: f.int(),
        }
    }
}

/// Full BSP surface record (`dsurface_t`).
#[derive(Clone, Copy, Debug)]
pub struct FullSurface {
    pub shader_num: i32,
    pub fog_num: i32,
    pub surface_type: i32,
    pub first_vert: i32,
    pub num_verts: i32,
    pub first_index: i32,
    pub num_indexes: i32,
    pub lightmap_num: i32,
    pub lightmap_rect: [i32; 4],
    pub lightmap_origin: [f32; 3],
    pub lightmap_vecs: [[f32; 3]; 3],
    pub patch_width: i32,
    pub patch_height: i32,
}

impl FullSurface {
    pub const PLANAR: i32 = 1;
    pub const PATCH: i32 = 2;
    pub const TRIANGLE_SOUP: i32 = 3;
    pub const FLARE: i32 = 4;
}

impl Record for FullSurface {
    const SIZE: usize = 104;
    fn read(mut f: Fields) -> Self {
        Self {
            shader_num: f.int(),
            fog_num: f.int(),
            surface_type: f.int(),
            first_vert: f.int(),
            num_verts: f.int(),
            first_index: f.int(),
            num_indexes: f.int(),
            lightmap_num: f.int(),
            lightmap_rect: [f.int(), f.int(), f.int(), f.int()],
            lightmap_origin: f.vector(),
            lightmap_vecs: [f.vector(), f.vector(), f.vector()],
            patch_width: f.int(),
            patch_height: f.int(),
        }
    }
}
