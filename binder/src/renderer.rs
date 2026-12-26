//! The renderer: `refexport_t` answered by `rust/render` drawing with WebGL2.
//! C (`engine/code/renderergl2/tr_rust.c`) owns the single opaque pointer
//! `*mut RendererHandle` and raises `ri.Error` after Rust returns on fault.

use core::ffi::{CStr, c_char, c_void};
use core::mem::offset_of;
use core::slice;

use alloc::boxed::Box;
use alloc::ffi::CString;
use alloc::string::String;
use alloc::vec::Vec;

use render::host::{Host, LogLevel, RenderFault};
use render::renderer::{RenderConfig, Renderer};
use render::scene3d::{SceneDef, SceneEntity, ScenePolyVert};
use render::typeface::{FONT_NAME_BYTES, GLYPHS_COUNT, SHADER_NAME_BYTES};

use crate::gl::WebGl2;
use render::gpu::CountingGpu;

pub struct RendererHandle {
    renderer: Renderer<CountingGpu<WebGl2>>,
    frames: u64,
    /// Begin-frame timestamps while the perf gate is on; drained
    /// into a `frame-times-raw` console line every 600 frames so
    /// tools/perf.py can pool exact percentiles (docs/perf.md).
    last_end_ms: Option<f64>,
    frame_dts: Vec<f32>,
}

/// Phase marks (`performance.mark`) share the `r_perfCounters`
/// gate: entry points that can emit marks copy the gate state into
/// their `CImportHost`, so with the gate off `Host::mark` is one
/// bool check and a return. No global: the guardrails ban
/// interior-mutable statics, and the gate state already lives on
/// the renderer's CountingGpu.
fn set_perf_gate(renderer: &mut Renderer<CountingGpu<WebGl2>>, on: bool) {
    if renderer.device.gpu.enabled != on {
        let msg = if on {
            c"perf-counters gate on (r_perfCounters)"
        } else {
            c"perf-counters gate off (r_perfCounters)"
        };
        unsafe { idt3_c_ref_log(0, msg.as_ptr()) };
    }
    renderer.device.gpu.set_enabled(on);
}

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
    fn idt3_c_ref_perf_mark(name: *const c_char);
    fn idt3_c_ref_now_ms() -> f64;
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
    safe fn log2(x: f64) -> f64;
}

struct CImportHost {
    perf_marks: bool,
}

impl CImportHost {
    const fn new() -> Self {
        Self { perf_marks: false }
    }

    fn for_renderer(renderer: &Renderer<CountingGpu<WebGl2>>) -> Self {
        Self {
            perf_marks: renderer.device.gpu.enabled,
        }
    }
}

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
            if !p.is_null()
                && let Ok(s) = unsafe { CStr::from_ptr(p) }.to_str()
            {
                out.push(String::from(s));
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
        // E4.5: encode in Rust beside tr_image_jpg.c, which
        // stays in the build until the deletion verdict.
        // File bytes settle through the existing write leg.
        let encoded = self.encode_jpeg(quality, width, height, rgb);
        if !encoded.is_empty() {
            self.write_file(path, &encoded);
        }
    }

    fn encode_jpeg(&mut self, quality: i32, width: i32, height: i32, rgb: &[u8]) -> Vec<u8> {
        // Renderer capture is bottom-up; formats flips.
        if width <= 0 || height <= 0 {
            return Vec::new();
        }
        formats::image::encode::encode_rgb(
            rgb,
            width as u32,
            height as u32,
            width as usize * 3,
            quality,
            formats::image::encode::RowOrder::BottomUp,
        )
        .unwrap_or_default()
    }

    fn write_avi_frame(&mut self, bytes: &[u8]) {
        unsafe { idt3_c_ref_write_avi(bytes.as_ptr(), bytes.len() as i32) }
    }

    fn swap_buffers(&mut self) {
        unsafe { idt3_c_ref_swap() }
    }

    fn mark(&mut self, name: &str) {
        if !self.perf_marks {
            return;
        }
        if let Ok(cname) = CString::new(name) {
            unsafe { idt3_c_ref_perf_mark(cname.as_ptr()) }
        }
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

    fn log2(&self, x: f64) -> f64 {
        log2(x)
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
    pub marks_on_triangle_meshes: i32,
    pub perf_counters: i32,
    pub texture_mode: [u8; 64],
}

const _: () =
    assert!(size_of::<CfgSnapshot>() == 328 && offset_of!(CfgSnapshot, texture_mode) == 264);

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
            marks_on_triangle_meshes: self.marks_on_triangle_meshes != 0,
        }
    }
}

#[repr(C)]
pub struct CRefDef {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub fov_x: f32,
    pub fov_y: f32,
    pub vieworg: [f32; 3],
    pub viewaxis: [[f32; 3]; 3],
    pub time: i32,
    pub rdflags: i32,
    pub areamask: [u8; 32],
    pub text: [[u8; 32]; 8],
}

#[repr(C)]
pub struct CRefEntity {
    pub re_type: i32,
    pub renderfx: i32,
    pub h_model: i32,
    pub lighting_origin: [f32; 3],
    pub shadow_plane: f32,
    pub axis: [[f32; 3]; 3],
    pub non_normalized_axes: i32,
    pub origin: [f32; 3],
    pub frame: i32,
    pub old_origin: [f32; 3],
    pub old_frame: i32,
    pub backlerp: f32,
    pub skin_num: i32,
    pub custom_skin: i32,
    pub custom_shader: i32,
    pub shader_rgba: [u8; 4],
    pub shader_tex_coord: [f32; 2],
    pub shader_time: f32,
    pub radius: f32,
    pub rotation: f32,
}

#[repr(C)]
pub struct CPolyVert {
    pub xyz: [f32; 3],
    pub st: [f32; 2],
    pub modulate: [u8; 4],
}

#[repr(C)]
pub struct CMarkFragment {
    pub first_point: i32,
    pub num_points: i32,
}

const _: () = assert!(
    size_of::<CRefDef>() == 368
        && offset_of!(CRefDef, text) == 112
        && size_of::<CRefEntity>() == 140
        && offset_of!(CRefEntity, shader_rgba) == 116
        && size_of::<CPolyVert>() == 24
        && size_of::<CMarkFragment>() == 8
);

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
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_OPEN);
    let snapshot = unsafe { &*cfg };
    let config = snapshot.to_config();
    let mut host = CImportHost::new();
    match Renderer::open(CountingGpu::new(WebGl2), config, &mut host) {
        Ok(mut r) => {
            set_perf_gate(&mut r, snapshot.perf_counters != 0);
            Box::into_raw(Box::new(RendererHandle {
                renderer: r,
                frames: 0,
                last_end_ms: None,
                frame_dts: Vec::new(),
            }))
        }
        Err(err) => {
            CFault::write_fault(fault, err);
            core::ptr::null_mut()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_shutdown(renderer: *mut RendererHandle) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_SHUTDOWN);
    if renderer.is_null() {
        return;
    }
    let mut boxed = unsafe { Box::from_raw(renderer) };
    boxed.renderer.shutdown();
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_sync_config(
    renderer: *mut RendererHandle,
    cfg: *const CfgSnapshot,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_SYNC_CONFIG);
    if renderer.is_null() || cfg.is_null() {
        return;
    }
    let snapshot = unsafe { &*cfg };
    let r = unsafe { &mut (*renderer).renderer };
    set_perf_gate(r, snapshot.perf_counters != 0);
    let mut host = CImportHost::new();
    r.sync_runtime_config(snapshot.to_config(), &mut host);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_overbright_bits(renderer: *const RendererHandle) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_OVERBRIGHT_BITS);
    if renderer.is_null() {
        return 0;
    }
    unsafe { (*renderer).renderer.overbright_bits() }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_register_shader(
    renderer: *mut RendererHandle,
    name: *const c_char,
    mip: i32,
    fault: *mut CFault,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_REGISTER_SHADER);
    if renderer.is_null() {
        return 0;
    }
    let r = unsafe { &mut (*renderer).renderer };
    let mut host = CImportHost::new();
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
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_REMAP_SHADER);
    if renderer.is_null() {
        return;
    }
    let r = unsafe { &mut (*renderer).renderer };
    let mut host = CImportHost::new();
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
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_REGISTER_FONT);
    if renderer.is_null() || out_font.is_null() {
        return;
    }
    let r = unsafe { &mut (*renderer).renderer };
    let mut host = CImportHost::new();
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
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_BEGIN_FRAME);
    if renderer.is_null() {
        return;
    }
    let r = unsafe { &mut (*renderer).renderer };
    let mut host = CImportHost::for_renderer(r);
    r.begin_frame(&mut host);
    // Profiling capture lives at begin-frame, not end-frame:
    // measured on the host proxy, end-frame fires at roughly half
    // the rendered-frame rate under timedemo (interval median
    // 56ms against a 27ms average frame, draws/frame 227 against
    // the in-page count of 127), so end-frame intervals and
    // per-frame counter denominators would both be wrong by ~2x.
    // Gate off: no counting, no capture, no log lines.
    let handle = unsafe { &mut *renderer };
    if !handle.renderer.device.gpu.enabled {
        // Gate toggled off: flush the partial frame-time series so
        // a measurement run captures its tail (perf.py sets
        // r_perfCounters 0 after the perf-end screenshot).
        if !handle.frame_dts.is_empty() {
            dump_perf(handle, &mut host);
        }
        handle.last_end_ms = None;
        return;
    }
    let now = unsafe { idt3_c_ref_now_ms() };
    if let Some(last) = handle.last_end_ms {
        handle.frame_dts.push((now - last) as f32);
    }
    handle.last_end_ms = Some(now);
    handle.frames += 1;
    if handle.frames % 600 == 0 {
        dump_perf(handle, &mut host);
    }
}

/// Log the gpu-counters summary and the raw frame-time series
/// since the last dump, then clear the series.
fn dump_perf(handle: &mut RendererHandle, host: &mut CImportHost) {
    let summary = handle
        .renderer
        .device
        .gpu
        .counters
        .summary(handle.frames);
    host.log(LogLevel::All, &summary);
    let mut raw = alloc::format!("frame-times-raw n={} dt=", handle.frame_dts.len());
    for (i, dt) in handle.frame_dts.iter().enumerate() {
        if i > 0 {
            raw.push(',');
        }
        raw.push_str(&alloc::format!("{dt:.2}"));
    }
    host.log(LogLevel::All, &raw);
    handle.frame_dts.clear();
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_end_frame(renderer: *mut RendererHandle) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_END_FRAME);
    if renderer.is_null() {
        return;
    }
    let r = unsafe { &mut (*renderer).renderer };
    let mut host = CImportHost::for_renderer(r);
    r.end_frame(&mut host);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_set_color(renderer: *mut RendererHandle, rgba: *const f32) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_SET_COLOR);
    if renderer.is_null() {
        return;
    }
    let r = unsafe { &mut (*renderer).renderer };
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
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_STRETCH_PIC);
    if renderer.is_null() {
        return;
    }
    let r = unsafe { &mut (*renderer).renderer };
    let mut host = CImportHost::new();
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
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_STRETCH_RAW);
    if renderer.is_null() || data.is_null() || cols <= 0 || rows <= 0 {
        return;
    }
    let r = unsafe { &mut (*renderer).renderer };
    let len = (cols as usize) * (rows as usize) * 4;
    let bytes = unsafe { slice::from_raw_parts(data, len) };
    let mut host = CImportHost::new();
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
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_UPLOAD_CINEMATIC);
    if renderer.is_null() || data.is_null() || cols <= 0 || rows <= 0 {
        return;
    }
    let r = unsafe { &mut (*renderer).renderer };
    let len = (cols as usize) * (rows as usize) * 4;
    let bytes = unsafe { slice::from_raw_parts(data, len) };
    let mut host = CImportHost::new();
    r.upload_cinematic(cols, rows, bytes, client, dirty != 0, &mut host);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_queue_screenshot(
    renderer: *mut RendererHandle,
    arg: *const c_char,
    jpeg: i32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_QUEUE_SCREENSHOT);
    if renderer.is_null() {
        return;
    }
    let r = unsafe { &mut (*renderer).renderer };
    let arg_str = unsafe { cstr_str(arg) };
    let opt = (!arg_str.is_empty()).then_some(arg_str);
    let mut host = CImportHost::new();
    r.queue_screenshot(opt, jpeg != 0, &mut host);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_take_video_frame(
    renderer: *mut RendererHandle,
    width: i32,
    height: i32,
    motion_jpeg: i32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_TAKE_VIDEO_FRAME);
    if renderer.is_null() {
        return;
    }
    let r = unsafe { &mut (*renderer).renderer };
    let mut host = CImportHost::new();
    r.take_video_frame(width, height, motion_jpeg != 0, &mut host);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_list_images(renderer: *const RendererHandle) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_LIST_IMAGES);
    if renderer.is_null() {
        return;
    }
    let r = unsafe { &(*renderer).renderer };
    let mut host = CImportHost::new();
    r.list_images(&mut host);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_list_shaders(renderer: *const RendererHandle, sorted: i32) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_LIST_SHADERS);
    if renderer.is_null() {
        return;
    }
    let r = unsafe { &(*renderer).renderer };
    let mut host = CImportHost::new();
    r.list_shaders(sorted != 0, &mut host);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_load_world(
    renderer: *mut RendererHandle,
    name: *const c_char,
    fault: *mut CFault,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_LOAD_WORLD);
    if renderer.is_null() {
        return;
    }
    let r = unsafe { &mut (*renderer).renderer };
    let mut host = CImportHost::new();
    if let Err(err) = r.load_world(unsafe { cstr_str(name) }, &mut host) {
        CFault::write_fault(fault, err);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_set_vis_data(
    renderer: *mut RendererHandle,
    vis: *const u8,
    len: i32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_SET_VIS_DATA);
    if renderer.is_null() {
        return;
    }
    let r = unsafe { &mut (*renderer).renderer };
    if vis.is_null() || len <= 0 {
        r.set_world_vis_data(None);
    } else {
        let bytes = unsafe { slice::from_raw_parts(vis, len as usize) };
        r.set_world_vis_data(Some(bytes));
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_end_registration(renderer: *mut RendererHandle) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_END_REGISTRATION);
    if renderer.is_null() {
        return;
    }
    unsafe { (*renderer).renderer.end_registration() };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_clear_scene(renderer: *mut RendererHandle) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_CLEAR_SCENE);
    if renderer.is_null() {
        return;
    }
    unsafe { (*renderer).renderer.clear_scene() };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_add_entity(
    renderer: *mut RendererHandle,
    ent: *const CRefEntity,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_ADD_ENTITY);
    if renderer.is_null() || ent.is_null() {
        return;
    }
    let e = unsafe { &*ent };
    let a = e.axis;
    let cross_01 = [
        a[0][1] * a[1][2] - a[0][2] * a[1][1],
        a[0][2] * a[1][0] - a[0][0] * a[1][2],
        a[0][0] * a[1][1] - a[0][1] * a[1][0],
    ];
    let det = a[2][0] * cross_01[0] + a[2][1] * cross_01[1] + a[2][2] * cross_01[2];
    let scene_ent = SceneEntity {
        re_type: e.re_type,
        renderfx: e.renderfx,
        h_model: e.h_model,
        lighting_origin: e.lighting_origin,
        shadow_plane: e.shadow_plane,
        axis: e.axis,
        non_normalized_axes: e.non_normalized_axes != 0,
        origin: e.origin,
        frame: e.frame,
        old_origin: e.old_origin,
        old_frame: e.old_frame,
        backlerp: e.backlerp,
        skin_num: e.skin_num,
        custom_skin: e.custom_skin,
        custom_shader: e.custom_shader,
        shader_rgba: e.shader_rgba,
        shader_tex_coord: e.shader_tex_coord,
        shader_time: e.shader_time,
        radius: e.radius,
        rotation: e.rotation,
        mirrored: det < 0.0,
    };
    let r = unsafe { &mut (*renderer).renderer };
    let mut host = CImportHost::new();
    r.add_ref_entity(scene_ent, &mut host);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_add_poly(
    renderer: *mut RendererHandle,
    h_shader: i32,
    num_verts: i32,
    verts: *const CPolyVert,
    num_polys: i32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_ADD_POLY);
    if renderer.is_null() || verts.is_null() || num_verts < 3 || num_polys <= 0 {
        return;
    }
    let r = unsafe { &mut (*renderer).renderer };
    let mut host = CImportHost::new();
    let nv = num_verts as usize;
    let total = nv.saturating_mul(num_polys as usize);
    let raw = unsafe { slice::from_raw_parts(verts, total) };
    let mut converted = Vec::with_capacity(nv);
    for p in 0..(num_polys as usize) {
        converted.clear();
        for v in &raw[p * nv..(p + 1) * nv] {
            converted.push(ScenePolyVert {
                xyz: v.xyz,
                st: v.st,
                modulate: v.modulate,
            });
        }
        r.add_poly(h_shader, &converted, &mut host);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_add_light(
    renderer: *mut RendererHandle,
    org: *const f32,
    intensity: f32,
    red: f32,
    green: f32,
    blue: f32,
    additive: i32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_ADD_LIGHT);
    if renderer.is_null() || org.is_null() {
        return;
    }
    let p = unsafe { slice::from_raw_parts(org, 3) };
    unsafe {
        (*renderer).renderer.add_light(
            [p[0], p[1], p[2]],
            intensity,
            [red, green, blue],
            additive != 0,
        )
    };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_light_for_point(
    renderer: *const RendererHandle,
    point: *const f32,
    ambient_out: *mut f32,
    directed_out: *mut f32,
    dir_out: *mut f32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_LIGHT_FOR_POINT);
    if renderer.is_null()
        || point.is_null()
        || ambient_out.is_null()
        || directed_out.is_null()
        || dir_out.is_null()
    {
        return 0;
    }
    let p = unsafe { slice::from_raw_parts(point, 3) };
    let Some(light) = (unsafe { (*renderer).renderer.light_for_point([p[0], p[1], p[2]]) }) else {
        return 0;
    };
    unsafe {
        slice::from_raw_parts_mut(ambient_out, 3).copy_from_slice(&light.ambient);
        slice::from_raw_parts_mut(directed_out, 3).copy_from_slice(&light.directed);
        slice::from_raw_parts_mut(dir_out, 3).copy_from_slice(&light.toward);
    }
    1
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_render_scene(
    renderer: *mut RendererHandle,
    fd: *const CRefDef,
    fault: *mut CFault,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_RENDER_SCENE);
    if renderer.is_null() || fd.is_null() {
        return;
    }
    let f = unsafe { &*fd };
    let scene = SceneDef {
        x: f.x,
        y: f.y,
        width: f.width,
        height: f.height,
        fov_x: f.fov_x,
        fov_y: f.fov_y,
        vieworg: f.vieworg,
        viewaxis: f.viewaxis,
        time: f.time,
        rdflags: f.rdflags,
        areamask: f.areamask,
        text: f.text,
    };
    let r = unsafe { &mut (*renderer).renderer };
    let mut host = CImportHost::for_renderer(r);
    if let Err(err) = r.render_scene(&scene, &mut host) {
        CFault::write_fault(fault, err);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_mark_fragments(
    renderer: *mut RendererHandle,
    num_points: i32,
    points: *const [f32; 3],
    projection: *const f32,
    max_points: i32,
    point_buffer: *mut [f32; 3],
    max_fragments: i32,
    fragment_buffer: *mut CMarkFragment,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_MARK_FRAGMENTS);
    if renderer.is_null()
        || points.is_null()
        || projection.is_null()
        || point_buffer.is_null()
        || fragment_buffer.is_null()
        || num_points <= 0
        || max_points <= 0
        || max_fragments <= 0
    {
        return 0;
    }
    let pts = unsafe { slice::from_raw_parts(points, num_points as usize) };
    let pr = unsafe { slice::from_raw_parts(projection, 3) };
    let r = unsafe { &mut (*renderer).renderer };
    let Some(output) = r.mark_fragments(
        pts,
        [pr[0], pr[1], pr[2]],
        max_points as usize,
        max_fragments as usize,
    ) else {
        return 0;
    };
    let n_pts = output.points.len().min(max_points as usize);
    let n_frags = output.fragments.len().min(max_fragments as usize);
    unsafe {
        slice::from_raw_parts_mut(point_buffer, n_pts).copy_from_slice(&output.points[..n_pts]);
        let dst = slice::from_raw_parts_mut(fragment_buffer, n_frags);
        for (slot, &(first, count)) in dst.iter_mut().zip(output.fragments.iter().take(n_frags)) {
            *slot = CMarkFragment {
                first_point: first,
                num_points: count,
            };
        }
    }
    n_frags as i32
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_entity_token(
    renderer: *mut RendererHandle,
    buf: *mut u8,
    size: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_ENTITY_TOKEN);
    if renderer.is_null() || buf.is_null() || size <= 0 {
        return 0;
    }
    let r = unsafe { &mut (*renderer).renderer };
    let dst = unsafe { slice::from_raw_parts_mut(buf, size as usize) };
    let Some(tok) = r.get_entity_token() else {
        dst[0] = 0;
        return 0;
    };
    let n = tok.len().min((size as usize) - 1);
    dst[..n].copy_from_slice(&tok[..n]);
    dst[n] = 0;
    1
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_register_model(
    renderer: *mut RendererHandle,
    name: *const c_char,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_REGISTER_MODEL);
    if renderer.is_null() {
        return 0;
    }
    let r = unsafe { &mut (*renderer).renderer };
    let mut host = CImportHost::new();
    r.register_model(unsafe { cstr_str(name) }, &mut host)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_register_skin(
    renderer: *mut RendererHandle,
    name: *const c_char,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_REGISTER_SKIN);
    if renderer.is_null() {
        return 0;
    }
    let r = unsafe { &mut (*renderer).renderer };
    let mut host = CImportHost::new();
    r.register_skin(unsafe { cstr_str(name) }, &mut host)
}

#[repr(C)]
pub struct COrientation {
    pub origin: [f32; 3],
    pub axis: [[f32; 3]; 3],
}

const _: () = assert!(size_of::<COrientation>() == 48);

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_lerp_tag(
    renderer: *const RendererHandle,
    out_tag: *mut COrientation,
    handle: i32,
    start_frame: i32,
    end_frame: i32,
    frac: f32,
    tag_name: *const c_char,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_LERP_TAG);
    if out_tag.is_null() {
        return 0;
    }
    let identity = COrientation {
        origin: [0.0; 3],
        axis: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    };
    if renderer.is_null() {
        unsafe { out_tag.write(identity) };
        return 0;
    }
    let r = unsafe { &(*renderer).renderer };
    let host = CImportHost::new();
    if let Some(placed) = r.lerp_tag(
        handle,
        start_frame,
        end_frame,
        frac,
        unsafe { cstr_str(tag_name) },
        &host,
    ) {
        unsafe {
            out_tag.write(COrientation {
                origin: placed.origin,
                axis: placed.axes,
            });
        }
        1
    } else {
        unsafe { out_tag.write(identity) };
        0
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_ref_model_bounds(
    renderer: *const RendererHandle,
    handle: i32,
    mins: *mut f32,
    maxs: *mut f32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_REF_MODEL_BOUNDS);
    if mins.is_null() || maxs.is_null() {
        return;
    }
    if renderer.is_null() {
        unsafe {
            slice::from_raw_parts_mut(mins, 3).copy_from_slice(&[0.0; 3]);
            slice::from_raw_parts_mut(maxs, 3).copy_from_slice(&[0.0; 3]);
        }
        return;
    }
    let bounds = unsafe { (*renderer).renderer.model_bounds(handle) };
    unsafe {
        slice::from_raw_parts_mut(mins, 3).copy_from_slice(&bounds[0]);
        slice::from_raw_parts_mut(maxs, 3).copy_from_slice(&bounds[1]);
    }
}
