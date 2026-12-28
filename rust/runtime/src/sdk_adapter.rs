//! QVM adapters behind the Tier 0 module traits: the
//! dispatch inversion. Each adapter owns a QVM guest and
//! implements `GameModule`, `CgameModule`, or `UiModule`;
//! when the guest traps, the bridge sink decodes the word
//! frame into the same typed host methods a native module
//! calls, and writes answers back into guest memory under
//! the stock buffer rules. QVM-only quirks stay here:
//! masked addressing, `VMA(0)` as null, string buffer fill
//! rules, `LocateGameData` layout, math and memory traps
//! answered adapter-locally, and the legacy surfaces
//! (botlib, script tokenizer, retail UI protocols) routed
//! whole to the legacy sub-traits.
//!
//! Raw QVM observation for harness transcripts, trap
//! ledgers, and guest memory hashing lives here at Tier 2
//! (`AdapterObserver`) rather than on Tier 0 module traits,
//! because native SDK modules have neither raw trap frames
//! nor linear guest memory.
//!
//! The product composition still drives the legacy hosts
//! directly; these adapters are the module-trait face of
//! the same guests, proven against recording hosts in
//! tests. Wiring composition to drive composed modules
//! through typed host execution is the named remainder in
//! the campaign cutover (#102 / #117 fold-in), because
//! typed execution over the server and client hosts is its
//! own cutover and must not be faked by encoding typed
//! calls back into word frames.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use cgame_api::{CgameAnswer, CgameCall as SdkCgameCall, CgameHost, CgameModule, StereoFrame};
use game_api::{
    GameAnswer as SdkGameAnswer, GameCall as SdkGameCall, GameHost, GameModule, NativeWorld,
    WorldEntities,
};
use sdk_types::{
    Cinematic, ExecMode, FontInfo, GlConfig, HostStep, LegacyStep, LegacyTrap, MAX_NESTED_DEPTH,
    ModuleFault, RealTime, RefEntity, SceneView, Seat,
};
use server::{EntityFields, GuestEntities, GuestLayout, PlayerLayout};
use ui_api::{UiAnswer, UiCall as SdkUiCall, UiHost, UiModule};

use crate::client_host::cgame::{CgameCall, CgameGuest, CgameTrapSink, CgameTrapStep, QvmCgame};
use crate::client_host::ui::{QvmUi, UiCall, UiGuest, UiTrapSink, UiTrapStep};
use crate::output::Fault;
use crate::server_host::{
    BufferFill, Game, GameAnswer, GameCall, GuestAccess, QvmGame, Trap, TrapSink, TrapStep,
};

/// Raw QVM observation hook on the Tier 2 QVM adapters.
///
/// Harness transcripts, sound/trap ledgers, and guest memory
/// hashing attach here when OpenArena runs through
/// `Qvm*Adapter`. Kept at Tier 2 rather than on Tier 0
/// `GameModule`/`CgameModule`/`UiModule` so native SDK games
/// never see raw QVM trap frames or linear guest memory.
pub trait AdapterObserver {
    fn on_load(&mut self, guest: &[u8]);
    fn before_call(&mut self, export: i32, args: &[i32], depth: usize, guest: &[u8]);
    fn after_call(&mut self, export: i32, ret: i32, depth: usize, guest: &[u8]);
    fn before_trap(&mut self, trap: &Trap, guest: &[u8]);
    fn after_trap(&mut self, trap: &Trap, ret: i32, guest: &[u8]);
}

fn fault(fault: ModuleFault) -> Fault {
    if fault.is_fatal() {
        Fault::Fatal(String::from(fault.message()))
    } else {
        Fault::Drop(String::from(fault.message()))
    }
}

fn module_fault(fault: Fault) -> ModuleFault {
    match fault {
        Fault::Fatal(message) => ModuleFault::fatal(message),
        Fault::Drop(message) => ModuleFault::drop(message),
    }
}

fn text(guest: &dyn GuestAccess, address: i32) -> String {
    if address == 0 {
        return String::new();
    }
    String::from_utf8_lossy(&guest.string(address as u32)).into_owned()
}

fn parse_exec_mode(raw: i32) -> Result<ExecMode, Fault> {
    match raw {
        0 => Ok(ExecMode::Now),
        1 => Ok(ExecMode::Insert),
        2 => Ok(ExecMode::Append),
        _ => Err(Fault::Fatal(String::from(
            "Cbuf_ExecuteText: bad exec_when",
        ))),
    }
}

/// Tokenize a server command line using stock `Cmd_TokenizeString`
/// quoting rules (matching `client_host/cgame.rs:tokenize`).
fn tokenize_command(command: &str) -> Vec<String> {
    let bytes = command.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i] <= b' ' {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i] == b'"' {
            i += 1;
            let start = i;
            while i < bytes.len() && bytes[i] != b'"' {
                i += 1;
            }
            out.push(String::from_utf8_lossy(&bytes[start..i]).into_owned());
            if i < bytes.len() {
                i += 1;
            }
        } else {
            let start = i;
            while i < bytes.len() && bytes[i] > b' ' {
                i += 1;
            }
            out.push(String::from_utf8_lossy(&bytes[start..i]).into_owned());
        }
    }
    out
}

fn write_cvar_copy(
    guest: &mut dyn GuestAccess,
    at: u32,
    handle: i32,
    value: &sdk_types::CvarValue,
) {
    // vmCvar_t layout: handle 0, modificationCount 4,
    // value 8, integer 12, string 16 (272 bytes).
    guest.set_word(at, handle);
    guest.set_word(at.wrapping_add(4), value.modification_count);
    guest.set_float(at.wrapping_add(8), value.value);
    guest.set_word(at.wrapping_add(12), value.integer);
    guest.write_buffer(
        at.wrapping_add(16),
        256,
        value.string.as_bytes(),
        BufferFill::Strncpyz,
    );
}

fn write_trace(guest: &mut dyn GuestAccess, at: u32, trace: &sdk_types::Trace) {
    // trace_t (56 bytes): allsolid 0, startsolid 4, fraction 8,
    // endpos 12, plane normal 24, dist 36, type 40, signbits 41,
    // pad[2] 42..44, surfaceFlags 44, contents 48, entityNum 52.
    guest.set_word(at, i32::from(trace.all_solid));
    guest.set_word(at.wrapping_add(4), i32::from(trace.start_solid));
    guest.set_float(at.wrapping_add(8), trace.fraction);
    guest.set_vec3(at.wrapping_add(12), trace.end);
    guest.set_vec3(at.wrapping_add(24), trace.plane_normal);
    guest.set_float(at.wrapping_add(36), trace.plane_dist);
    guest.set_byte(at.wrapping_add(40), trace.plane_type);
    guest.set_byte(at.wrapping_add(41), trace.plane_signbits);
    guest.set_byte(at.wrapping_add(42), 0);
    guest.set_byte(at.wrapping_add(43), 0);
    guest.set_word(at.wrapping_add(44), trace.surface_flags);
    guest.set_word(at.wrapping_add(48), trace.contents);
    guest.set_word(at.wrapping_add(52), trace.entity);
}

fn write_usercmd(guest: &mut dyn GuestAccess, at: u32, cmd: &sdk_types::UserCmd) {
    guest.set_word(at, cmd.server_time);
    for (i, angle) in cmd.angles.iter().enumerate() {
        guest.set_word(at.wrapping_add(4 + 4 * i as u32), *angle);
    }
    guest.set_word(at.wrapping_add(16), cmd.buttons);
    guest.set_byte(at.wrapping_add(20), cmd.weapon);
    guest.set_byte(at.wrapping_add(21), cmd.forward as u8);
    guest.set_byte(at.wrapping_add(22), cmd.right as u8);
    guest.set_byte(at.wrapping_add(23), cmd.up as u8);
}

/// Write `qtime_t` (9 i32 words) when `at != 0` (`VMA(0)` is NULL)
/// and return the epoch seconds, matching `Com_RealTime`.
fn write_real_time(guest: &mut dyn GuestAccess, at: i32, rt: &RealTime) -> i32 {
    if at != 0 {
        let base = at as u32;
        for (i, field) in rt.fields().iter().enumerate() {
            guest.set_word(base.wrapping_add(4 * i as u32), *field);
        }
    }
    rt.seconds
}

/// Write full `glconfig_t` (11332 bytes, `tr_types.h`).
fn write_gl_config(guest: &mut dyn GuestAccess, at: u32, config: &GlConfig) {
    guest.write_buffer(
        at,
        1024,
        config.renderer_string.as_bytes(),
        BufferFill::Strncpyz,
    );
    guest.write_buffer(
        at.wrapping_add(1024),
        1024,
        config.vendor_string.as_bytes(),
        BufferFill::Strncpyz,
    );
    guest.write_buffer(
        at.wrapping_add(2048),
        1024,
        config.version_string.as_bytes(),
        BufferFill::Strncpyz,
    );
    guest.write_buffer(
        at.wrapping_add(3072),
        8192,
        config.extensions_string.as_bytes(),
        BufferFill::Strncpyz,
    );
    guest.set_word(at.wrapping_add(11264), config.max_texture_size);
    guest.set_word(at.wrapping_add(11268), config.num_texture_units);
    guest.set_word(at.wrapping_add(11272), config.color_bits);
    guest.set_word(at.wrapping_add(11276), config.depth_bits);
    guest.set_word(at.wrapping_add(11280), config.stencil_bits);
    guest.set_word(at.wrapping_add(11284), config.driver_type);
    guest.set_word(at.wrapping_add(11288), config.hardware_type);
    guest.set_word(
        at.wrapping_add(11292),
        i32::from(config.device_supports_gamma),
    );
    guest.set_word(at.wrapping_add(11296), config.texture_compression);
    guest.set_word(
        at.wrapping_add(11300),
        i32::from(config.texture_env_add_available),
    );
    guest.set_word(at.wrapping_add(11304), config.vid_width);
    guest.set_word(at.wrapping_add(11308), config.vid_height);
    guest.set_float(at.wrapping_add(11312), config.window_aspect);
    guest.set_word(at.wrapping_add(11316), config.display_frequency);
    guest.set_word(at.wrapping_add(11320), i32::from(config.is_fullscreen));
    guest.set_word(at.wrapping_add(11324), i32::from(config.stereo_enabled));
    guest.set_word(at.wrapping_add(11328), i32::from(config.smp_active));
}

/// Write full `fontInfo_t`: 256 `glyphInfo_t` entries (80 bytes each)
/// followed by `glyphScale` (f32) and `name[64]`.
fn write_font_info(guest: &mut dyn GuestAccess, at: u32, font: &FontInfo) {
    for (i, glyph) in font.glyphs.iter().enumerate() {
        let g = at.wrapping_add((i * 80) as u32);
        guest.set_word(g, glyph.height);
        guest.set_word(g.wrapping_add(4), glyph.top);
        guest.set_word(g.wrapping_add(8), glyph.bottom);
        guest.set_word(g.wrapping_add(12), glyph.pitch);
        guest.set_word(g.wrapping_add(16), glyph.x_skip);
        guest.set_word(g.wrapping_add(20), glyph.image_width);
        guest.set_word(g.wrapping_add(24), glyph.image_height);
        guest.set_float(g.wrapping_add(28), glyph.s);
        guest.set_float(g.wrapping_add(32), glyph.t);
        guest.set_float(g.wrapping_add(36), glyph.s2);
        guest.set_float(g.wrapping_add(40), glyph.t2);
        guest.set_word(g.wrapping_add(44), glyph.glyph.raw());
        guest.write_bytes(g.wrapping_add(48), &glyph.shader_name);
    }
    let tail = at.wrapping_add((sdk_types::GLYPHS_PER_FONT * 80) as u32);
    guest.set_float(tail, font.glyph_scale);
    guest.write_bytes(tail.wrapping_add(4), &font.name);
}

/// Parse full `refEntity_t` (140 bytes, `tr_types.h`).
fn parse_ref_entity(guest: &dyn GuestAccess, at: u32) -> RefEntity {
    let mut shader_rgba = [0u8; 4];
    guest.bytes(at.wrapping_add(116), &mut shader_rgba);
    RefEntity {
        re_type: guest.word(at),
        renderfx: guest.word(at.wrapping_add(4)),
        model: sdk_types::ModelHandle::from_raw(guest.word(at.wrapping_add(8))),
        lighting_origin: guest.vec3(at.wrapping_add(12)),
        shadow_plane: guest.float(at.wrapping_add(24)),
        axis: [
            guest.vec3(at.wrapping_add(28)),
            guest.vec3(at.wrapping_add(40)),
            guest.vec3(at.wrapping_add(52)),
        ],
        non_normalized_axes: guest.word(at.wrapping_add(64)) != 0,
        origin: guest.vec3(at.wrapping_add(68)),
        frame: guest.word(at.wrapping_add(80)),
        old_origin: guest.vec3(at.wrapping_add(84)),
        old_frame: guest.word(at.wrapping_add(96)),
        backlerp: guest.float(at.wrapping_add(100)),
        skin_num: guest.word(at.wrapping_add(104)),
        skin: sdk_types::SkinHandle::from_raw(guest.word(at.wrapping_add(108))),
        custom_shader: sdk_types::ShaderHandle::from_raw(guest.word(at.wrapping_add(112))),
        shader_rgba,
        shader_tex_coord: [
            guest.float(at.wrapping_add(120)),
            guest.float(at.wrapping_add(124)),
        ],
        shader_time: guest.float(at.wrapping_add(128)),
        radius: guest.float(at.wrapping_add(132)),
        rotation: guest.float(at.wrapping_add(136)),
    }
}

/// Parse full `refdef_t` (368 bytes, `tr_types.h`).
fn parse_ref_def(guest: &dyn GuestAccess, at: u32) -> SceneView {
    let mut areamask = [0u8; 32];
    guest.bytes(at.wrapping_add(80), &mut areamask);
    let mut text = [[0u8; 32]; 8];
    for (i, row) in text.iter_mut().enumerate() {
        guest.bytes(at.wrapping_add(112 + (i * 32) as u32), row);
    }
    SceneView {
        x: guest.word(at),
        y: guest.word(at.wrapping_add(4)),
        width: guest.word(at.wrapping_add(8)),
        height: guest.word(at.wrapping_add(12)),
        fov: [
            guest.float(at.wrapping_add(16)),
            guest.float(at.wrapping_add(20)),
        ],
        origin: guest.vec3(at.wrapping_add(24)),
        axis: [
            guest.vec3(at.wrapping_add(36)),
            guest.vec3(at.wrapping_add(48)),
            guest.vec3(at.wrapping_add(60)),
        ],
        time_ms: guest.word(at.wrapping_add(72)),
        rdflags: guest.word(at.wrapping_add(76)),
        areamask,
        text,
    }
}

/// SnapVector rounding: nearest integer, halves away
/// from zero, as the stock trap's rint-style answer.
fn snap_component(value: f32) -> f32 {
    if value >= 0.0 {
        math::floor_f32(value + 0.5)
    } else {
        math::ceil_f32(value - 0.5)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MathTrapMode {
    Game,
    Cgame,
    Ui,
}

/// Adapter-local math and memory traps: the guest has no
/// standard library, so these never reach a host trait.
/// Answers use the one deterministic math crate, as slice
/// 0 unified them. `mode` selects the stock trap numbering:
/// - `Game`: 100..=111 (matrix, angle vectors, perpendicular,
///   floor, ceil at 107..=111)
/// - `Cgame`: 100..=108 (floor, ceil at 107..=108) + 111 (acos)
/// - `Ui`: 100..=108 (floor, ceil at 107..=108); trap 111 is
///   invalid in UI (`cl_ui.c`).
fn math_mem_trap(trap: &Trap, guest: &mut dyn GuestAccess, mode: MathTrapMode) -> Option<i32> {
    let f = |n: usize| trap.float_arg(n);
    let bits = |value: f32| value.to_bits() as i32;
    let is_game = mode == MathTrapMode::Game;
    Some(match trap.number {
        100 => {
            let (at, value, count) = (trap.arg(1) as u32, trap.arg(2) as u8, trap.arg(3).max(0));
            for i in 0..count as u32 {
                guest.set_byte(at.wrapping_add(i), value);
            }
            0
        }
        101 => {
            // Forward copy, overlapping included, as the
            // stock trap copies byte by byte.
            let (dst, src, count) = (trap.arg(1) as u32, trap.arg(2) as u32, trap.arg(3).max(0));
            for i in 0..count as u32 {
                let byte = guest.byte(src.wrapping_add(i));
                guest.set_byte(dst.wrapping_add(i), byte);
            }
            0
        }
        102 => {
            // Stock TRAP_STRNCPY / CG_STRNCPY / UI_STRNCPY
            // (`sv_game.c:822`, `cl_cgame.c:717`, `cl_ui.c:1007`):
            // C `strncpy` copies up to NUL and zero-pads the
            // remainder up to `len` (without forcing a trailing
            // NUL when `src` has >= `len` non-NUL bytes), and
            // returns `args[1]` (dest).
            let (dst, src, len) = (trap.arg(1) as u32, trap.arg(2) as u32, trap.arg(3));
            let mut ended = false;
            for i in 0..len.max(0) as u32 {
                let byte = if ended {
                    0
                } else {
                    guest.byte(src.wrapping_add(i))
                };
                if byte == 0 {
                    ended = true;
                }
                guest.set_byte(dst.wrapping_add(i), byte);
            }
            trap.arg(1)
        }
        103 => bits(math::sin_f64(f64::from(f(1))) as f32),
        104 => bits(math::cos_f64(f64::from(f(1))) as f32),
        105 => bits(math::atan2_f64(f64::from(f(1)), f64::from(f(2))) as f32),
        106 => bits(math::sqrt_f32(f(1))),
        107 if is_game => {
            let read = |guest: &dyn GuestAccess, at: u32| -> [[f32; 3]; 3] {
                core::array::from_fn(|row| {
                    core::array::from_fn(|col| {
                        guest.float(at.wrapping_add((row * 3 + col) as u32 * 4))
                    })
                })
            };
            let a = read(guest, trap.arg(1) as u32);
            let b = read(guest, trap.arg(2) as u32);
            let out = trap.arg(3) as u32;
            for (row, a_row) in a.iter().enumerate() {
                for col in 0..3 {
                    let value = a_row[0] * b[0][col] + a_row[1] * b[1][col] + a_row[2] * b[2][col];
                    guest.set_float(out.wrapping_add((row * 3 + col) as u32 * 4), value);
                }
            }
            0
        }
        108 if is_game => {
            let angles = guest.vec3(trap.arg(1) as u32);
            let (forward, right, up) = math::angle_vectors(angles);
            if trap.arg(2) != 0 {
                guest.set_vec3(trap.arg(2) as u32, forward);
            }
            if trap.arg(3) != 0 {
                guest.set_vec3(trap.arg(3) as u32, right);
            }
            if trap.arg(4) != 0 {
                guest.set_vec3(trap.arg(4) as u32, up);
            }
            0
        }
        109 if is_game => {
            let src = guest.vec3(trap.arg(2) as u32);
            let mut pos = 0;
            let mut minelem = 1.0f32;
            for (i, &value) in src.iter().enumerate() {
                if value.abs() < minelem {
                    pos = i;
                    minelem = value.abs();
                }
            }
            let mut temp = [0.0f32; 3];
            temp[pos] = 1.0;
            let dot = temp[0] * src[0] + temp[1] * src[1] + temp[2] * src[2];
            let mut dst = [
                temp[0] - dot * src[0],
                temp[1] - dot * src[1],
                temp[2] - dot * src[2],
            ];
            let length = math::sqrt_f32(dst[0] * dst[0] + dst[1] * dst[1] + dst[2] * dst[2]);
            if length != 0.0 {
                for value in &mut dst {
                    *value /= length;
                }
            }
            guest.set_vec3(trap.arg(1) as u32, dst);
            0
        }
        110 if is_game => bits(math::floor_f32(f(1))),
        111 if is_game => bits(math::ceil_f32(f(1))),
        107 => bits(math::floor_f32(f(1))),
        108 => bits(math::ceil_f32(f(1))),
        111 if mode == MathTrapMode::Cgame => bits(math::acos_f64(f64::from(f(1))) as f32),
        _ => return None,
    })
}

/// Open files the adapter holds for a guest: whole-file
/// typed reads and writes underneath, cursor semantics
/// here, because a file handle is guest state, not a host
/// capability.
#[derive(Default)]
struct GuestFiles {
    open: BTreeMap<i32, OpenFile>,
    next: i32,
}

struct OpenFile {
    name: String,
    bytes: Vec<u8>,
    cursor: usize,
    writable: bool,
}

impl GuestFiles {
    /// `FS_FOpenFileByMode(qpath, f, mode)` (`files.c:4331`):
    /// - `mode == 0` with NULL `f` (`handle_ptr == 0`) queries
    ///   existence/length without opening or leaking a handle.
    /// - `mode 1..=3` with NULL `f` faults.
    /// - `mode` outside `0..=3` faults fatally (`bad mode`).
    /// - Write/append modes answer `0` on success (`files.c:4343`).
    fn open(
        &mut self,
        guest: &mut dyn GuestAccess,
        name: String,
        handle_ptr: i32,
        mode: i32,
        read: impl FnOnce(&str) -> Option<Vec<u8>>,
    ) -> Result<i32, Fault> {
        if !(0..=3).contains(&mode) {
            return Err(Fault::Fatal(String::from("FS_FOpenFileByMode: bad mode")));
        }
        if handle_ptr == 0 {
            if mode == 0 {
                return Ok(read(&name).map(|bytes| bytes.len() as i32).unwrap_or(-1));
            }
            return Err(Fault::Drop(String::from(
                "FS_FOpenFileByMode: NULL handle pointer",
            )));
        }
        let writable = mode != 0;
        let existing = read(&name);
        let bytes = match (mode, existing) {
            (0, None) => {
                guest.set_word(handle_ptr as u32, 0);
                return Ok(-1);
            }
            (1, _) => Vec::new(),
            (_, Some(bytes)) => bytes,
            (_, None) => Vec::new(),
        };
        let answer = if mode == 0 { bytes.len() as i32 } else { 0 };
        self.next += 1;
        let handle = self.next;
        let cursor = if mode == 2 || mode == 3 {
            bytes.len()
        } else {
            0
        };
        self.open.insert(
            handle,
            OpenFile {
                name,
                bytes,
                cursor,
                writable,
            },
        );
        guest.set_word(handle_ptr as u32, handle);
        Ok(answer)
    }

    fn read(&mut self, guest: &mut dyn GuestAccess, at: u32, len: i32, handle: i32) {
        if let Some(file) = self.open.get_mut(&handle) {
            let n = (len.max(0) as usize).min(file.bytes.len().saturating_sub(file.cursor));
            let chunk = file.bytes[file.cursor..file.cursor + n].to_vec();
            guest.write_bytes(at, &chunk);
            file.cursor += n;
        }
    }

    fn write(&mut self, guest: &dyn GuestAccess, at: u32, len: i32, handle: i32) {
        if let Some(file) = self.open.get_mut(&handle) {
            if !file.writable {
                return;
            }
            let mut chunk = alloc::vec![0u8; len.max(0) as usize];
            guest.bytes(at, &mut chunk);
            let end = file.cursor + chunk.len();
            if end > file.bytes.len() {
                file.bytes.resize(end, 0);
            }
            file.bytes[file.cursor..end].copy_from_slice(&chunk);
            file.cursor = end;
        }
    }

    fn close(&mut self, handle: i32) -> Option<(String, Vec<u8>)> {
        let file = self.open.remove(&handle)?;
        file.writable.then_some((file.name, file.bytes))
    }

    fn seek(&mut self, handle: i32, offset: i32, origin: i32) -> Result<i32, Fault> {
        if !(0..=2).contains(&origin) {
            return Err(Fault::Fatal(String::from("Bad origin in FS_Seek")));
        }
        let Some(file) = self.open.get_mut(&handle) else {
            return Ok(-1);
        };
        let base = match origin {
            0 => file.cursor as i64,
            1 => file.bytes.len() as i64,
            2 => 0,
            _ => unreachable!(),
        };
        let at = (base + i64::from(offset)).clamp(0, file.bytes.len() as i64);
        file.cursor = at as usize;
        Ok(0)
    }
}

/// Cvar copies the adapter registered, by adapter handle,
/// so an update trap can name the cvar its copy belongs
/// to. Handles are adapter state; the host sees names.
#[derive(Default)]
struct CvarCopies {
    names: BTreeMap<i32, String>,
    next: i32,
}

impl CvarCopies {
    fn register(&mut self, name: &str) -> i32 {
        self.next += 1;
        self.names.insert(self.next, String::from(name));
        self.next
    }
    fn name(&self, handle: i32) -> Option<&str> {
        self.names.get(&handle).map(String::as_str)
    }
}

/// Where the game located its arrays, adapter-internal:
/// the `LocateGameData` answer never reaches a host trait.
#[derive(Clone, Copy)]
struct LocatedData {
    entities: GuestLayout,
    players: PlayerLayout,
}

/// The QVM game behind `GameModule`.
pub struct QvmGameAdapter {
    guest: QvmGame,
    located: Option<LocatedData>,
    files: GuestFiles,
    cvars: CvarCopies,
    observer: Option<Box<dyn AdapterObserver>>,
    /// Empty world lent before the game locates its data,
    /// so the engine borrow never fails.
    empty_world: NativeWorld,
}

impl QvmGameAdapter {
    pub fn empty() -> Self {
        Self {
            guest: QvmGame::empty(),
            located: None,
            files: GuestFiles::default(),
            cvars: CvarCopies::default(),
            observer: None,
            empty_world: NativeWorld::default(),
        }
    }

    pub fn load(image: &[u8]) -> Result<Self, ModuleFault> {
        let mut adapter = Self::empty();
        adapter.load_image(image)?;
        Ok(adapter)
    }

    pub fn with_observer(mut self, observer: Box<dyn AdapterObserver>) -> Self {
        self.observer = Some(observer);
        self
    }

    pub fn set_observer(&mut self, observer: Option<Box<dyn AdapterObserver>>) {
        self.observer = observer;
    }

    pub fn load_image(&mut self, image: &[u8]) -> Result<(), ModuleFault> {
        self.guest
            .load(image)
            .map_err(|_| ModuleFault::fatal("VM_Create on game failed"))?;
        self.located = None;
        self.files = GuestFiles::default();
        self.cvars = CvarCopies::default();
        if let Some(observer) = self.observer.as_mut() {
            observer.on_load(self.guest.guest_data());
        }
        Ok(())
    }

    pub fn guest_data(&self) -> &[u8] {
        self.guest.guest_data()
    }
}

fn sdk_game_call(call: SdkGameCall) -> GameCall {
    match call {
        SdkGameCall::Init {
            level_time_ms,
            random_seed,
            restart,
        } => GameCall::Init {
            level_time: level_time_ms,
            random_seed,
            restart,
        },
        SdkGameCall::Shutdown { restart } => GameCall::Shutdown { restart },
        SdkGameCall::ClientConnect {
            seat,
            first_time,
            is_bot,
        } => GameCall::ClientConnect {
            seat: seat.index(),
            first_time,
            is_bot,
        },
        SdkGameCall::ClientBegin { seat } => GameCall::ClientBegin { seat: seat.index() },
        SdkGameCall::ClientUserInfoChanged { seat } => {
            GameCall::ClientUserinfoChanged { seat: seat.index() }
        }
        SdkGameCall::ClientDisconnect { seat } => GameCall::ClientDisconnect { seat: seat.index() },
        SdkGameCall::ClientCommand { seat } => GameCall::ClientCommand { seat: seat.index() },
        SdkGameCall::ClientThink { seat } => GameCall::ClientThink { seat: seat.index() },
        SdkGameCall::RunFrame { level_time_ms } => GameCall::RunFrame {
            time: level_time_ms,
        },
        SdkGameCall::ConsoleCommand => GameCall::ConsoleCommand,
        SdkGameCall::BotAiStartFrame { level_time_ms } => GameCall::BotAiStartFrame {
            time: level_time_ms,
        },
    }
}

fn runtime_game_call(call: GameCall) -> SdkGameCall {
    let seat = |seat: usize| Seat::new(seat as u32);
    match call {
        GameCall::Init {
            level_time,
            random_seed,
            restart,
        } => SdkGameCall::Init {
            level_time_ms: level_time,
            random_seed,
            restart,
        },
        GameCall::Shutdown { restart } => SdkGameCall::Shutdown { restart },
        GameCall::ClientConnect {
            seat: s,
            first_time,
            is_bot,
        } => SdkGameCall::ClientConnect {
            seat: seat(s),
            first_time,
            is_bot,
        },
        GameCall::ClientBegin { seat: s } => SdkGameCall::ClientBegin { seat: seat(s) },
        GameCall::ClientUserinfoChanged { seat: s } => {
            SdkGameCall::ClientUserInfoChanged { seat: seat(s) }
        }
        GameCall::ClientDisconnect { seat: s } => SdkGameCall::ClientDisconnect { seat: seat(s) },
        GameCall::ClientCommand { seat: s } => SdkGameCall::ClientCommand { seat: seat(s) },
        GameCall::ClientThink { seat: s } => SdkGameCall::ClientThink { seat: seat(s) },
        GameCall::RunFrame { time } => SdkGameCall::RunFrame {
            level_time_ms: time,
        },
        GameCall::ConsoleCommand => SdkGameCall::ConsoleCommand,
        GameCall::BotAiStartFrame { time } => SdkGameCall::BotAiStartFrame {
            level_time_ms: time,
        },
    }
}

impl GameModule for QvmGameAdapter {
    fn dispatch(
        &mut self,
        host: &mut dyn GameHost,
        call: SdkGameCall,
    ) -> Result<SdkGameAnswer, ModuleFault> {
        let Self {
            guest,
            located,
            files,
            cvars,
            observer,
            ..
        } = self;
        let runtime_call = sdk_game_call(call);
        if let Some(obs) = observer.as_deref_mut() {
            let (id, args, arity) = runtime_call.export();
            obs.before_call(id, &args[..arity], 0, guest.guest_data());
        }
        let mut sink = GameBridge {
            host,
            located,
            files,
            cvars,
            observer: observer.as_deref_mut(),
            pending: Vec::new(),
        };
        let client_connect = matches!(call, SdkGameCall::ClientConnect { .. });
        match guest.call(&mut sink, runtime_call) {
            // A guest that does not refuse the seat allows
            // it; Done here would lose that answer.
            Ok(GameAnswer::Done) if client_connect => Ok(SdkGameAnswer::ClientConnect {
                allow: true,
                deny_reason: String::new(),
            }),
            Ok(GameAnswer::Done) => Ok(SdkGameAnswer::Done),
            Ok(GameAnswer::Refused(reason)) => Ok(SdkGameAnswer::ClientConnect {
                allow: false,
                deny_reason: String::from_utf8_lossy(&reason).into_owned(),
            }),
            Ok(GameAnswer::Claimed(handled)) => Ok(SdkGameAnswer::ConsoleCommand { handled }),
            Err(f) => Err(module_fault(f)),
        }
    }

    fn with_world_entities(&mut self, f: &mut dyn FnMut(&mut dyn WorldEntities)) {
        match (self.located, self.guest.guest_mut()) {
            (Some(located), Some(guest)) => {
                let mut view = GuestEntities::new(guest.data_mut(), located.entities)
                    .with_players(located.players);
                f(&mut view);
            }
            _ => f(&mut self.empty_world),
        }
    }
}

/// What a suspended game trap needs from `nested_done`:
/// the typed host resume, or the legacy botlib resume.
#[derive(Clone, Copy)]
enum GamePendingKind {
    Host,
    Botlib,
}

#[derive(Clone, Copy)]
struct PendingGameTrap {
    kind: GamePendingKind,
    trap: Trap,
}

struct GameBridge<'a, 'o> {
    host: &'a mut dyn GameHost,
    located: &'a mut Option<LocatedData>,
    files: &'a mut GuestFiles,
    cvars: &'a mut CvarCopies,
    observer: Option<&'a mut (dyn AdapterObserver + 'o)>,
    pending: Vec<PendingGameTrap>,
}

impl GameBridge<'_, '_> {
    fn world<'g>(&self, guest: &'g mut dyn GuestAccess) -> GuestEntities<'g> {
        match *self.located {
            Some(located) => {
                GuestEntities::new(guest.data_mut(), located.entities).with_players(located.players)
            }
            None => GuestEntities::new(
                guest.data_mut(),
                GuestLayout {
                    base: 0,
                    stride: 0,
                    count: 0,
                    fields: EntityFields::SHARED,
                },
            ),
        }
    }

    fn push_pending(&mut self, entry: PendingGameTrap) -> Result<(), Fault> {
        if self.pending.len() >= MAX_NESTED_DEPTH {
            return Err(Fault::Fatal(String::from(
                "nested game call depth exceeded",
            )));
        }
        self.pending.push(entry);
        Ok(())
    }

    fn step(
        &mut self,
        trap: Trap,
        step: Result<HostStep<(), SdkGameCall>, ModuleFault>,
    ) -> Result<TrapStep, Fault> {
        match step.map_err(fault)? {
            HostStep::Done(()) => Ok(TrapStep::Answer(0)),
            HostStep::Nested(call) => {
                self.push_pending(PendingGameTrap {
                    kind: GamePendingKind::Host,
                    trap,
                })?;
                Ok(TrapStep::Nested(sdk_game_call(call)))
            }
        }
    }

    fn entity_number(&self, guest: &dyn GuestAccess, pointer: i32) -> Result<usize, Fault> {
        if pointer == 0 {
            return Err(Fault::Drop(String::from("SV_SvEntityForGentity: bad gEnt")));
        }
        let Some(located) = *self.located else {
            return Err(Fault::Drop(String::from("SV_SvEntityForGentity: bad gEnt")));
        };
        let mask = guest.size().saturating_sub(1) as usize;
        let at = pointer as u32 as usize & mask;
        if located.entities.stride == 0 || at < located.entities.base {
            return Err(Fault::Drop(String::from("SV_SvEntityForGentity: bad gEnt")));
        }
        let number = (at - located.entities.base) / located.entities.stride;
        if number >= located.entities.count || number >= 1024 {
            return Err(Fault::Drop(String::from("SV_SvEntityForGentity: bad gEnt")));
        }
        Ok(number)
    }

    fn dispatch_inner(
        &mut self,
        trap: &Trap,
        guest: &mut dyn GuestAccess,
    ) -> Result<TrapStep, Fault> {
        if let Some(value) = math_mem_trap(trap, guest, MathTrapMode::Game) {
            return Ok(TrapStep::Answer(value));
        }
        let arg = |n: usize| trap.arg(n);
        let answer = |value: i32| Ok(TrapStep::Answer(value));
        let opt_vec3 = |guest: &dyn GuestAccess, at: i32| {
            if at == 0 {
                [0.0; 3]
            } else {
                guest.vec3(at as u32)
            }
        };
        match trap.number {
            0 => {
                let message = text(guest, arg(1));
                self.host.print(&message);
                answer(0)
            }
            1 => Err(Fault::Drop(text(guest, arg(1)))),
            2 => answer(self.host.milliseconds()),
            3 => {
                let name = text(guest, arg(2));
                let default = text(guest, arg(3));
                let value = self.host.cvar_register(&name, &default, arg(4) as u32);
                if arg(1) != 0 {
                    let handle = self.cvars.register(&name);
                    write_cvar_copy(guest, arg(1) as u32, handle, &value);
                }
                answer(0)
            }
            4 => {
                if arg(1) != 0 {
                    let at = arg(1) as u32;
                    let handle = guest.word(at);
                    if let Some(name) = self.cvars.name(handle).map(String::from) {
                        let value = self.host.cvar_update(&name);
                        write_cvar_copy(guest, at, handle, &value);
                    }
                }
                answer(0)
            }
            5 => {
                let name = text(guest, arg(1));
                // VMA(0) is null: reset to the default, as
                // the stock dispatch does.
                if arg(2) == 0 {
                    self.host.cvar_reset(&name).map_err(fault)?;
                } else {
                    let value = text(guest, arg(2));
                    self.host.cvar_set(&name, &value).map_err(fault)?;
                }
                answer(0)
            }
            6 => {
                let name = text(guest, arg(1));
                answer(self.host.cvar_value(&name).integer)
            }
            7 => {
                let name = text(guest, arg(1));
                let value = self.host.cvar_value(&name);
                if value.string.is_empty() && value.integer == 0 {
                    if arg(3) > 0 {
                        guest.set_byte(arg(2) as u32, 0);
                    }
                } else {
                    guest.write_buffer(
                        arg(2) as u32,
                        arg(3),
                        value.string.as_bytes(),
                        BufferFill::Strncpyz,
                    );
                }
                answer(0)
            }
            8 => answer(self.host.argv().len() as i32),
            9 => {
                let argv = self.host.argv();
                let value = usize::try_from(arg(1))
                    .ok()
                    .and_then(|index| argv.get(index))
                    .cloned()
                    .unwrap_or_default();
                guest.write_buffer(
                    arg(2) as u32,
                    arg(3),
                    value.as_bytes(),
                    BufferFill::Strncpyz,
                );
                answer(0)
            }
            10 => {
                let name = text(guest, arg(1));
                let host = &mut *self.host;
                let len = self
                    .files
                    .open(guest, name, arg(2), arg(3), |name| host.read_file(name))?;
                answer(len)
            }
            11 => {
                self.files.read(guest, arg(1) as u32, arg(2), arg(3));
                answer(0)
            }
            12 => {
                self.files.write(guest, arg(1) as u32, arg(2), arg(3));
                answer(0)
            }
            13 => {
                if let Some((name, bytes)) = self.files.close(arg(1)) {
                    self.host.write_file(&name, &bytes);
                }
                answer(0)
            }
            14 => {
                let mode = parse_exec_mode(arg(1))?;
                let command = text(guest, arg(2));
                self.host.send_console_command(mode, &command);
                answer(0)
            }
            15 => {
                let mask = guest.size().saturating_sub(1);
                *self.located = Some(LocatedData {
                    entities: GuestLayout {
                        base: (arg(1) as u32 & mask) as usize,
                        stride: arg(3).max(0) as usize,
                        count: arg(2).max(0) as usize,
                        fields: EntityFields::SHARED,
                    },
                    players: PlayerLayout {
                        base: (arg(4) as u32 & mask) as usize,
                        stride: arg(5).max(0) as usize,
                        count: 64,
                    },
                });
                answer(0)
            }
            16 => {
                // Out of range (including negative) is silence
                // (`SV_GameDropClient`, sv_game.c:98); never clamp
                // negative seats to seat 0.
                let Ok(raw_seat) = u32::try_from(arg(1)) else {
                    return answer(0);
                };
                let reason = text(guest, arg(2));
                let step = self.host.drop_client(Seat::new(raw_seat), &reason);
                self.step(*trap, step)
            }
            17 => {
                let seat = match arg(1) {
                    -1 => None,
                    n if n >= 0 => Some(Seat::new(n as u32)),
                    _ => return answer(0),
                };
                let command = text(guest, arg(2));
                let step = self.host.send_server_command(seat, &command);
                self.step(*trap, step)
            }
            18 => {
                let index = arg(1);
                if !(0..server::ENTRIES as i32).contains(&index) {
                    return Err(Fault::Drop(alloc::format!(
                        "SV_SetConfigstring: bad index {index}"
                    )));
                }
                let value = text(guest, arg(2));
                let world = self.world(guest);
                let step = self.host.set_configstring(&world, index as usize, &value);
                self.step(*trap, step)
            }
            19 => {
                let (index, bufsize) = (arg(1), arg(3));
                if bufsize < 1 {
                    return Err(Fault::Drop(alloc::format!(
                        "SV_GetConfigstring: bufferSize == {bufsize}"
                    )));
                }
                if !(0..server::ENTRIES as i32).contains(&index) {
                    return Err(Fault::Drop(alloc::format!(
                        "SV_GetConfigstring: bad index {index}"
                    )));
                }
                let value = self.host.configstring(index as usize);
                guest.write_buffer(
                    arg(2) as u32,
                    bufsize,
                    value.as_bytes(),
                    BufferFill::Strncpyz,
                );
                answer(0)
            }
            20 => {
                let (index, bufsize) = (arg(1), arg(3));
                if bufsize < 1 {
                    return Err(Fault::Drop(alloc::format!(
                        "SV_GetUserinfo: bufferSize == {bufsize}"
                    )));
                }
                let Ok(seat) = u32::try_from(index) else {
                    return Err(Fault::Drop(alloc::format!(
                        "SV_GetUserinfo: bad index {index}"
                    )));
                };
                let value = self.host.userinfo(Seat::new(seat));
                guest.write_buffer(
                    arg(2) as u32,
                    bufsize,
                    value.as_bytes(),
                    BufferFill::Strncpyz,
                );
                answer(0)
            }
            21 => {
                let index = arg(1);
                let Ok(seat) = u32::try_from(index) else {
                    return Err(Fault::Drop(alloc::format!(
                        "SV_SetUserinfo: bad index {index}"
                    )));
                };
                let value = text(guest, arg(2));
                self.host.set_userinfo(Seat::new(seat), &value);
                answer(0)
            }
            22 => {
                if arg(2) < 1 {
                    return Err(Fault::Drop(alloc::format!(
                        "SV_GetServerinfo: bufferSize == {}",
                        arg(2)
                    )));
                }
                let value = self.host.server_info();
                guest.write_buffer(
                    arg(1) as u32,
                    arg(2),
                    value.as_bytes(),
                    BufferFill::Strncpyz,
                );
                answer(0)
            }
            23 => {
                // arg(1) is a gentity_t pointer, not a number.
                let number = self.entity_number(guest, arg(1))?;
                if arg(2) == 0 {
                    return Err(Fault::Drop(String::from("SV_SetBrushModel: NULL")));
                }
                let name = text(guest, arg(2));
                let mut world = self.world(guest);
                self.host
                    .set_brush_model(&mut world, number, &name)
                    .map_err(fault)?;
                answer(0)
            }
            24 | 43 => {
                // NULL mins/maxs (`VMA(0)`) are the origin in C
                // (`SV_Trace`, sv_world.c:746).
                let (start, mins, maxs, end) = (
                    guest.vec3(arg(2) as u32),
                    opt_vec3(guest, arg(3)),
                    opt_vec3(guest, arg(4)),
                    guest.vec3(arg(5) as u32),
                );
                let world = self.world(guest);
                let trace = if trap.number == 24 {
                    self.host
                        .trace(&world, start, mins, maxs, end, arg(6), arg(7))
                } else {
                    self.host
                        .trace_capsule(&world, start, mins, maxs, end, arg(6), arg(7))
                };
                write_trace(guest, arg(1) as u32, &trace);
                answer(0)
            }
            25 => {
                let point = guest.vec3(arg(1) as u32);
                let world = self.world(guest);
                answer(self.host.point_contents(&world, point, arg(2)))
            }
            26 => answer(i32::from(
                self.host
                    .in_pvs(guest.vec3(arg(1) as u32), guest.vec3(arg(2) as u32)),
            )),
            27 => answer(i32::from(self.host.in_pvs_ignore_portals(
                guest.vec3(arg(1) as u32),
                guest.vec3(arg(2) as u32),
            ))),
            28 => {
                let number = self.entity_number(guest, arg(1))?;
                self.host.adjust_area_portal_state(number, arg(2) != 0);
                answer(0)
            }
            29 => answer(i32::from(self.host.areas_connected(arg(1), arg(2)))),
            30 => {
                let number = self.entity_number(guest, arg(1))?;
                let mut world = self.world(guest);
                self.host.link_entity(&mut world, number);
                answer(0)
            }
            31 => {
                let number = self.entity_number(guest, arg(1))?;
                let mut world = self.world(guest);
                self.host.unlink_entity(&mut world, number);
                answer(0)
            }
            32 => {
                let (mins, maxs) = (guest.vec3(arg(1) as u32), guest.vec3(arg(2) as u32));
                let world = self.world(guest);
                let capacity = arg(4).max(0) as usize;
                let mut list = alloc::vec![0i32; capacity];
                let count = self.host.entities_in_box(&world, mins, maxs, &mut list);
                for (i, number) in list.iter().take(count).enumerate() {
                    guest.set_word((arg(3) as u32).wrapping_add(4 * i as u32), *number);
                }
                answer(count as i32)
            }
            33 | 44 => {
                let (mins, maxs) = (opt_vec3(guest, arg(1)), opt_vec3(guest, arg(2)));
                let number = self.entity_number(guest, arg(3))?;
                let world = self.world(guest);
                answer(i32::from(self.host.entity_contact(
                    &world,
                    mins,
                    maxs,
                    number,
                    trap.number == 44,
                )))
            }
            34 => {
                let mut world = self.world(guest);
                answer(
                    self.host
                        .bot_allocate_client(&mut world)
                        .map(|seat| seat.get() as i32)
                        .unwrap_or(-1),
                )
            }
            35 => {
                let client = arg(1);
                let Ok(seat) = u32::try_from(client) else {
                    return Err(Fault::Drop(alloc::format!(
                        "SV_BotFreeClient: bad clientNum: {client}"
                    )));
                };
                let mut world = self.world(guest);
                self.host
                    .bot_free_client(&mut world, Seat::new(seat))
                    .map_err(fault)?;
                answer(0)
            }
            36 => {
                let client = arg(1);
                let Ok(seat) = u32::try_from(client) else {
                    return Err(Fault::Drop(alloc::format!(
                        "SV_GetUsercmd: bad clientNum:{client}"
                    )));
                };
                // Stock G_GET_USERCMD answers 0 on success and
                // drops on out-of-range seats (`sv_game.c:417`).
                match self.host.user_cmd(Seat::new(seat)) {
                    Some(cmd) => {
                        write_usercmd(guest, arg(2) as u32, &cmd);
                        answer(0)
                    }
                    None => Err(Fault::Drop(alloc::format!(
                        "SV_GetUsercmd: bad clientNum:{client}"
                    ))),
                }
            }
            37 => match self.host.entity_token() {
                Some(token) => {
                    guest.write_buffer(
                        arg(1) as u32,
                        arg(2),
                        token.as_bytes(),
                        BufferFill::Strncpyz,
                    );
                    answer(1)
                }
                None => answer(0),
            },
            38 => {
                let path = text(guest, arg(1));
                let extension = text(guest, arg(2));
                let names = self.host.file_list(&path, &extension);
                let at = arg(3) as u32;
                if arg(4) > 0 {
                    guest.set_byte(at, 0);
                }
                let mut total = 0i32;
                let mut count = 0i32;
                for name in &names {
                    let len = name.len() as i32 + 1;
                    if total + len + 1 >= arg(4) {
                        break;
                    }
                    guest.write_bytes(at.wrapping_add(total as u32), name.as_bytes());
                    guest.set_byte(at.wrapping_add((total + len - 1) as u32), 0);
                    total += len;
                    count += 1;
                }
                answer(count)
            }
            39 => {
                let count = arg(2).clamp(0, 128) as usize;
                let points: Vec<sdk_types::Vec3> = (0..count)
                    .map(|i| guest.vec3((arg(3) as u32).wrapping_add(12 * i as u32)))
                    .collect();
                answer(self.host.debug_polygon_create(arg(1), &points).unwrap_or(0))
            }
            40 => {
                self.host.debug_polygon_delete(arg(1));
                answer(0)
            }
            41 => {
                let rt = self.host.real_time();
                answer(write_real_time(guest, arg(1), &rt))
            }
            42 => {
                let at = arg(1) as u32;
                let value = guest.vec3(at);
                guest.set_vec3(
                    at,
                    [
                        snap_component(value[0]),
                        snap_component(value[1]),
                        snap_component(value[2]),
                    ],
                );
                answer(0)
            }
            45 => answer(self.files.seek(arg(1), arg(2), arg(3))?),
            200..=211 | 300..=318 | 400..=423 | 500..=581 => {
                let legacy = LegacyTrap::new(trap.number, &trap.args);
                match self
                    .host
                    .botlib_trap(legacy, guest.data_mut())
                    .map_err(fault)?
                {
                    LegacyStep::Answer(value) => answer(value),
                    LegacyStep::Nested(call) => {
                        self.push_pending(PendingGameTrap {
                            kind: GamePendingKind::Botlib,
                            trap: *trap,
                        })?;
                        Ok(TrapStep::Nested(sdk_game_call(call)))
                    }
                }
            }
            _ => Err(Fault::Drop(alloc::format!(
                "Bad game system trap: {}",
                trap.number
            ))),
        }
    }
}

impl TrapSink for GameBridge<'_, '_> {
    fn nested_enter(&mut self, call: GameCall, depth: usize, guest: &dyn GuestAccess) {
        if let Some(obs) = self.observer.as_deref_mut() {
            let (id, args, arity) = call.export();
            obs.before_call(id, &args[..arity], depth, guest.data());
        }
    }

    fn nested_exit(&mut self, call: GameCall, value: i32, depth: usize, guest: &dyn GuestAccess) {
        if let Some(obs) = self.observer.as_deref_mut() {
            let (id, _, _) = call.export();
            obs.after_call(id, value, depth, guest.data());
        }
    }

    fn top_exit(&mut self, call: GameCall, value: i32, guest: &dyn GuestAccess) {
        if let Some(obs) = self.observer.as_deref_mut() {
            let (id, _, _) = call.export();
            obs.after_call(id, value, 0, guest.data());
        }
    }

    fn dispatch(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<TrapStep, Fault> {
        if let Some(obs) = self.observer.as_deref_mut() {
            obs.before_trap(trap, guest.data());
        }
        let result = self.dispatch_inner(trap, guest);
        if let Ok(TrapStep::Answer(value)) = result
            && let Some(obs) = self.observer.as_deref_mut()
        {
            obs.after_trap(trap, value, guest.data());
        }
        result
    }

    fn nested_done(
        &mut self,
        call: GameCall,
        answer: Result<GameAnswer, Fault>,
        guest: &mut dyn GuestAccess,
    ) -> Result<TrapStep, Fault> {
        let Some(pending) = self.pending.pop() else {
            return Err(Fault::Fatal(String::from(
                "game nested_done with no pending trap",
            )));
        };
        let sdk_call = runtime_game_call(call);
        let client_connect = matches!(sdk_call, SdkGameCall::ClientConnect { .. });
        let sdk_answer = match answer {
            Ok(GameAnswer::Done) if client_connect => SdkGameAnswer::ClientConnect {
                allow: true,
                deny_reason: String::new(),
            },
            Ok(GameAnswer::Done) => SdkGameAnswer::Done,
            Ok(GameAnswer::Refused(reason)) => SdkGameAnswer::ClientConnect {
                allow: false,
                deny_reason: String::from_utf8_lossy(&reason).into_owned(),
            },
            Ok(GameAnswer::Claimed(handled)) => SdkGameAnswer::ConsoleCommand { handled },
            Err(f) => return Err(f),
        };
        let result = match pending.kind {
            GamePendingKind::Host => {
                let mut world = self.world(guest);
                let step = self.host.resume(&mut world, sdk_call, sdk_answer);
                self.step(pending.trap, step)
            }
            GamePendingKind::Botlib => {
                match self
                    .host
                    .botlib_resume(sdk_call, sdk_answer, guest.data_mut())
                    .map_err(fault)?
                {
                    LegacyStep::Answer(value) => Ok(TrapStep::Answer(value)),
                    LegacyStep::Nested(next) => {
                        self.push_pending(PendingGameTrap {
                            kind: GamePendingKind::Botlib,
                            trap: pending.trap,
                        })?;
                        Ok(TrapStep::Nested(sdk_game_call(next)))
                    }
                }
            }
        };
        if let Ok(TrapStep::Answer(value)) = result
            && let Some(obs) = self.observer.as_deref_mut()
        {
            obs.after_trap(&pending.trap, value, guest.data());
        }
        result
    }
}

/// The QVM cgame behind `CgameModule`.
pub struct QvmCgameAdapter {
    guest: QvmCgame,
    files: GuestFiles,
    cvars: CvarCopies,
    /// Tokenized command from the latest `CG_GETSERVERCOMMAND`,
    /// served by `CG_ARGC`/`CG_ARGV`/`CG_ARGS` until the next
    /// console command entry or server command fetch.
    server_cmd_argv: Option<Vec<String>>,
    observer: Option<Box<dyn AdapterObserver>>,
}

impl QvmCgameAdapter {
    pub fn empty() -> Self {
        Self {
            guest: QvmCgame::empty(),
            files: GuestFiles::default(),
            cvars: CvarCopies::default(),
            server_cmd_argv: None,
            observer: None,
        }
    }

    pub fn load(image: &[u8]) -> Result<Self, ModuleFault> {
        let mut adapter = Self::empty();
        adapter.load_image(image)?;
        Ok(adapter)
    }

    pub fn with_observer(mut self, observer: Box<dyn AdapterObserver>) -> Self {
        self.observer = Some(observer);
        self
    }

    pub fn set_observer(&mut self, observer: Option<Box<dyn AdapterObserver>>) {
        self.observer = observer;
    }

    pub fn load_image(&mut self, image: &[u8]) -> Result<(), ModuleFault> {
        self.guest
            .load(image)
            .map_err(|_| ModuleFault::fatal("VM_Create on cgame failed"))?;
        self.files = GuestFiles::default();
        self.cvars = CvarCopies::default();
        self.server_cmd_argv = None;
        if let Some(observer) = self.observer.as_mut() {
            observer.on_load(self.guest.guest_data());
        }
        Ok(())
    }

    pub fn guest_data(&self) -> &[u8] {
        self.guest.guest_data()
    }
}

fn sdk_cgame_call(call: SdkCgameCall) -> CgameCall {
    match call {
        SdkCgameCall::Init {
            server_message_num,
            last_executed_server_command,
            client_num,
        } => CgameCall::Init {
            server_message_num,
            last_executed_server_command,
            client_num,
        },
        SdkCgameCall::Shutdown => CgameCall::Shutdown,
        SdkCgameCall::ConsoleCommand => CgameCall::ConsoleCommand,
        SdkCgameCall::DrawActiveFrame {
            server_time_ms,
            stereo,
            demo_playing,
        } => CgameCall::DrawActiveFrame {
            server_time_ms,
            stereo: match stereo {
                StereoFrame::Center => client::StereoFrame::Center,
                StereoFrame::Left => client::StereoFrame::Left,
                StereoFrame::Right => client::StereoFrame::Right,
            },
            demo_playing,
        },
        SdkCgameCall::CrosshairPlayer => CgameCall::CrosshairPlayer,
        SdkCgameCall::LastAttacker => CgameCall::LastAttacker,
        SdkCgameCall::KeyEvent { key, down } => CgameCall::KeyEvent { key, down },
        SdkCgameCall::MouseEvent { dx, dy } => CgameCall::MouseEvent { dx, dy },
        SdkCgameCall::EventHandling { handling } => CgameCall::EventHandling { kind: handling },
    }
}

fn runtime_cgame_call(call: CgameCall) -> SdkCgameCall {
    match call {
        CgameCall::Init {
            server_message_num,
            last_executed_server_command,
            client_num,
        } => SdkCgameCall::Init {
            server_message_num,
            last_executed_server_command,
            client_num,
        },
        CgameCall::Shutdown => SdkCgameCall::Shutdown,
        CgameCall::ConsoleCommand => SdkCgameCall::ConsoleCommand,
        CgameCall::DrawActiveFrame {
            server_time_ms,
            stereo,
            demo_playing,
        } => SdkCgameCall::DrawActiveFrame {
            server_time_ms,
            stereo: match stereo {
                client::StereoFrame::Center => StereoFrame::Center,
                client::StereoFrame::Left => StereoFrame::Left,
                client::StereoFrame::Right => StereoFrame::Right,
            },
            demo_playing,
        },
        CgameCall::CrosshairPlayer => SdkCgameCall::CrosshairPlayer,
        CgameCall::LastAttacker => SdkCgameCall::LastAttacker,
        CgameCall::KeyEvent { key, down } => SdkCgameCall::KeyEvent { key, down },
        CgameCall::MouseEvent { dx, dy } => SdkCgameCall::MouseEvent { dx, dy },
        CgameCall::EventHandling { kind } => SdkCgameCall::EventHandling { handling: kind },
    }
}

impl CgameModule for QvmCgameAdapter {
    fn dispatch(
        &mut self,
        host: &mut dyn CgameHost,
        call: SdkCgameCall,
    ) -> Result<CgameAnswer, ModuleFault> {
        let Self {
            guest,
            files,
            cvars,
            server_cmd_argv,
            observer,
        } = self;
        // A ConsoleCommand entry reads host console tokens, not
        // an earlier CG_GETSERVERCOMMAND tokenization.
        if matches!(call, SdkCgameCall::ConsoleCommand) {
            *server_cmd_argv = None;
        }
        let mut sink = CgameBridge {
            host,
            files,
            cvars,
            server_cmd_argv,
            observer: observer.as_deref_mut(),
            call_depth: 0,
            pending: Vec::new(),
        };
        let value = guest
            .call(&mut sink, sdk_cgame_call(call))
            .map_err(module_fault)?;
        Ok(match call {
            SdkCgameCall::ConsoleCommand => CgameAnswer::ConsoleCommand {
                handled: value != 0,
            },
            SdkCgameCall::CrosshairPlayer => CgameAnswer::CrosshairPlayer(value),
            SdkCgameCall::LastAttacker => CgameAnswer::LastAttacker(value),
            _ => CgameAnswer::Done,
        })
    }
}

#[derive(Clone, Copy)]
struct PendingCgameTrap {
    trap: Trap,
}

struct CgameBridge<'a, 'o> {
    host: &'a mut dyn CgameHost,
    files: &'a mut GuestFiles,
    cvars: &'a mut CvarCopies,
    server_cmd_argv: &'a mut Option<Vec<String>>,
    observer: Option<&'a mut (dyn AdapterObserver + 'o)>,
    call_depth: usize,
    pending: Vec<PendingCgameTrap>,
}

impl CgameBridge<'_, '_> {
    fn step(
        &mut self,
        trap: Trap,
        step: Result<HostStep<(), SdkCgameCall>, ModuleFault>,
    ) -> Result<CgameTrapStep, Fault> {
        match step.map_err(fault)? {
            HostStep::Done(()) => Ok(CgameTrapStep::Answer(0)),
            HostStep::Nested(call) => {
                if self.pending.len() >= MAX_NESTED_DEPTH {
                    return Err(Fault::Fatal(String::from(
                        "nested cgame call depth exceeded",
                    )));
                }
                if matches!(call, SdkCgameCall::ConsoleCommand) {
                    *self.server_cmd_argv = None;
                }
                self.pending.push(PendingCgameTrap { trap });
                Ok(CgameTrapStep::Nested(sdk_cgame_call(call)))
            }
        }
    }

    fn dispatch_inner(
        &mut self,
        trap: &Trap,
        guest: &mut dyn GuestAccess,
    ) -> Result<CgameTrapStep, Fault> {
        if let Some(value) = math_mem_trap(trap, guest, MathTrapMode::Cgame) {
            return Ok(CgameTrapStep::Answer(value));
        }
        let arg = |n: usize| trap.arg(n);
        let answer = |value: i32| Ok(CgameTrapStep::Answer(value));
        let vec3 = |guest: &dyn GuestAccess, at: i32| {
            if at == 0 {
                [0.0; 3]
            } else {
                guest.vec3(at as u32)
            }
        };
        match trap.number {
            0 => {
                let message = text(guest, arg(1));
                self.host.print(&message);
                answer(0)
            }
            1 => Err(Fault::Drop(text(guest, arg(1)))),
            2 => answer(self.host.milliseconds()),
            3 => {
                let name = text(guest, arg(2));
                let default = text(guest, arg(3));
                let value = self.host.cvar_register(&name, &default, arg(4) as u32);
                if arg(1) != 0 {
                    let handle = self.cvars.register(&name);
                    write_cvar_copy(guest, arg(1) as u32, handle, &value);
                }
                answer(0)
            }
            4 => {
                if arg(1) != 0 {
                    let at = arg(1) as u32;
                    let handle = guest.word(at);
                    if let Some(name) = self.cvars.name(handle).map(String::from) {
                        let value = self.host.cvar_update(&name);
                        write_cvar_copy(guest, at, handle, &value);
                    }
                }
                answer(0)
            }
            5 => {
                let name = text(guest, arg(1));
                let value = text(guest, arg(2));
                self.host.cvar_set(&name, &value).map_err(fault)?;
                answer(0)
            }
            6 => {
                let name = text(guest, arg(1));
                let value = self.host.cvar_update(&name);
                guest.write_buffer(
                    arg(2) as u32,
                    arg(3),
                    value.string.as_bytes(),
                    BufferFill::Strncpyz,
                );
                answer(0)
            }
            7 => {
                let count = match self.server_cmd_argv.as_ref() {
                    Some(tokens) => tokens.len(),
                    None => self.host.argv().len(),
                };
                answer(count as i32)
            }
            8 => {
                let value = match self.server_cmd_argv.as_ref() {
                    Some(tokens) => usize::try_from(arg(1))
                        .ok()
                        .and_then(|index| tokens.get(index))
                        .cloned()
                        .unwrap_or_default(),
                    None => {
                        let argv = self.host.argv();
                        usize::try_from(arg(1))
                            .ok()
                            .and_then(|index| argv.get(index))
                            .cloned()
                            .unwrap_or_default()
                    }
                };
                guest.write_buffer(
                    arg(2) as u32,
                    arg(3),
                    value.as_bytes(),
                    BufferFill::Strncpyz,
                );
                answer(0)
            }
            9 => {
                let value = match self.server_cmd_argv.as_ref() {
                    Some(tokens) if tokens.len() > 1 => tokens[1..].join(" "),
                    Some(_) => String::new(),
                    None => self.host.args_string(),
                };
                guest.write_buffer(
                    arg(1) as u32,
                    arg(2),
                    value.as_bytes(),
                    BufferFill::Strncpyz,
                );
                answer(0)
            }
            10 => {
                let name = text(guest, arg(1));
                let host = &mut *self.host;
                let len = self
                    .files
                    .open(guest, name, arg(2), arg(3), |name| host.read_file(name))?;
                answer(len)
            }
            11 => {
                self.files.read(guest, arg(1) as u32, arg(2), arg(3));
                answer(0)
            }
            12 => {
                self.files.write(guest, arg(1) as u32, arg(2), arg(3));
                answer(0)
            }
            13 => {
                if let Some((name, bytes)) = self.files.close(arg(1)) {
                    self.host.write_file(&name, &bytes);
                }
                answer(0)
            }
            14 => {
                let command = text(guest, arg(1));
                let step = self.host.send_console_command(&command);
                self.step(*trap, step)
            }
            15 => {
                let name = text(guest, arg(1));
                self.host.add_command(&name);
                answer(0)
            }
            16 => {
                let command = text(guest, arg(1));
                self.host.send_client_command(&command);
                answer(0)
            }
            17 => {
                let step = self.host.update_screen();
                self.step(*trap, step)
            }
            18 | 36 => {
                let name = text(guest, arg(1));
                self.host.load_map(&name).map_err(fault)?;
                answer(0)
            }
            19 => answer(self.host.num_inline_models()),
            20 => answer(self.host.inline_model(arg(1)).raw()),
            22 | 82 => answer(
                self.host
                    .temp_model(vec3(guest, arg(1)), vec3(guest, arg(2)), trap.number == 82)
                    .raw(),
            ),
            23 => answer(self.host.point_contents(
                vec3(guest, arg(1)),
                sdk_types::ModelHandle::from_raw(arg(2)),
            )),
            24 => answer(self.host.transformed_point_contents(
                vec3(guest, arg(1)),
                sdk_types::ModelHandle::from_raw(arg(2)),
                vec3(guest, arg(3)),
                vec3(guest, arg(4)),
            )),
            25 | 83 => {
                let (start, end, mins, maxs, model, mask) = (
                    vec3(guest, arg(2)),
                    vec3(guest, arg(3)),
                    vec3(guest, arg(4)),
                    vec3(guest, arg(5)),
                    sdk_types::ModelHandle::from_raw(arg(6)),
                    arg(7),
                );
                let trace = if trap.number == 83 {
                    self.host.capsule_trace(start, mins, maxs, end, model, mask)
                } else {
                    self.host.box_trace(start, mins, maxs, end, model, mask)
                };
                write_trace(guest, arg(1) as u32, &trace);
                answer(0)
            }
            26 | 84 => {
                let trace = self.host.transformed_box_trace(
                    vec3(guest, arg(2)),
                    vec3(guest, arg(4)),
                    vec3(guest, arg(5)),
                    vec3(guest, arg(3)),
                    sdk_types::ModelHandle::from_raw(arg(6)),
                    arg(7),
                    vec3(guest, arg(8)),
                    vec3(guest, arg(9)),
                    trap.number == 84,
                );
                write_trace(guest, arg(1) as u32, &trace);
                answer(0)
            }
            27 => {
                // CG_CM_MARKFRAGMENTS(numPoints, points, projection,
                // maxPoints, pointBuffer, maxFragments, fragmentBuffer)
                // (`cl_cgame.c:584`).
                let num_points = arg(1).max(0) as usize;
                let max_points = arg(4).max(0) as usize;
                let max_fragments = arg(6).max(0) as usize;
                if num_points == 0 || max_points == 0 || max_fragments == 0 {
                    return answer(0);
                }
                let base = arg(2) as u32;
                let points: Vec<sdk_types::Vec3> = (0..num_points)
                    .map(|i| guest.vec3(base.wrapping_add((i * 12) as u32)))
                    .collect();
                let projection = vec3(guest, arg(3));
                let out = self
                    .host
                    .mark_fragments(&points, projection, max_points, max_fragments);
                if arg(5) != 0 {
                    let point_buf = arg(5) as u32;
                    for (i, point) in out.points.iter().take(max_points).enumerate() {
                        guest.set_vec3(point_buf.wrapping_add((i * 12) as u32), *point);
                    }
                }
                let written_fragments = out.fragments.len().min(max_fragments);
                if arg(7) != 0 {
                    let frag_buf = arg(7) as u32;
                    for (i, fragment) in out.fragments.iter().take(written_fragments).enumerate() {
                        let at = frag_buf.wrapping_add((i * 8) as u32);
                        guest.set_word(at, fragment.first_point);
                        guest.set_word(at.wrapping_add(4), fragment.num_points);
                    }
                }
                answer(written_fragments as i32)
            }
            28 => {
                let origin = (arg(1) != 0).then(|| vec3(guest, arg(1)));
                self.host.start_sound(
                    origin,
                    arg(2),
                    arg(3),
                    sdk_types::SoundHandle::from_raw(arg(4)),
                );
                answer(0)
            }
            29 => {
                self.host
                    .start_local_sound(sdk_types::SoundHandle::from_raw(arg(1)), arg(2));
                answer(0)
            }
            30 => {
                self.host.clear_looping_sounds(arg(1) != 0);
                answer(0)
            }
            31 | 80 => {
                self.host.add_looping_sound(
                    arg(1),
                    vec3(guest, arg(2)),
                    vec3(guest, arg(3)),
                    sdk_types::SoundHandle::from_raw(arg(4)),
                    trap.number == 80,
                );
                answer(0)
            }
            81 => {
                self.host.stop_looping_sound(arg(1));
                answer(0)
            }
            32 => {
                self.host
                    .update_entity_position(arg(1), vec3(guest, arg(2)));
                answer(0)
            }
            33 => {
                let at = arg(3) as u32;
                self.host.respatialize(
                    arg(1),
                    vec3(guest, arg(2)),
                    [
                        guest.vec3(at),
                        guest.vec3(at.wrapping_add(12)),
                        guest.vec3(at.wrapping_add(24)),
                    ],
                    arg(4) != 0,
                );
                answer(0)
            }
            34 => {
                let name = text(guest, arg(1));
                answer(self.host.register_sound(&name).raw())
            }
            35 => {
                let intro = text(guest, arg(1));
                let loop_track = text(guest, arg(2));
                self.host.start_background_track(&intro, &loop_track);
                answer(0)
            }
            69 => {
                self.host.stop_background_track();
                answer(0)
            }
            37 => {
                let name = text(guest, arg(1));
                answer(self.host.register_model(&name).raw())
            }
            38 => {
                let name = text(guest, arg(1));
                answer(self.host.register_skin(&name).raw())
            }
            39 => {
                let name = text(guest, arg(1));
                answer(self.host.register_shader(&name).raw())
            }
            57 => {
                let name = text(guest, arg(1));
                answer(self.host.register_shader_no_mip(&name).raw())
            }
            40 => {
                self.host.clear_scene();
                answer(0)
            }
            41 => {
                let entity = parse_ref_entity(guest, arg(1) as u32);
                self.host.add_ref_entity(&entity);
                answer(0)
            }
            42 | 87 => {
                let shader = sdk_types::ShaderHandle::from_raw(arg(1));
                let num_verts = arg(2).max(0) as usize;
                let num_polys = if trap.number == 42 {
                    1
                } else {
                    arg(4).max(0) as usize
                };
                let base = arg(3) as u32;
                let mut polys = Vec::new();
                for poly in 0..num_polys {
                    let mut verts = Vec::new();
                    for v in 0..num_verts {
                        let at = base.wrapping_add(((poly * num_verts + v) * 24) as u32);
                        let mut rgba = [0u8; 4];
                        guest.bytes(at.wrapping_add(20), &mut rgba);
                        verts.push((
                            guest.vec3(at),
                            [
                                guest.float(at.wrapping_add(12)),
                                guest.float(at.wrapping_add(16)),
                            ],
                            rgba,
                        ));
                    }
                    polys.push(verts);
                }
                self.host.add_polys(shader, &polys);
                answer(0)
            }
            43 | 85 => {
                let color = [trap.float_arg(3), trap.float_arg(4), trap.float_arg(5)];
                if trap.number == 85 {
                    self.host
                        .add_additive_light(vec3(guest, arg(1)), trap.float_arg(2), color);
                } else {
                    self.host
                        .add_light(vec3(guest, arg(1)), trap.float_arg(2), color);
                }
                answer(0)
            }
            44 => {
                let view = parse_ref_def(guest, arg(1) as u32);
                self.host.render_scene(&view).map_err(fault)?;
                answer(0)
            }
            45 => {
                if arg(1) == 0 {
                    self.host.set_color(None);
                } else {
                    let at = arg(1) as u32;
                    self.host.set_color(Some([
                        guest.float(at),
                        guest.float(at.wrapping_add(4)),
                        guest.float(at.wrapping_add(8)),
                        guest.float(at.wrapping_add(12)),
                    ]));
                }
                answer(0)
            }
            46 => {
                self.host.draw_stretch_pic(
                    trap.float_arg(1),
                    trap.float_arg(2),
                    trap.float_arg(3),
                    trap.float_arg(4),
                    trap.float_arg(5),
                    trap.float_arg(6),
                    trap.float_arg(7),
                    trap.float_arg(8),
                    sdk_types::ShaderHandle::from_raw(arg(9)),
                );
                answer(0)
            }
            47 => {
                let (mins, maxs) = self
                    .host
                    .model_bounds(sdk_types::ModelHandle::from_raw(arg(1)));
                guest.set_vec3(arg(2) as u32, mins);
                guest.set_vec3(arg(3) as u32, maxs);
                answer(0)
            }
            48 => {
                let name = text(guest, arg(6));
                match self.host.lerp_tag(
                    sdk_types::ModelHandle::from_raw(arg(2)),
                    arg(3),
                    arg(4),
                    trap.float_arg(5),
                    &name,
                ) {
                    Some((origin, axis)) => {
                        // orientation_t: origin first, then axis[3].
                        let at = arg(1) as u32;
                        guest.set_vec3(at, origin);
                        for (i, row) in axis.iter().enumerate() {
                            guest.set_vec3(at.wrapping_add(12 + 12 * i as u32), *row);
                        }
                        answer(1)
                    }
                    None => answer(0),
                }
            }
            49 => {
                let config = self.host.gl_config();
                write_gl_config(guest, arg(1) as u32, &config);
                answer(0)
            }
            50 => {
                // gameState_t: stringOffsets[1024], then
                // stringData[16000] with dataCount after it.
                // Offset 0 means empty, so data starts at 1
                // with stringData[0] as the empty string.
                let strings = self.host.game_state();
                let at = arg(1) as u32;
                guest.set_byte(at.wrapping_add(4096), 0);
                let mut data_count = 1usize;
                for i in 0..1024 {
                    let value = strings.get(i).map(String::as_str).unwrap_or("");
                    if value.is_empty() || data_count + value.len() + 1 > 16000 {
                        guest.set_word(at.wrapping_add(4 * i as u32), 0);
                        continue;
                    }
                    guest.set_word(at.wrapping_add(4 * i as u32), data_count as i32);
                    guest.write_bytes(at.wrapping_add(4096 + data_count as u32), value.as_bytes());
                    guest.set_byte(at.wrapping_add(4096 + (data_count + value.len()) as u32), 0);
                    data_count += value.len() + 1;
                }
                guest.set_word(at.wrapping_add(4096 + 16000), data_count as i32);
                answer(0)
            }
            51 => {
                let (number, time) = self.host.current_snapshot_number();
                guest.set_word(arg(1) as u32, number);
                guest.set_word(arg(2) as u32, time);
                answer(0)
            }
            52 => match self.host.snapshot(arg(1)) {
                Some(view) => {
                    // snapshot_t (53772 bytes): snapFlags 0, ping 4,
                    // serverTime 8, areamask[32] 12..44, ps 44..512,
                    // numEntities 512, entities[256] 516..53764,
                    // numServerCommands 53764, serverCommandSequence 53768.
                    let at = arg(2) as u32;
                    guest.set_word(at, view.snap_flags);
                    guest.set_word(at.wrapping_add(4), view.ping);
                    guest.set_word(at.wrapping_add(8), view.server_time_ms);
                    guest.write_bytes(at.wrapping_add(12), &view.areamask);
                    for (i, word) in view.player_state.iter().enumerate() {
                        guest.set_word(at.wrapping_add(44 + 4 * i as u32), word.as_i32());
                    }
                    let entities_at = at.wrapping_add(44 + 117 * 4);
                    guest.set_word(entities_at, view.entities.len().min(256) as i32);
                    for (e, entity) in view.entities.iter().take(256).enumerate() {
                        for (i, word) in entity.iter().enumerate() {
                            guest.set_word(
                                entities_at.wrapping_add(4 + ((e * 52 + i) * 4) as u32),
                                word.as_i32(),
                            );
                        }
                    }
                    let tail = at.wrapping_add(53764);
                    // CL_GetSnapshot never populates numServerCommands;
                    // stamp 0 explicitly alongside serverCommandSequence.
                    guest.set_word(tail, 0);
                    guest.set_word(tail.wrapping_add(4), view.server_command_sequence);
                    answer(1)
                }
                None => answer(0),
            },
            53 => match self.host.server_command(arg(1)) {
                Some(command) => {
                    *self.server_cmd_argv = Some(tokenize_command(&command));
                    answer(1)
                }
                None => answer(0),
            },
            54 => answer(self.host.current_cmd_number()),
            55 => match self.host.user_cmd(arg(1)) {
                Some(cmd) => {
                    write_usercmd(guest, arg(2) as u32, &cmd);
                    answer(1)
                }
                None => answer(0),
            },
            56 => {
                self.host.set_user_cmd_value(arg(1), trap.float_arg(2));
                answer(0)
            }
            58 => answer(64 * 1024 * 1024),
            59 => {
                let name = text(guest, arg(1));
                if let Some(font) = self.host.register_font(&name, arg(2))
                    && arg(3) != 0
                {
                    write_font_info(guest, arg(3) as u32, &font);
                }
                answer(0)
            }
            60 => answer(i32::from(self.host.key_is_down(arg(1)))),
            61 => answer(self.host.key_catcher()),
            62 => {
                self.host.set_key_catcher(arg(1));
                answer(0)
            }
            63 => {
                let binding = text(guest, arg(1));
                answer(self.host.key_for_binding(&binding))
            }
            64..=68 => {
                let legacy = LegacyTrap::new(trap.number, &trap.args);
                match self
                    .host
                    .legacy_cgame_trap(legacy, guest.data_mut())
                    .map_err(fault)?
                {
                    LegacyStep::Answer(value) => answer(value),
                    LegacyStep::Nested(_) => Err(Fault::Drop(String::from(
                        "legacy cgame trap nested call unsupported",
                    ))),
                }
            }
            70 => {
                let rt = self.host.real_time();
                answer(write_real_time(guest, arg(1), &rt))
            }
            71 => {
                let at = arg(1) as u32;
                let value = guest.vec3(at);
                guest.set_vec3(
                    at,
                    [
                        snap_component(value[0]),
                        snap_component(value[1]),
                        snap_component(value[2]),
                    ],
                );
                answer(0)
            }
            72 => {
                let name = text(guest, arg(1));
                self.host.remove_command(&name);
                answer(0)
            }
            73 => match self.host.light_for_point(vec3(guest, arg(1))) {
                Some(light) => {
                    if arg(2) != 0 {
                        guest.set_vec3(arg(2) as u32, light.ambient);
                    }
                    if arg(3) != 0 {
                        guest.set_vec3(arg(3) as u32, light.directed);
                    }
                    if arg(4) != 0 {
                        guest.set_vec3(arg(4) as u32, light.direction);
                    }
                    answer(1)
                }
                None => answer(0),
            },
            74..=78 => {
                let call = match trap.number {
                    74 => Cinematic::Play {
                        name: text(guest, arg(1)),
                        x: arg(2),
                        y: arg(3),
                        width: arg(4),
                        height: arg(5),
                        flags: arg(6),
                    },
                    75 => Cinematic::Stop { handle: arg(1) },
                    76 => Cinematic::Run { handle: arg(1) },
                    77 => Cinematic::Draw { handle: arg(1) },
                    _ => Cinematic::SetExtents {
                        handle: arg(1),
                        x: arg(2),
                        y: arg(3),
                        width: arg(4),
                        height: arg(5),
                    },
                };
                answer(self.host.cinematic(call))
            }
            79 => {
                let old = text(guest, arg(1));
                let new = text(guest, arg(2));
                let offset = text(guest, arg(3));
                self.host.remap_shader(&old, &new, &offset);
                answer(0)
            }
            86 => match self.host.entity_token() {
                Some(token) => {
                    guest.write_buffer(
                        arg(1) as u32,
                        arg(2),
                        token.as_bytes(),
                        BufferFill::Strncpyz,
                    );
                    answer(1)
                }
                None => answer(0),
            },
            88 => answer(i32::from(
                self.host.in_pvs(vec3(guest, arg(1)), vec3(guest, arg(2))),
            )),
            89 => answer(self.files.seek(arg(1), arg(2), arg(3))?),
            _ => Err(Fault::Drop(alloc::format!(
                "Bad cgame system trap: {}",
                trap.number
            ))),
        }
    }
}

impl CgameTrapSink for CgameBridge<'_, '_> {
    fn enter(&mut self, call: CgameCall, guest: &dyn GuestAccess) {
        let depth = self.call_depth;
        self.call_depth += 1;
        if let Some(obs) = self.observer.as_deref_mut() {
            let (id, args, arity) = call.export();
            obs.before_call(id, &args[..arity], depth, guest.data());
        }
    }

    fn exit(&mut self, call: CgameCall, value: i32, guest: &dyn GuestAccess) {
        self.call_depth = self.call_depth.saturating_sub(1);
        let depth = self.call_depth;
        if let Some(obs) = self.observer.as_deref_mut() {
            let (id, _, _) = call.export();
            obs.after_call(id, value, depth, guest.data());
        }
    }

    fn dispatch(
        &mut self,
        trap: &Trap,
        guest: &mut dyn GuestAccess,
    ) -> Result<CgameTrapStep, Fault> {
        if let Some(obs) = self.observer.as_deref_mut() {
            obs.before_trap(trap, guest.data());
        }
        let result = self.dispatch_inner(trap, guest);
        if let Ok(CgameTrapStep::Answer(value)) = result
            && let Some(obs) = self.observer.as_deref_mut()
        {
            obs.after_trap(trap, value, guest.data());
        }
        result
    }

    fn nested_done(
        &mut self,
        call: CgameCall,
        answer: Result<i32, Fault>,
        guest: &mut dyn GuestAccess,
    ) -> Result<CgameTrapStep, Fault> {
        let Some(pending) = self.pending.pop() else {
            return Err(Fault::Fatal(String::from(
                "cgame nested_done with no pending trap",
            )));
        };
        let value = answer?;
        let sdk_call = runtime_cgame_call(call);
        let sdk_answer = match sdk_call {
            SdkCgameCall::ConsoleCommand => CgameAnswer::ConsoleCommand {
                handled: value != 0,
            },
            SdkCgameCall::CrosshairPlayer => CgameAnswer::CrosshairPlayer(value),
            SdkCgameCall::LastAttacker => CgameAnswer::LastAttacker(value),
            _ => CgameAnswer::Done,
        };
        let step = self.host.resume(sdk_call, sdk_answer);
        let result = self.step(pending.trap, step);
        if let Ok(CgameTrapStep::Answer(v)) = result
            && let Some(obs) = self.observer.as_deref_mut()
        {
            obs.after_trap(&pending.trap, v, guest.data());
        }
        result
    }
}

/// The QVM UI behind `UiModule`.
pub struct QvmUiAdapter {
    guest: QvmUi,
    files: GuestFiles,
    cvars: CvarCopies,
    observer: Option<Box<dyn AdapterObserver>>,
}

impl QvmUiAdapter {
    pub fn empty() -> Self {
        Self {
            guest: QvmUi::empty(),
            files: GuestFiles::default(),
            cvars: CvarCopies::default(),
            observer: None,
        }
    }

    pub fn load(image: &[u8]) -> Result<Self, ModuleFault> {
        let mut adapter = Self::empty();
        adapter.load_image(image)?;
        Ok(adapter)
    }

    pub fn with_observer(mut self, observer: Box<dyn AdapterObserver>) -> Self {
        self.observer = Some(observer);
        self
    }

    pub fn set_observer(&mut self, observer: Option<Box<dyn AdapterObserver>>) {
        self.observer = observer;
    }

    pub fn load_image(&mut self, image: &[u8]) -> Result<(), ModuleFault> {
        self.guest
            .load(image)
            .map_err(|_| ModuleFault::fatal("VM_Create on UI failed"))?;
        self.files = GuestFiles::default();
        self.cvars = CvarCopies::default();
        if let Some(observer) = self.observer.as_mut() {
            observer.on_load(self.guest.guest_data());
        }
        Ok(())
    }

    pub fn guest_data(&self) -> &[u8] {
        self.guest.guest_data()
    }
}

fn sdk_ui_call(call: SdkUiCall) -> UiCall {
    match call {
        SdkUiCall::Init { in_game_load } => UiCall::Init { in_game_load },
        SdkUiCall::Shutdown => UiCall::Shutdown,
        SdkUiCall::KeyEvent { key, down } => UiCall::KeyEvent { key, down },
        SdkUiCall::MouseEvent { dx, dy } => UiCall::MouseEvent { dx, dy },
        SdkUiCall::Refresh { time_ms } => UiCall::Refresh { time_ms },
        SdkUiCall::IsFullscreen => UiCall::IsFullscreen,
        SdkUiCall::SetActiveMenu { menu } => UiCall::SetActiveMenu { menu },
        SdkUiCall::ConsoleCommand { real_time_ms } => UiCall::ConsoleCommand { real_time_ms },
        SdkUiCall::DrawConnectScreen { overlay } => UiCall::DrawConnectScreen { overlay },
        SdkUiCall::HasUniqueCdKey => UiCall::HasUniqueCdKey,
    }
}

fn runtime_ui_call(call: UiCall) -> Option<SdkUiCall> {
    Some(match call {
        UiCall::GetApiVersion => return None,
        UiCall::Init { in_game_load } => SdkUiCall::Init { in_game_load },
        UiCall::Shutdown => SdkUiCall::Shutdown,
        UiCall::KeyEvent { key, down } => SdkUiCall::KeyEvent { key, down },
        UiCall::MouseEvent { dx, dy } => SdkUiCall::MouseEvent { dx, dy },
        UiCall::Refresh { time_ms } => SdkUiCall::Refresh { time_ms },
        UiCall::IsFullscreen => SdkUiCall::IsFullscreen,
        UiCall::SetActiveMenu { menu } => SdkUiCall::SetActiveMenu { menu },
        UiCall::ConsoleCommand { real_time_ms } => SdkUiCall::ConsoleCommand { real_time_ms },
        UiCall::DrawConnectScreen { overlay } => SdkUiCall::DrawConnectScreen { overlay },
        UiCall::HasUniqueCdKey => SdkUiCall::HasUniqueCdKey,
    })
}

impl UiModule for QvmUiAdapter {
    fn dispatch(
        &mut self,
        host: &mut dyn UiHost,
        call: SdkUiCall,
    ) -> Result<UiAnswer, ModuleFault> {
        let Self {
            guest,
            files,
            cvars,
            observer,
        } = self;
        let mut sink = UiBridge {
            host,
            files,
            cvars,
            observer: observer.as_deref_mut(),
            call_depth: 0,
            pending: Vec::new(),
        };
        let value = guest
            .call(&mut sink, sdk_ui_call(call))
            .map_err(module_fault)?;
        Ok(match call {
            SdkUiCall::IsFullscreen => UiAnswer::IsFullscreen(value != 0),
            SdkUiCall::ConsoleCommand { .. } => UiAnswer::ConsoleCommand {
                handled: value != 0,
            },
            SdkUiCall::HasUniqueCdKey => UiAnswer::HasUniqueCdKey(value != 0),
            _ => UiAnswer::Done,
        })
    }
}

#[derive(Clone, Copy)]
struct PendingUiTrap {
    trap: Trap,
}

struct UiBridge<'a, 'o> {
    host: &'a mut dyn UiHost,
    files: &'a mut GuestFiles,
    cvars: &'a mut CvarCopies,
    observer: Option<&'a mut (dyn AdapterObserver + 'o)>,
    call_depth: usize,
    pending: Vec<PendingUiTrap>,
}

impl UiBridge<'_, '_> {
    fn step(
        &mut self,
        trap: Trap,
        step: Result<HostStep<(), SdkUiCall>, ModuleFault>,
    ) -> Result<UiTrapStep, Fault> {
        match step.map_err(fault)? {
            HostStep::Done(()) => Ok(HostStep::Done(0)),
            HostStep::Nested(call) => {
                if self.pending.len() >= MAX_NESTED_DEPTH {
                    return Err(Fault::Fatal(String::from("nested UI call depth exceeded")));
                }
                self.pending.push(PendingUiTrap { trap });
                Ok(HostStep::Nested(sdk_ui_call(call)))
            }
        }
    }

    fn dispatch_inner(
        &mut self,
        trap: &Trap,
        guest: &mut dyn GuestAccess,
    ) -> Result<UiTrapStep, Fault> {
        if let Some(value) = math_mem_trap(trap, guest, MathTrapMode::Ui) {
            return Ok(HostStep::Done(value));
        }
        let arg = |n: usize| trap.arg(n);
        let answer = |value: i32| Ok(HostStep::Done(value));
        let vec3 = |guest: &dyn GuestAccess, at: i32| {
            if at == 0 {
                [0.0; 3]
            } else {
                guest.vec3(at as u32)
            }
        };
        match trap.number {
            0 => Err(Fault::Drop(text(guest, arg(1)))),
            1 => {
                let message = text(guest, arg(1));
                self.host.print(&message);
                answer(0)
            }
            2 => answer(self.host.milliseconds()),
            3 => {
                let name = text(guest, arg(1));
                let value = text(guest, arg(2));
                self.host.cvar_set(&name, &value).map_err(fault)?;
                answer(0)
            }
            4 => {
                let name = text(guest, arg(1));
                answer(self.host.cvar_value(&name).to_bits() as i32)
            }
            5 => {
                let name = text(guest, arg(1));
                let value = self.host.cvar_string(&name);
                guest.write_buffer(
                    arg(2) as u32,
                    arg(3),
                    value.as_bytes(),
                    BufferFill::Strncpyz,
                );
                answer(0)
            }
            6 => {
                let name = text(guest, arg(1));
                self.host
                    .cvar_set_value(&name, trap.float_arg(2))
                    .map_err(fault)?;
                answer(0)
            }
            7 => {
                let name = text(guest, arg(1));
                self.host.cvar_reset(&name).map_err(fault)?;
                answer(0)
            }
            8 => {
                let name = text(guest, arg(1));
                let value = text(guest, arg(2));
                self.host
                    .cvar_create(&name, &value, arg(3) as u32)
                    .map_err(fault)?;
                answer(0)
            }
            9 => {
                let value = self.host.cvar_info_string(arg(1) as u32);
                guest.write_buffer(
                    arg(2) as u32,
                    arg(3),
                    value.as_bytes(),
                    BufferFill::Strncpyz,
                );
                answer(0)
            }
            10 => answer(self.host.argv().len() as i32),
            11 => {
                let argv = self.host.argv();
                let value = usize::try_from(arg(1))
                    .ok()
                    .and_then(|index| argv.get(index))
                    .cloned()
                    .unwrap_or_default();
                guest.write_buffer(
                    arg(2) as u32,
                    arg(3),
                    value.as_bytes(),
                    BufferFill::Strncpyz,
                );
                answer(0)
            }
            12 => {
                let mode = parse_exec_mode(arg(1))?;
                let command = text(guest, arg(2));
                let step = self.host.cmd_execute_text(mode, &command);
                self.step(*trap, step)
            }
            13 => {
                let name = text(guest, arg(1));
                let host = &mut *self.host;
                let len = self
                    .files
                    .open(guest, name, arg(2), arg(3), |name| host.read_file(name))?;
                answer(len)
            }
            14 => {
                self.files.read(guest, arg(1) as u32, arg(2), arg(3));
                answer(0)
            }
            15 => {
                self.files.write(guest, arg(1) as u32, arg(2), arg(3));
                answer(0)
            }
            16 => {
                if let Some((name, bytes)) = self.files.close(arg(1)) {
                    self.host.write_file(&name, &bytes);
                }
                answer(0)
            }
            17 => {
                let path = text(guest, arg(1));
                let extension = text(guest, arg(2));
                let names = self.host.file_list(&path, &extension);
                let at = arg(3) as u32;
                if arg(4) > 0 {
                    guest.set_byte(at, 0);
                }
                let mut total = 0i32;
                let mut count = 0i32;
                for name in &names {
                    let len = name.len() as i32 + 1;
                    if total + len + 1 >= arg(4) {
                        break;
                    }
                    guest.write_bytes(at.wrapping_add(total as u32), name.as_bytes());
                    guest.set_byte(at.wrapping_add((total + len - 1) as u32), 0);
                    total += len;
                    count += 1;
                }
                answer(count)
            }
            18 => {
                let name = text(guest, arg(1));
                answer(self.host.register_model(&name).raw())
            }
            19 => {
                let name = text(guest, arg(1));
                answer(self.host.register_skin(&name).raw())
            }
            20 => {
                let name = text(guest, arg(1));
                answer(self.host.register_shader_no_mip(&name).raw())
            }
            21 => {
                self.host.clear_scene();
                answer(0)
            }
            22 => {
                let entity = parse_ref_entity(guest, arg(1) as u32);
                self.host.add_ref_entity(&entity);
                answer(0)
            }
            23 => {
                let shader = sdk_types::ShaderHandle::from_raw(arg(1));
                let num_verts = arg(2).max(0) as usize;
                let base = arg(3) as u32;
                let mut verts = Vec::new();
                for v in 0..num_verts {
                    let at = base.wrapping_add((v * 24) as u32);
                    let mut rgba = [0u8; 4];
                    guest.bytes(at.wrapping_add(20), &mut rgba);
                    verts.push((
                        guest.vec3(at),
                        [
                            guest.float(at.wrapping_add(12)),
                            guest.float(at.wrapping_add(16)),
                        ],
                        rgba,
                    ));
                }
                self.host.add_poly(shader, &verts);
                answer(0)
            }
            24 => {
                self.host.add_light(
                    vec3(guest, arg(1)),
                    trap.float_arg(2),
                    [trap.float_arg(3), trap.float_arg(4), trap.float_arg(5)],
                );
                answer(0)
            }
            25 => {
                let view = parse_ref_def(guest, arg(1) as u32);
                self.host.render_scene(&view).map_err(fault)?;
                answer(0)
            }
            26 => {
                if arg(1) == 0 {
                    self.host.set_color(None);
                } else {
                    let at = arg(1) as u32;
                    self.host.set_color(Some([
                        guest.float(at),
                        guest.float(at.wrapping_add(4)),
                        guest.float(at.wrapping_add(8)),
                        guest.float(at.wrapping_add(12)),
                    ]));
                }
                answer(0)
            }
            27 => {
                self.host.draw_stretch_pic(
                    trap.float_arg(1),
                    trap.float_arg(2),
                    trap.float_arg(3),
                    trap.float_arg(4),
                    trap.float_arg(5),
                    trap.float_arg(6),
                    trap.float_arg(7),
                    trap.float_arg(8),
                    sdk_types::ShaderHandle::from_raw(arg(9)),
                );
                answer(0)
            }
            28 => {
                let step = self.host.update_screen();
                self.step(*trap, step)
            }
            29 => {
                let name = text(guest, arg(6));
                match self.host.lerp_tag(
                    sdk_types::ModelHandle::from_raw(arg(2)),
                    arg(3),
                    arg(4),
                    trap.float_arg(5),
                    &name,
                ) {
                    Some((origin, axis)) => {
                        // orientation_t: origin first, then axis[3].
                        let at = arg(1) as u32;
                        guest.set_vec3(at, origin);
                        for (i, row) in axis.iter().enumerate() {
                            guest.set_vec3(at.wrapping_add(12 + 12 * i as u32), *row);
                        }
                        answer(1)
                    }
                    None => answer(0),
                }
            }
            31 => {
                let name = text(guest, arg(1));
                answer(self.host.register_sound(&name).raw())
            }
            32 => {
                self.host
                    .start_local_sound(sdk_types::SoundHandle::from_raw(arg(1)), arg(2));
                answer(0)
            }
            33 => {
                let name = self.host.key_name(arg(1));
                guest.write_buffer(arg(2) as u32, arg(3), name.as_bytes(), BufferFill::Strncpyz);
                answer(0)
            }
            34 => {
                let binding = self.host.key_binding(arg(1));
                guest.write_buffer(
                    arg(2) as u32,
                    arg(3),
                    binding.as_bytes(),
                    BufferFill::Strncpyz,
                );
                answer(0)
            }
            35 => {
                let binding = text(guest, arg(2));
                self.host.set_key_binding(arg(1), &binding);
                answer(0)
            }
            36 => answer(i32::from(self.host.key_is_down(arg(1)))),
            37 => answer(i32::from(self.host.key_overstrike_mode())),
            38 => {
                self.host.set_key_overstrike_mode(arg(1) != 0);
                answer(0)
            }
            39 => {
                self.host.clear_key_states();
                answer(0)
            }
            40 => answer(self.host.key_catcher()),
            41 => {
                self.host.set_key_catcher(arg(1));
                answer(0)
            }
            42 => {
                let value = self.host.clipboard();
                guest.write_buffer(
                    arg(1) as u32,
                    arg(2),
                    value.as_bytes(),
                    BufferFill::Strncpyz,
                );
                answer(0)
            }
            43 => {
                let config = self.host.gl_config();
                write_gl_config(guest, arg(1) as u32, &config);
                answer(0)
            }
            44 => {
                // uiClientState_t: connState, connectPacketCount,
                // clientNum, then three MAX_STRING_CHARS buffers.
                let state = self.host.client_state();
                let at = arg(1) as u32;
                guest.set_word(at, state.conn_state);
                guest.set_word(at.wrapping_add(4), state.connect_packet_count);
                guest.set_word(at.wrapping_add(8), state.client_num);
                for (i, text) in [
                    &state.server_name,
                    &state.update_info_string,
                    &state.message_string,
                ]
                .iter()
                .enumerate()
                {
                    guest.write_buffer(
                        at.wrapping_add(12 + 1024 * i as u32),
                        1024,
                        text.as_bytes(),
                        BufferFill::Strncpyz,
                    );
                }
                answer(0)
            }
            45 => {
                // GetConfigString (cl_ui.c:684): out-of-range
                // (including negative) returns false without
                // clamping to index 0; unset writes one NUL and
                // answers false; present answers true.
                let index = arg(1);
                if !(0..server::ENTRIES as i32).contains(&index) {
                    return answer(0);
                }
                let value = self.host.configstring(index as usize);
                if value.is_empty() {
                    if arg(3) > 0 {
                        guest.set_byte(arg(2) as u32, 0);
                    }
                    answer(0)
                } else {
                    guest.write_buffer(
                        arg(2) as u32,
                        arg(3),
                        value.as_bytes(),
                        BufferFill::Strncpyz,
                    );
                    answer(1)
                }
            }
            50 => {
                let name = text(guest, arg(2));
                let default = text(guest, arg(3));
                let value = self.host.cvar_register(&name, &default, arg(4) as u32);
                if arg(1) != 0 {
                    let handle = self.cvars.register(&name);
                    write_cvar_copy(guest, arg(1) as u32, handle, &value);
                }
                answer(0)
            }
            51 => {
                if arg(1) != 0 {
                    let at = arg(1) as u32;
                    let handle = guest.word(at);
                    if let Some(name) = self.cvars.name(handle).map(String::from) {
                        let value = self.host.cvar_update(&name);
                        write_cvar_copy(guest, at, handle, &value);
                    }
                }
                answer(0)
            }
            52 => answer(64 * 1024 * 1024),
            55 => {
                let name = text(guest, arg(1));
                if let Some(font) = self.host.register_font(&name, arg(2))
                    && arg(3) != 0
                {
                    write_font_info(guest, arg(3) as u32, &font);
                }
                answer(0)
            }
            56 => {
                let (mins, maxs) = self
                    .host
                    .model_bounds(sdk_types::ModelHandle::from_raw(arg(1)));
                guest.set_vec3(arg(2) as u32, mins);
                guest.set_vec3(arg(3) as u32, maxs);
                answer(0)
            }
            62 => {
                self.host.stop_background_track();
                answer(0)
            }
            63 => {
                let intro = text(guest, arg(1));
                let loop_track = text(guest, arg(2));
                self.host.start_background_track(&intro, &loop_track);
                answer(0)
            }
            64 => {
                let rt = self.host.real_time();
                answer(write_real_time(guest, arg(1), &rt))
            }
            75..=79 => {
                let call = match trap.number {
                    75 => Cinematic::Play {
                        name: text(guest, arg(1)),
                        x: arg(2),
                        y: arg(3),
                        width: arg(4),
                        height: arg(5),
                        flags: arg(6),
                    },
                    76 => Cinematic::Stop { handle: arg(1) },
                    77 => Cinematic::Run { handle: arg(1) },
                    78 => Cinematic::Draw { handle: arg(1) },
                    _ => Cinematic::SetExtents {
                        handle: arg(1),
                        x: arg(2),
                        y: arg(3),
                        width: arg(4),
                        height: arg(5),
                    },
                };
                answer(self.host.cinematic(call))
            }
            80 => {
                let old = text(guest, arg(1));
                let new = text(guest, arg(2));
                let offset = text(guest, arg(3));
                self.host.remap_shader(&old, &new, &offset);
                answer(0)
            }
            86 => answer(self.files.seek(arg(1), arg(2), arg(3))?),
            // Legacy UI: CD key, PunkBuster, server
            // browser, script tokenizer. Adapter-only,
            // routed whole to the legacy sub-trait.
            46..=49 | 53 | 54 | 57..=61 | 65..=74 | 81..=85 | 87 => {
                let legacy = LegacyTrap::new(trap.number, &trap.args);
                match self
                    .host
                    .legacy_ui_trap(legacy, guest.data_mut())
                    .map_err(fault)?
                {
                    LegacyStep::Answer(value) => answer(value),
                    LegacyStep::Nested(_) => Err(Fault::Drop(String::from(
                        "legacy UI trap nested call unsupported",
                    ))),
                }
            }
            _ => Err(Fault::Drop(alloc::format!(
                "Bad UI system trap: {}",
                trap.number
            ))),
        }
    }
}

impl UiTrapSink for UiBridge<'_, '_> {
    fn enter(&mut self, call: UiCall, guest: &dyn GuestAccess) {
        let depth = self.call_depth;
        self.call_depth += 1;
        if let Some(obs) = self.observer.as_deref_mut() {
            let (id, args, arity) = call.export();
            obs.before_call(id, &args[..arity], depth, guest.data());
        }
    }

    fn exit(&mut self, call: UiCall, value: i32, guest: &dyn GuestAccess) {
        self.call_depth = self.call_depth.saturating_sub(1);
        let depth = self.call_depth;
        if let Some(obs) = self.observer.as_deref_mut() {
            let (id, _, _) = call.export();
            obs.after_call(id, value, depth, guest.data());
        }
    }

    fn dispatch(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<UiTrapStep, Fault> {
        if let Some(obs) = self.observer.as_deref_mut() {
            obs.before_trap(trap, guest.data());
        }
        let result = self.dispatch_inner(trap, guest);
        if let Ok(HostStep::Done(value)) = result
            && let Some(obs) = self.observer.as_deref_mut()
        {
            obs.after_trap(trap, value, guest.data());
        }
        result
    }

    fn nested_done(
        &mut self,
        call: UiCall,
        answer: Result<i32, Fault>,
        guest: &mut dyn GuestAccess,
    ) -> Result<UiTrapStep, Fault> {
        let Some(pending) = self.pending.pop() else {
            return Err(Fault::Fatal(String::from(
                "UI nested_done with no pending trap",
            )));
        };
        let value = answer?;
        let Some(sdk_call) = runtime_ui_call(call) else {
            if let Some(obs) = self.observer.as_deref_mut() {
                obs.after_trap(&pending.trap, value, guest.data());
            }
            return Ok(HostStep::Done(value));
        };
        let sdk_answer = match sdk_call {
            SdkUiCall::IsFullscreen => UiAnswer::IsFullscreen(value != 0),
            SdkUiCall::ConsoleCommand { .. } => UiAnswer::ConsoleCommand {
                handled: value != 0,
            },
            SdkUiCall::HasUniqueCdKey => UiAnswer::HasUniqueCdKey(value != 0),
            _ => UiAnswer::Done,
        };
        let step = self.host.resume(sdk_call, sdk_answer);
        let result = self.step(pending.trap, step);
        if let Ok(HostStep::Done(v)) = result
            && let Some(obs) = self.observer.as_deref_mut()
        {
            obs.after_trap(&pending.trap, v, guest.data());
        }
        result
    }
}

/// Boxed module constructors for the QVM slots, the
/// `ModuleSpec` registration shape. Mixed slots register
/// these beside native constructors per slot.
pub fn qvm_game_module() -> Box<dyn GameModule> {
    Box::new(QvmGameAdapter::empty())
}
pub fn qvm_cgame_module() -> Box<dyn CgameModule> {
    Box::new(QvmCgameAdapter::empty())
}
pub fn qvm_ui_module() -> Box<dyn UiModule> {
    Box::new(QvmUiAdapter::empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server_host::GuestBytes;
    use alloc::vec;
    use cgame_api::{LegacyCgame, MarkFragment, MarkFragments, PointLight, SnapshotView};
    use game_api::{CvarValue, LegacyBotlib, sv_flags};
    use sdk_types::{
        GlyphInfo, ModelHandle, ShaderHandle, SkinHandle, SoundHandle, Trace, UserCmd,
    };
    use ui_api::{ClientState, LegacyUi, conn_state};

    #[derive(Default)]
    struct RecordingObserver {
        events: Vec<String>,
    }

    impl AdapterObserver for RecordingObserver {
        fn on_load(&mut self, guest: &[u8]) {
            self.events.push(alloc::format!("load:{}", guest.len()));
        }
        fn before_call(&mut self, export: i32, args: &[i32], depth: usize, _guest: &[u8]) {
            self.events
                .push(alloc::format!("enter:{export}:{depth}:{}", args.len()));
        }
        fn after_call(&mut self, export: i32, ret: i32, depth: usize, _guest: &[u8]) {
            self.events
                .push(alloc::format!("exit:{export}:{depth}:{ret}"));
        }
        fn before_trap(&mut self, trap: &Trap, _guest: &[u8]) {
            self.events.push(alloc::format!("before:{}", trap.number));
        }
        fn after_trap(&mut self, trap: &Trap, ret: i32, _guest: &[u8]) {
            self.events
                .push(alloc::format!("after:{}:{ret}", trap.number));
        }
    }

    fn guest_with(strings: &[(u32, &str)]) -> GuestBytes {
        let mut guest = GuestBytes::new(1 << 16);
        for (at, value) in strings {
            guest.write_bytes(*at, value.as_bytes());
            guest.set_byte(at + value.len() as u32, 0);
        }
        guest
    }

    fn sample_real_time() -> RealTime {
        RealTime {
            seconds: 1_735_000_123,
            tm_sec: 3,
            tm_min: 15,
            tm_hour: 9,
            tm_mday: 28,
            tm_mon: 11,
            tm_year: 126,
            tm_wday: 1,
            tm_yday: 361,
            tm_isdst: 0,
        }
    }

    fn sample_gl_config() -> GlConfig {
        GlConfig {
            renderer_string: String::from("WebGL2-Test"),
            vendor_string: String::from("IdTech3-Test"),
            version_string: String::from("2.0.0"),
            extensions_string: String::from("GL_EXT_a GL_EXT_b"),
            max_texture_size: 4096,
            num_texture_units: 8,
            color_bits: 32,
            depth_bits: 24,
            stencil_bits: 8,
            driver_type: 1,
            hardware_type: 2,
            device_supports_gamma: true,
            texture_compression: 1,
            texture_env_add_available: true,
            vid_width: 1280,
            vid_height: 720,
            window_aspect: 1280.0 / 720.0,
            display_frequency: 60,
            is_fullscreen: true,
            stereo_enabled: true,
            smp_active: true,
        }
    }

    fn assert_gl_config_in_guest(guest: &GuestBytes, at: u32, expected: &GlConfig) {
        assert_eq!(guest.string(at), expected.renderer_string.as_bytes());
        assert_eq!(guest.string(at + 1024), expected.vendor_string.as_bytes());
        assert_eq!(guest.string(at + 2048), expected.version_string.as_bytes());
        assert_eq!(
            guest.string(at + 3072),
            expected.extensions_string.as_bytes()
        );
        assert_eq!(guest.word(at + 11264), expected.max_texture_size);
        assert_eq!(guest.word(at + 11268), expected.num_texture_units);
        assert_eq!(guest.word(at + 11272), expected.color_bits);
        assert_eq!(guest.word(at + 11276), expected.depth_bits);
        assert_eq!(guest.word(at + 11280), expected.stencil_bits);
        assert_eq!(guest.word(at + 11284), expected.driver_type);
        assert_eq!(guest.word(at + 11288), expected.hardware_type);
        assert_eq!(
            guest.word(at + 11292),
            i32::from(expected.device_supports_gamma)
        );
        assert_eq!(guest.word(at + 11296), expected.texture_compression);
        assert_eq!(
            guest.word(at + 11300),
            i32::from(expected.texture_env_add_available)
        );
        assert_eq!(guest.word(at + 11304), expected.vid_width);
        assert_eq!(guest.word(at + 11308), expected.vid_height);
        assert_eq!(guest.float(at + 11312), expected.window_aspect);
        assert_eq!(guest.word(at + 11316), expected.display_frequency);
        assert_eq!(guest.word(at + 11320), i32::from(expected.is_fullscreen));
        assert_eq!(guest.word(at + 11324), i32::from(expected.stereo_enabled));
        assert_eq!(guest.word(at + 11328), i32::from(expected.smp_active));
    }

    fn write_sample_ref_entity(guest: &mut GuestBytes, at: u32) -> RefEntity {
        let ent = RefEntity {
            re_type: sdk_types::ref_entity_type::RAIL_CORE,
            renderfx: sdk_types::render_fx::DEPTHHACK | sdk_types::render_fx::LIGHTING_ORIGIN,
            model: ModelHandle::from_raw(7),
            lighting_origin: [1.0, 2.0, 3.0],
            shadow_plane: 12.5,
            axis: [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
            non_normalized_axes: true,
            origin: [10.0, 20.0, 30.0],
            frame: 4,
            old_origin: [9.0, 19.0, 29.0],
            old_frame: 3,
            backlerp: 0.25,
            skin_num: 5,
            skin: SkinHandle::from_raw(11),
            custom_shader: ShaderHandle::from_raw(13),
            shader_rgba: [10, 20, 30, 255],
            shader_tex_coord: [0.5, 0.75],
            shader_time: 2.5,
            radius: 16.0,
            rotation: 45.0,
        };
        guest.set_word(at, ent.re_type);
        guest.set_word(at + 4, ent.renderfx);
        guest.set_word(at + 8, ent.model.raw());
        guest.set_vec3(at + 12, ent.lighting_origin);
        guest.set_float(at + 24, ent.shadow_plane);
        guest.set_vec3(at + 28, ent.axis[0]);
        guest.set_vec3(at + 40, ent.axis[1]);
        guest.set_vec3(at + 52, ent.axis[2]);
        guest.set_word(at + 64, i32::from(ent.non_normalized_axes));
        guest.set_vec3(at + 68, ent.origin);
        guest.set_word(at + 80, ent.frame);
        guest.set_vec3(at + 84, ent.old_origin);
        guest.set_word(at + 96, ent.old_frame);
        guest.set_float(at + 100, ent.backlerp);
        guest.set_word(at + 104, ent.skin_num);
        guest.set_word(at + 108, ent.skin.raw());
        guest.set_word(at + 112, ent.custom_shader.raw());
        guest.write_bytes(at + 116, &ent.shader_rgba);
        guest.set_float(at + 120, ent.shader_tex_coord[0]);
        guest.set_float(at + 124, ent.shader_tex_coord[1]);
        guest.set_float(at + 128, ent.shader_time);
        guest.set_float(at + 132, ent.radius);
        guest.set_float(at + 136, ent.rotation);
        ent
    }

    fn write_sample_ref_def(guest: &mut GuestBytes, at: u32) -> SceneView {
        let mut areamask = [0u8; 32];
        areamask[0] = 0xAA;
        areamask[31] = 0x55;
        let mut text = [[0u8; 32]; 8];
        text[0][..5].copy_from_slice(b"HELLO");
        text[7][..3].copy_from_slice(b"END");
        let view = SceneView {
            x: 10,
            y: 20,
            width: 640,
            height: 480,
            fov: [90.0, 73.74],
            origin: [100.0, 200.0, 300.0],
            axis: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            time_ms: 4321,
            rdflags: sdk_types::scene_flags::NOWORLDMODEL,
            areamask,
            text,
        };
        guest.set_word(at, view.x);
        guest.set_word(at + 4, view.y);
        guest.set_word(at + 8, view.width);
        guest.set_word(at + 12, view.height);
        guest.set_float(at + 16, view.fov[0]);
        guest.set_float(at + 20, view.fov[1]);
        guest.set_vec3(at + 24, view.origin);
        guest.set_vec3(at + 36, view.axis[0]);
        guest.set_vec3(at + 48, view.axis[1]);
        guest.set_vec3(at + 60, view.axis[2]);
        guest.set_word(at + 72, view.time_ms);
        guest.set_word(at + 76, view.rdflags);
        guest.write_bytes(at + 80, &view.areamask);
        for (i, row) in view.text.iter().enumerate() {
            guest.write_bytes(at + 112 + (i * 32) as u32, row);
        }
        view
    }

    fn sample_font() -> Box<FontInfo> {
        let mut font = Box::new(FontInfo {
            glyph_scale: 0.75,
            ..FontInfo::default()
        });
        font.name[..8].copy_from_slice(b"testfont");
        let mut shader_name = [0u8; 32];
        shader_name[..6].copy_from_slice(b"glyphA");
        font.glyphs[b'A' as usize] = GlyphInfo {
            height: 24,
            top: 20,
            bottom: -4,
            pitch: 16,
            x_skip: 18,
            image_width: 256,
            image_height: 256,
            s: 0.125,
            t: 0.25,
            s2: 0.375,
            t2: 0.5,
            glyph: ShaderHandle::from_raw(42),
            shader_name,
        };
        font
    }

    fn assert_font_in_guest(guest: &GuestBytes, at: u32, expected: &FontInfo) {
        let g = at + (b'A' as u32) * 80;
        let eg = expected.glyphs[b'A' as usize];
        assert_eq!(guest.word(g), eg.height);
        assert_eq!(guest.word(g + 4), eg.top);
        assert_eq!(guest.word(g + 8), eg.bottom);
        assert_eq!(guest.word(g + 12), eg.pitch);
        assert_eq!(guest.word(g + 16), eg.x_skip);
        assert_eq!(guest.word(g + 20), eg.image_width);
        assert_eq!(guest.word(g + 24), eg.image_height);
        assert_eq!(guest.float(g + 28), eg.s);
        assert_eq!(guest.float(g + 32), eg.t);
        assert_eq!(guest.float(g + 36), eg.s2);
        assert_eq!(guest.float(g + 40), eg.t2);
        assert_eq!(guest.word(g + 44), eg.glyph.raw());
        let mut shader_name = [0u8; 32];
        guest.bytes(g + 48, &mut shader_name);
        assert_eq!(shader_name, eg.shader_name);
        let tail = at + 256 * 80;
        assert_eq!(guest.float(tail), expected.glyph_scale);
        let mut name = [0u8; 64];
        guest.bytes(tail + 4, &mut name);
        assert_eq!(name, expected.name);
    }

    // -----------------------------------------------------------------
    // Game bridge and adapter tests
    // -----------------------------------------------------------------

    #[derive(Default)]
    struct RecordingGameHost {
        log: Vec<String>,
        configstrings: BTreeMap<usize, String>,
        userinfos: BTreeMap<u32, String>,
        botlib: Vec<i32>,
        botlib_nest: bool,
        console_modes: Vec<(ExecMode, String)>,
        last_trace_bounds: Option<([f32; 3], [f32; 3], bool)>,
        overflow_seat: Option<Seat>,
        files: BTreeMap<String, Vec<u8>>,
        user_cmds: BTreeMap<u32, UserCmd>,
    }

    impl LegacyBotlib for RecordingGameHost {
        fn botlib_trap(
            &mut self,
            trap: LegacyTrap,
            _guest: &mut [u8],
        ) -> Result<LegacyStep<SdkGameCall>, ModuleFault> {
            self.botlib.push(trap.number);
            if self.botlib_nest {
                return Ok(LegacyStep::Nested(SdkGameCall::ClientThink {
                    seat: Seat::new(1),
                }));
            }
            Ok(LegacyStep::Answer(7))
        }

        fn botlib_resume(
            &mut self,
            call: SdkGameCall,
            _answer: SdkGameAnswer,
            _guest: &mut [u8],
        ) -> Result<LegacyStep<SdkGameCall>, ModuleFault> {
            self.log.push(alloc::format!("botlib_resume:{call:?}"));
            Ok(LegacyStep::Answer(11))
        }
    }

    impl GameHost for RecordingGameHost {
        fn print(&mut self, message: &str) {
            self.log.push(alloc::format!("print:{message}"));
        }
        fn milliseconds(&mut self) -> i32 {
            1234
        }
        fn cvar_register(&mut self, name: &str, default: &str, _flags: u32) -> CvarValue {
            self.log.push(alloc::format!("register:{name}={default}"));
            CvarValue {
                modification_count: 5,
                value: 1.5,
                integer: 1,
                string: String::from(default),
            }
        }
        fn cvar_update(&mut self, name: &str) -> CvarValue {
            CvarValue {
                modification_count: 9,
                value: 2.5,
                integer: 2,
                string: alloc::format!("updated:{name}"),
            }
        }
        fn cvar_set(&mut self, name: &str, value: &str) -> Result<(), ModuleFault> {
            if name == "rconPassword" {
                return Err(ModuleFault::drop("protected cvar"));
            }
            self.log.push(alloc::format!("set:{name}={value}"));
            Ok(())
        }
        fn configstring(&mut self, index: usize) -> String {
            self.configstrings.get(&index).cloned().unwrap_or_default()
        }
        fn set_configstring(
            &mut self,
            world: &dyn WorldEntities,
            index: usize,
            value: &str,
        ) -> Result<HostStep<(), SdkGameCall>, ModuleFault> {
            self.configstrings.insert(index, String::from(value));
            if let Some(seat) = self.overflow_seat
                && (world.sv_flags(seat.index()) & sv_flags::NOSERVERINFO) == 0
            {
                return Ok(HostStep::Nested(SdkGameCall::ClientDisconnect { seat }));
            }
            Ok(HostStep::Done(()))
        }
        fn userinfo(&mut self, seat: Seat) -> String {
            self.userinfos.get(&seat.get()).cloned().unwrap_or_default()
        }
        fn set_userinfo(&mut self, seat: Seat, value: &str) {
            self.userinfos.insert(seat.get(), String::from(value));
        }
        fn send_console_command(&mut self, mode: ExecMode, command: &str) {
            self.console_modes.push((mode, String::from(command)));
        }
        fn send_server_command(
            &mut self,
            seat: Option<Seat>,
            command: &str,
        ) -> Result<HostStep<(), SdkGameCall>, ModuleFault> {
            self.log.push(alloc::format!("svcmd:{seat:?}:{command}"));
            Ok(HostStep::Done(()))
        }
        fn drop_client(
            &mut self,
            seat: Seat,
            reason: &str,
        ) -> Result<HostStep<(), SdkGameCall>, ModuleFault> {
            self.log
                .push(alloc::format!("drop:{}:{reason}", seat.get()));
            Ok(HostStep::Nested(SdkGameCall::ClientDisconnect { seat }))
        }
        fn link_entity(&mut self, world: &mut dyn WorldEntities, number: usize) {
            world.set_linked(number, true);
            self.log.push(alloc::format!("link:{number}"));
        }
        fn unlink_entity(&mut self, world: &mut dyn WorldEntities, number: usize) {
            world.set_linked(number, false);
            self.log.push(alloc::format!("unlink:{number}"));
        }
        fn entities_in_box(
            &mut self,
            _world: &dyn WorldEntities,
            _mins: sdk_types::Vec3,
            _maxs: sdk_types::Vec3,
            list: &mut [i32],
        ) -> usize {
            if !list.is_empty() {
                list[0] = 3;
                1
            } else {
                0
            }
        }
        fn trace(
            &mut self,
            _world: &dyn WorldEntities,
            _start: sdk_types::Vec3,
            mins: sdk_types::Vec3,
            maxs: sdk_types::Vec3,
            end: sdk_types::Vec3,
            _pass: i32,
            _mask: i32,
        ) -> Trace {
            self.last_trace_bounds = Some((mins, maxs, false));
            Trace {
                fraction: 0.5,
                end,
                plane_normal: [0.0, 0.0, 1.0],
                plane_dist: 64.0,
                plane_type: 2,
                plane_signbits: 5,
                surface_flags: 0x10,
                contents: 1,
                entity: 1022,
                all_solid: false,
                start_solid: false,
            }
        }
        fn trace_capsule(
            &mut self,
            world: &dyn WorldEntities,
            start: sdk_types::Vec3,
            mins: sdk_types::Vec3,
            maxs: sdk_types::Vec3,
            end: sdk_types::Vec3,
            pass: i32,
            mask: i32,
        ) -> Trace {
            let t = self.trace(world, start, mins, maxs, end, pass, mask);
            self.last_trace_bounds = Some((mins, maxs, true));
            t
        }
        fn point_contents(
            &mut self,
            _world: &dyn WorldEntities,
            _point: sdk_types::Vec3,
            _pass: i32,
        ) -> i32 {
            1
        }
        fn in_pvs(&mut self, _eye: sdk_types::Vec3, _target: sdk_types::Vec3) -> bool {
            true
        }
        fn in_pvs_ignore_portals(
            &mut self,
            _eye: sdk_types::Vec3,
            _target: sdk_types::Vec3,
        ) -> bool {
            true
        }
        fn set_brush_model(
            &mut self,
            world: &mut dyn WorldEntities,
            number: usize,
            name: &str,
        ) -> Result<(), ModuleFault> {
            if !name.starts_with('*') {
                return Err(ModuleFault::drop("not a brush model"));
            }
            world.set_bmodel(number, true);
            self.log.push(alloc::format!("bmodel:{number}:{name}"));
            Ok(())
        }
        fn bot_allocate_client(&mut self, world: &mut dyn WorldEntities) -> Option<Seat> {
            world.set_number(1, 1);
            Some(Seat::new(1))
        }
        fn bot_free_client(
            &mut self,
            world: &mut dyn WorldEntities,
            seat: Seat,
        ) -> Result<(), ModuleFault> {
            if seat.get() >= 8 {
                return Err(ModuleFault::drop("bad clientNum"));
            }
            let flags = world.sv_flags(seat.index());
            world.set_sv_flags(seat.index(), flags & !sv_flags::BOT);
            self.log.push(alloc::format!("botfree:{}", seat.get()));
            Ok(())
        }
        fn user_cmd(&mut self, seat: Seat) -> Option<UserCmd> {
            self.user_cmds.get(&seat.get()).copied()
        }
        fn read_file(&mut self, name: &str) -> Option<Vec<u8>> {
            self.files
                .get(name)
                .cloned()
                .or_else(|| (name == "exists.txt").then(|| b"file-bytes".to_vec()))
        }
        fn write_file(&mut self, name: &str, bytes: &[u8]) -> bool {
            self.files.insert(String::from(name), bytes.to_vec());
            true
        }
        fn argv(&mut self) -> Vec<String> {
            vec![String::from("cmd"), String::from("arg")]
        }
        fn real_time(&mut self) -> RealTime {
            sample_real_time()
        }
        fn server_info(&mut self) -> String {
            String::from("\\mapname\\dm1")
        }
        fn cvar_reset(&mut self, name: &str) -> Result<(), ModuleFault> {
            if name == "rconPassword" {
                return Err(ModuleFault::drop("protected cvar"));
            }
            self.log.push(alloc::format!("reset:{name}"));
            Ok(())
        }
        fn cvar_value(&mut self, _name: &str) -> CvarValue {
            CvarValue {
                modification_count: 3,
                value: 7.0,
                integer: 7,
                string: String::from("7"),
            }
        }
        fn adjust_area_portal_state(&mut self, entity: usize, open: bool) {
            self.log.push(alloc::format!("portal:{entity}:{open}"));
        }
        fn areas_connected(&mut self, _area1: i32, _area2: i32) -> bool {
            true
        }
        fn entity_contact(
            &mut self,
            _world: &dyn WorldEntities,
            _mins: sdk_types::Vec3,
            _maxs: sdk_types::Vec3,
            entity: usize,
            capsule: bool,
        ) -> bool {
            self.log.push(alloc::format!("contact:{entity}:{capsule}"));
            true
        }
        fn entity_token(&mut self) -> Option<String> {
            Some(String::from("worldspawn"))
        }
        fn file_list(&mut self, _directory: &str, _extension: &str) -> Vec<String> {
            vec![String::from("a.cfg"), String::from("b.cfg")]
        }
        fn debug_polygon_create(
            &mut self,
            _color: i32,
            _points: &[sdk_types::Vec3],
        ) -> Option<i32> {
            Some(1)
        }
        fn debug_polygon_delete(&mut self, _handle: i32) {}
        fn resume(
            &mut self,
            world: &mut dyn WorldEntities,
            call: SdkGameCall,
            _answer: SdkGameAnswer,
        ) -> Result<HostStep<(), SdkGameCall>, ModuleFault> {
            if let SdkGameCall::ClientDisconnect { seat } = call {
                let flags = world.sv_flags(seat.index());
                world.set_sv_flags(seat.index(), flags & !sv_flags::BOT);
            }
            self.log.push(alloc::format!("resume:{call:?}"));
            Ok(HostStep::Done(()))
        }
    }

    #[test]
    fn game_bridge_decodes_core_traps_and_fixed_abi_details() {
        let mut host = RecordingGameHost::default();
        host.user_cmds.insert(
            1,
            UserCmd {
                server_time: 500,
                angles: [10, 20, 30],
                buttons: 1,
                weapon: 4,
                forward: 127,
                right: -64,
                up: 0,
            },
        );
        let mut located = None;
        let mut files = GuestFiles::default();
        let mut cvars = CvarCopies::default();
        let mut observer = RecordingObserver::default();
        let mut guest = guest_with(&[
            (100, "hello"),
            (200, "sv_test"),
            (300, "42"),
            (400, "mapname"),
            (450, "*2"),
            (470, "exists.txt"),
            (490, "say hi"),
            (510, "rconPassword"),
        ]);
        // Put non-zero garbage at guest address 0 to prove NULL
        // pointer handling never reads or writes offset 0.
        guest.set_vec3(0, [99.0, 88.0, 77.0]);
        let mut bridge = GameBridge {
            host: &mut host,
            located: &mut located,
            files: &mut files,
            cvars: &mut cvars,
            observer: Some(&mut observer),
            pending: Vec::new(),
        };

        // Print + milliseconds.
        assert_eq!(
            bridge.dispatch(&Trap::new(0, &[100]), &mut guest).unwrap(),
            TrapStep::Answer(0)
        );
        assert_eq!(
            bridge.dispatch(&Trap::new(2, &[]), &mut guest).unwrap(),
            TrapStep::Answer(1234)
        );

        // Cvar register + update write real modificationCount (+4).
        bridge
            .dispatch(&Trap::new(3, &[1000, 200, 300, 0]), &mut guest)
            .unwrap();
        assert_eq!(guest.word(1004), 5);
        assert_eq!(guest.float(1008), 1.5);
        assert_eq!(guest.string(1016), b"42");
        bridge.dispatch(&Trap::new(4, &[1000]), &mut guest).unwrap();
        assert_eq!(guest.word(1004), 9);
        assert_eq!(guest.string(1016), b"updated:sv_test");
        // Protected cvar set and reset both fault.
        assert!(
            bridge
                .dispatch(&Trap::new(5, &[510, 300]), &mut guest)
                .is_err()
        );
        assert!(
            bridge
                .dispatch(&Trap::new(5, &[510, 0]), &mut guest)
                .is_err()
        );

        // FS_FOPEN with NULL handle pointer queries size without leaking handle.
        assert_eq!(
            bridge
                .dispatch(&Trap::new(10, &[470, 0, 0]), &mut guest)
                .unwrap(),
            TrapStep::Answer(10)
        );
        assert!(bridge.files.open.is_empty());
        assert_eq!(bridge.files.next, 0);
        // NULL handle pointer on write mode faults; bad mode faults fatally.
        assert!(
            bridge
                .dispatch(&Trap::new(10, &[470, 0, 1]), &mut guest)
                .is_err()
        );
        assert_eq!(
            bridge
                .dispatch(&Trap::new(10, &[470, 1500, 9]), &mut guest)
                .unwrap_err(),
            Fault::Fatal(String::from("FS_FOpenFileByMode: bad mode"))
        );

        // G_SEND_CONSOLE_COMMAND preserves exec_when and faults on bad mode.
        bridge
            .dispatch(&Trap::new(14, &[0, 490]), &mut guest)
            .unwrap();
        bridge
            .dispatch(&Trap::new(14, &[1, 490]), &mut guest)
            .unwrap();
        bridge
            .dispatch(&Trap::new(14, &[2, 490]), &mut guest)
            .unwrap();
        assert_eq!(
            bridge
                .dispatch(&Trap::new(14, &[9, 490]), &mut guest)
                .unwrap_err(),
            Fault::Fatal(String::from("Cbuf_ExecuteText: bad exec_when"))
        );

        // LocateGameData: entities at 4096, stride 512, count 4.
        bridge
            .dispatch(&Trap::new(15, &[4096, 4, 512, 8192, 512]), &mut guest)
            .unwrap();
        let ent2 = 4096 + 2 * 512;
        // Entity pointer decoding on traps 23, 28, 30, 31, 33, 44.
        bridge
            .dispatch(&Trap::new(23, &[ent2, 450]), &mut guest)
            .unwrap();
        bridge
            .dispatch(&Trap::new(28, &[ent2, 1]), &mut guest)
            .unwrap();
        bridge
            .dispatch(&Trap::new(30, &[ent2]), &mut guest)
            .unwrap();
        bridge
            .dispatch(&Trap::new(31, &[ent2]), &mut guest)
            .unwrap();
        bridge
            .dispatch(&Trap::new(33, &[0, 0, ent2]), &mut guest)
            .unwrap();
        bridge
            .dispatch(&Trap::new(44, &[0, 0, ent2]), &mut guest)
            .unwrap();
        // NULL / out-of-range entity pointer faults instead of clamping to 0.
        for trap_num in [23, 28, 30, 31] {
            assert!(
                bridge
                    .dispatch(&Trap::new(trap_num, &[0, 450]), &mut guest)
                    .is_err()
            );
            assert!(
                bridge
                    .dispatch(&Trap::new(trap_num, &[4096 + 8 * 512, 450]), &mut guest)
                    .is_err()
            );
        }

        // G_TRACE with NULL mins/maxs passes [0; 3] (ignoring garbage at addr 0)
        // and writes plane_type (+40) and plane_signbits (+41).
        guest.set_vec3(2100, [1.0, 2.0, 3.0]);
        guest.set_vec3(2112, [4.0, 5.0, 6.0]);
        bridge
            .dispatch(&Trap::new(24, &[2200, 2100, 0, 0, 2112, -1, 1]), &mut guest)
            .unwrap();
        assert_eq!(guest.byte(2240), 2);
        assert_eq!(guest.byte(2241), 5);
        assert_eq!(guest.byte(2242), 0);
        assert_eq!(guest.byte(2243), 0);

        // G_GET_USERCMD returns 0 on success and writes usercmd_t.
        assert_eq!(
            bridge
                .dispatch(&Trap::new(36, &[1, 2400]), &mut guest)
                .unwrap(),
            TrapStep::Answer(0)
        );
        assert_eq!(guest.word(2400), 500);
        assert_eq!(guest.byte(2420), 4);
        assert_eq!(guest.byte(2422) as i8, -64);

        // G_REAL_TIME writes all 9 qtime_t words on non-null and leaves addr 0 alone on NULL.
        let expected_rt = sample_real_time();
        assert_eq!(
            bridge.dispatch(&Trap::new(41, &[0]), &mut guest).unwrap(),
            TrapStep::Answer(expected_rt.seconds)
        );
        assert_eq!(guest.vec3(0), [99.0, 88.0, 77.0]);
        assert_eq!(
            bridge
                .dispatch(&Trap::new(41, &[2500]), &mut guest)
                .unwrap(),
            TrapStep::Answer(expected_rt.seconds)
        );
        for (i, field) in expected_rt.fields().iter().enumerate() {
            assert_eq!(guest.word(2500 + 4 * i as u32), *field);
        }

        // G_SNAPVECTOR rounds negative halves away from zero.
        guest.set_vec3(2600, [0.5, -0.5, -1.5]);
        bridge
            .dispatch(&Trap::new(42, &[2600]), &mut guest)
            .unwrap();
        assert_eq!(guest.vec3(2600), [1.0, -1.0, -2.0]);

        // Botlib narrowed ranges: 500 routes, gaps 250/350/450 fault.
        assert_eq!(
            bridge
                .dispatch(&Trap::new(500, &[1, 2]), &mut guest)
                .unwrap(),
            TrapStep::Answer(7)
        );
        for bad in [250, 350, 450, 999] {
            assert_eq!(
                bridge
                    .dispatch(&Trap::new(bad, &[]), &mut guest)
                    .unwrap_err(),
                Fault::Drop(alloc::format!("Bad game system trap: {bad}"))
            );
        }

        #[allow(clippy::drop_non_drop)]
        drop(bridge);
        assert_eq!(
            host.console_modes,
            vec![
                (ExecMode::Now, String::from("say hi")),
                (ExecMode::Insert, String::from("say hi")),
                (ExecMode::Append, String::from("say hi")),
            ]
        );
        assert_eq!(host.last_trace_bounds, Some(([0.0; 3], [0.0; 3], false)));
        assert!(host.log.contains(&String::from("bmodel:2:*2")));
        assert!(host.log.contains(&String::from("portal:2:true")));
        assert!(host.log.contains(&String::from("contact:2:false")));
        assert!(host.log.contains(&String::from("contact:2:true")));
        assert!(observer.events.iter().any(|e| e == "before:0"));
        assert!(observer.events.iter().any(|e| e == "after:0:0"));
    }

    #[test]
    fn game_bridge_negative_indices_and_seats_never_clamp_to_zero() {
        let mut host = RecordingGameHost::default();
        host.configstrings.insert(0, String::from("serverinfo"));
        host.userinfos.insert(0, String::from("\\name\\player0"));
        let mut located = None;
        let mut files = GuestFiles::default();
        let mut cvars = CvarCopies::default();
        let mut guest = guest_with(&[(100, "x")]);
        let mut bridge = GameBridge {
            host: &mut host,
            located: &mut located,
            files: &mut files,
            cvars: &mut cvars,
            observer: None,
            pending: Vec::new(),
        };

        // G_DROP_CLIENT(-1) is a no-op, NOT dropping seat 0.
        assert_eq!(
            bridge
                .dispatch(&Trap::new(16, &[-1, 100]), &mut guest)
                .unwrap(),
            TrapStep::Answer(0)
        );
        // G_SEND_SERVER_COMMAND(-2) is a no-op, NOT broadcasting (-1).
        assert_eq!(
            bridge
                .dispatch(&Trap::new(17, &[-2, 100]), &mut guest)
                .unwrap(),
            TrapStep::Answer(0)
        );
        // Negative configstring / userinfo / bot_free / usercmd all fault.
        assert!(
            bridge
                .dispatch(&Trap::new(18, &[-1, 100]), &mut guest)
                .is_err()
        );
        assert!(
            bridge
                .dispatch(&Trap::new(18, &[1024, 100]), &mut guest)
                .is_err()
        );
        assert!(
            bridge
                .dispatch(&Trap::new(19, &[-1, 500, 64]), &mut guest)
                .is_err()
        );
        assert!(
            bridge
                .dispatch(&Trap::new(19, &[0, 500, 0]), &mut guest)
                .is_err()
        );
        assert!(
            bridge
                .dispatch(&Trap::new(20, &[-1, 500, 64]), &mut guest)
                .is_err()
        );
        assert!(
            bridge
                .dispatch(&Trap::new(20, &[0, 500, 0]), &mut guest)
                .is_err()
        );
        assert!(
            bridge
                .dispatch(&Trap::new(21, &[-1, 100]), &mut guest)
                .is_err()
        );
        assert!(
            bridge
                .dispatch(&Trap::new(22, &[500, 0]), &mut guest)
                .is_err()
        );
        assert!(bridge.dispatch(&Trap::new(35, &[-1]), &mut guest).is_err());
        assert!(
            bridge
                .dispatch(&Trap::new(36, &[-1, 500]), &mut guest)
                .is_err()
        );
        assert!(
            bridge
                .dispatch(&Trap::new(36, &[3, 500]), &mut guest)
                .is_err()
        );

        #[allow(clippy::drop_non_drop)]
        drop(bridge);
        assert!(
            host.log.is_empty(),
            "negative seat/index calls must not hit seat 0: {:?}",
            host.log
        );
    }

    #[test]
    fn game_bridge_pending_stack_handles_nested_reentry_and_depth_cap() {
        let mut host = RecordingGameHost {
            botlib_nest: true,
            ..RecordingGameHost::default()
        };
        let mut located = None;
        let mut files = GuestFiles::default();
        let mut cvars = CvarCopies::default();
        let mut guest = guest_with(&[(100, "kick")]);
        let mut bridge = GameBridge {
            host: &mut host,
            located: &mut located,
            files: &mut files,
            cvars: &mut cvars,
            observer: None,
            pending: Vec::new(),
        };

        // Empty stack nested_done faults loudly.
        assert!(
            bridge
                .nested_done(
                    GameCall::ClientDisconnect { seat: 0 },
                    Ok(GameAnswer::Done),
                    &mut guest
                )
                .is_err()
        );

        // Outer botlib trap suspends -> inner drop_client suspends -> LIFO settle.
        assert_eq!(
            bridge.dispatch(&Trap::new(500, &[]), &mut guest).unwrap(),
            TrapStep::Nested(GameCall::ClientThink { seat: 1 })
        );
        assert_eq!(
            bridge
                .dispatch(&Trap::new(16, &[2, 100]), &mut guest)
                .unwrap(),
            TrapStep::Nested(GameCall::ClientDisconnect { seat: 2 })
        );
        assert_eq!(bridge.pending.len(), 2);
        // Settle inner host drop first.
        assert_eq!(
            bridge
                .nested_done(
                    GameCall::ClientDisconnect { seat: 2 },
                    Ok(GameAnswer::Done),
                    &mut guest
                )
                .unwrap(),
            TrapStep::Answer(0)
        );
        // Outer botlib pending survived intact (not clobbered!).
        assert_eq!(
            bridge
                .nested_done(
                    GameCall::ClientThink { seat: 1 },
                    Ok(GameAnswer::Done),
                    &mut guest
                )
                .unwrap(),
            TrapStep::Answer(11)
        );
        assert!(bridge.pending.is_empty());

        // Exceeding MAX_NESTED_DEPTH faults fatally.
        for seat in 0..MAX_NESTED_DEPTH {
            assert!(matches!(
                bridge
                    .dispatch(&Trap::new(16, &[seat as i32, 100]), &mut guest)
                    .unwrap(),
                TrapStep::Nested(_)
            ));
        }
        assert_eq!(
            bridge
                .dispatch(&Trap::new(16, &[0, 100]), &mut guest)
                .unwrap_err(),
            Fault::Fatal(String::from("nested game call depth exceeded"))
        );
    }

    #[test]
    fn math_mem_traps_cover_strncpy_returns_and_ui_111_rejection() {
        let mut guest = guest_with(&[(100, "abc"), (120, "abcdef")]);
        // Pre-fill dst with sentinel bytes.
        for i in 0..8 {
            guest.set_byte(200 + i, b'Z');
            guest.set_byte(220 + i, b'Z');
        }
        // MEMSET (100) and MEMCPY (101) return 0.
        assert_eq!(
            math_mem_trap(
                &Trap::new(100, &[300, b'Q' as i32, 4]),
                &mut guest,
                MathTrapMode::Game
            ),
            Some(0)
        );
        assert_eq!(&guest.data()[300..304], b"QQQQ");
        assert_eq!(
            math_mem_trap(
                &Trap::new(101, &[310, 300, 4]),
                &mut guest,
                MathTrapMode::Cgame
            ),
            Some(0)
        );
        assert_eq!(&guest.data()[310..314], b"QQQQ");

        // STRNCPY (102): returns dest (arg(1)), zero-pads short string,
        // does NOT force trailing NUL when src.len() >= len.
        assert_eq!(
            math_mem_trap(
                &Trap::new(102, &[200, 100, 6]),
                &mut guest,
                MathTrapMode::Game
            ),
            Some(200)
        );
        assert_eq!(&guest.data()[200..207], b"abc\0\0\0Z");
        assert_eq!(
            math_mem_trap(
                &Trap::new(102, &[220, 120, 4]),
                &mut guest,
                MathTrapMode::Ui
            ),
            Some(220)
        );
        assert_eq!(&guest.data()[220..225], b"abcdZ");

        // Cgame accepts 111 (acos), UI rejects 111.
        assert!(
            math_mem_trap(
                &Trap::new(111, &[(0.0f32).to_bits() as i32]),
                &mut guest,
                MathTrapMode::Cgame
            )
            .is_some()
        );
        assert_eq!(
            math_mem_trap(
                &Trap::new(111, &[(0.0f32).to_bits() as i32]),
                &mut guest,
                MathTrapMode::Ui
            ),
            None
        );
    }

    #[test]
    fn guest_files_cursor_and_null_handle_semantics() {
        let mut files = GuestFiles::default();
        let mut guest = guest_with(&[(100, "data")]);
        // NULL handle pointer queries length without opening.
        assert_eq!(
            files
                .open(&mut guest, String::from("x.txt"), 0, 0, |_| {
                    Some(b"abcdef".to_vec())
                })
                .unwrap(),
            6
        );
        assert!(files.open.is_empty());

        // Real read handle.
        let length = files
            .open(&mut guest, String::from("x.txt"), 400, 0, |_| {
                Some(b"abcdef".to_vec())
            })
            .unwrap();
        let handle = guest.word(400);
        assert_eq!(length, 6);
        assert_eq!(handle, 1);
        files.read(&mut guest, 500, 3, handle);
        assert_eq!(&guest.data()[500..503], b"abc");
        assert_eq!(files.seek(handle, 0, 2).unwrap(), 0);
        files.read(&mut guest, 500, 2, handle);
        assert_eq!(&guest.data()[500..502], b"ab");
        assert!(files.seek(handle, 0, 9).is_err());
        assert!(
            files.close(handle).is_none(),
            "read handle writes nothing back"
        );

        // Write and append modes return 0 on success.
        assert_eq!(
            files
                .open(&mut guest, String::from("y.txt"), 404, 1, |_| None)
                .unwrap(),
            0
        );
        let write_handle = guest.word(404);
        files.write(&guest, 100, 4, write_handle);
        assert_eq!(
            files.close(write_handle),
            Some((String::from("y.txt"), b"data".to_vec()))
        );
        assert_eq!(
            files
                .open(&mut guest, String::from("y.txt"), 408, 2, |_| {
                    Some(b"prev".to_vec())
                })
                .unwrap(),
            0
        );
    }

    // -----------------------------------------------------------------
    // Cgame bridge and adapter tests
    // -----------------------------------------------------------------

    struct RecordingCgameHost {
        log: Vec<String>,
        entities: Vec<RefEntity>,
        views: Vec<SceneView>,
        light: Option<PointLight>,
        snap_ps: sdk_types::PlayerState,
        snap_entities: Vec<sdk_types::EntityState>,
        server_cmds: BTreeMap<i32, String>,
        legacy_traps: Vec<i32>,
        trace_caps: Vec<bool>,
    }

    impl Default for RecordingCgameHost {
        fn default() -> Self {
            Self {
                log: Vec::new(),
                entities: Vec::new(),
                views: Vec::new(),
                light: Some(PointLight {
                    ambient: [10.0, 20.0, 30.0],
                    directed: [40.0, 50.0, 60.0],
                    direction: [0.0, 0.0, 1.0],
                }),
                snap_ps: [sdk_types::Word::default(); 117],
                snap_entities: Vec::new(),
                server_cmds: BTreeMap::new(),
                legacy_traps: Vec::new(),
                trace_caps: Vec::new(),
            }
        }
    }

    impl LegacyCgame for RecordingCgameHost {
        fn legacy_cgame_trap(
            &mut self,
            trap: LegacyTrap,
            _guest: &mut [u8],
        ) -> Result<LegacyStep<SdkCgameCall>, ModuleFault> {
            self.legacy_traps.push(trap.number);
            Ok(LegacyStep::Answer(1))
        }
    }

    impl CgameHost for RecordingCgameHost {
        fn print(&mut self, message: &str) {
            self.log.push(alloc::format!("print:{message}"));
        }
        fn milliseconds(&mut self) -> i32 {
            2000
        }
        fn cvar_register(&mut self, _name: &str, default: &str, _flags: u32) -> CvarValue {
            CvarValue {
                modification_count: 4,
                value: 1.0,
                integer: 1,
                string: String::from(default),
            }
        }
        fn cvar_update(&mut self, _name: &str) -> CvarValue {
            CvarValue {
                modification_count: 8,
                value: 2.0,
                integer: 2,
                string: String::from("two"),
            }
        }
        fn cvar_set(&mut self, name: &str, _value: &str) -> Result<(), ModuleFault> {
            if name == "cl_cdkey" {
                return Err(ModuleFault::drop("protected cvar"));
            }
            Ok(())
        }
        fn send_console_command(
            &mut self,
            command: &str,
        ) -> Result<HostStep<(), SdkCgameCall>, ModuleFault> {
            self.log.push(alloc::format!("console:{command}"));
            Ok(HostStep::Nested(SdkCgameCall::ConsoleCommand))
        }
        fn add_command(&mut self, _name: &str) {}
        fn send_client_command(&mut self, _command: &str) {}
        fn update_screen(&mut self) -> Result<HostStep<(), SdkCgameCall>, ModuleFault> {
            self.log.push(String::from("update_screen"));
            Ok(HostStep::Nested(SdkCgameCall::DrawActiveFrame {
                server_time_ms: 2000,
                stereo: StereoFrame::Center,
                demo_playing: false,
            }))
        }
        fn gl_config(&mut self) -> GlConfig {
            sample_gl_config()
        }
        fn configstring(&mut self, _index: usize) -> String {
            String::new()
        }
        fn current_snapshot_number(&mut self) -> (i32, i32) {
            (7, 2000)
        }
        fn snapshot(&mut self, number: i32) -> Option<SnapshotView<'_>> {
            (number == 7).then_some(SnapshotView {
                server_time_ms: 2000,
                snap_flags: 3,
                ping: 42,
                areamask: [0xA5; 32],
                player_state: &self.snap_ps,
                entities: &self.snap_entities,
                server_command_sequence: 19,
            })
        }
        fn server_command(&mut self, number: i32) -> Option<String> {
            self.server_cmds.get(&number).cloned()
        }
        fn current_cmd_number(&mut self) -> i32 {
            12
        }
        fn user_cmd(&mut self, _number: i32) -> Option<UserCmd> {
            None
        }
        fn argv(&mut self) -> Vec<String> {
            vec![String::from("console_cmd"), String::from("host_arg")]
        }
        fn args_string(&mut self) -> String {
            String::from("host_arg")
        }
        fn box_trace(
            &mut self,
            _start: sdk_types::Vec3,
            _mins: sdk_types::Vec3,
            _maxs: sdk_types::Vec3,
            end: sdk_types::Vec3,
            _model: ModelHandle,
            _content_mask: i32,
        ) -> Trace {
            self.trace_caps.push(false);
            Trace {
                fraction: 0.25,
                end,
                plane_type: 1,
                plane_signbits: 3,
                ..Trace::default()
            }
        }
        fn capsule_trace(
            &mut self,
            _start: sdk_types::Vec3,
            _mins: sdk_types::Vec3,
            _maxs: sdk_types::Vec3,
            end: sdk_types::Vec3,
            _model: ModelHandle,
            _content_mask: i32,
        ) -> Trace {
            self.trace_caps.push(true);
            Trace {
                fraction: 0.5,
                end,
                plane_type: 3,
                plane_signbits: 6,
                ..Trace::default()
            }
        }
        fn point_contents(&mut self, _point: sdk_types::Vec3, _model: ModelHandle) -> i32 {
            0
        }
        fn inline_model(&mut self, index: i32) -> ModelHandle {
            ModelHandle::from_raw(index)
        }
        fn num_inline_models(&mut self) -> i32 {
            2
        }
        fn mark_fragments(
            &mut self,
            points: &[sdk_types::Vec3],
            projection: sdk_types::Vec3,
            max_points: usize,
            max_fragments: usize,
        ) -> MarkFragments {
            assert_eq!(points.len(), 3);
            assert_eq!(projection, [0.0, 0.0, -16.0]);
            assert_eq!(max_points, 16);
            assert_eq!(max_fragments, 4);
            MarkFragments {
                points: vec![[1.0, 2.0, 3.0], [4.0, 5.0, 6.0], [7.0, 8.0, 9.0]],
                fragments: vec![
                    MarkFragment {
                        first_point: 0,
                        num_points: 2,
                    },
                    MarkFragment {
                        first_point: 2,
                        num_points: 1,
                    },
                ],
            }
        }
        fn register_model(&mut self, _name: &str) -> ModelHandle {
            ModelHandle::from_raw(1)
        }
        fn register_skin(&mut self, _name: &str) -> SkinHandle {
            SkinHandle::from_raw(1)
        }
        fn register_shader(&mut self, _name: &str) -> ShaderHandle {
            ShaderHandle::from_raw(1)
        }
        fn register_shader_no_mip(&mut self, _name: &str) -> ShaderHandle {
            ShaderHandle::from_raw(1)
        }
        fn register_sound(&mut self, _name: &str) -> SoundHandle {
            SoundHandle::from_raw(1)
        }
        fn register_font(&mut self, name: &str, _point_size: i32) -> Option<Box<FontInfo>> {
            (!name.is_empty()).then(sample_font)
        }
        fn clear_scene(&mut self) {}
        fn add_ref_entity(&mut self, entity: &RefEntity) {
            self.entities.push(*entity);
        }
        fn add_poly(
            &mut self,
            _shader: ShaderHandle,
            _verts: &[(sdk_types::Vec3, [f32; 2], [u8; 4])],
        ) {
        }
        fn add_light(&mut self, _origin: sdk_types::Vec3, _intensity: f32, _color: [f32; 3]) {}
        fn light_for_point(&mut self, _point: sdk_types::Vec3) -> Option<PointLight> {
            self.light
        }
        fn render_scene(&mut self, view: &SceneView) -> Result<(), ModuleFault> {
            if (view.rdflags & sdk_types::scene_flags::NOWORLDMODEL) == 0 {
                return Err(ModuleFault::drop("R_RenderScene: NULL worldmodel"));
            }
            self.views.push(*view);
            Ok(())
        }
        fn set_color(&mut self, _color: Option<[f32; 4]>) {}
        fn draw_stretch_pic(
            &mut self,
            _x: f32,
            _y: f32,
            _width: f32,
            _height: f32,
            _s1: f32,
            _t1: f32,
            _s2: f32,
            _t2: f32,
            _shader: ShaderHandle,
        ) {
        }
        fn start_sound(
            &mut self,
            _origin: Option<sdk_types::Vec3>,
            _entity: i32,
            _channel: i32,
            _sound: SoundHandle,
        ) {
        }
        fn start_local_sound(&mut self, _sound: SoundHandle, _channel: i32) {}
        fn clear_looping_sounds(&mut self, _kill_all: bool) {}
        fn start_background_track(&mut self, _intro: &str, _loop_track: &str) {}
        fn stop_background_track(&mut self) {}
        fn read_file(&mut self, name: &str) -> Option<Vec<u8>> {
            (name == "hud.txt").then(|| b"hud".to_vec())
        }
        fn real_time(&mut self) -> RealTime {
            sample_real_time()
        }
        fn write_file(&mut self, _name: &str, _bytes: &[u8]) -> bool {
            true
        }
        fn remove_command(&mut self, _name: &str) {}
        fn load_map(&mut self, name: &str) -> Result<(), ModuleFault> {
            if name == "missing" {
                return Err(ModuleFault::drop("CM_LoadMap: not found"));
            }
            Ok(())
        }
        fn temp_model(
            &mut self,
            _mins: sdk_types::Vec3,
            _maxs: sdk_types::Vec3,
            _capsule: bool,
        ) -> ModelHandle {
            ModelHandle::from_raw(99)
        }
        fn transformed_box_trace(
            &mut self,
            _start: sdk_types::Vec3,
            _mins: sdk_types::Vec3,
            _maxs: sdk_types::Vec3,
            end: sdk_types::Vec3,
            _model: ModelHandle,
            _content_mask: i32,
            _origin: sdk_types::Vec3,
            _angles: sdk_types::Vec3,
            capsule: bool,
        ) -> Trace {
            self.trace_caps.push(capsule);
            Trace {
                end,
                ..Trace::default()
            }
        }
        fn transformed_point_contents(
            &mut self,
            _point: sdk_types::Vec3,
            _model: ModelHandle,
            _origin: sdk_types::Vec3,
            _angles: sdk_types::Vec3,
        ) -> i32 {
            0
        }
        fn in_pvs(&mut self, _eye: sdk_types::Vec3, _target: sdk_types::Vec3) -> bool {
            true
        }
        fn entity_token(&mut self) -> Option<String> {
            None
        }
        fn model_bounds(&mut self, _model: ModelHandle) -> (sdk_types::Vec3, sdk_types::Vec3) {
            ([-1.0; 3], [1.0; 3])
        }
        fn lerp_tag(
            &mut self,
            _model: ModelHandle,
            _start_frame: i32,
            _end_frame: i32,
            _fraction: f32,
            _tag: &str,
        ) -> Option<(sdk_types::Vec3, [sdk_types::Vec3; 3])> {
            Some((
                [10.0, 20.0, 30.0],
                [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            ))
        }
        fn game_state(&mut self) -> Vec<String> {
            vec![String::from("sv_info"), String::new(), String::from("map")]
        }
        fn set_user_cmd_value(&mut self, _state_value: i32, _sensitivity: f32) {}
        fn key_is_down(&mut self, _key: i32) -> bool {
            false
        }
        fn key_catcher(&mut self) -> i32 {
            0
        }
        fn set_key_catcher(&mut self, _catcher: i32) {}
        fn key_for_binding(&mut self, _binding: &str) -> i32 {
            -1
        }
        fn add_polys(
            &mut self,
            _shader: ShaderHandle,
            _polys: &[Vec<(sdk_types::Vec3, [f32; 2], [u8; 4])>],
        ) {
        }
        fn add_additive_light(
            &mut self,
            _origin: sdk_types::Vec3,
            _intensity: f32,
            _color: [f32; 3],
        ) {
        }
        fn remap_shader(&mut self, _old: &str, _new: &str, _time_offset: &str) {}
        fn add_looping_sound(
            &mut self,
            _entity: i32,
            _origin: sdk_types::Vec3,
            _velocity: sdk_types::Vec3,
            _sound: SoundHandle,
            _real: bool,
        ) {
        }
        fn stop_looping_sound(&mut self, _entity: i32) {}
        fn update_entity_position(&mut self, _entity: i32, _origin: sdk_types::Vec3) {}
        fn respatialize(
            &mut self,
            _entity: i32,
            _origin: sdk_types::Vec3,
            _axis: [sdk_types::Vec3; 3],
            _in_water: bool,
        ) {
        }
        fn cinematic(&mut self, _call: Cinematic) -> i32 {
            0
        }
        fn resume(
            &mut self,
            call: SdkCgameCall,
            _answer: CgameAnswer,
        ) -> Result<HostStep<(), SdkCgameCall>, ModuleFault> {
            self.log.push(alloc::format!("resume:{call:?}"));
            Ok(HostStep::Done(()))
        }
    }

    #[test]
    fn cgame_bridge_decodes_all_fixed_trap_families() {
        let mut host = RecordingCgameHost::default();
        host.snap_ps[0] = sdk_types::Word::from_i32(777);
        let mut ent = [sdk_types::Word::default(); 52];
        ent[0] = sdk_types::Word::from_i32(5);
        host.snap_entities.push(ent);
        host.server_cmds
            .insert(19, String::from("print \"hello world\" 42"));

        let mut files = GuestFiles::default();
        let mut cvars = CvarCopies::default();
        let mut server_cmd_argv = None;
        let mut guest = GuestBytes::new(1 << 17);
        for (at, s) in [
            (100u32, "fonts/ui.dat"),
            (130, "tag_weapon"),
            (160, "cl_cdkey"),
            (180, "missing"),
            (200, "hud.txt"),
            (220, "scores"),
        ] {
            guest.write_bytes(at, s.as_bytes());
            guest.set_byte(at + s.len() as u32, 0);
        }

        let mut bridge = CgameBridge {
            host: &mut host,
            files: &mut files,
            cvars: &mut cvars,
            server_cmd_argv: &mut server_cmd_argv,
            observer: None,
            call_depth: 0,
            pending: Vec::new(),
        };

        // Protected cvar and missing map both fault.
        assert!(
            bridge
                .dispatch(&Trap::new(5, &[160, 100]), &mut guest)
                .is_err()
        );
        assert!(bridge.dispatch(&Trap::new(18, &[180]), &mut guest).is_err());
        // FS_FOPEN NULL handle does not leak.
        assert_eq!(
            bridge
                .dispatch(&Trap::new(10, &[200, 0, 0]), &mut guest)
                .unwrap(),
            CgameTrapStep::Answer(3)
        );
        assert!(bridge.files.open.is_empty());

        // CG_CM_BOXTRACE (25) vs CG_CM_CAPSULETRACE (83) preserve capsule flag + plane fields.
        bridge
            .dispatch(&Trap::new(25, &[400, 0, 0, 0, 0, 0, 1]), &mut guest)
            .unwrap();
        assert_eq!((guest.byte(440), guest.byte(441)), (1, 3));
        bridge
            .dispatch(&Trap::new(83, &[460, 0, 0, 0, 0, 0, 1]), &mut guest)
            .unwrap();
        assert_eq!((guest.byte(500), guest.byte(501)), (3, 6));

        // CG_CM_MARKFRAGMENTS (27): decodes 7 args, writes points and markFragment_t.
        guest.set_vec3(600, [0.0, 0.0, 0.0]);
        guest.set_vec3(612, [10.0, 0.0, 0.0]);
        guest.set_vec3(624, [10.0, 10.0, 0.0]);
        guest.set_vec3(640, [0.0, 0.0, -16.0]);
        assert_eq!(
            bridge
                .dispatch(&Trap::new(27, &[3, 600, 640, 16, 700, 4, 900]), &mut guest)
                .unwrap(),
            CgameTrapStep::Answer(2)
        );
        assert_eq!(guest.vec3(700), [1.0, 2.0, 3.0]);
        assert_eq!(guest.vec3(712), [4.0, 5.0, 6.0]);
        assert_eq!(guest.vec3(724), [7.0, 8.0, 9.0]);
        assert_eq!((guest.word(900), guest.word(904)), (0, 2));
        assert_eq!((guest.word(908), guest.word(912)), (2, 1));

        // Full RefEntity (41) and SceneView (44) + NULL worldmodel fault.
        let expected_ent = write_sample_ref_entity(&mut guest, 1000);
        bridge
            .dispatch(&Trap::new(41, &[1000]), &mut guest)
            .unwrap();
        let expected_view = write_sample_ref_def(&mut guest, 1200);
        bridge
            .dispatch(&Trap::new(44, &[1200]), &mut guest)
            .unwrap();
        // Clearing NOWORLDMODEL triggers render_scene fault.
        guest.set_word(1276, 0);
        assert!(
            bridge
                .dispatch(&Trap::new(44, &[1200]), &mut guest)
                .is_err()
        );

        // CG_R_LERPTAG (48): orientation_t has origin first (+0), axis[3] at +12..+48.
        assert_eq!(
            bridge
                .dispatch(&Trap::new(48, &[1600, 1, 0, 1, 0, 130]), &mut guest)
                .unwrap(),
            CgameTrapStep::Answer(1)
        );
        assert_eq!(guest.vec3(1600), [10.0, 20.0, 30.0]);
        assert_eq!(guest.vec3(1612), [1.0, 0.0, 0.0]);
        assert_eq!(guest.vec3(1624), [0.0, 1.0, 0.0]);
        assert_eq!(guest.vec3(1636), [0.0, 0.0, 1.0]);

        // CG_GETGLCONFIG (49): all 21 fields written.
        bridge
            .dispatch(&Trap::new(49, &[2000]), &mut guest)
            .unwrap();
        assert_gl_config_in_guest(&guest, 2000, &sample_gl_config());

        // CG_GETGAMESTATE (50): stringData[0] = 0, dataCount starts at 1.
        bridge
            .dispatch(&Trap::new(50, &[14000]), &mut guest)
            .unwrap();
        assert_eq!(guest.byte(14000 + 4096), 0);
        assert_eq!(guest.word(14000), 1);
        assert_eq!(guest.word(14004), 0);
        assert_eq!(guest.word(14008), 9);
        assert_eq!(guest.string(14000 + 4096 + 1), b"sv_info");
        assert_eq!(guest.string(14000 + 4096 + 9), b"map");
        assert_eq!(guest.word(14000 + 4096 + 16000), 13);

        // CG_GETSNAPSHOT (52): ping (+4), areamask (+12..44), numServerCommands (+53764), seq (+53768).
        assert_eq!(
            bridge
                .dispatch(&Trap::new(52, &[7, 36000]), &mut guest)
                .unwrap(),
            CgameTrapStep::Answer(1)
        );
        assert_eq!(guest.word(36000), 3);
        assert_eq!(guest.word(36004), 42);
        assert_eq!(guest.word(36008), 2000);
        assert_eq!(guest.byte(36012), 0xA5);
        assert_eq!(guest.byte(36043), 0xA5);
        assert_eq!(guest.word(36044), 777);
        assert_eq!(guest.word(36044 + 117 * 4), 1);
        assert_eq!(guest.word(36044 + 117 * 4 + 4), 5);
        assert_eq!(guest.word(36000 + 53764), 0);
        assert_eq!(guest.word(36000 + 53768), 19);

        // CG_GETSERVERCOMMAND (53) tokenizes for CG_ARGC (7) / CG_ARGV (8) / CG_ARGS (9).
        assert_eq!(
            bridge.dispatch(&Trap::new(53, &[19]), &mut guest).unwrap(),
            CgameTrapStep::Answer(1)
        );
        assert_eq!(
            bridge.dispatch(&Trap::new(7, &[]), &mut guest).unwrap(),
            CgameTrapStep::Answer(3)
        );
        bridge
            .dispatch(&Trap::new(8, &[0, 91000, 64]), &mut guest)
            .unwrap();
        assert_eq!(guest.string(91000), b"print");
        bridge
            .dispatch(&Trap::new(8, &[1, 91000, 64]), &mut guest)
            .unwrap();
        assert_eq!(guest.string(91000), b"hello world");
        bridge
            .dispatch(&Trap::new(9, &[91100, 64]), &mut guest)
            .unwrap();
        assert_eq!(guest.string(91100), b"hello world 42");

        // CG_R_REGISTERFONT (59): writes full fontInfo_t out-param.
        bridge
            .dispatch(&Trap::new(59, &[100, 16, 92000]), &mut guest)
            .unwrap();
        assert_font_in_guest(&guest, 92000, &sample_font());

        // CG_REAL_TIME (70): writes qtime_t.
        let rt = sample_real_time();
        assert_eq!(
            bridge
                .dispatch(&Trap::new(70, &[91200]), &mut guest)
                .unwrap(),
            CgameTrapStep::Answer(rt.seconds)
        );
        for (i, field) in rt.fields().iter().enumerate() {
            assert_eq!(guest.word(91200 + 4 * i as u32), *field);
        }

        // CG_R_LIGHTFORPOINT (73): writes ambient, directed, AND lightDir (arg 4), answers 1.
        assert_eq!(
            bridge
                .dispatch(&Trap::new(73, &[0, 91300, 91312, 91324]), &mut guest)
                .unwrap(),
            CgameTrapStep::Answer(1)
        );
        assert_eq!(guest.vec3(91300), [10.0, 20.0, 30.0]);
        assert_eq!(guest.vec3(91312), [40.0, 50.0, 60.0]);
        assert_eq!(guest.vec3(91324), [0.0, 0.0, 1.0]);

        // Nested update_screen + send_console_command stack LIFO without clobber.
        assert!(matches!(
            bridge.dispatch(&Trap::new(17, &[]), &mut guest).unwrap(),
            CgameTrapStep::Nested(CgameCall::DrawActiveFrame { .. })
        ));
        assert!(matches!(
            bridge.dispatch(&Trap::new(14, &[220]), &mut guest).unwrap(),
            CgameTrapStep::Nested(CgameCall::ConsoleCommand)
        ));
        // Inside nested ConsoleCommand, server_cmd_argv was cleared so CG_ARGV reads host console.
        bridge
            .dispatch(&Trap::new(8, &[0, 91400, 64]), &mut guest)
            .unwrap();
        assert_eq!(guest.string(91400), b"console_cmd");
        assert_eq!(bridge.pending.len(), 2);
        assert_eq!(
            bridge
                .nested_done(CgameCall::ConsoleCommand, Ok(1), &mut guest)
                .unwrap(),
            CgameTrapStep::Answer(0)
        );
        assert_eq!(
            bridge
                .nested_done(
                    CgameCall::DrawActiveFrame {
                        server_time_ms: 2000,
                        stereo: client::StereoFrame::Center,
                        demo_playing: false,
                    },
                    Ok(0),
                    &mut guest
                )
                .unwrap(),
            CgameTrapStep::Answer(0)
        );
        // Empty-stack nested_done faults.
        assert!(
            bridge
                .nested_done(CgameCall::ConsoleCommand, Ok(0), &mut guest)
                .is_err()
        );

        // Legacy PC trap (65) routes; unknown trap faults.
        assert_eq!(
            bridge.dispatch(&Trap::new(65, &[]), &mut guest).unwrap(),
            CgameTrapStep::Answer(1)
        );
        assert!(bridge.dispatch(&Trap::new(999, &[]), &mut guest).is_err());

        #[allow(clippy::drop_non_drop)]
        drop(bridge);
        assert_eq!(host.trace_caps, vec![false, true]);
        assert_eq!(host.entities, vec![expected_ent]);
        assert_eq!(host.views, vec![expected_view]);
        assert_eq!(host.legacy_traps, vec![65]);
    }

    #[test]
    fn cgame_bridge_light_for_point_returns_zero_when_none() {
        let mut host = RecordingCgameHost {
            light: None,
            ..RecordingCgameHost::default()
        };
        let mut files = GuestFiles::default();
        let mut cvars = CvarCopies::default();
        let mut server_cmd_argv = None;
        let mut guest = GuestBytes::new(1 << 14);
        let mut bridge = CgameBridge {
            host: &mut host,
            files: &mut files,
            cvars: &mut cvars,
            server_cmd_argv: &mut server_cmd_argv,
            observer: None,
            call_depth: 0,
            pending: Vec::new(),
        };
        assert_eq!(
            bridge
                .dispatch(&Trap::new(73, &[0, 100, 112, 124]), &mut guest)
                .unwrap(),
            CgameTrapStep::Answer(0)
        );
    }

    // -----------------------------------------------------------------
    // UI bridge and adapter tests
    // -----------------------------------------------------------------

    #[derive(Default)]
    struct RecordingUiHost {
        log: Vec<String>,
        entities: Vec<RefEntity>,
        views: Vec<SceneView>,
        configstrings: BTreeMap<usize, String>,
        legacy_traps: Vec<i32>,
    }

    impl LegacyUi for RecordingUiHost {
        fn legacy_ui_trap(
            &mut self,
            trap: LegacyTrap,
            _guest: &mut [u8],
        ) -> Result<LegacyStep<SdkUiCall>, ModuleFault> {
            self.legacy_traps.push(trap.number);
            Ok(LegacyStep::Answer(1))
        }
    }

    impl UiHost for RecordingUiHost {
        fn print(&mut self, message: &str) {
            self.log.push(alloc::format!("print:{message}"));
        }
        fn milliseconds(&mut self) -> i32 {
            3000
        }
        fn cvar_register(&mut self, _name: &str, default: &str, _flags: u32) -> CvarValue {
            CvarValue {
                modification_count: 6,
                value: 3.0,
                integer: 3,
                string: String::from(default),
            }
        }
        fn cvar_update(&mut self, _name: &str) -> CvarValue {
            CvarValue {
                modification_count: 11,
                value: 4.0,
                integer: 4,
                string: String::from("four"),
            }
        }
        fn cvar_set(&mut self, name: &str, _value: &str) -> Result<(), ModuleFault> {
            if name == "cl_cdkey" {
                return Err(ModuleFault::drop("protected cvar"));
            }
            Ok(())
        }
        fn cvar_string(&mut self, _name: &str) -> String {
            String::from("val")
        }
        fn cvar_value(&mut self, _name: &str) -> f32 {
            1.25
        }
        fn cmd_execute_text(
            &mut self,
            mode: ExecMode,
            command: &str,
        ) -> Result<HostStep<(), SdkUiCall>, ModuleFault> {
            self.log.push(alloc::format!("exec:{mode:?}:{command}"));
            if mode == ExecMode::Now {
                Ok(HostStep::Nested(SdkUiCall::ConsoleCommand {
                    real_time_ms: 3000,
                }))
            } else {
                Ok(HostStep::Done(()))
            }
        }
        fn argv(&mut self) -> Vec<String> {
            vec![String::from("ui")]
        }
        fn update_screen(&mut self) -> Result<HostStep<(), SdkUiCall>, ModuleFault> {
            self.log.push(String::from("screen"));
            Ok(HostStep::Nested(SdkUiCall::Refresh { time_ms: 3000 }))
        }
        fn gl_config(&mut self) -> GlConfig {
            sample_gl_config()
        }
        fn client_state(&mut self) -> ClientState {
            ClientState {
                conn_state: conn_state::ACTIVE,
                connect_packet_count: 9,
                client_num: 2,
                server_name: String::from("arena.example"),
                update_info_string: String::from("update-info"),
                message_string: String::from("connected"),
            }
        }
        fn configstring(&mut self, index: usize) -> String {
            self.configstrings.get(&index).cloned().unwrap_or_default()
        }
        fn clipboard(&mut self) -> String {
            String::from("clip")
        }
        fn register_model(&mut self, _name: &str) -> ModelHandle {
            ModelHandle::from_raw(1)
        }
        fn register_skin(&mut self, _name: &str) -> SkinHandle {
            SkinHandle::from_raw(1)
        }
        fn register_shader_no_mip(&mut self, _name: &str) -> ShaderHandle {
            ShaderHandle::from_raw(1)
        }
        fn register_font(&mut self, name: &str, _point_size: i32) -> Option<Box<FontInfo>> {
            (!name.is_empty()).then(sample_font)
        }
        fn model_bounds(&mut self, _model: ModelHandle) -> (sdk_types::Vec3, sdk_types::Vec3) {
            ([-1.0; 3], [1.0; 3])
        }
        fn clear_scene(&mut self) {}
        fn add_ref_entity(&mut self, entity: &RefEntity) {
            self.entities.push(*entity);
        }
        fn render_scene(&mut self, view: &SceneView) -> Result<(), ModuleFault> {
            if (view.rdflags & sdk_types::scene_flags::NOWORLDMODEL) == 0 {
                return Err(ModuleFault::drop("R_RenderScene: NULL worldmodel"));
            }
            self.views.push(*view);
            Ok(())
        }
        fn set_color(&mut self, _color: Option<[f32; 4]>) {}
        fn draw_stretch_pic(
            &mut self,
            _x: f32,
            _y: f32,
            _width: f32,
            _height: f32,
            _s1: f32,
            _t1: f32,
            _s2: f32,
            _t2: f32,
            _shader: ShaderHandle,
        ) {
        }
        fn remap_shader(&mut self, _old: &str, _new: &str, _time_offset: &str) {}
        fn register_sound(&mut self, _name: &str) -> SoundHandle {
            SoundHandle::from_raw(1)
        }
        fn start_local_sound(&mut self, _sound: SoundHandle, _channel: i32) {}
        fn start_background_track(&mut self, _intro: &str, _loop_track: &str) {}
        fn stop_background_track(&mut self) {}
        fn key_is_down(&mut self, _key: i32) -> bool {
            false
        }
        fn key_binding(&mut self, _key: i32) -> String {
            String::new()
        }
        fn set_key_binding(&mut self, _key: i32, _binding: &str) {}
        fn key_name(&mut self, _key: i32) -> String {
            String::new()
        }
        fn key_catcher(&mut self) -> i32 {
            2
        }
        fn set_key_catcher(&mut self, _catcher: i32) {}
        fn clear_key_states(&mut self) {}
        fn read_file(&mut self, name: &str) -> Option<Vec<u8>> {
            (name == "menu.txt").then(|| b"menu".to_vec())
        }
        fn file_list(&mut self, _directory: &str, _extension: &str) -> Vec<String> {
            vec![String::from("main.menu")]
        }
        fn real_time(&mut self) -> RealTime {
            sample_real_time()
        }
        fn cvar_set_value(&mut self, name: &str, _value: f32) -> Result<(), ModuleFault> {
            if name == "cl_cdkey" {
                return Err(ModuleFault::drop("protected cvar"));
            }
            Ok(())
        }
        fn cvar_reset(&mut self, name: &str) -> Result<(), ModuleFault> {
            if name == "cl_cdkey" {
                return Err(ModuleFault::drop("protected cvar"));
            }
            Ok(())
        }
        fn cvar_create(
            &mut self,
            name: &str,
            _value: &str,
            _flags: u32,
        ) -> Result<(), ModuleFault> {
            if name == "cl_cdkey" {
                return Err(ModuleFault::drop("protected cvar"));
            }
            Ok(())
        }
        fn cvar_info_string(&mut self, flags: u32) -> String {
            alloc::format!("\\flags\\{flags}")
        }
        fn write_file(&mut self, _name: &str, _bytes: &[u8]) -> bool {
            true
        }
        fn add_poly(
            &mut self,
            _shader: ShaderHandle,
            _verts: &[(sdk_types::Vec3, [f32; 2], [u8; 4])],
        ) {
        }
        fn add_light(&mut self, _origin: sdk_types::Vec3, _intensity: f32, _color: [f32; 3]) {}
        fn lerp_tag(
            &mut self,
            _model: ModelHandle,
            _start_frame: i32,
            _end_frame: i32,
            _fraction: f32,
            _tag: &str,
        ) -> Option<(sdk_types::Vec3, [sdk_types::Vec3; 3])> {
            Some((
                [5.0, 6.0, 7.0],
                [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
            ))
        }
        fn key_overstrike_mode(&mut self) -> bool {
            false
        }
        fn set_key_overstrike_mode(&mut self, _overstrike: bool) {}
        fn cinematic(&mut self, _call: Cinematic) -> i32 {
            0
        }
        fn resume(
            &mut self,
            call: SdkUiCall,
            _answer: UiAnswer,
        ) -> Result<HostStep<(), SdkUiCall>, ModuleFault> {
            self.log.push(alloc::format!("resume:{call:?}"));
            Ok(HostStep::Done(()))
        }
    }

    #[test]
    fn ui_bridge_decodes_all_fixed_trap_families_and_faults() {
        let mut host = RecordingUiHost::default();
        host.configstrings.insert(0, String::from("zero-cs"));
        host.configstrings.insert(3, String::from("three-cs"));
        let mut files = GuestFiles::default();
        let mut cvars = CvarCopies::default();
        let mut guest = GuestBytes::new(1 << 16);
        for (at, s) in [
            (100u32, "cl_cdkey"),
            (120, "fonts/menu.dat"),
            (150, "tag_head"),
            (170, "menu.txt"),
            (190, "disconnect"),
            (210, "ui_test"),
            (230, "7"),
        ] {
            guest.write_bytes(at, s.as_bytes());
            guest.set_byte(at + s.len() as u32, 0);
        }
        let mut bridge = UiBridge {
            host: &mut host,
            files: &mut files,
            cvars: &mut cvars,
            observer: None,
            call_depth: 0,
            pending: Vec::new(),
        };

        // Protected cvar faults propagate on traps 3, 6, 7, 8.
        assert!(
            bridge
                .dispatch(&Trap::new(3, &[100, 230]), &mut guest)
                .is_err()
        );
        assert!(
            bridge
                .dispatch(&Trap::new(6, &[100, 0]), &mut guest)
                .is_err()
        );
        assert!(bridge.dispatch(&Trap::new(7, &[100]), &mut guest).is_err());
        assert!(
            bridge
                .dispatch(&Trap::new(8, &[100, 230, 0]), &mut guest)
                .is_err()
        );

        // UI_CVAR_INFOSTRINGBUFFER (9): arg(1)=flags, arg(2)=buf, arg(3)=size.
        assert_eq!(
            bridge
                .dispatch(&Trap::new(9, &[0x20, 400, 64]), &mut guest)
                .unwrap(),
            HostStep::Done(0)
        );
        assert_eq!(guest.string(400), b"\\flags\\32");

        // UI_CMD_EXECUTETEXT (12): bad exec_when faults fatally.
        assert_eq!(
            bridge
                .dispatch(&Trap::new(12, &[9, 190]), &mut guest)
                .unwrap_err(),
            Fault::Fatal(String::from("Cbuf_ExecuteText: bad exec_when"))
        );

        // UI_FS_FOPENFILE (13) NULL handle queries length without leaking.
        assert_eq!(
            bridge
                .dispatch(&Trap::new(13, &[170, 0, 0]), &mut guest)
                .unwrap(),
            HostStep::Done(4)
        );
        assert!(bridge.files.open.is_empty());

        // Full RefEntity (22) and SceneView (25) + fault propagation.
        let expected_ent = write_sample_ref_entity(&mut guest, 500);
        assert_eq!(
            bridge.dispatch(&Trap::new(22, &[500]), &mut guest).unwrap(),
            HostStep::Done(0)
        );
        let expected_view = write_sample_ref_def(&mut guest, 700);
        assert_eq!(
            bridge.dispatch(&Trap::new(25, &[700]), &mut guest).unwrap(),
            HostStep::Done(0)
        );
        guest.set_word(776, 0);
        assert!(bridge.dispatch(&Trap::new(25, &[700]), &mut guest).is_err());

        // UI_CM_LERPTAG (29): origin first (+0), axis[3] at +12..+48.
        assert_eq!(
            bridge
                .dispatch(&Trap::new(29, &[1100, 1, 0, 1, 0, 150]), &mut guest)
                .unwrap(),
            HostStep::Done(1)
        );
        assert_eq!(guest.vec3(1100), [5.0, 6.0, 7.0]);
        assert_eq!(guest.vec3(1112), [0.0, 1.0, 0.0]);
        assert_eq!(guest.vec3(1124), [-1.0, 0.0, 0.0]);
        assert_eq!(guest.vec3(1136), [0.0, 0.0, 1.0]);

        // UI_GETGLCONFIG (43): all 21 fields.
        assert_eq!(
            bridge
                .dispatch(&Trap::new(43, &[2000]), &mut guest)
                .unwrap(),
            HostStep::Done(0)
        );
        assert_gl_config_in_guest(&guest, 2000, &sample_gl_config());

        // UI_GETCLIENTSTATE (44): conn_state + 2 words + three 1024-byte buffers.
        assert_eq!(
            bridge
                .dispatch(&Trap::new(44, &[14000]), &mut guest)
                .unwrap(),
            HostStep::Done(0)
        );
        assert_eq!(guest.word(14000), conn_state::ACTIVE);
        assert_eq!(guest.word(14004), 9);
        assert_eq!(guest.word(14008), 2);
        assert_eq!(guest.string(14012), b"arena.example");
        assert_eq!(guest.string(14012 + 1024), b"update-info");
        assert_eq!(guest.string(14012 + 2048), b"connected");

        // UI_GETCONFIGSTRING (45): present returns 1, unset writes NUL & returns 0,
        // negative/out-of-range returns 0 without clamping to 0!
        assert_eq!(
            bridge
                .dispatch(&Trap::new(45, &[3, 18000, 64]), &mut guest)
                .unwrap(),
            HostStep::Done(1)
        );
        assert_eq!(guest.string(18000), b"three-cs");
        guest.set_byte(18100, b'X');
        assert_eq!(
            bridge
                .dispatch(&Trap::new(45, &[5, 18100, 64]), &mut guest)
                .unwrap(),
            HostStep::Done(0)
        );
        assert_eq!(guest.byte(18100), 0);
        guest.set_byte(18200, b'Y');
        assert_eq!(
            bridge
                .dispatch(&Trap::new(45, &[-1, 18200, 64]), &mut guest)
                .unwrap(),
            HostStep::Done(0)
        );
        assert_eq!(
            guest.byte(18200),
            b'Y',
            "negative index must not clamp to configstring 0"
        );

        // UI_CVAR_REGISTER (50) / UI_CVAR_UPDATE (51) write modificationCount.
        assert_eq!(
            bridge
                .dispatch(&Trap::new(50, &[18500, 210, 230, 0]), &mut guest)
                .unwrap(),
            HostStep::Done(0)
        );
        assert_eq!(guest.word(18504), 6);
        assert_eq!(
            bridge
                .dispatch(&Trap::new(51, &[18500]), &mut guest)
                .unwrap(),
            HostStep::Done(0)
        );
        assert_eq!(guest.word(18504), 11);

        // UI_R_REGISTERFONT (55): writes full fontInfo_t out-param.
        assert_eq!(
            bridge
                .dispatch(&Trap::new(55, &[120, 16, 20000]), &mut guest)
                .unwrap(),
            HostStep::Done(0)
        );
        assert_font_in_guest(&guest, 20000, &sample_font());

        // UI_REAL_TIME (64): writes qtime_t.
        let rt = sample_real_time();
        assert_eq!(
            bridge
                .dispatch(&Trap::new(64, &[42000]), &mut guest)
                .unwrap(),
            HostStep::Done(rt.seconds)
        );
        for (i, field) in rt.fields().iter().enumerate() {
            assert_eq!(guest.word(42000 + 4 * i as u32), *field);
        }

        // Legacy UI range includes 69 and 70; trap 111 is rejected!
        assert_eq!(
            bridge.dispatch(&Trap::new(69, &[]), &mut guest).unwrap(),
            HostStep::Done(1)
        );
        assert_eq!(
            bridge.dispatch(&Trap::new(70, &[]), &mut guest).unwrap(),
            HostStep::Done(1)
        );
        assert_eq!(
            bridge
                .dispatch(&Trap::new(111, &[]), &mut guest)
                .unwrap_err(),
            Fault::Drop(String::from("Bad UI system trap: 111"))
        );

        // Nested update_screen (28) + EXEC_NOW (12) stack LIFO without clobber.
        assert!(matches!(
            bridge.dispatch(&Trap::new(28, &[]), &mut guest).unwrap(),
            HostStep::Nested(UiCall::Refresh { .. })
        ));
        assert!(matches!(
            bridge
                .dispatch(&Trap::new(12, &[0, 190]), &mut guest)
                .unwrap(),
            HostStep::Nested(UiCall::ConsoleCommand { .. })
        ));
        assert_eq!(bridge.pending.len(), 2);
        assert_eq!(
            bridge
                .nested_done(
                    UiCall::ConsoleCommand { real_time_ms: 3000 },
                    Ok(1),
                    &mut guest
                )
                .unwrap(),
            HostStep::Done(0)
        );
        assert_eq!(
            bridge
                .nested_done(UiCall::Refresh { time_ms: 3000 }, Ok(0), &mut guest)
                .unwrap(),
            HostStep::Done(0)
        );
        assert!(
            bridge
                .nested_done(UiCall::Refresh { time_ms: 3000 }, Ok(0), &mut guest)
                .is_err()
        );

        #[allow(clippy::drop_non_drop)]
        drop(bridge);
        assert_eq!(host.entities, vec![expected_ent]);
        assert_eq!(host.views, vec![expected_view]);
        assert_eq!(host.legacy_traps, vec![69, 70]);
    }

    /// Build a minimal valid QVM image whose `vmMain` returns `0` immediately
    /// (for testing `load_image` state reset, observer hooks, and `ClientConnect`
    /// allow answers).
    fn minimal_qvm_return_zero() -> Vec<u8> {
        use qvm::Opcode;
        let code: [(Opcode, i32); 3] = [(Opcode::Enter, 8), (Opcode::Const, 0), (Opcode::Leave, 8)];
        let mut bytes = Vec::new();
        for &(op, operand) in &code {
            bytes.push(op as u8);
            bytes.extend(&operand.to_le_bytes()[..op.operand().encoded_len()]);
        }
        let mut out = vec![0u8; 64];
        let put = |out: &mut Vec<u8>, index: usize, value: i32| {
            out[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
        };
        put(&mut out, 0, 0x1272_1444); // VM_MAGIC
        put(&mut out, 1, code.len() as i32); // instruction_count
        put(&mut out, 2, 64); // code_offset
        put(&mut out, 3, bytes.len() as i32); // code_length
        put(&mut out, 4, 64 + bytes.len() as i32); // data_offset
        put(&mut out, 5, 0); // data_length
        put(&mut out, 6, 0); // lit_length
        put(&mut out, 7, 1 << 16); // bss_length
        out.extend_from_slice(&bytes);
        out
    }

    #[test]
    fn load_image_clears_files_and_cvars_and_client_connect_allows() {
        let image = minimal_qvm_return_zero();

        // Game adapter: pre-seed files/cvars, reload, verify cleared,
        // and verify ClientConnect returning 0 maps to allow: true.
        let mut game =
            QvmGameAdapter::empty().with_observer(Box::new(RecordingObserver::default()));
        game.cvars.register("stale");
        game.files.open.insert(
            1,
            OpenFile {
                name: String::from("stale.txt"),
                bytes: vec![1, 2, 3],
                cursor: 0,
                writable: false,
            },
        );
        game.files.next = 1;
        game.load_image(&image).unwrap();
        assert!(game.files.open.is_empty());
        assert_eq!(game.files.next, 0);
        assert!(game.cvars.names.is_empty());
        assert!(game.located.is_none());

        let mut ghost = RecordingGameHost::default();
        let ans = game
            .dispatch(
                &mut ghost,
                SdkGameCall::ClientConnect {
                    seat: Seat::new(0),
                    first_time: true,
                    is_bot: false,
                },
            )
            .unwrap();
        assert_eq!(
            ans,
            SdkGameAnswer::ClientConnect {
                allow: true,
                deny_reason: String::new(),
            }
        );

        // Cgame adapter: load_image clears files, cvars, and server_cmd_argv.
        let mut cgame = QvmCgameAdapter::empty();
        cgame.cvars.register("stale");
        cgame.server_cmd_argv = Some(vec![String::from("stale")]);
        cgame.files.next = 4;
        cgame.load_image(&image).unwrap();
        assert!(cgame.files.open.is_empty());
        assert_eq!(cgame.files.next, 0);
        assert!(cgame.cvars.names.is_empty());
        assert!(cgame.server_cmd_argv.is_none());

        // UI adapter: load_image clears files and cvars.
        let mut ui = QvmUiAdapter::empty();
        ui.cvars.register("stale");
        ui.files.next = 3;
        ui.load_image(&image).unwrap();
        assert!(ui.files.open.is_empty());
        assert_eq!(ui.files.next, 0);
        assert!(ui.cvars.names.is_empty());
    }
}
