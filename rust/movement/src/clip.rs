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
    let _ = (velocity, normal, overclip);
    todo!("fill: backoff along normal, overclip into the plane")
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "fill: clip_velocity"]
    fn clip_into_wall_keeps_tangential_and_pushes_out() {
        // velocity [100, 50, 0] against normal [-1, 0, 0], overclip
        // 1.001: y stays 50, x becomes -0.1 (100 - 100 * 1.001), so the
        // result moves away from the wall by the overclip margin.
        todo!()
    }

    #[test]
    #[ignore = "fill: clip_velocity"]
    fn clip_moving_away_divides_by_overclip() {
        // velocity [-100, 0, 0] against normal [-1, 0, 0] (moving away):
        // backoff 100 / 1.001 is subtracted, leaving a small residual
        // away from the plane; overclip 1.0 leaves exactly [0, 0, 0] for a
        // head-on hit and exact tangency for an oblique one.
        todo!()
    }
}
