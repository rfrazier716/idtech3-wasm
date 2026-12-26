//! `render::gpu::Gpu` over the imported `gl.*` host
//! functions (composition slice). The shell provides
//! exactly the 56 names in `rust/host-imports-target.txt`
//! (`web/host.js` `createGlImportModule`, integer handle
//! tables over WebGL2). Four `Gpu` methods have no import
//! because the renderer body never calls them today
//! (color_mask, uniform_2f, uniform_1fv,
//! disable_vertex_attrib: only the counting wrapper and
//! mock name them); they are recorded no-ops here, and
//! adding their imports is an allowlist decision if a
//! renderer leg starts calling them. Adapted from the
//! binder GL leg, which settles the same trait through
//! Emscripten GLES3 entry points in the shipped product.

use core::ffi::{c_char, c_void};

use alloc::ffi::CString;
use alloc::vec;
use alloc::vec::Vec;

use runtime::render::gpu::{
    AttribType, BlendFactor, BufferHandle, BufferKind, BufferUsage, ClearMask, CullSide, DepthFunc,
    DrawMode, Gpu, GpuLimits, IndexKind, PixelFormat, ProgramHandle, ShaderHandle, ShaderStage,
    TexFilter, TexTarget, TexWrap, TextureHandle, UniformLoc, VaoHandle,
};

type GLenum = u32;
type GLboolean = u8;
type GLbitfield = u32;
type GLint = i32;
type GLuint = u32;
type GLsizei = i32;
type GLfloat = f32;
type GLsizeiptr = isize;
type GLintptr = isize;

const GL_FALSE: GLboolean = 0;
const GL_TRUE: GLboolean = 1;

const GL_DEPTH_BUFFER_BIT: GLbitfield = 0x0000_0100;
const GL_STENCIL_BUFFER_BIT: GLbitfield = 0x0000_0400;
const GL_COLOR_BUFFER_BIT: GLbitfield = 0x0000_4000;

const GL_LINES: GLenum = 0x0001;
const GL_TRIANGLES: GLenum = 0x0004;

const GL_EQUAL: GLenum = 0x0202;
const GL_LEQUAL: GLenum = 0x0203;
const GL_GREATER: GLenum = 0x0204;
const GL_ALWAYS: GLenum = 0x0207;

const GL_ZERO: GLenum = 0;
const GL_ONE: GLenum = 1;
const GL_SRC_COLOR: GLenum = 0x0300;
const GL_ONE_MINUS_SRC_COLOR: GLenum = 0x0301;
const GL_SRC_ALPHA: GLenum = 0x0302;
const GL_ONE_MINUS_SRC_ALPHA: GLenum = 0x0303;
const GL_DST_ALPHA: GLenum = 0x0304;
const GL_ONE_MINUS_DST_ALPHA: GLenum = 0x0305;
const GL_DST_COLOR: GLenum = 0x0306;
const GL_ONE_MINUS_DST_COLOR: GLenum = 0x0307;
const GL_SRC_ALPHA_SATURATE: GLenum = 0x0308;

const GL_FRONT: GLenum = 0x0404;
const GL_BACK: GLenum = 0x0405;

const GL_CULL_FACE: GLenum = 0x0B44;
const GL_DEPTH_TEST: GLenum = 0x0B71;
const GL_BLEND: GLenum = 0x0BE2;
const GL_SCISSOR_TEST: GLenum = 0x0C11;
const GL_POLYGON_OFFSET_FILL: GLenum = 0x8037;

const GL_PACK_ALIGNMENT: GLenum = 0x0D05;
const GL_UNPACK_ALIGNMENT: GLenum = 0x0CF5;
const GL_MAX_TEXTURE_SIZE: GLenum = 0x0D33;

const GL_TEXTURE_2D: GLenum = 0x0DE1;
const GL_TEXTURE_CUBE_MAP: GLenum = 0x8513;
const GL_TEXTURE_CUBE_MAP_POSITIVE_X: GLenum = 0x8515;
const GL_TEXTURE0: GLenum = 0x84C0;

const GL_SHORT: GLenum = 0x1402;
const GL_UNSIGNED_BYTE: GLenum = 0x1401;
const GL_UNSIGNED_SHORT: GLenum = 0x1403;
const GL_UNSIGNED_INT: GLenum = 0x1405;
const GL_FLOAT: GLenum = 0x1406;

const GL_RGB: GLenum = 0x1907;
const GL_RGBA: GLenum = 0x1908;

const GL_NEAREST: GLint = 0x2600;
const GL_LINEAR: GLint = 0x2601;
const GL_NEAREST_MIPMAP_NEAREST: GLint = 0x2700;
const GL_LINEAR_MIPMAP_NEAREST: GLint = 0x2701;
const GL_NEAREST_MIPMAP_LINEAR: GLint = 0x2702;
const GL_LINEAR_MIPMAP_LINEAR: GLint = 0x2703;

const GL_TEXTURE_MAG_FILTER: GLenum = 0x2800;
const GL_TEXTURE_MIN_FILTER: GLenum = 0x2801;
const GL_TEXTURE_WRAP_S: GLenum = 0x2802;
const GL_TEXTURE_WRAP_T: GLenum = 0x2803;
const GL_REPEAT: GLint = 0x2901;
const GL_CLAMP_TO_EDGE: GLint = 0x812F;
const GL_TEXTURE_MAX_ANISOTROPY_EXT: GLenum = 0x84FE;

const GL_ARRAY_BUFFER: GLenum = 0x8892;
const GL_ELEMENT_ARRAY_BUFFER: GLenum = 0x8893;
const GL_STREAM_DRAW: GLenum = 0x88E0;
const GL_STATIC_DRAW: GLenum = 0x88E4;
const GL_DYNAMIC_DRAW: GLenum = 0x88E8;

const GL_MAX_VERTEX_ATTRIBS: GLenum = 0x8869;
const GL_MAX_TEXTURE_IMAGE_UNITS: GLenum = 0x8872;
const GL_FRAGMENT_SHADER: GLenum = 0x8B30;
const GL_VERTEX_SHADER: GLenum = 0x8B31;
const GL_COMPILE_STATUS: GLenum = 0x8B81;
const GL_LINK_STATUS: GLenum = 0x8B82;

#[link(wasm_import_module = "gl")]
unsafe extern "C" {
    fn glGetIntegerv(pname: GLenum, params: *mut GLint);
    fn glGetError() -> GLenum;
    fn glFinish();

    fn glViewport(x: GLint, y: GLint, width: GLsizei, height: GLsizei);
    fn glScissor(x: GLint, y: GLint, width: GLsizei, height: GLsizei);
    fn glEnable(cap: GLenum);
    fn glDisable(cap: GLenum);
    fn glClearColor(r: GLfloat, g: GLfloat, b: GLfloat, a: GLfloat);
    fn glClearDepthf(d: GLfloat);
    fn glClear(mask: GLbitfield);

    fn glDepthMask(flag: GLboolean);
    fn glDepthFunc(func: GLenum);
    fn glDepthRangef(n: GLfloat, f: GLfloat);
    fn glCullFace(mode: GLenum);
    fn glBlendFunc(sfactor: GLenum, dfactor: GLenum);
    fn glPolygonOffset(factor: GLfloat, units: GLfloat);

    fn glCreateShader(kind: GLenum) -> GLuint;
    fn glShaderSource(
        shader: GLuint,
        count: GLsizei,
        string: *const *const c_char,
        length: *const GLint,
    );
    fn glCompileShader(shader: GLuint);
    fn glGetShaderiv(shader: GLuint, pname: GLenum, params: *mut GLint);
    fn glDeleteShader(shader: GLuint);

    fn glCreateProgram() -> GLuint;
    fn glAttachShader(program: GLuint, shader: GLuint);
    fn glDetachShader(program: GLuint, shader: GLuint);
    fn glBindAttribLocation(program: GLuint, index: GLuint, name: *const c_char);
    fn glLinkProgram(program: GLuint);
    fn glGetProgramiv(program: GLuint, pname: GLenum, params: *mut GLint);
    fn glDeleteProgram(program: GLuint);
    fn glUseProgram(program: GLuint);
    fn glGetUniformLocation(program: GLuint, name: *const c_char) -> GLint;
    fn glUniform1i(loc: GLint, v0: GLint);
    fn glUniform1f(loc: GLint, v0: GLfloat);
    fn glUniform3f(loc: GLint, v0: GLfloat, v1: GLfloat, v2: GLfloat);
    fn glUniform4f(loc: GLint, v0: GLfloat, v1: GLfloat, v2: GLfloat, v3: GLfloat);
    fn glUniformMatrix4fv(loc: GLint, count: GLsizei, transpose: GLboolean, value: *const GLfloat);

    fn glGenBuffers(n: GLsizei, buffers: *mut GLuint);
    fn glDeleteBuffers(n: GLsizei, buffers: *const GLuint);
    fn glBindBuffer(target: GLenum, buffer: GLuint);
    fn glBufferData(target: GLenum, size: GLsizeiptr, data: *const c_void, usage: GLenum);
    fn glBufferSubData(target: GLenum, offset: GLintptr, size: GLsizeiptr, data: *const c_void);

    fn glGenVertexArrays(n: GLsizei, arrays: *mut GLuint);
    fn glDeleteVertexArrays(n: GLsizei, arrays: *const GLuint);
    fn glBindVertexArray(array: GLuint);
    fn glEnableVertexAttribArray(index: GLuint);
    fn glVertexAttribPointer(
        index: GLuint,
        size: GLint,
        kind: GLenum,
        normalized: GLboolean,
        stride: GLsizei,
        pointer: *const c_void,
    );

    fn glGenTextures(n: GLsizei, textures: *mut GLuint);
    fn glDeleteTextures(n: GLsizei, textures: *const GLuint);
    fn glActiveTexture(texture: GLenum);
    fn glBindTexture(target: GLenum, texture: GLuint);
    fn glTexImage2D(
        target: GLenum,
        level: GLint,
        internalformat: GLint,
        width: GLsizei,
        height: GLsizei,
        border: GLint,
        format: GLenum,
        kind: GLenum,
        pixels: *const c_void,
    );
    fn glTexSubImage2D(
        target: GLenum,
        level: GLint,
        xoffset: GLint,
        yoffset: GLint,
        width: GLsizei,
        height: GLsizei,
        format: GLenum,
        kind: GLenum,
        pixels: *const c_void,
    );
    fn glTexParameteri(target: GLenum, pname: GLenum, param: GLint);
    fn glTexParameterf(target: GLenum, pname: GLenum, param: GLfloat);
    fn glPixelStorei(pname: GLenum, param: GLint);

    fn glDrawElements(mode: GLenum, count: GLsizei, kind: GLenum, indices: *const c_void);
    fn glReadPixels(
        x: GLint,
        y: GLint,
        width: GLsizei,
        height: GLsizei,
        format: GLenum,
        kind: GLenum,
        pixels: *mut c_void,
    );
}

#[derive(Default)]
pub struct GlImports;

fn gl_target(target: TexTarget) -> GLenum {
    match target {
        TexTarget::Texture2D => GL_TEXTURE_2D,
        TexTarget::CubeMap => GL_TEXTURE_CUBE_MAP,
        TexTarget::CubeFace(face) => GL_TEXTURE_CUBE_MAP_POSITIVE_X + u32::from(face),
    }
}

fn gl_filter(filter: TexFilter) -> GLint {
    match filter {
        TexFilter::Nearest => GL_NEAREST,
        TexFilter::Linear => GL_LINEAR,
        TexFilter::NearestMipmapNearest => GL_NEAREST_MIPMAP_NEAREST,
        TexFilter::LinearMipmapNearest => GL_LINEAR_MIPMAP_NEAREST,
        TexFilter::NearestMipmapLinear => GL_NEAREST_MIPMAP_LINEAR,
        TexFilter::LinearMipmapLinear => GL_LINEAR_MIPMAP_LINEAR,
    }
}

fn gl_wrap(wrap: TexWrap) -> GLint {
    match wrap {
        TexWrap::Repeat => GL_REPEAT,
        TexWrap::ClampToEdge => GL_CLAMP_TO_EDGE,
    }
}

fn gl_blend(factor: BlendFactor) -> GLenum {
    match factor {
        BlendFactor::Zero => GL_ZERO,
        BlendFactor::One => GL_ONE,
        BlendFactor::SrcColor => GL_SRC_COLOR,
        BlendFactor::OneMinusSrcColor => GL_ONE_MINUS_SRC_COLOR,
        BlendFactor::DstColor => GL_DST_COLOR,
        BlendFactor::OneMinusDstColor => GL_ONE_MINUS_DST_COLOR,
        BlendFactor::SrcAlpha => GL_SRC_ALPHA,
        BlendFactor::OneMinusSrcAlpha => GL_ONE_MINUS_SRC_ALPHA,
        BlendFactor::DstAlpha => GL_DST_ALPHA,
        BlendFactor::OneMinusDstAlpha => GL_ONE_MINUS_DST_ALPHA,
        BlendFactor::SrcAlphaSaturate => GL_SRC_ALPHA_SATURATE,
    }
}

fn gl_buffer_kind(kind: BufferKind) -> GLenum {
    match kind {
        BufferKind::Array => GL_ARRAY_BUFFER,
        BufferKind::ElementArray => GL_ELEMENT_ARRAY_BUFFER,
    }
}

fn gl_usage(usage: BufferUsage) -> GLenum {
    match usage {
        BufferUsage::StaticDraw => GL_STATIC_DRAW,
        BufferUsage::DynamicDraw => GL_DYNAMIC_DRAW,
        BufferUsage::StreamDraw => GL_STREAM_DRAW,
    }
}

impl Gpu for GlImports {
    fn limits(&mut self) -> GpuLimits {
        let mut max_tex = 2048;
        let mut max_units = 16;
        let mut max_attribs = 16;
        unsafe {
            glGetIntegerv(GL_MAX_TEXTURE_SIZE, &mut max_tex);
            glGetIntegerv(GL_MAX_TEXTURE_IMAGE_UNITS, &mut max_units);
            glGetIntegerv(GL_MAX_VERTEX_ATTRIBS, &mut max_attribs);
        }
        GpuLimits {
            max_texture_size: max_tex.max(256) as u32,
            max_texture_units: max_units.max(8) as u32,
            max_vertex_attribs: max_attribs.max(8) as u32,
        }
    }

    fn get_error(&mut self) -> u32 {
        unsafe { glGetError() }
    }

    fn finish(&mut self) {
        unsafe { glFinish() }
    }

    fn viewport(&mut self, x: i32, y: i32, width: i32, height: i32) {
        unsafe { glViewport(x, y, width, height) }
    }

    fn scissor(&mut self, x: i32, y: i32, width: i32, height: i32) {
        unsafe { glScissor(x, y, width, height) }
    }

    fn set_scissor_test(&mut self, enabled: bool) {
        unsafe {
            if enabled {
                glEnable(GL_SCISSOR_TEST);
            } else {
                glDisable(GL_SCISSOR_TEST);
            }
        }
    }

    fn clear_color(&mut self, r: f32, g: f32, b: f32, a: f32) {
        unsafe { glClearColor(r, g, b, a) }
    }

    fn clear_depth(&mut self, depth: f32) {
        unsafe { glClearDepthf(depth) }
    }

    fn clear(&mut self, mask: ClearMask) {
        let mut bits = 0u32;
        if mask.color {
            bits |= GL_COLOR_BUFFER_BIT;
        }
        if mask.depth {
            bits |= GL_DEPTH_BUFFER_BIT;
        }
        if mask.stencil {
            bits |= GL_STENCIL_BUFFER_BIT;
        }
        if bits != 0 {
            unsafe { glClear(bits) }
        }
    }

    fn set_depth_test(&mut self, enabled: bool) {
        unsafe {
            if enabled {
                glEnable(GL_DEPTH_TEST);
            } else {
                glDisable(GL_DEPTH_TEST);
            }
        }
    }

    fn set_depth_mask(&mut self, write: bool) {
        unsafe { glDepthMask(if write { GL_TRUE } else { GL_FALSE }) }
    }

    fn set_depth_func(&mut self, func: DepthFunc) {
        let mode = match func {
            DepthFunc::LessOrEqual => GL_LEQUAL,
            DepthFunc::Equal => GL_EQUAL,
            DepthFunc::Greater => GL_GREATER,
            DepthFunc::Always => GL_ALWAYS,
        };
        unsafe { glDepthFunc(mode) }
    }

    fn set_depth_range(&mut self, near: f32, far: f32) {
        unsafe { glDepthRangef(near, far) }
    }

    fn set_cull_face(&mut self, enabled: bool) {
        unsafe {
            if enabled {
                glEnable(GL_CULL_FACE);
            } else {
                glDisable(GL_CULL_FACE);
            }
        }
    }

    fn cull_side(&mut self, side: CullSide) {
        unsafe {
            glCullFace(match side {
                CullSide::Front => GL_FRONT,
                CullSide::Back => GL_BACK,
            })
        }
    }

    fn set_blend(&mut self, enabled: bool) {
        unsafe {
            if enabled {
                glEnable(GL_BLEND);
            } else {
                glDisable(GL_BLEND);
            }
        }
    }

    fn blend_func(&mut self, src: BlendFactor, dst: BlendFactor) {
        unsafe { glBlendFunc(gl_blend(src), gl_blend(dst)) }
    }

    fn set_polygon_offset_fill(&mut self, enabled: bool) {
        unsafe {
            if enabled {
                glEnable(GL_POLYGON_OFFSET_FILL);
            } else {
                glDisable(GL_POLYGON_OFFSET_FILL);
            }
        }
    }

    fn polygon_offset(&mut self, factor: f32, units: f32) {
        unsafe { glPolygonOffset(factor, units) }
    }

    fn color_mask(&mut self, _r: bool, _g: bool, _b: bool, _a: bool) {
        // No allowlist import; renderer body never calls it.
    }

    fn create_shader(&mut self, stage: ShaderStage, source: &str) -> Option<ShaderHandle> {
        let kind = match stage {
            ShaderStage::Vertex => GL_VERTEX_SHADER,
            ShaderStage::Fragment => GL_FRAGMENT_SHADER,
        };
        unsafe {
            let shader = glCreateShader(kind);
            if shader == 0 {
                return None;
            }
            let ptr = source.as_ptr().cast::<c_char>();
            let len = source.len() as GLint;
            glShaderSource(shader, 1, &ptr, &len);
            glCompileShader(shader);
            let mut status = 0;
            glGetShaderiv(shader, GL_COMPILE_STATUS, &mut status);
            if status == 0 {
                glDeleteShader(shader);
                return None;
            }
            Some(ShaderHandle(shader))
        }
    }

    fn delete_shader(&mut self, shader: ShaderHandle) {
        if shader.0 != 0 {
            unsafe { glDeleteShader(shader.0) }
        }
    }

    fn create_program(&mut self) -> ProgramHandle {
        ProgramHandle(unsafe { glCreateProgram() })
    }

    fn attach_shader(&mut self, program: ProgramHandle, shader: ShaderHandle) {
        unsafe { glAttachShader(program.0, shader.0) }
    }

    fn detach_shader(&mut self, program: ProgramHandle, shader: ShaderHandle) {
        unsafe { glDetachShader(program.0, shader.0) }
    }

    fn bind_attrib_location(&mut self, program: ProgramHandle, index: u32, name: &str) {
        if let Ok(cstr) = CString::new(name) {
            unsafe { glBindAttribLocation(program.0, index, cstr.as_ptr()) }
        }
    }

    fn link_program(&mut self, program: ProgramHandle) -> bool {
        unsafe {
            glLinkProgram(program.0);
            let mut status = 0;
            glGetProgramiv(program.0, GL_LINK_STATUS, &mut status);
            status != 0
        }
    }

    fn delete_program(&mut self, program: ProgramHandle) {
        if program.0 != 0 {
            unsafe { glDeleteProgram(program.0) }
        }
    }

    fn use_program(&mut self, program: ProgramHandle) {
        unsafe { glUseProgram(program.0) }
    }

    fn uniform_location(&mut self, program: ProgramHandle, name: &str) -> UniformLoc {
        let Ok(cstr) = CString::new(name) else {
            return UniformLoc::NONE;
        };
        UniformLoc(unsafe { glGetUniformLocation(program.0, cstr.as_ptr()) })
    }

    fn uniform_1i(&mut self, loc: UniformLoc, v: i32) {
        unsafe { glUniform1i(loc.0, v) }
    }

    fn uniform_1f(&mut self, loc: UniformLoc, v: f32) {
        unsafe { glUniform1f(loc.0, v) }
    }

    fn uniform_2f(&mut self, _loc: UniformLoc, _v: [f32; 2]) {
        // No allowlist import; renderer body never calls it.
    }

    fn uniform_3f(&mut self, loc: UniformLoc, v: [f32; 3]) {
        unsafe { glUniform3f(loc.0, v[0], v[1], v[2]) }
    }

    fn uniform_4f(&mut self, loc: UniformLoc, v: [f32; 4]) {
        unsafe { glUniform4f(loc.0, v[0], v[1], v[2], v[3]) }
    }

    fn uniform_1fv(&mut self, _loc: UniformLoc, _values: &[f32]) {
        // No allowlist import; renderer body never calls it.
    }

    fn uniform_mat4(&mut self, loc: UniformLoc, matrix: &[f32; 16]) {
        unsafe { glUniformMatrix4fv(loc.0, 1, GL_FALSE, matrix.as_ptr()) }
    }

    fn create_buffer(&mut self) -> BufferHandle {
        let mut id = 0;
        unsafe { glGenBuffers(1, &mut id) }
        BufferHandle(id)
    }

    fn delete_buffer(&mut self, buffer: BufferHandle) {
        if buffer.0 != 0 {
            unsafe { glDeleteBuffers(1, &buffer.0) }
        }
    }

    fn bind_buffer(&mut self, kind: BufferKind, buffer: BufferHandle) {
        unsafe { glBindBuffer(gl_buffer_kind(kind), buffer.0) }
    }

    fn buffer_data(&mut self, kind: BufferKind, bytes: &[u8], usage: BufferUsage) {
        unsafe {
            glBufferData(
                gl_buffer_kind(kind),
                bytes.len() as GLsizeiptr,
                bytes.as_ptr().cast(),
                gl_usage(usage),
            )
        }
    }

    fn buffer_sub_data(&mut self, kind: BufferKind, offset: usize, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        unsafe {
            glBufferSubData(
                gl_buffer_kind(kind),
                offset as GLintptr,
                bytes.len() as GLsizeiptr,
                bytes.as_ptr().cast(),
            )
        }
    }

    fn buffer_alloc(&mut self, kind: BufferKind, size: usize, usage: BufferUsage) {
        unsafe {
            glBufferData(
                gl_buffer_kind(kind),
                size as GLsizeiptr,
                core::ptr::null(),
                gl_usage(usage),
            )
        }
    }

    fn create_vao(&mut self) -> VaoHandle {
        let mut id = 0;
        unsafe { glGenVertexArrays(1, &mut id) }
        VaoHandle(id)
    }

    fn delete_vao(&mut self, vao: VaoHandle) {
        if vao.0 != 0 {
            unsafe { glDeleteVertexArrays(1, &vao.0) }
        }
    }

    fn bind_vao(&mut self, vao: VaoHandle) {
        unsafe { glBindVertexArray(vao.0) }
    }

    fn enable_vertex_attrib(&mut self, index: u32) {
        unsafe { glEnableVertexAttribArray(index) }
    }

    fn disable_vertex_attrib(&mut self, _index: u32) {
        // No allowlist import; renderer body never calls it.
    }

    fn vertex_attrib_pointer(
        &mut self,
        index: u32,
        components: i32,
        kind: AttribType,
        normalized: bool,
        stride: i32,
        offset: usize,
    ) {
        let gl_ty = match kind {
            AttribType::Float => GL_FLOAT,
            AttribType::UnsignedByte => GL_UNSIGNED_BYTE,
            AttribType::Short => GL_SHORT,
        };
        unsafe {
            glVertexAttribPointer(
                index,
                components,
                gl_ty,
                if normalized { GL_TRUE } else { GL_FALSE },
                stride,
                offset as *const c_void,
            )
        }
    }

    fn create_texture(&mut self) -> TextureHandle {
        let mut id = 0;
        unsafe { glGenTextures(1, &mut id) }
        TextureHandle(id)
    }

    fn delete_texture(&mut self, texture: TextureHandle) {
        if texture.0 != 0 {
            unsafe { glDeleteTextures(1, &texture.0) }
        }
    }

    fn active_texture(&mut self, unit: u32) {
        unsafe { glActiveTexture(GL_TEXTURE0 + unit) }
    }

    fn bind_texture(&mut self, target: TexTarget, texture: TextureHandle) {
        unsafe { glBindTexture(gl_target(target), texture.0) }
    }

    fn tex_image_2d(
        &mut self,
        target: TexTarget,
        level: i32,
        format: PixelFormat,
        width: i32,
        height: i32,
        pixels: Option<&[u8]>,
    ) {
        let fmt = match format {
            PixelFormat::Rgba8 => GL_RGBA,
            PixelFormat::Rgb8 => GL_RGB,
        };
        let ptr = pixels.map_or(core::ptr::null(), |b| b.as_ptr().cast());
        unsafe {
            glTexImage2D(
                gl_target(target),
                level,
                fmt as GLint,
                width,
                height,
                0,
                fmt,
                GL_UNSIGNED_BYTE,
                ptr,
            )
        }
    }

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
    ) {
        let fmt = match format {
            PixelFormat::Rgba8 => GL_RGBA,
            PixelFormat::Rgb8 => GL_RGB,
        };
        unsafe {
            glTexSubImage2D(
                gl_target(target),
                level,
                x,
                y,
                width,
                height,
                fmt,
                GL_UNSIGNED_BYTE,
                pixels.as_ptr().cast(),
            )
        }
    }

    fn tex_filters(&mut self, target: TexTarget, min: TexFilter, mag: TexFilter) {
        let t = gl_target(target);
        unsafe {
            glTexParameteri(t, GL_TEXTURE_MIN_FILTER, gl_filter(min));
            glTexParameteri(t, GL_TEXTURE_MAG_FILTER, gl_filter(mag));
        }
    }

    fn tex_wrap(&mut self, target: TexTarget, wrap_s: TexWrap, wrap_t: TexWrap) {
        let t = gl_target(target);
        unsafe {
            glTexParameteri(t, GL_TEXTURE_WRAP_S, gl_wrap(wrap_s));
            glTexParameteri(t, GL_TEXTURE_WRAP_T, gl_wrap(wrap_t));
        }
    }

    fn tex_anisotropy(&mut self, target: TexTarget, level: f32) {
        unsafe { glTexParameterf(gl_target(target), GL_TEXTURE_MAX_ANISOTROPY_EXT, level) }
    }

    fn pixel_pack_alignment(&mut self, align: i32) {
        unsafe { glPixelStorei(GL_PACK_ALIGNMENT, align) }
    }

    fn pixel_unpack_alignment(&mut self, align: i32) {
        unsafe { glPixelStorei(GL_UNPACK_ALIGNMENT, align) }
    }

    fn draw_elements(
        &mut self,
        mode: DrawMode,
        count: i32,
        index_kind: IndexKind,
        byte_offset: usize,
    ) {
        let gl_mode = match mode {
            DrawMode::Triangles => GL_TRIANGLES,
            DrawMode::Lines => GL_LINES,
        };
        let gl_idx = match index_kind {
            IndexKind::U16 => GL_UNSIGNED_SHORT,
            IndexKind::U32 => GL_UNSIGNED_INT,
        };
        unsafe { glDrawElements(gl_mode, count, gl_idx, byte_offset as *const c_void) }
    }

    fn read_pixels_rgba(&mut self, x: i32, y: i32, width: i32, height: i32) -> Vec<u8> {
        let count = (width.max(0) as usize) * (height.max(0) as usize) * 4;
        let mut pixels = vec![0u8; count];
        unsafe {
            glReadPixels(
                x,
                y,
                width,
                height,
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                pixels.as_mut_ptr().cast(),
            )
        }
        pixels
    }
}
