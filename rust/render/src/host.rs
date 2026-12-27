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

/// Host math for `no_std` hosts lives in `rust/math`, the one
/// deterministic implementation the engine and SDK games share.
/// Re-exported here because the renderer host contract is where
/// these names were first spelled.
pub use math::{
    acos_f64, atan2_f64, ceil_f64, cos_f64, floor_f64, log2_f64, pow_f64, powf_f32, sin_f64,
    sqrt_f64, tan_f64,
};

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
