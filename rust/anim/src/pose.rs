//! Layer 2: N-layer masked pose evaluation.
//!
//! # Representation
//!
//! A joint's transform is a similarity: unit rotation, translation and
//! one uniform scale ([`JointTransform`]). Composition of similarities
//! stays a similarity, so model-space transforms are exact
//! [`JointTransform`]s too, inverse binds are cheap and exact in form,
//! and hit boxes stay boxes. Non-uniform and shear scale are not
//! representable, deliberately (they break oriented boxes and the
//! inverse).
//!
//! A [`Pose`] is the caller's scratch buffer: parent-relative locals
//! and model-space transforms per joint, sized once for a rig with
//! [`Pose::for_rig`] and reused every evaluation without allocating.
//!
//! # Layers
//!
//! The game passes `&[LayerPlay]`, evaluated bottom to top in slice
//! order, over the rig's rest pose. There is no fixed layer count and
//! no layer means anything to the crate: a humanoid game builds legs
//! and torso layers (and an aim additive) in its own code, a turret
//! game one yaw layer and one pitch additive, a quadruped one full-body
//! layer. Each layer:
//!
//! 1. Samples its current clip at the cursor's frame position (below),
//!    interpolating the two neighbouring frames (rotation
//!    [`deterministic_math::quat_nlerp`], translation and scale
//!    [`deterministic_math::lerp`]).
//! 2. If `prev` is set and the crossfade is not finished, samples the
//!    previous clip the same way and blends previous to current by
//!    `alpha = clamp(time - current.start_ms, 0, blend_ms) / blend_ms`
//!    (one integer clamp, one f32 division; `blend_ms == 0` is no fade).
//!    A joint one of the two clips does not animate takes the pose
//!    below on that side for override clips, the identity delta for
//!    additive clips. Crossfading an additive with an override clip is
//!    `Err(MixedCrossfade)`.
//! 3. Applies the result to the joints in `mask` that either clip
//!    animates, by `weight`: override clips blend from the pose below
//!    toward the sample; additive clips blend their delta from the
//!    identity by `weight` and compose it onto the pose below (rotation
//!    `below * delta`, translation `below + delta`, scale
//!    `below * delta`). Joints outside the mask, or animated by
//!    neither clip, are untouched.
//!
//! The order is fixed and every step is a leaf operation in a fixed
//! order, so the same layers at the same time give the same bits on
//! the server and the client.
//!
//! # Time
//!
//! Game time, integer milliseconds, owned by the game (the server's
//! level time, the client's interpolated render time); nothing reads a
//! clock. A cursor's frame position is exact integer arithmetic:
//! `elapsed = time_ms.wrapping_sub(start_ms)` as `i64`, clamped to 0
//! before the start; `ticks = elapsed * rate_hz * speed_permille`
//! (bounded by [`crate::format::MAX_RATE_HZ`] and
//! [`MAX_SPEED_PERMILLE`] so it cannot overflow); the frame is
//! `ticks / 1_000_000` and the fraction `(ticks % 1_000_000) as f32 /
//! 1_000_000.0`. A looping clip reduces with `rem_euclid` over
//! `frame_count * 1_000_000` (its last frame interpolates into its
//! first); a non-looping clip clamps to its last frame. Negative speed
//! plays backward from the last frame. So arbitrarily long server
//! uptimes never feed a large float into the evaluation.
//!
//! # Composition with procedural motion
//!
//! [`evaluate_pose`] is [`evaluate_local`] then [`resolve_model`]. A
//! game that adds procedural rotation (a swing-damped torso yaw from
//! [`crate::step_swing_angle`], a look-at, a recoil kick) calls the two
//! stages itself and edits [`Pose::local_mut`] between them; children
//! follow because model space is resolved afterwards. Layer 1 and
//! Layer 2 share no state: that edit is the whole coupling, and it is
//! the game's.

use alloc::vec::Vec;

use deterministic_math::{Mat3x4, QUAT_IDENTITY, Quat, Vec3};

use crate::{AnimError, ClipId, ClipSet, JointId, Rig};

/// Playback speeds beyond 100x either way are rejected
/// (`Err(InvalidSpeed)`), which bounds the frame-position product.
pub const MAX_SPEED_PERMILLE: i32 = 100_000;

/// A similarity transform: scale uniformly, rotate, then translate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct JointTransform {
    /// Unit `[x, y, z, w]`.
    pub rotation: Quat,
    pub translation: Vec3,
    /// Positive.
    pub scale: f32,
}

impl JointTransform {
    pub const IDENTITY: Self = Self {
        rotation: QUAT_IDENTITY,
        translation: [0.0; 3],
        scale: 1.0,
    };

    /// `parent` applied after `self` (`self` is parent-relative): scale
    /// `parent.scale * self.scale`, rotation `parent.rotation *
    /// self.rotation`, translation `parent.translation +
    /// parent.rotation(parent.scale * self.translation)`, through the
    /// leaf in that order.
    pub fn then(&self, parent: &JointTransform) -> JointTransform {
        let _ = parent;
        todo!("fill: similarity composition via leaf quat_mul, quat_rotate, scale, add")
    }

    /// As a 3x4 matrix, through
    /// [`deterministic_math::mat3x4_from_rotation_translation_scale`].
    pub fn to_matrix(&self) -> Mat3x4 {
        todo!("fill: mat3x4_from_rotation_translation_scale")
    }
}

impl Default for JointTransform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

/// A set of joints, one bit per [`JointId`]. Fixed size and `Copy`, so
/// a [`LayerPlay`] holds it by value and a game can build masks once at
/// load ([`Rig::subtree_mask`]) and keep them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct LayerMask(pub [u64; 4]);

impl LayerMask {
    pub const EMPTY: Self = Self([0; 4]);
    /// Every possible joint; masked to the rig's joints at evaluation.
    pub const ALL: Self = Self([u64::MAX; 4]);

    pub fn contains(&self, joint: JointId) -> bool {
        let _ = joint;
        todo!("fill: bit test")
    }

    pub fn insert(&mut self, joint: JointId) {
        let _ = joint;
        todo!("fill: bit set")
    }

    pub fn remove(&mut self, joint: JointId) {
        let _ = joint;
        todo!("fill: bit clear")
    }

    pub fn union(self, other: Self) -> Self {
        let _ = other;
        todo!("fill: lane or")
    }

    pub fn intersection(self, other: Self) -> Self {
        let _ = other;
        todo!("fill: lane and")
    }

    pub fn difference(self, other: Self) -> Self {
        let _ = other;
        todo!("fill: lane and-not")
    }

    pub fn count(&self) -> u32 {
        todo!("fill: popcount sum")
    }
}

/// Where a clip is in game time: which clip, when it started, and how
/// fast it plays. Integer fields only, so a game can replicate it
/// compactly and both sides evaluate the same frame position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClipCursor {
    pub clip: ClipId,
    /// Game time the clip's frame 0 plays, milliseconds.
    pub start_ms: i32,
    /// 1000 is normal speed, 1500 the stock haste scale, 0 holds frame
    /// 0, negative plays backward from the last frame. Within
    /// `[-MAX_SPEED_PERMILLE, MAX_SPEED_PERMILLE]`.
    pub speed_permille: i32,
}

/// One layer of a pose, game-owned and game-chosen. See the module docs
/// for the evaluation rules.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayerPlay {
    pub current: ClipCursor,
    /// The clip this layer is fading out of, if any. The fade starts at
    /// `current.start_ms` and lasts `blend_ms`.
    pub prev: Option<ClipCursor>,
    pub blend_ms: u16,
    /// Joints this layer may touch.
    pub mask: LayerMask,
    /// In `[0, 1]`; anything else is `Err(InvalidWeight)`.
    pub weight: f32,
}

/// Caller-owned scratch pose for one rig.
#[derive(Clone, Debug, PartialEq)]
pub struct Pose {
    pub(crate) local: Vec<JointTransform>,
    pub(crate) model: Vec<JointTransform>,
    pub(crate) rig_fingerprint: u64,
}

impl Pose {
    /// A pose sized for `rig`, at its rest pose (model space resolved).
    /// The only allocation; reuse it.
    pub fn for_rig(rig: &Rig) -> Self {
        let _ = rig;
        todo!("fill: rest locals, resolve model, remember fingerprint")
    }

    /// Parent-relative transforms, one per joint.
    pub fn local(&self) -> &[JointTransform] {
        &self.local
    }

    /// Parent-relative transforms for procedural edits between
    /// [`evaluate_local`] and [`resolve_model`]. Rotations written here
    /// should be unit; nothing renormalizes them.
    pub fn local_mut(&mut self) -> &mut [JointTransform] {
        &mut self.local
    }

    /// Model-space transforms, one per joint, as of the last
    /// [`resolve_model`].
    pub fn model(&self) -> &[JointTransform] {
        &self.model
    }
}

/// Fills `out`'s locals: rest pose, then every layer bottom to top.
/// Validates everything first (rig, clip set and pose agree; every clip
/// id exists; weights, speeds and crossfade kinds are valid) and leaves
/// `out` untouched on `Err`. Allocates nothing.
pub fn evaluate_local(
    rig: &Rig,
    clips: &ClipSet,
    layers: &[LayerPlay],
    time_ms: i32,
    out: &mut Pose,
) -> Result<(), AnimError> {
    let _ = (rig, clips, layers, time_ms, out);
    todo!(
        "fill: validate all; reset locals to rest; per layer sample/crossfade/apply as documented"
    )
}

/// Resolves model space from locals in one forward pass (parents
/// precede children): roots copy their local, every other joint is
/// `local.then(&model[parent])`. `Err(PoseRigMismatch)` when `pose` is
/// not sized for `rig`.
pub fn resolve_model(rig: &Rig, pose: &mut Pose) -> Result<(), AnimError> {
    let _ = (rig, pose);
    todo!("fill: forward pass")
}

/// [`evaluate_local`] then [`resolve_model`].
pub fn evaluate_pose(
    rig: &Rig,
    clips: &ClipSet,
    layers: &[LayerPlay],
    time_ms: i32,
    out: &mut Pose,
) -> Result<(), AnimError> {
    evaluate_local(rig, clips, layers, time_ms, out)?;
    resolve_model(rig, out)
}
