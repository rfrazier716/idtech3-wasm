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

use deterministic_math::{
    Mat3x4, QUAT_IDENTITY, Quat, Vec3, add, lerp, lerp_vec3, quat_mul, quat_nlerp, quat_rotate,
    scale,
};

use crate::clips::Clip;
use crate::{AnimError, ClipId, ClipKind, ClipSet, JointId, Rig};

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
        JointTransform {
            rotation: quat_mul(parent.rotation, self.rotation),
            translation: add(
                parent.translation,
                quat_rotate(parent.rotation, scale(self.translation, parent.scale)),
            ),
            scale: parent.scale * self.scale,
        }
    }

    /// As a 3x4 matrix, through
    /// [`deterministic_math::mat3x4_from_rotation_translation_scale`].
    pub fn to_matrix(&self) -> Mat3x4 {
        deterministic_math::mat3x4_from_rotation_translation_scale(
            self.rotation,
            self.translation,
            self.scale,
        )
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
        self.0[(joint.0 / 64) as usize] & (1u64 << (joint.0 % 64)) != 0
    }

    pub fn insert(&mut self, joint: JointId) {
        self.0[(joint.0 / 64) as usize] |= 1u64 << (joint.0 % 64);
    }

    pub fn remove(&mut self, joint: JointId) {
        self.0[(joint.0 / 64) as usize] &= !(1u64 << (joint.0 % 64));
    }

    pub fn union(self, other: Self) -> Self {
        Self([
            self.0[0] | other.0[0],
            self.0[1] | other.0[1],
            self.0[2] | other.0[2],
            self.0[3] | other.0[3],
        ])
    }

    pub fn intersection(self, other: Self) -> Self {
        Self([
            self.0[0] & other.0[0],
            self.0[1] & other.0[1],
            self.0[2] & other.0[2],
            self.0[3] & other.0[3],
        ])
    }

    pub fn difference(self, other: Self) -> Self {
        Self([
            self.0[0] & !other.0[0],
            self.0[1] & !other.0[1],
            self.0[2] & !other.0[2],
            self.0[3] & !other.0[3],
        ])
    }

    pub fn count(&self) -> u32 {
        self.0.iter().map(|w| w.count_ones()).sum()
    }

    /// The sample index of `joint` within a clip animating this mask:
    /// the number of set bits below it. Callers check `contains` first.
    pub(crate) fn rank(&self, joint: JointId) -> usize {
        let word = (joint.0 / 64) as usize;
        let below: u32 = self.0[..word].iter().map(|w| w.count_ones()).sum();
        let in_word = (self.0[word] & ((1u64 << (joint.0 % 64)) - 1)).count_ones();
        (below + in_word) as usize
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
        let local: Vec<JointTransform> = rig.joints.iter().map(|j| j.rest).collect();
        let mut pose = Self {
            model: alloc::vec![JointTransform::IDENTITY; local.len()],
            local,
            rig_fingerprint: rig.fingerprint,
        };
        // Sized for this rig by construction; cannot mismatch.
        let _ = resolve_model(rig, &mut pose);
        pose
    }

    pub(crate) fn check_rig(&self, rig: &Rig) -> Result<(), AnimError> {
        if self.rig_fingerprint != rig.fingerprint || self.local.len() != rig.joints.len() {
            Err(AnimError::PoseRigMismatch)
        } else {
            Ok(())
        }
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
    // Validate everything before touching `out`.
    out.check_rig(rig)?;
    if clips.rig_fingerprint != rig.fingerprint {
        return Err(AnimError::RigMismatch {
            expected: rig.fingerprint,
            found: clips.rig_fingerprint,
        });
    }
    for (index, layer) in layers.iter().enumerate() {
        if !layer.weight.is_finite() || !(0.0..=1.0).contains(&layer.weight) {
            return Err(AnimError::InvalidWeight { layer: index });
        }
        for cursor in [Some(layer.current), layer.prev].into_iter().flatten() {
            if cursor.speed_permille.abs() > MAX_SPEED_PERMILLE {
                return Err(AnimError::InvalidSpeed { layer: index });
            }
            if clips.clips.get(cursor.clip.0 as usize).is_none() {
                return Err(AnimError::UnknownClip(cursor.clip));
            }
        }
        if let Some(prev) = layer.prev
            && fade_alpha(layer, time_ms).is_some()
        {
            let current_kind = clips.clips[layer.current.clip.0 as usize].info.kind;
            let prev_kind = clips.clips[prev.clip.0 as usize].info.kind;
            if (current_kind == ClipKind::Override) != (prev_kind == ClipKind::Override) {
                return Err(AnimError::MixedCrossfade { layer: index });
            }
        }
    }

    for (local, joint) in out.local.iter_mut().zip(rig.joints.iter()) {
        *local = joint.rest;
    }
    for layer in layers {
        if layer.weight == 0.0 {
            continue;
        }
        let current = &clips.clips[layer.current.clip.0 as usize];
        let alpha = fade_alpha(layer, time_ms);
        let prev = match (layer.prev, alpha) {
            (Some(cursor), Some(_)) => Some((&clips.clips[cursor.clip.0 as usize], cursor)),
            _ => None,
        };
        let animated = match prev {
            Some((prev_clip, _)) => current.info.joints.union(prev_clip.info.joints),
            None => current.info.joints,
        };
        for (index, local) in out.local.iter_mut().enumerate() {
            let joint = JointId(index as u8);
            if !layer.mask.contains(joint) || !animated.contains(joint) {
                continue;
            }
            let below = *local;
            let sample = layer_sample(current, layer.current, prev, alpha, joint, below, time_ms);
            *local = apply_layer(current.info.kind, below, sample, layer.weight);
        }
    }
    Ok(())
}

/// The crossfade alpha at `time_ms`, or `None` when there is no fade
/// in progress (no `prev`, `blend_ms == 0`, or the fade has finished).
fn fade_alpha(layer: &LayerPlay, time_ms: i32) -> Option<f32> {
    layer.prev?;
    if layer.blend_ms == 0 {
        return None;
    }
    let elapsed = time_ms.wrapping_sub(layer.current.start_ms) as i64;
    if elapsed >= layer.blend_ms as i64 {
        return None;
    }
    let clamped = elapsed.clamp(0, layer.blend_ms as i64);
    Some(clamped as f32 / layer.blend_ms as f32)
}

/// One joint's layer sample: the current clip's sample, crossfaded
/// from the previous clip's when a fade is in progress. A joint a clip
/// does not animate takes `below` (override) or the identity delta
/// (additive) on that side.
fn layer_sample(
    current: &Clip,
    current_cursor: ClipCursor,
    prev: Option<(&Clip, ClipCursor)>,
    alpha: Option<f32>,
    joint: JointId,
    below: JointTransform,
    time_ms: i32,
) -> JointTransform {
    let current_sample = clip_sample(current, current_cursor, joint, below, time_ms);
    match (prev, alpha) {
        (Some((prev_clip, prev_cursor)), Some(alpha)) => {
            if alpha == 0.0 {
                return clip_sample(prev_clip, prev_cursor, joint, below, time_ms);
            }
            let prev_sample = clip_sample(prev_clip, prev_cursor, joint, below, time_ms);
            blend(prev_sample, current_sample, alpha)
        }
        _ => current_sample,
    }
}

fn clip_sample(
    clip: &Clip,
    cursor: ClipCursor,
    joint: JointId,
    below: JointTransform,
    time_ms: i32,
) -> JointTransform {
    if !clip.info.joints.contains(joint) {
        return if clip.info.kind == ClipKind::Override {
            below
        } else {
            JointTransform::IDENTITY
        };
    }
    let (frame, next, frac) = frame_position(clip, cursor, time_ms);
    let per_frame = clip.info.joints.count() as usize;
    let rank = clip.info.joints.rank(joint);
    let a = clip.samples[frame * per_frame + rank];
    if frac == 0.0 || next == frame {
        return a;
    }
    let b = clip.samples[next * per_frame + rank];
    blend(a, b, frac)
}

/// Rotation nlerp, translation and scale lerp, by `t`.
fn blend(a: JointTransform, b: JointTransform, t: f32) -> JointTransform {
    JointTransform {
        rotation: quat_nlerp(a.rotation, b.rotation, t),
        translation: lerp_vec3(a.translation, b.translation, t),
        scale: lerp(a.scale, b.scale, t),
    }
}

/// Applies one layer's sample to the pose below it, by weight.
fn apply_layer(
    kind: ClipKind,
    below: JointTransform,
    sample: JointTransform,
    weight: f32,
) -> JointTransform {
    match kind {
        ClipKind::Override => {
            if weight == 1.0 {
                sample
            } else {
                blend(below, sample, weight)
            }
        }
        ClipKind::AdditiveFromRest | ClipKind::AdditiveFromFirstFrame => {
            let delta = if weight == 1.0 {
                sample
            } else {
                blend(JointTransform::IDENTITY, sample, weight)
            };
            JointTransform {
                rotation: quat_mul(below.rotation, delta.rotation),
                translation: add(below.translation, delta.translation),
                scale: below.scale * delta.scale,
            }
        }
    }
}

/// The unwrapped tick position of a cursor at `time_ms`, in units of
/// 1/1_000_000 frame (see the module docs). `i128` so marker queries
/// with unvalidated speeds cannot overflow; pose evaluation validates
/// speed first and the value fits `i64` there.
pub(crate) fn position_ticks(clip: &Clip, cursor: ClipCursor, time_ms: i32) -> i128 {
    let elapsed = (time_ms.wrapping_sub(cursor.start_ms) as i64).max(0) as i128;
    let base: i128 = if cursor.speed_permille < 0 {
        (clip.info.frame_count as i128 - 1) * 1_000_000
    } else {
        0
    };
    base + elapsed * clip.info.rate_hz as i128 * cursor.speed_permille as i128
}

/// `(frame, next_frame, fraction)` at `time_ms`: looping reduces with
/// `rem_euclid` (last frame interpolates into frame 0), non-looping
/// clamps to the last frame.
pub(crate) fn frame_position(clip: &Clip, cursor: ClipCursor, time_ms: i32) -> (usize, usize, f32) {
    let frame_count = clip.info.frame_count as i128;
    let ticks = position_ticks(clip, cursor, time_ms);
    let pos = if clip.info.looping {
        ticks.rem_euclid(frame_count * 1_000_000)
    } else {
        ticks.clamp(0, (frame_count - 1) * 1_000_000)
    };
    let frame = (pos / 1_000_000) as usize;
    let frac = (pos % 1_000_000) as f32 / 1_000_000.0;
    let next = if clip.info.looping {
        (frame + 1) % clip.info.frame_count as usize
    } else {
        (frame + 1).min(clip.info.frame_count as usize - 1)
    };
    (frame, next, frac)
}

/// Resolves model space from locals in one forward pass (parents
/// precede children): roots copy their local, every other joint is
/// `local.then(&model[parent])`. `Err(PoseRigMismatch)` when `pose` is
/// not sized for `rig`.
pub fn resolve_model(rig: &Rig, pose: &mut Pose) -> Result<(), AnimError> {
    pose.check_rig(rig)?;
    for index in 0..rig.joints.len() {
        pose.model[index] = match rig.joints[index].parent {
            None => pose.local[index],
            Some(parent) => pose.local[index].then(&pose.model[parent.0 as usize]),
        };
    }
    Ok(())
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
