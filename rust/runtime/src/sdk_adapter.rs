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
//! The product composition still drives the legacy hosts
//! directly; these adapters are the module-trait face of
//! the same guests, proven against recording hosts in
//! tests. Wiring composition to drive composed modules
//! through typed host execution is the named remainder in
//! the slice issue, because typed execution over the
//! server and client hosts is its own cutover and must not
//! be faked by encoding typed calls back into word frames.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use cgame_api::{CgameAnswer, CgameCall as SdkCgameCall, CgameHost, CgameModule, StereoFrame};
use game_api::{
    GameAnswer as SdkGameAnswer, GameCall as SdkGameCall, GameHost, GameModule, NativeWorld,
    WorldEntities,
};
use sdk_types::{Cinematic, HostStep, LegacyStep, LegacyTrap, ModuleFault, RefEntity, Seat};
use server::{EntityFields, GuestEntities, GuestLayout, PlayerLayout};
use ui_api::{ExecMode, UiAnswer, UiCall as SdkUiCall, UiHost, UiModule};

use crate::client_host::cgame::{CgameCall, CgameGuest, CgameTrapSink, CgameTrapStep, QvmCgame};
use crate::client_host::ui::{QvmUi, UiCall, UiGuest, UiTrapSink, UiTrapStep};
use crate::output::Fault;
use crate::server_host::{
    BufferFill, Game, GameAnswer, GameCall, GuestAccess, QvmGame, Trap, TrapSink, TrapStep,
};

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

fn write_cvar_copy(
    guest: &mut dyn GuestAccess,
    at: u32,
    handle: i32,
    value: &sdk_types::CvarValue,
) {
    // vmCvar_t layout: handle 0, modificationCount 4,
    // value 8, integer 12, string 16 (272 bytes).
    guest.set_word(at, handle);
    guest.set_word(at.wrapping_add(4), 0);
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
    guest.set_word(at, i32::from(trace.all_solid));
    guest.set_word(at.wrapping_add(4), i32::from(trace.start_solid));
    guest.set_float(at.wrapping_add(8), trace.fraction);
    guest.set_vec3(at.wrapping_add(12), trace.end);
    guest.set_vec3(at.wrapping_add(24), trace.plane_normal);
    guest.set_float(at.wrapping_add(36), trace.plane_dist);
    guest.set_word(at.wrapping_add(40), 0);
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

fn parse_ref_entity(guest: &dyn GuestAccess, at: u32) -> RefEntity {
    let mut shader_rgba = [0u8; 4];
    guest.bytes(at.wrapping_add(116), &mut shader_rgba);
    RefEntity {
        model: sdk_types::ModelHandle::from_raw(guest.word(at.wrapping_add(8))),
        origin: guest.vec3(at.wrapping_add(68)),
        axis: [
            guest.vec3(at.wrapping_add(28)),
            guest.vec3(at.wrapping_add(40)),
            guest.vec3(at.wrapping_add(52)),
        ],
        frame: guest.word(at.wrapping_add(80)),
        old_origin: guest.vec3(at.wrapping_add(84)),
        old_frame: guest.word(at.wrapping_add(96)),
        backlerp: guest.float(at.wrapping_add(100)),
        skin: sdk_types::SkinHandle::from_raw(guest.word(at.wrapping_add(108))),
        custom_shader: sdk_types::ShaderHandle::from_raw(guest.word(at.wrapping_add(112))),
        shader_rgba,
        shader_time: guest.float(at.wrapping_add(128)),
        radius: guest.float(at.wrapping_add(132)),
        rotation: guest.float(at.wrapping_add(136)),
        non_normalized_axes: guest.word(at.wrapping_add(64)) != 0,
    }
}

/// refdef_t: x, y, width, height, fov_x, fov_y, vieworg,
/// viewaxis, time, areamask. The typed scene call carries
/// the view, time, and areamask; the rectangle is renderer
/// state the host already owns from the canvas.
fn parse_ref_def(guest: &dyn GuestAccess, at: u32) -> sdk_types::SceneView {
    let mut areamask = [0u8; 32];
    guest.bytes(at.wrapping_add(80), &mut areamask);
    sdk_types::SceneView {
        origin: guest.vec3(at.wrapping_add(24)),
        axis: [
            guest.vec3(at.wrapping_add(36)),
            guest.vec3(at.wrapping_add(48)),
            guest.vec3(at.wrapping_add(60)),
        ],
        fov: [
            guest.float(at.wrapping_add(16)),
            guest.float(at.wrapping_add(20)),
        ],
        time_ms: guest.word(at.wrapping_add(72)),
        areamask,
    }
}

/// Adapter-local math and memory traps: the guest has no
/// standard library, so these never reach a host trait.
/// Answers use the one deterministic math crate, as slice
/// 0 unified them. `game` selects the game numbering
/// (matrix, angle vectors, perpendicular, floor, ceil at
/// 107..=111) over the cgame and UI numbering (floor,
/// ceil, acos).
/// SnapVector rounding: nearest integer, halves away
/// from zero, as the stock trap's rint-style answer.
fn snap_component(value: f32) -> f32 {
    if value >= 0.0 {
        math::floor_f32(value + 0.5)
    } else {
        math::ceil_f32(value - 0.5)
    }
}

fn math_mem_trap(trap: &Trap, guest: &mut dyn GuestAccess, game: bool) -> Option<i32> {
    let f = |n: usize| trap.float_arg(n);
    let bits = |value: f32| value.to_bits() as i32;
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
            let value = guest.string(trap.arg(2) as u32);
            guest.write_buffer(
                trap.arg(1) as u32,
                trap.arg(3),
                &value,
                BufferFill::Strncpyz,
            );
            0
        }
        103 => bits(math::sin_f64(f64::from(f(1))) as f32),
        104 => bits(math::cos_f64(f64::from(f(1))) as f32),
        105 => bits(math::atan2_f64(f64::from(f(1)), f64::from(f(2))) as f32),
        106 => bits(math::sqrt_f32(f(1))),
        107 if game => {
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
        108 if game => {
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
        109 if game => {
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
        110 if game => bits(math::floor_f32(f(1))),
        111 if game => bits(math::ceil_f32(f(1))),
        107 => bits(math::floor_f32(f(1))),
        108 => bits(math::ceil_f32(f(1))),
        111 => bits(math::acos_f64(f64::from(f(1))) as f32),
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
    fn open(
        &mut self,
        name: String,
        mode: i32,
        read: impl FnOnce(&str) -> Option<Vec<u8>>,
    ) -> (i32, i32) {
        let writable = mode != 0;
        let existing = read(&name);
        let bytes = match (mode, existing) {
            (0, None) => return (0, -1),
            (1, _) => Vec::new(),
            (_, Some(bytes)) => bytes,
            (_, None) => Vec::new(),
        };
        let length = bytes.len() as i32;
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
        (handle, length)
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

    fn seek(&mut self, handle: i32, offset: i32, origin: i32) -> i32 {
        let Some(file) = self.open.get_mut(&handle) else {
            return -1;
        };
        let base = match origin {
            0 => file.cursor as i64,
            1 => file.bytes.len() as i64,
            2 => 0,
            _ => return -1,
        };
        let at = (base + i64::from(offset)).clamp(0, file.bytes.len() as i64);
        file.cursor = at as usize;
        0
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
            empty_world: NativeWorld::default(),
        }
    }

    pub fn load(image: &[u8]) -> Result<Self, ModuleFault> {
        let mut adapter = Self::empty();
        adapter.load_image(image)?;
        Ok(adapter)
    }

    pub fn load_image(&mut self, image: &[u8]) -> Result<(), ModuleFault> {
        self.guest
            .load(image)
            .map_err(|_| ModuleFault::fatal("VM_Create on game failed"))?;
        self.located = None;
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
    fn needs_image(&self) -> bool {
        true
    }
    fn load_image(&mut self, image: &[u8]) -> Result<(), ModuleFault> {
        QvmGameAdapter::load_image(self, image)
    }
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
            ..
        } = self;
        let mut sink = GameBridge {
            host,
            located,
            files,
            cvars,
            pending: None,
        };
        let client_connect = matches!(call, SdkGameCall::ClientConnect { .. });
        match guest.call(&mut sink, sdk_game_call(call)) {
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
enum GamePending {
    Host,
    Botlib,
}

struct GameBridge<'a> {
    host: &'a mut dyn GameHost,
    located: &'a mut Option<LocatedData>,
    files: &'a mut GuestFiles,
    cvars: &'a mut CvarCopies,
    pending: Option<GamePending>,
}

impl GameBridge<'_> {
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

    fn step(
        &mut self,
        step: Result<HostStep<(), SdkGameCall>, ModuleFault>,
    ) -> Result<TrapStep, Fault> {
        match step.map_err(fault)? {
            HostStep::Done(()) => Ok(TrapStep::Answer(0)),
            HostStep::Nested(call) => {
                self.pending = Some(GamePending::Host);
                Ok(TrapStep::Nested(sdk_game_call(call)))
            }
        }
    }
}

impl crate::server_host::GameSink for GameBridge<'_> {
    fn game_host(&mut self) -> &mut dyn GameHost {
        self.host
    }
}

impl TrapSink for GameBridge<'_> {
    fn dispatch(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<TrapStep, Fault> {
        if let Some(value) = math_mem_trap(trap, guest, true) {
            return Ok(TrapStep::Answer(value));
        }
        let arg = |n: usize| trap.arg(n);
        let answer = |value: i32| Ok(TrapStep::Answer(value));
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
                let at = arg(1) as u32;
                let handle = guest.word(at);
                if let Some(name) = self.cvars.name(handle).map(String::from) {
                    let value = self.host.cvar_update(&name);
                    write_cvar_copy(guest, at, handle, &value);
                }
                answer(0)
            }
            5 => {
                let name = text(guest, arg(1));
                // VMA(0) is null: reset to the default, as
                // the stock dispatch does.
                if arg(2) == 0 {
                    self.host.cvar_reset(&name);
                } else {
                    let value = text(guest, arg(2));
                    self.host.cvar_set(&name, &value);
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
                    guest.set_byte(arg(2) as u32, 0);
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
                let (handle, length) = self.files.open(name, arg(3), |name| host.read_file(name));
                if arg(2) != 0 {
                    guest.set_word(arg(2) as u32, handle);
                }
                answer(length)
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
                let command = text(guest, arg(2));
                self.host.send_console_command(&command);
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
                        // Seat count is host state the adapter
                        // does not own; the located player
                        // array is bounded by guest memory in
                        // the view, so a generous count reads
                        // zeroes past the real seats.
                        count: 64,
                    },
                });
                answer(0)
            }
            16 => {
                let reason = text(guest, arg(2));
                let step = self
                    .host
                    .drop_client(Seat::new(arg(1).max(0) as u32), &reason);
                self.step(step)
            }
            17 => {
                let command = text(guest, arg(2));
                let seat = (arg(1) >= 0).then(|| Seat::new(arg(1) as u32));
                let step = self.host.send_server_command(seat, &command);
                self.step(step)
            }
            18 => {
                let value = text(guest, arg(2));
                self.host.set_configstring(arg(1).max(0) as usize, &value);
                answer(0)
            }
            19 => {
                let value = self.host.configstring(arg(1).max(0) as usize);
                guest.write_buffer(
                    arg(2) as u32,
                    arg(3),
                    value.as_bytes(),
                    BufferFill::Strncpyz,
                );
                answer(0)
            }
            20 => {
                let value = self.host.userinfo(Seat::new(arg(1).max(0) as u32));
                guest.write_buffer(
                    arg(2) as u32,
                    arg(3),
                    value.as_bytes(),
                    BufferFill::Strncpyz,
                );
                answer(0)
            }
            21 => {
                let value = text(guest, arg(2));
                self.host
                    .set_userinfo(Seat::new(arg(1).max(0) as u32), &value);
                answer(0)
            }
            22 => {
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
                let number = self.entity_number(guest, arg(1));
                let name = text(guest, arg(2));
                let mut world = self.world(guest);
                self.host.set_brush_model(&mut world, number, &name);
                answer(0)
            }
            24 | 43 => {
                let (start, mins, maxs, end) = (
                    guest.vec3(arg(2) as u32),
                    guest.vec3(arg(3) as u32),
                    guest.vec3(arg(4) as u32),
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
                let number = self.entity_number(guest, arg(1));
                self.host.adjust_area_portal_state(number, arg(2) != 0);
                answer(0)
            }
            29 => answer(i32::from(self.host.areas_connected(arg(1), arg(2)))),
            30 => {
                // Link takes an entity pointer; the number
                // is the entity's index in the located
                // array, as the stock dispatch derives it.
                let number = self.entity_number(guest, arg(1));
                let mut world = self.world(guest);
                self.host.link_entity(&mut world, number);
                answer(0)
            }
            31 => {
                let number = self.entity_number(guest, arg(1));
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
                    guest.set_word(arg(3) as u32 + 4 * i as u32, *number);
                }
                answer(count as i32)
            }
            33 | 44 => {
                let (mins, maxs) = (guest.vec3(arg(1) as u32), guest.vec3(arg(2) as u32));
                let number = self.entity_number(guest, arg(3));
                let world = self.world(guest);
                answer(i32::from(self.host.entity_contact(
                    &world,
                    mins,
                    maxs,
                    number,
                    trap.number == 44,
                )))
            }
            34 => answer(
                self.host
                    .bot_allocate_client()
                    .map(|seat| seat.get() as i32)
                    .unwrap_or(-1),
            ),
            35 => {
                self.host.bot_free_client(Seat::new(arg(1).max(0) as u32));
                answer(0)
            }
            36 => match self.host.user_cmd(Seat::new(arg(1).max(0) as u32)) {
                // Stock G_GET_USERCMD answers 0 on success.
                Some(cmd) => {
                    write_usercmd(guest, arg(2) as u32, &cmd);
                    answer(0)
                }
                None => answer(0),
            },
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
                guest.set_byte(at, 0);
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
                let count = arg(2).max(0) as usize;
                let points: Vec<sdk_types::Vec3> = (0..count)
                    .map(|i| guest.vec3(arg(3) as u32 + 12 * i as u32))
                    .collect();
                answer(self.host.debug_polygon_create(arg(1), &points).unwrap_or(0))
            }
            40 => {
                self.host.debug_polygon_delete(arg(1));
                answer(0)
            }
            41 => answer(self.host.real_time()),
            42 => {
                // SnapVector is adapter math: round each
                // component to the nearest integer in place.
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
            45 => answer(self.files.seek(arg(1), arg(2), arg(3))),
            200..=211 | 300..=318 | 400..=423 | 500..=581 => {
                let legacy = LegacyTrap::new(trap.number, &trap.args);
                match self
                    .host
                    .botlib_trap(legacy, guest.data_mut())
                    .map_err(fault)?
                {
                    LegacyStep::Answer(value) => answer(value),
                    LegacyStep::Nested(call) => {
                        self.pending = Some(GamePending::Botlib);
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

    fn nested_done(
        &mut self,
        call: GameCall,
        answer: Result<GameAnswer, Fault>,
        guest: &mut dyn GuestAccess,
    ) -> Result<TrapStep, Fault> {
        let sdk_call = runtime_game_call(call);
        let sdk_answer = match answer {
            Ok(GameAnswer::Done) => SdkGameAnswer::Done,
            Ok(GameAnswer::Refused(reason)) => SdkGameAnswer::ClientConnect {
                allow: false,
                deny_reason: String::from_utf8_lossy(&reason).into_owned(),
            },
            Ok(GameAnswer::Claimed(handled)) => SdkGameAnswer::ConsoleCommand { handled },
            Err(f) => return Err(f),
        };
        match self.pending.take() {
            Some(GamePending::Host) => {
                let step = self.host.resume(sdk_call, sdk_answer);
                self.step(step)
            }
            Some(GamePending::Botlib) => {
                match self
                    .host
                    .botlib_resume(sdk_call, sdk_answer, guest.data_mut())
                    .map_err(fault)?
                {
                    LegacyStep::Answer(value) => Ok(TrapStep::Answer(value)),
                    LegacyStep::Nested(next) => {
                        self.pending = Some(GamePending::Botlib);
                        Ok(TrapStep::Nested(sdk_game_call(next)))
                    }
                }
            }
            None => Ok(TrapStep::Answer(0)),
        }
    }
}

impl GameBridge<'_> {
    fn entity_number(&self, guest: &dyn GuestAccess, pointer: i32) -> usize {
        let Some(located) = *self.located else {
            return 0;
        };
        let mask = guest.size().saturating_sub(1) as usize;
        let at = pointer as u32 as usize & mask;
        if located.entities.stride == 0 || at < located.entities.base {
            return 0;
        }
        (at - located.entities.base) / located.entities.stride
    }
}

/// The QVM cgame behind `CgameModule`.
pub struct QvmCgameAdapter {
    guest: QvmCgame,
    files: GuestFiles,
    cvars: CvarCopies,
}

impl QvmCgameAdapter {
    pub fn empty() -> Self {
        Self {
            guest: QvmCgame::empty(),
            files: GuestFiles::default(),
            cvars: CvarCopies::default(),
        }
    }
    pub fn load(image: &[u8]) -> Result<Self, ModuleFault> {
        let mut adapter = Self::empty();
        adapter.load_image(image)?;
        Ok(adapter)
    }
    pub fn load_image(&mut self, image: &[u8]) -> Result<(), ModuleFault> {
        self.guest
            .load(image)
            .map_err(|_| ModuleFault::fatal("VM_Create on cgame failed"))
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
    fn needs_image(&self) -> bool {
        true
    }
    fn load_image(&mut self, image: &[u8]) -> Result<(), ModuleFault> {
        QvmCgameAdapter::load_image(self, image)
    }
    fn dispatch(
        &mut self,
        host: &mut dyn CgameHost,
        call: SdkCgameCall,
    ) -> Result<CgameAnswer, ModuleFault> {
        let Self {
            guest,
            files,
            cvars,
        } = self;
        let mut sink = CgameBridge {
            host,
            files,
            cvars,
            pending: None,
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

struct CgameBridge<'a> {
    host: &'a mut dyn CgameHost,
    files: &'a mut GuestFiles,
    cvars: &'a mut CvarCopies,
    pending: Option<SdkCgameCall>,
}

impl CgameBridge<'_> {
    fn step(
        &mut self,
        step: Result<HostStep<(), SdkCgameCall>, ModuleFault>,
    ) -> Result<CgameTrapStep, Fault> {
        match step.map_err(fault)? {
            HostStep::Done(()) => Ok(CgameTrapStep::Answer(0)),
            HostStep::Nested(call) => {
                self.pending = Some(call);
                Ok(CgameTrapStep::Nested(sdk_cgame_call(call)))
            }
        }
    }
}

impl crate::client_host::CgameSink for CgameBridge<'_> {
    fn cgame_host(&mut self) -> &mut dyn cgame_api::CgameHost {
        self.host
    }
}

impl CgameTrapSink for CgameBridge<'_> {
    fn dispatch(
        &mut self,
        trap: &Trap,
        guest: &mut dyn GuestAccess,
    ) -> Result<CgameTrapStep, Fault> {
        if let Some(value) = math_mem_trap(trap, guest, false) {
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
                let at = arg(1) as u32;
                let handle = guest.word(at);
                if let Some(name) = self.cvars.name(handle).map(String::from) {
                    let value = self.host.cvar_update(&name);
                    write_cvar_copy(guest, at, handle, &value);
                }
                answer(0)
            }
            5 => {
                let name = text(guest, arg(1));
                let value = text(guest, arg(2));
                self.host.cvar_set(&name, &value);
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
            7 => answer(self.host.argv().len() as i32),
            8 => {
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
            9 => {
                let value = self.host.args_string();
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
                let (handle, length) = self.files.open(name, arg(3), |name| host.read_file(name));
                if arg(2) != 0 {
                    guest.set_word(arg(2) as u32, handle);
                }
                answer(length)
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
                self.step(step)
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
                self.step(step)
            }
            18 | 36 => {
                let name = text(guest, arg(1));
                self.host.load_map(&name);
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
                let trace = self.host.box_trace(
                    vec3(guest, arg(2)),
                    vec3(guest, arg(4)),
                    vec3(guest, arg(5)),
                    vec3(guest, arg(3)),
                    sdk_types::ModelHandle::from_raw(arg(6)),
                    arg(7),
                );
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
                // Mark fragments: points array in, fragment
                // records out. The typed call answers the
                // points; the record layout is adapter work.
                let points = self.host.mark_fragments(
                    vec3(guest, arg(3)),
                    vec3(guest, arg(4)),
                    trap.float_arg(5),
                    arg(2).max(0) as usize,
                );
                let max_points = arg(6).max(0) as usize;
                let written = points.len().min(max_points);
                for (i, point) in points.iter().take(written).enumerate() {
                    guest.set_vec3(arg(7) as u32 + 12 * i as u32, *point);
                }
                answer(written as i32)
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
                    [guest.vec3(at), guest.vec3(at + 12), guest.vec3(at + 24)],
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
                        let at = base + ((poly * num_verts + v) * 24) as u32;
                        let mut rgba = [0u8; 4];
                        guest.bytes(at + 20, &mut rgba);
                        verts.push((
                            guest.vec3(at),
                            [guest.float(at + 12), guest.float(at + 16)],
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
                self.host.render_scene(&view);
                answer(0)
            }
            45 => {
                if arg(1) == 0 {
                    self.host.set_color(None);
                } else {
                    let at = arg(1) as u32;
                    self.host.set_color(Some([
                        guest.float(at),
                        guest.float(at + 4),
                        guest.float(at + 8),
                        guest.float(at + 12),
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
                        // orientation_t: origin first, then axis.
                        let at = arg(1) as u32;
                        guest.set_vec3(at, origin);
                        for (i, row) in axis.iter().enumerate() {
                            guest.set_vec3(at + 12 + 12 * i as u32, *row);
                        }
                        answer(1)
                    }
                    None => answer(0),
                }
            }
            49 => {
                let (width, height, aspect) = self.host.gl_config();
                let at = arg(1) as u32;
                // glconfig_t int block after the strings.
                guest.set_word(at + 11304, width);
                guest.set_word(at + 11308, height);
                guest.set_float(at + 11312, aspect);
                answer(0)
            }
            50 => {
                // gameState_t: stringOffsets[1024], then
                // stringData[16000] with dataCount after it.
                // Offset 0 means empty, so data starts at 1
                // with stringData[0] as the empty string.
                let strings = self.host.game_state();
                let at = arg(1) as u32;
                guest.set_byte(at + 4096, 0);
                let mut data_count = 1usize;
                for i in 0..1024 {
                    let value = strings.get(i).map(String::as_str).unwrap_or("");
                    if value.is_empty() || data_count + value.len() + 1 > 16000 {
                        guest.set_word(at + 4 * i as u32, 0);
                        continue;
                    }
                    guest.set_word(at + 4 * i as u32, data_count as i32);
                    guest.write_bytes(at + 4096 + data_count as u32, value.as_bytes());
                    guest.set_byte(at + 4096 + (data_count + value.len()) as u32, 0);
                    data_count += value.len() + 1;
                }
                guest.set_word(at + 4096 + 16000, data_count as i32);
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
                    let at = arg(2) as u32;
                    guest.set_word(at, view.snap_flags);
                    guest.set_word(at + 8, view.server_time_ms);
                    guest.write_bytes(at + 12, &view.areamask);
                    for (i, word) in view.player_state.iter().enumerate() {
                        guest.set_word(at + 44 + 4 * i as u32, word.as_i32());
                    }
                    let entities_at = at + 44 + 117 * 4;
                    guest.set_word(entities_at, view.entities.len().min(256) as i32);
                    for (e, entity) in view.entities.iter().take(256).enumerate() {
                        for (i, word) in entity.iter().enumerate() {
                            guest.set_word(
                                entities_at + 4 + ((e * 52 + i) * 4) as u32,
                                word.as_i32(),
                            );
                        }
                    }
                    guest.set_word(at + 53768, view.server_command_sequence);
                    answer(1)
                }
                None => answer(0),
            },
            53 => match self.host.server_command(arg(1)) {
                Some(_) => answer(1),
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
                let handle = self.host.register_font(&name, arg(2));
                let _ = handle;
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
            70 => answer(self.host.real_time()),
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
            73 => {
                let (ambient, directed) = self.host.light_for_point(vec3(guest, arg(1)));
                guest.set_vec3(arg(2) as u32, ambient);
                guest.set_vec3(arg(3) as u32, directed);
                answer(1)
            }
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
            89 => answer(self.files.seek(arg(1), arg(2), arg(3))),
            _ => Err(Fault::Drop(alloc::format!(
                "Bad cgame system trap: {}",
                trap.number
            ))),
        }
    }

    fn nested_done(
        &mut self,
        call: CgameCall,
        answer: Result<i32, Fault>,
        _guest: &mut dyn GuestAccess,
    ) -> Result<CgameTrapStep, Fault> {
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
        self.pending.take();
        let step = self.host.resume(sdk_call, sdk_answer);
        self.step(step)
    }
}

/// The QVM UI behind `UiModule`.
pub struct QvmUiAdapter {
    guest: QvmUi,
    files: GuestFiles,
    cvars: CvarCopies,
}

impl QvmUiAdapter {
    pub fn empty() -> Self {
        Self {
            guest: QvmUi::empty(),
            files: GuestFiles::default(),
            cvars: CvarCopies::default(),
        }
    }
    pub fn load(image: &[u8]) -> Result<Self, ModuleFault> {
        let mut adapter = Self::empty();
        adapter.load_image(image)?;
        Ok(adapter)
    }
    pub fn load_image(&mut self, image: &[u8]) -> Result<(), ModuleFault> {
        self.guest
            .load(image)
            .map_err(|_| ModuleFault::fatal("VM_Create on UI failed"))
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
    fn needs_image(&self) -> bool {
        true
    }
    fn load_image(&mut self, image: &[u8]) -> Result<(), ModuleFault> {
        QvmUiAdapter::load_image(self, image)
    }
    fn dispatch(
        &mut self,
        host: &mut dyn UiHost,
        call: SdkUiCall,
    ) -> Result<UiAnswer, ModuleFault> {
        let Self {
            guest,
            files,
            cvars,
        } = self;
        let mut sink = UiBridge {
            host,
            files,
            cvars,
            pending: None,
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

struct UiBridge<'a> {
    host: &'a mut dyn UiHost,
    files: &'a mut GuestFiles,
    cvars: &'a mut CvarCopies,
    pending: Option<SdkUiCall>,
}

impl UiBridge<'_> {
    fn step(
        &mut self,
        step: Result<HostStep<(), SdkUiCall>, ModuleFault>,
    ) -> Result<UiTrapStep, Fault> {
        match step.map_err(fault)? {
            HostStep::Done(()) => Ok(HostStep::Done(0)),
            HostStep::Nested(call) => {
                self.pending = Some(call);
                Ok(HostStep::Nested(sdk_ui_call(call)))
            }
        }
    }
}

impl crate::client_host::UiSink for UiBridge<'_> {
    fn ui_host(&mut self) -> &mut dyn ui_api::UiHost {
        self.host
    }
}

impl UiTrapSink for UiBridge<'_> {
    fn dispatch(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<UiTrapStep, Fault> {
        if let Some(value) = math_mem_trap(trap, guest, false) {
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
                self.host.cvar_set(&name, &value);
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
                self.host.cvar_set_value(&name, trap.float_arg(2));
                answer(0)
            }
            7 => {
                let name = text(guest, arg(1));
                self.host.cvar_reset(&name);
                answer(0)
            }
            8 => {
                let name = text(guest, arg(1));
                let value = text(guest, arg(2));
                self.host.cvar_create(&name, &value, arg(3) as u32);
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
                let mode = match arg(1) {
                    0 => ExecMode::Now,
                    1 => ExecMode::Insert,
                    _ => ExecMode::Append,
                };
                let command = text(guest, arg(2));
                let step = self.host.cmd_execute_text(mode, &command);
                self.step(step)
            }
            13 => {
                let name = text(guest, arg(1));
                let host = &mut *self.host;
                let (handle, length) = self.files.open(name, arg(3), |name| host.read_file(name));
                if arg(2) != 0 {
                    guest.set_word(arg(2) as u32, handle);
                }
                answer(length)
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
                guest.set_byte(at, 0);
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
                    let at = base + (v * 24) as u32;
                    let mut rgba = [0u8; 4];
                    guest.bytes(at + 20, &mut rgba);
                    verts.push((
                        guest.vec3(at),
                        [guest.float(at + 12), guest.float(at + 16)],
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
                self.host.render_scene(&view);
                answer(0)
            }
            26 => {
                if arg(1) == 0 {
                    self.host.set_color(None);
                } else {
                    let at = arg(1) as u32;
                    self.host.set_color(Some([
                        guest.float(at),
                        guest.float(at + 4),
                        guest.float(at + 8),
                        guest.float(at + 12),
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
                self.step(step)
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
                        // orientation_t: origin first, then axis.
                        let at = arg(1) as u32;
                        guest.set_vec3(at, origin);
                        for (i, row) in axis.iter().enumerate() {
                            guest.set_vec3(at + 12 + 12 * i as u32, *row);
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
                let at = arg(1) as u32;
                guest.set_word(at + 11304, config.vid_width);
                guest.set_word(at + 11308, config.vid_height);
                guest.set_float(at + 11312, config.window_aspect);
                answer(0)
            }
            44 => {
                // uiClientState_t: connState, connectPacketCount,
                // clientNum, then three MAX_STRING_CHARS buffers.
                let state = self.host.client_state();
                let at = arg(1) as u32;
                guest.set_word(at, state.conn_state);
                guest.set_word(at + 4, state.connect_packet_count);
                guest.set_word(at + 8, state.client_num);
                for (i, text) in [
                    &state.server_name,
                    &state.update_info_string,
                    &state.message_string,
                ]
                .iter()
                .enumerate()
                {
                    guest.write_buffer(
                        at + 12 + 1024 * i as u32,
                        1024,
                        text.as_bytes(),
                        BufferFill::Strncpyz,
                    );
                }
                answer(0)
            }
            45 => {
                // Unset answers false with one NUL written;
                // present answers true.
                let value = self.host.configstring(arg(1).max(0) as usize);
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
                let at = arg(1) as u32;
                let handle = guest.word(at);
                if let Some(name) = self.cvars.name(handle).map(String::from) {
                    let value = self.host.cvar_update(&name);
                    write_cvar_copy(guest, at, handle, &value);
                }
                answer(0)
            }
            52 => answer(64 * 1024 * 1024),
            55 => {
                let name = text(guest, arg(1));
                let handle = self.host.register_font(&name, arg(2));
                let _ = handle;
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
            64 => answer(self.host.real_time()),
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
            86 => answer(self.files.seek(arg(1), arg(2), arg(3))),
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

    fn nested_done(
        &mut self,
        call: UiCall,
        answer: Result<i32, Fault>,
        _guest: &mut dyn GuestAccess,
    ) -> Result<UiTrapStep, Fault> {
        let value = answer?;
        let Some(sdk_call) = runtime_ui_call(call) else {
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
        self.pending.take();
        let step = self.host.resume(sdk_call, sdk_answer);
        self.step(step)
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
    use game_api::{CvarValue, LegacyBotlib};

    #[derive(Default)]
    struct RecordingHost {
        log: Vec<String>,
        configstrings: BTreeMap<usize, String>,
        botlib: Vec<i32>,
    }

    impl LegacyBotlib for RecordingHost {
        fn botlib_trap(
            &mut self,
            trap: LegacyTrap,
            _guest: &mut [u8],
        ) -> Result<LegacyStep<SdkGameCall>, ModuleFault> {
            self.botlib.push(trap.number);
            Ok(LegacyStep::Answer(7))
        }
    }

    impl GameHost for RecordingHost {
        fn print(&mut self, message: &str) {
            self.log.push(alloc::format!("print:{message}"));
        }
        fn milliseconds(&mut self) -> i32 {
            1234
        }
        fn cvar_register(&mut self, name: &str, default: &str, _flags: u32) -> CvarValue {
            self.log.push(alloc::format!("register:{name}={default}"));
            CvarValue {
                value: 1.5,
                integer: 1,
                string: String::from(default),
            }
        }
        fn cvar_update(&mut self, _name: &str) -> CvarValue {
            CvarValue::default()
        }
        fn cvar_set(&mut self, name: &str, value: &str) {
            self.log.push(alloc::format!("set:{name}={value}"));
        }
        fn configstring(&mut self, index: usize) -> String {
            self.configstrings.get(&index).cloned().unwrap_or_default()
        }
        fn set_configstring(&mut self, index: usize, value: &str) {
            self.configstrings.insert(index, String::from(value));
        }
        fn userinfo(&mut self, _seat: Seat) -> String {
            String::new()
        }
        fn set_userinfo(&mut self, _seat: Seat, _value: &str) {}
        fn send_console_command(&mut self, command: &str) {
            self.log.push(alloc::format!("console:{command}"));
        }
        fn send_server_command(
            &mut self,
            _seat: Option<Seat>,
            _command: &str,
        ) -> Result<HostStep<(), SdkGameCall>, ModuleFault> {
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
        fn unlink_entity(&mut self, _world: &mut dyn WorldEntities, _number: usize) {}
        fn entities_in_box(
            &mut self,
            _world: &dyn WorldEntities,
            _mins: sdk_types::Vec3,
            _maxs: sdk_types::Vec3,
            _list: &mut [i32],
        ) -> usize {
            0
        }
        fn trace(
            &mut self,
            _world: &dyn WorldEntities,
            _start: sdk_types::Vec3,
            _mins: sdk_types::Vec3,
            _maxs: sdk_types::Vec3,
            end: sdk_types::Vec3,
            _pass: i32,
            _mask: i32,
        ) -> sdk_types::Trace {
            sdk_types::Trace {
                end,
                ..sdk_types::Trace::default()
            }
        }
        fn trace_hits(
            &mut self,
            _world: &dyn WorldEntities,
            _query: &sdk_types::TraceQuery,
            out: &mut sdk_types::HitList,
        ) {
            out.clear();
        }
        fn point_contents(
            &mut self,
            _world: &dyn WorldEntities,
            _point: sdk_types::Vec3,
            _pass: i32,
        ) -> i32 {
            0
        }
        fn in_pvs(&mut self, _eye: sdk_types::Vec3, _target: sdk_types::Vec3) -> bool {
            true
        }
        fn set_brush_model(&mut self, _world: &mut dyn WorldEntities, _number: usize, _name: &str) {
        }
        fn user_cmd(&mut self, _seat: Seat) -> Option<sdk_types::UserCmd> {
            None
        }
        fn read_file(&mut self, _name: &str) -> Option<Vec<u8>> {
            Some(b"file-bytes".to_vec())
        }
        fn argv(&mut self) -> Vec<String> {
            vec![String::from("cmd"), String::from("arg")]
        }
        fn resume(
            &mut self,
            _call: SdkGameCall,
            _answer: SdkGameAnswer,
        ) -> Result<HostStep<(), SdkGameCall>, ModuleFault> {
            self.log.push(String::from("resume"));
            Ok(HostStep::Done(()))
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

    #[test]
    fn game_bridge_decodes_core_traps_into_typed_calls() {
        let mut host = RecordingHost::default();
        let mut located = None;
        let mut files = GuestFiles::default();
        let mut cvars = CvarCopies::default();
        let mut guest = guest_with(&[
            (100, "hello"),
            (200, "sv_test"),
            (300, "42"),
            (400, "mapname"),
        ]);
        let mut bridge = GameBridge {
            host: &mut host,
            located: &mut located,
            files: &mut files,
            cvars: &mut cvars,
            pending: None,
        };
        let step = bridge.dispatch(&Trap::new(0, &[100]), &mut guest).unwrap();
        assert_eq!(step, TrapStep::Answer(0));
        let step = bridge.dispatch(&Trap::new(2, &[]), &mut guest).unwrap();
        assert_eq!(step, TrapStep::Answer(1234));
        // Cvar register writes the guest copy.
        bridge
            .dispatch(&Trap::new(3, &[1000, 200, 300, 0]), &mut guest)
            .unwrap();
        assert_eq!(guest.float(1008), 1.5);
        assert_eq!(guest.string(1016), b"42");
        // Configstring round trip through the typed host.
        bridge
            .dispatch(&Trap::new(18, &[5, 400]), &mut guest)
            .unwrap();
        bridge
            .dispatch(&Trap::new(19, &[5, 2000, 64]), &mut guest)
            .unwrap();
        assert_eq!(guest.string(2000), b"mapname");
        // Drop re-enters as a nested disconnect, then resumes.
        let step = bridge
            .dispatch(&Trap::new(16, &[2, 100]), &mut guest)
            .unwrap();
        assert_eq!(
            step,
            TrapStep::Nested(GameCall::ClientDisconnect { seat: 2 })
        );
        let step = bridge
            .nested_done(
                GameCall::ClientDisconnect { seat: 2 },
                Ok(GameAnswer::Done),
                &mut guest,
            )
            .unwrap();
        assert_eq!(step, TrapStep::Answer(0));
        // Botlib routes whole to the legacy sub-trait.
        let step = bridge
            .dispatch(&Trap::new(500, &[1, 2]), &mut guest)
            .unwrap();
        assert_eq!(step, TrapStep::Answer(7));
        // Math traps answer adapter-locally.
        let step = bridge
            .dispatch(&Trap::new(110, &[(1.9f32).to_bits() as i32]), &mut guest)
            .unwrap();
        assert_eq!(step, TrapStep::Answer((1.0f32).to_bits() as i32));
        // Unknown traps fault with the stock wording.
        let err = bridge
            .dispatch(&Trap::new(999, &[]), &mut guest)
            .unwrap_err();
        assert_eq!(err, Fault::Drop(String::from("Bad game system trap: 999")));
        #[allow(clippy::drop_non_drop)]
        drop(bridge);
        assert_eq!(
            host.log,
            vec![
                "print:hello",
                "register:sv_test=42",
                "drop:2:hello",
                "resume",
            ]
        );
        assert_eq!(host.botlib, vec![500]);
    }

    #[test]
    fn game_bridge_locate_and_link_use_guest_world() {
        let mut host = RecordingHost::default();
        let mut located = None;
        let mut files = GuestFiles::default();
        let mut cvars = CvarCopies::default();
        let mut guest = GuestBytes::new(1 << 16);
        let mut bridge = GameBridge {
            host: &mut host,
            located: &mut located,
            files: &mut files,
            cvars: &mut cvars,
            pending: None,
        };
        // Entities at 4096, stride 512, count 4; players at
        // 8192, stride 512.
        bridge
            .dispatch(&Trap::new(15, &[4096, 4, 512, 8192, 512]), &mut guest)
            .unwrap();
        bridge
            .dispatch(&Trap::new(30, &[4096 + 2 * 512]), &mut guest)
            .unwrap();
        #[allow(clippy::drop_non_drop)]
        drop(bridge);
        assert_eq!(host.log, vec!["link:2"]);
    }

    #[test]
    fn guest_files_cursor_semantics() {
        let mut files = GuestFiles::default();
        let mut guest = guest_with(&[(100, "data")]);
        let (handle, length) = files.open(String::from("x.txt"), 0, |_| Some(b"abcdef".to_vec()));
        assert_eq!(length, 6);
        files.read(&mut guest, 500, 3, handle);
        assert_eq!(&guest.data()[500..503], b"abc");
        assert_eq!(files.seek(handle, 0, 2), 0);
        files.read(&mut guest, 500, 2, handle);
        assert_eq!(&guest.data()[500..502], b"ab");
        assert!(
            files.close(handle).is_none(),
            "read handle writes nothing back"
        );
        let (handle, _) = files.open(String::from("y.txt"), 1, |_| None);
        files.write(&guest, 100, 4, handle);
        assert_eq!(
            files.close(handle),
            Some((String::from("y.txt"), b"data".to_vec()))
        );
    }
}
