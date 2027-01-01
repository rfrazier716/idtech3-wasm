//! What a mover's motion does to something riding it.
//!
//! The stock server (`G_TryPushingEntity` in
//! `engine/code/game/g_mover.c`) and client prediction
//! (`CG_AdjustPositionForMover` in `engine/code/cgame/cg_ents.c`) each
//! carry a private copy of the same transform: rotate the rider's
//! offset from a pivot by the mover's angle change, take the
//! difference, add the mover's translation, and turn the rider's yaw by
//! the mover's yaw change. This is that transform once, in this crate
//! (one consumer, the mover code; the leaf takes it when a second
//! crate needs it).
//!
//! Stock rotation (C is the spec): the matrix is the axis rows of
//! `angle_delta` (stock `AngleVectors` with the right row negated to
//! left, which is [`deterministic_math::angles_to_axis`]), transposed;
//! the rotated offset is each transposed row dotted with the offset, in
//! row order.
//!
//! The two stock callers differ in two observable ways, which the
//! caller chooses rather than this function:
//!
//! - **Pivot.** The server pivots about the mover's origin *after* this
//!   frame's translation (it moves the pusher first); the client pivots
//!   about the origin at the earlier time. Pass whichever origin the
//!   caller's side uses.
//! - **Summation order.** The server adds the translation to the rider
//!   and then the rotation offset ([`RiderDelta::apply_sequential`]);
//!   the client sums translation and offset first and adds that
//!   ([`RiderDelta::apply_combined`]). The f32 bits can differ.

use crate::Vec3;

/// A rider's displacement for one mover step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RiderDelta {
    /// The mover's translation, as given.
    pub translation: Vec3,
    /// `R * offset - offset` for the rider's offset from the pivot.
    pub rotation_offset: Vec3,
    /// The mover's yaw change in degrees, as given (`angle_delta[1]`).
    /// The stock server turns a client's view by
    /// `angle_to_short(yaw_deg)` added to its yaw delta angle; that
    /// write, and whether non-clients turn at all, is the game's.
    pub yaw_deg: f32,
}

impl RiderDelta {
    /// `(origin + translation) + rotation_offset`, the stock server
    /// order.
    pub fn apply_sequential(&self, origin: Vec3) -> Vec3 {
        deterministic_math::add(
            deterministic_math::add(origin, self.translation),
            self.rotation_offset,
        )
    }

    /// `origin + (translation + rotation_offset)`, the stock client
    /// order.
    pub fn apply_combined(&self, origin: Vec3) -> Vec3 {
        deterministic_math::add(
            origin,
            deterministic_math::add(self.translation, self.rotation_offset),
        )
    }
}

/// The displacement of a rider at `rider_origin` when a mover pivoting
/// at `pivot` translates by `translation` and turns by `angle_delta`
/// (degrees, `[pitch, yaw, roll]`). Pure; NaN in gives NaN out.
pub fn mover_rider_delta(
    pivot: Vec3,
    translation: Vec3,
    angle_delta: Vec3,
    rider_origin: Vec3,
) -> RiderDelta {
    let axis = deterministic_math::angles_to_axis(angle_delta);
    let offset = deterministic_math::sub(rider_origin, pivot);
    // G_RotatePoint over the transposed axis rows: row i of the
    // transpose is column i of the axis.
    let rotated = [
        deterministic_math::dot([axis[0][0], axis[1][0], axis[2][0]], offset),
        deterministic_math::dot([axis[0][1], axis[1][1], axis[2][1]], offset),
        deterministic_math::dot([axis[0][2], axis[1][2], axis[2][2]], offset),
    ];
    RiderDelta {
        translation,
        rotation_offset: deterministic_math::sub(rotated, offset),
        yaw_deg: angle_delta[1],
    }
}
