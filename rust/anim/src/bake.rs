//! The one writer of the [`crate::format`] blobs: plain descriptions a
//! game's offline bake tool fills from its authoring files, encoded to
//! bytes the loaders accept.
//!
//! Encoding validates by the same rules the loaders do and returns the
//! same [`AnimError`] (with the offset the bad field would have had in
//! the output), so a bake tool cannot write a blob the runtime then
//! rejects. Encoding is deterministic: the same description gives the
//! same bytes, and so the same rig fingerprint, on every target.
//!
//! The descriptions are owned and allocate; they are for tools and
//! tests, not for a per-frame path.

use alloc::string::String;
use alloc::vec::Vec;

use deterministic_math::{Quat, Vec3};

use crate::format::{
    CLIP_SET_MAGIC, FORMAT_VERSION, MAX_CLIPS, MAX_FRAMES, MAX_HIT_BOXES, MAX_JOINTS, MAX_MARKERS,
    MAX_RATE_HZ, MAX_SOCKETS, NO_PARENT, RIG_MAGIC, check_finite, check_name, check_unit,
};
use crate::{AnimError, BlobFault, ClipKind, JointId, JointTransform, LayerMask, Limit};

/// A rig to bake.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BakeRig {
    /// Parents before children.
    pub joints: Vec<BakeJoint>,
    pub sockets: Vec<BakeSocket>,
    pub hit_boxes: Vec<BakeHitBox>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BakeJoint {
    pub name: String,
    /// `None` for a root; otherwise an earlier joint's index.
    pub parent: Option<u8>,
    /// Parent-relative rest transform.
    pub rest: JointTransform,
    /// Model-space bind transform (its inverse is the skinning inverse
    /// bind).
    pub bind: JointTransform,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BakeSocket {
    pub name: String,
    pub joint: u8,
    pub rotation: Quat,
    pub translation: Vec3,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BakeHitBox {
    pub tag: u16,
    pub joint: u8,
    pub center: Vec3,
    pub rotation: Quat,
    pub half_extents: Vec3,
}

/// A clip set to bake, against the rig with `rig_fingerprint`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BakeClipSet {
    pub rig_fingerprint: u64,
    pub clips: Vec<BakeClip>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BakeClip {
    pub name: String,
    pub rate_hz: u16,
    pub looping: bool,
    pub kind: ClipKind,
    /// Joints this clip animates; the rest are left to the layers below.
    pub joints: LayerMask,
    pub markers: Vec<BakeMarker>,
    /// `frames[f]` holds one parent-relative transform per joint in
    /// `joints`, ascending joint order. Absolute transforms even for
    /// additive kinds: the loader computes the deltas.
    pub frames: Vec<Vec<JointTransform>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BakeMarker {
    pub id: u16,
    pub frame: u16,
}

impl BakeRig {
    /// The rig blob. `Err` names the first rule the description breaks.
    pub fn encode(&self) -> Result<Vec<u8>, AnimError> {
        let mut w = Writer::new();
        w.bytes(&RIG_MAGIC);
        w.u32(FORMAT_VERSION);
        w.u32(0);
        if self.joints.is_empty() || self.joints.len() > MAX_JOINTS {
            return Err(w.fault(12, BlobFault::LimitExceeded(Limit::Joints)));
        }
        if self.sockets.len() > MAX_SOCKETS {
            return Err(w.fault(14, BlobFault::LimitExceeded(Limit::Sockets)));
        }
        if self.hit_boxes.len() > MAX_HIT_BOXES {
            return Err(w.fault(16, BlobFault::LimitExceeded(Limit::HitBoxes)));
        }
        w.u16(self.joints.len() as u16);
        w.u16(self.sockets.len() as u16);
        w.u16(self.hit_boxes.len() as u16);
        w.u16(0);
        for (index, joint) in self.joints.iter().enumerate() {
            w.name(&joint.name)?;
            if self.joints[..index].iter().any(|j| j.name == joint.name) {
                return Err(w.fault(w.name_offset, BlobFault::DuplicateName));
            }
            let parent_offset = w.out.len();
            match joint.parent {
                None => w.u16(NO_PARENT),
                Some(parent) if (parent as usize) < index => w.u16(parent as u16),
                Some(_) => return Err(w.fault(parent_offset, BlobFault::ParentOrder)),
            }
            w.transform(&joint.rest)?;
            w.transform(&joint.bind)?;
        }
        for (index, socket) in self.sockets.iter().enumerate() {
            w.name(&socket.name)?;
            if self.sockets[..index].iter().any(|s| s.name == socket.name) {
                return Err(w.fault(w.name_offset, BlobFault::DuplicateName));
            }
            let joint_offset = w.out.len();
            if socket.joint as usize >= self.joints.len() {
                return Err(w.fault(joint_offset, BlobFault::BadIndex));
            }
            w.u16(socket.joint as u16);
            w.quat(socket.rotation)?;
            w.vec3(socket.translation)?;
        }
        for hit_box in &self.hit_boxes {
            w.u16(hit_box.tag);
            let joint_offset = w.out.len();
            if hit_box.joint as usize >= self.joints.len() {
                return Err(w.fault(joint_offset, BlobFault::BadIndex));
            }
            w.u16(hit_box.joint as u16);
            w.vec3(hit_box.center)?;
            w.quat(hit_box.rotation)?;
            for lane in hit_box.half_extents {
                w.positive(lane)?;
            }
        }
        Ok(w.out)
    }
}

impl BakeClipSet {
    /// The clip-set blob. Validation that needs the rig (mask inside
    /// the joint count) uses `joint_count`; the loader checks the
    /// fingerprint.
    pub fn encode(&self, joint_count: usize) -> Result<Vec<u8>, AnimError> {
        let mut w = Writer::new();
        w.bytes(&CLIP_SET_MAGIC);
        w.u32(FORMAT_VERSION);
        w.u32(0);
        w.u64(self.rig_fingerprint);
        if self.clips.len() > MAX_CLIPS {
            return Err(w.fault(20, BlobFault::LimitExceeded(Limit::Clips)));
        }
        w.u16(self.clips.len() as u16);
        w.u16(0);
        for (index, clip) in self.clips.iter().enumerate() {
            w.name(&clip.name)?;
            if self.clips[..index].iter().any(|c| c.name == clip.name) {
                return Err(w.fault(w.name_offset, BlobFault::DuplicateName));
            }
            let rate_offset = w.out.len();
            if clip.rate_hz == 0 || clip.rate_hz as u32 > MAX_RATE_HZ {
                return Err(w.fault(rate_offset, BlobFault::BadRate));
            }
            w.u16(clip.rate_hz);
            let frame_offset = w.out.len();
            if clip.frames.is_empty() {
                return Err(w.fault(frame_offset, BlobFault::EmptyClip));
            }
            if clip.frames.len() > MAX_FRAMES {
                return Err(w.fault(frame_offset, BlobFault::LimitExceeded(Limit::Frames)));
            }
            w.u16(clip.frames.len() as u16);
            w.u8(clip.looping as u8);
            w.u8(match clip.kind {
                ClipKind::Override => 0,
                ClipKind::AdditiveFromRest => 1,
                ClipKind::AdditiveFromFirstFrame => 2,
            });
            let marker_offset = w.out.len();
            if clip.markers.len() > MAX_MARKERS {
                return Err(w.fault(marker_offset, BlobFault::LimitExceeded(Limit::Markers)));
            }
            w.u16(clip.markers.len() as u16);
            let mask_offset = w.out.len();
            if (0..256).any(|j| j >= joint_count && clip.joints.contains(JointId(j as u8))) {
                return Err(w.fault(mask_offset, BlobFault::MaskBeyondRig));
            }
            for lane in clip.joints.0 {
                w.u64(lane);
            }
            let mut last_frame: Option<u16> = None;
            for marker in &clip.markers {
                let marker_at = w.out.len();
                if marker.frame as usize >= clip.frames.len()
                    || last_frame.is_some_and(|last| marker.frame < last)
                {
                    return Err(w.fault(marker_at, BlobFault::MarkerOutOfClip));
                }
                last_frame = Some(marker.frame);
                w.u16(marker.id);
                w.u16(marker.frame);
            }
            let per_frame = clip.joints.count() as usize;
            for frame in &clip.frames {
                if frame.len() != per_frame {
                    // No layout field names this; the samples section
                    // is where the description stops matching the mask.
                    return Err(w.fault(w.out.len(), BlobFault::BadIndex));
                }
                for sample in frame {
                    w.transform(sample)?;
                }
            }
        }
        Ok(w.out)
    }
}

/// Little-endian writer validating as it goes; offsets in errors are
/// where the bad field would have landed in the output.
struct Writer {
    out: Vec<u8>,
    name_offset: usize,
}

impl Writer {
    fn new() -> Self {
        Self {
            out: Vec::new(),
            name_offset: 0,
        }
    }

    fn fault(&self, offset: usize, fault: BlobFault) -> AnimError {
        AnimError::Malformed { offset, fault }
    }

    fn bytes(&mut self, bytes: &[u8]) {
        self.out.extend_from_slice(bytes);
    }

    fn u8(&mut self, v: u8) {
        self.out.push(v);
    }

    fn u16(&mut self, v: u16) {
        self.out.extend_from_slice(&v.to_le_bytes());
    }

    fn u32(&mut self, v: u32) {
        self.out.extend_from_slice(&v.to_le_bytes());
    }

    fn u64(&mut self, v: u64) {
        self.out.extend_from_slice(&v.to_le_bytes());
    }

    fn f32(&mut self, v: f32) {
        self.out.extend_from_slice(&v.to_bits().to_le_bytes());
    }

    fn name(&mut self, name: &str) -> Result<(), AnimError> {
        self.name_offset = self.out.len();
        check_name(name.as_bytes()).map_err(|fault| self.fault(self.name_offset, fault))?;
        self.u8(name.len() as u8);
        self.bytes(name.as_bytes());
        Ok(())
    }

    fn quat(&mut self, q: Quat) -> Result<(), AnimError> {
        let offset = self.out.len();
        check_finite(&q).map_err(|fault| self.fault(offset, fault))?;
        check_unit(q).map_err(|fault| self.fault(offset, fault))?;
        for lane in q {
            self.f32(lane);
        }
        Ok(())
    }

    fn vec3(&mut self, v: Vec3) -> Result<(), AnimError> {
        let offset = self.out.len();
        check_finite(&v).map_err(|fault| self.fault(offset, fault))?;
        for lane in v {
            self.f32(lane);
        }
        Ok(())
    }

    fn positive(&mut self, v: f32) -> Result<(), AnimError> {
        let offset = self.out.len();
        if !v.is_finite() {
            return Err(self.fault(offset, BlobFault::NonFinite));
        }
        if v <= 0.0 {
            return Err(self.fault(offset, BlobFault::NonPositive));
        }
        self.f32(v);
        Ok(())
    }

    fn transform(&mut self, t: &JointTransform) -> Result<(), AnimError> {
        self.quat(t.rotation)?;
        self.vec3(t.translation)?;
        self.positive(t.scale)
    }
}
