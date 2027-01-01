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

use deterministic_math::mat3x4_inverse_similarity;

use crate::format::{MAX_HIT_BOXES, MAX_JOINTS, MAX_SOCKETS, NO_PARENT, RIG_MAGIC, Reader};
use crate::{AnimError, BlobFault, JointTransform, LayerMask, Limit};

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
        let mut r = Reader::new(bytes);
        r.header(RIG_MAGIC)?;
        let joint_count = r.u16()? as usize;
        let socket_count = r.u16()? as usize;
        let hit_box_count = r.u16()? as usize;
        r.reserved_u16()?;
        if joint_count == 0 || joint_count > MAX_JOINTS {
            return Err(AnimError::Malformed {
                offset: 12,
                fault: BlobFault::LimitExceeded(Limit::Joints),
            });
        }
        if socket_count > MAX_SOCKETS {
            return Err(AnimError::Malformed {
                offset: 14,
                fault: BlobFault::LimitExceeded(Limit::Sockets),
            });
        }
        if hit_box_count > MAX_HIT_BOXES {
            return Err(AnimError::Malformed {
                offset: 16,
                fault: BlobFault::LimitExceeded(Limit::HitBoxes),
            });
        }
        // Minimum section sizes (shortest name, no padding) checked
        // against the bytes present before any allocation is sized by
        // a count: joint 2+2+32+32, socket 2+2+16+12, hit box
        // 2+2+12+16+12.
        r.require(joint_count as u64 * 68 + socket_count as u64 * 32 + hit_box_count as u64 * 44)?;

        let mut joints: Vec<Joint> = Vec::with_capacity(joint_count);
        for index in 0..joint_count {
            let name_offset = r.pos;
            let name = r.name()?;
            if joints.iter().any(|j: &Joint| j.name == name) {
                return Err(AnimError::Malformed {
                    offset: name_offset,
                    fault: BlobFault::DuplicateName,
                });
            }
            let parent_offset = r.pos;
            let parent_raw = r.u16()?;
            let parent = if parent_raw == NO_PARENT {
                None
            } else if (parent_raw as usize) < index {
                Some(JointId(parent_raw as u8))
            } else {
                return Err(AnimError::Malformed {
                    offset: parent_offset,
                    fault: BlobFault::ParentOrder,
                });
            };
            let rest = JointTransform {
                rotation: r.quat()?,
                translation: r.vec3()?,
                scale: r.positive_f32()?,
            };
            let bind = JointTransform {
                rotation: r.quat()?,
                translation: r.vec3()?,
                scale: r.positive_f32()?,
            };
            joints.push(Joint {
                name,
                parent,
                rest,
                inverse_bind: mat3x4_inverse_similarity(bind.to_matrix()),
            });
        }

        let mut sockets: Vec<Socket> = Vec::with_capacity(socket_count);
        for _ in 0..socket_count {
            let name_offset = r.pos;
            let name = r.name()?;
            if sockets.iter().any(|s: &Socket| s.name == name) {
                return Err(AnimError::Malformed {
                    offset: name_offset,
                    fault: BlobFault::DuplicateName,
                });
            }
            let joint_offset = r.pos;
            let joint = r.u16()?;
            if joint as usize >= joint_count {
                return Err(AnimError::Malformed {
                    offset: joint_offset,
                    fault: BlobFault::BadIndex,
                });
            }
            let rotation = r.quat()?;
            let translation = r.vec3()?;
            sockets.push(Socket {
                name,
                joint: JointId(joint as u8),
                offset: deterministic_math::mat3x4_from_rotation_translation_scale(
                    rotation,
                    translation,
                    1.0,
                ),
            });
        }

        let mut hit_boxes: Vec<HitBoxDesc> = Vec::with_capacity(hit_box_count);
        for _ in 0..hit_box_count {
            let tag = r.u16()?;
            let joint_offset = r.pos;
            let joint = r.u16()?;
            if joint as usize >= joint_count {
                return Err(AnimError::Malformed {
                    offset: joint_offset,
                    fault: BlobFault::BadIndex,
                });
            }
            let center = r.vec3()?;
            let rotation = r.quat()?;
            let half_extents = [r.positive_f32()?, r.positive_f32()?, r.positive_f32()?];
            hit_boxes.push(HitBoxDesc {
                tag,
                joint: JointId(joint as u8),
                center,
                rotation,
                half_extents,
            });
        }
        r.finish()?;
        Ok(Self {
            joints,
            sockets,
            hit_boxes,
            fingerprint: crate::format::fingerprint(bytes),
        })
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
        self.joints
            .iter()
            .position(|j| j.name == name)
            .map(|i| JointId(i as u8))
    }

    /// The socket with this exact name.
    pub fn socket_by_name(&self, name: &[u8]) -> Option<SocketId> {
        self.sockets
            .iter()
            .position(|s| s.name == name)
            .map(|i| SocketId(i as u16))
    }

    /// A joint's parent, `None` for a root.
    pub fn parent(&self, joint: JointId) -> Result<Option<JointId>, AnimError> {
        self.joints
            .get(joint.0 as usize)
            .map(|j| j.parent)
            .ok_or(AnimError::UnknownJoint(joint))
    }

    /// A joint's parent-relative rest transform.
    pub fn rest(&self, joint: JointId) -> Result<JointTransform, AnimError> {
        self.joints
            .get(joint.0 as usize)
            .map(|j| j.rest)
            .ok_or(AnimError::UnknownJoint(joint))
    }

    /// `joint` and every joint below it: the usual mask for an upper
    /// body, a head, a turret barrel. One forward pass (parents precede
    /// children).
    pub fn subtree_mask(&self, joint: JointId) -> Result<LayerMask, AnimError> {
        if joint.0 as usize >= self.joints.len() {
            return Err(AnimError::UnknownJoint(joint));
        }
        let mut mask = LayerMask::EMPTY;
        mask.insert(joint);
        // Parents precede children, so one forward pass propagates.
        for (i, j) in self.joints.iter().enumerate() {
            if let Some(parent) = j.parent
                && mask.contains(parent)
            {
                mask.insert(JointId(i as u8));
            }
        }
        Ok(mask)
    }

    /// Every joint of this rig.
    pub fn all_joints(&self) -> LayerMask {
        let mut mask = LayerMask::EMPTY;
        for i in 0..self.joints.len() {
            mask.insert(JointId(i as u8));
        }
        mask
    }
}
