//! Pre-baked Q3 font descriptor loading (`fonts/fontImage_<size>.dat`).

use alloc::format;
use alloc::vec::Vec;

use crate::host::{Host, LogLevel};

pub const GLYPHS_COUNT: usize = 256;
pub const FONT_CACHE_LIMIT: usize = 6;
pub const SHADER_NAME_BYTES: usize = 32;
pub const FONT_NAME_BYTES: usize = 64;

/// Binary layout size of one `glyphInfo_t` in `fontImage_*.dat`:
/// 7 `i32` + 4 `f32` + 1 `i32` + 32-byte `shaderName` = 80 bytes.
const GLYPH_DISK_BYTES: usize = 12 * 4 + SHADER_NAME_BYTES;

/// Total size of `fontInfo_t`: 256 * 80 + 4 + 64 = 20548 bytes.
pub const FONT_DISK_BYTES: usize = GLYPHS_COUNT * GLYPH_DISK_BYTES + 4 + FONT_NAME_BYTES;

/// Decoded glyph metrics matching Q3's `glyphInfo_t`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphInfo {
    pub height: i32,
    pub top: i32,
    pub bottom: i32,
    pub pitch: i32,
    pub x_skip: i32,
    pub image_width: i32,
    pub image_height: i32,
    pub s: f32,
    pub t: f32,
    pub s2: f32,
    pub t2: f32,
    pub glyph: i32,
    pub shader_name: [u8; SHADER_NAME_BYTES],
}

impl Default for GlyphInfo {
    fn default() -> Self {
        Self {
            height: 0,
            top: 0,
            bottom: 0,
            pitch: 0,
            x_skip: 0,
            image_width: 0,
            image_height: 0,
            s: 0.0,
            t: 0.0,
            s2: 0.0,
            t2: 0.0,
            glyph: 0,
            shader_name: [0; SHADER_NAME_BYTES],
        }
    }
}

/// Decoded font matching Q3's `fontInfo_t`.
#[derive(Clone, Debug, PartialEq)]
pub struct FontData {
    pub glyphs: [GlyphInfo; GLYPHS_COUNT],
    pub glyph_scale: f32,
    pub name: [u8; FONT_NAME_BYTES],
}

impl Default for FontData {
    fn default() -> Self {
        Self {
            glyphs: [GlyphInfo::default(); GLYPHS_COUNT],
            glyph_scale: 0.0,
            name: [0; FONT_NAME_BYTES],
        }
    }
}

/// Session cache of loaded fonts (matching Q3's 6-slot limit).
#[derive(Default)]
pub struct TypefaceCache {
    loaded: Vec<FontData>,
}

impl TypefaceCache {
    pub fn clear(&mut self) {
        self.loaded.clear();
    }

    pub fn register<H: Host>(
        &mut self,
        font_name: &str,
        point_size: i32,
        host: &mut H,
        mut register_shader_nomip: impl FnMut(&str, &mut H) -> i32,
    ) -> Option<FontData> {
        if font_name.is_empty() {
            host.log(LogLevel::All, "RE_RegisterFont: called with empty name\n");
            return None;
        }
        let size = if point_size <= 0 { 12 } else { point_size };
        if self.loaded.len() >= FONT_CACHE_LIMIT {
            host.log(
                LogLevel::Warning,
                "RE_RegisterFont: Too many fonts registered already.\n",
            );
            return None;
        }

        let dat_name = format!("fonts/fontImage_{size}.dat");
        for existing in &self.loaded {
            if cstr_eq_ignore_ascii_case(&existing.name, &dat_name) {
                return Some(existing.clone());
            }
        }

        let data = host.read_file(&dat_name);
        let Some(bytes) = data.filter(|b| b.len() == FONT_DISK_BYTES) else {
            host.log(
                LogLevel::Warning,
                "RE_RegisterFont: FreeType code not available\n",
            );
            return None;
        };

        let mut font = parse_font_dat(&bytes)?;
        font.name = encode_cstr(&dat_name);
        for glyph in &mut font.glyphs {
            let shader = cstr_to_str(&glyph.shader_name);
            glyph.glyph = register_shader_nomip(shader, host);
        }
        self.loaded.push(font.clone());
        Some(font)
    }
}

pub fn parse_font_dat(bytes: &[u8]) -> Option<FontData> {
    if bytes.len() != FONT_DISK_BYTES {
        return None;
    }
    let mut font = FontData::default();
    let mut off = 0usize;
    let read_i32 = |o: &mut usize| -> i32 {
        let v = i32::from_le_bytes(bytes[*o..*o + 4].try_into().unwrap());
        *o += 4;
        v
    };
    let read_f32 = |o: &mut usize| -> f32 {
        let v = f32::from_le_bytes(bytes[*o..*o + 4].try_into().unwrap());
        *o += 4;
        v
    };

    for glyph in &mut font.glyphs {
        glyph.height = read_i32(&mut off);
        glyph.top = read_i32(&mut off);
        glyph.bottom = read_i32(&mut off);
        glyph.pitch = read_i32(&mut off);
        glyph.x_skip = read_i32(&mut off);
        glyph.image_width = read_i32(&mut off);
        glyph.image_height = read_i32(&mut off);
        glyph.s = read_f32(&mut off);
        glyph.t = read_f32(&mut off);
        glyph.s2 = read_f32(&mut off);
        glyph.t2 = read_f32(&mut off);
        glyph.glyph = read_i32(&mut off);
        glyph
            .shader_name
            .copy_from_slice(&bytes[off..off + SHADER_NAME_BYTES]);
        glyph.shader_name[SHADER_NAME_BYTES - 1] = 0;
        off += SHADER_NAME_BYTES;
    }
    font.glyph_scale = read_f32(&mut off);
    font.name
        .copy_from_slice(&bytes[off..off + FONT_NAME_BYTES]);
    Some(font)
}

fn cstr_to_str(buf: &[u8]) -> &str {
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    core::str::from_utf8(&buf[..end]).unwrap_or("")
}

fn cstr_eq_ignore_ascii_case(buf: &[u8], other: &str) -> bool {
    cstr_to_str(buf).eq_ignore_ascii_case(other)
}

fn encode_cstr(text: &str) -> [u8; FONT_NAME_BYTES] {
    let mut dst = [0u8; FONT_NAME_BYTES];
    let n = text.len().min(FONT_NAME_BYTES - 1);
    dst[..n].copy_from_slice(&text.as_bytes()[..n]);
    dst
}
