//! Animated models, `.md3`, `.mdr`, and `.iqm`: frame bounds, tags,
//! surfaces, vertices, and skeletal pose data.
use alloc::vec;
use alloc::vec::Vec;

use crate::fields::Fields;

/// Where a tag is, and the directions of its axes.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub struct Placement {
    pub origin: [f32; 3],
    pub axes: [[f32; 3]; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Neither of the two formats, or another version of one.
    Unknown,
    NoFrames,
    /// The file ends before its frames or tags do.
    CutOff,
    /// A tag on a bone that the model does not have.
    NoSuchBone,
}

/// How the tags are stored.
#[derive(Clone, Copy)]
enum Tags {
    /// `.md3`: each frame has its own.
    Placed,
    /// `.mdr`: they are bones, which are part of the frame.
    Bones { packed: bool },
}

/// Records of one size in the file.
#[derive(Clone, Copy)]
struct Table<'a> {
    bytes: &'a [u8],
    record: usize,
}

impl<'a> Table<'a> {
    fn new(file: &'a [u8], offset: i32, count: usize, record: usize) -> Result<Self, Error> {
        if count == 0 {
            return Ok(Self { bytes: &[], record }); // wherever it claims to be
        }
        let start = usize::try_from(offset).map_err(|_| Error::CutOff)?;
        let bytes = count
            .checked_mul(record)
            .and_then(|length| file.get(start..)?.get(..length));
        Ok(Self {
            bytes: bytes.ok_or(Error::CutOff)?,
            record,
        })
    }

    fn get(&self, index: usize) -> &'a [u8] {
        &self.bytes[index * self.record..][..self.record]
    }
}

/// A model file whose frames and tags all lie inside it.
#[derive(Clone, Copy)]
pub struct Model<'a> {
    frame_count: usize,
    tag_count: usize,
    frames: Table<'a>,
    tags: Table<'a>,
    kind: Tags,
}

impl<'a> Model<'a> {
    pub fn open(file: &'a [u8]) -> Result<Self, Error> {
        let (magic, _) = file.split_first_chunk::<8>().ok_or(Error::CutOff)?;
        match magic {
            b"IDP3\x0f\0\0\0" => Self::open_md3(file),
            b"RDM5\x02\0\0\0" => Self::open_mdr(file),
            _ => Err(Error::Unknown),
        }
    }

    fn open_md3(file: &'a [u8]) -> Result<Self, Error> {
        let mut header = Fields(file.get(76..108).ok_or(Error::CutOff)?);
        let (frames, tags) = (header.int(), header.int());
        header.skip(8);
        let (frames_at, tags_at) = (header.int(), header.int());

        let (frame_count, tag_count) = counts(frames, tags)?;
        let all_tags = frame_count.checked_mul(tag_count).ok_or(Error::CutOff)?;
        let frames = Table::new(file, frames_at, frame_count, 56)?;
        let tags = Table::new(file, tags_at, all_tags, 112)?;
        Ok(Self {
            frame_count,
            tag_count,
            frames,
            tags,
            kind: Tags::Placed,
        })
    }

    fn open_mdr(file: &'a [u8]) -> Result<Self, Error> {
        let mut header = Fields(file.get(72..104).ok_or(Error::CutOff)?);
        let (frames, bones, frames_at) = (header.int(), header.int(), header.int());
        header.skip(8);
        let (tags, tags_at) = (header.int(), header.int());

        let (frame_count, tag_count) = counts(frames, tags)?;
        // A negative offset says that the bones are packed
        let packed = frames_at < 0;
        let (head, bone) = if packed { (40, 24) } else { (56, 48) };
        let bone_count = usize::try_from(bones).map_err(|_| Error::CutOff)?;
        let record = bone_count
            .checked_mul(bone)
            .and_then(|size| size.checked_add(head));
        let frames = Table::new(
            file,
            frames_at.saturating_abs(),
            frame_count,
            record.ok_or(Error::CutOff)?,
        )?;
        let tags = Table::new(file, tags_at, tag_count, 36)?;
        let model = Self {
            frame_count,
            tag_count,
            frames,
            tags,
            kind: Tags::Bones { packed },
        };
        if (0..tag_count).any(|tag| model.bone_of(tag) >= bone_count) {
            return Err(Error::NoSuchBone);
        }
        Ok(model)
    }

    /// At least one.
    pub fn frame_count(&self) -> usize {
        self.frame_count
    }

    pub fn tag_count(&self) -> usize {
        self.tag_count
    }

    /// Lowest and highest corner.
    pub fn bounds(&self, frame: usize) -> [[f32; 3]; 2] {
        let mut record = Fields(self.frames.get(frame));
        [record.vector(), record.vector()]
    }

    /// For `.md3`, the name in the first frame counts.
    pub fn tag_name(&self, tag: usize) -> &'a [u8] {
        let record = self.tags.get(tag);
        // The last byte is not used, even if it is not zero
        let name = match self.kind {
            Tags::Placed => &record[..63],
            Tags::Bones { .. } => &record[4..35],
        };
        name.split(|&byte| byte == 0).next().unwrap_or(name)
    }

    pub fn placement(&self, frame: usize, tag: usize) -> Placement {
        match self.kind {
            Tags::Placed => {
                let mut record = Fields(&self.tags.get(frame * self.tag_count + tag)[64..]);
                Placement {
                    origin: record.vector(),
                    axes: [record.vector(), record.vector(), record.vector()],
                }
            }
            Tags::Bones { packed: false } => {
                let bone = &self.frames.get(frame)[56 + self.bone_of(tag) * 48..];
                let mut bone = Fields(bone);
                let rows: [[f32; 4]; 3] =
                    core::array::from_fn(|_| core::array::from_fn(|_| bone.float()));
                placed(rows.map(|row| row[3]), rows.map(|[x, y, z, _]| [x, y, z]))
            }
            Tags::Bones { packed: true } => {
                let mut bone = Fields(&self.frames.get(frame)[40 + self.bone_of(tag) * 24..]);
                let mut next = |scale: f32| (i32::from(bone.short()) - 0x8000) as f32 * scale;
                let origin = [next(1.0 / 64.0), next(1.0 / 64.0), next(1.0 / 64.0)];
                let unit = 1.0 / 32766.0;
                placed(
                    origin,
                    core::array::from_fn(|_| [next(unit), next(unit), next(unit)]),
                )
            }
        }
    }

    fn bone_of(&self, tag: usize) -> usize {
        usize::try_from(Fields(self.tags.get(tag)).int()).unwrap_or(usize::MAX)
    }
}

fn counts(frames: i32, tags: i32) -> Result<(usize, usize), Error> {
    let frames = usize::try_from(frames)
        .ok()
        .filter(|&frames| frames > 0)
        .ok_or(Error::NoFrames)?;
    Ok((frames, usize::try_from(tags).map_err(|_| Error::CutOff)?))
}

/// The axes of a bone are the columns of its matrix.
fn placed(origin: [f32; 3], rows: [[f32; 3]; 3]) -> Placement {
    Placement {
        origin,
        axes: core::array::from_fn(|axis| rows.map(|row| row[axis])),
    }
}

fn cstr_trim(raw: &[u8]) -> Vec<u8> {
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    raw[..end].to_vec()
}

fn checked_slice(buf: &[u8], offset: usize, len: usize) -> Result<&[u8], Error> {
    buf.get(offset..)
        .and_then(|s| s.get(..len))
        .ok_or(Error::CutOff)
}

fn offset_usize(v: i32) -> Result<usize, Error> {
    usize::try_from(v).map_err(|_| Error::CutOff)
}

// ---------------------------------------------------------------------------
// Full `.md3` mesh reader
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Md3Frame {
    pub bounds: [[f32; 3]; 2],
    pub local_origin: [f32; 3],
    pub radius: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Md3Vertex {
    pub xyz: [i16; 3],
    pub normal: u16,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Md3Surface {
    pub name: Vec<u8>,
    pub shader_names: Vec<Vec<u8>>,
    pub triangles: Vec<[u32; 3]>,
    pub sts: Vec<[f32; 2]>,
    /// `num_frames * num_verts` entries, frame-major.
    pub verts: Vec<Md3Vertex>,
    pub num_verts: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Md3Mesh {
    pub frames: Vec<Md3Frame>,
    pub surfaces: Vec<Md3Surface>,
}

/// Parse all frames and surfaces of a Quake III `.md3` file (version 15).
pub fn parse_md3(file: &[u8]) -> Result<Md3Mesh, Error> {
    let (magic, _) = file.split_first_chunk::<8>().ok_or(Error::CutOff)?;
    if magic != b"IDP3\x0f\0\0\0" {
        return Err(Error::Unknown);
    }
    let mut header = Fields(checked_slice(file, 76, 32)?);
    let num_frames = header.int();
    let _num_tags = header.int();
    let num_surfaces = header.int();
    let _num_skins = header.int();
    let ofs_frames = header.int();
    let _ofs_tags = header.int();
    let ofs_surfaces = header.int();
    let _ofs_end = header.int();

    let frame_count = usize::try_from(num_frames)
        .ok()
        .filter(|&n| n > 0)
        .ok_or(Error::NoFrames)?;
    let surf_count = offset_usize(num_surfaces)?;

    let frames_table = Table::new(file, ofs_frames, frame_count, 56)?;
    let mut frames = Vec::with_capacity(frame_count);
    for i in 0..frame_count {
        let mut f = Fields(frames_table.get(i));
        let bounds = [f.vector(), f.vector()];
        let local_origin = f.vector();
        let radius = f.float();
        frames.push(Md3Frame {
            bounds,
            local_origin,
            radius,
        });
    }

    let mut surfaces = Vec::with_capacity(surf_count);
    let mut cursor = offset_usize(ofs_surfaces)?;
    for _ in 0..surf_count {
        let s_hdr = checked_slice(file, cursor, 108)?;
        let mut f = Fields(s_hdr);
        let _ident = f.int();
        let name = cstr_trim(&f.bytes::<64>());
        let _flags = f.int();
        let s_frames = offset_usize(f.int())?;
        let s_shaders = offset_usize(f.int())?;
        let s_verts = offset_usize(f.int())?;
        let s_tris = offset_usize(f.int())?;
        let ofs_tris = offset_usize(f.int())?;
        let ofs_shaders = offset_usize(f.int())?;
        let ofs_st = offset_usize(f.int())?;
        let ofs_xyz = offset_usize(f.int())?;
        let ofs_end = offset_usize(f.int())?;

        if s_frames != frame_count {
            return Err(Error::CutOff);
        }

        let surf_slice = file.get(cursor..).ok_or(Error::CutOff)?;

        let shader_tbl = Table::new(surf_slice, ofs_shaders as i32, s_shaders, 68)?;
        let mut shader_names = Vec::with_capacity(s_shaders);
        for j in 0..s_shaders {
            shader_names.push(cstr_trim(&shader_tbl.get(j)[..64]));
        }

        let tri_tbl = Table::new(surf_slice, ofs_tris as i32, s_tris, 12)?;
        let mut triangles = Vec::with_capacity(s_tris);
        for j in 0..s_tris {
            let mut tf = Fields(tri_tbl.get(j));
            let [a, b, c] = tf.ints3();
            if a < 0
                || b < 0
                || c < 0
                || a as usize >= s_verts
                || b as usize >= s_verts
                || c as usize >= s_verts
            {
                return Err(Error::CutOff);
            }
            triangles.push([a as u32, b as u32, c as u32]);
        }

        let st_tbl = Table::new(surf_slice, ofs_st as i32, s_verts, 8)?;
        let mut sts = Vec::with_capacity(s_verts);
        for j in 0..s_verts {
            sts.push(Fields(st_tbl.get(j)).pair());
        }

        let total_verts = s_verts.checked_mul(frame_count).ok_or(Error::CutOff)?;
        let xyz_tbl = Table::new(surf_slice, ofs_xyz as i32, total_verts, 8)?;
        let mut verts = Vec::with_capacity(total_verts);
        for j in 0..total_verts {
            let mut vf = Fields(xyz_tbl.get(j));
            let x = vf.short() as i16;
            let y = vf.short() as i16;
            let z = vf.short() as i16;
            let normal = vf.short();
            verts.push(Md3Vertex {
                xyz: [x, y, z],
                normal,
            });
        }

        surfaces.push(Md3Surface {
            name,
            shader_names,
            triangles,
            sts,
            verts,
            num_verts: s_verts,
        });

        cursor = cursor.checked_add(ofs_end).ok_or(Error::CutOff)?;
    }

    Ok(Md3Mesh { frames, surfaces })
}

// ---------------------------------------------------------------------------
// Full `.mdr` skeletal model reader
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MdrWeight {
    pub bone_index: u32,
    pub weight: f32,
    pub offset: [f32; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub struct MdrVertex {
    pub normal: [f32; 3],
    pub st: [f32; 2],
    pub weights: Vec<MdrWeight>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MdrSurface {
    pub name: Vec<u8>,
    pub shader_name: Vec<u8>,
    pub triangles: Vec<[u32; 3]>,
    pub verts: Vec<MdrVertex>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MdrFrame {
    pub bounds: [[f32; 3]; 2],
    pub local_origin: [f32; 3],
    pub radius: f32,
    /// Uncompressed 3x4 row-major bone matrices (`[row][col]`).
    pub bones: Vec<[[f32; 4]; 3]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MdrMesh {
    pub frames: Vec<MdrFrame>,
    pub lods: Vec<Vec<MdrSurface>>,
}

/// Parse frames (decompressing packed bones if needed) and LOD surfaces of a
/// `.mdr` file (version 2).
pub fn parse_mdr(file: &[u8]) -> Result<MdrMesh, Error> {
    let (magic, _) = file.split_first_chunk::<8>().ok_or(Error::CutOff)?;
    if magic != b"RDM5\x02\0\0\0" {
        return Err(Error::Unknown);
    }
    let mut header = Fields(checked_slice(file, 72, 36)?);
    let num_frames = header.int();
    let num_bones = header.int();
    let ofs_frames = header.int();
    let num_lods = header.int();
    let ofs_lods = header.int();
    let _num_tags = header.int();
    let _ofs_tags = header.int();
    let _ofs_end = header.int();

    let frame_count = usize::try_from(num_frames)
        .ok()
        .filter(|&n| n > 0)
        .ok_or(Error::NoFrames)?;
    let bone_count = offset_usize(num_bones)?;
    let lod_count = offset_usize(num_lods)?;

    let packed = ofs_frames < 0;
    let (head_size, bone_size) = if packed { (40, 24) } else { (56, 48) };
    let frame_record = bone_count
        .checked_mul(bone_size)
        .and_then(|n| n.checked_add(head_size))
        .ok_or(Error::CutOff)?;
    let frames_tbl = Table::new(file, ofs_frames.saturating_abs(), frame_count, frame_record)?;

    let mut frames = Vec::with_capacity(frame_count);
    for i in 0..frame_count {
        let rec = frames_tbl.get(i);
        let mut f = Fields(rec);
        let bounds = [f.vector(), f.vector()];
        let local_origin = f.vector();
        let radius = f.float();
        if !packed {
            f.skip(16);
        }
        let mut bones = Vec::with_capacity(bone_count);
        for _ in 0..bone_count {
            if packed {
                let mut next = |scale: f32| (i32::from(f.short()) - 0x8000) as f32 * scale;
                let tx = next(1.0 / 64.0);
                let ty = next(1.0 / 64.0);
                let tz = next(1.0 / 64.0);
                let u = 1.0 / 32766.0;
                let m0 = [next(u), next(u), next(u), tx];
                let m1 = [next(u), next(u), next(u), ty];
                let m2 = [next(u), next(u), next(u), tz];
                bones.push([m0, m1, m2]);
            } else {
                let rows: [[f32; 4]; 3] =
                    core::array::from_fn(|_| core::array::from_fn(|_| f.float()));
                bones.push(rows);
            }
        }
        frames.push(MdrFrame {
            bounds,
            local_origin,
            radius,
            bones,
        });
    }

    let mut lods = Vec::with_capacity(lod_count);
    let mut lod_cursor = offset_usize(ofs_lods)?;
    for _ in 0..lod_count {
        let mut lf = Fields(checked_slice(file, lod_cursor, 12)?);
        let num_surfaces = offset_usize(lf.int())?;
        let ofs_surfaces = offset_usize(lf.int())?;
        let lod_end = offset_usize(lf.int())?;

        let mut surf_cursor = lod_cursor.checked_add(ofs_surfaces).ok_or(Error::CutOff)?;
        let mut surfaces = Vec::with_capacity(num_surfaces);
        for _ in 0..num_surfaces {
            let sh = checked_slice(file, surf_cursor, 168)?;
            let mut sf = Fields(sh);
            let _ident = sf.int();
            let name = cstr_trim(&sf.bytes::<64>());
            let shader_name = cstr_trim(&sf.bytes::<64>());
            let _shader_idx = sf.int();
            let _ofs_header = sf.int();
            let num_verts = offset_usize(sf.int())?;
            let ofs_verts = offset_usize(sf.int())?;
            let num_tris = offset_usize(sf.int())?;
            let ofs_tris = offset_usize(sf.int())?;
            let _num_bone_refs = sf.int();
            let _ofs_bone_refs = sf.int();
            let surf_end = offset_usize(sf.int())?;

            let surf_slice = file.get(surf_cursor..).ok_or(Error::CutOff)?;
            let tri_tbl = Table::new(surf_slice, ofs_tris as i32, num_tris, 12)?;
            let mut triangles = Vec::with_capacity(num_tris);
            for j in 0..num_tris {
                let [a, b, c] = Fields(tri_tbl.get(j)).ints3();
                if a < 0
                    || b < 0
                    || c < 0
                    || a as usize >= num_verts
                    || b as usize >= num_verts
                    || c as usize >= num_verts
                {
                    return Err(Error::CutOff);
                }
                triangles.push([a as u32, b as u32, c as u32]);
            }

            let mut v_cursor = surf_cursor.checked_add(ofs_verts).ok_or(Error::CutOff)?;
            let mut verts = Vec::with_capacity(num_verts);
            for _ in 0..num_verts {
                let mut vf = Fields(checked_slice(file, v_cursor, 24)?);
                let normal = vf.vector();
                let st = vf.pair();
                let num_weights = offset_usize(vf.int())?;
                v_cursor = v_cursor.checked_add(24).ok_or(Error::CutOff)?;
                let mut weights = Vec::with_capacity(num_weights);
                for _ in 0..num_weights {
                    let mut wf = Fields(checked_slice(file, v_cursor, 20)?);
                    let bone_index = offset_usize(wf.int())?;
                    if bone_index >= bone_count {
                        return Err(Error::NoSuchBone);
                    }
                    let weight = wf.float();
                    let offset = wf.vector();
                    weights.push(MdrWeight {
                        bone_index: bone_index as u32,
                        weight,
                        offset,
                    });
                    v_cursor = v_cursor.checked_add(20).ok_or(Error::CutOff)?;
                }
                verts.push(MdrVertex {
                    normal,
                    st,
                    weights,
                });
            }

            surfaces.push(MdrSurface {
                name,
                shader_name,
                triangles,
                verts,
            });
            surf_cursor = surf_cursor.checked_add(surf_end).ok_or(Error::CutOff)?;
        }
        lods.push(surfaces);
        lod_cursor = lod_cursor.checked_add(lod_end).ok_or(Error::CutOff)?;
    }

    Ok(MdrMesh { frames, lods })
}

// ---------------------------------------------------------------------------
// Full `.iqm` (version 2) skeletal model reader
// ---------------------------------------------------------------------------

pub const IQM_MAX_JOINTS: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IqmTransform {
    pub translate: [f32; 3],
    pub rotate: [f32; 4],
    pub scale: [f32; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub struct IqmJoint {
    pub name: Vec<u8>,
    pub parent: i32,
    pub bind: IqmTransform,
}

#[derive(Clone, Debug, PartialEq)]
pub struct IqmSurface {
    pub name: Vec<u8>,
    pub material: Vec<u8>,
    pub first_vertex: usize,
    pub num_vertexes: usize,
    pub first_triangle: usize,
    pub num_triangles: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct IqmMesh {
    pub positions: Vec<[f32; 3]>,
    pub texcoords: Vec<[f32; 2]>,
    pub normals: Vec<[f32; 3]>,
    pub tangents: Vec<[f32; 4]>,
    pub colors: Option<Vec<[u8; 4]>>,
    pub blend_indexes: Vec<[u8; 4]>,
    pub blend_weights: Vec<[f32; 4]>,
    pub triangles: Vec<[u32; 3]>,
    pub surfaces: Vec<IqmSurface>,
    pub joints: Vec<IqmJoint>,
    /// `num_frames * num_poses` pose transforms, frame-major.
    pub poses: Vec<IqmTransform>,
    pub num_frames: usize,
    pub num_poses: usize,
    /// Per-frame `[mins, maxs]` (or 1 entry derived from vertex positions when static).
    pub bounds: Vec<[[f32; 3]; 2]>,
}

const IQM_POSITION: u32 = 0;
const IQM_TEXCOORD: u32 = 1;
const IQM_NORMAL: u32 = 2;
const IQM_TANGENT: u32 = 3;
const IQM_BLENDINDEXES: u32 = 4;
const IQM_BLENDWEIGHTS: u32 = 5;
const IQM_COLOR: u32 = 6;

const IQM_UBYTE: u32 = 1;
const IQM_INT: u32 = 4;
const IQM_FLOAT: u32 = 7;

fn read_text_cstr(text: &[u8], ofs: usize) -> Result<Vec<u8>, Error> {
    let slice = text.get(ofs..).ok_or(Error::CutOff)?;
    Ok(cstr_trim(slice))
}

fn read_u32(f: &mut Fields<'_>) -> u32 {
    f.int() as u32
}

/// Parse an Inter-Quake Model (`.iqm`, version 2) file.
pub fn parse_iqm(file: &[u8]) -> Result<IqmMesh, Error> {
    if file.len() < 124 {
        return Err(Error::CutOff);
    }
    if &file[..16] != b"INTERQUAKEMODEL\0" {
        return Err(Error::Unknown);
    }
    let mut h = Fields(&file[16..124]);
    let version = read_u32(&mut h);
    if version != 2 {
        return Err(Error::Unknown);
    }
    let filesize = read_u32(&mut h) as usize;
    if filesize > file.len() || filesize > (16 << 20) {
        return Err(Error::CutOff);
    }
    let _flags = read_u32(&mut h);
    let num_text = read_u32(&mut h) as usize;
    let ofs_text = read_u32(&mut h) as usize;
    let num_meshes = read_u32(&mut h) as usize;
    let ofs_meshes = read_u32(&mut h) as usize;
    let num_vas = read_u32(&mut h) as usize;
    let num_verts = read_u32(&mut h) as usize;
    let ofs_vas = read_u32(&mut h) as usize;
    let num_tris = read_u32(&mut h) as usize;
    let ofs_tris = read_u32(&mut h) as usize;
    let _ofs_adj = read_u32(&mut h);
    let num_joints = read_u32(&mut h) as usize;
    let ofs_joints = read_u32(&mut h) as usize;
    let num_poses = read_u32(&mut h) as usize;
    let ofs_poses = read_u32(&mut h) as usize;
    let _num_anims = read_u32(&mut h);
    let _ofs_anims = read_u32(&mut h);
    let num_frames = read_u32(&mut h) as usize;
    let _num_channels = read_u32(&mut h) as usize;
    let ofs_frames = read_u32(&mut h) as usize;
    let ofs_bounds = read_u32(&mut h) as usize;

    if num_joints > IQM_MAX_JOINTS || (num_poses != num_joints && num_poses != 0) {
        return Err(Error::CutOff);
    }

    let text = if num_text > 0 {
        checked_slice(file, ofs_text, num_text)?
    } else {
        &[]
    };

    let mut positions: Option<Vec<[f32; 3]>> = None;
    let mut texcoords: Option<Vec<[f32; 2]>> = None;
    let mut normals: Option<Vec<[f32; 3]>> = None;
    let mut tangents: Option<Vec<[f32; 4]>> = None;
    let mut colors: Option<Vec<[u8; 4]>> = None;
    let mut blend_indexes: Vec<[u8; 4]> = Vec::new();
    let mut blend_weights: Vec<[f32; 4]> = Vec::new();
    let mut triangles: Vec<[u32; 3]> = Vec::new();
    let mut surfaces: Vec<IqmSurface> = Vec::new();

    if num_meshes > 0 {
        let va_bytes = checked_slice(file, ofs_vas, num_vas.checked_mul(20).ok_or(Error::CutOff)?)?;
        for i in 0..num_vas {
            let mut vf = Fields(&va_bytes[i * 20..(i + 1) * 20]);
            let va_type = read_u32(&mut vf);
            let _va_flags = read_u32(&mut vf);
            let va_format = read_u32(&mut vf);
            let va_size = read_u32(&mut vf) as usize;
            let va_ofs = read_u32(&mut vf) as usize;

            if va_size == 0 || va_size > 4 {
                return Err(Error::CutOff);
            }
            match va_type {
                IQM_POSITION => {
                    if va_format != IQM_FLOAT || va_size != 3 {
                        return Err(Error::CutOff);
                    }
                    let raw = checked_slice(
                        file,
                        va_ofs,
                        num_verts.checked_mul(12).ok_or(Error::CutOff)?,
                    )?;
                    let mut rf = Fields(raw);
                    let mut out = Vec::with_capacity(num_verts);
                    for _ in 0..num_verts {
                        out.push(rf.vector());
                    }
                    positions = Some(out);
                }
                IQM_TEXCOORD => {
                    if va_format != IQM_FLOAT || va_size != 2 {
                        return Err(Error::CutOff);
                    }
                    let raw = checked_slice(
                        file,
                        va_ofs,
                        num_verts.checked_mul(8).ok_or(Error::CutOff)?,
                    )?;
                    let mut rf = Fields(raw);
                    let mut out = Vec::with_capacity(num_verts);
                    for _ in 0..num_verts {
                        out.push(rf.pair());
                    }
                    texcoords = Some(out);
                }
                IQM_NORMAL => {
                    if va_format != IQM_FLOAT || va_size != 3 {
                        return Err(Error::CutOff);
                    }
                    let raw = checked_slice(
                        file,
                        va_ofs,
                        num_verts.checked_mul(12).ok_or(Error::CutOff)?,
                    )?;
                    let mut rf = Fields(raw);
                    let mut out = Vec::with_capacity(num_verts);
                    for _ in 0..num_verts {
                        out.push(rf.vector());
                    }
                    normals = Some(out);
                }
                IQM_TANGENT => {
                    if va_format != IQM_FLOAT || va_size != 4 {
                        return Err(Error::CutOff);
                    }
                    let raw = checked_slice(
                        file,
                        va_ofs,
                        num_verts.checked_mul(16).ok_or(Error::CutOff)?,
                    )?;
                    let mut rf = Fields(raw);
                    let mut out = Vec::with_capacity(num_verts);
                    for _ in 0..num_verts {
                        out.push([rf.float(), rf.float(), rf.float(), rf.float()]);
                    }
                    tangents = Some(out);
                }
                IQM_COLOR => {
                    if va_format != IQM_UBYTE || va_size != 4 {
                        return Err(Error::CutOff);
                    }
                    let raw = checked_slice(
                        file,
                        va_ofs,
                        num_verts.checked_mul(4).ok_or(Error::CutOff)?,
                    )?;
                    let mut rf = Fields(raw);
                    let mut out = Vec::with_capacity(num_verts);
                    for _ in 0..num_verts {
                        out.push(rf.bytes::<4>());
                    }
                    colors = Some(out);
                }
                IQM_BLENDINDEXES if num_joints > 0 => {
                    if va_size != 4 {
                        return Err(Error::CutOff);
                    }
                    let mut out = Vec::with_capacity(num_verts);
                    if va_format == IQM_UBYTE {
                        let raw = checked_slice(
                            file,
                            va_ofs,
                            num_verts.checked_mul(4).ok_or(Error::CutOff)?,
                        )?;
                        let mut rf = Fields(raw);
                        for _ in 0..num_verts {
                            out.push(rf.bytes::<4>());
                        }
                    } else if va_format == IQM_INT {
                        let raw = checked_slice(
                            file,
                            va_ofs,
                            num_verts.checked_mul(16).ok_or(Error::CutOff)?,
                        )?;
                        let mut rf = Fields(raw);
                        for _ in 0..num_verts {
                            out.push([
                                rf.int() as u8,
                                rf.int() as u8,
                                rf.int() as u8,
                                rf.int() as u8,
                            ]);
                        }
                    } else {
                        return Err(Error::CutOff);
                    }
                    blend_indexes = out;
                }
                IQM_BLENDWEIGHTS if num_joints > 0 => {
                    if va_size != 4 {
                        return Err(Error::CutOff);
                    }
                    let mut out = Vec::with_capacity(num_verts);
                    if va_format == IQM_UBYTE {
                        let raw = checked_slice(
                            file,
                            va_ofs,
                            num_verts.checked_mul(4).ok_or(Error::CutOff)?,
                        )?;
                        let mut rf = Fields(raw);
                        for _ in 0..num_verts {
                            let b = rf.bytes::<4>();
                            out.push(b.map(|c| f32::from(c) / 255.0));
                        }
                    } else if va_format == IQM_FLOAT {
                        let raw = checked_slice(
                            file,
                            va_ofs,
                            num_verts.checked_mul(16).ok_or(Error::CutOff)?,
                        )?;
                        let mut rf = Fields(raw);
                        for _ in 0..num_verts {
                            out.push([rf.float(), rf.float(), rf.float(), rf.float()]);
                        }
                    } else {
                        return Err(Error::CutOff);
                    }
                    blend_weights = out;
                }
                _ => {}
            }
        }

        let tri_raw = checked_slice(
            file,
            ofs_tris,
            num_tris.checked_mul(12).ok_or(Error::CutOff)?,
        )?;
        let mut tf = Fields(tri_raw);
        triangles.reserve(num_tris);
        for _ in 0..num_tris {
            let a = read_u32(&mut tf);
            let b = read_u32(&mut tf);
            let c = read_u32(&mut tf);
            if a as usize >= num_verts || b as usize >= num_verts || c as usize >= num_verts {
                return Err(Error::CutOff);
            }
            triangles.push([a, b, c]);
        }

        let mesh_raw = checked_slice(
            file,
            ofs_meshes,
            num_meshes.checked_mul(24).ok_or(Error::CutOff)?,
        )?;
        let mut mf = Fields(mesh_raw);
        surfaces.reserve(num_meshes);
        for _ in 0..num_meshes {
            let name_ofs = read_u32(&mut mf) as usize;
            let mat_ofs = read_u32(&mut mf) as usize;
            let first_vertex = read_u32(&mut mf) as usize;
            let num_vertexes = read_u32(&mut mf) as usize;
            let first_triangle = read_u32(&mut mf) as usize;
            let num_triangles = read_u32(&mut mf) as usize;
            if first_vertex + num_vertexes > num_verts || first_triangle + num_triangles > num_tris
            {
                return Err(Error::CutOff);
            }
            surfaces.push(IqmSurface {
                name: read_text_cstr(text, name_ofs)?,
                material: read_text_cstr(text, mat_ofs)?,
                first_vertex,
                num_vertexes,
                first_triangle,
                num_triangles,
            });
        }
    }

    let positions = if num_meshes > 0 {
        positions.ok_or(Error::CutOff)?
    } else {
        Vec::new()
    };
    let texcoords = if num_meshes > 0 {
        texcoords.ok_or(Error::CutOff)?
    } else {
        Vec::new()
    };
    let normals = if num_meshes > 0 {
        normals.ok_or(Error::CutOff)?
    } else {
        Vec::new()
    };
    let tangents = if num_meshes > 0 {
        tangents.unwrap_or_else(|| vec![[1.0, 0.0, 0.0, 1.0]; positions.len()])
    } else {
        Vec::new()
    };
    if num_meshes > 0 && num_joints > 0 && (blend_indexes.is_empty() || blend_weights.is_empty()) {
        return Err(Error::CutOff);
    }

    let mut joints = Vec::with_capacity(num_joints);
    if num_joints > 0 {
        let j_raw = checked_slice(
            file,
            ofs_joints,
            num_joints.checked_mul(48).ok_or(Error::CutOff)?,
        )?;
        let mut jf = Fields(j_raw);
        for _ in 0..num_joints {
            let name_ofs = read_u32(&mut jf) as usize;
            let parent = jf.int();
            let translate = jf.vector();
            let rotate = [jf.float(), jf.float(), jf.float(), jf.float()];
            let scale = jf.vector();
            if parent < -1 || parent >= num_joints as i32 {
                return Err(Error::NoSuchBone);
            }
            joints.push(IqmJoint {
                name: read_text_cstr(text, name_ofs)?,
                parent,
                bind: IqmTransform {
                    translate,
                    rotate,
                    scale,
                },
            });
        }
    }

    let mut poses = Vec::new();
    if num_poses > 0 && num_frames > 0 {
        let pose_raw = checked_slice(
            file,
            ofs_poses,
            num_poses.checked_mul(88).ok_or(Error::CutOff)?,
        )?;
        let mut defs = Vec::with_capacity(num_poses);
        for i in 0..num_poses {
            let mut pf = Fields(&pose_raw[i * 88..(i + 1) * 88]);
            let _parent = pf.int();
            let mask = read_u32(&mut pf);
            let offset: [f32; 10] = core::array::from_fn(|_| pf.float());
            let scale: [f32; 10] = core::array::from_fn(|_| pf.float());
            defs.push((mask, offset, scale));
        }

        let mut frame_cursor = ofs_frames;
        let total = num_frames.checked_mul(num_poses).ok_or(Error::CutOff)?;
        poses.reserve(total);
        for _ in 0..num_frames {
            for &(mask, offset, scale) in &defs {
                let mut vals = offset;
                for c in 0..10 {
                    if mask & (1u32 << c) != 0 {
                        let raw = checked_slice(file, frame_cursor, 2)?;
                        frame_cursor += 2;
                        let sample = u16::from_le_bytes([raw[0], raw[1]]);
                        vals[c] += f32::from(sample) * scale[c];
                    }
                }
                poses.push(IqmTransform {
                    translate: [vals[0], vals[1], vals[2]],
                    rotate: [vals[3], vals[4], vals[5], vals[6]],
                    scale: [vals[7], vals[8], vals[9]],
                });
            }
        }
    }

    let mut bounds = Vec::new();
    if ofs_bounds > 0 && num_frames > 0 {
        let b_raw = checked_slice(
            file,
            ofs_bounds,
            num_frames.checked_mul(32).ok_or(Error::CutOff)?,
        )?;
        let mut bf = Fields(b_raw);
        bounds.reserve(num_frames);
        for _ in 0..num_frames {
            let mins = bf.vector();
            let maxs = bf.vector();
            let _xyr = bf.float();
            let _r = bf.float();
            bounds.push([mins, maxs]);
        }
    } else if !positions.is_empty() {
        let mut mins = [99_999.0f32; 3];
        let mut maxs = [-99_999.0f32; 3];
        for p in &positions {
            for k in 0..3 {
                if p[k] < mins[k] {
                    mins[k] = p[k];
                }
                if p[k] > maxs[k] {
                    maxs[k] = p[k];
                }
            }
        }
        bounds.push([mins, maxs]);
    }

    Ok(IqmMesh {
        positions,
        texcoords,
        normals,
        tangents,
        colors,
        blend_indexes,
        blend_weights,
        triangles,
        surfaces,
        joints,
        poses,
        num_frames,
        num_poses,
        bounds,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_minimal_md3_mesh() {
        let mut buf = vec![0u8; 108 + 56 + 108 + 68 + 12 + 24 + 24];
        buf[0..4].copy_from_slice(b"IDP3");
        buf[4..8].copy_from_slice(&15i32.to_le_bytes());
        buf[76..80].copy_from_slice(&1i32.to_le_bytes()); // 1 frame
        buf[84..88].copy_from_slice(&1i32.to_le_bytes()); // 1 surface
        buf[92..96].copy_from_slice(&108i32.to_le_bytes()); // ofsFrames
        buf[100..104].copy_from_slice(&(108i32 + 56).to_le_bytes()); // ofsSurfaces
        let end_len = buf.len() as i32;
        buf[104..108].copy_from_slice(&end_len.to_le_bytes());

        // Frame 0: bounds [-1,-1,-1]..[1,1,1], origin 0, radius 2
        let f = 108;
        for (i, v) in [-1.0f32, -1.0, -1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 2.0]
            .into_iter()
            .enumerate()
        {
            buf[f + i * 4..f + (i + 1) * 4].copy_from_slice(&v.to_le_bytes());
        }

        // Surface 0 at offset 164
        let s = 164;
        buf[s..s + 4].copy_from_slice(b"IDP3");
        buf[s + 4..s + 10].copy_from_slice(b"u_head");
        buf[s + 72..s + 76].copy_from_slice(&1i32.to_le_bytes()); // numFrames
        buf[s + 76..s + 80].copy_from_slice(&1i32.to_le_bytes()); // numShaders
        buf[s + 80..s + 84].copy_from_slice(&3i32.to_le_bytes()); // numVerts
        buf[s + 84..s + 88].copy_from_slice(&1i32.to_le_bytes()); // numTris
        let ofs_shaders = 108i32;
        let ofs_tris = ofs_shaders + 68;
        let ofs_st = ofs_tris + 12;
        let ofs_xyz = ofs_st + 24;
        let ofs_end = ofs_xyz + 24;
        buf[s + 88..s + 92].copy_from_slice(&ofs_tris.to_le_bytes());
        buf[s + 92..s + 96].copy_from_slice(&ofs_shaders.to_le_bytes());
        buf[s + 96..s + 100].copy_from_slice(&ofs_st.to_le_bytes());
        buf[s + 100..s + 104].copy_from_slice(&ofs_xyz.to_le_bytes());
        buf[s + 104..s + 108].copy_from_slice(&ofs_end.to_le_bytes());

        buf[s + ofs_shaders as usize..s + ofs_shaders as usize + 8].copy_from_slice(b"textures");
        for (i, idx) in [0i32, 1, 2].into_iter().enumerate() {
            let p = s + ofs_tris as usize + i * 4;
            buf[p..p + 4].copy_from_slice(&idx.to_le_bytes());
        }

        let mesh = parse_md3(&buf).expect("valid md3");
        assert_eq!(mesh.frames.len(), 1);
        assert_eq!(mesh.frames[0].radius, 2.0);
        assert_eq!(mesh.surfaces.len(), 1);
        assert_eq!(mesh.surfaces[0].name, b"u_head");
        assert_eq!(mesh.surfaces[0].shader_names[0], b"textures");
        assert_eq!(mesh.surfaces[0].triangles, vec![[0, 1, 2]]);
        assert_eq!(mesh.surfaces[0].verts.len(), 3);
    }
}
