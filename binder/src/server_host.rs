//! The server host C ABI (M3.11 scaffold): `runtime::ServerHost`
//! behind the nine host entries, and the `Engine` implementation
//! over the C services. Design: `docs/architecture.md`, Server
//! host; sequence and crossing tables in the M3.11 scaffold
//! progress entry. This module is signatures only: every body is
//! `todo!()` naming the M3.11 fill, nothing here is exported yet
//! (the fill adds `#[unsafe(no_mangle)] extern "C"` (Rust ABI until then, as the M2.3 scaffold kept it: gen-rewrite-stats fails on any extern-C idt3_rs_* without a seams entry), the stats guard, and the
//! `seams.toml` entry per symbol in the same commit, plan §2.6 S6),
//! and the product still runs the C server. The flag
//! (`IDT3_RUST_SERVER`, default off) swaps call sites and source
//! lists in the fill; both servers link behind it (plan D6), so
//! this module is always compiled and never feature-gated.
//!
//! Ownership, settled here so the fill is mechanical:
//!
//! - The host lives inside the binder console `Engine`
//!   (`binder/src/console.rs`): `Engine { console, host:
//!   Option<Box<Host>>, .. }`. There is one `runtime::Console`:
//!   at `idt3_rs_sv_host_init` the host takes the console Engine's
//!   console (move, not copy), and every console binder entry
//!   afterwards reaches it through an `Engine::console()` accessor
//!   that answers the host's console when the host exists. The
//!   cvar-record mirror (`Engine::settle`) runs after every host
//!   entry exactly as after every console entry, so `cvar_t`
//!   records C holds stay current when the host writes cvars.
//!   Operator commands register on that shared console as
//!   `Handler::Operator`; `idt3_rs_cmd_execute`'s `Operator` arm
//!   runs them on the host (until the fill it answers unclaimed,
//!   which is unreachable while nothing registers the names).
//! - The C shim is `engine/code/server/sv_rust.c` (fill). It
//!   defines the `SV_*` names callers already use under
//!   `IDT3_RUST_SERVER` (binder rule 8: callers untouched), the
//!   `idt3_c_sv_*` service definitions, the per-seat `netchan_t`
//!   array, and the request/resume loop: perform the request with
//!   no Rust frame live, call `idt3_rs_sv_host_resume`, repeat
//!   until `STEP_DONE`; `RaiseDrop`/`RaiseFatal` become
//!   `Com_Error` only after the entry returned. It obtains the
//!   console pointer from a C-internal accessor in
//!   `console_rust.c` (not a seam).
//! - Facts: the shim supplies only what Rust cannot know
//!   (address spelling/classification, authorize and master
//!   resolution with its cache, real time, the checksum rand
//!   draws, dedicated/standalone/cl-running). Everything else the
//!   binder reads from the shared console and the host's spawn
//!   state through runtime entry wrappers the fill adds
//!   (`packet_entry`/`frame_entry` building `PacketFacts`/
//!   `FrameFacts` and the `SnapshotWorld` internally, as the
//!   final-message path already builds its world; the dry-run
//!   `frame`/`packet_event` shapes keep taking facts and world).
//! - The collision `Space` is cloned from the binder collision
//!   `World` (via `CM_RustWorld`) into the host at the
//!   `CmLoadMap` resume; internal Rust, not a seam.
#![allow(dead_code)]

use alloc::vec::Vec;
use core::ffi::{c_char, c_void};

use runtime::ServerHost;
use runtime::server_host::{
    Address, BotTrapAnswer, BotWorld, BspTrace, Engine, FileHandle, FsSeek, FsWriteMode,
    GuestAccess, HarnessTick, PakChecksums, QvmGame, Trap,
};
use server::Peer;

use crate::console::Engine as ConsoleEngine;
use crate::lobby::CPeer;

// ---------------------------------------------------------------------
// Answer shape: every entry fills one of these. Texts and console
// lines live in Host storage, valid until the next entry call; the
// shim copies what it must keep (the request text) before resuming.

/// `Step::Done`.
pub const STEP_DONE: i32 = 0;
/// `Step::Request`; `CAnswer::request` names it.
pub const STEP_REQUEST: i32 = 1;
/// The entry answered a plain value in `CAnswer::value`
/// (`frame_msec`, `send_queued`, `game_command` claimed).
pub const STEP_VALUE: i32 = 2;

/// `EngineRequest` codes, in declaration order. The shim's switch
/// is exhaustive over these; a code it does not know is a shim bug
/// and raises `ERR_FATAL` shim-side.
pub mod request {
    pub const CLIENT_MAP_LOADING: i32 = 0;
    pub const CLIENT_SHUTDOWN_ALL: i32 = 1;
    pub const FS_RESTART: i32 = 2;
    pub const CM_LOAD_MAP: i32 = 3;
    pub const HUNK_CLEAR: i32 = 4;
    pub const HUNK_SET_MARK: i32 = 5;
    pub const OBSERVER_SETUP: i32 = 6;
    pub const JOIN_MULTICAST: i32 = 7;
    pub const LEAVE_MULTICAST: i32 = 8;
    pub const MASTER_SHUTDOWN: i32 = 9;
    pub const CLIENT_DISCONNECT: i32 = 10;
    pub const RUN_COMMAND: i32 = 11;
    pub const SHUTDOWN: i32 = 12;
    pub const SPAWN: i32 = 13;
    pub const MAP_RESTART: i32 = 14;
    pub const RAISE_DROP: i32 = 15;
    pub const RAISE_FATAL: i32 = 16;
}

/// `Redirect` codes for `RUN_COMMAND`.
pub mod redirect {
    pub const NONE: i32 = 0;
    pub const CLIENT: i32 = 1;
    pub const PACKET: i32 = 2;
}

/// One console line as spans into the answer arena: `text` is
/// NUL-terminated at `arena[start..end]`, lobby style.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CLine {
    pub developer: i32,
    pub start: i32,
    pub end: i32,
}

/// What one host entry settled. `text` carries the request's map,
/// command, final message, or raise message (NUL-terminated,
/// Host-owned, until the next entry); `number` carries
/// `checksum_feed`, the restart delay, or the spawn order/kind
/// packed as `order | kind << 8` (fill pins the packing against
/// `server::MapOrder` and `SpawnKind`).
#[repr(C)]
pub struct CAnswer {
    pub step: i32,
    pub request: i32,
    pub value: i32,
    pub number: i32,
    pub redirect: i32,
    pub redirect_seat: i32,
    pub redirect_peer: CPeer,
    pub text: *const c_char,
    pub arena: *const u8,
    pub lines: *const CLine,
    pub line_count: i32,
}

// ---------------------------------------------------------------------
// Facts the shim supplies. Everything not here is read by the
// binder from the shared console or the host's spawn state.

/// `LifecycleFacts` minus trig/atan2, which the binder supplies
/// from the platform math imports (musl in the product).
#[repr(C)]
pub struct CLifecycleFacts {
    pub dedicated: i32,
    pub running: i32,
    pub max_clients: i32,
    pub max_clients_modified: i32,
    pub frame_time: i32,
    pub milliseconds: i32,
    pub checksum_rand: [u32; 2],
    pub pure: i32,
    pub bot_enable: i32,
    pub killserver: i32,
    pub error_entered: i32,
    pub real_time: i32,
    pub real_time_fields: [i32; 9],
}

/// The authorize state for one packet or ban command: resolution
/// and its cache stay shim-side (`svs.authorizeAddress` shape),
/// as the M3.9b ruling settled. `state`: 0 absent/standalone,
/// 1 cached, 2 resolved for this call, 3 resolve failed, 4 bad.
#[repr(C)]
pub struct CAuthorizeState {
    pub state: i32,
    pub standalone: i32,
    pub server: CPeer,
    pub game: *const c_char,
    pub strict: *const c_char,
}

/// External facts for one datagram. `from_text` is
/// `NET_AdrToString(from)`; `from_lan`/`from_local` are
/// `Sys_IsLANAddress`/`NET_IsLocalAddress`; `purity_game` is
/// `FS_FileIsInPAK` for `vm/cgame.qvm` and `vm/ui.qvm`
/// (`purity_present` 0 when either is not in a pak).
#[repr(C)]
pub struct CPacketExternal {
    pub clock: i32,
    pub from_text: *const c_char,
    pub from_lan: i32,
    pub from_local: i32,
    pub single_player: i32,
    pub protocol: i32,
    pub legacy_protocol: i32,
    pub authorize: CAuthorizeState,
    pub purity_present: i32,
    pub purity_game: [i32; 2],
    pub game_dir: *const c_char,
    pub game_paks: i32,
    pub mission_dir: *const c_char,
    pub mission_paks: i32,
}

/// External facts for one frame: resolved masters in `sv_master`
/// order (resolution and cache shim-side, as heartbeat's caller
/// always owned them), the heartbeat text the caller chose, and
/// the info strings when their modified flags are set (null when
/// unchanged; the binder clears the flags through the console
/// after the frame, as C clears `cvar_modifiedFlags`).
#[repr(C)]
pub struct CFrameExternal {
    pub dedicated: i32,
    pub cl_paused: i32,
    pub heartbeat_public: i32,
    pub masters: [CPeer; 5],
    pub master_count: i32,
    pub heartbeat_message: *const c_char,
    pub serverinfo: *const c_char,
    pub systeminfo: *const c_char,
}

/// External facts for one operator command: `same_frame` is
/// `com_frameTime == sv.serverId`, `changed` is the maxclients/
/// gametype modified pair; scores and spelled addresses the
/// binder reads from the guest and the seats (spelling through
/// `idt3_c_sv_classify`).
#[repr(C)]
pub struct COperatorExternal {
    pub same_frame: i32,
    pub changed: i32,
    pub authorize: CAuthorizeState,
}

/// What the shim reports back after performing a request, or
/// the re-entry a `Spawn`/`Shutdown`/`MapRestart` request asked
/// for (one resume entry, so the host-entry count stays nine).
/// `kind`: 0 completed, 1 map loaded (`checksum` and
/// `entity_string` set), 2 failed (`text` is the reason),
/// 3 spawn (`text` map, `number` packed order/kind, `facts`),
/// 4 map restart (`number` delay, `facts`), 5 shutdown
/// (`text` final message, `facts`).
#[repr(C)]
pub struct CResume {
    pub kind: i32,
    pub checksum: i32,
    pub number: i32,
    pub entity_string: *const c_char,
    pub text: *const c_char,
    pub facts: *const CLifecycleFacts,
}

// ---------------------------------------------------------------------
// The host and its engine.

/// Binder-side host state: the composition root plus the answer
/// storage and the per-seat classification cache. Held by the
/// console `Engine` from `idt3_rs_sv_host_init` on.
pub struct Host {
    host: ServerHost<CEngine, QvmGame>,
    arena: Vec<u8>,
    lines: Vec<CLine>,
    text: Vec<u8>,
}

/// The `Engine` over the C services. Stateless: the per-seat
/// `netchan_t` array, the authorize/master caches, and the
/// harness ledger all live shim-side; every method is one
/// `idt3_c_sv_*` / `idt3_c_bot_*` call under its cannot-raise
/// precondition (architecture.md, Engine services; the shim
/// asserts preconditions in debug builds).
pub struct CEngine;

unsafe extern "C" {
    fn idt3_c_sv_milliseconds() -> i32;
    fn idt3_c_sv_send_packet(peer: *const CPeer, packet: *const u8, length: i32);
    fn idt3_c_sv_netchan_setup(
        seat: i32,
        peer: *const CPeer,
        qport: i32,
        challenge: i32,
        compat: i32,
    );
    fn idt3_c_sv_netchan_transmit(seat: i32, message: *const u8, length: i32);
    fn idt3_c_sv_netchan_transmit_next_fragment(seat: i32, size: *mut i32) -> i32;
    fn idt3_c_sv_netchan_process(
        seat: i32,
        packet: *const u8,
        length: i32,
        message: *mut u8,
        capacity: i32,
    ) -> i32;
    fn idt3_c_sv_fs_open_read(name: *const c_char, length: *mut i32) -> u32;
    fn idt3_c_sv_fs_read(file: u32, buffer: *mut u8, length: i32) -> i32;
    fn idt3_c_sv_fs_write(file: u32, bytes: *const u8, length: i32) -> i32;
    fn idt3_c_sv_fs_open_write(name: *const c_char, mode: i32) -> u32;
    fn idt3_c_sv_fs_seek(file: u32, offset: i32, origin: i32) -> i32;
    fn idt3_c_sv_fs_file_list(
        path: *const c_char,
        extension: *const c_char,
        arena: *mut u8,
        capacity: i32,
    ) -> i32;
    fn idt3_c_sv_fs_close(file: u32);
    fn idt3_c_sv_fs_checksums(which: i32) -> *const c_char;
    fn idt3_c_sv_classify(peer: *const CPeer, text: *mut c_char, capacity: i32) -> i32;
    fn idt3_c_bot_trap(
        world: *mut c_void,
        args: *const i32,
        guest: *mut u8,
        mask: u32,
    ) -> *const CBotAnswer;
    fn idt3_c_bot_setup(world: *mut c_void) -> *const CBotAnswer;
    fn idt3_c_bot_shutdown(world: *mut c_void) -> *const CBotAnswer;
    fn idt3_c_bot_load_map(world: *mut c_void, name: *const c_char) -> *const CBotAnswer;
    fn idt3_c_bot_spoil_goal(handle: i32);
    fn idt3_c_bot_debug_polygon_create(color: i32, points: *const f32, count: i32) -> i32;
    fn idt3_c_bot_debug_polygon_delete(id: i32);
    fn idt3_c_sv_harness_game_trap(args: *const i32, ret: i32, guest: *const u8, mask: u32) -> i32;
    fn idt3_c_sv_harness_usercmd(seat: i32, cmd: *mut CUserCmd);
    fn idt3_c_sv_harness_entity_fault(bots: *const i32, count: i32) -> i32;
    fn idt3_c_sv_harness_tick(tick: *const CHarnessTick);
    safe fn sin(x: f64) -> f64;
    safe fn cos(x: f64) -> f64;
    safe fn atan2(y: f64, x: f64) -> f64;
}

/// `idt3_bot_answer_t` in `sv_bot_rust.c`: adapter-static storage,
/// valid until the next adapter call; the binder copies out.
/// Layout asserted on both sides in the fill.
#[repr(C)]
pub struct CBotAnswer {
    pub value: i32,
    pub has_exit: i32,
    pub exit_text: [u8; 2064],
    pub command_count: i32,
    pub commands: [CBotCommand; 64],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CBotCommand {
    pub client: i32,
    pub command: [u8; 1024],
}

/// `usercmd_t` as the harness observer mutates it in place.
/// Layout mirrors `abi::UserCmd`; asserted in the fill.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CUserCmd {
    pub server_time: i32,
    pub angles: [i32; 3],
    pub buttons: i32,
    pub weapon: u8,
    pub forward_move: i8,
    pub right_move: i8,
    pub up_move: i8,
}

/// One ledger tick for `idt3_c_sv_harness_tick`: hashes and rows
/// the host computed, in `HarnessTick` order. Row layouts mirror
/// `HarnessPlayer`/`HarnessEntity` field for field (fill asserts
/// sizes; the C side is `sv_harness.c` under the flag).
#[repr(C)]
pub struct CHarnessTick {
    pub time: i32,
    pub players_hash: u64,
    pub entities_hash: u64,
    pub game_memory_hash: u64,
    pub players: *const CHarnessPlayer,
    pub player_count: i32,
    pub entities: *const CHarnessEntity,
    pub entity_count: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CHarnessPlayer {
    pub seat: i32,
    pub bot: i32,
    pub state: i32,
    pub ping: i32,
    pub origin: [f32; 3],
    pub velocity: [f32; 3],
    pub angles: [f32; 3],
    pub pm_type: i32,
    pub pm_flags: i32,
    pub ground_entity: i32,
    pub weapon: i32,
    pub weapon_state: i32,
    pub e_flags: i32,
    pub stats: [i32; 16],
    pub persistant: [i32; 16],
    pub ammo: [i32; 16],
    pub powerups: [i32; 16],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CHarnessEntity {
    pub id: i32,
    pub e_type: i32,
    pub e_flags: i32,
    pub origin: [f32; 3],
    pub tr_type: i32,
    pub tr_time: i32,
    pub tr_base: [f32; 3],
    pub tr_delta: [f32; 3],
    pub other_entity: i32,
    pub model_index: i32,
    pub event: i32,
    pub weapon: i32,
    pub powerups: i32,
    pub sv_flags: i32,
    pub contents: i32,
    pub owner: i32,
}

impl Engine for CEngine {
    fn milliseconds(&mut self) -> i32 {
        todo!("M3.11 fill: idt3_c_sv_milliseconds")
    }
    fn send_packet(&mut self, _to: &Address, _packet: &[u8]) {
        todo!("M3.11 fill: idt3_c_sv_send_packet")
    }
    fn netchan_setup(
        &mut self,
        _seat: usize,
        _peer: &Peer,
        _qport: i32,
        _challenge: i32,
        _compat: bool,
    ) {
        todo!("M3.11 fill: idt3_c_sv_netchan_setup")
    }
    fn netchan_transmit(&mut self, _seat: usize, _message: &[u8]) {
        todo!("M3.11 fill: idt3_c_sv_netchan_transmit")
    }
    fn netchan_transmit_next_fragment(&mut self, _seat: usize) -> (bool, usize) {
        todo!("M3.11 fill: idt3_c_sv_netchan_transmit_next_fragment")
    }
    fn netchan_process(&mut self, _seat: usize, _packet: &[u8], _message: &mut Vec<u8>) -> bool {
        todo!("M3.11 fill: idt3_c_sv_netchan_process")
    }
    fn fs_open_read(&mut self, _name: &[u8]) -> Option<(FileHandle, usize)> {
        todo!("M3.11 fill: idt3_c_sv_fs_open_read (uniqueFILE always)")
    }
    fn fs_read(&mut self, _file: FileHandle, _buffer: &mut [u8]) -> usize {
        todo!("M3.11 fill: idt3_c_sv_fs_read")
    }
    fn fs_write(&mut self, _file: FileHandle, _bytes: &[u8]) -> usize {
        todo!("M3.11 fill: idt3_c_sv_fs_write")
    }
    fn fs_open_write(&mut self, _name: &[u8], _mode: FsWriteMode) -> Option<FileHandle> {
        todo!("M3.11 fill: idt3_c_sv_fs_open_write")
    }
    fn fs_seek(&mut self, _file: FileHandle, _offset: i32, _origin: FsSeek) -> i32 {
        todo!("M3.11 fill: idt3_c_sv_fs_seek")
    }
    fn fs_file_list(&mut self, _path: &[u8], _extension: &[u8]) -> Vec<Vec<u8>> {
        todo!("M3.11 fill: idt3_c_sv_fs_file_list")
    }
    fn fs_close(&mut self, _file: FileHandle) {
        todo!("M3.11 fill: idt3_c_sv_fs_close")
    }
    fn fs_checksums(&mut self) -> PakChecksums {
        todo!("M3.11 fill: idt3_c_sv_fs_checksums x4")
    }
    fn bot_trap(&mut self, _world: &mut dyn BotWorld, _trap: &Trap) -> BotTrapAnswer {
        todo!("M3.11 fill: idt3_c_bot_trap, copy answer out")
    }
    fn bot_setup(&mut self, _world: &mut dyn BotWorld) -> BotTrapAnswer {
        todo!("M3.11 fill: idt3_c_bot_setup")
    }
    fn bot_shutdown(&mut self, _world: &mut dyn BotWorld) -> BotTrapAnswer {
        todo!("M3.11 fill: idt3_c_bot_shutdown")
    }
    fn bot_load_map(&mut self, _world: &mut dyn BotWorld, _name: &[u8]) -> BotTrapAnswer {
        todo!("M3.11 fill: idt3_c_bot_load_map")
    }
    fn harness_game_trap(
        &mut self,
        _trap: &Trap,
        _ret: i32,
        _guest: &dyn GuestAccess,
    ) -> Option<i32> {
        todo!("M3.11 fill: idt3_c_sv_harness_game_trap")
    }
    fn bot_spoil_goal(&mut self, _handle: i32) {
        todo!("M3.11 fill: idt3_c_bot_spoil_goal")
    }
    fn harness_usercmd(&mut self, _seat: usize, _cmd: &mut server::UserCmd) {
        todo!("M3.11 fill: idt3_c_sv_harness_usercmd")
    }
    fn harness_entity_fault(&mut self, _bots_in_play: &[usize]) -> Option<usize> {
        todo!("M3.11 fill: idt3_c_sv_harness_entity_fault")
    }
    fn harness_tick(&mut self, _tick: &HarnessTick) {
        todo!("M3.11 fill: idt3_c_sv_harness_tick")
    }
    fn bot_debug_polygon_create(&mut self, _color: i32, _points: &[[f32; 3]]) -> i32 {
        todo!("M3.11 fill: idt3_c_bot_debug_polygon_create")
    }
    fn bot_debug_polygon_delete(&mut self, _id: i32) {
        todo!("M3.11 fill: idt3_c_bot_debug_polygon_delete")
    }
}

// ---------------------------------------------------------------------
// Botlib world callbacks (C to Rust). `world` is the opaque
// `&mut dyn BotWorld` fat pointer the binder passed into the
// adapter call, boxed for the call's span (bot-dry-run shape);
// valid only during that call. Trace layout is
// `idt3_bot_trace_t` in `sv_bot_rust.c`, asserted both sides.

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CBotTrace {
    pub all_solid: i32,
    pub start_solid: i32,
    pub fraction: f32,
    pub end_pos: [f32; 3],
    pub plane_dist: f32,
    pub plane_normal: [f32; 3],
    pub plane_sign_bits: u8,
    pub plane_type: u8,
    pub surface_flags: i32,
    pub entity: i32,
}

impl From<BspTrace> for CBotTrace {
    fn from(_trace: BspTrace) -> Self {
        todo!("M3.11 fill: BspTrace to idt3_bot_trace_t")
    }
}

/// # Safety
/// `world` is the binder's boxed view for this adapter call;
/// pointers are readable vec3s; `out` is writable.
pub unsafe fn idt3_rs_sv_bot_trace(
    _world: *mut c_void,
    _start: *const f32,
    _mins: *const f32,
    _maxs: *const f32,
    _end: *const f32,
    _passent: i32,
    _contentmask: i32,
    _out: *mut CBotTrace,
) {
    todo!("M3.11 fill: BotWorld::trace (null mins/maxs guard, M3.8)")
}

/// # Safety
/// As `idt3_rs_sv_bot_trace`.
pub unsafe fn idt3_rs_sv_bot_entity_trace(
    _world: *mut c_void,
    _start: *const f32,
    _mins: *const f32,
    _maxs: *const f32,
    _end: *const f32,
    _entnum: i32,
    _contentmask: i32,
    _out: *mut CBotTrace,
) {
    todo!("M3.11 fill: BotWorld::entity_trace")
}

/// # Safety
/// As `idt3_rs_sv_bot_trace`.
pub unsafe fn idt3_rs_sv_bot_point_contents(_world: *mut c_void, _point: *const f32) -> i32 {
    todo!("M3.11 fill: BotWorld::point_contents")
}

/// # Safety
/// As `idt3_rs_sv_bot_trace`.
pub unsafe fn idt3_rs_sv_bot_in_pvs(_world: *mut c_void, _p1: *const f32, _p2: *const f32) -> i32 {
    todo!("M3.11 fill: BotWorld::in_pvs")
}

/// # Safety
/// `buffer` is writable for `size` bytes.
pub unsafe fn idt3_rs_sv_bot_bsp_entity_data(
    _world: *mut c_void,
    _buffer: *mut c_char,
    _size: i32,
) -> i32 {
    todo!("M3.11 fill: BotWorld::bsp_entity_data, copy out")
}

/// # Safety
/// As `idt3_rs_sv_bot_trace`; outputs are writable vec3s.
pub unsafe fn idt3_rs_sv_bot_model_bounds(
    _world: *mut c_void,
    _modelnum: i32,
    _angles: *const f32,
    _mins: *mut f32,
    _maxs: *mut f32,
    _origin: *mut f32,
) {
    todo!("M3.11 fill: BotWorld::model_bounds")
}

// ---------------------------------------------------------------------
// Host entries (C to Rust). Each takes the console Engine, fills
// `out`, and returns `out.step`. The shim loops on requests and
// raises after return; console lines print shim-side in order
// before the request is performed, as C printed them inline.
// Fill adds no_mangle, the stats guard, and the seams entry.

/// `SV_Init`: creates the host inside the console Engine (taking
/// its console), registers operator commands, registers cvars.
/// The shim calls `idt3_c_bot_init` after this returns, in C's
/// order (bot cvars first, sv_init.c:824-828), then performs the
/// `rehashbans` request.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`; `facts`/`out` valid.
pub unsafe fn idt3_rs_sv_host_init(
    _e: *mut ConsoleEngine,
    _facts: *const CLifecycleFacts,
    _out: *mut CAnswer,
) -> i32 {
    todo!("M3.11 fill: ServerHost::init")
}

/// `SV_Shutdown(finalmsg)`.
///
/// # Safety
/// As `idt3_rs_sv_host_init`; `message` is a C string.
pub unsafe fn idt3_rs_sv_host_shutdown(
    _e: *mut ConsoleEngine,
    _message: *const c_char,
    _facts: *const CLifecycleFacts,
    _out: *mut CAnswer,
) -> i32 {
    todo!("M3.11 fill: ServerHost::shutdown")
}

/// `SV_Frame(msec)`.
///
/// # Safety
/// As `idt3_rs_sv_host_init`.
pub unsafe fn idt3_rs_sv_host_frame(
    _e: *mut ConsoleEngine,
    _msec: i32,
    _external: *const CFrameExternal,
    _out: *mut CAnswer,
) -> i32 {
    todo!("M3.11 fill: frame_entry")
}

/// `SV_FrameMsec`; answer is `STEP_VALUE`.
///
/// # Safety
/// As `idt3_rs_sv_host_init`.
pub unsafe fn idt3_rs_sv_host_frame_msec(_e: *mut ConsoleEngine, _out: *mut CAnswer) -> i32 {
    todo!("M3.11 fill: ServerHost::frame_msec from console sv_fps")
}

/// `SV_PacketEvent(from, msg)`: `packet` is the datagram bytes
/// (`msg->data[..cursize]`); the draw is `idt3_c_ref_rand`, the
/// existing seam.
///
/// # Safety
/// As `idt3_rs_sv_host_init`; `packet` readable for `length`.
pub unsafe fn idt3_rs_sv_host_packet_event(
    _e: *mut ConsoleEngine,
    _from: *const CPeer,
    _packet: *const u8,
    _length: i32,
    _external: *const CPacketExternal,
    _out: *mut CAnswer,
) -> i32 {
    todo!("M3.11 fill: packet_entry")
}

/// `SV_SendQueuedPackets`; answer is `STEP_VALUE` (timeVal) or a
/// raise request when a transmit faults (the plain return could
/// not carry it, M3.6 flag; the answer shape can).
///
/// # Safety
/// As `idt3_rs_sv_host_init`.
pub unsafe fn idt3_rs_sv_host_send_queued(_e: *mut ConsoleEngine, _out: *mut CAnswer) -> i32 {
    todo!("M3.11 fill: ServerHost::send_queued, facts from console/spawn")
}

/// `SV_GameCommand`: the line is the console's current tokens;
/// answer is `STEP_VALUE` (claimed) or a raise request.
///
/// # Safety
/// As `idt3_rs_sv_host_init`.
pub unsafe fn idt3_rs_sv_host_game_command(_e: *mut ConsoleEngine, _out: *mut CAnswer) -> i32 {
    todo!("M3.11 fill: ServerHost::game_command over console tokens")
}

/// `SV_ShutdownGameProgs`.
///
/// # Safety
/// As `idt3_rs_sv_host_init`.
pub unsafe fn idt3_rs_sv_host_shutdown_game_progs(
    _e: *mut ConsoleEngine,
    _out: *mut CAnswer,
) -> i32 {
    todo!("M3.11 fill: ServerHost::shutdown_game_progs")
}

/// Continue the pending sequence after the shim performed a
/// request. `Spawn`/`Shutdown`/`MapRestart` requests come back
/// through this same entry as re-entries (kinds 3-5), after the
/// entry that asked for them unwound.
///
/// # Safety
/// As `idt3_rs_sv_host_init`.
pub unsafe fn idt3_rs_sv_host_resume(
    _e: *mut ConsoleEngine,
    _result: *const CResume,
    _out: *mut CAnswer,
) -> i32 {
    todo!("M3.11 fill: ServerHost::resume; CmLoadMap clones Space in")
}

/// Operator command `op` from `idt3_rs_cmd_execute`'s Operator
/// arm; not a seam (binder-internal, the console entry is).
/// Fill wires it; until then the arm answers unclaimed.
pub(crate) fn operator(
    _e: &mut ConsoleEngine,
    _op: usize,
    _external: &COperatorExternal,
) -> CAnswer {
    todo!("M3.11 fill: ServerHost::operator_command/operator_orders")
}
