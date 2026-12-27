//! Platform and engine host services needed by the renderer.
//!
//! Nothing in `Host` may longjmp or unwind across Rust frames; fatal renderer
//! faults are returned as [`RenderFault`] so the C shim can call `ri.Error`
//! after Rust returns.

use alloc::string::String;
use alloc::vec::Vec;

/// Console print severity matching Q3's `printParm_t`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    All,
    Developer,
    Warning,
}

/// Fatal or drop-level fault returned to the caller instead of longjmping.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderFault {
    pub fatal: bool,
    pub message: String,
}

impl RenderFault {
    pub fn drop_error(message: impl Into<String>) -> Self {
        Self {
            fatal: false,
            message: message.into(),
        }
    }

    pub fn fatal_error(message: impl Into<String>) -> Self {
        Self {
            fatal: true,
            message: message.into(),
        }
    }
}

/// Host callbacks (VFS, console, timing, cinematics, JPEG/AVI, swap, math).
pub trait Host {
    fn log(&mut self, level: LogLevel, message: &str);
    fn milliseconds(&mut self) -> i32;

    fn read_file(&mut self, path: &str) -> Option<Vec<u8>>;
    fn file_exists(&mut self, path: &str) -> bool;
    fn list_files(&mut self, directory: &str, extension: &str) -> Vec<String>;
    fn write_file(&mut self, path: &str, bytes: &[u8]);

    fn play_cinematic(&mut self, name: &str) -> i32;
    fn run_cinematic(&mut self, handle: i32);
    fn upload_cinematic(&mut self, handle: i32);

    fn save_jpeg(&mut self, path: &str, quality: i32, width: i32, height: i32, rgb: &[u8]);
    fn encode_jpeg(&mut self, quality: i32, width: i32, height: i32, rgb: &[u8]) -> Vec<u8>;
    fn write_avi_frame(&mut self, bytes: &[u8]);

    fn swap_buffers(&mut self);
    /// Profiling phase mark (performance.mark in browser); noop default.
    fn mark(&mut self, _name: &str) {}
    fn set_gamma_ramp(&mut self, ramp: &[u8; 256]);
    fn low_physical_memory(&mut self) -> bool;
    fn rand_next(&mut self) -> i32;
    fn rand_max(&self) -> i32;

    fn sin(&self, x: f64) -> f64;
    fn cos(&self, x: f64) -> f64;
    fn tan(&self, x: f64) -> f64;
    fn acos(&self, x: f64) -> f64;
    fn sqrt(&self, x: f64) -> f64;
    fn pow(&self, base: f64, exp: f64) -> f64;
    fn powf(&self, base: f32, exp: f32) -> f32;
    fn log2(&self, x: f64) -> f64;
}

/// Pure-Rust floor without pulling in libm.
pub fn floor_f64(x: f64) -> f64 {
    if x.abs() >= 4.5e15 || x.is_nan() {
        return x;
    }
    let whole = x as i64 as f64;
    if whole > x {
        whole - 1.0
    } else if whole == 0.0 {
        0.0f64.copysign(x)
    } else {
        whole
    }
}

/// Host math for `no_std` hosts: the renderer calls these through
/// [`Host`] where the product host answers with C libm. Accuracy is
/// part of the contract, not an implementation detail: texture mip
/// generation (`shrink::Halver`) raises pixels to the 2.2 power and
/// back through `1.0 / 2.2` at every level, and the gamma tables
/// raise through `1.0 / gamma`. An approximation that treats a
/// fractional exponent as a square root darkens every mip level
/// again, which is how the raw page rendered systematically darker
/// than the product while geometry stayed correct. These series
/// implementations match libm closely enough that the halver
/// roundtrip is the identity within a byte.
pub fn sin_f64(x: f64) -> f64 {
    let tau = core::f64::consts::TAU;
    let mut t = x - floor_f64((x + core::f64::consts::PI) / tau) * tau;
    if t > core::f64::consts::FRAC_PI_2 {
        t = core::f64::consts::PI - t;
    } else if t < -core::f64::consts::FRAC_PI_2 {
        t = -core::f64::consts::PI - t;
    }
    let t2 = t * t;
    // Taylor through t^17: the t^9 truncation left about
    // 2e-6 of error near pi/2, enough to move bot aim
    // angles against the libm baseline by tick 40.
    t * (1.0
        - t2 / 6.0
            * (1.0
                - t2 / 20.0
                    * (1.0
                        - t2 / 42.0
                            * (1.0
                                - t2 / 72.0
                                    * (1.0
                                        - t2 / 110.0
                                            * (1.0
                                                - t2 / 156.0
                                                    * (1.0 - t2 / 210.0 * (1.0 - t2 / 272.0))))))))
}

pub fn cos_f64(x: f64) -> f64 {
    sin_f64(x + core::f64::consts::FRAC_PI_2)
}

/// atan by tan half-angle reduction to a Taylor series:
/// atan(x) = 2 atan(x / (1 + sqrt(1 + x*x))), three
/// times, then Taylor through x^11. Matches libm to
/// about 1e-12 over the reduced range.
fn atan_f64(mut x: f64) -> f64 {
    let mut scale = 1.0;
    for _ in 0..3 {
        x = x / (1.0 + sqrt_f64(1.0 + x * x));
        scale *= 2.0;
    }
    let x2 = x * x;
    let mut term = x;
    let mut sum = x;
    for (i, coeff) in [1.0 / 3.0, 1.0 / 5.0, 1.0 / 7.0, 1.0 / 9.0, 1.0 / 11.0]
        .iter()
        .enumerate()
    {
        term *= x2;
        if i % 2 == 0 {
            sum -= term * coeff;
        } else {
            sum += term * coeff;
        }
    }
    sum * scale
}

/// The trap-facts atan2 the server host takes as a
/// function pointer. Quadrant form over atan_f64 above;
/// the previous acos route carried the Abramowitz and
/// Stegun acos error (about 2e-4 rad, 0.011 degrees)
/// into bot aim, diverging raw bot angles from the
/// libm baseline by tick 40 of a seeded match.
pub fn atan2_f64(y: f64, x: f64) -> f64 {
    if x > 0.0 {
        atan_f64(y / x)
    } else if x < 0.0 {
        if y >= 0.0 {
            atan_f64(y / x) + core::f64::consts::PI
        } else {
            atan_f64(y / x) - core::f64::consts::PI
        }
    } else if y > 0.0 {
        core::f64::consts::FRAC_PI_2
    } else if y < 0.0 {
        -core::f64::consts::FRAC_PI_2
    } else {
        0.0
    }
}

pub fn tan_f64(x: f64) -> f64 {
    sin_f64(x) / cos_f64(x)
}

pub fn acos_f64(x: f64) -> f64 {
    let clamped = x.clamp(-1.0, 1.0);
    atan2_f64(sqrt_f64(1.0 - clamped * clamped), clamped)
}

pub fn sqrt_f64(x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut g = x;
    for _ in 0..24 {
        g = 0.5 * (g + x / g);
    }
    g
}

pub fn pow_f64(base: f64, exp: f64) -> f64 {
    if base <= 0.0 {
        return if exp == 0.0 { 1.0 } else { 0.0 };
    }
    if (exp - 1.0).abs() < 1e-12 {
        return base;
    }
    if (exp - 0.5).abs() < 1e-12 {
        return sqrt_f64(base);
    }
    // exp(exp * ln(base)) via range-reduced ln and Taylor exp.
    let mut y = base;
    let mut k = 0i32;
    while y >= 2.0 {
        y *= 0.5;
        k += 1;
    }
    while y < 0.5 {
        y *= 2.0;
        k -= 1;
    }
    let u = (y - 1.0) / (y + 1.0);
    let u2 = u * u;
    let mut sum = 0.0;
    let mut term = u;
    for n in 0..16 {
        sum += term / (2 * n + 1) as f64;
        term *= u2;
    }
    let ln = 2.0 * sum + f64::from(k) * core::f64::consts::LN_2;
    let p = exp * ln;
    let kf = floor_f64(p / core::f64::consts::LN_2 + 0.5);
    let r = p - kf * core::f64::consts::LN_2;
    let mut e = 1.0;
    let mut t = 1.0;
    for n in 1..20 {
        t *= r / f64::from(n);
        e += t;
    }
    let ki = kf as i32;
    if ki >= 0 {
        e * f64::from(1u64.checked_shl(ki as u32).unwrap_or(1) as u32)
    } else {
        e / f64::from(1u64.checked_shl((-ki) as u32).unwrap_or(1) as u32)
    }
}

pub fn powf_f32(base: f32, exp: f32) -> f32 {
    pow_f64(f64::from(base), f64::from(exp)) as f32
}

pub fn log2_f64(x: f64) -> f64 {
    if x <= 0.0 {
        return f64::NEG_INFINITY;
    }
    let mut y = x;
    let mut k = 0i32;
    while y >= 2.0 {
        y *= 0.5;
        k += 1;
    }
    while y < 1.0 {
        y *= 2.0;
        k -= 1;
    }
    let z = (y - 1.0) / (y + 1.0);
    let z2 = z * z;
    let ln_y = 2.0 * z * (1.0 + z2 / 3.0 + z2 * z2 / 5.0 + z2 * z2 * z2 / 7.0);
    f64::from(k) + ln_y * core::f64::consts::LOG2_E
}

#[cfg(test)]
#[derive(Default)]
pub struct MemoryHost {
    pub files: alloc::collections::BTreeMap<String, Vec<u8>>,
    pub written: alloc::collections::BTreeMap<String, Vec<u8>>,
    pub saved_jpegs: Vec<(String, i32, i32, usize)>,
    pub logs: Vec<(LogLevel, String)>,
    pub clock_ms: i32,
    pub swaps: usize,
    pub gamma_ramps: usize,
}

#[cfg(test)]
impl MemoryHost {
    pub fn add_file(&mut self, path: &str, data: Vec<u8>) {
        self.files.insert(String::from(path), data);
    }
}

#[cfg(test)]
impl Host for MemoryHost {
    fn log(&mut self, level: LogLevel, message: &str) {
        self.logs.push((level, String::from(message)));
    }

    fn milliseconds(&mut self) -> i32 {
        self.clock_ms
    }

    fn read_file(&mut self, path: &str) -> Option<Vec<u8>> {
        if let Some(bytes) = self.files.get(path) {
            return Some(bytes.clone());
        }
        let lower = path.to_ascii_lowercase();
        self.files
            .iter()
            .find(|(k, _)| k.to_ascii_lowercase() == lower)
            .map(|(_, v)| v.clone())
    }

    fn file_exists(&mut self, path: &str) -> bool {
        self.read_file(path).is_some() || self.written.contains_key(path)
    }

    fn list_files(&mut self, directory: &str, extension: &str) -> Vec<String> {
        let prefix = if directory.ends_with('/') {
            String::from(directory)
        } else {
            alloc::format!("{directory}/")
        };
        let ext_lower = extension.to_ascii_lowercase();
        self.files
            .keys()
            .filter_map(|k| {
                let rest = k.strip_prefix(&prefix)?;
                if !rest.contains('/') && rest.to_ascii_lowercase().ends_with(&ext_lower) {
                    Some(String::from(rest))
                } else {
                    None
                }
            })
            .collect()
    }

    fn write_file(&mut self, path: &str, bytes: &[u8]) {
        self.written.insert(String::from(path), bytes.to_vec());
    }

    fn play_cinematic(&mut self, _name: &str) -> i32 {
        -1
    }

    fn run_cinematic(&mut self, _handle: i32) {}
    fn upload_cinematic(&mut self, _handle: i32) {}

    fn save_jpeg(&mut self, path: &str, _quality: i32, width: i32, height: i32, rgb: &[u8]) {
        self.saved_jpegs
            .push((String::from(path), width, height, rgb.len()));
    }

    fn encode_jpeg(&mut self, _quality: i32, _width: i32, _height: i32, rgb: &[u8]) -> Vec<u8> {
        rgb.to_vec()
    }

    fn write_avi_frame(&mut self, _bytes: &[u8]) {}

    fn swap_buffers(&mut self) {
        self.swaps += 1;
    }

    fn set_gamma_ramp(&mut self, _ramp: &[u8; 256]) {
        self.gamma_ramps += 1;
    }

    fn low_physical_memory(&mut self) -> bool {
        false
    }

    fn rand_next(&mut self) -> i32 {
        self.clock_ms = self
            .clock_ms
            .wrapping_mul(1_103_515_245)
            .wrapping_add(12_345);
        (self.clock_ms >> 16) & 0x7fff
    }

    fn rand_max(&self) -> i32 {
        0x7fff
    }

    fn sin(&self, x: f64) -> f64 {
        sin_f64(x)
    }

    fn cos(&self, x: f64) -> f64 {
        cos_f64(x)
    }

    fn tan(&self, x: f64) -> f64 {
        tan_f64(x)
    }

    fn acos(&self, x: f64) -> f64 {
        acos_f64(x)
    }

    fn sqrt(&self, x: f64) -> f64 {
        sqrt_f64(x)
    }

    fn pow(&self, base: f64, exp: f64) -> f64 {
        pow_f64(base, exp)
    }

    fn powf(&self, base: f32, exp: f32) -> f32 {
        powf_f32(base, exp)
    }

    fn log2(&self, x: f64) -> f64 {
        log2_f64(x)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(actual: f64, expected: f64, tol: f64) {
        assert!(
            (actual - expected).abs() <= tol,
            "expected {expected} +- {tol}, got {actual}"
        );
    }

    #[test]
    fn pow_matches_libm_on_fractional_exponents() {
        // The mip halver raises through 2.2 and back through
        // 1.0 / 2.2 at every level. Treating the fractional part
        // as a square root gives 0.5^2.5 = 0.1768 and
        // sqrt(0.25) = 0.5 here, and darkens each mip level
        // again; these values pin the faithful answers.
        close(pow_f64(0.5, 2.2), 0.217_637_640_824_031_02, 1e-9);
        close(pow_f64(0.25, 1.0 / 2.2), 0.532_520_544_719_981_3, 1e-9);
        close(pow_f64(2.0, 0.5), core::f64::consts::SQRT_2, 1e-12);
        close(pow_f64(0.75, 1.0), 0.75, 1e-12);
        close(pow_f64(0.0, 2.2), 0.0, 0.0);
        close(pow_f64(0.0, 0.0), 1.0, 0.0);
    }

    #[test]
    fn halver_roundtrip_is_identity_within_a_byte() {
        for byte in 0..=255u32 {
            let c = f64::from(byte) / 255.0;
            let back = pow_f64(pow_f64(c, 2.2), 1.0 / 2.2) * 255.0;
            assert!(
                (back - f64::from(byte)).abs() < 1.0,
                "byte {byte} roundtrips to {back}"
            );
        }
    }

    #[test]
    fn trig_and_log_match_libm() {
        close(sin_f64(0.7), 0.644_217_687_237_691, 1e-12);
        close(sin_f64(1.5), 0.997_494_986_604_054_4, 1e-12);
        close(cos_f64(0.7), 0.764_842_187_284_488_5, 1e-12);
        close(tan_f64(0.7), 0.842_288_380_463_079_4, 1e-11);
        close(acos_f64(0.7), 0.795_398_830_184_143_6, 1e-12);
        close(sqrt_f64(2.0), core::f64::consts::SQRT_2, 1e-12);
        close(log2_f64(0.3), -1.736_965_594_166_206_3, 1e-6);
        close(log2_f64(1024.0), 10.0, 1e-9);
        close(atan2_f64(1.0, 1.0), core::f64::consts::FRAC_PI_4, 1e-12);
        close(atan2_f64(3.0, -7.0), 2.736_700_867_304_709_7, 1e-12);
        close(
            atan2_f64(-1.0, -1.0),
            -3.0 * core::f64::consts::FRAC_PI_4,
            1e-12,
        );
        close(atan2_f64(0.0, 0.0), 0.0, 0.0);
    }
}
