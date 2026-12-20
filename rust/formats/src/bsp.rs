//! Maps: `.bsp` files, version 46.
use core::marker::PhantomData;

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
    Surfaces = 13,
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
        let range = usize::try_from(offset).ok().zip(usize::try_from(length).ok());
        range
            .and_then(|(offset, length)| self.file.get(offset..)?.get(..length))
            .ok_or(Error::CutOff)
    }

    pub fn records<T: Record>(&self, lump: Lump) -> Result<Records<'a, T>, Error> {
        let bytes = self.bytes(lump)?;
        if !bytes.len().is_multiple_of(T::SIZE) {
            return Err(Error::UnevenSize(lump));
        }
        Ok(Records { bytes, kind: PhantomData })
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
        self.bytes.chunks_exact(T::SIZE).map(|record| T::read(Fields(record)))
    }
}

/// Little-endian values, one after the other. Records are whole when they get
/// here, so there is always a next one.
pub struct Fields<'a>(&'a [u8]);

impl Fields<'_> {
    fn skip(&mut self, bytes: usize) {
        self.0 = &self.0[bytes..];
    }

    fn int(&mut self) -> i32 {
        let (value, rest) = self.0.split_first_chunk().expect("a whole record");
        self.0 = rest;
        i32::from_le_bytes(*value)
    }

    fn float(&mut self) -> f32 {
        f32::from_bits(self.int() as u32)
    }

    fn vector(&mut self) -> [f32; 3] {
        [self.float(), self.float(), self.float()]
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
        Self { surface_flags: f.int(), contents: f.int() }
    }
}

pub struct Plane {
    pub normal: [f32; 3],
    pub dist: f32,
}

impl Record for Plane {
    const SIZE: usize = 16;
    fn read(mut f: Fields) -> Self {
        Self { normal: f.vector(), dist: f.float() }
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
        Self { plane: f.int(), children: [f.int(), f.int()] }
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
        Self { cluster, area, surfaces: (f.int(), f.int()), brushes: (f.int(), f.int()) }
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
        Self { sides: (f.int(), f.int()), shader: f.int() }
    }
}

pub struct BrushSide {
    pub plane: i32,
    pub shader: i32,
}

impl Record for BrushSide {
    const SIZE: usize = 8;
    fn read(mut f: Fields) -> Self {
        Self { plane: f.int(), shader: f.int() }
    }
}

pub struct Vertex {
    pub position: [f32; 3],
}

impl Record for Vertex {
    const SIZE: usize = 44;
    fn read(mut f: Fields) -> Self {
        Self { position: f.vector() }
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
        Self { shader, kind, first_vertex, patch_size: [f.int(), f.int()] }
    }
}
