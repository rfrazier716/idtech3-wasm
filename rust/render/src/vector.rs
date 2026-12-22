//! Points and directions.

pub type Vec3 = [f32; 3];

pub fn zip(a: Vec3, b: Vec3, f: impl Fn(f32, f32) -> f32) -> Vec3 {
    [f(a[0], b[0]), f(a[1], b[1]), f(a[2], b[2])]
}

pub fn plus(a: Vec3, b: Vec3) -> Vec3 {
    zip(a, b, |a, b| a + b)
}

pub fn minus(a: Vec3, b: Vec3) -> Vec3 {
    zip(a, b, |a, b| a - b)
}

pub fn times(a: Vec3, scale: f32) -> Vec3 {
    a.map(|a| a * scale)
}

pub fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Length one. Zero stays zero.
#[inline(never)] // for size
pub fn unit(a: Vec3) -> Vec3 {
    let squared = dot(a, a);
    if squared == 0.0 {
        [0.0; 3]
    } else {
        times(a, 1.0 / square_root(squared))
    }
}

/// Length one, and the length it had. Zero stays zero. The length comes out
/// as the squared length times the inverse root, the renderer's rounding.
pub fn unit_and_length(a: Vec3) -> (Vec3, f32) {
    let squared = dot(a, a);
    if squared == 0.0 {
        return (a, 0.0);
    }
    let inverse = 1.0 / square_root(squared);
    (times(a, inverse), squared * inverse)
}

/// About length one, up to 0.2% off. Guests see results that depend on the
/// error, so this has to stay the approximation that it is.
#[inline(never)] // for size
pub fn roughly_unit(a: Vec3) -> Vec3 {
    let squared = dot(a, a);
    let guess =
        f32::from_bits(0x5f37_59df_u32.wrapping_sub((squared.to_bits() as i32 >> 1) as u32));
    times(a, guess * (1.5 - squared * 0.5 * guess * guess))
}

/// Correctly rounded. `core` has none yet.
#[inline(never)] // for size
pub fn square_root(value: f32) -> f32 {
    if value.is_nan() || value <= 0.0 || value.is_infinite() {
        return value;
    }
    let value = f64::from(value);
    let guess = f64::from_bits((value.to_bits() >> 1) + (1023 << 51));
    (0..5).fold(guess, |root, _| 0.5 * (root + value / root)) as f32
}
