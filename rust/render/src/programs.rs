//! WebGL2 GLSL ES 3.00 shader programs and lazy program cache.
//!
//! Compiles programs on demand with feature bitmasks matching the observable
//! rendering of id Tech 3 (`generic`, `lightall`, `fogpass`, `dlight`, and
//! `texturecolor`) while avoiding eager compilation of unused desktop-only
//! shader combinations.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;

use crate::gpu::{Gpu, ProgramHandle, ShaderStage, UniformLoc};

/// Fixed vertex attribute indices bound before linking every program.
pub const ATTR_POSITION: u32 = 0;
pub const ATTR_TEXCOORD: u32 = 1;
pub const ATTR_LIGHTCOORD: u32 = 2;
pub const ATTR_TANGENT: u32 = 3;
pub const ATTR_NORMAL: u32 = 4;
pub const ATTR_COLOR: u32 = 5;
pub const ATTR_LIGHTDIR: u32 = 6;

/// Texture image unit assignments (matching Q3's `TB_*` slots).
pub const UNIT_DIFFUSE: i32 = 0;
pub const UNIT_LIGHTMAP: i32 = 1;
pub const UNIT_NORMAL: i32 = 2;
pub const UNIT_DELUXE: i32 = 3;
pub const UNIT_SPECULAR: i32 = 4;

/// GLSL integer tags for `u_TCGen0`, `u_ColorGen`, `u_AlphaGen`, `u_AlphaTest`.
pub const TCGEN_LIGHTMAP: i32 = 1;
pub const TCGEN_TEXTURE: i32 = 2;
pub const TCGEN_ENVIRONMENT: i32 = 3;
pub const TCGEN_VECTOR: i32 = 5;

pub const CGEN_LIGHTING_DIFFUSE: i32 = 9;
pub const AGEN_SPECULAR: i32 = 6;
pub const AGEN_PORTAL: i32 = 8;

pub const ATEST_NONE: i32 = 0;
pub const ATEST_GT_0: i32 = 1;
pub const ATEST_LT_80: i32 = 2;
pub const ATEST_GE_80: i32 = 3;

/// Feature flags for the `generic` shader family.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GenericKey(pub u8);

impl GenericKey {
    pub const TC_MOD: u8 = 1 << 0;
    pub const FOG: u8 = 1 << 1;
    pub const RGBA_GEN: u8 = 1 << 2;

    pub const fn new(tc_mod: bool, fog: bool, rgba_gen: bool) -> Self {
        let mut bits = 0u8;
        if tc_mod {
            bits |= Self::TC_MOD;
        }
        if fog {
            bits |= Self::FOG;
        }
        if rgba_gen {
            bits |= Self::RGBA_GEN;
        }
        Self(bits)
    }
}

/// Feature flags for the `lightall` shader family.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LitKey(pub u8);

impl LitKey {
    pub const LIGHTMAP: u8 = 1;
    pub const LIGHT_VECTOR: u8 = 2;
    pub const LIGHT_VERTEX: u8 = 3;
    pub const LIGHT_MASK: u8 = 3;

    pub const TC_MOD: u8 = 1 << 2;
    pub const NORMAL_MAP: u8 = 1 << 3;
    pub const SPECULAR_MAP: u8 = 1 << 4;
    pub const DELUXE_MAP: u8 = 1 << 5;
    pub const FAST_LIGHT: u8 = 1 << 6;
    pub const FOG: u8 = 1 << 7;
}

/// Cached uniform locations for a compiled program.
#[derive(Clone, Copy, Debug)]
pub struct Uniforms {
    pub mvp: UniformLoc,
    pub model: UniformLoc,
    pub color: UniformLoc,
    pub base_color: UniformLoc,
    pub vert_color: UniformLoc,
    pub color_gen: UniformLoc,
    pub alpha_gen: UniformLoc,
    pub alpha_test: UniformLoc,
    pub local_view_origin: UniformLoc,
    pub view_origin: UniformLoc,
    pub tc_gen: UniformLoc,
    pub tc_vec0: UniformLoc,
    pub tc_vec1: UniformLoc,
    pub tex_matrix: [UniformLoc; 8],
    pub fog_distance: UniformLoc,
    pub fog_depth: UniformLoc,
    pub fog_eye_t: UniformLoc,
    pub fog_color_mask: UniformLoc,
    pub ambient_light: UniformLoc,
    pub directed_light: UniformLoc,
    pub model_light_dir: UniformLoc,
    pub light_origin: UniformLoc,
    pub light_radius: UniformLoc,
    pub portal_range: UniformLoc,
    pub dlight_info: UniformLoc,
    pub enable_textures: UniformLoc,
    pub normal_scale: UniformLoc,
    pub specular_scale: UniformLoc,
}

/// One compiled GLSL program and its cached uniform locations.
#[derive(Clone, Copy, Debug)]
pub struct CompiledProgram {
    pub handle: ProgramHandle,
    pub uniforms: Uniforms,
}

/// Program cache owned by the renderer.
#[derive(Default)]
pub struct ProgramCache {
    generic: BTreeMap<GenericKey, CompiledProgram>,
    lit: BTreeMap<LitKey, CompiledProgram>,
    texture_color: Option<CompiledProgram>,
    fog_pass: Option<CompiledProgram>,
    dlight: Option<CompiledProgram>,
}

impl ProgramCache {
    pub fn texture_color(&mut self, gpu: &mut impl Gpu) -> Result<CompiledProgram, String> {
        if let Some(prog) = self.texture_color {
            return Ok(prog);
        }
        let prog = compile_program(gpu, "texturecolor", "", TEXTURE_COLOR_VS, TEXTURE_COLOR_FS)?;
        gpu.use_program(prog.handle);
        let loc = gpu.uniform_location(prog.handle, "u_DiffuseMap");
        if loc.is_valid() {
            gpu.uniform_1i(loc, UNIT_DIFFUSE);
        }
        self.texture_color = Some(prog);
        Ok(prog)
    }

    pub fn generic(
        &mut self,
        gpu: &mut impl Gpu,
        key: GenericKey,
    ) -> Result<CompiledProgram, String> {
        if let Some(&prog) = self.generic.get(&key) {
            return Ok(prog);
        }
        let mut defines = String::new();
        if key.0 & GenericKey::TC_MOD != 0 {
            defines.push_str("#define USE_TCGEN\n#define USE_TCMOD\n");
        }
        if key.0 & GenericKey::FOG != 0 {
            defines.push_str("#define USE_FOG\n");
        }
        if key.0 & GenericKey::RGBA_GEN != 0 {
            defines.push_str("#define USE_RGBAGEN\n");
        }
        let prog = compile_program(gpu, "generic", &defines, GENERIC_VS, GENERIC_FS)?;
        gpu.use_program(prog.handle);
        bind_sampler(gpu, prog.handle, "u_DiffuseMap", UNIT_DIFFUSE);
        self.generic.insert(key, prog);
        Ok(prog)
    }

    pub fn lit(&mut self, gpu: &mut impl Gpu, key: LitKey) -> Result<CompiledProgram, String> {
        if let Some(&prog) = self.lit.get(&key) {
            return Ok(prog);
        }
        let mut defines = String::new();
        match key.0 & LitKey::LIGHT_MASK {
            LitKey::LIGHTMAP => defines.push_str("#define USE_LIGHT\n#define USE_LIGHTMAP\n"),
            LitKey::LIGHT_VECTOR => {
                defines.push_str("#define USE_LIGHT\n#define USE_LIGHT_VECTOR\n")
            }
            LitKey::LIGHT_VERTEX => {
                defines.push_str("#define USE_LIGHT\n#define USE_LIGHT_VERTEX\n")
            }
            _ => {}
        }
        if key.0 & LitKey::TC_MOD != 0 {
            defines.push_str("#define USE_TCGEN\n#define USE_TCMOD\n");
        }
        if key.0 & LitKey::FAST_LIGHT != 0 {
            defines.push_str("#define USE_FAST_LIGHT\n");
        } else {
            if key.0 & LitKey::NORMAL_MAP != 0 {
                defines.push_str("#define USE_NORMALMAP\n");
            }
            if key.0 & LitKey::SPECULAR_MAP != 0 {
                defines.push_str("#define USE_SPECULARMAP\n");
            }
            if key.0 & LitKey::DELUXE_MAP != 0 {
                defines.push_str("#define USE_DELUXEMAP\n");
            }
        }
        if key.0 & LitKey::FOG != 0 {
            defines.push_str("#define USE_FOG\n");
        }
        let prog = compile_program(gpu, "lightall", &defines, LIGHTALL_VS, LIGHTALL_FS)?;
        gpu.use_program(prog.handle);
        bind_sampler(gpu, prog.handle, "u_DiffuseMap", UNIT_DIFFUSE);
        bind_sampler(gpu, prog.handle, "u_LightMap", UNIT_LIGHTMAP);
        bind_sampler(gpu, prog.handle, "u_NormalMap", UNIT_NORMAL);
        bind_sampler(gpu, prog.handle, "u_DeluxeMap", UNIT_DELUXE);
        bind_sampler(gpu, prog.handle, "u_SpecularMap", UNIT_SPECULAR);
        self.lit.insert(key, prog);
        Ok(prog)
    }

    pub fn fog_pass(&mut self, gpu: &mut impl Gpu) -> Result<CompiledProgram, String> {
        if let Some(prog) = self.fog_pass {
            return Ok(prog);
        }
        let prog = compile_program(gpu, "fogpass", "", FOGPASS_VS, FOGPASS_FS)?;
        self.fog_pass = Some(prog);
        Ok(prog)
    }

    pub fn dlight(&mut self, gpu: &mut impl Gpu) -> Result<CompiledProgram, String> {
        if let Some(prog) = self.dlight {
            return Ok(prog);
        }
        let prog = compile_program(gpu, "dlight", "", DLIGHT_VS, DLIGHT_FS)?;
        gpu.use_program(prog.handle);
        bind_sampler(gpu, prog.handle, "u_DiffuseMap", UNIT_DIFFUSE);
        self.dlight = Some(prog);
        Ok(prog)
    }

    pub fn release(&mut self, gpu: &mut impl Gpu) {
        for prog in self.generic.values() {
            gpu.delete_program(prog.handle);
        }
        for prog in self.lit.values() {
            gpu.delete_program(prog.handle);
        }
        if let Some(prog) = self.texture_color.take() {
            gpu.delete_program(prog.handle);
        }
        if let Some(prog) = self.fog_pass.take() {
            gpu.delete_program(prog.handle);
        }
        if let Some(prog) = self.dlight.take() {
            gpu.delete_program(prog.handle);
        }
        self.generic.clear();
        self.lit.clear();
    }
}

fn bind_sampler(gpu: &mut impl Gpu, program: ProgramHandle, name: &str, unit: i32) {
    let loc = gpu.uniform_location(program, name);
    if loc.is_valid() {
        gpu.uniform_1i(loc, unit);
    }
}

fn compile_program(
    gpu: &mut impl Gpu,
    label: &str,
    defines: &str,
    vs_body: &str,
    fs_body: &str,
) -> Result<CompiledProgram, String> {
    let vs_src = format!("{COMMON_HEADER}{defines}{vs_body}");
    let fs_src = format!("{COMMON_HEADER}{defines}{FS_HEADER}{fs_body}");
    let vs = gpu
        .create_shader(ShaderStage::Vertex, &vs_src)
        .ok_or_else(|| format!("vertex shader compile failed for {label}"))?;
    let fs = match gpu.create_shader(ShaderStage::Fragment, &fs_src) {
        Some(s) => s,
        None => {
            gpu.delete_shader(vs);
            return Err(format!("fragment shader compile failed for {label}"));
        }
    };

    let handle = gpu.create_program();
    gpu.attach_shader(handle, vs);
    gpu.attach_shader(handle, fs);

    gpu.bind_attrib_location(handle, ATTR_POSITION, "attr_Position");
    gpu.bind_attrib_location(handle, ATTR_TEXCOORD, "attr_TexCoord0");
    gpu.bind_attrib_location(handle, ATTR_LIGHTCOORD, "attr_TexCoord1");
    gpu.bind_attrib_location(handle, ATTR_TANGENT, "attr_Tangent");
    gpu.bind_attrib_location(handle, ATTR_NORMAL, "attr_Normal");
    gpu.bind_attrib_location(handle, ATTR_COLOR, "attr_Color");
    gpu.bind_attrib_location(handle, ATTR_LIGHTDIR, "attr_LightDirection");

    let linked = gpu.link_program(handle);
    gpu.detach_shader(handle, vs);
    gpu.detach_shader(handle, fs);
    gpu.delete_shader(vs);
    gpu.delete_shader(fs);
    if !linked {
        gpu.delete_program(handle);
        return Err(format!("program link failed for {label}"));
    }

    let uniforms = Uniforms {
        mvp: gpu.uniform_location(handle, "u_ModelViewProjectionMatrix"),
        model: gpu.uniform_location(handle, "u_ModelMatrix"),
        color: gpu.uniform_location(handle, "u_Color"),
        base_color: gpu.uniform_location(handle, "u_BaseColor"),
        vert_color: gpu.uniform_location(handle, "u_VertColor"),
        color_gen: gpu.uniform_location(handle, "u_ColorGen"),
        alpha_gen: gpu.uniform_location(handle, "u_AlphaGen"),
        alpha_test: gpu.uniform_location(handle, "u_AlphaTest"),
        local_view_origin: gpu.uniform_location(handle, "u_LocalViewOrigin"),
        view_origin: gpu.uniform_location(handle, "u_ViewOrigin"),
        tc_gen: gpu.uniform_location(handle, "u_TCGen0"),
        tc_vec0: gpu.uniform_location(handle, "u_TCGen0Vector0"),
        tc_vec1: gpu.uniform_location(handle, "u_TCGen0Vector1"),
        tex_matrix: [
            gpu.uniform_location(handle, "u_DiffuseTexMatrix0"),
            gpu.uniform_location(handle, "u_DiffuseTexMatrix1"),
            gpu.uniform_location(handle, "u_DiffuseTexMatrix2"),
            gpu.uniform_location(handle, "u_DiffuseTexMatrix3"),
            gpu.uniform_location(handle, "u_DiffuseTexMatrix4"),
            gpu.uniform_location(handle, "u_DiffuseTexMatrix5"),
            gpu.uniform_location(handle, "u_DiffuseTexMatrix6"),
            gpu.uniform_location(handle, "u_DiffuseTexMatrix7"),
        ],
        fog_distance: gpu.uniform_location(handle, "u_FogDistance"),
        fog_depth: gpu.uniform_location(handle, "u_FogDepth"),
        fog_eye_t: gpu.uniform_location(handle, "u_FogEyeT"),
        fog_color_mask: gpu.uniform_location(handle, "u_FogColorMask"),
        ambient_light: gpu.uniform_location(handle, "u_AmbientLight"),
        directed_light: gpu.uniform_location(handle, "u_DirectedLight"),
        model_light_dir: gpu.uniform_location(handle, "u_ModelLightDir"),
        light_origin: gpu.uniform_location(handle, "u_LightOrigin"),
        light_radius: gpu.uniform_location(handle, "u_LightRadius"),
        portal_range: gpu.uniform_location(handle, "u_PortalRange"),
        dlight_info: gpu.uniform_location(handle, "u_DlightInfo"),
        enable_textures: gpu.uniform_location(handle, "u_EnableTextures"),
        normal_scale: gpu.uniform_location(handle, "u_NormalScale"),
        specular_scale: gpu.uniform_location(handle, "u_SpecularScale"),
    };

    Ok(CompiledProgram { handle, uniforms })
}

const COMMON_HEADER: &str = "\
#version 300 es
precision highp float;
#define M_PI 3.14159265358979323846
#define TCGEN_LIGHTMAP 1
#define TCGEN_TEXTURE 2
#define TCGEN_ENVIRONMENT 3
#define TCGEN_VECTOR 5
#define CGEN_LIGHTING_DIFFUSE 9
#define AGEN_SPECULAR 6
#define AGEN_PORTAL 8
";

const FS_HEADER: &str = "\
out vec4 out_Color;
";

const TEXTURE_COLOR_VS: &str = "\
in vec3 attr_Position;
in vec2 attr_TexCoord0;
uniform mat4 u_ModelViewProjectionMatrix;
out vec2 var_Tex;
void main() {
    gl_Position = u_ModelViewProjectionMatrix * vec4(attr_Position, 1.0);
    var_Tex = attr_TexCoord0;
}
";

const TEXTURE_COLOR_FS: &str = "\
uniform sampler2D u_DiffuseMap;
uniform vec4 u_Color;
in vec2 var_Tex;
void main() {
    out_Color = texture(u_DiffuseMap, var_Tex) * u_Color;
}
";

const GENERIC_VS: &str = "\
in vec3 attr_Position;
in vec2 attr_TexCoord0;
in vec2 attr_TexCoord1;
in vec3 attr_Normal;
in vec4 attr_Color;

uniform mat4 u_ModelViewProjectionMatrix;
uniform vec4 u_BaseColor;
uniform vec4 u_VertColor;

#ifdef USE_TCGEN
uniform int u_TCGen0;
uniform vec3 u_TCGen0Vector0;
uniform vec3 u_TCGen0Vector1;
#endif

#if defined(USE_TCGEN) || defined(USE_RGBAGEN)
uniform vec3 u_LocalViewOrigin;
#endif

#ifdef USE_TCMOD
uniform vec4 u_DiffuseTexMatrix0;
uniform vec4 u_DiffuseTexMatrix1;
uniform vec4 u_DiffuseTexMatrix2;
uniform vec4 u_DiffuseTexMatrix3;
uniform vec4 u_DiffuseTexMatrix4;
uniform vec4 u_DiffuseTexMatrix5;
uniform vec4 u_DiffuseTexMatrix6;
uniform vec4 u_DiffuseTexMatrix7;
#endif

#ifdef USE_RGBAGEN
uniform int u_ColorGen;
uniform int u_AlphaGen;
uniform vec3 u_AmbientLight;
uniform vec3 u_DirectedLight;
uniform vec3 u_ModelLightDir;
uniform float u_PortalRange;
#endif

#ifdef USE_FOG
uniform vec4 u_FogDistance;
uniform vec4 u_FogDepth;
uniform float u_FogEyeT;
uniform vec4 u_FogColorMask;
#endif

out vec2 var_DiffuseTex;
out vec4 var_Color;

#ifdef USE_TCGEN
vec2 genTexCoords(vec3 pos, vec3 nrm) {
    if (u_TCGen0 == TCGEN_LIGHTMAP) {
        return attr_TexCoord1;
    } else if (u_TCGen0 == TCGEN_ENVIRONMENT) {
        vec3 viewer = normalize(u_LocalViewOrigin - pos);
        vec2 r = reflect(viewer, nrm).yz;
        return vec2(r.x * -0.5 + 0.5, r.y * 0.5 + 0.5);
    } else if (u_TCGen0 == TCGEN_VECTOR) {
        return vec2(dot(pos, u_TCGen0Vector0), dot(pos, u_TCGen0Vector1));
    }
    return attr_TexCoord0;
}
#endif

#ifdef USE_TCMOD
vec2 applyTexMod(vec2 st, vec3 pos, vec4 m0, vec4 m1) {
    vec2 offsetPos = vec2(pos.x + pos.z, pos.y);
    vec2 outSt = vec2(st.x * m0.x + st.y * m0.y + m0.z,
                      st.x * m1.x + st.y * m1.y + m1.z);
    outSt += m0.w * sin(offsetPos * (2.0 * M_PI / 1024.0) + vec2(m1.w * 2.0 * M_PI));
    return outSt;
}
#endif

#ifdef USE_FOG
float calcFog(vec3 pos) {
    float s = dot(vec4(pos, 1.0), u_FogDistance) * 8.0;
    float t = dot(vec4(pos, 1.0), u_FogDepth);
    float eyeOutside = float(u_FogEyeT < 0.0);
    float fogged = float(t >= eyeOutside);
    t += 1e-6;
    t *= fogged / (t - u_FogEyeT * eyeOutside);
    return s * t;
}
#endif

void main() {
    vec3 pos = attr_Position;
    vec3 nrm = attr_Normal;
    gl_Position = u_ModelViewProjectionMatrix * vec4(pos, 1.0);

#ifdef USE_TCGEN
    vec2 tex = genTexCoords(pos, nrm);
#else
    vec2 tex = attr_TexCoord0;
#endif

#ifdef USE_TCMOD
    tex = applyTexMod(tex, pos, u_DiffuseTexMatrix0, u_DiffuseTexMatrix1);
    tex = applyTexMod(tex, pos, u_DiffuseTexMatrix2, u_DiffuseTexMatrix3);
    tex = applyTexMod(tex, pos, u_DiffuseTexMatrix4, u_DiffuseTexMatrix5);
    tex = applyTexMod(tex, pos, u_DiffuseTexMatrix6, u_DiffuseTexMatrix7);
#endif
    var_DiffuseTex = tex;

    vec4 color = u_VertColor * attr_Color + u_BaseColor;
#ifdef USE_RGBAGEN
    if (u_ColorGen == CGEN_LIGHTING_DIFFUSE) {
        float incoming = clamp(dot(nrm, u_ModelLightDir), 0.0, 1.0);
        color.rgb = clamp(u_DirectedLight * incoming + u_AmbientLight, 0.0, 1.0);
    }
    vec3 viewer = u_LocalViewOrigin - pos;
    if (u_AlphaGen == AGEN_SPECULAR) {
        vec3 lightDir = normalize(vec3(-960.0, 1980.0, 96.0) - pos);
        vec3 reflected = -reflect(lightDir, nrm);
        float s = clamp(dot(reflected, normalize(viewer)), 0.0, 1.0);
        s *= s;
        color.a = s * s;
    } else if (u_AlphaGen == AGEN_PORTAL) {
        color.a = clamp(length(viewer) / u_PortalRange, 0.0, 1.0);
    }
#endif

#ifdef USE_FOG
    color *= vec4(1.0) - u_FogColorMask * sqrt(clamp(calcFog(pos), 0.0, 1.0));
#endif
    var_Color = color;
}
";

const GENERIC_FS: &str = "\
uniform sampler2D u_DiffuseMap;
uniform int u_AlphaTest;
in vec2 var_DiffuseTex;
in vec4 var_Color;

void main() {
    vec4 color = texture(u_DiffuseMap, var_DiffuseTex);
    float alpha = color.a * var_Color.a;
    if (u_AlphaTest == 1) {
        if (alpha == 0.0) discard;
    } else if (u_AlphaTest == 2) {
        if (alpha >= 0.5) discard;
    } else if (u_AlphaTest == 3) {
        if (alpha < 0.5) discard;
    }
    out_Color = vec4(color.rgb * var_Color.rgb, alpha);
}
";

const LIGHTALL_VS: &str = "\
in vec3 attr_Position;
in vec2 attr_TexCoord0;
in vec2 attr_TexCoord1;
in vec4 attr_Tangent;
in vec3 attr_Normal;
in vec4 attr_Color;
in vec3 attr_LightDirection;

uniform mat4 u_ModelViewProjectionMatrix;
uniform mat4 u_ModelMatrix;
uniform vec4 u_BaseColor;
uniform vec4 u_VertColor;
uniform vec3 u_LocalViewOrigin;
uniform vec3 u_ViewOrigin;

#ifdef USE_TCGEN
uniform int u_TCGen0;
uniform vec3 u_TCGen0Vector0;
uniform vec3 u_TCGen0Vector1;
#endif

#ifdef USE_TCMOD
uniform vec4 u_DiffuseTexMatrix0;
uniform vec4 u_DiffuseTexMatrix1;
uniform vec4 u_DiffuseTexMatrix2;
uniform vec4 u_DiffuseTexMatrix3;
uniform vec4 u_DiffuseTexMatrix4;
uniform vec4 u_DiffuseTexMatrix5;
uniform vec4 u_DiffuseTexMatrix6;
uniform vec4 u_DiffuseTexMatrix7;
#endif

#ifdef USE_DELUXEMAP
uniform vec4 u_EnableTextures;
#endif

#ifdef USE_LIGHT_VECTOR
uniform vec3 u_AmbientLight;
uniform vec3 u_DirectedLight;
uniform vec4 u_LightOrigin;
uniform float u_LightRadius;
#endif

#ifdef USE_FOG
uniform vec4 u_FogDistance;
uniform vec4 u_FogDepth;
uniform float u_FogEyeT;
uniform vec4 u_FogColorMask;
#endif

out vec4 var_TexCoords;
out vec4 var_Color;
#if defined(USE_LIGHT_VECTOR) && !defined(USE_FAST_LIGHT)
out vec4 var_ColorAmbient;
#endif
#if defined(USE_LIGHT) && !defined(USE_FAST_LIGHT)
out vec4 var_Normal;
out vec4 var_Tangent;
out vec4 var_Bitangent;
out vec4 var_LightDir;
#endif

#ifdef USE_TCGEN
vec2 genTexCoords(vec3 pos, vec3 nrm) {
    if (u_TCGen0 == TCGEN_LIGHTMAP) {
        return attr_TexCoord1;
    } else if (u_TCGen0 == TCGEN_ENVIRONMENT) {
        vec3 viewer = normalize(u_LocalViewOrigin - pos);
        vec2 r = reflect(viewer, nrm).yz;
        return vec2(r.x * -0.5 + 0.5, r.y * 0.5 + 0.5);
    } else if (u_TCGen0 == TCGEN_VECTOR) {
        return vec2(dot(pos, u_TCGen0Vector0), dot(pos, u_TCGen0Vector1));
    }
    return attr_TexCoord0;
}
#endif

#ifdef USE_TCMOD
vec2 applyTexMod(vec2 st, vec3 pos, vec4 m0, vec4 m1) {
    vec2 offsetPos = vec2(pos.x + pos.z, pos.y);
    vec2 outSt = vec2(st.x * m0.x + st.y * m0.y + m0.z,
                      st.x * m1.x + st.y * m1.y + m1.z);
    outSt += m0.w * sin(offsetPos * (2.0 * M_PI / 1024.0) + vec2(m1.w * 2.0 * M_PI));
    return outSt;
}
#endif

float calcLightAttenuation(float point, float normDist) {
    float attenuation = (0.5 * normDist - 1.5) * point + 1.0;
    return clamp(attenuation, 0.0, 1.0);
}

#ifdef USE_FOG
float calcFog(vec3 pos) {
    float s = dot(vec4(pos, 1.0), u_FogDistance) * 8.0;
    float t = dot(vec4(pos, 1.0), u_FogDepth);
    float eyeOutside = float(u_FogEyeT < 0.0);
    float fogged = float(t >= eyeOutside);
    t += 1e-6;
    t *= fogged / (t - u_FogEyeT * eyeOutside);
    return s * t;
}
#endif

void main() {
    vec3 pos = attr_Position;
    vec3 nrm = attr_Normal;
    gl_Position = u_ModelViewProjectionMatrix * vec4(pos, 1.0);

#ifdef USE_TCGEN
    vec2 tex = genTexCoords(pos, nrm);
#else
    vec2 tex = attr_TexCoord0;
#endif

#ifdef USE_TCMOD
    tex = applyTexMod(tex, pos, u_DiffuseTexMatrix0, u_DiffuseTexMatrix1);
    tex = applyTexMod(tex, pos, u_DiffuseTexMatrix2, u_DiffuseTexMatrix3);
    tex = applyTexMod(tex, pos, u_DiffuseTexMatrix4, u_DiffuseTexMatrix5);
    tex = applyTexMod(tex, pos, u_DiffuseTexMatrix6, u_DiffuseTexMatrix7);
#endif
    var_TexCoords = vec4(tex, attr_TexCoord1);

    vec3 worldPos = (u_ModelMatrix * vec4(pos, 1.0)).xyz;
    vec3 worldNrm = (u_ModelMatrix * vec4(nrm, 0.0)).xyz;

    vec4 color = u_VertColor * attr_Color + u_BaseColor;
#ifdef USE_FOG
    color *= vec4(1.0) - u_FogColorMask * sqrt(clamp(calcFog(pos), 0.0, 1.0));
#endif

#ifdef USE_LIGHT_VECTOR
    vec3 L = u_LightOrigin.xyz - worldPos * u_LightOrigin.w;
  #ifdef USE_FAST_LIGHT
    float sqrDist = max(dot(L, L), 1e-8);
    float nl = clamp(dot(normalize(worldNrm), L) / sqrt(sqrDist), 0.0, 1.0);
    float att = calcLightAttenuation(u_LightOrigin.w, u_LightRadius * u_LightRadius / sqrDist);
    color.rgb *= u_DirectedLight * (att * nl) + u_AmbientLight;
  #else
    var_ColorAmbient = vec4(color.rgb * u_AmbientLight, color.a);
    color.rgb *= u_DirectedLight;
    var_LightDir = vec4(L, u_LightRadius * u_LightRadius * u_LightOrigin.w);
  #endif
#elif defined(USE_LIGHT) && !defined(USE_FAST_LIGHT)
    vec3 L = (u_ModelMatrix * vec4(attr_LightDirection, 0.0)).xyz;
    var_LightDir = vec4(L, 0.0);
#endif

#if defined(USE_LIGHT) && !defined(USE_FAST_LIGHT)
  #ifdef USE_DELUXEMAP
    var_LightDir -= u_EnableTextures.y * var_LightDir;
  #endif
    vec3 worldTan = (u_ModelMatrix * vec4(attr_Tangent.xyz, 0.0)).xyz;
    vec3 worldBit = cross(worldNrm, worldTan) * attr_Tangent.w;
    vec3 viewDir = u_ViewOrigin - worldPos;
    var_Normal = vec4(worldNrm, viewDir.x);
    var_Tangent = vec4(worldTan, viewDir.y);
    var_Bitangent = vec4(worldBit, viewDir.z);
#endif

    var_Color = color;
}
";

const LIGHTALL_FS: &str = "\
uniform sampler2D u_DiffuseMap;
uniform sampler2D u_LightMap;
uniform sampler2D u_NormalMap;
uniform sampler2D u_DeluxeMap;
uniform sampler2D u_SpecularMap;
uniform vec4 u_EnableTextures;
uniform vec4 u_NormalScale;
uniform vec4 u_SpecularScale;
uniform int u_AlphaTest;

in vec4 var_TexCoords;
in vec4 var_Color;
#if defined(USE_LIGHT_VECTOR) && !defined(USE_FAST_LIGHT)
in vec4 var_ColorAmbient;
#endif
#if defined(USE_LIGHT) && !defined(USE_FAST_LIGHT)
in vec4 var_Normal;
in vec4 var_Tangent;
in vec4 var_Bitangent;
in vec4 var_LightDir;
#endif

float calcLightAttenuation(float point, float normDist) {
    float attenuation = (0.5 * normDist - 1.5) * point + 1.0;
    return clamp(attenuation, 0.0, 1.0);
}

vec3 calcSpecular(vec3 specular, float nh, float eh, float roughness) {
    float rr = roughness * roughness;
    float rrrr = rr * rr;
    float d = (nh * nh) * (rrrr - 1.0) + 1.0;
    float v = (eh * eh) * (roughness + 0.5) + 1e-8;
    return specular * (rrrr / (4.0 * d * d * v));
}

void main() {
    vec4 diffuse = texture(u_DiffuseMap, var_TexCoords.xy);
    float alpha = diffuse.a * var_Color.a;
    if (u_AlphaTest == 1) {
        if (alpha == 0.0) discard;
    } else if (u_AlphaTest == 2) {
        if (alpha >= 0.5) discard;
    } else if (u_AlphaTest == 3) {
        if (alpha < 0.5) discard;
    }

    vec3 lightColor = var_Color.rgb;
#ifdef USE_LIGHTMAP
    lightColor *= texture(u_LightMap, var_TexCoords.zw).rgb;
#endif

#if defined(USE_LIGHT) && !defined(USE_FAST_LIGHT)
    vec3 surfNormal = (!gl_FrontFacing ? var_Normal.xyz : -var_Normal.xyz);
    mat3 tbn = mat3(var_Tangent.xyz, var_Bitangent.xyz, surfNormal);
    vec3 E = normalize(vec3(var_Normal.w, var_Tangent.w, var_Bitangent.w));

    vec3 L = var_LightDir.xyz;
  #ifdef USE_DELUXEMAP
    L += (texture(u_DeluxeMap, var_TexCoords.zw).xyz - vec3(0.5)) * u_EnableTextures.y;
  #endif
    float sqrDist = max(dot(L, L), 1e-8);
    L /= sqrt(sqrDist);

  #ifdef USE_LIGHT_VECTOR
    float attenuation = calcLightAttenuation(float(var_LightDir.w > 0.0), var_LightDir.w / sqrDist);
  #else
    float attenuation = 1.0;
  #endif

    vec3 N = surfNormal;
  #ifdef USE_NORMALMAP
    if (u_EnableTextures.x > 0.5) {
        vec3 mapN;
        mapN.xy = (texture(u_NormalMap, var_TexCoords.xy).rg - vec2(0.5)) * u_NormalScale.xy;
        mapN.z = sqrt(clamp(0.25 - mapN.x * mapN.x - mapN.y * mapN.y, 0.0, 1.0));
        N = tbn * mapN;
    }
  #endif
    N = normalize(N);

  #ifndef USE_LIGHT_VECTOR
    vec3 ambientColor = lightColor;
    float surfNL = clamp(dot(surfNormal, L), 0.0, 1.0);
    lightColor *= 0.75;
    lightColor /= max(surfNL, 0.25);
    ambientColor = max(ambientColor - lightColor * surfNL, vec3(0.0));
  #else
    vec3 ambientColor = var_ColorAmbient.rgb;
  #endif

    float nl = clamp(dot(N, L), 0.0, 1.0);
    vec3 H = normalize(L + E);
    float eh = clamp(dot(E, H), 0.0, 1.0);
    float nh = clamp(dot(N, H), 0.0, 1.0);

    vec4 specular = vec4(1.0);
  #ifdef USE_SPECULARMAP
    if (u_EnableTextures.z > 0.5) {
        specular = texture(u_SpecularMap, var_TexCoords.xy);
    }
  #endif
    specular *= u_SpecularScale;
    float gloss = specular.a;
    diffuse.rgb *= vec3(1.0) - specular.rgb;

    float roughness = 1.0 - gloss;
    vec3 reflectance = diffuse.rgb;
  #ifdef USE_LIGHT_VECTOR
    reflectance += calcSpecular(specular.rgb, nh, eh, roughness) * 0.3;
  #else
    reflectance += calcSpecular(specular.rgb, nh, eh, pow(max(roughness, 1e-4), 0.3));
  #endif

    out_Color = vec4(lightColor * reflectance * (attenuation * nl) + ambientColor * diffuse.rgb, alpha);
#else
    out_Color = vec4(diffuse.rgb * lightColor, alpha);
#endif
}
";

const FOGPASS_VS: &str = "\
in vec3 attr_Position;
uniform mat4 u_ModelViewProjectionMatrix;
uniform vec4 u_FogDistance;
uniform vec4 u_FogDepth;
uniform float u_FogEyeT;
out float var_Scale;

void main() {
    gl_Position = u_ModelViewProjectionMatrix * vec4(attr_Position, 1.0);
    float s = dot(vec4(attr_Position, 1.0), u_FogDistance) * 8.0;
    float t = dot(vec4(attr_Position, 1.0), u_FogDepth);
    float eyeOutside = float(u_FogEyeT < 0.0);
    float fogged = float(t >= eyeOutside);
    t += 1e-6;
    t *= fogged / (t - u_FogEyeT * eyeOutside);
    var_Scale = s * t;
}
";

const FOGPASS_FS: &str = "\
uniform vec4 u_Color;
in float var_Scale;
void main() {
    out_Color = vec4(u_Color.rgb, u_Color.a * sqrt(clamp(var_Scale, 0.0, 1.0)));
}
";

const DLIGHT_VS: &str = "\
in vec3 attr_Position;
in vec3 attr_Normal;
uniform mat4 u_ModelViewProjectionMatrix;
uniform vec4 u_DlightInfo;
uniform vec4 u_Color;
out vec2 var_Tex1;
out vec4 var_Color;

void main() {
    gl_Position = u_ModelViewProjectionMatrix * vec4(attr_Position, 1.0);
    vec3 dist = u_DlightInfo.xyz - attr_Position;
    var_Tex1 = dist.xy * u_DlightInfo.a + vec2(0.5);
    float dlightmod = step(0.0, dot(dist, attr_Normal));
    dlightmod *= clamp(2.0 * (1.0 - abs(dist.z) * u_DlightInfo.a), 0.0, 1.0);
    var_Color = u_Color * dlightmod;
}
";

const DLIGHT_FS: &str = "\
uniform sampler2D u_DiffuseMap;
uniform int u_AlphaTest;
in vec2 var_Tex1;
in vec4 var_Color;
void main() {
    vec4 color = texture(u_DiffuseMap, var_Tex1);
    float alpha = color.a * var_Color.a;
    if (u_AlphaTest == 1 && alpha == 0.0) discard;
    out_Color = vec4(color.rgb * var_Color.rgb, alpha);
}
";
