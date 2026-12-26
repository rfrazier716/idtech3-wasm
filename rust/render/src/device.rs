//! WebGL2 state tracker, matrix math, and dynamic geometry streaming.
//!
//! Keeps a shadow copy of GL blend, depth, cull, polygon offset, program,
//! texture-unit, per-program uniform, and stream VAO/buffer binding state
//! so redundant state changes and uploads never reach the GPU.

use alloc::vec::Vec;

use crate::gpu::{
    AttribType, BlendFactor, BufferHandle, BufferKind, BufferUsage, ClearMask, CullSide, DepthFunc,
    DrawMode, Gpu, GpuLimits, IndexKind, ProgramHandle, TexTarget, TextureHandle, UniformLoc,
    VaoHandle,
};
use crate::material::{AlphaTest, Factor, Sides};
use crate::programs::{
    ATEST_GE_80, ATEST_GT_0, ATEST_LT_80, ATEST_NONE, ATTR_COLOR, ATTR_LIGHTCOORD, ATTR_LIGHTDIR,
    ATTR_NORMAL, ATTR_POSITION, ATTR_TANGENT, ATTR_TEXCOORD, CompiledProgram, GenericKey, LitKey,
    ProgramCache,
};

/// Number of texture image units tracked in the state shadow.
const TRACKED_UNITS: usize = 8;

/// Uniform locations tracked per program in the uniform shadow. Locations
/// at or past this bound bypass the shadow and always upload; compiled
/// programs here expose well under this many active uniforms.
const TRACKED_UNIFORM_LOCS: usize = 64;

/// Last value uploaded to one uniform location, compared by bit pattern so
/// NaN payloads and signed zero behave exactly as re-uploading would.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UniformValue {
    Int(i32),
    Float(u32),
    Vec3([u32; 3]),
    Vec4([u32; 4]),
    Mat4([u32; 16]),
}

fn float_bits<const N: usize>(v: [f32; N]) -> [u32; N] {
    v.map(f32::to_bits)
}

/// Uniform shadow for one program. GL retains uniform values per program
/// across program switches, so the shadow does too; it is dropped only
/// when the programs themselves are released (shutdown), after which a
/// reused handle names a fresh program with default uniform values.
struct ProgramUniforms {
    program: ProgramHandle,
    values: [Option<UniformValue>; TRACKED_UNIFORM_LOCS],
}

/// Initial capacity of the dynamic vertex and index stream buffers.
const STREAM_VERT_CAP: usize = 4096;
const STREAM_INDEX_CAP: usize = 24_576;

/// Packed interleaved vertex uploaded to the dynamic stream VBO.
#[derive(Clone, Copy, Debug, Default)]
pub struct StreamVertex {
    pub xyz: [f32; 3],
    pub st: [f32; 2],
    pub lightmap: [f32; 2],
    pub normal: [f32; 3],
    pub tangent: [f32; 4],
    pub lightdir: [f32; 3],
    pub color: [f32; 4],
}

impl StreamVertex {
    pub const STRIDE: usize = (3 + 2 + 2 + 3 + 4 + 3 + 4) * 4;
    pub const OFF_XYZ: usize = 0;
    pub const OFF_ST: usize = 12;
    pub const OFF_LIGHTMAP: usize = 20;
    pub const OFF_NORMAL: usize = 28;
    pub const OFF_TANGENT: usize = 40;
    pub const OFF_LIGHTDIR: usize = 56;
    pub const OFF_COLOR: usize = 68;
}

/// Render pipeline state flags matching Q3 stage state semantics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PipelineState {
    pub blend: Option<(BlendFactor, BlendFactor)>,
    pub depth_test: bool,
    pub depth_write: bool,
    pub depth_func: DepthFunc,
    pub alpha_test: Option<AlphaTest>,
    pub polygon_offset: bool,
}

impl PipelineState {
    pub const OPAQUE: Self = Self {
        blend: None,
        depth_test: true,
        depth_write: true,
        depth_func: DepthFunc::LessOrEqual,
        alpha_test: None,
        polygon_offset: false,
    };

    pub const OVERLAY_2D: Self = Self {
        blend: Some((BlendFactor::SrcAlpha, BlendFactor::OneMinusSrcAlpha)),
        depth_test: false,
        depth_write: false,
        depth_func: DepthFunc::LessOrEqual,
        alpha_test: None,
        polygon_offset: false,
    };

    pub fn from_pass(
        blend: [Option<Factor>; 2],
        alpha_test: Option<AlphaTest>,
        equal_depth: bool,
        writes_depth: bool,
        depth_test: bool,
        polygon_offset: bool,
    ) -> Self {
        let blend_pair = match blend {
            [Some(src), Some(dst)] => Some((src_blend_factor(src), dst_blend_factor(dst))),
            [Some(src), None] => Some((src_blend_factor(src), BlendFactor::Zero)),
            [None, Some(dst)] => Some((BlendFactor::One, dst_blend_factor(dst))),
            [None, None] => None,
        };
        Self {
            blend: blend_pair,
            depth_test,
            depth_write: writes_depth,
            depth_func: if equal_depth {
                DepthFunc::Equal
            } else {
                DepthFunc::LessOrEqual
            },
            alpha_test,
            polygon_offset,
        }
    }

    pub fn is_color_blend(self) -> bool {
        matches!(
            self.blend,
            Some((BlendFactor::DstColor | BlendFactor::OneMinusDstColor, _))
                | Some((_, BlendFactor::SrcColor | BlendFactor::OneMinusSrcColor))
        )
    }

    pub fn alpha_test_code(self) -> i32 {
        match self.alpha_test {
            None => ATEST_NONE,
            Some(AlphaTest::AboveZero) => ATEST_GT_0,
            Some(AlphaTest::BelowHalf) => ATEST_LT_80,
            Some(AlphaTest::HalfAndUp) => ATEST_GE_80,
        }
    }
}

fn src_blend_factor(f: Factor) -> BlendFactor {
    match f {
        Factor::Zero => BlendFactor::Zero,
        Factor::One => BlendFactor::One,
        Factor::OtherColor => BlendFactor::DstColor,
        Factor::OneMinusOtherColor => BlendFactor::OneMinusDstColor,
        Factor::SourceAlpha => BlendFactor::SrcAlpha,
        Factor::OneMinusSourceAlpha => BlendFactor::OneMinusSrcAlpha,
        Factor::DestinationAlpha => BlendFactor::DstAlpha,
        Factor::OneMinusDestinationAlpha => BlendFactor::OneMinusDstAlpha,
        Factor::SourceAlphaSaturate => BlendFactor::SrcAlphaSaturate,
    }
}

fn dst_blend_factor(f: Factor) -> BlendFactor {
    match f {
        Factor::Zero => BlendFactor::Zero,
        Factor::One => BlendFactor::One,
        Factor::OtherColor => BlendFactor::SrcColor,
        Factor::OneMinusOtherColor => BlendFactor::OneMinusSrcColor,
        Factor::SourceAlpha => BlendFactor::SrcAlpha,
        Factor::OneMinusSourceAlpha => BlendFactor::OneMinusSrcAlpha,
        Factor::DestinationAlpha => BlendFactor::DstAlpha,
        Factor::OneMinusDestinationAlpha => BlendFactor::OneMinusDstAlpha,
        Factor::SourceAlphaSaturate => BlendFactor::SrcAlphaSaturate,
    }
}

/// Active face culling mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CullState {
    Front,
    Back,
    TwoSided,
}

impl CullState {
    pub fn from_sides(sides: Sides, mirrored: bool) -> Self {
        match sides {
            Sides::Both => Self::TwoSided,
            Sides::Front => {
                if mirrored {
                    Self::Back
                } else {
                    Self::Front
                }
            }
            Sides::Back => {
                if mirrored {
                    Self::Front
                } else {
                    Self::Back
                }
            }
        }
    }
}

/// Shadow of the stream bindings `Device` owns. The renderer has two
/// dynamic-stream VAOs (full and reduced vertex formats) and nothing
/// else binds VAOs or buffers, so these two values name all binding
/// state the stream path can observe: the bound VAO and the global
/// ARRAY_BUFFER binding. Each stream's ELEMENT_ARRAY_BUFFER
/// association is set once at setup inside its own VAO and never
/// changes while that VAO lives (GL keeps it per VAO, buffer realloc
/// on the same handle preserves it), so it needs no shadow. Cleared
/// on shutdown, when the handles are deleted and may be reused. No
/// context-loss restore path exists today; if one is added it must
/// clear this shadow with the other state shadows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct BindShadow {
    bound_vao: VaoHandle,
    bound_array_buffer: BufferHandle,
}

impl BindShadow {
    fn bind_vao(&mut self, gpu: &mut impl Gpu, vao: VaoHandle) {
        if self.bound_vao != vao {
            gpu.bind_vao(vao);
            self.bound_vao = vao;
        }
    }

    fn bind_array_buffer(&mut self, gpu: &mut impl Gpu, buffer: BufferHandle) {
        if self.bound_array_buffer != buffer {
            gpu.bind_buffer(BufferKind::Array, buffer);
            self.bound_array_buffer = buffer;
        }
    }

    fn clear(&mut self) {
        *self = Self::default();
    }
}

/// Vertex layout a stream uploads. `Full` carries every attribute
/// (84 bytes); `Reduced` drops tangent and light direction, which
/// only the lit program reads, for batches no lit pass draws
/// (56 bytes). Values are identical either way; only the uploaded
/// byte count changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StreamFormat {
    Full,
    Reduced,
}

impl StreamFormat {
    const fn stride(self) -> usize {
        match self {
            Self::Full => StreamVertex::STRIDE,
            Self::Reduced => (3 + 2 + 2 + 3 + 4) * 4,
        }
    }

    /// Byte offset of the color attribute in this layout.
    const fn color_offset(self) -> usize {
        match self {
            Self::Full => StreamVertex::OFF_COLOR,
            Self::Reduced => (3 + 2 + 2 + 3) * 4,
        }
    }
}

/// Dynamic vertex stream with reusable serialization scratch space.
/// Indices live in the device index cache (see `CachedIndexBuffer`);
/// this stream only remembers which cached buffer its VAO last named.
struct DynamicStream {
    format: StreamFormat,
    vao: VaoHandle,
    vbo: BufferHandle,
    bound_element: BufferHandle,
    vert_cap: usize,
    vertex_bytes: Vec<u8>,
    index_bytes: Vec<u8>,
}

/// One cached index buffer, keyed by exact index content.
///
/// Batch index lists repeat frame to frame (the same surfaces in the
/// same order), so caching the uploaded buffer by content replaces
/// the per-batch index `buffer_sub_data` with a bind on a hit. The
/// hash only picks candidates; equality is verified exactly, so a
/// collision costs a miss, never wrong geometry. Entries evict
/// round-robin past the cap. Like the other Device shadows, this
/// assumes no context-loss restore path reuses handles underneath
/// it; shutdown deletes every cached buffer.
struct CachedIndexBuffer {
    hash: u64,
    indices: Vec<u16>,
    buffer: BufferHandle,
}

/// Index-cache capacity. A frame uploads ~171 batches; two frames of
/// distinct batches fit, so steady-state batches stay resident while
/// camera movement churns a bounded set.
const INDEX_CACHE_CAP: usize = 384;

fn hash_indices(indices: &[u16]) -> u64 {
    // FNV-1a over the index words, length folded in first so prefix
    // lists do not share a bucket walk.
    let mut hash = 0xcbf2_9ce4_8422_2325u64 ^ indices.len() as u64;
    for &idx in indices {
        hash ^= u64::from(idx);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

impl DynamicStream {
    fn open(gpu: &mut impl Gpu, format: StreamFormat) -> Self {
        let vao = gpu.create_vao();
        let vbo = gpu.create_buffer();

        gpu.bind_vao(vao);
        gpu.bind_buffer(BufferKind::Array, vbo);
        gpu.buffer_alloc(
            BufferKind::Array,
            STREAM_VERT_CAP * format.stride(),
            BufferUsage::StreamDraw,
        );

        let stride = format.stride() as i32;
        gpu.enable_vertex_attrib(ATTR_POSITION);
        gpu.vertex_attrib_pointer(
            ATTR_POSITION,
            3,
            AttribType::Float,
            false,
            stride,
            StreamVertex::OFF_XYZ,
        );
        gpu.enable_vertex_attrib(ATTR_TEXCOORD);
        gpu.vertex_attrib_pointer(
            ATTR_TEXCOORD,
            2,
            AttribType::Float,
            false,
            stride,
            StreamVertex::OFF_ST,
        );
        gpu.enable_vertex_attrib(ATTR_LIGHTCOORD);
        gpu.vertex_attrib_pointer(
            ATTR_LIGHTCOORD,
            2,
            AttribType::Float,
            false,
            stride,
            StreamVertex::OFF_LIGHTMAP,
        );
        gpu.enable_vertex_attrib(ATTR_NORMAL);
        gpu.vertex_attrib_pointer(
            ATTR_NORMAL,
            3,
            AttribType::Float,
            false,
            stride,
            StreamVertex::OFF_NORMAL,
        );
        if format == StreamFormat::Full {
            gpu.enable_vertex_attrib(ATTR_TANGENT);
            gpu.vertex_attrib_pointer(
                ATTR_TANGENT,
                4,
                AttribType::Float,
                false,
                stride,
                StreamVertex::OFF_TANGENT,
            );
            gpu.enable_vertex_attrib(ATTR_LIGHTDIR);
            gpu.vertex_attrib_pointer(
                ATTR_LIGHTDIR,
                3,
                AttribType::Float,
                false,
                stride,
                StreamVertex::OFF_LIGHTDIR,
            );
        }
        gpu.enable_vertex_attrib(ATTR_COLOR);
        gpu.vertex_attrib_pointer(
            ATTR_COLOR,
            4,
            AttribType::Float,
            false,
            stride,
            format.color_offset(),
        );

        // No element association yet: the first upload binds a cached
        // index buffer into this VAO, and later uploads rebind only
        // when the batch's cached buffer changes.
        gpu.bind_vao(VaoHandle(0));

        Self {
            format,
            vao,
            vbo,
            bound_element: BufferHandle(0),
            vert_cap: STREAM_VERT_CAP,
            vertex_bytes: Vec::with_capacity(STREAM_VERT_CAP * format.stride()),
            index_bytes: Vec::with_capacity(STREAM_INDEX_CAP * 2),
        }
    }

    fn upload(
        &mut self,
        gpu: &mut impl Gpu,
        shadow: &mut BindShadow,
        index_cache: &mut Vec<CachedIndexBuffer>,
        index_cache_next: &mut usize,
        verts: &[StreamVertex],
        indices: &[u16],
    ) {
        self.vertex_bytes.clear();
        self.vertex_bytes
            .reserve(verts.len() * self.format.stride());
        for v in verts {
            for f in v.xyz {
                self.vertex_bytes.extend_from_slice(&f.to_le_bytes());
            }
            for f in v.st {
                self.vertex_bytes.extend_from_slice(&f.to_le_bytes());
            }
            for f in v.lightmap {
                self.vertex_bytes.extend_from_slice(&f.to_le_bytes());
            }
            for f in v.normal {
                self.vertex_bytes.extend_from_slice(&f.to_le_bytes());
            }
            if self.format == StreamFormat::Full {
                for f in v.tangent {
                    self.vertex_bytes.extend_from_slice(&f.to_le_bytes());
                }
                for f in v.lightdir {
                    self.vertex_bytes.extend_from_slice(&f.to_le_bytes());
                }
            }
            for f in v.color {
                self.vertex_bytes.extend_from_slice(&f.to_le_bytes());
            }
        }

        shadow.bind_vao(gpu, self.vao);
        shadow.bind_array_buffer(gpu, self.vbo);
        if verts.len() > self.vert_cap {
            self.vert_cap = verts.len().next_power_of_two();
            gpu.buffer_alloc(
                BufferKind::Array,
                self.vert_cap * self.format.stride(),
                BufferUsage::StreamDraw,
            );
        }
        gpu.buffer_sub_data(BufferKind::Array, 0, &self.vertex_bytes);

        // Index buffer by content: hit binds, miss creates and fills.
        let hash = hash_indices(indices);
        let hit = index_cache
            .iter()
            .find(|entry| entry.hash == hash && entry.indices == indices)
            .map(|entry| entry.buffer);
        let buffer = match hit {
            Some(buffer) => buffer,
            None => {
                self.index_bytes.clear();
                self.index_bytes.reserve(indices.len() * 2);
                for &idx in indices {
                    self.index_bytes.extend_from_slice(&idx.to_le_bytes());
                }
                let buffer = gpu.create_buffer();
                gpu.bind_buffer(BufferKind::ElementArray, buffer);
                gpu.buffer_data(
                    BufferKind::ElementArray,
                    &self.index_bytes,
                    BufferUsage::StaticDraw,
                );
                self.bound_element = buffer;
                let entry = CachedIndexBuffer {
                    hash,
                    indices: indices.to_vec(),
                    buffer,
                };
                if index_cache.len() < INDEX_CACHE_CAP {
                    index_cache.push(entry);
                } else {
                    let slot = *index_cache_next % INDEX_CACHE_CAP;
                    *index_cache_next = slot + 1;
                    let evicted = core::mem::replace(&mut index_cache[slot], entry);
                    gpu.delete_buffer(evicted.buffer);
                }
                buffer
            }
        };
        if self.bound_element != buffer {
            gpu.bind_buffer(BufferKind::ElementArray, buffer);
            self.bound_element = buffer;
        }
    }

    fn release(&mut self, gpu: &mut impl Gpu) {
        gpu.delete_vao(self.vao);
        gpu.delete_buffer(self.vbo);
        self.vao = VaoHandle(0);
        self.vbo = BufferHandle(0);
        self.bound_element = BufferHandle(0);
    }
}

/// High-level GPU device wrapping [`Gpu`] with state tracking and shaders.
pub struct Device<G: Gpu> {
    pub gpu: G,
    pub limits: GpuLimits,
    programs: ProgramCache,
    stream: DynamicStream,
    reduced_stream: DynamicStream,
    /// Which stream the last upload wrote; `draw_stream` draws it.
    active_reduced: bool,
    bind_shadow: BindShadow,
    index_cache: Vec<CachedIndexBuffer>,
    index_cache_next: usize,
    state: PipelineState,
    cull: CullState,
    active_unit: u32,
    bound_2d: [TextureHandle; TRACKED_UNITS],
    bound_program: ProgramHandle,
    uniform_cache: Vec<ProgramUniforms>,
    uniform_cache_last: usize,
    depth_range: (f32, f32),
    projection: [f32; 16],
    modelview: [f32; 16],
    mvp: [f32; 16],
}

impl<G: Gpu> Device<G> {
    pub fn open(mut gpu: G, offset_factor: f32, offset_units: f32) -> Self {
        let limits = gpu.limits();
        let stream = DynamicStream::open(&mut gpu, StreamFormat::Full);
        let reduced_stream = DynamicStream::open(&mut gpu, StreamFormat::Reduced);
        // Setup leaves VAO 0 bound and the reduced stream VBO as the
        // global ARRAY_BUFFER binding (it was opened last).
        let bind_shadow = BindShadow {
            bound_vao: VaoHandle(0),
            bound_array_buffer: reduced_stream.vbo,
        };

        gpu.clear_depth(1.0);
        gpu.clear_color(0.0, 0.0, 0.0, 1.0);
        gpu.cull_side(CullSide::Front);
        gpu.set_cull_face(false);
        gpu.set_depth_func(DepthFunc::LessOrEqual);
        gpu.set_depth_mask(true);
        gpu.set_depth_test(false);
        gpu.set_scissor_test(true);
        gpu.set_blend(false);
        gpu.set_polygon_offset_fill(false);
        gpu.polygon_offset(offset_factor, offset_units);
        gpu.use_program(ProgramHandle(0));
        gpu.active_texture(0);

        let id = identity_mat4();
        Self {
            gpu,
            limits,
            programs: ProgramCache::default(),
            stream,
            reduced_stream,
            active_reduced: false,
            bind_shadow,
            index_cache: Vec::new(),
            index_cache_next: 0,
            state: PipelineState {
                blend: None,
                depth_test: false,
                depth_write: true,
                depth_func: DepthFunc::LessOrEqual,
                alpha_test: None,
                polygon_offset: false,
            },
            cull: CullState::TwoSided,
            active_unit: 0,
            bound_2d: [TextureHandle(0); TRACKED_UNITS],
            bound_program: ProgramHandle(0),
            uniform_cache: Vec::new(),
            uniform_cache_last: 0,
            depth_range: (0.0, 1.0),
            projection: id,
            modelview: id,
            mvp: id,
        }
    }

    pub fn shutdown(&mut self) {
        self.bind_shadow.bind_vao(&mut self.gpu, VaoHandle(0));
        self.bind_shadow.clear();
        self.stream.release(&mut self.gpu);
        self.reduced_stream.release(&mut self.gpu);
        for entry in self.index_cache.drain(..) {
            self.gpu.delete_buffer(entry.buffer);
        }
        self.index_cache_next = 0;
        self.programs.release(&mut self.gpu);
        self.bound_program = ProgramHandle(0);
        self.bound_2d = [TextureHandle(0); TRACKED_UNITS];
        // Released program handles may be reused by a later compile, whose
        // uniforms start at GL defaults; the shadow must not survive.
        self.uniform_cache.clear();
        self.uniform_cache_last = 0;
    }

    pub fn set_viewport_and_scissor(&mut self, x: i32, y: i32, width: i32, height: i32) {
        self.gpu.viewport(x, y, width, height);
        self.gpu.scissor(x, y, width, height);
    }

    pub fn set_projection(&mut self, matrix: [f32; 16]) {
        self.projection = matrix;
        self.mvp = mul_mat4(&self.projection, &self.modelview);
    }

    pub fn set_modelview(&mut self, matrix: [f32; 16]) {
        self.modelview = matrix;
        self.mvp = mul_mat4(&self.projection, &self.modelview);
    }

    pub fn mvp(&self) -> &[f32; 16] {
        &self.mvp
    }

    pub fn clear(&mut self, color: Option<[f32; 4]>, mask: ClearMask) {
        if let Some([r, g, b, a]) = color {
            self.gpu.clear_color(r, g, b, a);
        }
        if mask.depth && !self.state.depth_write {
            self.gpu.set_depth_mask(true);
            self.state.depth_write = true;
        }
        self.gpu.clear(mask);
        if color.is_some() {
            self.gpu.clear_color(0.0, 0.0, 0.0, 1.0);
        }
    }

    pub fn apply_state(&mut self, next: PipelineState) {
        if next.depth_test != self.state.depth_test {
            self.gpu.set_depth_test(next.depth_test);
        }
        if next.depth_write != self.state.depth_write {
            self.gpu.set_depth_mask(next.depth_write);
        }
        if next.depth_func != self.state.depth_func {
            self.gpu.set_depth_func(next.depth_func);
        }
        if next.blend != self.state.blend {
            match next.blend {
                Some((src, dst)) => {
                    if self.state.blend.is_none() {
                        self.gpu.set_blend(true);
                    }
                    self.gpu.blend_func(src, dst);
                }
                None => {
                    self.gpu.set_blend(false);
                }
            }
        }
        if next.polygon_offset != self.state.polygon_offset {
            self.gpu.set_polygon_offset_fill(next.polygon_offset);
        }
        self.state = next;
    }

    pub fn set_polygon_offset(&mut self, factor: f32, units: f32) {
        self.gpu.polygon_offset(factor, units);
    }

    pub fn set_cull(&mut self, next: CullState) {
        if next == self.cull {
            return;
        }
        match next {
            CullState::TwoSided => self.gpu.set_cull_face(false),
            CullState::Front => {
                if self.cull == CullState::TwoSided {
                    self.gpu.set_cull_face(true);
                }
                self.gpu.cull_side(CullSide::Front);
            }
            CullState::Back => {
                if self.cull == CullState::TwoSided {
                    self.gpu.set_cull_face(true);
                }
                self.gpu.cull_side(CullSide::Back);
            }
        }
        self.cull = next;
    }

    pub fn set_depth_range(&mut self, near: f32, far: f32) {
        if (self.depth_range.0 - near).abs() > 1e-6 || (self.depth_range.1 - far).abs() > 1e-6 {
            self.gpu.set_depth_range(near, far);
            self.depth_range = (near, far);
        }
    }

    pub fn bind_texture_2d(&mut self, unit: u32, handle: TextureHandle) {
        let idx = unit as usize;
        if idx < TRACKED_UNITS && self.bound_2d[idx] == handle {
            return;
        }
        if self.active_unit != unit {
            self.gpu.active_texture(unit);
            self.active_unit = unit;
        }
        self.gpu.bind_texture(TexTarget::Texture2D, handle);
        if idx < TRACKED_UNITS {
            self.bound_2d[idx] = handle;
        }
    }

    pub fn forget_unit_zero(&mut self) {
        self.active_unit = 0;
        self.bound_2d[0] = TextureHandle(0);
    }

    pub fn forget_all_textures(&mut self) {
        self.bound_2d = [TextureHandle(0); TRACKED_UNITS];
    }

    pub fn forget_texture(&mut self, handle: TextureHandle) {
        for slot in &mut self.bound_2d {
            if *slot == handle {
                *slot = TextureHandle(0);
            }
        }
    }

    pub fn use_program(&mut self, program: ProgramHandle) {
        if self.bound_program != program {
            self.gpu.use_program(program);
            self.bound_program = program;
        }
    }

    pub fn program_texture_color(&mut self) -> Result<CompiledProgram, alloc::string::String> {
        let prog = self.programs.texture_color(&mut self.gpu)?;
        self.bound_program = ProgramHandle(0);
        Ok(prog)
    }

    pub fn program_generic(
        &mut self,
        key: GenericKey,
    ) -> Result<CompiledProgram, alloc::string::String> {
        let prog = self.programs.generic(&mut self.gpu, key)?;
        self.bound_program = ProgramHandle(0);
        Ok(prog)
    }

    pub fn program_lit(&mut self, key: LitKey) -> Result<CompiledProgram, alloc::string::String> {
        let prog = self.programs.lit(&mut self.gpu, key)?;
        self.bound_program = ProgramHandle(0);
        Ok(prog)
    }

    pub fn program_fog_pass(&mut self) -> Result<CompiledProgram, alloc::string::String> {
        let prog = self.programs.fog_pass(&mut self.gpu)?;
        self.bound_program = ProgramHandle(0);
        Ok(prog)
    }

    pub fn program_dlight(&mut self) -> Result<CompiledProgram, alloc::string::String> {
        let prog = self.programs.dlight(&mut self.gpu)?;
        self.bound_program = ProgramHandle(0);
        Ok(prog)
    }

    /// Upload a batch to the stream `draw_stream` will draw.
    /// `reduced` selects the 56-byte layout without tangent and
    /// light direction; the caller must guarantee no lit program
    /// draws this batch, since only the lit program reads those
    /// attributes. Generic, fog, dynamic-light, and texture-color
    /// programs are all served by the reduced layout.
    pub fn upload_stream(&mut self, verts: &[StreamVertex], indices: &[u16], reduced: bool) {
        self.active_reduced = reduced;
        // Eviction can delete the buffer the other stream's VAO last
        // named; that stream rebinds on its next upload because its
        // marker no longer matches a live cached buffer only if we
        // clear it here. The uploading stream sets its own marker.
        let (stream, other) = if reduced {
            (&mut self.reduced_stream, &mut self.stream)
        } else {
            (&mut self.stream, &mut self.reduced_stream)
        };
        let evictions_before = self.index_cache.len();
        stream.upload(
            &mut self.gpu,
            &mut self.bind_shadow,
            &mut self.index_cache,
            &mut self.index_cache_next,
            verts,
            indices,
        );
        if evictions_before >= INDEX_CACHE_CAP
            && !self
                .index_cache
                .iter()
                .any(|entry| entry.buffer == other.bound_element)
        {
            other.bound_element = BufferHandle(0);
        }
    }

    pub fn draw_stream(&mut self, index_count: usize) {
        if index_count == 0 {
            return;
        }
        let vao = if self.active_reduced {
            self.reduced_stream.vao
        } else {
            self.stream.vao
        };
        self.bind_shadow.bind_vao(&mut self.gpu, vao);
        self.gpu
            .draw_elements(DrawMode::Triangles, index_count as i32, IndexKind::U16, 0);
    }

    pub fn draw_instant_quad(&mut self, verts: [[f32; 3]; 4], uvs: [[f32; 2]; 4], color: [f32; 4]) {
        let quad = [
            StreamVertex {
                xyz: verts[0],
                st: uvs[0],
                color,
                ..StreamVertex::default()
            },
            StreamVertex {
                xyz: verts[1],
                st: uvs[1],
                color,
                ..StreamVertex::default()
            },
            StreamVertex {
                xyz: verts[2],
                st: uvs[2],
                color,
                ..StreamVertex::default()
            },
            StreamVertex {
                xyz: verts[3],
                st: uvs[3],
                color,
                ..StreamVertex::default()
            },
        ];
        let indices = [0u16, 1, 2, 0, 2, 3];
        self.upload_stream(&quad, &indices, true);
        self.draw_stream(6);
    }

    pub fn read_screen_rgb(&mut self, x: i32, y: i32, width: i32, height: i32) -> Vec<u8> {
        let w = width.max(0) as usize;
        let h = height.max(0) as usize;
        self.gpu.pixel_pack_alignment(1);
        let rgba = self.gpu.read_pixels_rgba(x, y, width, height);
        let mut rgb = Vec::with_capacity(w * h * 3);
        for px in rgba.as_chunks::<4>().0 {
            rgb.push(px[0]);
            rgb.push(px[1]);
            rgb.push(px[2]);
        }
        rgb
    }

    /// Shadow slot for `loc` on the bound program, or `None` when the set
    /// must always upload: no program bound (the shadow cannot name the
    /// target) or a location past the tracked range. Sampler uniforms set
    /// once at program compile in `programs.rs` bypass this shadow and
    /// are never re-set through `Device`, so they cannot go stale here.
    fn uniform_slot(&mut self, loc: UniformLoc) -> Option<&mut Option<UniformValue>> {
        if self.bound_program == ProgramHandle(0)
            || !(0..TRACKED_UNIFORM_LOCS as i32).contains(&loc.0)
        {
            return None;
        }
        let program = self.bound_program;
        if self
            .uniform_cache
            .get(self.uniform_cache_last)
            .is_none_or(|entry| entry.program != program)
        {
            self.uniform_cache_last = match self
                .uniform_cache
                .iter()
                .position(|entry| entry.program == program)
            {
                Some(idx) => idx,
                None => {
                    self.uniform_cache.push(ProgramUniforms {
                        program,
                        values: [None; TRACKED_UNIFORM_LOCS],
                    });
                    self.uniform_cache.len() - 1
                }
            };
        }
        Some(&mut self.uniform_cache[self.uniform_cache_last].values[loc.0 as usize])
    }

    /// True when `value` is already the bound program's value at `loc`;
    /// records it otherwise. A bypassed slot always reports false.
    fn uniform_unchanged(&mut self, loc: UniformLoc, value: UniformValue) -> bool {
        match self.uniform_slot(loc) {
            Some(slot) if *slot == Some(value) => true,
            Some(slot) => {
                *slot = Some(value);
                false
            }
            None => false,
        }
    }

    pub fn set_uniform_i(&mut self, loc: UniformLoc, v: i32) {
        if loc.is_valid() && !self.uniform_unchanged(loc, UniformValue::Int(v)) {
            self.gpu.uniform_1i(loc, v);
        }
    }

    pub fn set_uniform_f(&mut self, loc: UniformLoc, v: f32) {
        if loc.is_valid() && !self.uniform_unchanged(loc, UniformValue::Float(v.to_bits())) {
            self.gpu.uniform_1f(loc, v);
        }
    }

    pub fn set_uniform_v3(&mut self, loc: UniformLoc, v: [f32; 3]) {
        if loc.is_valid() && !self.uniform_unchanged(loc, UniformValue::Vec3(float_bits(v))) {
            self.gpu.uniform_3f(loc, v);
        }
    }

    pub fn set_uniform_v4(&mut self, loc: UniformLoc, v: [f32; 4]) {
        if loc.is_valid() && !self.uniform_unchanged(loc, UniformValue::Vec4(float_bits(v))) {
            self.gpu.uniform_4f(loc, v);
        }
    }

    pub fn set_uniform_mat4(&mut self, loc: UniformLoc, m: &[f32; 16]) {
        if loc.is_valid() && !self.uniform_unchanged(loc, UniformValue::Mat4(float_bits(*m))) {
            self.gpu.uniform_mat4(loc, m);
        }
    }
}

pub fn identity_mat4() -> [f32; 16] {
    [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]
}

pub fn ortho_mat4(left: f32, right: f32, bottom: f32, top: f32, near: f32, far: f32) -> [f32; 16] {
    let rl = right - left;
    let tb = top - bottom;
    let fn_ = far - near;
    [
        2.0 / rl,
        0.0,
        0.0,
        0.0,
        0.0,
        2.0 / tb,
        0.0,
        0.0,
        0.0,
        0.0,
        2.0 / fn_,
        0.0,
        -(right + left) / rl,
        -(top + bottom) / tb,
        -(far + near) / fn_,
        1.0,
    ]
}

pub fn mul_mat4(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    let mut out = [0.0f32; 16];
    for col in 0..4 {
        for row in 0..4 {
            out[col * 4 + row] = a[row] * b[col * 4]
                + a[4 + row] * b[col * 4 + 1]
                + a[8 + row] * b[col * 4 + 2]
                + a[12 + row] * b[col * 4 + 3];
        }
    }
    out
}

#[cfg(test)]
mod uniform_cache_tests {
    use super::*;
    use crate::gpu::{CountingGpu, MockGpu};

    fn device() -> Device<CountingGpu<MockGpu>> {
        let mut device = Device::open(CountingGpu::new(MockGpu::default()), 0.0, 0.0);
        device.gpu.set_enabled(true);
        device
    }

    fn sets(device: &Device<CountingGpu<MockGpu>>) -> u64 {
        device.gpu.counters.uniform_sets
    }

    #[test]
    fn repeated_value_uploads_once_per_program() {
        let mut d = device();
        d.use_program(ProgramHandle(7));
        d.set_uniform_v4(UniformLoc(3), [1.0, 0.5, 0.25, 1.0]);
        d.set_uniform_v4(UniformLoc(3), [1.0, 0.5, 0.25, 1.0]);
        assert_eq!(sets(&d), 1, "same value twice is one upload");
        d.set_uniform_v4(UniformLoc(3), [0.0, 0.5, 0.25, 1.0]);
        assert_eq!(sets(&d), 2, "changed value uploads");
        // A different program has its own uniform state at the same loc.
        d.use_program(ProgramHandle(8));
        d.set_uniform_v4(UniformLoc(3), [0.0, 0.5, 0.25, 1.0]);
        assert_eq!(sets(&d), 3, "same loc on another program uploads");
        // GL retains per-program values across switches; so does the shadow.
        d.use_program(ProgramHandle(7));
        d.set_uniform_v4(UniformLoc(3), [0.0, 0.5, 0.25, 1.0]);
        assert_eq!(sets(&d), 3, "switching back keeps the shadow");
    }

    #[test]
    fn every_value_kind_dedups_by_bits() {
        let mut d = device();
        d.use_program(ProgramHandle(7));
        d.set_uniform_i(UniformLoc(0), 2);
        d.set_uniform_i(UniformLoc(0), 2);
        d.set_uniform_f(UniformLoc(1), -0.0);
        d.set_uniform_f(UniformLoc(1), 0.0);
        d.set_uniform_v3(UniformLoc(2), [1.0, 2.0, 3.0]);
        d.set_uniform_v3(UniformLoc(2), [1.0, 2.0, 3.0]);
        let m = identity_mat4();
        d.set_uniform_mat4(UniformLoc(4), &m);
        d.set_uniform_mat4(UniformLoc(4), &m);
        // int 1 + float 2 (signed zero differs by bits) + vec3 1 + mat4 1.
        assert_eq!(sets(&d), 5);
    }

    #[test]
    fn shutdown_invalidates_the_shadow() {
        let mut d = device();
        d.use_program(ProgramHandle(7));
        d.set_uniform_i(UniformLoc(0), 2);
        assert_eq!(sets(&d), 1);
        d.shutdown();
        // A reused handle after release is a fresh program at GL defaults.
        d.use_program(ProgramHandle(7));
        d.set_uniform_i(UniformLoc(0), 2);
        assert_eq!(sets(&d), 2, "shadow must not survive shutdown");
    }

    #[test]
    fn untracked_sets_always_upload() {
        let mut d = device();
        // No program bound: the shadow cannot name the target.
        d.set_uniform_i(UniformLoc(0), 2);
        d.set_uniform_i(UniformLoc(0), 2);
        assert_eq!(sets(&d), 2);
        // Location past the tracked range bypasses the shadow.
        d.use_program(ProgramHandle(7));
        let far = UniformLoc(TRACKED_UNIFORM_LOCS as i32);
        d.set_uniform_i(far, 2);
        d.set_uniform_i(far, 2);
        assert_eq!(sets(&d), 4);
        // Invalid locations never upload, as before.
        d.set_uniform_i(UniformLoc::NONE, 2);
        assert_eq!(sets(&d), 4);
    }
}

#[cfg(test)]
mod bind_shadow_tests {
    use super::*;
    use crate::gpu::{CountingGpu, MockGpu};

    fn device() -> Device<CountingGpu<MockGpu>> {
        let mut device = Device::open(CountingGpu::new(MockGpu::default()), 0.0, 0.0);
        device.gpu.set_enabled(true);
        device
    }

    #[test]
    fn repeated_upload_and_draw_bind_once() {
        let mut d = device();
        let verts = [StreamVertex::default(); 3];
        let indices = [0u16, 1, 2];
        d.upload_stream(&verts, &indices, false);
        d.draw_stream(3);
        d.upload_stream(&verts, &indices, false);
        d.draw_stream(3);
        // Setup left VAO 0 bound with the reduced VBO array-bound
        // (opened last), so the first full upload binds the full VAO
        // and VBO once, plus the new index buffer into the VAO; the
        // repeat binds nothing and re-uploads only vertices, the
        // index list hitting the content cache.
        assert_eq!(d.gpu.counters.vao_binds, 1);
        assert_eq!(d.gpu.counters.buffer_binds, 2);
        assert_eq!(d.gpu.counters.buffer_uploads, 3);
        assert_eq!(d.gpu.counters.draw_calls, 2);
    }

    #[test]
    fn shadow_tracks_each_binding_independently() {
        let mut gpu = CountingGpu::new(MockGpu::default());
        gpu.set_enabled(true);
        let mut shadow = BindShadow::default();
        shadow.bind_vao(&mut gpu, VaoHandle(5));
        shadow.bind_vao(&mut gpu, VaoHandle(5));
        shadow.bind_array_buffer(&mut gpu, BufferHandle(6));
        shadow.bind_array_buffer(&mut gpu, BufferHandle(6));
        assert_eq!(gpu.counters.vao_binds, 1);
        assert_eq!(gpu.counters.buffer_binds, 1);
        // Switching away and back rebinds: the shadow names current
        // state, it is not a set of everything ever bound.
        shadow.bind_vao(&mut gpu, VaoHandle(0));
        shadow.bind_vao(&mut gpu, VaoHandle(5));
        shadow.bind_array_buffer(&mut gpu, BufferHandle(9));
        shadow.bind_array_buffer(&mut gpu, BufferHandle(6));
        assert_eq!(gpu.counters.vao_binds, 3);
        assert_eq!(gpu.counters.buffer_binds, 3);
    }

    #[test]
    fn reduced_upload_moves_fewer_bytes_and_switches_streams() {
        let mut d = device();
        let verts = [StreamVertex::default(); 3];
        let indices = [0u16, 1, 2];
        d.upload_stream(&verts, &indices, true);
        d.draw_stream(3);
        let reduced_bytes = d.gpu.counters.buffer_upload_bytes;
        assert_eq!(reduced_bytes, (3 * 56 + 3 * 2) as u64);
        d.upload_stream(&verts, &indices, false);
        d.draw_stream(3);
        // Same index list: cached, so only vertex bytes move.
        assert_eq!(
            d.gpu.counters.buffer_upload_bytes - reduced_bytes,
            (3 * StreamVertex::STRIDE) as u64
        );
        // Switching streams rebinds VAO and array buffer each time;
        // repeating the same stream binds nothing.
        let vao_binds = d.gpu.counters.vao_binds;
        let buffer_binds = d.gpu.counters.buffer_binds;
        d.upload_stream(&verts, &indices, false);
        assert_eq!(d.gpu.counters.vao_binds, vao_binds);
        assert_eq!(d.gpu.counters.buffer_binds, buffer_binds);
        d.upload_stream(&verts, &indices, true);
        // Stream switch rebinds VAO and array buffer; the index
        // buffer is already named by the reduced VAO, so no third
        // bind.
        assert_eq!(d.gpu.counters.vao_binds, vao_binds + 1);
        assert_eq!(d.gpu.counters.buffer_binds, buffer_binds + 1);
    }

    #[test]
    fn index_cache_misses_on_different_indices_and_hits_on_repeat() {
        let mut d = device();
        let verts = [StreamVertex::default(); 4];
        d.upload_stream(&verts, &[0u16, 1, 2], false);
        let after_first = d.gpu.counters.buffer_uploads;
        // A different index list is a miss: vertex upload plus a new
        // cached index buffer, and the VAO rebinds to it.
        d.upload_stream(&verts, &[0u16, 2, 3], false);
        assert_eq!(d.gpu.counters.buffer_uploads, after_first + 2);
        let binds = d.gpu.counters.buffer_binds;
        // The first list again: hit, only vertices upload, and the
        // VAO rebinds back to the first cached buffer.
        d.upload_stream(&verts, &[0u16, 1, 2], false);
        assert_eq!(d.gpu.counters.buffer_uploads, after_first + 3);
        assert_eq!(d.gpu.counters.buffer_binds, binds + 1);
        // Same list consecutively: no bind at all.
        d.upload_stream(&verts, &[0u16, 1, 2], false);
        assert_eq!(d.gpu.counters.buffer_binds, binds + 1);
    }

    #[test]
    fn shutdown_clears_the_shadow() {
        let mut d = device();
        let verts = [StreamVertex::default(); 3];
        let indices = [0u16, 1, 2];
        d.upload_stream(&verts, &indices, false);
        assert_eq!(d.gpu.counters.vao_binds, 1);
        d.shutdown();
        // Release unbinds the stream VAO, then the shadow forgets
        // every handle: deleted handles may be reused by a later
        // stream and must not inherit stale binding state.
        assert_eq!(d.gpu.counters.vao_binds, 2);
        assert_eq!(d.bind_shadow, BindShadow::default());
    }

    #[test]
    fn open_resets_active_texture_unit_to_shadow_default() {
        // Renderer reopen in a live GL context: the previous
        // renderer may leave a nonzero unit active while the new
        // shadow starts at unit 0. Open must drive the real
        // state to the shadow default, or the first unit-0 bind
        // lands on the wrong unit.
        let mut gpu = MockGpu::default();
        gpu.active_unit = 1;
        let d = Device::open(gpu, 0.0, 0.0);
        assert_eq!(d.gpu.active_unit, 0);
        assert_eq!(d.active_unit, 0);
    }
}
