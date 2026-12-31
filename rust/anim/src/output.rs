//! What a resolved [`Pose`] gives the rest of the game: socket frames,
//! a skinning palette, and oriented hit boxes.
//!
//! These are anim's own types. No contract carries them yet: #116 is to
//! add a skinned-entity submission to `contracts::Scene` and an
//! oriented-box `Body` to the server world. Until it does, the game
//! hands the palette to nothing (or a test sink) and traces the boxes
//! itself; when it does, these outputs follow the contract's types and
//! this module may change or go. They have no contract status.
//!
//! # Spaces
//!
//! - **Model space**: the rig's own frame, before the entity's
//!   placement. Sockets and the palette are in model space, unscaled:
//!   the renderer and the game place them with the entity's own
//!   transform (`SceneEntity` axis and origin; a scaled model uses
//!   scaled axes with `non_normalized_axes`, as stock does), so scale
//!   lives in one place.
//! - **Relative space**: world-oriented, with the entity's origin at
//!   zero. Hit boxes are in relative space: model space taken through
//!   the [`Placement`] (the entity's axis rows and scale) but not
//!   translated. A box's world center is the entity origin plus its
//!   `center`. This is the shape #116 proposes for a linked body (boxes
//!   stored relative to the entity, the engine adding the origin when
//!   it links and traces), and it lets a server rewind a body by moving
//!   its origin without re-posing.

use alloc::vec::Vec;

use deterministic_math::{Mat3, Mat3x4, Vec3, add, mat3x4_mul, quat_rotate, quat_to_mat3, scale};

use crate::{AnimError, JointId, Pose, Rig, SocketId};

/// How the entity sits in the world, minus its origin: orientation axis
/// rows (orthonormal; the `SceneEntity::axis` shape, e.g. from
/// [`deterministic_math::angles_to_axis`]) and a uniform positive scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub axis: Mat3,
    pub scale: f32,
}

/// One oriented box in relative space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HitBox {
    /// The rig's tag for this box; meaning is the game's.
    pub tag: u16,
    /// The joint it follows.
    pub joint: JointId,
    /// Relative-space center.
    pub center: Vec3,
    /// Orthonormal box axes as rows, world-oriented.
    pub axis: Mat3,
    /// Half extents along `axis`, after joint and placement scale.
    pub half_extents: Vec3,
    /// The game's content bits for the box, as passed.
    pub contents: i32,
}

/// The socket's frame in model space: the joint's model transform times
/// the socket's fixed offset. `Err` for an unknown socket or a pose not
/// sized for `rig`.
pub fn compute_socket(rig: &Rig, pose: &Pose, socket: SocketId) -> Result<Mat3x4, AnimError> {
    pose.check_rig(rig)?;
    let socket = rig
        .sockets
        .get(socket.0 as usize)
        .ok_or(AnimError::UnknownSocket(socket))?;
    Ok(mat3x4_mul(
        pose.model[socket.joint.0 as usize].to_matrix(),
        socket.offset,
    ))
}

/// The skinning palette in model space: `out[j] = model[j] *
/// inverse_bind[j]` for every joint, the identity for every joint at
/// the bind pose. `out` is cleared and refilled; it allocates only if
/// its capacity is below the joint count. `Err` leaves `out` untouched.
pub fn compute_palette(rig: &Rig, pose: &Pose, out: &mut Vec<Mat3x4>) -> Result<(), AnimError> {
    pose.check_rig(rig)?;
    out.clear();
    for (joint, model) in rig.joints.iter().zip(pose.model.iter()) {
        out.push(mat3x4_mul(model.to_matrix(), joint.inverse_bind));
    }
    Ok(())
}

/// The rig's hit boxes for this pose, in relative space through
/// `placement` (see the module docs), each stamped with `contents`.
/// Centers are `placement.scale * axis-transform(model[j] applied to
/// the box center)`; axes are the box rotation composed with the joint
/// and placement rotations; half extents scale by the joint's model
/// scale and `placement.scale`. `out` is cleared and refilled, one box
/// per rig descriptor in rig order. `Err(InvalidPlacement)` for a
/// non-finite or non-positive scale; `Err` leaves `out` untouched.
pub fn compute_hit_boxes(
    rig: &Rig,
    pose: &Pose,
    placement: &Placement,
    contents: i32,
    out: &mut Vec<HitBox>,
) -> Result<(), AnimError> {
    pose.check_rig(rig)?;
    if !placement.scale.is_finite() || placement.scale <= 0.0 {
        return Err(AnimError::InvalidPlacement);
    }
    out.clear();
    for desc in &rig.hit_boxes {
        let model = pose.model[desc.joint.0 as usize];
        let model_center = add(
            model.translation,
            quat_rotate(model.rotation, scale(desc.center, model.scale)),
        );
        let center = scale(
            axis_transform(placement.axis, model_center),
            placement.scale,
        );
        let box_rows = quat_to_mat3(desc.rotation);
        let mut axis = [[0.0; 3]; 3];
        for row in 0..3 {
            axis[row] = axis_transform(placement.axis, quat_rotate(model.rotation, box_rows[row]));
        }
        let extent_scale = model.scale * placement.scale;
        out.push(HitBox {
            tag: desc.tag,
            joint: desc.joint,
            center,
            axis,
            half_extents: scale(desc.half_extents, extent_scale),
            contents,
        });
    }
    Ok(())
}

/// `v` taken through axis rows: `v[0]*axis[0] + v[1]*axis[1] +
/// v[2]*axis[2]`, summed left to right per lane.
fn axis_transform(axis: Mat3, v: Vec3) -> Vec3 {
    add(
        add(scale(axis[0], v[0]), scale(axis[1], v[1])),
        scale(axis[2], v[2]),
    )
}
