//! A loaded skeleton: joint hierarchy, rest and bind poses, sockets and
//! hit-box descriptors. Immutable after [`Rig::load`]; the game loads
//! one per model at map or init time and shares it by reference across
//! every entity using that model, on the server and the client alike.
//!
//! Any hierarchy: a biped, a quadruped, a turret's yaw and pitch
//! joints, a vehicle's wheels. Joint names are the bake tool's; the
//! crate never looks for a particular one.

use alloc::vec::Vec;

use deterministic_math::{Mat3x4, Quat, Vec3};

use crate::{AnimError, JointTransform, LayerMask};

/// A joint index into its rig, `0..joint_count`. Parents always have
/// smaller indices than their children.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct JointId(pub u8);

/// A socket index into its rig.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SocketId(pub u16);

/// One joint as loaded.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Joint {
    pub(crate) name: Vec<u8>,
    pub(crate) parent: Option<JointId>,
    pub(crate) rest: JointTransform,
    pub(crate) inverse_bind: Mat3x4,
}

/// A named attachment frame fixed to a joint (a weapon hand, a muzzle,
/// a head for camera or effects).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Socket {
    pub(crate) name: Vec<u8>,
    pub(crate) joint: JointId,
    pub(crate) offset: Mat3x4,
}

/// One oriented box fixed to a joint, in that joint's frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct HitBoxDesc {
    pub(crate) tag: u16,
    pub(crate) joint: JointId,
    pub(crate) center: Vec3,
    pub(crate) rotation: Quat,
    pub(crate) half_extents: Vec3,
}

/// A loaded rig. See the module docs.
#[derive(Clone, Debug, PartialEq)]
pub struct Rig {
    pub(crate) joints: Vec<Joint>,
    pub(crate) sockets: Vec<Socket>,
    pub(crate) hit_boxes: Vec<HitBoxDesc>,
    pub(crate) fingerprint: u64,
}

impl Rig {
    /// Decodes and validates a rig blob ([`crate::format`]). `Err`
    /// names the first rule broken; nothing is loaded.
    pub fn load(bytes: &[u8]) -> Result<Self, AnimError> {
        let _ = bytes;
        todo!(
            "fill: validate and decode the rig layout; inverse binds from bind TRS via mat3x4_inverse_similarity; fingerprint over bytes"
        )
    }

    /// [`crate::format::fingerprint`] of the bytes this rig was loaded
    /// from. Equal fingerprints mean the same blob.
    pub fn fingerprint(&self) -> u64 {
        self.fingerprint
    }

    pub fn joint_count(&self) -> usize {
        self.joints.len()
    }

    pub fn socket_count(&self) -> usize {
        self.sockets.len()
    }

    pub fn hit_box_count(&self) -> usize {
        self.hit_boxes.len()
    }

    /// The joint with this exact name.
    pub fn joint_by_name(&self, name: &[u8]) -> Option<JointId> {
        let _ = name;
        todo!("fill: linear search (rigs are small; no hash map, no allocation)")
    }

    /// The socket with this exact name.
    pub fn socket_by_name(&self, name: &[u8]) -> Option<SocketId> {
        let _ = name;
        todo!("fill: linear search")
    }

    /// A joint's parent, `None` for a root.
    pub fn parent(&self, joint: JointId) -> Result<Option<JointId>, AnimError> {
        let _ = joint;
        todo!("fill: bounds check, parent")
    }

    /// A joint's parent-relative rest transform.
    pub fn rest(&self, joint: JointId) -> Result<JointTransform, AnimError> {
        let _ = joint;
        todo!("fill: bounds check, rest")
    }

    /// `joint` and every joint below it: the usual mask for an upper
    /// body, a head, a turret barrel. One forward pass (parents precede
    /// children).
    pub fn subtree_mask(&self, joint: JointId) -> Result<LayerMask, AnimError> {
        let _ = joint;
        todo!("fill: bounds check; forward pass marking joints whose parent is marked")
    }

    /// Every joint of this rig.
    pub fn all_joints(&self) -> LayerMask {
        todo!("fill: first joint_count bits")
    }
}
