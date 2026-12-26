//! Mumble positional values as host-contract values
//! (Emscripten removal E3.3).
//!
//! A browser has no shared memory and no Mumble client,
//! so the engine computes the same values
//! `CL_UpdateMumble` publishes through `libmumblelink.c`
//! and offers them to the embedder through the host
//! contract, off by default. The native runner keeps a
//! real shared-memory writer behind the platform contract
//! so the values stay testable. Nothing here calls
//! `shm_open` or `mmap`; those imports die with the C
//! file at wiring.
//!
//! Transform matching retained C: position scaled by
//! `cl_mumbleScale` (default 0.0254, inches to meters)
//! with y and z swapped, forward and up from
//! `AngleVectors` with y and z swapped, avatar and camera
//! identical, version 2.

/// Values offered to the embedder each active frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MumbleValues {
    pub version: u32,
    pub avatar_position: [f32; 3],
    pub avatar_front: [f32; 3],
    pub avatar_top: [f32; 3],
    pub camera_position: [f32; 3],
    pub camera_front: [f32; 3],
    pub camera_top: [f32; 3],
}

/// Mumble link state: off by default, suppression of VoIP
/// capture while active matching retained C.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MumbleLink {
    pub enabled: bool,
    pub scale: f32,
}

impl Default for MumbleLink {
    fn default() -> Self {
        Self {
            enabled: false,
            scale: 0.0254,
        }
    }
}

fn angle_vectors(angles: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    // AngleVectors in q_math.c: pitch, yaw, roll degrees.
    let deg = core::f32::consts::PI * 2.0 / 360.0;
    let (sy, cy) = sin_cos(angles[1] * deg);
    let (sp, cp) = sin_cos(angles[0] * deg);
    let (sr, cr) = sin_cos(angles[2] * deg);
    let forward = [cp * cy, cp * sy, -sp];
    let up = [cr * sp * cy + -sr * -sy, cr * sp * sy + -sr * cy, cr * cp];
    (forward, up)
}

fn sin_cos(x: f32) -> (f32, f32) {
    // no_std float trig through libm would add a direct
    // dependency; the runtime already computes view
    // vectors elsewhere, and wiring passes forward and up
    // in. This fallback keeps the module self-contained
    // for tests with a Taylor range reduction adequate
    // for degree inputs.
    let mut r = x % (2.0 * core::f32::consts::PI);
    if r > core::f32::consts::PI {
        r -= 2.0 * core::f32::consts::PI;
    } else if r < -core::f32::consts::PI {
        r += 2.0 * core::f32::consts::PI;
    }
    let r2 = r * r;
    let sin = r * (1.0 - r2 / 6.0 * (1.0 - r2 / 20.0 * (1.0 - r2 / 42.0 * (1.0 - r2 / 72.0))));
    let cos = 1.0 - r2 / 2.0 * (1.0 - r2 / 12.0 * (1.0 - r2 / 30.0 * (1.0 - r2 / 56.0)));
    (sin, cos)
}

impl MumbleLink {
    /// VoIP capture is suppressed while Mumble is in use.
    pub fn suppresses_voip_capture(&self) -> bool {
        self.enabled
    }

    /// Compute offered values from snapshot origin and
    /// view angles, or `None` when disabled, matching
    /// `CL_UpdateMumble` early return.
    pub fn values(&self, origin: [f32; 3], view_angles: [f32; 3]) -> Option<MumbleValues> {
        if !self.enabled {
            return None;
        }
        let (forward, up) = angle_vectors(view_angles);
        Some(self.values_from_vectors(origin, forward, up))
    }

    /// Transform with forward and up supplied by wiring,
    /// the exact retained C axis swap and scale.
    pub fn values_from_vectors(
        &self,
        origin: [f32; 3],
        forward: [f32; 3],
        up: [f32; 3],
    ) -> MumbleValues {
        let position = [
            origin[0] * self.scale,
            origin[2] * self.scale,
            origin[1] * self.scale,
        ];
        let front = [forward[0], forward[2], forward[1]];
        let top = [up[0], up[2], up[1]];
        MumbleValues {
            version: 2,
            avatar_position: position,
            avatar_front: front,
            avatar_top: top,
            camera_position: position,
            camera_front: front,
            camera_top: top,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_by_default_and_suppression() {
        let link = MumbleLink::default();
        assert!(!link.enabled);
        assert_eq!(link.scale, 0.0254);
        assert!(!link.suppresses_voip_capture());
        assert_eq!(link.values([1.0, 2.0, 3.0], [0.0, 0.0, 0.0]), None);
        let on = MumbleLink {
            enabled: true,
            ..Default::default()
        };
        assert!(on.suppresses_voip_capture());
        assert!(on.values([0.0; 3], [0.0; 3]).is_some());
    }

    #[test]
    fn axis_swap_and_scale_match_c() {
        let link = MumbleLink {
            enabled: true,
            scale: 0.0254,
        };
        let values =
            link.values_from_vectors([100.0, 200.0, 300.0], [1.0, 2.0, 3.0], [4.0, 5.0, 6.0]);
        assert_eq!(values.version, 2);
        assert_eq!(
            values.avatar_position,
            [100.0 * 0.0254, 300.0 * 0.0254, 200.0 * 0.0254]
        );
        assert_eq!(values.avatar_front, [1.0, 3.0, 2.0]);
        assert_eq!(values.avatar_top, [4.0, 6.0, 5.0]);
        assert_eq!(values.camera_position, values.avatar_position);
        assert_eq!(values.camera_front, values.avatar_front);
        assert_eq!(values.camera_top, values.avatar_top);
    }

    #[test]
    fn angle_vectors_cardinal_directions() {
        let link = MumbleLink {
            enabled: true,
            scale: 1.0,
        };
        // Facing +x, up +z in engine space; after swap
        // front stays x, top becomes y.
        let v = link.values([0.0; 3], [0.0, 0.0, 0.0]).unwrap();
        assert!((v.avatar_front[0] - 1.0).abs() < 1e-5);
        assert!(v.avatar_front[1].abs() < 1e-5);
        assert!(v.avatar_front[2].abs() < 1e-5);
        assert!((v.avatar_top[1] - 1.0).abs() < 1e-5);
        // Yaw 90 faces +y engine, which swaps to +z.
        let v = link.values([0.0; 3], [0.0, 90.0, 0.0]).unwrap();
        assert!(v.avatar_front[0].abs() < 1e-4);
        assert!((v.avatar_front[2] - 1.0).abs() < 1e-4);
    }
}
