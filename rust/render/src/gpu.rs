//! Typed WebGL2 graphics interface and an in-memory mock for native tests.
//!
//! `rust/render` never touches raw GL pointers or `extern "C"`; it speaks to
//! whatever implements [`Gpu`]. In Wasm that is direct WebGL2 calls in the
//! binder/host; in `cargo test` it is [`MockGpu`].

#[cfg(test)]
use alloc::string::String;
#[cfg(test)]
use alloc::vec;
#[cfg(test)]
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct BufferHandle(pub u32);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TextureHandle(pub u32);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ProgramHandle(pub u32);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ShaderHandle(pub u32);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct VaoHandle(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct UniformLoc(pub i32);

impl UniformLoc {
    pub const NONE: Self = Self(-1);

    pub const fn is_valid(self) -> bool {
        self.0 >= 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BufferKind {
    Array,
    ElementArray,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BufferUsage {
    StaticDraw,
    DynamicDraw,
    StreamDraw,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawMode {
    Triangles,
    Lines,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexKind {
    U16,
    U32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TexTarget {
    Texture2D,
    CubeMap,
    CubeFace(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TexFilter {
    Nearest,
    Linear,
    NearestMipmapNearest,
    LinearMipmapNearest,
    NearestMipmapLinear,
    LinearMipmapLinear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TexWrap {
    Repeat,
    ClampToEdge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    Rgba8,
    Rgb8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DepthFunc {
    #[default]
    LessOrEqual,
    Equal,
    Greater,
    Always,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CullSide {
    Front,
    Back,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlendFactor {
    Zero,
    One,
    SrcColor,
    OneMinusSrcColor,
    DstColor,
    OneMinusDstColor,
    SrcAlpha,
    OneMinusSrcAlpha,
    DstAlpha,
    OneMinusDstAlpha,
    SrcAlphaSaturate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttribType {
    Float,
    UnsignedByte,
    Short,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShaderStage {
    Vertex,
    Fragment,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClearMask {
    pub color: bool,
    pub depth: bool,
    pub stencil: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuLimits {
    pub max_texture_size: u32,
    pub max_texture_units: u32,
    pub max_vertex_attribs: u32,
}

impl Default for GpuLimits {
    fn default() -> Self {
        Self {
            max_texture_size: 4096,
            max_texture_units: 16,
            max_vertex_attribs: 16,
        }
    }
}

/// WebGL2 / OpenGL ES 3.0 backend operations used by the renderer.
#[allow(clippy::too_many_arguments)]
pub trait Gpu {
    fn limits(&mut self) -> GpuLimits;
    fn get_error(&mut self) -> u32;
    fn finish(&mut self);

    fn viewport(&mut self, x: i32, y: i32, width: i32, height: i32);
    fn scissor(&mut self, x: i32, y: i32, width: i32, height: i32);
    fn set_scissor_test(&mut self, enabled: bool);
    fn clear_color(&mut self, r: f32, g: f32, b: f32, a: f32);
    fn clear_depth(&mut self, depth: f32);
    fn clear(&mut self, mask: ClearMask);

    fn set_depth_test(&mut self, enabled: bool);
    fn set_depth_mask(&mut self, write: bool);
    fn set_depth_func(&mut self, func: DepthFunc);
    fn set_depth_range(&mut self, near: f32, far: f32);

    fn set_cull_face(&mut self, enabled: bool);
    fn cull_side(&mut self, side: CullSide);

    fn set_blend(&mut self, enabled: bool);
    fn blend_func(&mut self, src: BlendFactor, dst: BlendFactor);

    fn set_polygon_offset_fill(&mut self, enabled: bool);
    fn polygon_offset(&mut self, factor: f32, units: f32);

    fn color_mask(&mut self, r: bool, g: bool, b: bool, a: bool);

    fn create_shader(&mut self, stage: ShaderStage, source: &str) -> Option<ShaderHandle>;
    fn delete_shader(&mut self, shader: ShaderHandle);
    fn create_program(&mut self) -> ProgramHandle;
    fn attach_shader(&mut self, program: ProgramHandle, shader: ShaderHandle);
    fn detach_shader(&mut self, program: ProgramHandle, shader: ShaderHandle);
    fn bind_attrib_location(&mut self, program: ProgramHandle, index: u32, name: &str);
    fn link_program(&mut self, program: ProgramHandle) -> bool;
    fn delete_program(&mut self, program: ProgramHandle);
    fn use_program(&mut self, program: ProgramHandle);
    fn uniform_location(&mut self, program: ProgramHandle, name: &str) -> UniformLoc;
    fn uniform_1i(&mut self, loc: UniformLoc, v: i32);
    fn uniform_1f(&mut self, loc: UniformLoc, v: f32);
    fn uniform_2f(&mut self, loc: UniformLoc, v: [f32; 2]);
    fn uniform_3f(&mut self, loc: UniformLoc, v: [f32; 3]);
    fn uniform_4f(&mut self, loc: UniformLoc, v: [f32; 4]);
    fn uniform_1fv(&mut self, loc: UniformLoc, values: &[f32]);
    fn uniform_mat4(&mut self, loc: UniformLoc, matrix: &[f32; 16]);

    fn create_buffer(&mut self) -> BufferHandle;
    fn delete_buffer(&mut self, buffer: BufferHandle);
    fn bind_buffer(&mut self, kind: BufferKind, buffer: BufferHandle);
    fn buffer_data(&mut self, kind: BufferKind, bytes: &[u8], usage: BufferUsage);
    fn buffer_sub_data(&mut self, kind: BufferKind, offset: usize, bytes: &[u8]);
    fn buffer_alloc(&mut self, kind: BufferKind, size: usize, usage: BufferUsage);

    fn create_vao(&mut self) -> VaoHandle;
    fn delete_vao(&mut self, vao: VaoHandle);
    fn bind_vao(&mut self, vao: VaoHandle);
    fn enable_vertex_attrib(&mut self, index: u32);
    fn disable_vertex_attrib(&mut self, index: u32);
    fn vertex_attrib_pointer(
        &mut self,
        index: u32,
        components: i32,
        kind: AttribType,
        normalized: bool,
        stride: i32,
        offset: usize,
    );

    fn create_texture(&mut self) -> TextureHandle;
    fn delete_texture(&mut self, texture: TextureHandle);
    fn active_texture(&mut self, unit: u32);
    fn bind_texture(&mut self, target: TexTarget, texture: TextureHandle);
    fn tex_image_2d(
        &mut self,
        target: TexTarget,
        level: i32,
        format: PixelFormat,
        width: i32,
        height: i32,
        pixels: Option<&[u8]>,
    );
    fn tex_sub_image_2d(
        &mut self,
        target: TexTarget,
        level: i32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        format: PixelFormat,
        pixels: &[u8],
    );
    fn tex_filters(&mut self, target: TexTarget, min: TexFilter, mag: TexFilter);
    fn tex_wrap(&mut self, target: TexTarget, wrap_s: TexWrap, wrap_t: TexWrap);
    fn tex_anisotropy(&mut self, target: TexTarget, level: f32);
    fn pixel_pack_alignment(&mut self, align: i32);
    fn pixel_unpack_alignment(&mut self, align: i32);

    fn draw_elements(
        &mut self,
        mode: DrawMode,
        count: i32,
        index_kind: IndexKind,
        byte_offset: usize,
    );
    fn read_pixels_rgba(&mut self, x: i32, y: i32, width: i32, height: i32) -> alloc::vec::Vec<u8>;
}

/// Per-frame GPU call counters for renderer profiling.
///
/// Counting is gated by [`CountingGpu::enabled`], which the binder
/// drives from the `r_perfCounters` cvar (default off in the product
/// build; measurement runs opt in explicitly, docs/perf.md). When
/// disabled every call forwards without touching the counters, so
/// the only cost is one predictable branch per call.
/// `state_changes` counts every state-setting call (depth, cull,
/// blend, viewport, scissor, masks, polygon offset, attrib enables,
/// tex params, pixel store); the named fields break out the ones
/// that usually dominate. See docs/perf.md.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuCounters {
    pub draw_calls: u64,
    pub draw_indices: u64,
    pub state_changes: u64,
    pub program_switches: u64,
    pub uniform_sets: u64,
    pub texture_binds: u64,
    pub active_texture_changes: u64,
    pub buffer_binds: u64,
    pub buffer_uploads: u64,
    pub buffer_upload_bytes: u64,
    pub tex_uploads: u64,
    pub tex_upload_bytes: u64,
    pub vao_binds: u64,
    pub clears: u64,
}

impl GpuCounters {
    pub fn summary(&self, frames: u64) -> alloc::string::String {
        let f = frames.max(1) as f64;
        alloc::format!(
            "gpu-counters frames={} draws/frame={:.1} indices/frame={:.0} state/frame={:.1} program/frame={:.1} uniforms/frame={:.1} texbind/frame={:.1} bufbind/frame={:.1} bufup/frame={:.1} bufbytes/frame={:.0} texup/frame={:.2} texbytes/frame={:.0} vao/frame={:.1} clears/frame={:.1}",
            frames,
            self.draw_calls as f64 / f,
            self.draw_indices as f64 / f,
            self.state_changes as f64 / f,
            self.program_switches as f64 / f,
            self.uniform_sets as f64 / f,
            self.texture_binds as f64 / f,
            self.buffer_binds as f64 / f,
            self.buffer_uploads as f64 / f,
            self.buffer_upload_bytes as f64 / f,
            self.tex_uploads as f64 / f,
            self.tex_upload_bytes as f64 / f,
            self.vao_binds as f64 / f,
            self.clears as f64 / f,
        )
    }
}

/// [`Gpu`] wrapper that counts calls and forwards everything.
pub struct CountingGpu<G: Gpu> {
    pub inner: G,
    pub counters: GpuCounters,
    pub enabled: bool,
    last_program: ProgramHandle,
    last_active_unit: u32,
}

impl<G: Gpu> CountingGpu<G> {
    pub fn new(inner: G) -> Self {
        Self {
            inner,
            counters: GpuCounters::default(),
            enabled: false,
            last_program: ProgramHandle(0),
            last_active_unit: u32::MAX,
        }
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }
}

impl<G: Gpu> Gpu for CountingGpu<G> {
    fn limits(&mut self) -> GpuLimits {
        self.inner.limits()
    }
    fn get_error(&mut self) -> u32 {
        self.inner.get_error()
    }
    fn finish(&mut self) {
        self.inner.finish()
    }
    fn viewport(&mut self, x: i32, y: i32, w: i32, h: i32) {
        if self.enabled {
            self.counters.state_changes += 1;
        }
        self.inner.viewport(x, y, w, h)
    }
    fn scissor(&mut self, x: i32, y: i32, w: i32, h: i32) {
        if self.enabled {
            self.counters.state_changes += 1;
        }
        self.inner.scissor(x, y, w, h)
    }
    fn set_scissor_test(&mut self, e: bool) {
        if self.enabled {
            self.counters.state_changes += 1;
        }
        self.inner.set_scissor_test(e)
    }
    fn clear_color(&mut self, r: f32, g: f32, b: f32, a: f32) {
        if self.enabled {
            self.counters.state_changes += 1;
        }
        self.inner.clear_color(r, g, b, a)
    }
    fn clear_depth(&mut self, d: f32) {
        if self.enabled {
            self.counters.state_changes += 1;
        }
        self.inner.clear_depth(d)
    }
    fn clear(&mut self, m: ClearMask) {
        if self.enabled {
            self.counters.clears += 1;
        }
        self.inner.clear(m)
    }
    fn set_depth_test(&mut self, e: bool) {
        if self.enabled {
            self.counters.state_changes += 1;
        }
        self.inner.set_depth_test(e)
    }
    fn set_depth_mask(&mut self, w: bool) {
        if self.enabled {
            self.counters.state_changes += 1;
        }
        self.inner.set_depth_mask(w)
    }
    fn set_depth_func(&mut self, f: DepthFunc) {
        if self.enabled {
            self.counters.state_changes += 1;
        }
        self.inner.set_depth_func(f)
    }
    fn set_depth_range(&mut self, n: f32, f: f32) {
        if self.enabled {
            self.counters.state_changes += 1;
        }
        self.inner.set_depth_range(n, f)
    }
    fn set_cull_face(&mut self, e: bool) {
        if self.enabled {
            self.counters.state_changes += 1;
        }
        self.inner.set_cull_face(e)
    }
    fn cull_side(&mut self, s: CullSide) {
        if self.enabled {
            self.counters.state_changes += 1;
        }
        self.inner.cull_side(s)
    }
    fn set_blend(&mut self, e: bool) {
        if self.enabled {
            self.counters.state_changes += 1;
        }
        self.inner.set_blend(e)
    }
    fn blend_func(&mut self, s: BlendFactor, d: BlendFactor) {
        if self.enabled {
            self.counters.state_changes += 1;
        }
        self.inner.blend_func(s, d)
    }
    fn set_polygon_offset_fill(&mut self, e: bool) {
        if self.enabled {
            self.counters.state_changes += 1;
        }
        self.inner.set_polygon_offset_fill(e)
    }
    fn polygon_offset(&mut self, f: f32, u: f32) {
        if self.enabled {
            self.counters.state_changes += 1;
        }
        self.inner.polygon_offset(f, u)
    }
    fn color_mask(&mut self, r: bool, g: bool, b: bool, a: bool) {
        if self.enabled {
            self.counters.state_changes += 1;
        }
        self.inner.color_mask(r, g, b, a)
    }
    fn create_shader(&mut self, s: ShaderStage, src: &str) -> Option<ShaderHandle> {
        self.inner.create_shader(s, src)
    }
    fn delete_shader(&mut self, s: ShaderHandle) {
        self.inner.delete_shader(s)
    }
    fn create_program(&mut self) -> ProgramHandle {
        self.inner.create_program()
    }
    fn attach_shader(&mut self, p: ProgramHandle, s: ShaderHandle) {
        self.inner.attach_shader(p, s)
    }
    fn detach_shader(&mut self, p: ProgramHandle, s: ShaderHandle) {
        self.inner.detach_shader(p, s)
    }
    fn bind_attrib_location(&mut self, p: ProgramHandle, i: u32, n: &str) {
        self.inner.bind_attrib_location(p, i, n)
    }
    fn link_program(&mut self, p: ProgramHandle) -> bool {
        self.inner.link_program(p)
    }
    fn delete_program(&mut self, p: ProgramHandle) {
        self.inner.delete_program(p)
    }
    fn use_program(&mut self, p: ProgramHandle) {
        if p != self.last_program {
            if self.enabled {
                self.counters.program_switches += 1;
            }
            self.last_program = p;
        }
        self.inner.use_program(p)
    }
    fn uniform_location(&mut self, p: ProgramHandle, n: &str) -> UniformLoc {
        self.inner.uniform_location(p, n)
    }
    fn uniform_1i(&mut self, l: UniformLoc, v: i32) {
        if self.enabled {
            self.counters.uniform_sets += 1;
        }
        self.inner.uniform_1i(l, v)
    }
    fn uniform_1f(&mut self, l: UniformLoc, v: f32) {
        if self.enabled {
            self.counters.uniform_sets += 1;
        }
        self.inner.uniform_1f(l, v)
    }
    fn uniform_2f(&mut self, l: UniformLoc, v: [f32; 2]) {
        if self.enabled {
            self.counters.uniform_sets += 1;
        }
        self.inner.uniform_2f(l, v)
    }
    fn uniform_3f(&mut self, l: UniformLoc, v: [f32; 3]) {
        if self.enabled {
            self.counters.uniform_sets += 1;
        }
        self.inner.uniform_3f(l, v)
    }
    fn uniform_4f(&mut self, l: UniformLoc, v: [f32; 4]) {
        if self.enabled {
            self.counters.uniform_sets += 1;
        }
        self.inner.uniform_4f(l, v)
    }
    fn uniform_1fv(&mut self, l: UniformLoc, v: &[f32]) {
        if self.enabled {
            self.counters.uniform_sets += 1;
        }
        self.inner.uniform_1fv(l, v)
    }
    fn uniform_mat4(&mut self, l: UniformLoc, m: &[f32; 16]) {
        if self.enabled {
            self.counters.uniform_sets += 1;
        }
        self.inner.uniform_mat4(l, m)
    }
    fn create_buffer(&mut self) -> BufferHandle {
        self.inner.create_buffer()
    }
    fn delete_buffer(&mut self, b: BufferHandle) {
        self.inner.delete_buffer(b)
    }
    fn bind_buffer(&mut self, k: BufferKind, b: BufferHandle) {
        if self.enabled {
            self.counters.buffer_binds += 1;
        }
        self.inner.bind_buffer(k, b)
    }
    fn buffer_data(&mut self, k: BufferKind, bytes: &[u8], u: BufferUsage) {
        if self.enabled {
            self.counters.buffer_uploads += 1;
        }
        if self.enabled {
            self.counters.buffer_upload_bytes += bytes.len() as u64;
        }
        self.inner.buffer_data(k, bytes, u)
    }
    fn buffer_sub_data(&mut self, k: BufferKind, o: usize, bytes: &[u8]) {
        if self.enabled {
            self.counters.buffer_uploads += 1;
        }
        if self.enabled {
            self.counters.buffer_upload_bytes += bytes.len() as u64;
        }
        self.inner.buffer_sub_data(k, o, bytes)
    }
    fn buffer_alloc(&mut self, k: BufferKind, size: usize, u: BufferUsage) {
        if self.enabled {
            self.counters.buffer_uploads += 1;
        }
        if self.enabled {
            self.counters.buffer_upload_bytes += size as u64;
        }
        self.inner.buffer_alloc(k, size, u)
    }
    fn create_vao(&mut self) -> VaoHandle {
        self.inner.create_vao()
    }
    fn delete_vao(&mut self, v: VaoHandle) {
        self.inner.delete_vao(v)
    }
    fn bind_vao(&mut self, v: VaoHandle) {
        if self.enabled {
            self.counters.vao_binds += 1;
        }
        self.inner.bind_vao(v)
    }
    fn enable_vertex_attrib(&mut self, i: u32) {
        if self.enabled {
            self.counters.state_changes += 1;
        }
        self.inner.enable_vertex_attrib(i)
    }
    fn disable_vertex_attrib(&mut self, i: u32) {
        if self.enabled {
            self.counters.state_changes += 1;
        }
        self.inner.disable_vertex_attrib(i)
    }
    fn vertex_attrib_pointer(&mut self, i: u32, c: i32, k: AttribType, n: bool, s: i32, o: usize) {
        if self.enabled {
            self.counters.state_changes += 1;
        }
        self.inner.vertex_attrib_pointer(i, c, k, n, s, o)
    }
    fn create_texture(&mut self) -> TextureHandle {
        self.inner.create_texture()
    }
    fn delete_texture(&mut self, t: TextureHandle) {
        self.inner.delete_texture(t)
    }
    fn active_texture(&mut self, unit: u32) {
        if unit != self.last_active_unit {
            if self.enabled {
                self.counters.active_texture_changes += 1;
            }
            self.last_active_unit = unit;
        }
        self.inner.active_texture(unit)
    }
    fn bind_texture(&mut self, t: TexTarget, tex: TextureHandle) {
        if self.enabled {
            self.counters.texture_binds += 1;
        }
        self.inner.bind_texture(t, tex)
    }
    fn tex_image_2d(
        &mut self,
        t: TexTarget,
        l: i32,
        f: PixelFormat,
        w: i32,
        h: i32,
        px: Option<&[u8]>,
    ) {
        if self.enabled {
            self.counters.tex_uploads += 1;
        }
        if self.enabled {
            self.counters.tex_upload_bytes += px.map_or(0, |b| b.len()) as u64;
        }
        self.inner.tex_image_2d(t, l, f, w, h, px)
    }
    fn tex_sub_image_2d(
        &mut self,
        t: TexTarget,
        l: i32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        f: PixelFormat,
        px: &[u8],
    ) {
        if self.enabled {
            self.counters.tex_uploads += 1;
        }
        if self.enabled {
            self.counters.tex_upload_bytes += px.len() as u64;
        }
        self.inner.tex_sub_image_2d(t, l, x, y, w, h, f, px)
    }
    fn tex_filters(&mut self, t: TexTarget, min: TexFilter, mag: TexFilter) {
        if self.enabled {
            self.counters.state_changes += 1;
        }
        self.inner.tex_filters(t, min, mag)
    }
    fn tex_wrap(&mut self, t: TexTarget, s: TexWrap, t2: TexWrap) {
        if self.enabled {
            self.counters.state_changes += 1;
        }
        self.inner.tex_wrap(t, s, t2)
    }
    fn tex_anisotropy(&mut self, t: TexTarget, l: f32) {
        if self.enabled {
            self.counters.state_changes += 1;
        }
        self.inner.tex_anisotropy(t, l)
    }
    fn pixel_pack_alignment(&mut self, a: i32) {
        if self.enabled {
            self.counters.state_changes += 1;
        }
        self.inner.pixel_pack_alignment(a)
    }
    fn pixel_unpack_alignment(&mut self, a: i32) {
        if self.enabled {
            self.counters.state_changes += 1;
        }
        self.inner.pixel_unpack_alignment(a)
    }
    fn draw_elements(&mut self, m: DrawMode, count: i32, k: IndexKind, o: usize) {
        if self.enabled {
            self.counters.draw_calls += 1;
        }
        if self.enabled {
            self.counters.draw_indices += count.max(0) as u64;
        }
        self.inner.draw_elements(m, count, k, o)
    }
    fn read_pixels_rgba(&mut self, x: i32, y: i32, w: i32, h: i32) -> alloc::vec::Vec<u8> {
        self.inner.read_pixels_rgba(x, y, w, h)
    }
}

#[cfg(test)]
#[derive(Clone, Debug, PartialEq)]
pub struct DrawCall {
    pub program: ProgramHandle,
    pub mode: DrawMode,
    pub count: i32,
    pub offset: usize,
    pub bound_textures: [TextureHandle; 8],
    pub depth_test: bool,
    pub blend: bool,
}

#[cfg(test)]
pub struct MockGpu {
    pub limits: GpuLimits,
    next_id: u32,
    pub active_unit: u32,
    pub bound_textures: [TextureHandle; 8],
    pub bound_program: ProgramHandle,
    pub depth_test: bool,
    pub depth_mask: bool,
    pub blend: bool,
    pub cull_enabled: bool,
    pub viewport: [i32; 4],
    pub scissor: [i32; 4],
    pub clear_count: usize,
    pub uploaded_textures: Vec<(TextureHandle, i32, i32, i32)>,
    pub draws: Vec<DrawCall>,
    pub compiled_sources: Vec<(ShaderStage, String)>,
    pub fill_rgba: [u8; 4],
}

#[cfg(test)]
impl Default for MockGpu {
    fn default() -> Self {
        Self {
            limits: GpuLimits::default(),
            next_id: 1,
            active_unit: 0,
            bound_textures: [TextureHandle(0); 8],
            bound_program: ProgramHandle(0),
            depth_test: false,
            depth_mask: true,
            blend: false,
            cull_enabled: false,
            viewport: [0; 4],
            scissor: [0; 4],
            clear_count: 0,
            uploaded_textures: Vec::new(),
            draws: Vec::new(),
            compiled_sources: Vec::new(),
            fill_rgba: [16, 32, 48, 255],
        }
    }
}

#[cfg(test)]
impl MockGpu {
    fn alloc_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }
}

#[cfg(test)]
impl Gpu for MockGpu {
    fn limits(&mut self) -> GpuLimits {
        self.limits
    }

    fn get_error(&mut self) -> u32 {
        0
    }

    fn finish(&mut self) {}

    fn viewport(&mut self, x: i32, y: i32, width: i32, height: i32) {
        self.viewport = [x, y, width, height];
    }

    fn scissor(&mut self, x: i32, y: i32, width: i32, height: i32) {
        self.scissor = [x, y, width, height];
    }

    fn set_scissor_test(&mut self, _enabled: bool) {}
    fn clear_color(&mut self, _r: f32, _g: f32, _b: f32, _a: f32) {}
    fn clear_depth(&mut self, _depth: f32) {}

    fn clear(&mut self, _mask: ClearMask) {
        self.clear_count += 1;
    }

    fn set_depth_test(&mut self, enabled: bool) {
        self.depth_test = enabled;
    }

    fn set_depth_mask(&mut self, write: bool) {
        self.depth_mask = write;
    }

    fn set_depth_func(&mut self, _func: DepthFunc) {}
    fn set_depth_range(&mut self, _near: f32, _far: f32) {}

    fn set_cull_face(&mut self, enabled: bool) {
        self.cull_enabled = enabled;
    }

    fn cull_side(&mut self, _side: CullSide) {}

    fn set_blend(&mut self, enabled: bool) {
        self.blend = enabled;
    }

    fn blend_func(&mut self, _src: BlendFactor, _dst: BlendFactor) {}
    fn set_polygon_offset_fill(&mut self, _enabled: bool) {}
    fn polygon_offset(&mut self, _factor: f32, _units: f32) {}
    fn color_mask(&mut self, _r: bool, _g: bool, _b: bool, _a: bool) {}

    fn create_shader(&mut self, stage: ShaderStage, source: &str) -> Option<ShaderHandle> {
        self.compiled_sources.push((stage, String::from(source)));
        Some(ShaderHandle(self.alloc_id()))
    }

    fn delete_shader(&mut self, _shader: ShaderHandle) {}

    fn create_program(&mut self) -> ProgramHandle {
        ProgramHandle(self.alloc_id())
    }

    fn attach_shader(&mut self, _program: ProgramHandle, _shader: ShaderHandle) {}
    fn detach_shader(&mut self, _program: ProgramHandle, _shader: ShaderHandle) {}
    fn bind_attrib_location(&mut self, _program: ProgramHandle, _index: u32, _name: &str) {}

    fn link_program(&mut self, _program: ProgramHandle) -> bool {
        true
    }

    fn delete_program(&mut self, _program: ProgramHandle) {}

    fn use_program(&mut self, program: ProgramHandle) {
        self.bound_program = program;
    }

    fn uniform_location(&mut self, _program: ProgramHandle, name: &str) -> UniformLoc {
        let hash = name.bytes().fold(1i32, |acc, b| {
            acc.wrapping_mul(31).wrapping_add(i32::from(b))
        });
        UniformLoc(hash.abs() % 4096)
    }

    fn uniform_1i(&mut self, _loc: UniformLoc, _v: i32) {}
    fn uniform_1f(&mut self, _loc: UniformLoc, _v: f32) {}
    fn uniform_2f(&mut self, _loc: UniformLoc, _v: [f32; 2]) {}
    fn uniform_3f(&mut self, _loc: UniformLoc, _v: [f32; 3]) {}
    fn uniform_4f(&mut self, _loc: UniformLoc, _v: [f32; 4]) {}
    fn uniform_1fv(&mut self, _loc: UniformLoc, _values: &[f32]) {}
    fn uniform_mat4(&mut self, _loc: UniformLoc, _matrix: &[f32; 16]) {}

    fn create_buffer(&mut self) -> BufferHandle {
        BufferHandle(self.alloc_id())
    }

    fn delete_buffer(&mut self, _buffer: BufferHandle) {}
    fn bind_buffer(&mut self, _kind: BufferKind, _buffer: BufferHandle) {}
    fn buffer_data(&mut self, _kind: BufferKind, _bytes: &[u8], _usage: BufferUsage) {}
    fn buffer_sub_data(&mut self, _kind: BufferKind, _offset: usize, _bytes: &[u8]) {}
    fn buffer_alloc(&mut self, _kind: BufferKind, _size: usize, _usage: BufferUsage) {}

    fn create_vao(&mut self) -> VaoHandle {
        VaoHandle(self.alloc_id())
    }

    fn delete_vao(&mut self, _vao: VaoHandle) {}
    fn bind_vao(&mut self, _vao: VaoHandle) {}
    fn enable_vertex_attrib(&mut self, _index: u32) {}
    fn disable_vertex_attrib(&mut self, _index: u32) {}
    fn vertex_attrib_pointer(
        &mut self,
        _index: u32,
        _components: i32,
        _kind: AttribType,
        _normalized: bool,
        _stride: i32,
        _offset: usize,
    ) {
    }

    fn create_texture(&mut self) -> TextureHandle {
        TextureHandle(self.alloc_id())
    }

    fn delete_texture(&mut self, _texture: TextureHandle) {}

    fn active_texture(&mut self, unit: u32) {
        self.active_unit = unit;
    }

    fn bind_texture(&mut self, _target: TexTarget, texture: TextureHandle) {
        if (self.active_unit as usize) < self.bound_textures.len() {
            self.bound_textures[self.active_unit as usize] = texture;
        }
    }

    fn tex_image_2d(
        &mut self,
        _target: TexTarget,
        level: i32,
        _format: PixelFormat,
        width: i32,
        height: i32,
        _pixels: Option<&[u8]>,
    ) {
        let tex = self
            .bound_textures
            .get(self.active_unit as usize)
            .copied()
            .unwrap_or_default();
        self.uploaded_textures.push((tex, level, width, height));
    }

    fn tex_sub_image_2d(
        &mut self,
        _target: TexTarget,
        _level: i32,
        _x: i32,
        _y: i32,
        _width: i32,
        _height: i32,
        _format: PixelFormat,
        _pixels: &[u8],
    ) {
    }

    fn tex_filters(&mut self, _target: TexTarget, _min: TexFilter, _mag: TexFilter) {}
    fn tex_wrap(&mut self, _target: TexTarget, _wrap_s: TexWrap, _wrap_t: TexWrap) {}
    fn tex_anisotropy(&mut self, _target: TexTarget, _level: f32) {}
    fn pixel_pack_alignment(&mut self, _align: i32) {}
    fn pixel_unpack_alignment(&mut self, _align: i32) {}

    fn draw_elements(
        &mut self,
        mode: DrawMode,
        count: i32,
        _index_kind: IndexKind,
        byte_offset: usize,
    ) {
        self.draws.push(DrawCall {
            program: self.bound_program,
            mode,
            count,
            offset: byte_offset,
            bound_textures: self.bound_textures,
            depth_test: self.depth_test,
            blend: self.blend,
        });
    }

    fn read_pixels_rgba(&mut self, _x: i32, _y: i32, width: i32, height: i32) -> Vec<u8> {
        let count = (width.max(0) as usize) * (height.max(0) as usize);
        let mut pixels = vec![0u8; count * 4];
        for dst in pixels.as_chunks_mut::<4>().0 {
            *dst = self.fill_rgba;
        }
        pixels
    }
}

#[cfg(test)]
mod counting_tests {
    use super::*;

    fn exercise(g: &mut CountingGpu<MockGpu>) {
        g.viewport(0, 0, 800, 600);
        g.clear(ClearMask {
            color: true,
            depth: true,
            stencil: false,
        });
        g.use_program(ProgramHandle(7));
        g.use_program(ProgramHandle(7));
        g.uniform_1f(UniformLoc(0), 1.0);
        g.bind_buffer(BufferKind::Array, BufferHandle(3));
        g.buffer_data(BufferKind::Array, &[0u8; 64], BufferUsage::DynamicDraw);
        g.bind_vao(VaoHandle(2));
        g.active_texture(1);
        g.bind_texture(TexTarget::Texture2D, TextureHandle(9));
        g.draw_elements(DrawMode::Triangles, 36, IndexKind::U16, 0);
    }

    #[test]
    fn disabled_counters_stay_zero_but_calls_forward() {
        let mut g = CountingGpu::new(MockGpu::default());
        assert!(!g.enabled, "counters default off");
        exercise(&mut g);
        assert_eq!(g.counters, GpuCounters::default());
        // Forwarding still happened: the mock saw the draw and clear.
        assert_eq!(g.inner.draws.len(), 1);
        assert_eq!(g.inner.clear_count, 1);
        assert_eq!(g.inner.bound_program, ProgramHandle(7));
    }

    #[test]
    fn enabled_counters_count_each_category() {
        let mut g = CountingGpu::new(MockGpu::default());
        g.set_enabled(true);
        exercise(&mut g);
        let c = g.counters;
        assert_eq!(c.state_changes, 1);
        assert_eq!(c.clears, 1);
        assert_eq!(c.program_switches, 1, "same program twice is one switch");
        assert_eq!(c.uniform_sets, 1);
        assert_eq!(c.buffer_binds, 1);
        assert_eq!(c.buffer_uploads, 1);
        assert_eq!(c.buffer_upload_bytes, 64);
        assert_eq!(c.vao_binds, 1);
        assert_eq!(c.active_texture_changes, 1);
        assert_eq!(c.texture_binds, 1);
        assert_eq!(c.draw_calls, 1);
        assert_eq!(c.draw_indices, 36);
    }

    #[test]
    fn toggling_off_freezes_counters() {
        let mut g = CountingGpu::new(MockGpu::default());
        g.set_enabled(true);
        exercise(&mut g);
        let frozen = g.counters;
        g.set_enabled(false);
        exercise(&mut g);
        assert_eq!(g.counters, frozen);
        assert_eq!(g.inner.draws.len(), 2, "calls still forward while off");
    }
}
