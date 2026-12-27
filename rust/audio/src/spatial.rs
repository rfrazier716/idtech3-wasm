//! Spatial geometry, attenuation, stereo panning, and Doppler scaling.

/// Distance inside which sounds play without distance attenuation.
pub const FULL_VOLUME_RADIUS: f32 = 80.0;

/// Linear attenuation slope past [`FULL_VOLUME_RADIUS`].
pub const ATTENUATION_RATE: f32 = 0.0008;

/// Maximum distance squared for treating the listener's own entity as first-person.
pub const FIRST_PERSON_DISTANCE_SQ: f32 = 48.0 * 48.0;

/// Upper clamp on Doppler playback rate multiplier.
pub const DOPPLER_CLAMP: f32 = 50.0;

/// Three-dimensional position or direction in Quake world coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(transparent)]
pub struct SpatialVec(pub [f32; 3]);

impl SpatialVec {
    pub const ZERO: Self = Self([0.0, 0.0, 0.0]);

    pub fn dot(self, other: Self) -> f32 {
        self.0[0] * other.0[0] + self.0[1] * other.0[1] + self.0[2] * other.0[2]
    }

    pub fn len_sq(self) -> f32 {
        self.dot(self)
    }

    /// Normalize in place and return `(unit_dir, original_length)`.
    /// Mirrors `VectorNormalize` (`ilength = 1 / sqrt(len_sq); len = len_sq * ilength`).
    pub fn normalized_with_length(self) -> (Self, f32) {
        let sq = self.len_sq();
        if sq == 0.0 {
            return (self, 0.0);
        }
        let inv = 1.0 / square_root(sq);
        let len = sq * inv;
        (
            Self([self.0[0] * inv, self.0[1] * inv, self.0[2] * inv]),
            len,
        )
    }
}
impl core::ops::Add for SpatialVec {
    type Output = Self;
    fn add(self, other: Self) -> Self {
        Self([
            self.0[0] + other.0[0],
            self.0[1] + other.0[1],
            self.0[2] + other.0[2],
        ])
    }
}

impl core::ops::Sub for SpatialVec {
    type Output = Self;
    fn sub(self, other: Self) -> Self {
        Self([
            self.0[0] - other.0[0],
            self.0[1] - other.0[1],
            self.0[2] - other.0[2],
        ])
    }
}

/// Resolved integer stereo gain in `0..=255` (before master volume scaling).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StereoGain {
    pub left: i32,
    pub right: i32,
}

impl StereoGain {
    pub const SILENT: Self = Self { left: 0, right: 0 };

    pub const fn uniform(level: i32) -> Self {
        Self {
            left: level,
            right: level,
        }
    }

    pub const fn is_silent(self) -> bool {
        self.left <= 0 && self.right <= 0
    }
}

/// Current listener pose in world space.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Listener {
    pub entity: i32,
    pub origin: SpatialVec,
    /// Orthonormal listener basis: `[forward, left, up]`.
    pub axes: [SpatialVec; 3],
}

/// Compute attenuated stereo gain for a world-space sound source.
pub fn compute_stereo_gain(
    listener: &Listener,
    source_origin: SpatialVec,
    master_gain: i32,
    mono_output: bool,
) -> StereoGain {
    let diff = source_origin - listener.origin;
    let (dir, mut dist) = diff.normalized_with_length();
    dist -= FULL_VOLUME_RADIUS;
    if dist < 0.0 {
        dist = 0.0;
    }
    dist *= ATTENUATION_RATE;

    // `axes[1]` points left in Quake's coordinate frame; negate for right pan.
    let pan = -dir.dot(listener.axes[1]);

    let (left_scale, right_scale) = if mono_output {
        (1.0_f32, 1.0_f32)
    } else {
        let mut r = (0.5_f64 * (1.0_f64 + f64::from(pan))) as f32;
        let mut l = (0.5_f64 * (1.0_f64 - f64::from(pan))) as f32;
        if r < 0.0 {
            r = 0.0;
        }
        if l < 0.0 {
            l = 0.0;
        }
        (l, r)
    };

    let scale_r = ((1.0_f64 - f64::from(dist)) * f64::from(right_scale)) as f32;
    let mut right = (master_gain as f32 * scale_r) as i32;
    if right < 0 {
        right = 0;
    }

    let scale_l = ((1.0_f64 - f64::from(dist)) * f64::from(left_scale)) as f32;
    let mut left = (master_gain as f32 * scale_l) as i32;
    if left < 0 {
        left = 0;
    }

    StereoGain { left, right }
}

/// Detect whether the listener is hearing a sound directly through their own
/// first-person entity rather than from a third-person camera.
pub fn heard_through_listener(listener: &Listener, entity: i32, source_origin: SpatialVec) -> bool {
    if listener.entity != entity {
        return false;
    }
    (source_origin - listener.origin).len_sq() <= FIRST_PERSON_DISTANCE_SQ
}

/// Compute the Doppler playback multiplier for a moving looping entity.
/// Returns `None` when Doppler shift does not increase pitch (`<= 1.0`).
pub fn compute_doppler_scale(
    listener_entity_origin: SpatialVec,
    source_origin: SpatialVec,
    velocity: SpatialVec,
) -> Option<f32> {
    if velocity.len_sq() <= 0.0 {
        return None;
    }
    let dist_now_sq = (listener_entity_origin - source_origin).len_sq();
    let shifted = source_origin + velocity;
    let dist_next_sq = (listener_entity_origin - shifted).len_sq();
    let ratio = dist_next_sq / (dist_now_sq * 100.0);
    if ratio <= 1.0 || ratio.is_nan() {
        None
    } else if ratio > DOPPLER_CLAMP {
        Some(DOPPLER_CLAMP)
    } else {
        Some(ratio)
    }
}

/// Correctly rounded f32 square root, from `rust/math`.
pub use math::sqrt_f32 as square_root;

/// Sine in f64, from `rust/math`: the same series the engine
/// and SDK games use, for test-tone synthesis.
pub use math::sin_f64 as sine_f64;
