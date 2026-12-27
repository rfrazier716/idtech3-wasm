//! The server host C ABI (M3.11): `runtime::ServerHost`
//! behind the nine host entries, and the `Engine`
//! implementation over the C services. Design:
//! `docs/architecture.md`, Server host; sequence and
//! crossing tables in the M3.11 scaffold progress entry.
//! The C server is retired (M3.13); this module is always
//! compiled and never feature-gated, and the service
//! definitions in `sv_rust.c` resolve its imports.
//!
//! Ownership: the host lives inside the binder console
//! `Engine` (`binder/src/console.rs`). There is one
//! `runtime::Console`: at `idt3_rs_sv_host_init` the host
//! takes the console Engine's console (move, not copy),
//! and every console binder entry afterwards reaches it
//! through the `Engine::console()` accessor. The
//! cvar-record mirror (`Engine::settle`) runs after every
//! host entry exactly as after every console entry.
//! Operator commands register on that shared console as
//! `Handler::Operator`; `idt3_rs_cmd_execute` answers 4
//! for one and the shim re-enters through
//! `idt3_rs_sv_host_resume` kind 6 with the operator
//! externals (M3.11 fill amendment: the scaffold's
//! `operator()` had no channel for the answer or the
//! externals through `cmd_execute`'s signature).
//!
//! The C shim is `engine/code/server/sv_rust.c`. It
//! defines the `SV_*` names callers already use
//! (binder rule 8: callers untouched),
//! the `idt3_c_sv_*` service definitions, the per-seat
//! `netchan_t` array, and the request/resume loop:
//! perform the request with no Rust frame live, call
//! `idt3_rs_sv_host_resume`, repeat until `STEP_DONE`;
//! raises become `Com_Error` only after the entry
//! returned. It obtains the console pointer from a
//! C-internal accessor in `console_rust.c` (not a seam).
//!
//! Facts: the shim supplies only what Rust cannot know
//! (address spelling/classification, authorize and master
//! resolution with its cache, real time, the checksum
//! rand draws, dedicated/standalone/cl-running).
//! Everything else the binder reads from the shared
//! console and the host's spawn state through the runtime
//! entry wrappers (`packet_entry`/`frame_entry` building
//! the facts and the snapshot world internally).
//!
//! The collision `Space` is loaded by the binder from the
//! map BSP bytes at the `CmLoadMap` resume (M3.11 fill
//! amendment: `Space` is not `Clone`, so the scaffold's
//! clone-from-`CM_RustWorld` shape would have cascaded
//! derives through the collision crate; parsing the same
//! bytes the shim's `CM_LoadMap` just loaded yields the
//! same world deterministically).
#![allow(dead_code)]

use alloc::boxed::Box;
#[cfg(feature = "rust-botlib")]
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_void};

use runtime::ServerHost;
use runtime::server_host::{
    Address, AddressKind, AuthorizeAddress, AuthorizeExternal, BotTrapAnswer, BotWorld, BspTrace,
    Engine, EngineRequest, FileHandle, FrameExternal, FsSeek, FsWriteMode, GameCall, GuestAccess,
    HarnessTick, LifecycleFacts, OperatorExternal, PacketExternal, PakChecksums, QvmGame, Redirect,
    ResumeResult, SpawnKind, Step, Trap,
};
use server::Peer;

use crate::console::Engine as ConsoleEngine;

/// An address as C hands it over (`idt3_sv_peer_t` in `server.h`).
/// Moved here from `binder/src/lobby.rs` at M3.13: the host entries
/// are its only remaining user.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct CPeer {
    pub(crate) kind: i32,
    pub(crate) address: [u8; 16],
    pub(crate) port: i32,
    pub(crate) scope: u32,
}

impl CPeer {
    pub(crate) fn from_parts(kind: i32, bytes: [u8; 16], port: i32, scope: u32) -> Self {
        CPeer {
            kind,
            address: bytes,
            port,
            scope,
        }
    }

    pub(crate) fn peer(&self) -> Peer {
        Peer {
            kind: u8::try_from(self.kind).unwrap_or(0),
            address: self.address,
            port: self.port as u16,
            scope: self.scope,
        }
    }

    pub(crate) fn of(peer: &Peer) -> Self {
        CPeer {
            kind: i32::from(peer.kind),
            address: peer.address,
            port: i32::from(peer.port),
            scope: peer.scope,
        }
    }
}

/// `NET_ADDRSTRMAXLEN`.
const ADDRESS_TEXT: usize = 48;

/// `idt3_sv_spelled_t`: an address C read and spells. `family`:
/// 0 other, 1 loopback, 2 IPv4, 3 IPv6.
#[repr(C)]
struct CSpelled {
    family: i32,
    bytes: [u8; 16],
    /// `NET_AdrToString`, NUL-terminated.
    text: [u8; ADDRESS_TEXT],
}

unsafe extern "C" {
    /// `NET_StringToAdr(text, &adr, NA_UNSPEC)` then
    /// `NET_AdrToString(adr)` (defined in `sv_rust.c`). Returns 0
    /// when the text does not read. A rust-to-c seam,
    /// `removed_by = "7.2 Client host and network channel"`;
    /// cannot raise (`Sys_StringToSockaddr` only prints).
    fn idt3_c_sv_spell(text: *const c_char, out: *mut CSpelled) -> i32;
}

/// The address an `idt3_sv_spelled_t` holds.
fn address_of(c: &CSpelled) -> server::Address {
    let family = match c.family {
        1 => server::Family::Loopback,
        2 => server::Family::V4,
        3 => server::Family::V6,
        _ => server::Family::Other,
    };
    server::Address {
        family,
        bytes: c.bytes,
    }
}

/// The NUL-terminated text of a fixed buffer.
fn spelling(buffer: &[u8; ADDRESS_TEXT]) -> &[u8] {
    let end = buffer.iter().position(|&b| b == 0).unwrap_or(ADDRESS_TEXT);
    &buffer[..end]
}

/// The resolver the ban commands are given, over
/// [`idt3_c_sv_spell`]. Moved here from `binder/src/lobby.rs`
/// at M3.13 with the seam declaration.
fn spell_address(text: &[u8]) -> Option<server::lobby::Spelled> {
    let mut c_text = Vec::with_capacity(text.len() + 1);
    c_text.extend_from_slice(text);
    c_text.push(0);
    let mut spelled = CSpelled {
        family: 0,
        bytes: [0; 16],
        text: [0; ADDRESS_TEXT],
    };
    let read = unsafe { idt3_c_sv_spell(c_text.as_ptr().cast(), &mut spelled) };
    (read != 0).then(|| server::lobby::Spelled {
        address: address_of(&spelled),
        text: spelling(&spelled.text).to_vec(),
    })
}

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
    // 1 was the deleted client-seat redirect; packet keeps its code.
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
/// packed as `kind | order_bits << 8 | gametype << 16`, where
/// order_bits are single_player=1, cheats=2, kick_bots=4,
/// gametype_present=8 and kind is 0 ordered, 1 respawn.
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

impl Default for CAnswer {
    fn default() -> Self {
        CAnswer {
            step: STEP_DONE,
            request: -1,
            value: 0,
            number: 0,
            redirect: redirect::NONE,
            redirect_seat: -1,
            redirect_peer: CPeer::default(),
            text: core::ptr::null(),
            arena: core::ptr::null(),
            lines: core::ptr::null(),
            line_count: 0,
        }
    }
}

// ---------------------------------------------------------------------
// Facts the shim supplies. Everything not here is read by the
// binder from the shared console or the host's spawn state.

/// `LifecycleFacts` minus trig/atan2, which the binder supplies
/// from the platform math imports (musl in the product).
#[repr(C)]
pub struct CLifecycleFacts {
    pub dedicated: i32,
    pub standalone: i32,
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
    pub harness_seed: i32,
}

/// The authorize state for one packet or ban command: resolution
/// and its cache stay shim-side (`svs.authorizeAddress` shape),
/// as the M3.9b ruling settled. `state`: 0 absent/standalone,
/// 1 cached, 2 resolved for this call, 3 resolve failed, 4 bad.
/// For a packet, states 1 and 2 both mean the server peer is
/// resolved (the packet path prints no resolution lines); for a
/// ban command they map to `AuthorizeAddress` exactly.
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
/// (`purity_present` 0 when either is not in a pak). The
/// browser/protocol/single-player fields are read from the
/// shared console by the wrapper (M3.11 fill: they are cvar
/// reads, and the console is shared); the shim still fills
/// them so the shape stays the scaffold's.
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
    pub dedicated: i32,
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
    pub master_names: [*const c_char; 5],
    pub master_count: i32,
    pub heartbeat_message: *const c_char,
    pub serverinfo: *const c_char,
    pub systeminfo: *const c_char,
    /// `vm_perfSeries` gate (stress-rail S4).
    pub perf_series: i32,
}

/// External facts for one operator command: `same_frame` is
/// `com_frameTime == sv_serverid`, `changed` is the maxclients/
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
/// (`text` final message, `facts`), 6 operator command
/// (`number` is the operator index, `operator` the externals;
/// M3.11 fill amendment, see the module docs).
#[repr(C)]
pub struct CResume {
    pub kind: i32,
    pub checksum: i32,
    pub number: i32,
    pub entity_string: *const c_char,
    pub text: *const c_char,
    pub facts: *const CLifecycleFacts,
    pub operator: *const COperatorExternal,
}

// ---------------------------------------------------------------------
// The host and its engine.

/// Monotonic milliseconds for the gated VM perf series,
/// through the C microsecond clock (common.c): the double
/// host call would add an invoke_d import and clock_gettime
/// is coarsened to whole milliseconds in the browser.
/// Wraps at 2^32 us; segment deltas are far below that, but
/// a segment straddling the wrap reads negative and is
/// dropped by the accumulator's caller arithmetic only if
/// it exceeds the frame, so gate runs stay under 71 min.
fn perf_now_ms() -> f64 {
    unsafe extern "C" {
        fn idt3_c_vm_perf_now_us() -> u32;
    }
    unsafe { idt3_c_vm_perf_now_us() as f64 / 1000.0 }
}

/// Binder-side host state: the composition root plus the answer
/// storage. Held by the console `Engine` from
/// `idt3_rs_sv_host_init` on.
pub struct Host {
    host: ServerHost<CEngine, QvmGame>,
    arena: Vec<u8>,
    lines: Vec<CLine>,
    text: Vec<u8>,
    /// The map of the `CmLoadMap` request in flight, so the
    /// resume can load the collision space from its bytes.
    pending_map: Vec<u8>,
}

impl Host {
    pub(crate) fn console(&self) -> &runtime::Console {
        self.host.console()
    }

    pub(crate) fn console_mut(&mut self) -> &mut runtime::Console {
        self.host.console_mut()
    }
}

/// The `Engine` over the C services. The per-seat channel
/// state is binder-owned below (M7.3: `net_chan.c` left the
/// build and the four `idt3_c_sv_netchan_*` services
/// internalized over `netcode::channel`); the
/// authorize/master caches and the harness ledger live
/// shim-side. Every other method is one
/// `idt3_c_sv_*` / `idt3_c_bot_*` call under its cannot-raise
/// precondition (architecture.md, Engine services; the shim
/// asserts preconditions in debug builds).
#[derive(Default)]
pub struct CEngine {
    channels: Vec<Option<SeatChannel>>,
    /// Mixed-lib botlib dispatch (campaign M3), created on the
    /// first bot call so throwaway engines stay free. M5 flip:
    /// the product assignment is all-rust, every seat served by
    /// the Rust instance. Per-slot mixed assignment remains a
    /// harness/match-runner instrument.
    #[cfg(feature = "rust-botlib")]
    dispatch: Option<Box<bots::dispatch::BotDispatch>>,
    /// `harness_seed` for the Rust botlib stream, set at bot
    /// setup before dispatch creation.
    #[cfg(feature = "rust-botlib")]
    bot_seed: i32,
}

impl CEngine {
    #[cfg(feature = "rust-botlib")]
    fn bot_dispatch(&mut self) -> &mut bots::dispatch::BotDispatch {
        self.dispatch.get_or_insert_with(|| {
            Box::new(bots::dispatch::BotDispatch::new(
                // Own stream off harness_seed, distinct from the
                // game and C botlib streams (match-runner shape).
                // Zero (outside harness) keeps the default seed.
                if self.bot_seed != 0 {
                    bots::instance::BotLibInstance::new(bots::rng::BotRng::new(
                        u64::from(self.bot_seed as u32) ^ 0x7275_7374,
                    ))
                } else {
                    bots::instance::BotLibInstance::default()
                },
                // All seats rust (MAX_CLIENTS 64 in the guest
                // contract; assignment lookup is bounds-checked).
                alloc::vec![true; 64],
            ))
        })
    }
}

unsafe extern "C" {
    fn idt3_c_sv_milliseconds() -> i32;
    /// VM perf series qagame totals into the C accumulator
    /// (common.c); microseconds keep the crossing integer-only.
    fn idt3_c_vm_perf_add_qagame(
        instructions: i64,
        traps: i64,
        guest_us: i64,
        trap_us: i64,
    );
    fn idt3_c_sv_send_packet(peer: *const CPeer, packet: *const u8, length: i32);
    fn idt3_c_sv_netchan_observe(seat: i32, incoming: i32, outgoing: i32);
    fn idt3_c_sv_netchan_rewind_pending(sequence: *mut i32) -> i32;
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
    // The adapter's order is (color, numPoints, points)
    // (sv_bot_rust.c:238); the scaffold import had the last
    // two swapped (M3.11 fill amendment).
    fn idt3_c_bot_debug_polygon_create(color: i32, count: i32, points: *const f32) -> i32;
    fn idt3_c_bot_debug_polygon_delete(id: i32);
    // File bytes for the Rust botlib instance (sv_bot_rust.c,
    // IDT3_RUST_BOTLIB only; the pc_rust.c shape).
    #[cfg(feature = "rust-botlib")]
    fn idt3_c_botlib_read_file(path: *const c_char, out_buf: *mut *mut c_void) -> i32;
    #[cfg(feature = "rust-botlib")]
    fn idt3_c_botlib_free_file(buf: *mut c_void);
    fn idt3_c_sv_harness_game_trap(args: *const i32, ret: i32, guest: *const u8, mask: u32) -> i32;
    #[cfg(feature = "rust-botlib")]
    fn idt3_c_sv_harness_goal_line(
        kind: i32,
        handle: i32,
        areanum: i32,
        entitynum: i32,
        number: i32,
        flags: i32,
        x: f32,
        y: f32,
        z: f32,
        spoil_candidate: i32,
    ) -> i32;
    fn idt3_c_sv_harness_usercmd(seat: i32, loopback: i32, cmd: *mut CUserCmd);
    fn idt3_c_sv_harness_entity_fault(bots: *const i32, count: i32) -> i32;
    fn idt3_c_sv_harness_tick(tick: *const CHarnessTick, fault_value: *mut i32) -> i32;
    fn idt3_c_sv_transcript(
        kind: i32,
        callnum: i32,
        args: *const i32,
        arity: i32,
        value: i32,
        depth: i32,
        guest: *const u8,
        mask: u32,
    );
    fn idt3_c_ref_rand() -> i32;
    safe fn sin(x: f64) -> f64;
    safe fn cos(x: f64) -> f64;
    safe fn atan2(y: f64, x: f64) -> f64;
}

/// `idt3_bot_answer_t` in `sv_bot_rust.c`: adapter-static storage,
/// valid until the next adapter call; the binder copies out.
/// Layout asserted on both sides.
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

const _: () = assert!(core::mem::size_of::<CBotAnswer>() == 8 + 2064 + 4 + 64 * 1028);
const _: () = assert!(core::mem::offset_of!(CBotAnswer, commands) == 2076);

/// `usercmd_t` as the harness observer mutates it in place.
/// Layout mirrors `abi::UserCmd`; asserted here.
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

const _: () = assert!(core::mem::size_of::<CUserCmd>() == 24);

/// One ledger tick for `idt3_c_sv_harness_tick`: hashes and rows
/// the host computed, in `HarnessTick` order. Row layouts mirror
/// `HarnessPlayer`/`HarnessEntity` field for field.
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
    pub net: CHarnessNet,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CHarnessNet {
    pub present: i32,
    pub seat: i32,
    pub state: i32,
    pub frame_counts: [i32; 32],
    pub frame_hashes: [u64; 32],
    pub strings_hash: u64,
    pub reliable_sequence: i32,
    pub reliable_acknowledge: i32,
    pub last_client_command: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CHarnessPlayer {
    pub seat: i32,
    pub bot: i32,
    pub state: i32,
    pub ping: i32,
    pub command_time: i32,
    pub viewheight: i32,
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

const _: () = assert!(core::mem::size_of::<CHarnessPlayer>() == 340);
const _: () = assert!(core::mem::size_of::<CHarnessEntity>() == 88);
const _: () = assert!(core::mem::size_of::<CAnswer>() == 68);
const _: () = assert!(core::mem::size_of::<CLifecycleFacts>() == 96);
const _: () = assert!(core::mem::size_of::<CResume>() == 28);

fn terminated(text: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(text.len() + 1);
    v.extend_from_slice(text);
    v.push(0);
    v
}

/// # Safety
/// `text` is null or a C string.
unsafe fn c_bytes<'a>(text: *const c_char) -> &'a [u8] {
    if text.is_null() {
        &[]
    } else {
        unsafe { CStr::from_ptr(text) }.to_bytes()
    }
}

fn c_string(bytes: &[u8]) -> Vec<u8> {
    bytes.iter().take_while(|&&b| b != 0).copied().collect()
}

/// The world view dispatch hands the engine is a fat
/// pointer; C carries one thin token, so the fat pointer
/// rides in a box whose address is that token, valid for
/// the call's span (the bot-dry-run shape, M3.8).
fn with_world<R>(world: &mut dyn BotWorld, f: impl FnOnce(*mut c_void) -> R) -> R {
    // SAFETY: the box outlives the adapter call `f` makes;
    // callbacks only fire inside it.
    let ptr: *mut (dyn BotWorld + 'static) =
        unsafe { core::mem::transmute(world as *mut dyn BotWorld) };
    let token = Box::into_raw(Box::new(ptr)) as *mut c_void;
    let out = f(token);
    drop(unsafe { Box::from_raw(token as *mut *mut (dyn BotWorld + 'static)) });
    out
}

fn world_mut<'a>(token: *mut c_void) -> &'a mut dyn BotWorld {
    let ptr = unsafe { *(token as *const *mut (dyn BotWorld + 'static)) };
    unsafe { &mut *ptr }
}

fn settle_bot(answer: *const CBotAnswer) -> BotTrapAnswer {
    let answer = unsafe { &*answer };
    BotTrapAnswer {
        value: answer.value,
        exit: (answer.has_exit != 0).then(|| c_string(&answer.exit_text)),
        client_commands: answer.commands[..(answer.command_count.max(0) as usize).min(64)]
            .iter()
            .map(|cmd| (cmd.client.max(0) as usize, c_string(&cmd.command)))
            .collect(),
    }
}

/// Mixed-lib dispatch adapters (campaign M3). Both hold the
/// world as a raw pointer because dispatch calls the host and
/// the C backend alternately, never nested, inside one trap
/// call whose guest slice is borrowed from the same world;
/// uses are sequential, as with `with_world`.
#[cfg(feature = "rust-botlib")]
struct BinderBotHost {
    world: *mut (dyn BotWorld + 'static),
    commands: Vec<(i32, String)>,
}

#[cfg(feature = "rust-botlib")]
impl BinderBotHost {
    fn world(&mut self) -> &mut dyn BotWorld {
        // SAFETY: the pointer is the live world of the trap
        // call in progress (see the adapters note).
        unsafe { &mut *self.world }
    }
}

#[cfg(feature = "rust-botlib")]
impl bots::instance::FileLoader for BinderBotHost {
    fn load(&mut self, filename: &str) -> Option<Vec<u8>> {
        let path = alloc::ffi::CString::new(filename).ok()?;
        let mut buf: *mut c_void = core::ptr::null_mut();
        // SAFETY: the shim returns -1 without raising on
        // empty/missing names; a non-negative length means buf
        // holds that many readable bytes until the free call.
        let len = unsafe { idt3_c_botlib_read_file(path.as_ptr(), &mut buf) };
        if len < 0 || buf.is_null() {
            return None;
        }
        let bytes = unsafe { core::slice::from_raw_parts(buf.cast::<u8>(), len as usize) }.to_vec();
        unsafe { idt3_c_botlib_free_file(buf) };
        Some(bytes)
    }
}

#[cfg(feature = "rust-botlib")]
fn host_trace(trace: BspTrace) -> bots::instance::HostTrace {
    bots::instance::HostTrace {
        all_solid: trace.all_solid,
        start_solid: trace.start_solid,
        fraction: trace.fraction,
        end_pos: trace.end_pos,
        plane_dist: trace.plane_dist,
        plane_normal: trace.plane_normal,
        surface_flags: trace.surface_flags,
        entity: trace.entity,
    }
}

#[cfg(feature = "rust-botlib")]
impl bots::instance::BotHost for BinderBotHost {
    fn trace(
        &mut self,
        start: [f32; 3],
        mins: Option<[f32; 3]>,
        maxs: Option<[f32; 3]>,
        end: [f32; 3],
        pass_entity: i32,
        content_mask: i32,
    ) -> bots::instance::HostTrace {
        // Null bounds are a zero box, matching the C adapter's
        // vec3(NULL) reading.
        host_trace(self.world().trace(
            start,
            mins.unwrap_or([0.0; 3]),
            maxs.unwrap_or([0.0; 3]),
            end,
            pass_entity,
            content_mask,
        ))
    }
    fn entity_trace(
        &mut self,
        start: [f32; 3],
        mins: Option<[f32; 3]>,
        maxs: Option<[f32; 3]>,
        end: [f32; 3],
        entity: i32,
        content_mask: i32,
    ) -> bots::instance::HostTrace {
        host_trace(self.world().entity_trace(
            start,
            mins.unwrap_or([0.0; 3]),
            maxs.unwrap_or([0.0; 3]),
            end,
            entity,
            content_mask,
        ))
    }
    fn point_contents(&mut self, point: [f32; 3]) -> i32 {
        self.world().point_contents(point)
    }
    fn in_pvs(&mut self, p1: [f32; 3], p2: [f32; 3]) -> bool {
        self.world().in_pvs(p1, p2)
    }
    fn bsp_entity_data(&mut self) -> Vec<u8> {
        self.world().bsp_entity_data()
    }
    fn model_bounds(&mut self, model: i32, angles: [f32; 3]) -> ([f32; 3], [f32; 3], [f32; 3]) {
        self.world().model_bounds(model, angles)
    }
    fn client_command(&mut self, client: i32, command: &str) {
        // Dispatch captures per-trap commands itself; this
        // collects any issued outside a trap (setup, load map)
        // so none are dropped.
        self.commands.push((client, command.to_string()));
    }
}

#[cfg(feature = "rust-botlib")]
struct BinderCBackend {
    world: Option<*mut (dyn BotWorld + 'static)>,
    /// A C botlib exit has no slot in DispatchAnswer; held
    /// here and merged into the BotTrapAnswer, never dropped.
    exit: Option<Vec<u8>>,
}

#[cfg(feature = "rust-botlib")]
impl BinderCBackend {
    fn convert(&mut self, answer: BotTrapAnswer) -> bots::dispatch::DispatchAnswer {
        if self.exit.is_none() {
            self.exit = answer.exit;
        }
        bots::dispatch::DispatchAnswer {
            value: answer.value,
            client_commands: answer
                .client_commands
                .into_iter()
                .map(|(client, command)| {
                    (
                        client as i32,
                        String::from_utf8_lossy(&command).into_owned(),
                    )
                })
                .collect(),
        }
    }
    fn with<R>(&mut self, f: impl FnOnce(*mut c_void) -> R) -> R {
        let world = self.world.expect("C backend used without a world");
        // SAFETY: see the adapters note.
        with_world(unsafe { &mut *world }, f)
    }
}

#[cfg(feature = "rust-botlib")]
impl bots::dispatch::CBackend for BinderCBackend {
    fn trap(&mut self, args: &[i32; 16], guest: &mut [u8]) -> bots::dispatch::DispatchAnswer {
        let mask = guest.len().saturating_sub(1) as u32;
        let guest = guest.as_mut_ptr();
        let answer = self.with(|token| {
            settle_bot(unsafe { idt3_c_bot_trap(token, args.as_ptr(), guest, mask) })
        });
        self.convert(answer)
    }
    fn setup(&mut self) -> bots::dispatch::DispatchAnswer {
        let answer = self.with(|token| settle_bot(unsafe { idt3_c_bot_setup(token) }));
        self.convert(answer)
    }
    fn shutdown(&mut self) -> bots::dispatch::DispatchAnswer {
        let answer = self.with(|token| settle_bot(unsafe { idt3_c_bot_shutdown(token) }));
        self.convert(answer)
    }
    fn load_map(&mut self, name: &str) -> bots::dispatch::DispatchAnswer {
        let name = alloc::ffi::CString::new(name).unwrap_or_default();
        let answer = self
            .with(|token| settle_bot(unsafe { idt3_c_bot_load_map(token, name.as_ptr().cast()) }));
        self.convert(answer)
    }
    fn spoil_goal(&mut self, handle: i32) {
        unsafe { idt3_c_bot_spoil_goal(handle) }
    }
}

#[cfg(feature = "rust-botlib")]
fn bot_adapters(world: &mut dyn BotWorld) -> (BinderBotHost, BinderCBackend) {
    // SAFETY: the adapters live only for this trap call; the
    // 'static bound is the same fiction with_world uses.
    let world: *mut (dyn BotWorld + 'static) =
        unsafe { core::mem::transmute(world as *mut dyn BotWorld) };
    (
        BinderBotHost {
            world,
            commands: Vec::new(),
        },
        BinderCBackend {
            world: Some(world),
            exit: None,
        },
    )
}

#[cfg(feature = "rust-botlib")]
fn dispatch_answer(
    answer: bots::dispatch::DispatchAnswer,
    host: BinderBotHost,
    c: BinderCBackend,
) -> BotTrapAnswer {
    let mut client_commands: Vec<(usize, Vec<u8>)> = answer
        .client_commands
        .into_iter()
        .map(|(client, command)| (client.max(0) as usize, command.into_bytes()))
        .collect();
    client_commands.extend(
        host.commands
            .into_iter()
            .map(|(client, command)| (client.max(0) as usize, command.into_bytes())),
    );
    BotTrapAnswer {
        value: answer.value,
        exit: c.exit,
        client_commands,
    }
}

fn address_peer(to: &Address) -> CPeer {
    // netadrtype_t: NA_BOT=1, NA_LOOPBACK=2, NA_BROADCAST=3,
    // NA_IP=4, NA_IP6=5, NA_MULTICAST6=6 (qcommon.h).
    let kind = match to.kind {
        AddressKind::Bot => 1,
        AddressKind::Loopback => 2,
        AddressKind::Broadcast => 3,
        AddressKind::Ip => 4,
        AddressKind::Ip6 => 5,
        AddressKind::Multicast6 => 6,
    };
    CPeer::from_parts(kind, to.bytes, i32::from(to.port), to.scope)
}


/// One seat's packet channel, formerly `netchan_t` in the shim
/// (net_chan.c `Netchan_Setup/Transmit/TransmitNextFragment/
/// Process`). Sequencing, fragmenting and arrival judging are
/// `netcode::channel`; the datagram itself still leaves through
/// the retained platform send service (`idt3_c_sv_send_packet`,
/// Phase 9). Owned by `CEngine`; harness observer sequences
/// mirror to the shim cache after every channel operation.
struct SeatChannel {
    peer: Peer,
    challenge: i32,
    compat: bool,
    sending: netcode::channel::Sending,
    receiving: netcode::channel::Receiving,
    held: Vec<u8>,
    pieces: Vec<u8>,
}

impl SeatChannel {
    fn link(&self) -> netcode::channel::Link {
        netcode::channel::Link {
            client: false,
            port: 0,
            challenge: self.challenge,
            checksummed: !self.compat,
        }
    }
    fn send(&self, datagram: &netcode::channel::Datagram) {
        let peer = CPeer::of(&self.peer);
        unsafe {
            idt3_c_sv_send_packet(&peer, datagram.bytes.as_ptr(), datagram.bytes.len() as i32);
        }
    }
}

impl CEngine {
    fn seat_channel(&mut self, seat: usize) -> &mut Option<SeatChannel> {
        if self.channels.len() <= seat {
            self.channels.resize_with(seat + 1, || None);
        }
        &mut self.channels[seat]
    }
    /// Mirror sequences to the shim's harness observer cache
    /// (sv_net_harness.c reads them C-internally; the old-packet
    /// fault's rewind arrives back through the pending service
    /// and is applied before the next arrival is judged, which
    /// is where Netchan_Process would have seen it).
    fn observe(&self, seat: usize) {
        if let Some(Some(chan)) = self.channels.get(seat) {
            unsafe {
                idt3_c_sv_netchan_observe(
                    seat as i32,
                    chan.receiving.sequence,
                    chan.sending.sequence,
                );
            }
        }
    }
}

impl Engine for CEngine {
    fn milliseconds(&mut self) -> i32 {
        unsafe { idt3_c_sv_milliseconds() }
    }
    fn send_packet(&mut self, to: &Address, packet: &[u8]) {
        let peer = address_peer(to);
        unsafe {
            idt3_c_sv_send_packet(&peer, packet.as_ptr(), packet.len() as i32);
        }
    }
    fn netchan_setup(
        &mut self,
        seat: usize,
        peer: &Peer,
        _qport: i32,
        challenge: i32,
        compat: bool,
    ) {
        // Netchan_Setup (net_chan.c): fresh sequencing both ways.
        // qport is the client's; the server link never sends it.
        *self.seat_channel(seat) = Some(SeatChannel {
            peer: *peer,
            challenge,
            compat,
            sending: netcode::channel::Sending::new(),
            receiving: netcode::channel::Receiving::default(),
            held: alloc::vec![0; 16384],
            pieces: alloc::vec![0; 16384],
        });
        self.observe(seat);
    }
    fn netchan_transmit(&mut self, seat: usize, message: &[u8]) {
        // Netchan_Transmit: ERR_DROP over MAX_MSGLEN in C; the
        // host's messages are bounded by construction.
        assert!(message.len() <= 16384, "netchan message over MAX_MSGLEN");
        if let Some(chan) = self.seat_channel(seat).as_mut() {
            let link = chan.link();
            let datagram = chan.sending.emit(&link, message, &mut chan.held);
            chan.send(&datagram);
        }
        self.observe(seat);
    }
    fn netchan_transmit_next_fragment(&mut self, seat: usize) -> (bool, usize) {
        // The fragment size the rate accounting charges: the
        // unsent remainder the channel still holds.
        let result = match self.seat_channel(seat).as_mut() {
            Some(chan) => {
                let link = chan.link();
                let datagram = chan.sending.next_fragment(&link, &chan.held);
                chan.send(&datagram);
                let result = (
                    chan.sending.unfinished,
                    if chan.sending.unfinished {
                        chan.sending.length
                    } else {
                        0
                    },
                );
                result
            }
            None => (false, 0),
        };
        self.observe(seat);
        result
    }
    fn netchan_process(&mut self, seat: usize, packet: &[u8], message: &mut Vec<u8>) -> bool {
        use netcode::channel::Verdict;
        let mut rewind = 0i32;
        if unsafe { idt3_c_sv_netchan_rewind_pending(&mut rewind) } != 0 {
            for chan in self.channels.iter_mut().flatten() {
                if chan.peer.kind == 2 {
                    chan.receiving.sequence = rewind;
                }
            }
        }
        let Some(chan) = self.seat_channel(seat).as_mut() else {
            return false;
        };
        let link = chan.link();
        // Netchan_Process assembled into a MAX_MSGLEN msg_t; the
        // payload starts past the channel header it consumed.
        let mut buffer = alloc::vec![0u8; 16384];
        let size = packet.len().min(buffer.len());
        buffer[..size].copy_from_slice(&packet[..size]);
        let arrival = chan.receiving.arrive(&link, &mut buffer, size, &mut chan.pieces);
        let result = match arrival.verdict {
            Verdict::Whole | Verdict::Assembled => {
                let start = arrival.position.min(arrival.size);
                message.clear();
                message.extend_from_slice(&buffer[start..arrival.size]);
                true
            }
            _ => false,
        };
        self.observe(seat);
        result
    }
    fn fs_open_read(&mut self, name: &[u8]) -> Option<(FileHandle, usize)> {
        let name = terminated(name);
        let mut length = 0i32;
        let file = unsafe { idt3_c_sv_fs_open_read(name.as_ptr().cast(), &mut length) };
        (file != 0).then(|| (FileHandle::new(file), length.max(0) as usize))
    }
    fn fs_read(&mut self, file: FileHandle, buffer: &mut [u8]) -> i32 {
        let read =
            unsafe { idt3_c_sv_fs_read(file.raw(), buffer.as_mut_ptr(), buffer.len() as i32) };
        // Negative passes through (packed-arm error,
        // files.c:1571); only an over-long count is cut.
        read.min(buffer.len() as i32)
    }
    fn fs_write(&mut self, file: FileHandle, bytes: &[u8]) -> usize {
        let written = unsafe { idt3_c_sv_fs_write(file.raw(), bytes.as_ptr(), bytes.len() as i32) };
        (written.max(0) as usize).min(bytes.len())
    }
    fn fs_open_write(&mut self, name: &[u8], mode: FsWriteMode) -> Option<FileHandle> {
        let name = terminated(name);
        let mode = match mode {
            FsWriteMode::Write => 0,
            FsWriteMode::Append => 1,
            FsWriteMode::AppendSync => 2,
        };
        let file = unsafe { idt3_c_sv_fs_open_write(name.as_ptr().cast(), mode) };
        (file != 0).then(|| FileHandle::new(file))
    }
    fn fs_seek(&mut self, file: FileHandle, offset: i32, origin: FsSeek) -> i32 {
        let origin = match origin {
            FsSeek::Set => 0,
            FsSeek::Cur => 1,
            FsSeek::End => 2,
        };
        unsafe { idt3_c_sv_fs_seek(file.raw(), offset, origin) }
    }
    fn fs_file_list(&mut self, path: &[u8], extension: &[u8]) -> Vec<Vec<u8>> {
        let path = terminated(path);
        let extension = terminated(extension);
        // Names land NUL-separated in one arena; the shim
        // answers the byte count used. 256 KiB is past any
        // directory the game lists.
        let mut arena = alloc::vec![0u8; 262144];
        let used = unsafe {
            idt3_c_sv_fs_file_list(
                path.as_ptr().cast(),
                extension.as_ptr().cast(),
                arena.as_mut_ptr(),
                arena.len() as i32,
            )
        };
        if used <= 0 {
            return Vec::new();
        }
        arena.truncate((used as usize).min(arena.len()));
        arena
            .split(|&b| b == 0)
            .filter(|name| !name.is_empty())
            .map(<[u8]>::to_vec)
            .collect()
    }
    fn fs_close(&mut self, file: FileHandle) {
        unsafe { idt3_c_sv_fs_close(file.raw()) }
    }
    fn fs_checksums(&mut self) -> PakChecksums {
        let read = |which: i32| unsafe { c_bytes(idt3_c_sv_fs_checksums(which)) }.to_vec();
        PakChecksums {
            loaded: read(0),
            referenced: read(1),
            loaded_names: read(2),
            referenced_names: read(3),
        }
    }
    fn bot_trap(&mut self, world: &mut dyn BotWorld, trap: &Trap) -> BotTrapAnswer {
        let mut args = [0i32; 16];
        args[0] = trap.number;
        args[1..].copy_from_slice(&trap.args);
        #[cfg(feature = "rust-botlib")]
        {
            let (mut host, mut c) = bot_adapters(world);
            let guest = world.guest_data();
            return match self.bot_dispatch().trap(&mut host, &mut c, &args, guest) {
                Ok(answer) => dispatch_answer(answer, host, c),
                // Never silently fall back to C. Unreachable
                // while the product assignment is all-C (pure
                // passthrough); a defect once rust slots exist.
                Err(error) => panic!("botlib dispatch failed on trap {}: {error:?}", trap.number),
            };
        }
        #[cfg(not(feature = "rust-botlib"))]
        {
            let guest = world.guest_data();
            let mask = guest.len().saturating_sub(1) as u32;
            let guest = guest.as_mut_ptr();
            with_world(world, |token| {
                settle_bot(unsafe { idt3_c_bot_trap(token, args.as_ptr(), guest, mask) })
            })
        }
    }
    fn set_bot_seed(&mut self, seed: i32) {
        #[cfg(feature = "rust-botlib")]
        {
            self.bot_seed = seed;
            if seed != 0 {
                self.bot_dispatch()
                    .reseed(u64::from(seed as u32) ^ 0x7275_7374);
            }
        }
        #[cfg(not(feature = "rust-botlib"))]
        let _ = seed;
    }
    fn bot_setup(&mut self, world: &mut dyn BotWorld) -> BotTrapAnswer {
        #[cfg(feature = "rust-botlib")]
        {
            let (mut host, mut c) = bot_adapters(world);
            let answer = self.bot_dispatch().setup(&mut host, &mut c);
            return dispatch_answer(answer, host, c);
        }
        #[cfg(not(feature = "rust-botlib"))]
        with_world(world, |token| {
            settle_bot(unsafe { idt3_c_bot_setup(token) })
        })
    }
    fn bot_shutdown(&mut self, world: &mut dyn BotWorld) -> BotTrapAnswer {
        #[cfg(feature = "rust-botlib")]
        {
            let (host, mut c) = bot_adapters(world);
            let answer = self.bot_dispatch().shutdown(&mut c);
            return dispatch_answer(answer, host, c);
        }
        #[cfg(not(feature = "rust-botlib"))]
        with_world(world, |token| {
            settle_bot(unsafe { idt3_c_bot_shutdown(token) })
        })
    }
    fn bot_load_map(&mut self, world: &mut dyn BotWorld, name: &[u8]) -> BotTrapAnswer {
        #[cfg(feature = "rust-botlib")]
        {
            let name = String::from_utf8_lossy(name).into_owned();
            let (mut host, mut c) = bot_adapters(world);
            let answer = self.bot_dispatch().load_map(&mut host, &mut c, &name);
            return dispatch_answer(answer, host, c);
        }
        #[cfg(not(feature = "rust-botlib"))]
        {
            let name = terminated(name);
            with_world(world, |token| {
                settle_bot(unsafe { idt3_c_bot_load_map(token, name.as_ptr().cast()) })
            })
        }
    }
    fn harness_game_trap(&mut self, trap: &Trap, ret: i32, guest: &dyn GuestAccess) -> Option<i32> {
        let mut args = [0i32; 16];
        args[0] = trap.number;
        args[1..].copy_from_slice(&trap.args);
        let data = guest.data();
        let mask = data.len().saturating_sub(1) as u32;
        let handle =
            unsafe { idt3_c_sv_harness_game_trap(args.as_ptr(), ret, data.as_ptr(), mask) };
        // Choose-goal observation for Rust-owned handles: the
        // C harness cannot read dispatch ids, so the goal comes
        // through dispatch and the ledger line + fault gate go
        // through the goal_line entry. Spoil tracking mirrors
        // sv_harness.c SpoilGoal cadence (LTG only).
        #[cfg(feature = "rust-botlib")]
        if ret != 0 && (trap.number == 535 || trap.number == 536) {
            let guest_handle = args[1];
            if let Some(goal) = self.bot_dispatch().top_goal(guest_handle) {
                let candidate =
                    trap.number == 535 && self.bot_dispatch().spoil_candidate(guest_handle);
                let taken = unsafe {
                    idt3_c_sv_harness_goal_line(
                        i32::from(trap.number == 536),
                        guest_handle,
                        goal.areanum,
                        goal.entitynum,
                        goal.number,
                        goal.flags,
                        goal.origin[0],
                        goal.origin[1],
                        goal.origin[2],
                        i32::from(candidate),
                    )
                };
                if trap.number == 535 {
                    self.bot_dispatch()
                        .spoil_goal_gated(guest_handle, taken != 0);
                }
            }
        }
        (handle >= 0).then_some(handle)
    }
    fn bot_spoil_goal(&mut self, handle: i32) {
        #[cfg(feature = "rust-botlib")]
        {
            // The handle is dispatch-issued; route by owner.
            let mut c = BinderCBackend {
                world: None,
                exit: None,
            };
            self.bot_dispatch().spoil_goal(handle, &mut c);
        }
        #[cfg(not(feature = "rust-botlib"))]
        unsafe {
            idt3_c_bot_spoil_goal(handle)
        }
    }
    fn harness_usercmd(&mut self, seat: usize, loopback: bool, cmd: &mut server::UserCmd) {
        let mut c = CUserCmd {
            server_time: cmd.server_time,
            angles: cmd.angles,
            buttons: cmd.buttons,
            weapon: cmd.weapon,
            forward_move: cmd.forward,
            right_move: cmd.right,
            up_move: cmd.up,
        };
        unsafe { idt3_c_sv_harness_usercmd(seat as i32, i32::from(loopback), &mut c) }
        cmd.server_time = c.server_time;
        cmd.angles = c.angles;
        cmd.buttons = c.buttons;
        cmd.weapon = c.weapon;
        cmd.forward = c.forward_move;
        cmd.right = c.right_move;
        cmd.up = c.up_move;
    }
    fn harness_entity_fault(&mut self, bots_in_play: &[usize]) -> Option<usize> {
        let bots: Vec<i32> = bots_in_play.iter().map(|&seat| seat as i32).collect();
        let seat = unsafe { idt3_c_sv_harness_entity_fault(bots.as_ptr(), bots.len() as i32) };
        usize::try_from(seat).ok()
    }
    fn harness_tick(&mut self, tick: &HarnessTick) -> (i32, i32) {
        let players: Vec<CHarnessPlayer> = tick
            .players
            .iter()
            .map(|p| CHarnessPlayer {
                seat: p.seat as i32,
                bot: i32::from(p.bot),
                state: p.state,
                ping: p.ping,
                command_time: p.command_time,
                viewheight: p.viewheight,
                origin: p.origin,
                velocity: p.velocity,
                angles: p.angles,
                pm_type: p.pm_type,
                pm_flags: p.pm_flags,
                ground_entity: p.ground_entity,
                weapon: p.weapon,
                weapon_state: p.weapon_state,
                e_flags: p.e_flags,
                stats: p.stats,
                persistant: p.persistant,
                ammo: p.ammo,
                powerups: p.powerups,
            })
            .collect();
        let entities: Vec<CHarnessEntity> = tick
            .entities
            .iter()
            .map(|e| CHarnessEntity {
                id: e.id as i32,
                e_type: e.e_type,
                e_flags: e.e_flags,
                origin: e.origin,
                tr_type: e.tr_type,
                tr_time: e.tr_time,
                tr_base: e.tr_base,
                tr_delta: e.tr_delta,
                other_entity: e.other_entity,
                model_index: e.model_index,
                event: e.event,
                weapon: e.weapon,
                powerups: e.powerups,
                sv_flags: e.sv_flags,
                contents: e.contents,
                owner: e.owner,
            })
            .collect();
        let c = CHarnessTick {
            time: tick.time,
            players_hash: tick.players_hash,
            entities_hash: tick.entities_hash,
            game_memory_hash: tick.game_memory_hash,
            players: players.as_ptr(),
            player_count: players.len() as i32,
            entities: entities.as_ptr(),
            entity_count: entities.len() as i32,
            net: CHarnessNet {
                present: i32::from(tick.net.present),
                seat: tick.net.seat as i32,
                state: tick.net.state,
                frame_counts: tick.net.frame_counts,
                frame_hashes: tick.net.frame_hashes,
                strings_hash: tick.net.strings_hash,
                reliable_sequence: tick.net.reliable_sequence,
                reliable_acknowledge: tick.net.reliable_acknowledge,
                last_client_command: tick.net.last_client_command,
            },
        };
        let mut fault_value = 0;
        let fault = unsafe { idt3_c_sv_harness_tick(&c, &mut fault_value) };
        (fault, fault_value)
    }
    fn transcript_load(&mut self, guest: &[u8], restart: bool) {
        unsafe {
            idt3_c_sv_transcript(
                0,
                0,
                core::ptr::null(),
                restart as i32,
                0,
                0,
                guest.as_ptr(),
                guest.len().saturating_sub(1) as u32,
            )
        }
    }
    fn transcript_free(&mut self, guest: &[u8]) {
        unsafe {
            idt3_c_sv_transcript(
                1,
                0,
                core::ptr::null(),
                0,
                0,
                0,
                guest.as_ptr(),
                guest.len().saturating_sub(1) as u32,
            )
        }
    }
    fn transcript_before_call(&mut self, call: GameCall, depth: usize, guest: &[u8]) {
        let (id, args, arity) = call.export();
        unsafe {
            idt3_c_sv_transcript(
                2,
                id,
                args.as_ptr(),
                arity as i32,
                0,
                depth as i32,
                guest.as_ptr(),
                guest.len().saturating_sub(1) as u32,
            )
        }
    }
    fn transcript_after_call(&mut self, call: GameCall, value: i32, depth: usize, guest: &[u8]) {
        let (id, _, _) = call.export();
        unsafe {
            idt3_c_sv_transcript(
                3,
                id,
                core::ptr::null(),
                0,
                value,
                depth as i32,
                guest.as_ptr(),
                guest.len().saturating_sub(1) as u32,
            )
        }
    }
    fn transcript_before_trap(&mut self, trap: &Trap, guest: &[u8]) {
        let mut args = [0i32; 16];
        args[0] = trap.number;
        args[1..].copy_from_slice(&trap.args);
        unsafe {
            idt3_c_sv_transcript(
                4,
                trap.number,
                args.as_ptr(),
                0,
                0,
                0,
                guest.as_ptr(),
                guest.len().saturating_sub(1) as u32,
            )
        }
    }
    fn transcript_after_trap(&mut self, trap: &Trap, value: i32, guest: &[u8]) {
        let mut args = [0i32; 16];
        args[0] = trap.number;
        args[1..].copy_from_slice(&trap.args);
        unsafe {
            idt3_c_sv_transcript(
                5,
                trap.number,
                args.as_ptr(),
                0,
                value,
                0,
                guest.as_ptr(),
                guest.len().saturating_sub(1) as u32,
            )
        }
    }
    fn bot_debug_polygon_create(&mut self, color: i32, points: &[[f32; 3]]) -> i32 {
        unsafe {
            idt3_c_bot_debug_polygon_create(color, points.len() as i32, points.as_ptr().cast())
        }
    }
    fn bot_debug_polygon_delete(&mut self, id: i32) {
        unsafe { idt3_c_bot_debug_polygon_delete(id) }
    }
    fn spell(&mut self, text: &[u8]) -> Option<server::lobby::Spelled> {
        spell_address(text)
    }
    fn classify(&mut self, peer: &Peer) -> (Vec<u8>, bool, bool) {
        let peer = CPeer::of(peer);
        let mut text = [0u8; 128];
        let flags =
            unsafe { idt3_c_sv_classify(&peer, text.as_mut_ptr().cast(), text.len() as i32) };
        (c_string(&text), flags & 1 != 0, flags & 2 != 0)
    }
}

// ---------------------------------------------------------------------
// Botlib world callbacks (C to Rust). `world` is the opaque
// `&mut dyn BotWorld` fat pointer the binder passed into the
// adapter call, boxed for the call's span; valid only during
// that call. Trace layout is `idt3_bot_trace_t` in
// `sv_bot_rust.c`, asserted both sides.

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

const _: () = assert!(core::mem::size_of::<CBotTrace>() == 52);

impl From<BspTrace> for CBotTrace {
    fn from(trace: BspTrace) -> Self {
        CBotTrace {
            all_solid: i32::from(trace.all_solid),
            start_solid: i32::from(trace.start_solid),
            fraction: trace.fraction,
            end_pos: trace.end_pos,
            plane_dist: trace.plane_dist,
            plane_normal: trace.plane_normal,
            plane_sign_bits: trace.plane_sign_bits,
            plane_type: trace.plane_type,
            surface_flags: trace.surface_flags,
            entity: trace.entity,
        }
    }
}

fn read_vec3(p: *const f32) -> [f32; 3] {
    if p.is_null() {
        [0.0; 3]
    } else {
        unsafe { [*p, *p.add(1), *p.add(2)] }
    }
}

fn write_vec3(p: *mut f32, v: [f32; 3]) {
    unsafe {
        core::ptr::copy_nonoverlapping(v.as_ptr(), p, 3);
    }
}

/// # Safety
/// `world` is the binder's boxed view for this adapter call;
/// pointers are readable vec3s or null; `out` is writable.
#[allow(clippy::too_many_arguments)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_bot_trace(
    world: *mut c_void,
    start: *const f32,
    mins: *const f32,
    maxs: *const f32,
    end: *const f32,
    passent: i32,
    contentmask: i32,
    out: *mut CBotTrace,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_BOT_TRACE);
    let trace = world_mut(world).trace(
        read_vec3(start),
        read_vec3(mins),
        read_vec3(maxs),
        read_vec3(end),
        passent,
        contentmask,
    );
    unsafe { *out = CBotTrace::from(trace) };
}

/// # Safety
/// As `idt3_rs_sv_bot_trace`.
#[allow(clippy::too_many_arguments)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_bot_entity_trace(
    world: *mut c_void,
    start: *const f32,
    mins: *const f32,
    maxs: *const f32,
    end: *const f32,
    entnum: i32,
    contentmask: i32,
    out: *mut CBotTrace,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_BOT_ENTITY_TRACE);
    let trace = world_mut(world).entity_trace(
        read_vec3(start),
        read_vec3(mins),
        read_vec3(maxs),
        read_vec3(end),
        entnum,
        contentmask,
    );
    unsafe { *out = CBotTrace::from(trace) };
}

/// # Safety
/// As `idt3_rs_sv_bot_trace`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_bot_point_contents(
    world: *mut c_void,
    point: *const f32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_BOT_POINT_CONTENTS);
    world_mut(world).point_contents(read_vec3(point))
}

/// # Safety
/// As `idt3_rs_sv_bot_trace`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_bot_in_pvs(
    world: *mut c_void,
    p1: *const f32,
    p2: *const f32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_BOT_IN_PVS);
    i32::from(world_mut(world).in_pvs(read_vec3(p1), read_vec3(p2)))
}

/// # Safety
/// `buffer` is writable for `size` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_bot_bsp_entity_data(
    world: *mut c_void,
    buffer: *mut c_char,
    size: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_BOT_BSP_ENTITY_DATA);
    let data = world_mut(world).bsp_entity_data();
    let n = data.len().min(size.max(0) as usize);
    unsafe {
        core::ptr::copy_nonoverlapping(data.as_ptr(), buffer.cast::<u8>(), n);
        if n < size as usize {
            *buffer.add(n) = 0;
        }
    }
    data.len() as i32
}

/// # Safety
/// As `idt3_rs_sv_bot_trace`; outputs are writable vec3s.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_bot_model_bounds(
    world: *mut c_void,
    modelnum: i32,
    angles: *const f32,
    mins: *mut f32,
    maxs: *mut f32,
    origin: *mut f32,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_BOT_MODEL_BOUNDS);
    let (lo, hi, org) = world_mut(world).model_bounds(modelnum, read_vec3(angles));
    write_vec3(mins, lo);
    write_vec3(maxs, hi);
    write_vec3(origin, org);
}

// ---------------------------------------------------------------------
// Host entries (C to Rust). Each takes the console Engine, fills
// `out`, and returns `out.step`. The shim loops on requests and
// raises after return; console lines print shim-side in order
// before the request is performed, as C printed them inline.

fn trig(x: f64) -> (f64, f64) {
    (sin(x), cos(x))
}

fn platform_atan2(y: f64, x: f64) -> f64 {
    atan2(y, x)
}

fn lifecycle_facts(c: &CLifecycleFacts) -> LifecycleFacts {
    LifecycleFacts {
        dedicated: c.dedicated != 0,
        standalone: c.standalone != 0,
        running: c.running != 0,
        max_clients: c.max_clients,
        max_clients_modified: c.max_clients_modified != 0,
        frame_time: c.frame_time,
        milliseconds: c.milliseconds,
        checksum_rand: c.checksum_rand,
        pure: c.pure != 0,
        bot_enable: c.bot_enable != 0,
        killserver: c.killserver,
        error_entered: c.error_entered != 0,
        trig,
        atan2: platform_atan2,
        real_time: c.real_time,
        real_time_fields: c.real_time_fields,
        harness_seed: c.harness_seed,
    }
}

/// Fills `out` from one settled entry: console lines into the
/// arena, the request (if any) into the code/text/number
/// fields. The cvar mirror settles in the caller, after this.
fn fill_answer(
    host: &mut Host,
    out: *mut CAnswer,
    step: Step,
    console: Vec<server::lobby::Line>,
    value: Option<i32>,
) -> i32 {
    host.arena.clear();
    host.lines.clear();
    for line in &console {
        let start = host.arena.len() as i32;
        host.arena.extend_from_slice(&line.text);
        let end = host.arena.len() as i32;
        host.arena.push(0);
        host.lines.push(CLine {
            developer: i32::from(line.developer),
            start,
            end,
        });
    }
    let mut answer = CAnswer {
        arena: host.arena.as_ptr(),
        lines: host.lines.as_ptr(),
        line_count: host.lines.len() as i32,
        ..CAnswer::default()
    };
    let mut text: Vec<u8> = Vec::new();
    match step {
        Step::Done => {
            if let Some(value) = value {
                answer.step = STEP_VALUE;
                answer.value = value;
            }
        }
        Step::Request(req) => {
            answer.step = STEP_REQUEST;
            match req {
                EngineRequest::ClientMapLoading => answer.request = request::CLIENT_MAP_LOADING,
                EngineRequest::ClientShutdownAll => answer.request = request::CLIENT_SHUTDOWN_ALL,
                EngineRequest::FsRestart { checksum_feed } => {
                    answer.request = request::FS_RESTART;
                    answer.number = checksum_feed;
                }
                EngineRequest::CmLoadMap { map } => {
                    answer.request = request::CM_LOAD_MAP;
                    host.pending_map = map.clone();
                    text = map;
                }
                EngineRequest::HunkClear => answer.request = request::HUNK_CLEAR,
                EngineRequest::HunkSetMark => answer.request = request::HUNK_SET_MARK,
                EngineRequest::ObserverSetup => answer.request = request::OBSERVER_SETUP,
                EngineRequest::JoinMulticast => answer.request = request::JOIN_MULTICAST,
                EngineRequest::LeaveMulticast => answer.request = request::LEAVE_MULTICAST,
                EngineRequest::MasterShutdown => answer.request = request::MASTER_SHUTDOWN,
                EngineRequest::ClientDisconnect => answer.request = request::CLIENT_DISCONNECT,
                EngineRequest::RunCommand {
                    redirect: redir,
                    command,
                } => {
                    answer.request = request::RUN_COMMAND;
                    text = command;
                    match redir {
                        Redirect::None => {}
                        Redirect::Packet(to) => {
                            answer.redirect = redirect::PACKET;
                            answer.redirect_peer = address_peer(&to);
                        }
                    }
                }
                EngineRequest::Shutdown(message) => {
                    answer.request = request::SHUTDOWN;
                    text = message;
                }
                EngineRequest::Spawn { map, order, kind } => {
                    answer.request = request::SPAWN;
                    text = map;
                    let mut bits = 0i32;
                    if order.single_player {
                        bits |= 1;
                    }
                    if order.cheats {
                        bits |= 2;
                    }
                    if order.kick_bots {
                        bits |= 4;
                    }
                    if order.gametype.is_some() {
                        bits |= 8;
                    }
                    let kind = match kind {
                        SpawnKind::Ordered => 0,
                        SpawnKind::Respawn => 1,
                    };
                    answer.number = kind | (bits << 8) | (order.gametype.unwrap_or(0) << 16);
                }
                EngineRequest::MapRestart { delay } => {
                    answer.request = request::MAP_RESTART;
                    answer.number = delay;
                }
                EngineRequest::RaiseDrop(message) => {
                    answer.request = request::RAISE_DROP;
                    text = message.into_bytes();
                }
                EngineRequest::RaiseFatal(message) => {
                    answer.request = request::RAISE_FATAL;
                    text = message.into_bytes();
                }
            }
        }
    }
    host.text = terminated(&text);
    answer.text = host.text.as_ptr().cast();
    let step = answer.step;
    unsafe { *out = answer };
    step
}

fn lines_of(console: Vec<Vec<u8>>) -> Vec<server::lobby::Line> {
    console
        .into_iter()
        .map(|text| server::lobby::Line {
            developer: false,
            text,
        })
        .collect()
}

fn fault_step(fault: runtime::Fault) -> Step {
    match fault {
        runtime::Fault::Drop(message) => Step::Request(EngineRequest::RaiseDrop(message)),
        runtime::Fault::Fatal(message) => Step::Request(EngineRequest::RaiseFatal(message)),
    }
}

/// The host inside the console Engine, created on first
/// entry if `SV_Init` was somehow skipped (the shim calls
/// init first; a hostless entry is a shim bug the answer
/// names rather than a null deref).
fn host_of(e: &mut ConsoleEngine) -> Option<&mut Host> {
    e.host_mut()
}

fn no_host(out: *mut CAnswer) -> i32 {
    let mut answer = CAnswer {
        step: STEP_REQUEST,
        request: request::RAISE_FATAL,
        ..CAnswer::default()
    };
    answer.text = c"SV host entry before SV_Init".as_ptr();
    unsafe { *out = answer };
    STEP_REQUEST
}

/// `SV_Init`: creates the host inside the console Engine (taking
/// its console), registers operator commands, registers cvars.
/// The shim calls `idt3_c_bot_init` after this returns, in C's
/// order (bot cvars first, sv_init.c:824-828), then performs the
/// `rehashbans` request.
///
/// # Safety
/// `e` came from `idt3_rs_console_new`; `facts`/`out` valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_host_init(
    e: *mut ConsoleEngine,
    facts: *const CLifecycleFacts,
    out: *mut CAnswer,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_HOST_INIT);
    let e = unsafe { &mut *e };
    if e.host_mut().is_none() {
        let console = e.take_console();
        let mut host = ServerHost::new(CEngine::default(), QvmGame::empty());
        // The live host does not record traps; the recording
        // is a dry-run/test surface and grows without bound.
        host.set_record_traps(false);
        host.set_console(console);
        e.install_host(Box::new(Host {
            host,
            arena: Vec::new(),
            lines: Vec::new(),
            text: Vec::new(),
            pending_map: Vec::new(),
        }));
    }
    let facts = lifecycle_facts(unsafe { &*facts });
    let host = host_of(e).expect("installed above");
    let outcome = host.host.init(&facts);
    let step = fill_answer(host, out, outcome.step, lines_of(outcome.console), None);
    e.settle();
    step
}

/// `SV_Shutdown(finalmsg)`.
///
/// # Safety
/// As `idt3_rs_sv_host_init`; `message` is a C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_host_shutdown(
    e: *mut ConsoleEngine,
    message: *const c_char,
    facts: *const CLifecycleFacts,
    out: *mut CAnswer,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_HOST_SHUTDOWN);
    let e = unsafe { &mut *e };
    let Some(host) = host_of(e) else {
        return no_host(out);
    };
    let facts = lifecycle_facts(unsafe { &*facts });
    let outcome = host.host.shutdown(unsafe { c_bytes(message) }, &facts);
    let step = fill_answer(host, out, outcome.step, lines_of(outcome.console), None);
    e.settle();
    step
}

/// `SV_Frame(msec)`.
///
/// # Safety
/// As `idt3_rs_sv_host_init`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_host_frame(
    e: *mut ConsoleEngine,
    msec: i32,
    external: *const CFrameExternal,
    out: *mut CAnswer,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_HOST_FRAME);
    let e = unsafe { &mut *e };
    let Some(host) = host_of(e) else {
        return no_host(out);
    };
    let ext = unsafe { &*external };
    let frame_ext = FrameExternal {
        dedicated: ext.dedicated,
        cl_paused: ext.cl_paused != 0,
        heartbeat_public: ext.heartbeat_public != 0,
        masters: ext.masters[..(ext.master_count.max(0) as usize).min(5)]
            .iter()
            .map(CPeer::peer)
            .collect(),
        master_names: ext.master_names[..(ext.master_count.max(0) as usize).min(5)]
            .iter()
            .map(|name| unsafe { c_bytes(*name) }.to_vec())
            .collect(),
        heartbeat_message: unsafe { c_bytes(ext.heartbeat_message) }.to_vec(),
        serverinfo: (!ext.serverinfo.is_null())
            .then(|| unsafe { c_bytes(ext.serverinfo) }.to_vec()),
        systeminfo: (!ext.systeminfo.is_null())
            .then(|| unsafe { c_bytes(ext.systeminfo) }.to_vec()),
    };
    // Gated VM perf series (stress-rail S4): the gate rides
    // the frame externals; totals drain after the frame into
    // the C accumulator Com_Frame emits. Qagame work between
    // frames (packet, resume) accumulates and reports here.
    host.host.set_game_perf(ext.perf_series != 0, perf_now_ms);
    let (step, console) = match host.host.frame_entry(msec, &frame_ext) {
        Ok(outcome) => (outcome.step, outcome.console),
        Err(fault) => (fault_step(fault), Vec::new()),
    };
    if ext.perf_series != 0 {
        let perf = host.host.take_game_perf();
        unsafe {
            idt3_c_vm_perf_add_qagame(
                perf.instructions as i64,
                perf.traps as i64,
                (perf.guest_ms * 1000.0) as i64,
                (perf.trap_ms * 1000.0) as i64,
            )
        };
    }
    let step = fill_answer(host, out, step, console, None);
    e.settle();
    step
}

/// `SV_FrameMsec`; answer is `STEP_VALUE`.
///
/// # Safety
/// As `idt3_rs_sv_host_init`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_host_frame_msec(
    e: *mut ConsoleEngine,
    out: *mut CAnswer,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_HOST_FRAME_MSEC);
    let e = unsafe { &mut *e };
    let Some(host) = host_of(e) else {
        // Before SV_Init, sv_fps is null and C answers 1.
        let answer = CAnswer {
            step: STEP_VALUE,
            value: 1,
            ..CAnswer::default()
        };
        unsafe { *out = answer };
        return STEP_VALUE;
    };
    let value = host.host.frame_msec_entry();
    fill_answer(host, out, Step::Done, Vec::new(), Some(value))
}

/// `SV_PacketEvent(from, msg)`: `packet` is the datagram bytes
/// (`msg->data[..cursize]`); the draw is `idt3_c_ref_rand`, the
/// existing seam.
///
/// # Safety
/// As `idt3_rs_sv_host_init`; `packet` readable for `length`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_host_packet_event(
    e: *mut ConsoleEngine,
    from: *const CPeer,
    packet: *const u8,
    length: i32,
    external: *const CPacketExternal,
    out: *mut CAnswer,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_HOST_PACKET_EVENT);
    let e = unsafe { &mut *e };
    let Some(host) = host_of(e) else {
        return no_host(out);
    };
    let ext = unsafe { &*external };
    // Build-constant pak directories: the game dir the shim
    // named, leaked once per distinct value is not needed —
    // the two product values are matched to statics, anything
    // else is a shim bug answered as the base game.
    let game_dir: &'static [u8] = match unsafe { c_bytes(ext.game_dir) } {
        b"missionpack" => b"missionpack",
        // BASEGAME passes through as itself. Substituting the
        // content pack's directory here made product download
        // judgment refuse baseoa/pak0..8 instead of baseq3/pak0..8
        // (M6 audit punch, fixed M7.1).
        _ => b"baseq3",
    };
    let mission_paks = if ext.mission_dir.is_null() {
        None
    } else {
        Some((
            b"missionpack" as &'static [u8],
            ext.mission_paks.max(0) as usize,
        ))
    };
    let packet_ext = PacketExternal {
        clock_ms: ext.clock,
        from_text: unsafe { c_bytes(ext.from_text) }.to_vec(),
        from_lan: ext.from_lan != 0,
        from_local: ext.from_local != 0,
        dedicated: ext.dedicated,
        authorize: (ext.authorize.state != 0).then(|| AuthorizeExternal {
            standalone: ext.authorize.standalone != 0,
            server: (ext.authorize.state == 1 || ext.authorize.state == 2)
                .then(|| ext.authorize.server.peer()),
        }),
        purity_game: (ext.purity_present != 0).then_some((ext.purity_game[0], ext.purity_game[1])),
        game_dir,
        game_paks: ext.game_paks.max(0) as usize,
        mission_paks,
    };
    let from = unsafe { &*from }.peer();
    let packet = unsafe { core::slice::from_raw_parts(packet, length.max(0) as usize) };
    let mut draw = || unsafe { idt3_c_ref_rand() };
    let (step, console) = match host.host.packet_entry(from, packet, &packet_ext, &mut draw) {
        Ok(outcome) => (outcome.step, outcome.console),
        Err(fault) => (fault_step(fault), Vec::new()),
    };
    let step = fill_answer(host, out, step, console, None);
    e.settle();
    step
}

/// `SV_SendQueuedPackets`; answer is `STEP_VALUE` (timeVal) or a
/// raise request when a transmit faults (the plain return could
/// not carry it, M3.6 flag; the answer shape can).
///
/// # Safety
/// As `idt3_rs_sv_host_init`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_host_send_queued(
    e: *mut ConsoleEngine,
    out: *mut CAnswer,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_HOST_SEND_QUEUED);
    let e = unsafe { &mut *e };
    let Some(host) = host_of(e) else {
        // Before SV_Init this entry is inert: C read zeroed
        // state and answered 0 (the console fallback reaches
        // game_command during config exec).
        let answer = CAnswer {
            step: STEP_VALUE,
            value: 0,
            ..CAnswer::default()
        };
        unsafe { *out = answer };
        return STEP_VALUE;
    };
    let (step, console, value) = match host.host.send_queued_entry() {
        Ok(outcome) => (outcome.step, outcome.console, Some(outcome.time_val)),
        Err(fault) => (fault_step(fault), Vec::new(), None),
    };
    let step = fill_answer(host, out, step, console, value);
    e.settle();
    step
}

/// `SV_GameCommand`: the line is the console's current tokens;
/// answer is `STEP_VALUE` (claimed) or a raise request.
///
/// # Safety
/// As `idt3_rs_sv_host_init`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_host_game_command(
    e: *mut ConsoleEngine,
    out: *mut CAnswer,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_HOST_GAME_COMMAND);
    let e = unsafe { &mut *e };
    let Some(host) = host_of(e) else {
        // Before SV_Init this entry is inert: C read zeroed
        // state and answered 0 (the console fallback reaches
        // game_command during config exec).
        let answer = CAnswer {
            step: STEP_VALUE,
            value: 0,
            ..CAnswer::default()
        };
        unsafe { *out = answer };
        return STEP_VALUE;
    };
    let (step, value) = match host.host.game_command_entry() {
        Ok(claimed) => (Step::Done, Some(i32::from(claimed))),
        Err(fault) => (fault_step(fault), None),
    };
    let step = fill_answer(host, out, step, Vec::new(), value);
    e.settle();
    step
}

/// `SV_ShutdownGameProgs`.
///
/// # Safety
/// As `idt3_rs_sv_host_init`.
#[unsafe(no_mangle)]
#[rustfmt::skip]
pub unsafe extern "C" fn idt3_rs_sv_host_shutdown_game_progs(e: *mut ConsoleEngine, out: *mut CAnswer) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_HOST_SHUTDOWN_GAME_PROGS);
    let e = unsafe { &mut *e };
    let Some(host) = host_of(e) else {
        let answer = CAnswer::default();
        unsafe { *out = answer };
        return STEP_DONE;
    };
    let outcome = host.host.shutdown_game_progs();
    let step = fill_answer(host, out, outcome.step, lines_of(outcome.console), None);
    e.settle();
    step
}

/// Loads the collision space from the pending map's BSP
/// bytes through the FS service, as the shim's `CM_LoadMap`
/// just loaded the same bytes into `CM_RustWorld`.
fn load_space(host: &mut Host) {
    let mut name = alloc::vec![];
    name.extend_from_slice(b"maps/");
    name.extend_from_slice(&host.pending_map);
    name.extend_from_slice(b".bsp");
    let mut engine = CEngine::default();
    let Some((file, len)) = engine.fs_open_read(&name) else {
        return;
    };
    let mut bytes = alloc::vec![0u8; len];
    let read = engine.fs_read(file, &mut bytes);
    bytes.truncate(read.max(0) as usize);
    engine.fs_close(file);
    let mut space = server::Space::default();
    if space
        .load(&bytes, &mut collision::Scratch::default())
        .is_ok()
    {
        host.host.set_space(space);
    }
}

/// Continue the pending sequence after the shim performed a
/// request. `Spawn`/`Shutdown`/`MapRestart` requests come back
/// through this same entry as re-entries (kinds 3-5), after the
/// entry that asked for them unwound; operator commands ride
/// kind 6.
///
/// # Safety
/// As `idt3_rs_sv_host_init`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_host_resume(
    e: *mut ConsoleEngine,
    result: *const CResume,
    out: *mut CAnswer,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_HOST_RESUME);
    let e = unsafe { &mut *e };
    let pending_operator = e.take_pending_operator();
    let Some(host) = host_of(e) else {
        return no_host(out);
    };
    let result = unsafe { &*result };
    let (step, console) = match result.kind {
        0 => {
            let outcome = host.host.resume(ResumeResult::Completed);
            (outcome.step, lines_of(outcome.console))
        }
        1 => {
            load_space(host);
            let outcome = host.host.resume(ResumeResult::MapLoaded {
                checksum: result.checksum,
                entity_string: unsafe { c_bytes(result.entity_string) }.to_vec(),
            });
            (outcome.step, lines_of(outcome.console))
        }
        2 => {
            let outcome = host.host.resume(ResumeResult::Failed(
                unsafe { c_bytes(result.text) }.to_vec(),
            ));
            (outcome.step, lines_of(outcome.console))
        }
        3 => {
            let facts = lifecycle_facts(unsafe { &*result.facts });
            let kind = if result.number & 1 != 0 {
                SpawnKind::Respawn
            } else {
                SpawnKind::Ordered
            };
            let bits = (result.number >> 8) & 0xff;
            let order = server::MapOrder {
                single_player: bits & 1 != 0,
                cheats: bits & 2 != 0,
                kick_bots: bits & 4 != 0,
                gametype: (bits & 8 != 0).then_some(result.number >> 16),
            };
            let outcome = host
                .host
                .spawn(unsafe { c_bytes(result.text) }, order, kind, &facts);
            (outcome.step, lines_of(outcome.console))
        }
        4 => {
            let facts = lifecycle_facts(unsafe { &*result.facts });
            let outcome = host.host.map_restart(result.number, &facts);
            (outcome.step, lines_of(outcome.console))
        }
        5 => {
            let facts = lifecycle_facts(unsafe { &*result.facts });
            let outcome = host.host.shutdown(unsafe { c_bytes(result.text) }, &facts);
            (outcome.step, lines_of(outcome.console))
        }
        6 => {
            let op = pending_operator.unwrap_or(usize::MAX);
            let ext = unsafe { &*result.operator };
            let authorize = match ext.authorize.state {
                1 => AuthorizeAddress::Cached(ext.authorize.server.peer()),
                2 => AuthorizeAddress::Resolved(ext.authorize.server.peer()),
                3 => AuthorizeAddress::ResolveFailed,
                _ => AuthorizeAddress::Bad,
            };
            let operator_ext = OperatorExternal {
                same_frame: ext.same_frame != 0,
                changed: ext.changed != 0,
                authorize,
            };
            match host.host.operator_entry(op, &operator_ext) {
                Ok(outcome) => (outcome.step, outcome.console),
                Err(fault) => (fault_step(fault), Vec::new()),
            }
        }
        _ => (
            Step::Request(EngineRequest::RaiseFatal(alloc::string::String::from(
                "SV_Resume: unknown resume kind",
            ))),
            Vec::new(),
        ),
    };
    let step = fill_answer(host, out, step, console, None);
    e.settle();
    step
}
