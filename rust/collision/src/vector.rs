use core::array::from_fn;
use core::ops::{Add, Index, Mul, Neg, Sub};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(transparent)]
pub struct Vec3(pub [f32; 3]);

impl Vec3 {
    pub const ZERO: Self = Self([0.0; 3]);

    /// One along `axis`.
    pub(crate) fn unit(axis: usize, length: f32) -> Self {
        Self(from_fn(|i| if i == axis { length } else { 0.0 }))
    }

    pub(crate) fn zip(self, other: Self, f: impl Fn(f32, f32) -> f32) -> Self {
        Self([
            f(self[0], other[0]),
            f(self[1], other[1]),
            f(self[2], other[2]),
        ])
    }

    pub(crate) fn dot(self, other: Self) -> f32 {
        self[0] * other[0] + self[1] * other[1] + self[2] * other[2]
    }

    pub(crate) fn cross(self, b: Self) -> Self {
        let a = self;
        Self([
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ])
    }

    pub(crate) fn length_squared(self) -> f32 {
        self.dot(self)
    }

    pub(crate) fn length(self) -> f32 {
        square_root(self.length_squared())
    }

    /// The direction, and the length it had. No direction stays as it is.
    pub(crate) fn normalized(self) -> (Self, f32) {
        let squared = self.length_squared();
        if squared == 0.0 {
            return (self, squared);
        }
        let inverse = 1.0 / square_root(squared);
        (self * inverse, squared * inverse)
    }

    /// `self + direction * amount`
    pub(crate) fn along(self, direction: Self, amount: f32) -> Self {
        self + direction * amount
    }

    /// Towards `to` by a fraction of the way.
    pub(crate) fn toward(self, to: Self, fraction: f32) -> Self {
        self.zip(to, |a, b| a + fraction * (b - a))
    }

    /// In the coordinates that these axes span.
    pub(crate) fn turned(self, axes: &[Self; 3]) -> Self {
        Self(axes.map(|axis| axis.dot(self)))
    }

    /// Inverse of [`Self::turned`] for an orthonormal basis (multiply by transpose).
    pub(crate) fn unturned(self, axes: &[Self; 3]) -> Self {
        Self([
            axes[0][0] * self[0] + axes[1][0] * self[1] + axes[2][0] * self[2],
            axes[0][1] * self[0] + axes[1][1] * self[1] + axes[2][1] * self[2],
            axes[0][2] * self[0] + axes[1][2] * self[1] + axes[2][2] * self[2],
        ])
    }

    /// Sign mask of components: bit `i` set iff `self[i] < 0.0`.
    pub(crate) fn sign_mask(self) -> u8 {
        ((self[0] < 0.0) as u8) | (((self[1] < 0.0) as u8) << 1) | (((self[2] < 0.0) as u8) << 2)
    }

    /// Positive-axis classification: `Some(0|1|2)` for `+X/+Y/+Z`, `None` otherwise.
    pub(crate) fn positive_axis(self) -> Option<u8> {
        if self[0] == 1.0 {
            Some(0)
        } else if self[1] == 1.0 {
            Some(1)
        } else if self[2] == 1.0 {
            Some(2)
        } else {
            None
        }
    }
}

impl Index<usize> for Vec3 {
    type Output = f32;
    fn index(&self, axis: usize) -> &f32 {
        &self.0[axis]
    }
}

impl Add for Vec3 {
    type Output = Self;
    fn add(self, other: Self) -> Self {
        self.zip(other, |a, b| a + b)
    }
}

impl Sub for Vec3 {
    type Output = Self;
    fn sub(self, other: Self) -> Self {
        self.zip(other, |a, b| a - b)
    }
}

impl Mul<f32> for Vec3 {
    type Output = Self;
    fn mul(self, scale: f32) -> Self {
        Self(self.0.map(|a| a * scale))
    }
}

impl Neg for Vec3 {
    type Output = Self;
    fn neg(self) -> Self {
        Self(self.0.map(|a| -a))
    }
}

/// An axis-aligned box.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct Bounds {
    pub mins: Vec3,
    pub maxs: Vec3,
}

impl Bounds {
    /// Around all of `points`, if there are any.
    pub(crate) fn around(points: impl IntoIterator<Item = Vec3>) -> Option<Self> {
        points.into_iter().fold(None, |bounds, p| {
            let Self { mins, maxs } = bounds.unwrap_or(Self { mins: p, maxs: p });
            Some(Self {
                mins: mins.zip(p, |a, b| if b < a { b } else { a }),
                maxs: maxs.zip(p, |a, b| if b > a { b } else { a }),
            })
        })
    }

    pub(crate) fn grown(self, by: f32) -> Self {
        Self {
            mins: Vec3(self.mins.0.map(|v| v - by)),
            maxs: Vec3(self.maxs.0.map(|v| v + by)),
        }
    }

    /// The middle, and the box as it is when centered there.
    /// Uses 64-bit intermediate scaling (`* 0.5`) to match the C engine.
    pub(crate) fn centered(self) -> (Vec3, Self) {
        let middle = Vec3(from_fn(|i| {
            (f64::from(self.mins[i] + self.maxs[i]) * 0.5) as f32
        }));
        (
            middle,
            Self {
                mins: self.mins - middle,
                maxs: self.maxs - middle,
            },
        )
    }

    /// Whether the two are at most `gap` apart on every axis.
    pub(crate) fn near(&self, other: &Self, gap: f64) -> bool {
        (0..3).all(|i| {
            !(f64::from(self.maxs[i]) < f64::from(other.mins[i]) - gap
                || f64::from(self.mins[i]) > f64::from(other.maxs[i]) + gap)
        })
    }

    /// Whether a point is at most `gap` outside this box on every axis.
    pub(crate) fn near_point(&self, point: Vec3, gap: f64) -> bool {
        (0..3).all(|i| {
            !(f64::from(self.maxs[i]) < f64::from(point[i]) - gap
                || f64::from(self.mins[i]) > f64::from(point[i]) + gap)
        })
    }

    /// Strict overlap test (no epsilon): returns false if separated on any axis.
    pub(crate) fn overlaps(&self, other: &Self) -> bool {
        !(self.mins[0] > other.maxs[0]
            || self.mins[1] > other.maxs[1]
            || self.mins[2] > other.maxs[2]
            || self.maxs[0] < other.mins[0]
            || self.maxs[1] < other.mins[1]
            || self.maxs[2] < other.mins[2])
    }
}

/// Fast inverse-square-root approximation (`0x5f3759df`, two Newton steps) used
/// by C's capsule-vs-capsule solver.
pub(crate) fn approx_root(number: f32) -> f32 {
    let half = number * 0.5;
    let bits = 0x5f37_59df_u32.wrapping_sub(number.to_bits() >> 1);
    let mut y = f32::from_bits(bits);
    y = y * (1.5 - (half * y * y));
    y = y * (1.5 - (half * y * y));
    number * y
}

/// Correctly rounded. `core` has none.
pub fn square_root(value: f32) -> f32 {
    if value.is_nan() || value <= 0.0 || value.is_infinite() {
        return value;
    }
    let value = f64::from(value);
    let guess = f64::from_bits((value.to_bits() >> 1) + (1023 << 51));
    (0..5).fold(guess, |root, _| 0.5 * (root + value / root)) as f32
}
