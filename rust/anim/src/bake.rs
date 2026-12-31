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

use crate::{AnimError, ClipKind, JointTransform, LayerMask};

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
        todo!("fill: validate as the loader does, then write the documented layout little-endian")
    }
}

impl BakeClipSet {
    /// The clip-set blob. Validation that needs the rig (mask inside
    /// the joint count) uses `joint_count`; the loader checks the
    /// fingerprint.
    pub fn encode(&self, joint_count: usize) -> Result<Vec<u8>, AnimError> {
        let _ = joint_count;
        todo!("fill: validate as the loader does, then write the documented layout little-endian")
    }
}
