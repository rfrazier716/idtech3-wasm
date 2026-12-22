//! Animated models, `.md3` and `.mdr`: the size of every frame, and the tags,
//! which are the places where other models are attached. Surfaces are not read
//! yet.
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
