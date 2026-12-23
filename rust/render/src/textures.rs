//! Texture registry, picture file decoding, scaling, brightness, and upload.
//!
//! Uses `formats::image` for PNG/TGA/JPEG/PCX/BMP/PVR decoding, `Brightness`
//! for gamma/intensity lift, `next_power_of_two` + `stretch` + `Halver` for
//! power-of-two sizing, `r_picmip`, and CPU mipmap generation.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use formats::image::{Format, Picture, jpeg};

use crate::brightness::{Brightness, Gamma};
use crate::gpu::{Gpu, PixelFormat, TexFilter, TexTarget, TexWrap, TextureHandle};
use crate::host::{Host, LogLevel};
use crate::material::compile::{ImageFlags, ImageKind, ImageMeta, TextureRef};
use crate::roundup::next_power_of_two;
use crate::shrink::{Content, Halver, stretch};

/// Number of scratch slots reserved for cinematics (`*scratch`).
pub const SCRATCH_SLOTS: usize = 32;

/// Number of entries in the Q3 fog lookup curve.
pub const FOG_TABLE_LEN: usize = 256;

/// Texture filtering pair derived from `r_textureMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FilterMode {
    pub min: TexFilter,
    pub mag: TexFilter,
}

impl Default for FilterMode {
    fn default() -> Self {
        Self {
            min: TexFilter::LinearMipmapLinear,
            mag: TexFilter::Linear,
        }
    }
}

impl FilterMode {
    pub fn parse(name: &str) -> Option<Self> {
        let lower = name.to_ascii_lowercase();
        let pair = match lower.as_str() {
            "gl_nearest" => (TexFilter::Nearest, TexFilter::Nearest),
            "gl_linear" => (TexFilter::Linear, TexFilter::Linear),
            "gl_nearest_mipmap_nearest" => (TexFilter::NearestMipmapNearest, TexFilter::Nearest),
            "gl_linear_mipmap_nearest" => (TexFilter::LinearMipmapNearest, TexFilter::Linear),
            "gl_nearest_mipmap_linear" => (TexFilter::NearestMipmapLinear, TexFilter::Nearest),
            "gl_linear_mipmap_linear" => (TexFilter::LinearMipmapLinear, TexFilter::Linear),
            _ => return None,
        };
        Some(Self {
            min: pair.0,
            mag: pair.1,
        })
    }
}

/// Settings that govern texture decoding and upload.
#[derive(Clone, Copy, Debug)]
pub struct UploadSettings {
    pub picmip: i32,
    pub round_down: bool,
    pub color_mip_levels: bool,
    pub gamma_mode: Gamma,
    pub filter: FilterMode,
    pub max_anisotropy: i32,
}

impl Default for UploadSettings {
    fn default() -> Self {
        Self {
            picmip: 1,
            round_down: true,
            color_mip_levels: false,
            gamma_mode: Gamma::Pictures,
            filter: FilterMode::default(),
            max_anisotropy: 0,
        }
    }
}

/// Metadata stored per uploaded texture.
#[derive(Clone, Debug)]
pub struct TextureRecord {
    pub id: u32,
    pub handle: TextureHandle,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub upload_width: u32,
    pub upload_height: u32,
    pub kind: ImageKind,
    pub flags: ImageFlags,
}

/// Built-in texture IDs allocated at renderer startup.
#[derive(Clone, Copy, Debug)]
pub struct BuiltinTextures {
    pub default: u32,
    pub white: u32,
    pub identity_light: u32,
    pub dlight: u32,
    pub fog: u32,
    pub scratch: [u32; SCRATCH_SLOTS],
}

/// Owned table of uploaded textures, built-ins, lightmaps, and deluxemaps.
pub struct TextureStore {
    records: Vec<TextureRecord>,
    by_name: BTreeMap<String, Vec<u32>>,
    pub builtins: BuiltinTextures,
    pub lightmaps: Vec<u32>,
    pub deluxemaps: Vec<u32>,
}

const IMAGE_EXTENSIONS: [&str; 7] = ["png", "tga", "jpg", "jpeg", "pcx", "bmp", "pvr"];

const MIP_TINT: [[u8; 4]; 6] = [
    [0, 0, 0, 0],
    [255, 0, 0, 128],
    [0, 255, 0, 128],
    [0, 0, 255, 128],
    [255, 0, 0, 128],
    [0, 255, 0, 128],
];

impl TextureStore {
    pub fn open(
        gpu: &mut impl Gpu,
        max_texture_size: usize,
        brightness: &Brightness,
        settings: UploadSettings,
        identity_light_byte: u8,
        fog_table: &[f32; FOG_TABLE_LEN],
        host: &mut impl Host,
    ) -> Self {
        let mut store = Self {
            records: Vec::new(),
            by_name: BTreeMap::new(),
            builtins: BuiltinTextures {
                default: 0,
                white: 0,
                identity_light: 0,
                dlight: 0,
                fog: 0,
                scratch: [0; SCRATCH_SLOTS],
            },
            lightmaps: Vec::new(),
            deluxemaps: Vec::new(),
        };

        let default_px = build_default_pixels();
        store.builtins.default = store.create_image(
            gpu,
            max_texture_size,
            "*default",
            &default_px,
            16,
            16,
            ImageKind::ColorAlpha,
            ImageFlags::MIPMAP,
            brightness,
            settings,
            host,
        );

        let white_px = vec![255u8; 8 * 8 * 4];
        store.builtins.white = store.create_image(
            gpu,
            max_texture_size,
            "*white",
            &white_px,
            8,
            8,
            ImageKind::ColorAlpha,
            ImageFlags::NONE,
            brightness,
            settings,
            host,
        );

        let mut id_px = vec![identity_light_byte; 8 * 8 * 4];
        for px in id_px.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        store.builtins.identity_light = store.create_image(
            gpu,
            max_texture_size,
            "*identityLight",
            &id_px,
            8,
            8,
            ImageKind::ColorAlpha,
            ImageFlags::NONE,
            brightness,
            settings,
            host,
        );

        let mut scratch_px = vec![identity_light_byte; 16 * 16 * 4];
        for px in scratch_px.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        for slot in 0..SCRATCH_SLOTS {
            store.builtins.scratch[slot] = store.create_image(
                gpu,
                max_texture_size,
                "*scratch",
                &scratch_px,
                16,
                16,
                ImageKind::ColorAlpha,
                ImageFlags::PICMIP.with(ImageFlags::CLAMP),
                brightness,
                settings,
                host,
            );
        }

        let dlight_px = build_dlight_pixels();
        store.builtins.dlight = store.create_image(
            gpu,
            max_texture_size,
            "*dlight",
            &dlight_px,
            16,
            16,
            ImageKind::ColorAlpha,
            ImageFlags::CLAMP,
            brightness,
            settings,
            host,
        );

        let fog_px = build_fog_pixels(fog_table);
        store.builtins.fog = store.create_image(
            gpu,
            max_texture_size,
            "*fog",
            &fog_px,
            256,
            32,
            ImageKind::ColorAlpha,
            ImageFlags::CLAMP,
            brightness,
            settings,
            host,
        );

        store
    }

    pub fn release(&mut self, gpu: &mut impl Gpu) {
        for rec in &self.records {
            if rec.handle.0 != 0 {
                gpu.delete_texture(rec.handle);
            }
        }
        self.records.clear();
        self.by_name.clear();
        self.lightmaps.clear();
        self.deluxemaps.clear();
    }

    pub fn records(&self) -> &[TextureRecord] {
        &self.records
    }

    pub fn handle_of(&self, id: u32) -> TextureHandle {
        self.records
            .get(id as usize)
            .map_or(TextureHandle(0), |r| r.handle)
    }

    pub fn resolve(&self, tex: TextureRef) -> TextureHandle {
        let id = match tex {
            TextureRef::Default => self.builtins.default,
            TextureRef::White => self.builtins.white,
            TextureRef::Dlight => self.builtins.dlight,
            TextureRef::Lightmap(page) => self
                .lightmaps
                .get(page as usize)
                .copied()
                .unwrap_or(self.builtins.white),
            TextureRef::Deluxemap(page) => self
                .deluxemaps
                .get(page as usize)
                .copied()
                .unwrap_or(self.builtins.white),
            TextureRef::Image(id) => id,
            TextureRef::Video(slot) => self
                .builtins
                .scratch
                .get(slot as usize)
                .copied()
                .unwrap_or(self.builtins.default),
        };
        self.handle_of(id)
    }

    pub fn set_filter_mode(&self, gpu: &mut impl Gpu, filter: FilterMode) {
        gpu.active_texture(0);
        for rec in &self.records {
            if rec.flags.contains(ImageFlags::MIPMAP) && !rec.flags.contains(ImageFlags::CUBEMAP) {
                gpu.bind_texture(TexTarget::Texture2D, rec.handle);
                gpu.tex_filters(TexTarget::Texture2D, filter.min, filter.mag);
            }
        }
    }

    pub fn clear_world_maps(&mut self, gpu: &mut impl Gpu) {
        for &id in self.lightmaps.iter().chain(self.deluxemaps.iter()) {
            if let Some(rec) = self.records.get_mut(id as usize)
                && rec.handle.0 != 0
            {
                gpu.delete_texture(rec.handle);
                rec.handle = TextureHandle(0);
            }
        }
        self.lightmaps.clear();
        self.deluxemaps.clear();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn find_or_load(
        &mut self,
        gpu: &mut impl Gpu,
        max_texture_size: usize,
        name: &str,
        kind: ImageKind,
        flags: ImageFlags,
        brightness: &Brightness,
        settings: UploadSettings,
        host: &mut impl Host,
    ) -> Option<ImageMeta> {
        if name.is_empty() {
            return None;
        }
        let bucket = name_bucket(name);
        if let Some(ids) = self.by_name.get(&bucket) {
            for &id in ids {
                let rec = &self.records[id as usize];
                if rec.name == name {
                    if name != "*white" && rec.flags != flags {
                        host.log(
                            LogLevel::Developer,
                            &format!(
                                "WARNING: reused image {name} with mixed flags ({} vs {})\n",
                                rec.flags.bits(),
                                flags.bits()
                            ),
                        );
                    }
                    return Some(ImageMeta {
                        id: rec.id,
                        name: rec.name.as_bytes().to_vec(),
                        flags: rec.flags,
                    });
                }
            }
        }

        let (pixels, width, height) = load_picture_rgba(name, host)?;
        let id = self.create_image(
            gpu,
            max_texture_size,
            name,
            &pixels,
            width,
            height,
            kind,
            flags,
            brightness,
            settings,
            host,
        );
        Some(ImageMeta {
            id,
            name: self.records[id as usize].name.as_bytes().to_vec(),
            flags,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn create_image(
        &mut self,
        gpu: &mut impl Gpu,
        max_texture_size: usize,
        name: &str,
        rgba: &[u8],
        width: u32,
        height: u32,
        kind: ImageKind,
        flags: ImageFlags,
        brightness: &Brightness,
        settings: UploadSettings,
        host: &mut impl Host,
    ) -> u32 {
        let handle = gpu.create_texture();
        let mipmap = flags.contains(ImageFlags::MIPMAP);
        let picmip = flags.contains(ImageFlags::PICMIP);
        let wrap = if flags.contains(ImageFlags::CLAMP) {
            TexWrap::ClampToEdge
        } else {
            TexWrap::Repeat
        };

        let halver = Halver::new(|b, e| host.powf(b, e));
        let content = match kind {
            ImageKind::Normal | ImageKind::NormalHeight => Content::Normal { alpha_first: false },
            ImageKind::ColorAlpha | ImageKind::Deluxe => Content::Colour,
        };

        let (mut data, mut w, mut h, scaled) = scale_to_power_of_two(
            rgba,
            width as usize,
            height as usize,
            picmip,
            settings.picmip,
            settings.round_down,
            max_texture_size,
            &halver,
            content,
        );

        let upload_w = w as u32;
        let upload_h = h as u32;

        if kind == ImageKind::ColorAlpha
            && !flags.contains(ImageFlags::NO_LIGHT_SCALE)
            && (scaled || mipmap)
        {
            brightness.picture(&mut data, mipmap, settings.gamma_mode);
        }

        let has_alpha = kind != ImageKind::Normal
            && (name.starts_with("*lightmap")
                || data.as_chunks::<4>().0.iter().any(|p| p[3] != 255));
        let pixel_format = if has_alpha {
            PixelFormat::Rgba8
        } else {
            PixelFormat::Rgb8
        };

        gpu.active_texture(0);
        gpu.bind_texture(TexTarget::Texture2D, handle);
        gpu.pixel_unpack_alignment(1);

        let mut level = 0i32;
        loop {
            let last = !mipmap || (w == 1 && h == 1);
            if level > 0 && settings.color_mip_levels {
                let blend = MIP_TINT[(level as usize).min(MIP_TINT.len() - 1)];
                if blend[3] != 0 {
                    let a = u32::from(blend[3]);
                    let inv = 255 - a;
                    for px in data[..w * h * 4].as_chunks_mut::<4>().0 {
                        for c in 0..3 {
                            px[c] = ((u32::from(px[c]) * inv + u32::from(blend[c]) * a) >> 8) as u8;
                        }
                    }
                }
            }
            if pixel_format == PixelFormat::Rgb8 {
                let rgb = to_rgb(&data[..w * h * 4]);
                gpu.tex_image_2d(
                    TexTarget::Texture2D,
                    level,
                    PixelFormat::Rgb8,
                    w as i32,
                    h as i32,
                    Some(&rgb),
                );
            } else {
                gpu.tex_image_2d(
                    TexTarget::Texture2D,
                    level,
                    PixelFormat::Rgba8,
                    w as i32,
                    h as i32,
                    Some(&data[..w * h * 4]),
                );
            }

            if last {
                break;
            }
            halver.halve(&mut data[..w * h * 4], w, h, content);
            w = (w >> 1).max(1);
            h = (h >> 1).max(1);
            level += 1;
        }

        gpu.tex_wrap(TexTarget::Texture2D, wrap, wrap);
        let (min_f, mag_f) = if mipmap {
            (settings.filter.min, settings.filter.mag)
        } else {
            (TexFilter::Linear, TexFilter::Linear)
        };
        gpu.tex_filters(TexTarget::Texture2D, min_f, mag_f);
        if settings.max_anisotropy > 1 {
            gpu.tex_anisotropy(
                TexTarget::Texture2D,
                if mipmap {
                    settings.max_anisotropy as f32
                } else {
                    1.0
                },
            );
        }

        let id = self.records.len() as u32;
        self.records.push(TextureRecord {
            id,
            handle,
            name: String::from(name),
            width,
            height,
            upload_width: upload_w,
            upload_height: upload_h,
            kind,
            flags,
        });
        self.by_name.entry(name_bucket(name)).or_default().push(id);
        id
    }

    pub fn create_empty_rgba(
        &mut self,
        gpu: &mut impl Gpu,
        name: &str,
        width: u32,
        height: u32,
        kind: ImageKind,
        flags: ImageFlags,
    ) -> u32 {
        let handle = gpu.create_texture();
        let wrap = if flags.contains(ImageFlags::CLAMP) {
            TexWrap::ClampToEdge
        } else {
            TexWrap::Repeat
        };
        gpu.active_texture(0);
        gpu.bind_texture(TexTarget::Texture2D, handle);
        gpu.pixel_unpack_alignment(1);
        let zeros = vec![0u8; (width as usize) * (height as usize) * 4];
        gpu.tex_image_2d(
            TexTarget::Texture2D,
            0,
            PixelFormat::Rgba8,
            width as i32,
            height as i32,
            Some(&zeros),
        );
        gpu.tex_wrap(TexTarget::Texture2D, wrap, wrap);
        gpu.tex_filters(TexTarget::Texture2D, TexFilter::Linear, TexFilter::Linear);

        let id = self.records.len() as u32;
        self.records.push(TextureRecord {
            id,
            handle,
            name: String::from(name),
            width,
            height,
            upload_width: width,
            upload_height: height,
            kind,
            flags,
        });
        self.by_name.entry(name_bucket(name)).or_default().push(id);
        id
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upload_sub_rgba(
        &mut self,
        gpu: &mut impl Gpu,
        id: u32,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) {
        let Some(rec) = self.records.get(id as usize) else {
            return;
        };
        gpu.active_texture(0);
        gpu.bind_texture(TexTarget::Texture2D, rec.handle);
        gpu.pixel_unpack_alignment(1);
        gpu.tex_sub_image_2d(
            TexTarget::Texture2D,
            0,
            x as i32,
            y as i32,
            width as i32,
            height as i32,
            PixelFormat::Rgba8,
            rgba,
        );
    }

    pub fn upload_scratch(
        &mut self,
        gpu: &mut impl Gpu,
        slot: usize,
        cols: u32,
        rows: u32,
        rgba: &[u8],
        dirty: bool,
    ) {
        let Some(&id) = self.builtins.scratch.get(slot) else {
            return;
        };
        let rec = &mut self.records[id as usize];
        let handle = rec.handle;
        let resized = rec.width != cols || rec.height != rows;
        if !resized && !dirty {
            return;
        }
        let rgb = to_rgb(rgba);

        gpu.active_texture(0);
        gpu.bind_texture(TexTarget::Texture2D, handle);
        gpu.pixel_unpack_alignment(1);
        if resized {
            rec.width = cols;
            rec.upload_width = cols;
            rec.height = rows;
            rec.upload_height = rows;
            gpu.tex_image_2d(
                TexTarget::Texture2D,
                0,
                PixelFormat::Rgb8,
                cols as i32,
                rows as i32,
                Some(&rgb),
            );
            gpu.tex_filters(TexTarget::Texture2D, TexFilter::Linear, TexFilter::Linear);
            gpu.tex_wrap(
                TexTarget::Texture2D,
                TexWrap::ClampToEdge,
                TexWrap::ClampToEdge,
            );
        } else {
            gpu.tex_sub_image_2d(
                TexTarget::Texture2D,
                0,
                0,
                0,
                cols as i32,
                rows as i32,
                PixelFormat::Rgb8,
                &rgb,
            );
        }
    }
}

pub fn build_fog_table(host: &impl Host) -> [f32; FOG_TABLE_LEN] {
    core::array::from_fn(|i| host.pow(i as f64 / (FOG_TABLE_LEN - 1) as f64, 0.5) as f32)
}

pub fn fog_factor(fog_table: &[f32; FOG_TABLE_LEN], mut s: f32, t: f32) -> f32 {
    s -= 1.0 / 512.0;
    if s < 0.0 || t < 1.0 / 32.0 {
        return 0.0;
    }
    if t < 31.0 / 32.0 {
        s *= (t - 1.0 / 32.0) / (30.0 / 32.0);
    }
    s *= 8.0;
    if s > 1.0 {
        s = 1.0;
    }
    fog_table[(s * (FOG_TABLE_LEN - 1) as f32) as usize]
}

fn name_bucket(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for b in name.bytes() {
        if b == b'.' {
            break;
        }
        let ch = if b == b'\\' {
            b'/'
        } else {
            b.to_ascii_lowercase()
        };
        out.push(ch as char);
    }
    out
}

fn split_extension(path: &str) -> (&str, Option<&str>) {
    let dot = path.rfind('.');
    let slash = path.rfind(['/', '\\']);
    match (dot, slash) {
        (Some(d), Some(s)) if s < d => (&path[..d], Some(&path[d + 1..])),
        (Some(d), None) => (&path[..d], Some(&path[d + 1..])),
        _ => (path, None),
    }
}

fn load_picture_rgba(name: &str, host: &mut impl Host) -> Option<(Vec<u8>, u32, u32)> {
    let (base, ext) = split_extension(name);
    let mut tried_ext: Option<&str> = None;

    if let Some(ext) = ext
        && !ext.is_empty()
        && !ext.eq_ignore_ascii_case("dds")
    {
        for &known in &IMAGE_EXTENSIONS {
            if ext.eq_ignore_ascii_case(known) {
                if let Some(decoded) = decode_path(name, known, host) {
                    return Some(decoded);
                }
                tried_ext = Some(known);
                break;
            }
        }
    }

    for &known in &IMAGE_EXTENSIONS {
        if tried_ext == Some(known) {
            continue;
        }
        let candidate = format!("{base}.{known}");
        if let Some(decoded) = decode_path(&candidate, known, host) {
            if tried_ext.is_some() {
                host.log(
                    LogLevel::Developer,
                    &format!("WARNING: {name} not present, using {candidate} instead\n"),
                );
            }
            return Some(decoded);
        }
    }
    None
}

fn decode_path(path: &str, ext: &str, host: &mut impl Host) -> Option<(Vec<u8>, u32, u32)> {
    let bytes = host.read_file(path)?;
    if ext == "jpg" || ext == "jpeg" {
        let started = jpeg::start(&bytes);
        let picture = started.picture.ok()?;
        let (w, h) = (picture.width(), picture.height());
        let mut rgba = vec![0u8; w as usize * h as usize * 4];
        let _finished = picture.finish(&bytes, &mut rgba);
        return Some((rgba, w, h));
    }
    let fmt = match ext {
        "png" => Format::Png,
        "tga" => Format::Tga,
        "pcx" => Format::Pcx,
        "bmp" => Format::Bmp,
        "pvr" => Format::Pvr,
        _ => return None,
    };
    let pic = Picture::open(fmt, &bytes).ok()?;
    let mut rgba = vec![0u8; pic.size()];
    pic.decode(&mut rgba).ok()?;
    Some((rgba, pic.width, pic.height))
}

#[allow(clippy::too_many_arguments)]
fn scale_to_power_of_two<P: Fn(f32, f32) -> f32>(
    src: &[u8],
    mut width: usize,
    mut height: usize,
    picmip: bool,
    picmip_level: i32,
    round_down: bool,
    max_size: usize,
    halver: &Halver<P>,
    content: Content,
) -> (Vec<u8>, usize, usize, bool) {
    let mut scaled_w = next_power_of_two(width as i32) as usize;
    let mut scaled_h = next_power_of_two(height as i32) as usize;
    if round_down {
        if scaled_w > width {
            scaled_w >>= 1;
        }
        if scaled_h > height {
            scaled_h >>= 1;
        }
    }
    scaled_w = scaled_w.max(1);
    scaled_h = scaled_h.max(1);

    let mut data = if scaled_w != width || scaled_h != height {
        let mut resampled = vec![0u8; scaled_w * scaled_h * 4];
        stretch(src, width, height, &mut resampled, scaled_w, scaled_h);
        resampled
    } else {
        src[..width * height * 4].to_vec()
    };

    width = scaled_w;
    height = scaled_h;

    if picmip && picmip_level > 0 {
        let shift = (picmip_level as u32).min(16);
        scaled_w >>= shift;
        scaled_h >>= shift;
    }
    while scaled_w > max_size || scaled_h > max_size {
        scaled_w >>= 1;
        scaled_h >>= 1;
    }
    scaled_w = scaled_w.max(1);
    scaled_h = scaled_h.max(1);

    let scaled = width != scaled_w || height != scaled_h;
    while width > scaled_w || height > scaled_h {
        halver.halve(&mut data[..width * height * 4], width, height, content);
        width = (width >> 1).max(1);
        height = (height >> 1).max(1);
    }
    data.truncate(width * height * 4);
    (data, width, height, scaled)
}

fn to_rgb(rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity((rgba.len() / 4) * 3);
    for px in rgba.as_chunks::<4>().0 {
        out.push(px[0]);
        out.push(px[1]);
        out.push(px[2]);
    }
    out
}

fn build_default_pixels() -> Vec<u8> {
    let mut data = vec![32u8; 16 * 16 * 4];
    for x in 0..16 {
        for (px, py) in [(x, 0), (0, x), (x, 15), (15, x)] {
            let off = (py * 16 + px) * 4;
            data[off..off + 4].copy_from_slice(&[255, 255, 255, 255]);
        }
    }
    data
}

fn build_dlight_pixels() -> Vec<u8> {
    let mut data = vec![0u8; 16 * 16 * 4];
    for x in 0..16 {
        for y in 0..16 {
            let dx = 7.5 - x as f32;
            let dy = 7.5 - y as f32;
            let d = dx * dx + dy * dy;
            let mut b = (4000.0 / d) as i32;
            if b > 255 {
                b = 255;
            } else if b < 75 {
                b = 0;
            }
            let off = (y * 16 + x) * 4;
            data[off] = b as u8;
            data[off + 1] = b as u8;
            data[off + 2] = b as u8;
            data[off + 3] = 255;
        }
    }
    data
}

fn build_fog_pixels(fog_table: &[f32; FOG_TABLE_LEN]) -> Vec<u8> {
    let mut data = vec![0u8; 256 * 32 * 4];
    for x in 0..256 {
        for y in 0..32 {
            let d = fog_factor(fog_table, (x as f32 + 0.5) / 256.0, (y as f32 + 0.5) / 32.0);
            let off = (y * 256 + x) * 4;
            data[off] = 255;
            data[off + 1] = 255;
            data[off + 2] = 255;
            data[off + 3] = (255.0 * d) as u8;
        }
    }
    data
}
