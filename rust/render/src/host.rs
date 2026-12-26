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
        // Simple range-reduced Taylor series for unit tests (no std in no_std lib).
        let tau = core::f64::consts::TAU;
        let mut t = x - floor_f64((x + core::f64::consts::PI) / tau) * tau;
        if t > core::f64::consts::FRAC_PI_2 {
            t = core::f64::consts::PI - t;
        } else if t < -core::f64::consts::FRAC_PI_2 {
            t = -core::f64::consts::PI - t;
        }
        let t2 = t * t;
        t * (1.0 - t2 / 6.0 * (1.0 - t2 / 20.0 * (1.0 - t2 / 42.0 * (1.0 - t2 / 72.0))))
    }

    fn cos(&self, x: f64) -> f64 {
        self.sin(x + core::f64::consts::FRAC_PI_2)
    }

    fn tan(&self, x: f64) -> f64 {
        self.sin(x) / self.cos(x)
    }

    fn acos(&self, x: f64) -> f64 {
        let clamped = x.clamp(-1.0, 1.0);
        // Abramowitz & Stegun approximation adequate for unit tests.
        let neg = clamped < 0.0;
        let a = clamped.abs();
        let mut r = -0.0187293;
        r = r * a + 0.0742610;
        r = r * a - 0.2121144;
        r = r * a + core::f64::consts::FRAC_PI_2;
        r *= self.sqrt(1.0 - a);
        if neg { core::f64::consts::PI - r } else { r }
    }

    fn sqrt(&self, x: f64) -> f64 {
        if x <= 0.0 {
            return 0.0;
        }
        let mut g = x;
        for _ in 0..24 {
            g = 0.5 * (g + x / g);
        }
        g
    }

    fn pow(&self, base: f64, exp: f64) -> f64 {
        if base <= 0.0 {
            return if exp == 0.0 { 1.0 } else { 0.0 };
        }
        if (exp - 1.0).abs() < 1e-12 {
            return base;
        }
        if (exp - 0.5).abs() < 1e-12 {
            return self.sqrt(base);
        }
        // exp(exp * ln(base)) via Newton-reduced ln and Taylor exp.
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

    fn powf(&self, base: f32, exp: f32) -> f32 {
        self.pow(f64::from(base), f64::from(exp)) as f32
    }

    fn log2(&self, x: f64) -> f64 {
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
}
