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
    let measured = match ignore_axis {
        Some(axis) => crate::math::reject(velocity, axis),
        None => velocity,
    };
    let speed = crate::math::length(measured);
    if speed < 1.0 {
        return match ignore_axis {
            Some(axis) => crate::math::scale(axis, crate::math::dot(velocity, axis)),
            None => [0.0; 3],
        };
    }
    let mut drop = 0.0;
    if let Some(ground) = friction.ground {
        let control = if speed < ground.stop_speed {
            ground.stop_speed
        } else {
            speed
        };
        drop += control * ground.friction * dt;
    }
    drop += speed * friction.water * dt;
    drop += speed * friction.flight * dt;
    let new_speed = if speed - drop > 0.0 {
        speed - drop
    } else {
        0.0
    };
    crate::math::scale(velocity, new_speed / speed)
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
    if wish_speed == 0.0 || crate::math::dot(wish_dir, wish_dir) == 0.0 {
        return velocity;
    }
    match mode {
        AccelMode::StrafeJump => {
            let current = crate::math::dot(velocity, wish_dir);
            let add = wish_speed - current;
            if add <= 0.0 {
                return velocity;
            }
            let accel_speed = accel * dt * wish_speed;
            let accel_speed = if accel_speed < add { accel_speed } else { add };
            crate::math::ma(velocity, accel_speed, wish_dir)
        }
        AccelMode::VectorClamped => {
            let target = crate::math::scale(wish_dir, wish_speed);
            let delta = crate::math::sub(target, velocity);
            let dist = crate::math::length(delta);
            let max_delta = accel * dt * wish_speed;
            if dist <= max_delta {
                target
            } else if dist == 0.0 {
                velocity
            } else {
                crate::math::ma(velocity, max_delta / dist, delta)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::length;

    fn ground_friction() -> Friction {
        Friction {
            ground: Some(GroundFriction {
                friction: 6.0,
                stop_speed: 100.0,
            }),
            ..Friction::default()
        }
    }

    #[test]
    fn friction_stops_without_reversing() {
        let v = apply_friction([50.0, 0.0, 0.0], 0.1, &ground_friction(), None);
        assert_eq!(v, [0.0; 3]);
        let mut v = [320.0, 0.0, 0.0];
        let mut prev = 320.0;
        for _ in 0..200 {
            v = apply_friction(v, 0.008, &ground_friction(), None);
            assert!(v[0] >= 0.0, "never reverses: {v:?}");
            assert!(v[0] <= prev, "monotone: {v:?} after {prev}");
            prev = v[0];
        }
        assert_eq!(v, [0.0; 3]);
    }

    #[test]
    fn friction_ignores_axis_when_measuring() {
        let up = Some([0.0, 0.0, 1.0]);
        let v = apply_friction([0.5, 0.0, -300.0], 0.05, &ground_friction(), up);
        assert_eq!(v, [0.0, 0.0, -300.0]);
        // Stock quirk: the scale applies to the ignored axis too.
        let v = apply_friction([100.0, 0.0, -300.0], 0.05, &ground_friction(), up);
        assert!((v[0] - 70.0).abs() < 1e-4, "{v:?}");
        assert!((v[2] - -210.0).abs() < 1e-3, "{v:?}");
    }

    #[test]
    fn friction_terms_sum() {
        let all = Friction {
            ground: Some(GroundFriction {
                friction: 6.0,
                stop_speed: 100.0,
            }),
            water: 1.0,
            flight: 2.0,
        };
        // speed 200, dt 0.1: ground drop 200*6*0.1=120, water 20,
        // flight 40; total 180, leaving 20.
        let v = apply_friction([200.0, 0.0, 0.0], 0.1, &all, None);
        assert!((v[0] - 20.0).abs() < 1e-4, "{v:?}");
        assert_eq!(
            apply_friction([200.0, 0.0, 0.0], 0.1, &Friction::default(), None),
            [200.0, 0.0, 0.0]
        );
    }

    fn wish_at_degrees(deg: f32) -> Vec3 {
        // Test-only trig through std; the crate itself needs none.
        let rad = deg * core::f32::consts::PI / 180.0;
        [rad.cos(), rad.sin(), 0.0]
    }

    #[test]
    fn strafe_jump_projection_adds_speed_past_wish_speed() {
        let wish = wish_at_degrees(80.0);
        let v = accelerate(
            [320.0, 0.0, 0.0],
            wish,
            320.0,
            1.0,
            0.05,
            AccelMode::StrafeJump,
        );
        assert!(length(v) > 320.0, "speed {} past wish speed", length(v));
        // Keeping the wish direction near 90 degrees off the velocity
        // grows speed every step: the strafe-jump property.
        let mut v = [320.0, 0.0, 0.0];
        let mut prev = length(v);
        for _ in 0..50 {
            let (dir, _) = crate::math::normalize(v);
            // Wish 80 degrees to the left of the current direction.
            let wish = wish_at_degrees(80.0);
            let wish = [
                dir[0] * wish[0] - dir[1] * wish[1],
                dir[0] * wish[1] + dir[1] * wish[0],
                0.0,
            ];
            v = accelerate(v, wish, 320.0, 1.0, 0.05, AccelMode::StrafeJump);
            assert!(length(v) > prev, "{} after {prev}", length(v));
            prev = length(v);
        }
    }

    #[test]
    fn vector_clamped_never_exceeds_wish_speed() {
        let wish = wish_at_degrees(80.0);
        let v = accelerate(
            [320.0, 0.0, 0.0],
            wish,
            320.0,
            1.0,
            0.05,
            AccelMode::VectorClamped,
        );
        assert!(length(v) <= 320.0 + 1e-3, "{}", length(v));
        let mut v = [0.0; 3];
        for _ in 0..200 {
            v = accelerate(v, wish, 320.0, 10.0, 0.05, AccelMode::VectorClamped);
            assert!(length(v) <= 320.0 + 1e-3);
        }
        let target = crate::math::scale(wish, 320.0);
        assert!(length(crate::math::sub(v, target)) < 1e-3, "{v:?}");
    }

    #[test]
    fn accelerate_caps_add_speed() {
        for mode in [AccelMode::StrafeJump, AccelMode::VectorClamped] {
            let v = accelerate([0.0; 3], [1.0, 0.0, 0.0], 320.0, 10.0, 0.05, mode);
            assert!((v[0] - 160.0).abs() < 1e-4, "{mode:?} {v:?}");
        }
        let v = accelerate(
            [300.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            320.0,
            10.0,
            0.05,
            AccelMode::StrafeJump,
        );
        assert!((v[0] - 320.0).abs() < 1e-4, "{v:?}");
        // Zero wish leaves velocity unchanged in both modes.
        for mode in [AccelMode::StrafeJump, AccelMode::VectorClamped] {
            assert_eq!(
                accelerate([10.0, 0.0, 0.0], [0.0; 3], 320.0, 10.0, 0.05, mode),
                [10.0, 0.0, 0.0]
            );
            assert_eq!(
                accelerate([10.0, 0.0, 0.0], [1.0, 0.0, 0.0], 0.0, 10.0, 0.05, mode),
                [10.0, 0.0, 0.0]
            );
        }
    }
}
