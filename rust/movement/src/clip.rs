//! Velocity clipping against an impact plane.

use crate::Vec3;

/// `velocity` with its component into the plane of unit `normal`
/// removed and pushed out by `overclip` (stock 1.001), so the next
/// sweep starts moving away from the surface instead of grazing it.
///
/// The backoff is `velocity · normal`: multiplied by `overclip` when
/// moving into the plane (negative), divided by it when moving away,
/// and subtracted along `normal`. `overclip` is the caller's tuning; a
/// value of exactly 1 makes the result tangent to the plane.
pub fn clip_velocity(velocity: Vec3, normal: Vec3, overclip: f32) -> Vec3 {
    let mut backoff = crate::math::dot(velocity, normal);
    if backoff < 0.0 {
        backoff *= overclip;
    } else {
        backoff /= overclip;
    }
    crate::math::ma(velocity, -backoff, normal)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_into_wall_keeps_tangential_and_pushes_out() {
        let v = clip_velocity([100.0, 50.0, 0.0], [-1.0, 0.0, 0.0], 1.001);
        assert_eq!(v[1], 50.0);
        assert_eq!(v[2], 0.0);
        assert!((v[0] - -0.1).abs() < 1e-4, "vx {}", v[0]);
        assert!(v[0] < 0.0, "result moves away from the wall");
    }

    #[test]
    fn clip_moving_away_divides_by_overclip() {
        // Moving away from the plane: backoff 100 / 1.001 is subtracted
        // along the normal, leaving a small residual away from it.
        let v = clip_velocity([-100.0, 0.0, 0.0], [-1.0, 0.0, 0.0], 1.001);
        assert!((v[0] - -0.0999).abs() < 1e-3, "vx {}", v[0]);
        // Overclip 1.0: head-on stops exactly, oblique is exact tangent.
        assert_eq!(
            clip_velocity([100.0, 0.0, 0.0], [-1.0, 0.0, 0.0], 1.0),
            [0.0; 3]
        );
        let t = clip_velocity([100.0, 50.0, 0.0], [-1.0, 0.0, 0.0], 1.0);
        assert_eq!(t, [0.0, 50.0, 0.0]);
    }
}
