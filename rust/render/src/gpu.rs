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
