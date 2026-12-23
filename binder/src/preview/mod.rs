//! Preview `refexport_t` bridge for the Rust WebGL2 renderer (Milestones 1–4).
//!
//! Built only under `--features rust-renderer` until the Milestone 5 cutover.
//! C (`engine/code/renderergl2/tr_rust.c`) owns the single opaque pointer
//! `*mut RendererHandle` and raises `ri.Error` after Rust returns on fault.

mod gl;

use core::ffi::{CStr, c_char, c_void};
use core::mem::offset_of;
use core::slice;

use alloc::boxed::Box;
use alloc::ffi::CString;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use render::host::{Host, LogLevel, RenderFault};
use render::renderer::{RenderConfig, Renderer};
use render::typeface::{FONT_NAME_BYTES, GLYPHS_COUNT, SHADER_NAME_BYTES};

use gl::WebGl2;

pub struct RendererHandle(Renderer<WebGl2>);

unsafe extern "C" {
    fn idt3_c_ref_log(level: i32, msg: *const c_char);
    fn idt3_c_ref_ms() -> i32;
    fn idt3_c_ref_read_file(path: *const c_char, out_buf: *mut *mut c_void) -> i32;
    fn idt3_c_ref_free_file(buf: *mut c_void);
    fn idt3_c_ref_file_exists(path: *const c_char) -> i32;
    fn idt3_c_ref_list_files(
        dir: *const c_char,
        ext: *const c_char,
        count: *mut i32,
    ) -> *mut *mut c_char;
    fn idt3_c_ref_free_file_list(list: *mut *mut c_char);
    fn idt3_c_ref_write_file(path: *const c_char, data: *const u8, size: i32);
    fn idt3_c_ref_cin_play(name: *const c_char) -> i32;
    fn idt3_c_ref_cin_run(handle: i32);
    fn idt3_c_ref_cin_upload(handle: i32);
    fn idt3_c_ref_save_jpeg(
        path: *const c_char,
        quality: i32,
        width: i32,
        height: i32,
        rgb: *const u8,
    );
    fn idt3_c_ref_encode_jpeg(
        out_buf: *mut u8,
        out_cap: usize,
        quality: i32,
        width: i32,
        height: i32,
        rgb: *const u8,
    ) -> usize;
    fn idt3_c_ref_write_avi(data: *const u8, size: i32);
    fn idt3_c_ref_swap();
    fn idt3_c_ref_set_gamma(ramp: *const u8);
    fn idt3_c_ref_low_mem() -> i32;
    fn idt3_c_ref_rand() -> i32;
    fn idt3_c_ref_rand_max() -> i32;

    safe fn sin(x: f64) -> f64;
    safe fn cos(x: f64) -> f64;
    safe fn tan(x: f64) -> f64;
    safe fn acos(x: f64) -> f64;
    safe fn sqrt(x: f64) -> f64;
    safe fn pow(base: f64, exp: f64) -> f64;
    safe fn powf(base: f32, exp: f32) -> f32;
}

struct CImportHost;

impl Host for CImportHost {
    fn log(&mut self, level: LogLevel, message: &str) {
        let code = match level {
            LogLevel::All => 0,
            LogLevel::Developer => 1,
            LogLevel::Warning => 2,
        };
        if let Ok(cstr) = CString::new(message) {
            unsafe { idt3_c_ref_log(code, cstr.as_ptr()) };
        }
    }

    fn milliseconds(&mut self) -> i32 {
        unsafe { idt3_c_ref_ms() }
    }

    fn read_file(&mut self, path: &str) -> Option<Vec<u8>> {
        let cpath = CString::new(path).ok()?;
        let mut ptr: *mut c_void = core::ptr::null_mut();
        let len = unsafe { idt3_c_ref_read_file(cpath.as_ptr(), &mut ptr) };
        if len < 0 || ptr.is_null() {
            return None;
        }
        let bytes = unsafe { slice::from_raw_parts(ptr.cast::<u8>(), len as usize) }.to_vec();
        unsafe { idt3_c_ref_free_file(ptr) };
        Some(bytes)
    }

    fn file_exists(&mut self, path: &str) -> bool {
        let Ok(cpath) = CString::new(path) else {
            return false;
        };
        unsafe { idt3_c_ref_file_exists(cpath.as_ptr()) != 0 }
    }

    fn list_files(&mut self, directory: &str, extension: &str) -> Vec<String> {
        let (Ok(cdir), Ok(cext)) = (CString::new(directory), CString::new(extension)) else {
            return Vec::new();
        };
        let mut count = 0i32;
        let list = unsafe { idt3_c_ref_list_files(cdir.as_ptr(), cext.as_ptr(), &mut count) };
        if list.is_null() || count <= 0 {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(count as usize);
        for i in 0..(count as usize) {
            let p = unsafe { *list.add(i) };
            if !p.is_null() {
                if let Ok(s) = unsafe { CStr::from_ptr(p) }.to_str() {
                    out.push(String::from(s));
                }
            }
        }
        unsafe { idt3_c_ref_free_file_list(list) };
        out
    }

    fn write_file(&mut self, path: &str, bytes: &[u8]) {
        if let Ok(cpath) = CString::new(path) {
            unsafe { idt3_c_ref_write_file(cpath.as_ptr(), bytes.as_ptr(), bytes.len() as i32) };
        }
    }

    fn play_cinematic(&mut self, name: &str) -> i32 {
        let Ok(cname) = CString::new(name) else {
            return -1;
        };
        unsafe { idt3_c_ref_cin_play(cname.as_ptr()) }
    }

    fn run_cinematic(&mut self, handle: i32) {
        unsafe { idt3_c_ref_cin_run(handle) }
    }

    fn upload_cinematic(&mut self, handle: i32) {
        unsafe { idt3_c_ref_cin_upload(handle) }
    }

    fn save_jpeg(&mut self, path: &str, quality: i32, width: i32, height: i32, rgb: &[u8]) {
        if let Ok(cpath) = CString::new(path) {
            unsafe { idt3_c_ref_save_jpeg(cpath.as_ptr(), quality, width, height, rgb.as_ptr()) };
        }
    }

    fn encode_jpeg(&mut self, quality: i32, width: i32, height: i32, rgb: &[u8]) -> Vec<u8> {
        let cap = (width.max(1) as usize) * (height.max(1) as usize) * 3;
        let mut out = vec![0u8; cap];
        let written = unsafe {
            idt3_c_ref_encode_jpeg(out.as_mut_ptr(), cap, quality, width, height, rgb.as_ptr())
        };
        out.truncate(written.min(cap));
        out
    }

    fn write_avi_frame(&mut self, bytes: &[u8]) {
        unsafe { idt3_c_ref_write_avi(bytes.as_ptr(), bytes.len() as i32) }
    }

    fn swap_buffers(&mut self) {
        unsafe { idt3_c_ref_swap() }
    }

    fn set_gamma_ramp(&mut self, ramp: &[u8; 256]) {
        unsafe { idt3_c_ref_set_gamma(ramp.as_ptr()) }
    }

    fn low_physical_memory(&mut self) -> bool {
        unsafe { idt3_c_ref_low_mem() != 0 }
    }

    fn rand_next(&mut self) -> i32 {
        unsafe { idt3_c_ref_rand() }
    }

    fn rand_max(&self) -> i32 {
        unsafe { idt3_c_ref_rand_max() }
    }

    fn sin(&self, x: f64) -> f64 {
        sin(x)
    }

    fn cos(&self, x: f64) -> f64 {
        cos(x)
    }

    fn tan(&self, x: f64) -> f64 {
        tan(x)
    }

    fn acos(&self, x: f64) -> f64 {
        acos(x)
    }

    fn sqrt(&self, x: f64) -> f64 {
        sqrt(x)
    }

    fn pow(&self, base: f64, exp: f64) -> f64 {
        pow(base, exp)
    }

    fn powf(&self, base: f32, exp: f32) -> f32 {
        powf(base, exp)
    }
}

/// Fault returned to `tr_rust.c` so `ri.Error` runs outside Rust frames.
#[repr(C)]
pub struct CFault {
    pub has_fault: i32,
    pub fatal: i32,
    pub message: [u8; 256],
}

const _: () = assert!(size_of::<CFault>() == 264 && offset_of!(CFault, message) == 8);

impl CFault {
    fn write_fault(dst: *mut Self, fault: RenderFault) {
        if dst.is_null() {
            return;
        }
        let mut msg = [0u8; 256];
        let src = fault.message.as_bytes();
        let n = src.len().min(msg.len() - 1);
        msg[..n].copy_from_slice(&src[..n]);
        unsafe {
            dst.write(Self {
                has_fault: 1,
                fatal: i32::from(fault.fatal),
                message: msg,
            });
        }
    }
}

/// Cvar snapshot passed from `tr_rust.c`. Layout asserted on both sides.
#[repr(C)]
pub struct CfgSnapshot {
    pub vid_width: i32,
    pub vid_height: i32,
    pub device_supports_gamma: i32,
    pub overbright_bits: i32,
    pub map_overbright_bits: i32,
    pub gamma: f32,
    pub intensity: f32,
    pub picmip: i32,
    pub round_images_down: i32,
    pub color_mip_levels: i32,
    pub max_anisotropy: i32,
    pub detail_textures: i32,
    pub vertex_light: i32,
    pub ui_fullscreen: i32,
    pub normal_mapping: i32,
    pub specular_mapping: i32,
    pub deluxe_mapping: i32,
    pub merge_lightmaps: i32,
    pub sunlight_mode: i32,
    pub print_shaders: i32,
    pub gen_normal_maps: i32,
    pub clear: i32,
    pub finish: i32,
    pub offset_factor: f32,
    pub offset_units: f32,
    pub screenshot_jpeg_quality: i32,
    pub avi_motion_jpeg_quality: i32,
    pub in_game_video: i32,
    pub subdivisions: f32,
    pub lod_curve_error: f32,
    pub lod_bias: i32,
    pub lod_scale: f32,
    pub znear: f32,
    pub zproj: f32,
    pub fastsky: i32,
    pub draw_sun: i32,
    pub dynamic_light: i32,
    pub dlight_backs: i32,
    pub face_plane_cull: i32,
    pub draw_world: i32,
    pub draw_entities: i32,
    pub no_curves: i32,
    pub lightmap_only: i32,
    pub portal_only: i32,
    pub no_portals: i32,
    pub no_cull: i32,
    pub no_vis: i32,
    pub lock_pvs: i32,
    pub ambient_scale: f32,
    pub directed_scale: f32,
    pub rail_width: f32,
    pub rail_core_width: f32,
    pub rail_segment_length: f32,
    pub shadows: i32,
    pub fullbright: i32,
    pub single_shader: i32,
    pub greyscale: f32,
    pub base_normal_x: f32,
    pub base_normal_y: f32,
    pub base_parallax: f32,
    pub base_specular: f32,
    pub base_gloss: f32,
    pub pbr: i32,
    pub parallax_mapping: i32,
    pub texture_mode: [u8; 64],
}

const _: () =
    assert!(size_of::<CfgSnapshot>() == 320 && offset_of!(CfgSnapshot, texture_mode) == 256);

impl CfgSnapshot {
    fn to_config(&self) -> RenderConfig {
        let end = self
            .texture_mode
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(self.texture_mode.len());
        let mode =
            core::str::from_utf8(&self.texture_mode[..end]).unwrap_or("GL_LINEAR_MIPMAP_LINEAR");
        RenderConfig {
            vid_width: self.vid_width,
            vid_height: self.vid_height,
            device_supports_gamma: self.device_supports_gamma != 0,
            overbright_bits: self.overbright_bits,
            map_overbright_bits: self.map_overbright_bits,
            gamma: self.gamma,
            intensity: self.intensity,
            picmip: self.picmip,
            round_images_down: self.round_images_down != 0,
            color_mip_levels: self.color_mip_levels != 0,
            texture_mode: String::from(mode),
            max_anisotropy: self.max_anisotropy,
            detail_textures: self.detail_textures != 0,
            vertex_light: self.vertex_light != 0,
            ui_fullscreen: self.ui_fullscreen != 0,
            normal_mapping: self.normal_mapping != 0,
            specular_mapping: self.specular_mapping != 0,
            deluxe_mapping: self.deluxe_mapping != 0,
            merge_lightmaps: self.merge_lightmaps != 0,
            sunlight_mode: self.sunlight_mode != 0,
            print_shaders: self.print_shaders != 0,
            gen_normal_maps: self.gen_normal_maps != 0,
            clear: self.clear != 0,
            finish: self.finish != 0,
            offset_factor: self.offset_factor,
            offset_units: self.offset_units,
            screenshot_jpeg_quality: self.screenshot_jpeg_quality,
            avi_motion_jpeg_quality: self.avi_motion_jpeg_quality,
            in_game_video: self.in_game_video != 0,
            subdivisions: self.subdivisions,
            lod_curve_error: self.lod_curve_error,
            lod_bias: self.lod_bias,
            lod_scale: self.lod_scale,
            znear: self.znear,
            zproj: self.zproj,
            fastsky: self.fastsky != 0,
            draw_sun: self.draw_sun != 0,
            dynamic_light: self.dynamic_light != 0,
            dlight_backs: self.dlight_backs != 0,
            face_plane_cull: self.face_plane_cull != 0,
            draw_world: self.draw_world != 0,
            draw_entities: self.draw_entities != 0,
            no_curves: self.no_curves != 0,
            lightmap_only: self.lightmap_only,
            portal_only: self.portal_only != 0,
            no_portals: self.no_portals != 0,
            no_cull: self.no_cull != 0,
            no_vis: self.no_vis != 0,
            lock_pvs: self.lock_pvs != 0,
            ambient_scale: self.ambient_scale,
            directed_scale: self.directed_scale,
            rail_width: self.rail_width,
            rail_core_width: self.rail_core_width,
            rail_segment_length: self.rail_segment_length,
            shadows: self.shadows,
            fullbright: self.fullbright != 0,
            single_shader: self.single_shader != 0,
            greyscale: self.greyscale,
            base_normal_x: self.base_normal_x,
            base_normal_y: self.base_normal_y,
            base_parallax: self.base_parallax,
            base_specular: self.base_specular,
            base_gloss: self.base_gloss,
            pbr: self.pbr != 0,
            parallax_mapping: self.parallax_mapping != 0,
        }
    }
}

/// Binary layout matching Q3's `glyphInfo_t` and `fontInfo_t`.
#[repr(C)]
pub struct CGlyphInfo {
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

#[repr(C)]
pub struct CFontInfo {
    pub glyphs: [CGlyphInfo; GLYPHS_COUNT],
    pub glyph_scale: f32,
    pub name: [u8; FONT_NAME_BYTES],
}

const _: () = assert!(
    size_of::<CGlyphInfo>() == 80
        && size_of::<CFontInfo>() == 20_548
        && offset_of!(CFontInfo, glyph_scale) == 20_480
);

unsafe fn cstr_str<'a>(ptr: *const c_char) -> &'a str {
    if ptr.is_null() {
        return "";
    }
    unsafe { CStr::from_ptr(ptr) }.to_str().unwrap_or("")
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_open(
    cfg: *const CfgSnapshot,
    fault: *mut CFault,
) -> *mut RendererHandle {
    let config = unsafe { &*cfg }.to_config();
    let mut host = CImportHost;
    match Renderer::open(WebGl2, config, &mut host) {
        Ok(r) => Box::into_raw(Box::new(RendererHandle(r))),
        Err(err) => {
            CFault::write_fault(fault, err);
            core::ptr::null_mut()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_shutdown(renderer: *mut RendererHandle) {
    if renderer.is_null() {
        return;
    }
    let mut boxed = unsafe { Box::from_raw(renderer) };
    boxed.0.shutdown();
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_sync_config(
    renderer: *mut RendererHandle,
    cfg: *const CfgSnapshot,
) {
    if renderer.is_null() || cfg.is_null() {
        return;
    }
    let r = unsafe { &mut (*renderer).0 };
    let mut host = CImportHost;
    r.sync_runtime_config(unsafe { &*cfg }.to_config(), &mut host);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_overbright_bits(renderer: *const RendererHandle) -> i32 {
    if renderer.is_null() {
        return 0;
    }
    unsafe { (*renderer).0.overbright_bits() }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_register_shader(
    renderer: *mut RendererHandle,
    name: *const c_char,
    mip: i32,
    fault: *mut CFault,
) -> i32 {
    if renderer.is_null() {
        return 0;
    }
    let r = unsafe { &mut (*renderer).0 };
    let mut host = CImportHost;
    match r.register_shader(unsafe { cstr_str(name) }, mip != 0, &mut host) {
        Ok(h) => h,
        Err(err) => {
            CFault::write_fault(fault, err);
            0
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_remap_shader(
    renderer: *mut RendererHandle,
    old_name: *const c_char,
    new_name: *const c_char,
    time_offset: *const c_char,
    fault: *mut CFault,
) {
    if renderer.is_null() {
        return;
    }
    let r = unsafe { &mut (*renderer).0 };
    let mut host = CImportHost;
    if let Err(err) = r.remap_shader(
        unsafe { cstr_str(old_name) },
        unsafe { cstr_str(new_name) },
        unsafe { cstr_str(time_offset) },
        &mut host,
    ) {
        CFault::write_fault(fault, err);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_register_font(
    renderer: *mut RendererHandle,
    font_name: *const c_char,
    point_size: i32,
    out_font: *mut CFontInfo,
) {
    if renderer.is_null() || out_font.is_null() {
        return;
    }
    let r = unsafe { &mut (*renderer).0 };
    let mut host = CImportHost;
    if let Some(font) = r.register_font(unsafe { cstr_str(font_name) }, point_size, &mut host) {
        let dst = unsafe { &mut *out_font };
        for (dg, sg) in dst.glyphs.iter_mut().zip(font.glyphs.iter()) {
            dg.height = sg.height;
            dg.top = sg.top;
            dg.bottom = sg.bottom;
            dg.pitch = sg.pitch;
            dg.x_skip = sg.x_skip;
            dg.image_width = sg.image_width;
            dg.image_height = sg.image_height;
            dg.s = sg.s;
            dg.t = sg.t;
            dg.s2 = sg.s2;
            dg.t2 = sg.t2;
            dg.glyph = sg.glyph;
            dg.shader_name = sg.shader_name;
        }
        dst.glyph_scale = font.glyph_scale;
        dst.name = font.name;
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_begin_frame(renderer: *mut RendererHandle) {
    if renderer.is_null() {
        return;
    }
    let r = unsafe { &mut (*renderer).0 };
    let mut host = CImportHost;
    r.begin_frame(&mut host);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_end_frame(renderer: *mut RendererHandle) {
    if renderer.is_null() {
        return;
    }
    let r = unsafe { &mut (*renderer).0 };
    let mut host = CImportHost;
    r.end_frame(&mut host);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_set_color(renderer: *mut RendererHandle, rgba: *const f32) {
    if renderer.is_null() {
        return;
    }
    let r = unsafe { &mut (*renderer).0 };
    let color = if rgba.is_null() {
        None
    } else {
        let s = unsafe { slice::from_raw_parts(rgba, 4) };
        Some([s[0], s[1], s[2], s[3]])
    };
    r.set_color(color);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_stretch_pic(
    renderer: *mut RendererHandle,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    s1: f32,
    t1: f32,
    s2: f32,
    t2: f32,
    h_shader: i32,
) {
    if renderer.is_null() {
        return;
    }
    let r = unsafe { &mut (*renderer).0 };
    let mut host = CImportHost;
    r.draw_stretch_pic(x, y, w, h, s1, t1, s2, t2, h_shader, &mut host);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_stretch_raw(
    renderer: *mut RendererHandle,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    cols: i32,
    rows: i32,
    data: *const u8,
    client: i32,
    dirty: i32,
    fault: *mut CFault,
) {
    if renderer.is_null() || data.is_null() || cols <= 0 || rows <= 0 {
        return;
    }
    let r = unsafe { &mut (*renderer).0 };
    let len = (cols as usize) * (rows as usize) * 4;
    let bytes = unsafe { slice::from_raw_parts(data, len) };
    let mut host = CImportHost;
    if let Err(err) =
        r.draw_stretch_raw(x, y, w, h, cols, rows, bytes, client, dirty != 0, &mut host)
    {
        CFault::write_fault(fault, err);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_upload_cinematic(
    renderer: *mut RendererHandle,
    cols: i32,
    rows: i32,
    data: *const u8,
    client: i32,
    dirty: i32,
) {
    if renderer.is_null() || data.is_null() || cols <= 0 || rows <= 0 {
        return;
    }
    let r = unsafe { &mut (*renderer).0 };
    let len = (cols as usize) * (rows as usize) * 4;
    let bytes = unsafe { slice::from_raw_parts(data, len) };
    let mut host = CImportHost;
    r.upload_cinematic(cols, rows, bytes, client, dirty != 0, &mut host);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_queue_screenshot(
    renderer: *mut RendererHandle,
    arg: *const c_char,
    jpeg: i32,
) {
    if renderer.is_null() {
        return;
    }
    let r = unsafe { &mut (*renderer).0 };
    let arg_str = unsafe { cstr_str(arg) };
    let opt = (!arg_str.is_empty()).then_some(arg_str);
    let mut host = CImportHost;
    r.queue_screenshot(opt, jpeg != 0, &mut host);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_take_video_frame(
    renderer: *mut RendererHandle,
    width: i32,
    height: i32,
    motion_jpeg: i32,
) {
    if renderer.is_null() {
        return;
    }
    let r = unsafe { &mut (*renderer).0 };
    let mut host = CImportHost;
    r.take_video_frame(width, height, motion_jpeg != 0, &mut host);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_list_images(renderer: *const RendererHandle) {
    if renderer.is_null() {
        return;
    }
    let r = unsafe { &(*renderer).0 };
    let mut host = CImportHost;
    r.list_images(&mut host);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_list_shaders(renderer: *const RendererHandle, sorted: i32) {
    if renderer.is_null() {
        return;
    }
    let r = unsafe { &(*renderer).0 };
    let mut host = CImportHost;
    r.list_shaders(sorted != 0, &mut host);
}
