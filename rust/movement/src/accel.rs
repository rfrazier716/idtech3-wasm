//! Friction and acceleration. The game picks which terms apply and
//! with what values (ground, air, water, flight; slick surfaces,
//! knockback); these only do the arithmetic.

use crate::Vec3;

/// Ground friction term: `control = max(speed, stop_speed)`, drop
/// `control * friction * dt`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundFriction {
    pub friction: f32,
    pub stop_speed: f32,
}

/// The friction terms that apply this step, summed into one speed
/// drop. A term the game leaves out (`None` or `0.0`) adds nothing:
/// the game decides that a slick surface or knockback skips ground
/// friction, or that a spectator uses flight friction.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Friction {
    pub ground: Option<GroundFriction>,
    /// Drop `speed * water * dt`. Stock passes water friction times
    /// the water level here.
    pub water: f32,
    /// Drop `speed * flight * dt`.
    pub flight: f32,
}

/// How [`accelerate`] adds speed toward the wish direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccelMode {
    /// Quake: only the velocity component along `wish_dir` is capped at
    /// `wish_speed`, so steering the wish direction across the velocity
    /// keeps adding speed (strafe jumping).
    StrafeJump,
    /// The velocity vector is pushed toward `wish_dir * wish_speed` by
    /// at most `accel * dt * wish_speed`, so total speed never exceeds
    /// `wish_speed` through acceleration alone.
    VectorClamped,
}

/// `velocity` after this step's friction. Speed is measured without
/// the component along `ignore_axis` (unit; stock passes up while
/// walking). Below 1 unit/s the components perpendicular to
/// `ignore_axis` become zero and the axis component is kept;
/// otherwise the whole vector is scaled by
/// `max(speed - drop, 0) / speed` (stock scales the ignored axis too,
/// and that quirk is kept). Never reverses direction.
pub fn apply_friction(
    velocity: Vec3,
    dt: f32,
    friction: &Friction,
    ignore_axis: Option<Vec3>,
) -> Vec3 {
    let _ = (velocity, dt, friction, ignore_axis);
    todo!("fill: measured speed, summed drop, scale, sub-1 snap")
}

/// `velocity` after accelerating toward unit `wish_dir` at up to
/// `wish_speed`, rate `accel` (per second, times `wish_speed`), over
/// `dt` seconds, in `mode`. A zero `wish_dir` or `wish_speed` leaves
/// velocity unchanged.
pub fn accelerate(
    velocity: Vec3,
    wish_dir: Vec3,
    wish_speed: f32,
    accel: f32,
    dt: f32,
    mode: AccelMode,
) -> Vec3 {
    let _ = (velocity, wish_dir, wish_speed, accel, dt, mode);
    todo!("fill: StrafeJump projection, VectorClamped push")
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "fill: apply_friction"]
    fn friction_stops_without_reversing() {
        // velocity [50, 0, 0], ground friction 6, stop_speed 100, dt
        // 0.1: drop is 100 * 6 * 0.1 = 60 > 50, so the result is [0, 0, 0]
        // exactly, never [-10, 0, 0]. Repeating steps from [320, 0, 0]
        // decreases speed monotonically to zero and x never goes negative.
        todo!()
    }

    #[test]
    #[ignore = "fill: apply_friction"]
    fn friction_ignores_axis_when_measuring() {
        // velocity [0.5, 0, -300] with ignore_axis up: measured speed is
        // 0.5 < 1, so x and y become 0 and z stays -300. velocity
        // [100, 0, -300] with ignore up, ground friction 6, stop 100,
        // dt 0.05: scale (100 - 30) / 100 applies to all three
        // components (stock quirk), giving [70, 0, -210].
        todo!()
    }

    #[test]
    #[ignore = "fill: apply_friction"]
    fn friction_terms_sum() {
        // Ground, water and flight terms together drop the sum of each
        // term's drop; Friction::default() leaves velocity unchanged.
        todo!()
    }

    #[test]
    #[ignore = "fill: accelerate"]
    fn strafe_jump_projection_adds_speed_past_wish_speed() {
        // velocity [320, 0, 0], wish_dir at 80 degrees off it, wish_speed
        // 320, accel 1, dt 0.05: the component along wish_dir is
        // 320 * cos 80 = 55.6 < 320, so speed is added and the result's
        // length exceeds 320. Repeating with wish_dir kept near 90
        // degrees off velocity grows speed every step (the strafe-jump
        // property).
        todo!()
    }

    #[test]
    #[ignore = "fill: accelerate"]
    fn vector_clamped_never_exceeds_wish_speed() {
        // Same inputs in VectorClamped: the result's length is at most
        // 320 on every step, and from rest it converges to
        // wish_dir * 320.
        todo!()
    }

    #[test]
    #[ignore = "fill: accelerate"]
    fn accelerate_caps_add_speed() {
        // From rest, wish [1, 0, 0] at 320, accel 10, dt 0.05, both
        // modes: velocity becomes [160, 0, 0] (accel * dt * wish_speed);
        // at [300, 0, 0] StrafeJump adds only the 20 still missing.
        todo!()
    }
}
