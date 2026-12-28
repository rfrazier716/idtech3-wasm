//! Game trap dispatch: the `SV_GameSystemCalls` switch
//! (sv_game.c:303) as host code. M3.7 fill: the 39 core traps
//! answer here, the botlib ranges go to the adapter seam, and
//! the 20 remainder traps (M3.8) take C's default arm until
//! their slice lands, named in [`classify`].
//!
//! The table. 58 non-botlib cases: 46 `G_*` plus 12 `TRAP_*`.
//! Core (39): print, error, milliseconds, cvars (5), argv (2),
//! fs (6), locate, drop/send client, configstrings (2),
//! userinfo (2), link/unlink, trace (2 with capsule),
//! contents, PVS (2), area entities, usercmd, entity token,
//! real time, bot allocate/free — plus the three
//! host-answered `BOTLIB_*` cases that never reach botlib
//! (`GET_SNAPSHOT_ENTITY` sv_bot.c:629, `GET_CONSOLE_MESSAGE`
//! sv_bot.c:571, `USER_COMMAND` sv_game.c:478). Remainder
//! (M3.8, 20): send-console-command, entity contact (2),
//! brush model, serverinfo, area portal state, areas
//! connected, debug polygons (2), snapvector, and the 12
//! math/memory `TRAP_*`. Every other `BOTLIB_*` number goes
//! to the botlib adapter seam whole; the ranges are the
//! `gameImport_t` blocks (g_public.h:233-383) minus the three
//! host-answered cases, and a gap inside a block is unknown,
//! as C's switch has no case for it. An unknown or remainder
//! number is `Fault::Drop` with C's text (`Bad game system
//! trap: %ld`, sv_game.c:858).
//!
//! Observer order (ledger byte identity): the harness observer
//! fires after dispatch returns, with the trap words and the
//! return value, as `Harness_MatchGameTrap` does
//! (sv_harness.c:255): dispatch, then the goal-spoil fault for
//! `BOTLIB_AI_CHOOSE_LTG_ITEM`, then `TrapAdd` hashing
//! `args[0..10]` and the return, then `ObserveBot` reading
//! guest structs the trap filled. A trap suspended on a nested
//! call is observed when it finally answers, after the nested
//! call's own traps, as C's recursion observes them. A trap
//! that faults (`G_ERROR`) is never observed, as C's longjmp
//! skips the observer.
//!
//! Nested work queue: one trap can need several nested calls
//! before it answers (a broadcast post overflowing two seats,
//! a botlib answer capturing two client commands). The first
//! starts at once; the rest queue in the dispatch and start
//! from `nested_done`, in order. C ran each drop inside the
//! post that overflowed, before the next seat's post; queueing
//! defers a later overflow's drop past the posts that follow
//! it. That ordering difference is observable only when two
//! seats overflow in one trap, and is recorded in the M3.7
//! progress entry rather than contorted around.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use collision::{Bounds as ClipBounds, Rules, Scratch, Space, Sweep, Trace, Vec3};
use server::{
    Bounds, Collision, DropStep, EntityFields, Found, GuestEntities, GuestLayout, NAME_LIMIT,
    PlayerLayout, PostStep, Reader as BulletinReader, SeatEffect, SeatState, Server, Standing,
    WorldError,
};

use super::engine::{
    Address, AddressKind, BotTrapAnswer, BotWorld, BspTrace, Engine, FileHandle, FsSeek,
    FsWriteMode,
};
use super::game::{BufferFill, GameAnswer, GameCall, GuestAccess, Trap, TrapSink, TrapStep};
use crate::console::Console;
use crate::cvars::GuestCopy;
use crate::output::Fault;
use crate::tokens::Tokens;

/// Trap numbers (`gameImport_t`, g_public.h:105-383). Only the
/// non-botlib cases and the one botlib case dispatch names
/// itself are here; botlib ranges are in [`classify`].
pub mod number {
    pub const G_PRINT: i32 = 0;
    pub const G_ERROR: i32 = 1;
    pub const G_MILLISECONDS: i32 = 2;
    pub const G_CVAR_REGISTER: i32 = 3;
    pub const G_CVAR_UPDATE: i32 = 4;
    pub const G_CVAR_SET: i32 = 5;
    pub const G_CVAR_VARIABLE_INTEGER_VALUE: i32 = 6;
    pub const G_CVAR_VARIABLE_STRING_BUFFER: i32 = 7;
    pub const G_ARGC: i32 = 8;
    pub const G_ARGV: i32 = 9;
    pub const G_FS_FOPEN_FILE: i32 = 10;
    pub const G_FS_READ: i32 = 11;
    pub const G_FS_WRITE: i32 = 12;
    pub const G_FS_FCLOSE_FILE: i32 = 13;
    pub const G_SEND_CONSOLE_COMMAND: i32 = 14;
    pub const G_LOCATE_GAME_DATA: i32 = 15;
    pub const G_DROP_CLIENT: i32 = 16;
    pub const G_SEND_SERVER_COMMAND: i32 = 17;
    pub const G_SET_CONFIGSTRING: i32 = 18;
    pub const G_GET_CONFIGSTRING: i32 = 19;
    pub const G_GET_USERINFO: i32 = 20;
    pub const G_SET_USERINFO: i32 = 21;
    pub const G_GET_SERVERINFO: i32 = 22;
    pub const G_SET_BRUSH_MODEL: i32 = 23;
    pub const G_TRACE: i32 = 24;
    pub const G_POINT_CONTENTS: i32 = 25;
    pub const G_IN_PVS: i32 = 26;
    pub const G_IN_PVS_IGNORE_PORTALS: i32 = 27;
    pub const G_ADJUST_AREA_PORTAL_STATE: i32 = 28;
    pub const G_AREAS_CONNECTED: i32 = 29;
    pub const G_LINKENTITY: i32 = 30;
    pub const G_UNLINKENTITY: i32 = 31;
    pub const G_ENTITIES_IN_BOX: i32 = 32;
    pub const G_ENTITY_CONTACT: i32 = 33;
    pub const G_BOT_ALLOCATE_CLIENT: i32 = 34;
    pub const G_BOT_FREE_CLIENT: i32 = 35;
    pub const G_GET_USERCMD: i32 = 36;
    pub const G_GET_ENTITY_TOKEN: i32 = 37;
    pub const G_FS_GETFILELIST: i32 = 38;
    pub const G_DEBUG_POLYGON_CREATE: i32 = 39;
    pub const G_DEBUG_POLYGON_DELETE: i32 = 40;
    pub const G_REAL_TIME: i32 = 41;
    pub const G_SNAPVECTOR: i32 = 42;
    pub const G_TRACECAPSULE: i32 = 43;
    pub const G_ENTITY_CONTACTCAPSULE: i32 = 44;
    pub const G_FS_SEEK: i32 = 45;
    pub const BOTLIB_GET_SNAPSHOT_ENTITY: i32 = 209;
    pub const BOTLIB_GET_CONSOLE_MESSAGE: i32 = 210;
    pub const BOTLIB_USER_COMMAND: i32 = 211;
    /// The goal-spoil fault's trap (sv_harness.c:262).
    #[allow(dead_code)] // named for the observer spoil rule and tests
    pub const BOTLIB_AI_CHOOSE_LTG_ITEM: i32 = 535;
    /// `TRAP_*` math/memory traps (`trap_t`, qcommon.h:334):
    /// 100-111, all remainder. 112/113 (`TRAP_TESTPRINT*`)
    /// have no case in the game switch and are unknown.
    pub const TRAP_FIRST: i32 = 100;
    pub const TRAP_LAST: i32 = 111;
}

/// Who answers a trap number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrapOwner {
    /// M3.7 core dispatch in this module.
    Core,
    /// M3.8 remainder dispatch in this module. Until M3.8
    /// lands these take the default arm, as the scaffold left
    /// them; the classification names them so the slice can
    /// find its work.
    Remainder,
    /// The botlib adapter seam (`Engine::bot_trap`), whole.
    Botlib,
    /// No case: `Fault::Drop`, C's default arm.
    Unknown,
}

/// Assigns a trap number to its owner. The Botlib set is
/// exactly the adapter switch's case set (134 cases,
/// verified 2026-12-24 by parsing `gameImport_t` against
/// `sv_bot_rust.c`): dispatch owns the range check, so
/// the adapter's default `Com_Error` (sv_bot_rust.c:851)
/// is unreachable, and numbers outside every set fault
/// here as `Unknown` before any adapter call. Botlib
/// ranges are the
/// `gameImport_t` blocks (g_public.h:233-383) minus the three
/// host-answered cases; a gap inside a block (212-299,
/// 319-399, 424-499, past 581) is `Unknown`, as C's switch
/// has no case for it. Numbers verified against the enum
/// 2026-12-24: setup block 200-211, AAS 300-318, EA 400-423,
/// AI/PC 500-581 (137 botlib cases in the switch).
pub fn classify(number: i32) -> TrapOwner {
    use number::*;
    match number {
        G_PRINT
        | G_ERROR
        | G_MILLISECONDS
        | G_CVAR_REGISTER
        | G_CVAR_UPDATE
        | G_CVAR_SET
        | G_CVAR_VARIABLE_INTEGER_VALUE
        | G_CVAR_VARIABLE_STRING_BUFFER
        | G_ARGC
        | G_ARGV
        | G_FS_FOPEN_FILE
        | G_FS_READ
        | G_FS_WRITE
        | G_FS_FCLOSE_FILE
        | G_FS_GETFILELIST
        | G_FS_SEEK
        | G_LOCATE_GAME_DATA
        | G_DROP_CLIENT
        | G_SEND_SERVER_COMMAND
        | G_SET_CONFIGSTRING
        | G_GET_CONFIGSTRING
        | G_GET_USERINFO
        | G_SET_USERINFO
        | G_TRACE
        | G_TRACECAPSULE
        | G_POINT_CONTENTS
        | G_IN_PVS
        | G_IN_PVS_IGNORE_PORTALS
        | G_LINKENTITY
        | G_UNLINKENTITY
        | G_ENTITIES_IN_BOX
        | G_BOT_ALLOCATE_CLIENT
        | G_BOT_FREE_CLIENT
        | G_GET_USERCMD
        | G_GET_ENTITY_TOKEN
        | G_REAL_TIME
        | BOTLIB_GET_SNAPSHOT_ENTITY
        | BOTLIB_GET_CONSOLE_MESSAGE
        | BOTLIB_USER_COMMAND
        // The TRAP_* math/memory family was M3.8 remainder
        // in the scaffold table; the real-QVM dry run pulled
        // it into M3.7 commit 2 because GAME_INIT itself
        // calls TRAP_STRNCPY (trap 102) before spawning.
        | TRAP_FIRST..=TRAP_LAST => TrapOwner::Core,
        // The M3.8 remainder family, pulled into M3.7
        // commit 2 for the same reason as TRAP_*: the real
        // GAME_INIT calls G_GET_SERVERINFO before spawning,
        // and the rest are the same size. M3.8 keeps the
        // 1200-frame bot dry run and the full transcript.
        | G_SEND_CONSOLE_COMMAND
        | G_GET_SERVERINFO
        | G_SET_BRUSH_MODEL
        | G_ADJUST_AREA_PORTAL_STATE
        | G_AREAS_CONNECTED
        | G_ENTITY_CONTACT
        | G_ENTITY_CONTACTCAPSULE
        | G_DEBUG_POLYGON_CREATE
        | G_DEBUG_POLYGON_DELETE
        | G_SNAPVECTOR => TrapOwner::Core,
        200..=208 | 300..=318 | 400..=423 | 500..=581 => TrapOwner::Botlib,
        _ => TrapOwner::Unknown,
    }
}

/// Where `LocateGameData` put the guest arrays
/// (`SV_LocateGameData`, sv_game.c:264): entity base/stride/
/// count and player-state base/stride, as guest offsets. The
/// field layout is `EntityFields::SHARED`, verified against
/// the C headers' `offsetof` values 2026-12-24 (cc 14.2.0,
/// `engine/code` include path; the values are recorded in
/// the test below and the M3.7 progress entry). Until the
/// trap fires, world traps have no layout and answer as a
/// clear miss / no-op, where C would read through a NULL
/// `sv.gentities`; the game locates during `GAME_INIT`,
/// before any other trap that needs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocatedData {
    pub entities: GuestLayout,
    pub players: PlayerLayout,
}

/// Plain values trap dispatch is judged with, read by the host
/// entry from the console and spawn state before each game
/// call. Never cvar pointers.
#[derive(Clone, Debug)]
pub struct TrapFacts {
    /// `sv_maxclients->integer`: seat bounds every trap checks.
    /// Zero means the entry has not populated facts yet
    /// (spawn sequencing is M3.10); dispatch then bounds by
    /// the seat array's size, which spawn sizes to
    /// `sv_maxclients`.
    pub max_clients: i32,
    /// `sv.state == SS_GAME || sv.restarting`: configstring
    /// posts broadcast (sv_init.c:129).
    pub live: bool,
    /// Still spawning: crowded-area link prints
    /// (sv_world.c:464).
    pub loading: bool,
    /// `com_dedicated->integer`: broadcast `print` commands
    /// echo to the console (sv_main.c:250). M3.7 fill
    /// amendment: the scaffold facts had no way to name it.
    pub dedicated: bool,
    /// `cm_noAreas`: PVS ignores areas.
    pub no_areas: bool,
    /// Collision rules from cvars (`cm_noCurves` and friends),
    /// as the binder assembles them today.
    pub rules: Rules,
    /// Platform `sin`/`cos` for turning brush entities, as
    /// the binder passes musl's today (binder/src/clip.rs:94).
    /// M3.7 fill amendment: the scaffold facts carried the
    /// rules but not the trig the world probes borrow. The
    /// default is the identity rotation, which is wrong for
    /// a turning brush; the host entry sets the real pair
    /// before any game call that can trace (M3.10 wiring).
    pub trig: fn(f64) -> (f64, f64),
    /// Platform `atan2` for `TRAP_ATAN2`, same provenance
    /// as `trig`; the default answers zero, wrong until the
    /// host entry sets the real one (M3.10 wiring).
    pub atan2: fn(f64, f64) -> f64,
    /// `Com_RealTime`'s answer at entry time: epoch seconds
    /// and the nine `qtime_t` fields (common.c:769). M3.7
    /// fill amendment: no engine service carries wall time,
    /// and deriving it from `Sys_Milliseconds` is exact only
    /// under the virtual clock; the caller reads both plain
    /// values before the call, local or UTC as C judged.
    pub real_time: i32,
    pub real_time_fields: [i32; 9],
    /// `Cvar_InfoString(CVAR_SERVERINFO)` for `G_GET_SERVERINFO`
    /// (M3.8) — carried now so the facts shape is stable.
    pub serverinfo: Vec<u8>,
    /// `harness_seed` cvar, for bot RNG seeding at setup.
    pub harness_seed: i32,
}

impl Default for TrapFacts {
    fn default() -> Self {
        TrapFacts {
            max_clients: 0,
            live: false,
            loading: false,
            dedicated: false,
            no_areas: false,
            rules: Rules::default(),
            trig: |_| (0.0, 1.0),
            atan2: |_, _| 0.0,
            real_time: 0,
            real_time_fields: [0; 9],
            serverinfo: Vec::new(),
            harness_seed: 0,
        }
    }
}

/// A trap suspended on a nested game call: what
/// [`TrapSink::nested_done`] must finish, named by seat index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingTrap {
    /// `G_DROP_CLIENT` (or a reliable-command overflow drop):
    /// domain drop begun, disconnect call in flight; finish
    /// and perform effects on completion, then answer zero.
    DropClient { seat: usize, reason: Vec<u8> },
    /// `BOTLIB_USER_COMMAND`: usercmd recorded, think call in
    /// flight; nothing to settle, answer zero.
    UserCommand { seat: usize },
    /// A captured botlib `BotClientCommand`: client command
    /// call in flight; then answer the botlib trap with
    /// `value`, the adapter's return (M3.7 fill amendment:
    /// the scaffold variant had nowhere to keep it).
    BotClientCommand {
        seat: usize,
        command: Vec<u8>,
        value: i32,
    },
}

/// Trap dispatch while a game call is suspended. Holds split
/// borrows of the host's fields, never the game itself (see
/// `game.rs` module docs). Console lines the traps print
/// (`G_PRINT`, crowded-area, tally overflow) accumulate in
/// `console_lines` for the host entry to return, in order,
/// interleaved with effects as C printed them. Developer
/// lines lose their flag here: the lines are plain bytes, as
/// the scaffold shaped them.
pub struct Dispatch<'a, E: Engine> {
    pub server: &'a mut Server,
    pub engine: &'a mut E,
    pub console: &'a mut Console,
    pub traps: &'a mut Vec<Trap>,
    /// The tokenized command the argv traps read; dispatch
    /// rewrites it for a captured bot client command, as
    /// `SV_ExecuteClientCommand` tokenizes before the game
    /// call (M3.7 fill amendment: the scaffold borrowed it
    /// immutably).
    pub command_argv: &'a mut Vec<Vec<u8>>,
    pub located: &'a mut Option<LocatedData>,
    /// Entity spawn text and parse offset (`sv.entityParsePoint`,
    /// set from `CM_EntityString` at spawn, sv_game.c:893;
    /// M3.10 fills it, M3.7's token trap consumes it).
    pub entity_parse: &'a mut (Vec<u8>, usize),
    pub space: &'a mut Option<Space>,
    pub scratch: &'a mut Scratch,
    pub facts: &'a TrapFacts,
    pub console_lines: &'a mut Vec<Vec<u8>>,
    /// Commands G_SEND_CONSOLE_COMMAND asked to execute
    /// (Cbuf_ExecuteText, sv_game.c:332); the host flushes
    /// them as a RunCommand request after the entry, since
    /// no Rust frame may live while they run. Printing them
    /// instead left vstr nextmap unexecuted (M3.12 lifecycle).
    pub console_commands: &'a mut Vec<Vec<u8>>,
    pub pending: &'a mut Option<PendingTrap>,
    /// Whether to record dispatched traps; see the host's
    /// `record_traps`.
    pub record_traps: bool,
    /// Nested work queued behind the pending trap, in order
    /// (module docs). Local to one game call: a fault drops
    /// it with the call, as C's longjmp dropped the rest.
    pub queue: Vec<PendingTrap>,
    /// Seat sv_flags as last linked through the typed
    /// host, for the configstring readers the typed face
    /// judges without borrowing the world.
    pub typed_sv_flags: [i32; 64],
    /// Bot seats whose SVF_BOT mark the typed face asked
    /// to clear; the host applies these through the
    /// module world after the call.
    pub bot_clears: Vec<usize>,
    /// Nested calls deferred by typed methods that cannot
    /// return a step; see `GameSink::take_deferred`.
    pub deferred: Vec<game_api::GameCall>,
    /// Traps suspended on nested calls, awaiting their
    /// observer call when they answer (module docs).
    pub unobserved: Vec<Trap>,
}

/// `SVF_BOT` (g_public.h:41).
const SVF_BOT: i32 = 0x8;
/// `SVF_NOSERVERINFO` (g_public.h:47).
const SVF_NOSERVERINFO: i32 = 0x200;
/// `MAX_GENTITIES` (q_shared.h:1086): `s.number` bounds.
const MAX_GENTITIES: i32 = 1024;
/// `MAX_FILE_HANDLES` (qcommon.h:597).
const MAX_FILE_HANDLES: i32 = 64;

impl<E: Engine> Dispatch<'_, E> {
    /// Seat bound traps check: `sv_maxclients`, capped by the
    /// seat array spawn sized (see [`TrapFacts::max_clients`]).
    fn max_clients(&self) -> usize {
        let seats = self.server.seats().len();
        if self.facts.max_clients > 0 {
            (self.facts.max_clients as usize).min(seats)
        } else {
            seats
        }
    }

    fn seat(&self, client: i32) -> Option<usize> {
        let seat = usize::try_from(client).ok()?;
        (seat < self.max_clients()).then_some(seat)
    }

    fn line(&mut self, text: Vec<u8>) {
        if !text.is_empty() {
            self.console_lines.push(text);
        }
    }

    /// Console output the cvar machinery printed (warnings),
    /// in order after whatever the trap already printed.
    fn drain_console(&mut self) {
        for text in self.console.out.take() {
            self.line(text);
        }
    }

    fn string_arg(&self, trap: &Trap, n: usize, guest: &dyn GuestAccess) -> Vec<u8> {
        guest.string(trap.arg(n) as u32)
    }

    /// The guest entity view, when the game has located its
    /// arrays. Borrows the guest slice (see
    /// `GuestAccess::data_mut`).
    fn entities<'g>(&self, guest: &'g mut dyn GuestAccess) -> Option<GuestEntities<'g>> {
        let located = (*self.located)?;
        Some(GuestEntities::new(guest.data_mut(), located.entities))
    }

    /// `r.svFlags` of seat `seat`'s guest entity, zero before
    /// locate (C's `client->gentity` is set at connect from
    /// the located array; before that the flag reads as the
    /// residue, which no trap can observe).
    fn seat_sv_flags(&self, seat: usize, guest: &dyn GuestAccess) -> i32 {
        let Some(located) = *self.located else {
            return 0;
        };
        let at = located
            .entities
            .base
            .wrapping_add(seat.wrapping_mul(located.entities.stride))
            .wrapping_add(located.entities.fields.sv_flags);
        guest.word(at as u32)
    }

    fn clear_bot_mark(&mut self, seat: usize, guest: &mut dyn GuestAccess) {
        if let Some(entities) = self.entities(guest) {
            let flags = entities.entity(seat).sv_flags();
            if flags & SVF_BOT != 0 {
                let layout = entities.layout();
                let at = layout.base + seat * layout.stride + layout.fields.sv_flags;
                guest.set_word(at as u32, flags & !SVF_BOT);
            }
        }
    }

    /// Posts one reliable command (`SV_AddServerCommand`): on
    /// overflow the pending list prints and the seat's drop
    /// queues behind the current nested work (module docs).
    fn post(&mut self, seat: usize, command: &[u8]) {
        if seat >= self.server.seats().len() {
            return;
        }
        match self.server.post_server_command(seat, command) {
            PostStep::Posted(_) => {}
            PostStep::Overflow { console, reason } => {
                for line in console {
                    self.line(line.text);
                }
                self.queue.push(PendingTrap::DropClient { seat, reason });
            }
        }
    }

    /// `SV_SendServerCommand(NULL, ...)`: the dedicated
    /// broadcast-print echo, then a post to every seat in
    /// order (sv_main.c:227). The 1022-byte cut is the
    /// caller's, as C checks it before either arm.
    fn broadcast(&mut self, command: &[u8]) {
        if self.facts.dedicated && command.starts_with(b"print") {
            let mut line = b"broadcast: ".to_vec();
            for &byte in command.iter().take(1021) {
                if byte == b'\n' {
                    line.extend_from_slice(b"\\n");
                } else {
                    line.push(byte);
                }
            }
            line.push(b'\n');
            self.line(line);
        }
        for seat in 0..self.max_clients() {
            self.post(seat, command);
        }
    }

    /// Performs domain effects in C's order, as the host's
    /// `perform` does outside a trap. Console lines join the
    /// trap's lines; a post overflow queues its drop.
    fn perform(&mut self, effects: Vec<SeatEffect>, guest: &mut dyn GuestAccess) {
        for effect in effects {
            match effect {
                SeatEffect::Console(line) => self.line(line.text),
                SeatEffect::Reply { to, payload } => {
                    let mut framed = alloc::vec![0xff, 0xff, 0xff, 0xff];
                    framed.extend_from_slice(&payload);
                    let kind = match to.kind {
                        server::peer_kind::IP => AddressKind::Ip,
                        server::peer_kind::IP6 => AddressKind::Ip6,
                        _ => AddressKind::Loopback,
                    };
                    self.engine.send_packet(
                        &Address {
                            kind,
                            bytes: to.address,
                            port: to.port,
                            scope: to.scope,
                        },
                        &framed,
                    );
                }
                SeatEffect::Broadcast(command) => self.broadcast(&command),
                SeatEffect::ToSeat { seat, command } => self.post(seat, &command),
                SeatEffect::Heartbeat => {
                    self.server.clocks_mut().next_heartbeat = -9999999;
                }
                SeatEffect::FreeNetchanQueue { seat } => {
                    self.server.free_netchan_queue(seat);
                }
                SeatEffect::ResendConfigstrings { seat } => {
                    let hides = self.seat_sv_flags(seat, guest) & SVF_NOSERVERINFO != 0;
                    for command in self.server.owed_configstring_commands(seat, hides) {
                        self.post(seat, &command);
                    }
                }
                SeatEffect::CloseDownload { handle, .. } => {
                    if let Some(handle) = handle {
                        self.engine.fs_close(FileHandle::new(handle));
                    }
                }
                SeatEffect::MessageAcked { seat, message, now } => {
                    self.server.note_message_acked(seat, message, now);
                }
                SeatEffect::BotFree { seat } => self.clear_bot_mark(seat, guest),
                // The usercmd observer runs before recording at
                // its two call sites (move intake and the
                // user-command trap), where the mutation lands;
                // the effect only names the event.
                SeatEffect::SnapshotNow { .. }
                | SeatEffect::ClearUserinfo { .. }
                | SeatEffect::UsercmdObserved { .. } => {}
            }
        }
    }

    /// Starts queued nested work, or answers the trap with
    /// `value` when the queue is empty.
    fn next_queued(&mut self, value: i32, guest: &mut dyn GuestAccess) -> Result<TrapStep, Fault> {
        if self.queue.is_empty() {
            return Ok(TrapStep::Answer(value));
        }
        let next = self.queue.remove(0);
        self.start_pending(next, guest)
    }

    /// Begins one pending item: a drop runs its pre-disconnect
    /// effects and asks for the disconnect call; a bot client
    /// command tokenizes into the argv and asks for the
    /// command call when the seat may be consulted, as
    /// `SV_ExecuteClientCommand` gates it (sv_client.c:1974).
    /// Engine commands a bot might name (`userinfo`,
    /// `disconnect`, the ucmds table) are not run here: the
    /// captured-command path has no intake facts to run them
    /// with, and EA bodies issue game commands (`say` and
    /// kin). Recorded in the progress entry.
    fn start_pending(
        &mut self,
        pending: PendingTrap,
        guest: &mut dyn GuestAccess,
    ) -> Result<TrapStep, Fault> {
        match pending {
            PendingTrap::DropClient { seat, reason } => match self.server.begin_drop(seat, &reason)
            {
                DropStep::AlreadyZombie => self.next_queued(0, guest),
                DropStep::AskGame { effects, .. } => {
                    self.perform(effects, guest);
                    *self.pending = Some(PendingTrap::DropClient { seat, reason });
                    Ok(TrapStep::Nested(GameCall::ClientDisconnect { seat }))
                }
            },
            PendingTrap::BotClientCommand {
                seat,
                command,
                value,
            } => {
                let state = self.server.seats().get(seat).map(|slot| slot.state);
                if !matches!(state, Some(SeatState::Primed | SeatState::Active)) {
                    return self.next_queued(value, guest);
                }
                let mut words = Tokens::default();
                words.split(&command, false);
                words.sanitize();
                *self.command_argv = (0..words.count()).map(|n| words.arg(n).to_vec()).collect();
                *self.pending = Some(PendingTrap::BotClientCommand {
                    seat,
                    command,
                    value,
                });
                Ok(TrapStep::Nested(GameCall::ClientCommand { seat }))
            }
            PendingTrap::UserCommand { seat } => {
                *self.pending = Some(PendingTrap::UserCommand { seat });
                Ok(TrapStep::Nested(GameCall::ClientThink { seat }))
            }
        }
    }

    /// Settles a botlib answer's captures. Split from
    /// [`Dispatch::botlib`] so the lifecycle services
    /// (setup/shutdown/load-map) settle the same way. A
    /// captured `PRT_EXIT` faults after the call, with the
    /// captured text; captured client commands queue and the
    /// first starts before the trap answers (EA bodies do
    /// nothing after `BotClientCommand`, be_ea.c:51-137, so
    /// capture-then-run is order-exact).
    pub fn settle_bot(
        &mut self,
        answer: BotTrapAnswer,
        guest: &mut dyn GuestAccess,
    ) -> Result<TrapStep, Fault> {
        if let Some(exit) = answer.exit {
            return Err(Fault::Drop(String::from_utf8_lossy(&exit).into_owned()));
        }
        for (seat, command) in answer.client_commands {
            self.queue.push(PendingTrap::BotClientCommand {
                seat,
                command,
                value: answer.value,
            });
        }
        self.next_queued(answer.value, guest)
    }

    /// Hands a botlib-range trap to the adapter. Setup,
    /// shutdown, and load-map route to their lifecycle
    /// services, as the C cases call `SV_BotLibSetup`,
    /// `SV_BotLibShutdown`, and `BotLibLoadMap` by name
    /// (sv_game.c:445-457).
    fn botlib(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<TrapStep, Fault> {
        let answer = {
            // Split-field construction: the world view borrows
            // everything but the engine, which stays callable.
            let mut world = WorldView {
                server: self.server,
                space: self.space.as_mut(),
                scratch: self.scratch,
                rules: self.facts.rules,
                trig: self.facts.trig,
                no_areas: self.facts.no_areas,
                located: *self.located,
                guest: guest.data_mut(),
                console_lines: self.console_lines,
            };
            match trap.number {
                200 => {
                    self.engine.set_bot_seed(self.facts.harness_seed);
                    self.engine.bot_setup(&mut world)
                }
                201 => self.engine.bot_shutdown(&mut world),
                206 => {
                    let name = world.guest_string(trap.arg(1) as u32);
                    self.engine.bot_load_map(&mut world, &name)
                }
                _ => self.engine.bot_trap(&mut world, trap),
            }
        };
        self.settle_bot(answer, guest)
    }

    /// The read-only world view botlib and the world traps
    /// query through. Borrows the whole dispatch, so callers
    /// that also need the engine construct it inline.
    fn world<'g>(&'g mut self, guest: &'g mut dyn GuestAccess) -> WorldView<'g> {
        WorldView {
            server: self.server,
            space: self.space.as_mut(),
            scratch: self.scratch,
            rules: self.facts.rules,
            trig: self.facts.trig,
            no_areas: self.facts.no_areas,
            located: *self.located,
            guest: guest.data_mut(),
            console_lines: self.console_lines,
        }
    }
}

/// The world as botlib's import table reads it (`BotImport_*`,
/// sv_bot.c:175-258), over the domain world and the guest
/// slice. Nothing here mutates host state except the trace
/// tally's `SV_AreaEntities: MAXCOUNT` prints, which settle
/// into the trap's console lines as `SV_SettleClip` prints
/// them (sv_world.c:872). Without a located layout or a
/// loaded map, probes answer as a clear miss, where C would
/// trace against whatever map state it held; the game sets
/// both up before botlib runs.
pub struct WorldView<'a> {
    pub server: &'a Server,
    pub space: Option<&'a mut Space>,
    pub scratch: &'a mut Scratch,
    pub rules: Rules,
    pub trig: fn(f64) -> (f64, f64),
    pub no_areas: bool,
    pub located: Option<LocatedData>,
    pub guest: &'a mut [u8],
    pub console_lines: &'a mut Vec<Vec<u8>>,
}

impl WorldView<'_> {
    fn guest_string(&self, address: u32) -> Vec<u8> {
        let mask = self.guest.len().saturating_sub(1);
        let at = (address as usize) & mask;
        let tail = &self.guest[at.min(self.guest.len())..];
        let end = tail.iter().position(|&b| b == 0).unwrap_or(tail.len());
        tail[..end].to_vec()
    }

    fn settle(&mut self, overflows: u32) {
        for _ in 0..overflows {
            self.console_lines
                .push(b"SV_AreaEntities: MAXCOUNT\n".to_vec());
        }
    }

    fn sweep(
        &mut self,
        start: [f32; 3],
        mins: [f32; 3],
        maxs: [f32; 3],
        end: [f32; 3],
        mask: i32,
        capsule: bool,
    ) -> Sweep {
        Sweep {
            start: Vec3(start),
            end: Vec3(end),
            bounds: ClipBounds {
                mins: Vec3(mins),
                maxs: Vec3(maxs),
            },
            mask,
            capsule,
        }
    }

    fn probe_trace(
        &mut self,
        sweep: Sweep,
        pass: i32,
        entity: Option<i32>,
    ) -> Result<Trace, WorldError> {
        let (Some(located), Some(space)) = (self.located, self.space.as_deref_mut()) else {
            return Ok(clear_miss(sweep.end.0));
        };
        let guest = GuestEntities::new(self.guest, located.entities);
        let mut collision = Collision {
            space,
            scratch: self.scratch,
            rules: self.rules,
            trig: &self.trig,
        };
        let probe = match entity {
            Some(number) => self
                .server
                .clip_to_entity(&guest, &mut collision, sweep, number)?,
            None => {
                let mut found = Found::default();
                self.server
                    .trace(&guest, &mut collision, sweep, pass, &mut found)?
            }
        };
        self.settle(probe.tally.overflows);
        Ok(probe.value)
    }
}

/// A trace that hit nothing, as `SV_Trace` answers against an
/// empty world: fraction 1, end at the destination, no entity.
fn clear_miss(end: [f32; 3]) -> Trace {
    Trace {
        fraction: 1.0,
        end_pos: Vec3(end),
        entity_num: server::NO_ENTITY,
        ..Trace::default()
    }
}

fn bsp_trace(trace: Trace) -> BspTrace {
    BspTrace {
        all_solid: trace.all_solid,
        start_solid: trace.start_solid,
        fraction: trace.fraction,
        end_pos: trace.end_pos.0,
        plane_dist: trace.plane.dist,
        plane_normal: trace.plane.normal.0,
        plane_sign_bits: trace.plane.sign_mask,
        plane_type: trace.plane.plane_type,
        surface_flags: trace.surface_flags,
        entity: trace.entity_num,
    }
}

/// A world probe with no answer, as the fault C raised for it
/// (`CM_RustSettle`, cm_rust.c:152; the handle values C named
/// are not carried by the domain error).
fn world_fault(error: WorldError) -> Fault {
    Fault::Drop(String::from(match error {
        WorldError::Clip(server::ClipError::BadModel) => "CM_InlineModel: bad number",
        WorldError::Clip(server::ClipError::Handle(_)) => "CM_ClipHandleToModel: bad handle",
        WorldError::Blind(_) => "CM: no map loaded",
        WorldError::NoWorldModel => "CM_InlineModel: bad number",
    }))
}

impl BotWorld for WorldView<'_> {
    fn trace(
        &mut self,
        start: [f32; 3],
        mins: [f32; 3],
        maxs: [f32; 3],
        end: [f32; 3],
        pass_entity: i32,
        content_mask: i32,
    ) -> BspTrace {
        let sweep = self.sweep(start, mins, maxs, end, content_mask, false);
        // Botlib's import table cannot raise; a probe fault
        // inside botlib is the adapter's capture problem, and
        // the clear miss keeps botlib running where C's
        // longjmp would have dropped the server. The game
        // trap path raises properly; this divergence is
        // recorded in the progress entry.
        bsp_trace(
            self.probe_trace(sweep, pass_entity, None)
                .unwrap_or_else(|_| clear_miss(end)),
        )
    }

    fn entity_trace(
        &mut self,
        start: [f32; 3],
        mins: [f32; 3],
        maxs: [f32; 3],
        end: [f32; 3],
        entity: i32,
        content_mask: i32,
    ) -> BspTrace {
        let sweep = self.sweep(start, mins, maxs, end, content_mask, false);
        bsp_trace(
            self.probe_trace(sweep, -1, Some(entity))
                .unwrap_or_else(|_| clear_miss(end)),
        )
    }

    fn point_contents(&mut self, point: [f32; 3]) -> i32 {
        let (Some(located), Some(space)) = (self.located, self.space.as_deref_mut()) else {
            return 0;
        };
        let guest = GuestEntities::new(self.guest, located.entities);
        let mut collision = Collision {
            space,
            scratch: self.scratch,
            rules: self.rules,
            trig: &self.trig,
        };
        let mut found = Found::default();
        match self
            .server
            .point_contents(&guest, &mut collision, Vec3(point), -1, &mut found)
        {
            Ok(probe) => {
                self.settle(probe.tally.overflows);
                probe.value
            }
            Err(_) => 0,
        }
    }

    fn in_pvs(&mut self, p1: [f32; 3], p2: [f32; 3]) -> bool {
        let Some(space) = self.space.as_deref() else {
            return true;
        };
        self.server
            .in_pvs(space, Vec3(p1), Vec3(p2), self.no_areas)
            .map(|glance| glance.seen)
            .unwrap_or(true)
    }

    fn bsp_entity_data(&mut self) -> Vec<u8> {
        self.space
            .as_deref()
            .and_then(|space| space.entity_bytes())
            .map(|bytes| bytes.to_vec())
            .unwrap_or_default()
    }

    fn model_bounds(&mut self, model: i32, angles: [f32; 3]) -> ([f32; 3], [f32; 3], [f32; 3]) {
        let bounds = self.space.as_deref().and_then(|space| {
            let handle = space.submodel_handle(model).ok()?;
            space.bounds_of(handle).ok()
        });
        let Some(bounds) = bounds else {
            return ([0.0; 3], [0.0; 3], [0.0; 3]);
        };
        let (mut mins, mut maxs) = (bounds.mins.0, bounds.maxs.0);
        if angles.iter().any(|&angle| angle != 0.0) {
            // `RadiusFromBounds` (q_math.c:708): the farthest
            // corner's length, as a cube.
            let corner: [f32; 3] = core::array::from_fn(|i| mins[i].abs().max(maxs[i].abs()));
            let radius = collision::square_root(
                corner[0] * corner[0] + corner[1] * corner[1] + corner[2] * corner[2],
            );
            mins = [-radius; 3];
            maxs = [radius; 3];
        }
        (mins, maxs, [0.0; 3])
    }

    fn guest_data(&mut self) -> &mut [u8] {
        self.guest
    }
}

impl<E: Engine> Dispatch<'_, E> {
    /// Answers one core trap. Each arm is written against its
    /// C case (sv_game.c:305-487); the families and their
    /// quirks are named at the arm.
    fn core(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<TrapStep, Fault> {
        use number::*;
        let answer = |value: i32| Ok(TrapStep::Answer(value));
        match trap.number {
            G_PRINT => {
                let text = self.string_arg(trap, 1, guest);
                self.line(text);
                answer(0)
            }
            G_ERROR => Err(Fault::Drop(
                String::from_utf8_lossy(&self.string_arg(trap, 1, guest)).into_owned(),
            )),
            G_MILLISECONDS => answer(self.engine.milliseconds()),
            G_CVAR_REGISTER => {
                // `Cvar_Register` (cvar.c:1325): the guest copy
                // gets the handle and modificationCount -1,
                // then `Cvar_Update` fills it. vmCvar_t layout
                // verified 2026-12-24: handle 0, count 4,
                // value 8, integer 12, string 16 (272 bytes).
                let at = trap.arg(1) as u32;
                let name = self.string_arg(trap, 2, guest);
                let value = self.string_arg(trap, 3, guest);
                let handle = self.console.cvars.register(
                    &name,
                    &value,
                    trap.arg(4) as u32,
                    &mut self.console.out,
                )?;
                self.drain_console();
                // VMA(0) is NULL (VM_ArgPtr, vm.c:772): a
                // NULL copy registers without a guest copy
                // (cvar.c:1376), it does not write at the
                // guest base. The real game registers
                // sv_cheats and gamename that way.
                if at != 0 {
                    guest.set_word(at, handle as i32);
                    guest.set_word(at.wrapping_add(4), -1);
                    let mut copy = GuestCopy {
                        handle: handle as i32,
                        modification_count: -1,
                        ..GuestCopy::default()
                    };
                    if self.console.cvars.update(&mut copy, None)? {
                        write_cvar_copy(guest, at, &copy);
                    }
                }
                answer(0)
            }
            G_CVAR_UPDATE => {
                let at = trap.arg(1) as u32;
                let mut copy = GuestCopy {
                    handle: guest.word(at),
                    modification_count: guest.word(at.wrapping_add(4)),
                    ..GuestCopy::default()
                };
                if self.console.cvars.update(&mut copy, None)? {
                    write_cvar_copy(guest, at, &copy);
                }
                answer(0)
            }
            G_CVAR_SET => {
                let name = self.string_arg(trap, 1, guest);
                // VMA(0) is NULL: Cvar_Set2 resets to the
                // default (cvar.c:534), it does not set the
                // empty string. The game resets the team
                // client-number cvars this way.
                let value = (trap.arg(2) != 0).then(|| self.string_arg(trap, 2, guest));
                let result =
                    self.console
                        .cvars
                        .set_safe(&name, value.as_deref(), &mut self.console.out);
                self.drain_console();
                result?;
                answer(0)
            }
            G_CVAR_VARIABLE_INTEGER_VALUE => {
                let name = self.string_arg(trap, 1, guest);
                answer(self.console.cvars.integer(&name))
            }
            G_CVAR_VARIABLE_STRING_BUFFER => {
                // Missing cvar touches one byte, present cvar
                // zero-fills the buffer (cvar.c:150).
                let name = self.string_arg(trap, 1, guest);
                let at = trap.arg(2) as u32;
                match self.console.cvars.by_name(&name) {
                    Some(cvar) => {
                        let text = cvar.string.clone();
                        guest.write_buffer(at, trap.arg(3), &text, BufferFill::Strncpyz);
                    }
                    None => guest.set_byte(at, 0),
                }
                answer(0)
            }
            G_ARGC => answer(self.command_argv.len() as i32),
            G_ARGV => {
                // `Cmd_ArgvBuffer` (cmd.c): out of range reads
                // empty, always `Q_strncpyz`.
                let text = usize::try_from(trap.arg(1))
                    .ok()
                    .and_then(|index| self.command_argv.get(index))
                    .cloned()
                    .unwrap_or_default();
                guest.write_buffer(trap.arg(2) as u32, trap.arg(3), &text, BufferFill::Strncpyz);
                answer(0)
            }
            G_FS_FOPEN_FILE => self.fs_open(trap, guest),
            G_FS_READ => {
                self.fs_transfer(trap, guest, true)?;
                answer(0)
            }
            G_FS_WRITE => {
                self.fs_transfer(trap, guest, false)?;
                answer(0)
            }
            G_FS_FCLOSE_FILE => {
                let handle = trap.arg(1);
                if (1..MAX_FILE_HANDLES).contains(&handle) {
                    self.engine.fs_close(FileHandle::new(handle as u32));
                }
                answer(0)
            }
            G_FS_GETFILELIST => {
                // `FS_GetFileList` (files.c:2413): first byte
                // zeroed before anything, names packed while
                // `nTotal + nLen + 1 < bufsize`, count cut at
                // the first name that does not fit. The byte
                // after the last name is left as it was, as C
                // leaves it.
                let path = self.string_arg(trap, 1, guest);
                let extension = self.string_arg(trap, 2, guest);
                let at = trap.arg(3) as u32;
                let bufsize = trap.arg(4);
                guest.set_byte(at, 0);
                let names = self.engine.fs_file_list(&path, &extension);
                let mut total = 0i32;
                let mut count = 0i32;
                for name in &names {
                    let len = name.len() as i32 + 1;
                    if total + len + 1 >= bufsize {
                        break;
                    }
                    guest.write_bytes(at.wrapping_add(total as u32), name);
                    guest.set_byte(at.wrapping_add((total + len - 1) as u32), 0);
                    total += len;
                    count += 1;
                }
                answer(count)
            }
            G_FS_SEEK => {
                let handle = trap.arg(1);
                if !(1..MAX_FILE_HANDLES).contains(&handle) {
                    return Err(Fault::Drop(String::from("FS_FileForHandle: out of range")));
                }
                // `fsOrigin_t` order is Cur, End, Set
                // (q_shared.h:786); a bad origin is C's fatal
                // (files.c:1713), raised here as a value.
                let origin = match trap.arg(3) {
                    0 => FsSeek::Cur,
                    1 => FsSeek::End,
                    2 => FsSeek::Set,
                    _ => return Err(Fault::Fatal(String::from("Bad origin in FS_Seek"))),
                };
                answer(
                    self.engine
                        .fs_seek(FileHandle::new(handle as u32), trap.arg(2), origin),
                )
            }
            G_LOCATE_GAME_DATA => {
                // Stored unchecked in C (sv_game.c:264); bases
                // are masked guest offsets here, negative
                // counts and strides clamp to zero where C
                // would walk backwards.
                let mask = guest.size() - 1;
                *self.located = Some(LocatedData {
                    entities: GuestLayout {
                        base: (trap.arg(1) as u32 & mask) as usize,
                        stride: trap.arg(3).max(0) as usize,
                        count: trap.arg(2).max(0) as usize,
                        fields: EntityFields::SHARED,
                    },
                    players: PlayerLayout {
                        base: (trap.arg(4) as u32 & mask) as usize,
                        stride: trap.arg(5).max(0) as usize,
                        count: self.max_clients(),
                    },
                });
                answer(0)
            }
            G_DROP_CLIENT => {
                // Out of range is silence (sv_game.c:108).
                let Some(seat) = self.seat(trap.arg(1)) else {
                    return answer(0);
                };
                let reason = self.string_arg(trap, 2, guest);
                self.queue.push(PendingTrap::DropClient { seat, reason });
                self.next_queued(0, guest)
            }
            G_SEND_SERVER_COMMAND => {
                let text = self.string_arg(trap, 2, guest);
                // `SV_SendServerCommand` drops overlong text
                // whole (sv_main.c:241).
                if text.len() > 1022 {
                    return answer(0);
                }
                match trap.arg(1) {
                    -1 => self.broadcast(&text),
                    client => {
                        if let Some(seat) = self.seat(client) {
                            self.post(seat, &text);
                        }
                    }
                }
                self.next_queued(0, guest)
            }
            G_SET_CONFIGSTRING => {
                let index = trap.arg(1);
                if !(0..server::ENTRIES as i32).contains(&index) {
                    return Err(Fault::Drop(format!(
                        "SV_SetConfigstring: bad index {index}"
                    )));
                }
                let text = self.string_arg(trap, 2, guest);
                let readers: Vec<BulletinReader> = (0..self.max_clients())
                    .map(|seat| BulletinReader {
                        standing: match self.server.seats()[seat].state {
                            SeatState::Primed => Standing::Loading,
                            SeatState::Active => Standing::Present,
                            _ => Standing::Away,
                        },
                        hides_server_info: self.seat_sv_flags(seat, guest) & SVF_NOSERVERINFO != 0,
                    })
                    .collect();
                let tell = self
                    .server
                    .bulletin_mut()
                    .post(index as usize, &text, self.facts.live, &readers)
                    .map_err(|_| Fault::Drop(format!("SV_SetConfigstring: bad index {index}")))?;
                if let Some(tell) = tell {
                    let lines: Vec<Vec<u8>> = self
                        .server
                        .bulletin()
                        .notices(index as usize)
                        .map(|notices| notices.map(|notice| notice.line()).collect())
                        .unwrap_or_default();
                    for seat in 0..self.max_clients() {
                        if tell >> seat & 1 == 1 {
                            for line in &lines {
                                self.post(seat, line);
                            }
                        }
                    }
                }
                self.next_queued(0, guest)
            }
            G_GET_CONFIGSTRING => {
                let (index, bufsize) = (trap.arg(1), trap.arg(3));
                if bufsize < 1 {
                    return Err(Fault::Drop(format!(
                        "SV_GetConfigstring: bufferSize == {bufsize}"
                    )));
                }
                if !(0..server::ENTRIES as i32).contains(&index) {
                    return Err(Fault::Drop(format!(
                        "SV_GetConfigstring: bad index {index}"
                    )));
                }
                // The product arm reads through the bulletin,
                // which zero-fills the whole buffer even for
                // an empty entry (binder cs_read); the
                // reference arm's first-byte-only unset path
                // is not what the ledger hashes today.
                let text = self
                    .server
                    .bulletin()
                    .entry(index as usize)
                    .map(|entry| entry.to_vec())
                    .unwrap_or_default();
                guest.write_buffer(trap.arg(2) as u32, bufsize, &text, BufferFill::Strncpyz);
                answer(0)
            }
            G_SET_USERINFO => {
                let index = trap.arg(1);
                let Some(seat) = self.seat(index) else {
                    return Err(Fault::Drop(format!("SV_SetUserinfo: bad index {index}")));
                };
                // `Q_strncpyz` into MAX_INFO_STRING, name from
                // the value as passed, cut to MAX_NAME_LENGTH
                // (sv_init.c:290). No settings read: that is
                // `SV_UserinfoChanged`'s, on the client path.
                let text = self.string_arg(trap, 2, guest);
                let name = netcode::info::value(&text, b"name");
                let name = name[..name.len().min(NAME_LIMIT)].to_vec();
                let slot = &mut self.server.seats_mut()[seat];
                slot.userinfo = text[..text.len().min(1023)].to_vec();
                slot.name = name;
                answer(0)
            }
            G_GET_USERINFO => {
                let (index, bufsize) = (trap.arg(1), trap.arg(3));
                if bufsize < 1 {
                    return Err(Fault::Drop(format!(
                        "SV_GetUserinfo: bufferSize == {bufsize}"
                    )));
                }
                let Some(seat) = self.seat(index) else {
                    return Err(Fault::Drop(format!("SV_GetUserinfo: bad index {index}")));
                };
                let text = self.server.seats()[seat].userinfo.clone();
                guest.write_buffer(trap.arg(2) as u32, bufsize, &text, BufferFill::Strncpyz);
                answer(0)
            }
            G_LINKENTITY | G_UNLINKENTITY => {
                let number = self.entity_number(trap.arg(1), guest)?;
                if let (Some(located), Some(space)) = (*self.located, (*self.space).as_ref()) {
                    let mut entities = GuestEntities::new(guest.data_mut(), located.entities);
                    if trap.number == G_LINKENTITY {
                        let report = self.server.link_entity(&mut entities, space, number);
                        if self.facts.loading {
                            let absmin = entities.entity(number).absmin();
                            for _ in 0..report.crowded {
                                self.line(
                                    format!(
                                        "Object {number} touching 3 areas at {:.6} {:.6} {:.6}\n",
                                        absmin[0], absmin[1], absmin[2]
                                    )
                                    .into_bytes(),
                                );
                            }
                        }
                    } else {
                        self.server.unlink_entity(&mut entities, number);
                    }
                }
                answer(0)
            }
            G_ENTITIES_IN_BOX => {
                let query = Bounds {
                    mins: guest.vec3(trap.arg(1) as u32),
                    maxs: guest.vec3(trap.arg(2) as u32),
                };
                let limit = trap.arg(4).max(0) as usize;
                let mut found = Found::default();
                if let Some(entities) = self.entities(guest) {
                    self.server
                        .area_entities(&entities, &query, limit, &mut found);
                }
                for (i, number) in found.numbers.iter().enumerate() {
                    guest.set_word(
                        (trap.arg(3) as u32).wrapping_add(4 * i as u32),
                        i32::from(*number),
                    );
                }
                for _ in 0..found.overflows {
                    self.line(b"SV_AreaEntities: MAXCOUNT\n".to_vec());
                }
                answer(found.numbers.len() as i32)
            }
            G_TRACE | G_TRACECAPSULE => {
                // NULL mins/maxs are the origin in C
                // (`SV_Trace`, sv_world.c:746): VMA(0) is
                // NULL, not the guest base.
                let bounds = |arg: i32| {
                    if arg == 0 {
                        Vec3([0.0; 3])
                    } else {
                        Vec3(guest.vec3(arg as u32))
                    }
                };
                let sweep = Sweep {
                    start: Vec3(guest.vec3(trap.arg(2) as u32)),
                    end: Vec3(guest.vec3(trap.arg(5) as u32)),
                    bounds: ClipBounds {
                        mins: bounds(trap.arg(3)),
                        maxs: bounds(trap.arg(4)),
                    },
                    mask: trap.arg(7),
                    capsule: trap.number == G_TRACECAPSULE,
                };
                let trace = {
                    let mut world = self.world(guest);
                    world
                        .probe_trace(sweep, trap.arg(6), None)
                        .map_err(world_fault)?
                };
                write_trace(guest, trap.arg(1) as u32, &trace);
                answer(0)
            }
            G_POINT_CONTENTS => {
                let point = guest.vec3(trap.arg(1) as u32);
                let mut world = self.world(guest);
                let (Some(located), Some(space)) = (world.located, world.space.as_deref_mut())
                else {
                    return answer(0);
                };
                let entities = GuestEntities::new(world.guest, located.entities);
                let mut collision = Collision {
                    space,
                    scratch: world.scratch,
                    rules: world.rules,
                    trig: &world.trig,
                };
                let mut found = Found::default();
                let probe = world
                    .server
                    .point_contents(
                        &entities,
                        &mut collision,
                        Vec3(point),
                        trap.arg(2),
                        &mut found,
                    )
                    .map_err(world_fault)?;
                world.settle(probe.tally.overflows);
                answer(probe.value)
            }
            G_IN_PVS | G_IN_PVS_IGNORE_PORTALS => {
                let eye = Vec3(guest.vec3(trap.arg(1) as u32));
                let target = Vec3(guest.vec3(trap.arg(2) as u32));
                let Some(space) = (*self.space).as_ref() else {
                    return answer(1);
                };
                let glance = if trap.number == G_IN_PVS {
                    self.server.in_pvs(space, eye, target, self.facts.no_areas)
                } else {
                    self.server.in_pvs_ignore_portals(space, eye, target)
                }
                .map_err(world_fault)?;
                answer(glance.seen as i32)
            }
            G_BOT_ALLOCATE_CLIENT => {
                // First free seat, Active at once, guest
                // `s.number` written (sv_bot.c:44). The seat
                // array is sized to sv_maxclients at spawn, so
                // the domain's first-free is C's.
                let now = self.server.clocks().server_time;
                match self.server.allocate_bot(now) {
                    Some(seat) if seat < self.max_clients() => {
                        if let Some(mut entities) = self.entities(guest) {
                            entities.entity_mut(seat).set_number(seat as i32);
                        }
                        answer(seat as i32)
                    }
                    _ => answer(-1),
                }
            }
            G_BOT_FREE_CLIENT => {
                let client = trap.arg(1);
                let Some(seat) = self.seat(client) else {
                    return Err(Fault::Drop(format!(
                        "SV_BotFreeClient: bad clientNum: {client}"
                    )));
                };
                self.server.free_bot_client(seat);
                self.clear_bot_mark(seat, guest);
                answer(0)
            }
            G_GET_USERCMD => {
                let client = trap.arg(1);
                let Some(seat) = self.seat(client) else {
                    return Err(Fault::Drop(format!(
                        "SV_GetUsercmd: bad clientNum:{client}"
                    )));
                };
                let cmd = self.server.seats()[seat].last_usercmd;
                write_usercmd(guest, trap.arg(2) as u32, &cmd);
                answer(0)
            }
            G_GET_ENTITY_TOKEN => {
                // `COM_Parse` with line breaks allowed
                // (q_shared.c:336), through the same Rust
                // tokenizer the product binder calls. Return
                // false only at the end with an empty token
                // (sv_game.c:425).
                let (text, at) = &*self.entity_parse;
                let mut lines = formats::tokens::Lines::start();
                let mut out = [0u8; formats::tokens::MAX_TOKEN];
                let next = formats::tokens::next(text.as_slice(), *at, true, &mut lines, &mut out);
                let end = out.iter().position(|&b| b == 0).unwrap_or(out.len());
                let token = out[..end].to_vec();
                guest.write_buffer(
                    trap.arg(1) as u32,
                    trap.arg(2),
                    &token,
                    BufferFill::Strncpyz,
                );
                match next {
                    Some(next) => {
                        self.entity_parse.1 = next;
                        answer(1)
                    }
                    None => {
                        self.entity_parse.1 = self.entity_parse.0.len();
                        answer((!token.is_empty()) as i32)
                    }
                }
            }
            G_REAL_TIME => {
                // `Com_RealTime(NULL)` answers the seconds
                // without writing (common.c:776); VMA(0) is
                // NULL, and the game calls it that way for
                // the clock alone. Writing at the guest base
                // instead overwrites the data segment head
                // (the cvar table in the real game), which
                // surfaced live in M3.11 as a corrupted
                // `Cvar_Update` pointer a few frames later.
                let at = trap.arg(1) as u32;
                if at != 0 {
                    for (i, field) in self.facts.real_time_fields.iter().enumerate() {
                        guest.set_word(at.wrapping_add(4 * i as u32), *field);
                    }
                }
                answer(self.facts.real_time)
            }
            BOTLIB_GET_SNAPSHOT_ENTITY => {
                // The seat's current frame, entity `sequence`
                // in it (sv_bot.c:629). Out-of-range seat or
                // sequence answers -1 where C reads past the
                // client array.
                let Some(seat) = self.seat(trap.arg(1)) else {
                    return answer(-1);
                };
                let slot = &self.server.seats()[seat];
                let frame = slot.snapshot.ring.frame(slot.netchan.outgoing_sequence);
                let sequence = trap.arg(2);
                if sequence < 0 || sequence >= frame.entities.count {
                    return answer(-1);
                }
                let ring = self.server.entity_ring();
                if ring.states.is_empty() {
                    return answer(-1);
                }
                let index = (frame.entities.first + sequence).rem_euclid(ring.states.len() as i32);
                answer(ring.states[index as usize][0].as_i32())
            }
            BOTLIB_GET_CONSOLE_MESSAGE => {
                // `SV_BotGetConsoleMessage` (sv_bot.c:571):
                // the packet stamp moves before the check, an
                // empty command leaves the buffer untouched.
                let Some(seat) = self.seat(trap.arg(1)) else {
                    return answer(0);
                };
                let now = self.server.clocks().server_time;
                let slot = &mut self.server.seats_mut()[seat];
                slot.timing.last_packet_at = now;
                if slot.reliable.acknowledge == slot.reliable.sequence {
                    return answer(0);
                }
                slot.reliable.acknowledge += 1;
                let acknowledge = slot.reliable.acknowledge;
                let text = self.server.outbox().read(seat, acknowledge).to_vec();
                if text.is_empty() {
                    return answer(0);
                }
                guest.write_buffer(trap.arg(2) as u32, trap.arg(3), &text, BufferFill::Strncpyz);
                answer(1)
            }
            BOTLIB_USER_COMMAND => {
                // `SV_ClientThink` (sv_client.c:2084): observer
                // first (its fault may mutate the cmd), record
                // unconditionally, think only when Active.
                // Out of range is silence (sv_game.c:478).
                let Some(seat) = self.seat(trap.arg(1)) else {
                    return answer(0);
                };
                let mut cmd = read_usercmd(guest, trap.arg(2) as u32);
                self.engine.harness_usercmd(seat, false, &mut cmd);
                self.server.note_think(seat, cmd);
                if self.server.seats()[seat].state == SeatState::Active {
                    self.queue.push(PendingTrap::UserCommand { seat });
                    self.next_queued(0, guest)
                } else {
                    answer(0)
                }
            }

            G_SEND_CONSOLE_COMMAND => {
                // Cbuf_ExecuteText (sv_game.c:332): queued
                // for the host to execute after the entry
                // (see Dispatch::console_commands). C
                // executes at once inside the trap; the
                // one-entry delay is recorded.
                let text = self.string_arg(trap, 2, guest);
                if !text.is_empty() {
                    self.console_commands.push(text);
                }
                answer(0)
            }
            G_GET_SERVERINFO => {
                if trap.arg(2) < 1 {
                    return Err(Fault::Drop(format!(
                        "SV_GetServerinfo: bufferSize == {}",
                        trap.arg(2)
                    )));
                }
                let text = self.facts.serverinfo.clone();
                guest.write_buffer(trap.arg(1) as u32, trap.arg(2), &text, BufferFill::Strncpyz);
                answer(0)
            }
            G_SET_BRUSH_MODEL => {
                // SV_SetBrushModel (sv_game.c:112): modelindex
                // from "*N", bounds from the submodel, bmodel
                // set, contents -1, then link.
                let number = self.entity_number(trap.arg(1), guest)?;
                let name = self.string_arg(trap, 2, guest);
                if name.first() != Some(&b'*') {
                    return Err(Fault::Drop(format!(
                        "SV_SetBrushModel: {} isn't a brush model",
                        String::from_utf8_lossy(&name)
                    )));
                }
                let index: i32 = String::from_utf8_lossy(&name[1..])
                    .trim()
                    .parse()
                    .unwrap_or(0);
                if let (Some(located), Some(space)) = (*self.located, (*self.space).as_ref()) {
                    let bounds = space
                        .submodel_handle(index)
                        .ok()
                        .and_then(|handle| space.bounds_of(handle).ok());
                    let fields = located.entities.fields;
                    let base = located.entities.base as u32
                        + number as u32 * located.entities.stride as u32;
                    guest.set_word(base + fields.modelindex as u32, index);
                    if let Some(bounds) = bounds {
                        guest.set_vec3(base + fields.mins as u32, bounds.mins.0);
                        guest.set_vec3(base + fields.maxs as u32, bounds.maxs.0);
                    }
                    guest.set_word(base + fields.bmodel as u32, 1);
                    guest.set_word(base + fields.contents as u32, -1);
                    let mut entities = GuestEntities::new(guest.data_mut(), located.entities);
                    self.server.link_entity(&mut entities, space, number);
                }
                answer(0)
            }
            G_ADJUST_AREA_PORTAL_STATE => {
                let number = self.entity_number(trap.arg(1), guest)?;
                let areas = self
                    .server
                    .entities()
                    .get(number)
                    .map(|data| data.areas)
                    .unwrap_or([-1, -1]);
                if areas[1] != -1
                    && let Some(space) = (*self.space).as_mut()
                {
                    let _ = space.set_area_portal(areas[0], areas[1], trap.arg(2) != 0);
                }
                answer(0)
            }
            G_AREAS_CONNECTED => {
                let connected = match (*self.space).as_ref() {
                    Some(space) => space
                        .are_areas_joined(trap.arg(1), trap.arg(2), self.facts.no_areas)
                        .unwrap_or(false),
                    None => true,
                };
                answer(i32::from(connected))
            }
            G_ENTITY_CONTACT | G_ENTITY_CONTACTCAPSULE => {
                // SV_EntityContact (sv_game.c:228): a zero-move
                // sweep of the box against the entity alone;
                // startsolid is the answer.
                let mins = guest.vec3(trap.arg(1) as u32);
                let maxs = guest.vec3(trap.arg(2) as u32);
                let number = self.entity_number(trap.arg(3), guest)?;
                let mut world = self.world(guest);
                let (Some(located), Some(space)) = (world.located, world.space.as_deref_mut())
                else {
                    return answer(0);
                };
                let entities = GuestEntities::new(world.guest, located.entities);
                let mut collision = Collision {
                    space,
                    scratch: world.scratch,
                    rules: world.rules,
                    trig: &world.trig,
                };
                let sweep = Sweep {
                    start: Vec3([0.0; 3]),
                    end: Vec3([0.0; 3]),
                    bounds: collision::Bounds {
                        mins: Vec3(mins),
                        maxs: Vec3(maxs),
                    },
                    mask: -1,
                    capsule: trap.number == G_ENTITY_CONTACTCAPSULE,
                };
                let probe =
                    world
                        .server
                        .clip_to_entity(&entities, &mut collision, sweep, number as i32);
                match probe {
                    Ok(probe) => answer(i32::from(probe.value.start_solid)),
                    Err(error) => Err(world_fault(error)),
                }
            }
            G_DEBUG_POLYGON_CREATE => {
                let count = trap.arg(2).clamp(0, 128) as usize;
                let at = trap.arg(3) as u32;
                let points: Vec<[f32; 3]> =
                    (0..count).map(|i| guest.vec3(at + i as u32 * 12)).collect();
                answer(self.engine.bot_debug_polygon_create(trap.arg(1), &points))
            }
            G_DEBUG_POLYGON_DELETE => {
                self.engine.bot_debug_polygon_delete(trap.arg(1));
                answer(0)
            }
            G_SNAPVECTOR => {
                // Q_SnapVector: round each component to the
                // nearest integer, halves away from zero as
                // the C cast sequence does.
                let at = trap.arg(1) as u32;
                let value = guest.vec3(at);
                let snapped = value.map(|component| {
                    if component >= 0.0 {
                        floor_f32(component + 0.5)
                    } else {
                        ceil_f32(component - 0.5)
                    }
                });
                guest.set_vec3(at, snapped);
                answer(0)
            }
            // TRAP_* math/memory (sv_game.c:813-853), pulled
            // forward from M3.8: GAME_INIT calls them.
            // Pointer args mask per byte, as VMA does; a
            // negative length is C's size_t wrap, refused
            // here by treating it as zero where C would
            // scribble the guest (undefined either way).
            100 => {
                // TRAP_MEMSET
                let (at, value, len) = (trap.arg(1) as u32, trap.arg(2) as u8, trap.arg(3));
                for i in 0..len.max(0) as u32 {
                    guest.set_byte(at.wrapping_add(i), value);
                }
                answer(0)
            }
            101 => {
                // TRAP_MEMCPY: byte-wise forward, as memcpy
                // on overlapping guest ranges behaves here.
                let (dst, src, len) = (trap.arg(1) as u32, trap.arg(2) as u32, trap.arg(3));
                for i in 0..len.max(0) as u32 {
                    let byte = guest.byte(src.wrapping_add(i));
                    guest.set_byte(dst.wrapping_add(i), byte);
                }
                answer(0)
            }
            102 => {
                // TRAP_STRNCPY: strncpy pads with zeros to
                // the full length; answers the dest word.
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
                answer(trap.arg(1))
            }
            103 => {
                answer(((self.facts.trig)(f64::from(trap.float_arg(1))).0 as f32).to_bits() as i32)
            }
            104 => {
                answer(((self.facts.trig)(f64::from(trap.float_arg(1))).1 as f32).to_bits() as i32)
            }
            105 => answer(
                ((self.facts.atan2)(f64::from(trap.float_arg(1)), f64::from(trap.float_arg(2)))
                    as f32)
                    .to_bits() as i32,
            ),
            106 => answer(collision::square_root(trap.float_arg(1)).to_bits() as i32),
            107 => {
                // TRAP_MATRIXMULTIPLY (q_math.c:919), read
                // whole before writing, as C's out may alias.
                let read = |guest: &dyn GuestAccess, at: u32| -> [[f32; 3]; 3] {
                    core::array::from_fn(|row| {
                        core::array::from_fn(|col| guest.float(at + (row * 3 + col) as u32 * 4))
                    })
                };
                let a = read(guest, trap.arg(1) as u32);
                let b = read(guest, trap.arg(2) as u32);
                let out = trap.arg(3) as u32;
                for (row, a_row) in a.iter().enumerate() {
                    for col in 0..3 {
                        let value =
                            a_row[0] * b[0][col] + a_row[1] * b[1][col] + a_row[2] * b[2][col];
                        guest.set_float(out + (row * 3 + col) as u32 * 4, value);
                    }
                }
                answer(0)
            }
            108 => {
                // TRAP_ANGLEVECTORS (q_math.c:941). VMA is
                // never NULL in the trap path, so a zero arg
                // writes at the guest base, as C does.
                let angles = guest.vec3(trap.arg(1) as u32);
                let turn = |degrees: f32| {
                    let radians = f64::from(degrees) * (core::f64::consts::PI * 2.0 / 360.0);
                    let (s, c) = (self.facts.trig)(radians);
                    (s as f32, c as f32)
                };
                let (sy, cy) = turn(angles[1]);
                let (sp, cp) = turn(angles[0]);
                let (sr, cr) = turn(angles[2]);
                // VMA(0) is NULL and AngleVectors checks each
                // out pointer (q_math.c:956).
                if trap.arg(2) != 0 {
                    guest.set_vec3(trap.arg(2) as u32, [cp * cy, cp * sy, -sp]);
                }
                if trap.arg(3) != 0 {
                    guest.set_vec3(
                        trap.arg(3) as u32,
                        [-sr * sp * cy + cr * sy, -sr * sp * sy - cr * cy, -sr * cp],
                    );
                }
                if trap.arg(4) != 0 {
                    guest.set_vec3(
                        trap.arg(4) as u32,
                        [cr * sp * cy + sr * sy, cr * sp * sy - sr * cy, cr * cp],
                    );
                }
                answer(0)
            }
            109 => {
                // TRAP_PERPENDICULARVECTOR (q_math.c:979):
                // project the smallest axis onto the plane,
                // normalize.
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
                let length =
                    collision::square_root(dst[0] * dst[0] + dst[1] * dst[1] + dst[2] * dst[2]);
                if length != 0.0 {
                    for value in &mut dst {
                        *value /= length;
                    }
                }
                guest.set_vec3(trap.arg(1) as u32, dst);
                answer(0)
            }
            110 => answer(floor_f32(trap.float_arg(1)).to_bits() as i32),
            111 => answer(ceil_f32(trap.float_arg(1)).to_bits() as i32),

            _ => Err(Fault::Drop(format!(
                "Bad game system trap: {}",
                trap.number
            ))),
        }
    }

    /// `SV_SvEntityForGentity`'s check (sv_game.c:60): the
    /// entity number is the guest `s.number` at the pointer,
    /// bounded by `MAX_GENTITIES`, not pointer arithmetic.
    fn entity_number(&self, at: i32, guest: &dyn GuestAccess) -> Result<usize, Fault> {
        let number = guest.word(at as u32);
        if !(0..MAX_GENTITIES).contains(&number) {
            return Err(Fault::Drop(String::from("SV_SvEntityForGentity: bad gEnt")));
        }
        Ok(number as usize)
    }

    /// `FS_FOpenFileByMode` (files.c:4331) through the engine
    /// services. The handle the service returns is the guest
    /// handle, as C's `fsh` index is. Write modes pre-check
    /// the raises the C opener would make across the seam:
    /// a mutable-extension name is `ERR_FATAL`
    /// (`FS_CheckFilenameIsMutable`, files.c:611) and a
    /// relative-path name is refused with a warning and no
    /// handle (`FS_CreatePath`, files.c:565). Both texts name
    /// the qpath where C named the OS path, which dispatch
    /// does not know.
    fn fs_open(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<TrapStep, Fault> {
        let name = self.string_arg(trap, 1, guest);
        let at = trap.arg(2) as u32;
        let answer = |value: i32| Ok(TrapStep::Answer(value));
        match trap.arg(3) {
            0 => match self.engine.fs_open_read(&name) {
                Some((handle, len)) => {
                    guest.set_word(at, handle.raw() as i32);
                    answer(len as i32)
                }
                None => {
                    guest.set_word(at, 0);
                    answer(-1)
                }
            },
            mode @ 1..=3 => {
                let shown = String::from_utf8_lossy(&name).into_owned();
                if [".qvm", ".pk3", ".so", ".dll"]
                    .iter()
                    .any(|ext| shown.to_ascii_lowercase().ends_with(ext))
                {
                    let function = if mode == 1 {
                        "FS_FOpenFileWrite_HomeData"
                    } else {
                        "FS_FOpenFileAppend_HomeData"
                    };
                    let extension = shown.rsplit('.').next().unwrap_or("");
                    return Err(Fault::Fatal(format!(
                        "{function}: Not allowed to manipulate '{shown}' due to {extension} extension"
                    )));
                }
                if name.windows(2).any(|pair| pair == b".." || pair == b"::") {
                    self.line(
                        format!("WARNING: refusing to create relative path \"{shown}\"\n")
                            .into_bytes(),
                    );
                    guest.set_word(at, 0);
                    return answer(-1);
                }
                let mode = match mode {
                    1 => FsWriteMode::Write,
                    2 => FsWriteMode::Append,
                    _ => FsWriteMode::AppendSync,
                };
                match self.engine.fs_open_write(&name, mode) {
                    Some(handle) => {
                        guest.set_word(at, handle.raw() as i32);
                        answer(0)
                    }
                    None => {
                        guest.set_word(at, 0);
                        answer(-1)
                    }
                }
            }
            _ => Err(Fault::Fatal(String::from("FS_FOpenFileByMode: bad mode"))),
        }
    }

    /// `FS_Read` / `FS_Write` (files.c:1528, :1585) in chunks,
    /// so a guest length past the allocation wraps through
    /// the masked addresses instead of allocating. Handle 0
    /// and a non-positive length are C's silent zero; a bad
    /// handle is `FS_FileForHandle`'s drop.
    fn fs_transfer(
        &mut self,
        trap: &Trap,
        guest: &mut dyn GuestAccess,
        read: bool,
    ) -> Result<(), Fault> {
        let (at, len, handle) = (trap.arg(1) as u32, trap.arg(2), trap.arg(3));
        if handle == 0 || len <= 0 {
            return Ok(());
        }
        if !(1..MAX_FILE_HANDLES).contains(&handle) {
            return Err(Fault::Drop(String::from("FS_FileForHandle: out of range")));
        }
        let file = FileHandle::new(handle as u32);
        let mut done = 0i32;
        while done < len {
            let chunk = (len - done).min(8192) as usize;
            if read {
                let mut buffer = alloc::vec![0u8; chunk];
                let n = self.engine.fs_read(file, &mut buffer);
                // A negative packed-arm error (files.c:1571)
                // writes nothing and ends the transfer, as
                // C's single FS_Read left the buffer alone;
                // the trap still answers 0 (sv_game.c:338).
                if n <= 0 {
                    break;
                }
                let n = (n as usize).min(chunk);
                guest.write_bytes(at.wrapping_add(done as u32), &buffer[..n]);
                if n < chunk {
                    break;
                }
            } else {
                let mut buffer = alloc::vec![0u8; chunk];
                guest.bytes(at.wrapping_add(done as u32), &mut buffer);
                let n = self.engine.fs_write(file, &buffer);
                if n < chunk {
                    break;
                }
            }
            done += chunk as i32;
        }
        Ok(())
    }
}

/// Writes a refreshed `vmCvar_t` copy (layout at the register
/// arm). The string buffer is `Q_strncpyz` over 256 bytes.
fn write_cvar_copy(guest: &mut dyn GuestAccess, at: u32, copy: &GuestCopy) {
    guest.set_word(at.wrapping_add(4), copy.modification_count);
    guest.set_float(at.wrapping_add(8), copy.value);
    guest.set_word(at.wrapping_add(12), copy.integer);
    guest.write_buffer(at.wrapping_add(16), 256, &copy.string, BufferFill::Strncpyz);
}

/// Writes `trace_t` (56 bytes; offsets verified 2026-12-24:
/// allsolid 0, startsolid 4, fraction 8, endpos 12, plane
/// normal 24, dist 36, type 40, signbits 41, surfaceFlags 44,
/// contents 48, entityNum 52). The pad bytes at 42-43 are
/// zero, as in C's memset trace struct copy.
fn write_trace(guest: &mut dyn GuestAccess, at: u32, trace: &Trace) {
    guest.set_word(at, trace.all_solid as i32);
    guest.set_word(at.wrapping_add(4), trace.start_solid as i32);
    guest.set_float(at.wrapping_add(8), trace.fraction);
    guest.set_vec3(at.wrapping_add(12), trace.end_pos.0);
    guest.set_vec3(at.wrapping_add(24), trace.plane.normal.0);
    guest.set_float(at.wrapping_add(36), trace.plane.dist);
    guest.set_byte(at.wrapping_add(40), trace.plane.plane_type);
    guest.set_byte(at.wrapping_add(41), trace.plane.sign_mask);
    guest.set_byte(at.wrapping_add(42), 0);
    guest.set_byte(at.wrapping_add(43), 0);
    guest.set_word(at.wrapping_add(44), trace.surface_flags);
    guest.set_word(at.wrapping_add(48), trace.contents);
    guest.set_word(at.wrapping_add(52), trace.entity_num);
}

/// `usercmd_t` guest layout (24 bytes, verified 2026-12-24):
/// serverTime, angles[3], buttons, then weapon, forwardmove,
/// rightmove, upmove as single bytes.
fn write_usercmd(guest: &mut dyn GuestAccess, at: u32, cmd: &server::UserCmd) {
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

fn read_usercmd(guest: &dyn GuestAccess, at: u32) -> server::UserCmd {
    server::UserCmd {
        server_time: guest.word(at),
        angles: [
            guest.word(at.wrapping_add(4)),
            guest.word(at.wrapping_add(8)),
            guest.word(at.wrapping_add(12)),
        ],
        buttons: guest.word(at.wrapping_add(16)),
        weapon: guest.byte(at.wrapping_add(20)),
        forward: guest.byte(at.wrapping_add(21)) as i8,
        right: guest.byte(at.wrapping_add(22)) as i8,
        up: guest.byte(at.wrapping_add(23)) as i8,
    }
}

impl<E: Engine> TrapSink for Dispatch<'_, E> {
    fn dispatch(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<TrapStep, Fault> {
        if self.record_traps {
            self.traps.push(*trap);
        }
        self.engine.transcript_before_trap(trap, guest.data());
        let step = match classify(trap.number) {
            TrapOwner::Core => self.core(trap, guest),
            TrapOwner::Botlib => self.botlib(trap, guest),
            // Remainder traps take the default arm until M3.8
            // fills them, named in `classify`.
            TrapOwner::Remainder | TrapOwner::Unknown => Err(Fault::Drop(format!(
                "Bad game system trap: {}",
                trap.number
            ))),
        }?;
        match step {
            TrapStep::Answer(value) => {
                self.engine.transcript_after_trap(trap, value, guest.data());
                self.observe(trap, value, guest);
                Ok(step)
            }
            TrapStep::Nested(_) => {
                self.unobserved.push(*trap);
                Ok(step)
            }
        }
    }

    fn nested_enter(&mut self, call: GameCall, depth: usize, guest: &dyn GuestAccess) {
        self.engine
            .transcript_before_call(call, depth, guest.data());
    }

    fn nested_exit(&mut self, call: GameCall, value: i32, depth: usize, guest: &dyn GuestAccess) {
        self.engine
            .transcript_after_call(call, value, depth, guest.data());
    }

    fn top_exit(&mut self, call: GameCall, value: i32, guest: &dyn GuestAccess) {
        self.engine
            .transcript_after_call(call, value, 1, guest.data());
    }

    fn nested_done(
        &mut self,
        _call: GameCall,
        answer: Result<GameAnswer, Fault>,
        guest: &mut dyn GuestAccess,
    ) -> Result<TrapStep, Fault> {
        // A fault inside the nested call unwinds everything,
        // as C's longjmp skipped the settling.
        answer?;
        let step = match self.pending.take() {
            Some(PendingTrap::DropClient { seat, reason }) => {
                let effects = self.server.finish_drop(seat, &reason);
                self.perform(effects, guest);
                self.next_queued(0, guest)?
            }
            Some(PendingTrap::UserCommand { .. }) => self.next_queued(0, guest)?,
            Some(PendingTrap::BotClientCommand { value, .. }) => self.next_queued(value, guest)?,
            None => TrapStep::Answer(0),
        };
        if let TrapStep::Answer(value) = step
            && let Some(trap) = self.unobserved.pop()
        {
            self.engine
                .transcript_after_trap(&trap, value, guest.data());
            self.observe(&trap, value, guest);
        }
        Ok(step)
    }
}

impl<E: Engine> Dispatch<'_, E> {
    /// The harness observer after a trap answers
    /// (`Harness_MatchGameTrap`, sv_harness.c:255): the
    /// service hashes and reads guest structs, and its
    /// goal-spoil verdict performs before the guest resumes.
    fn observe(&mut self, trap: &Trap, value: i32, guest: &dyn GuestAccess) {
        if let Some(handle) = self.engine.harness_game_trap(trap, value, guest) {
            self.engine.bot_spoil_goal(handle);
        }
    }
}

/// `floor` for the trap path, from `rust/math`: exact for
/// every finite f32, identity for inf/NaN as C's floor is.
fn floor_f32(value: f32) -> f32 {
    math::floor_f32(value)
}

/// `ceil`, as [`floor_f32`].
fn ceil_f32(value: f32) -> f32 {
    math::ceil_f32(value)
}

/// Typed host execution over the same dispatch state the
/// trap switch answers from. A native SDK module calls
/// these methods; a QVM module reaches the same domain,
/// engine services, and console through word frames. The
/// bodies mirror the core trap arms at typed granularity:
/// no guest memory, no buffer rules, no encoding back into
/// traps. Where a stock trap could re-enter the game
/// (reliable-command overflow drop, drop-client), the
/// nested call rides the `HostStep` protocol the contract
/// names, or the deferred queue for the methods whose
/// contract return cannot carry a step.
impl<E: Engine> Dispatch<'_, E> {
    fn cvar_value_of(&self, name: &str) -> sdk_types::CvarValue {
        match self.console.cvars.by_name(name.as_bytes()) {
            Some(cvar) => sdk_types::CvarValue {
                value: cvar.value,
                integer: cvar.integer,
                string: String::from_utf8_lossy(&cvar.string).into_owned(),
            },
            None => sdk_types::CvarValue::default(),
        }
    }

    /// `perform` for the typed face: seat sv_flags come
    /// from the cache `link_entity` maintains (the typed
    /// contract lends the world only to world methods, so
    /// a seat flag read here cannot borrow it), and a bot
    /// mark clear queues for the host to apply through
    /// `with_world` after the call.
    fn perform_typed(&mut self, effects: Vec<SeatEffect>) {
        for effect in effects {
            match effect {
                SeatEffect::ResendConfigstrings { seat } => {
                    let hides =
                        self.typed_sv_flags.get(seat).copied().unwrap_or(0) & SVF_NOSERVERINFO != 0;
                    for command in self.server.owed_configstring_commands(seat, hides) {
                        self.post(seat, &command);
                    }
                }
                SeatEffect::BotFree { seat } => self.bot_clears.push(seat),
                other => {
                    // The remaining effects do not read guest
                    // state; route them through the trap
                    // perform with an empty guest view. The
                    // two guest-reading arms are handled
                    // above, so the empty view is never read.
                    let mut empty = super::game::GuestBytes::new(16);
                    self.perform(alloc::vec![other], &mut empty);
                }
            }
        }
    }

    fn start_pending_typed(
        &mut self,
        pending: PendingTrap,
    ) -> Result<game_api::GameStep, sdk_types::ModuleFault> {
        match pending {
            PendingTrap::DropClient { seat, reason } => match self.server.begin_drop(seat, &reason)
            {
                DropStep::AlreadyZombie => self.next_queued_typed(),
                DropStep::AskGame { effects, .. } => {
                    self.perform_typed(effects);
                    *self.pending = Some(PendingTrap::DropClient { seat, reason });
                    Ok(sdk_types::HostStep::Nested(
                        game_api::GameCall::ClientDisconnect {
                            seat: sdk_types::Seat::new(seat as u32),
                        },
                    ))
                }
            },
            PendingTrap::BotClientCommand {
                seat,
                command,
                value: _,
            } => {
                let state = self.server.seats().get(seat).map(|slot| slot.state);
                if !matches!(state, Some(SeatState::Primed | SeatState::Active)) {
                    return self.next_queued_typed();
                }
                let mut words = Tokens::default();
                words.split(&command, false);
                words.sanitize();
                *self.command_argv = (0..words.count()).map(|n| words.arg(n).to_vec()).collect();
                *self.pending = Some(PendingTrap::BotClientCommand {
                    seat,
                    command,
                    value: 0,
                });
                Ok(sdk_types::HostStep::Nested(
                    game_api::GameCall::ClientCommand {
                        seat: sdk_types::Seat::new(seat as u32),
                    },
                ))
            }
            PendingTrap::UserCommand { seat } => {
                *self.pending = Some(PendingTrap::UserCommand { seat });
                Ok(sdk_types::HostStep::Nested(
                    game_api::GameCall::ClientThink {
                        seat: sdk_types::Seat::new(seat as u32),
                    },
                ))
            }
        }
    }

    fn next_queued_typed(&mut self) -> Result<game_api::GameStep, sdk_types::ModuleFault> {
        if self.queue.is_empty() {
            return Ok(sdk_types::HostStep::Done(()));
        }
        let next = self.queue.remove(0);
        self.start_pending_typed(next)
    }

    /// Drain queued nested work into the deferred list for
    /// methods whose return cannot carry a step. The native
    /// slot dispatches these against the module after the
    /// current call answers, then resumes each through
    /// `GameHost::resume`, in order.
    fn defer_queued(&mut self) {
        while !self.queue.is_empty() && self.pending.is_none() {
            match self.next_queued_typed() {
                Ok(sdk_types::HostStep::Nested(call)) => self.deferred.push(call),
                _ => break,
            }
        }
    }
}

impl<E: Engine> super::game::GameSink for Dispatch<'_, E> {
    fn game_host(&mut self) -> &mut dyn game_api::GameHost {
        self
    }
    fn take_deferred(&mut self) -> Vec<game_api::GameCall> {
        core::mem::take(&mut self.deferred)
    }
}

impl<E: Engine> game_api::LegacyBotlib for Dispatch<'_, E> {}

impl<E: Engine> game_api::GameHost for Dispatch<'_, E> {
    fn print(&mut self, message: &str) {
        self.line(message.as_bytes().to_vec());
    }
    fn milliseconds(&mut self) -> i32 {
        self.engine.milliseconds()
    }
    fn cvar_register(&mut self, name: &str, default: &str, flags: u32) -> sdk_types::CvarValue {
        let result = self.console.cvars.register(
            name.as_bytes(),
            default.as_bytes(),
            flags,
            &mut self.console.out,
        );
        self.drain_console();
        if let Err(fault) = result {
            self.line(format!("cvar_register {name}: {fault:?}\n").into_bytes());
        }
        self.cvar_value_of(name)
    }
    fn cvar_update(&mut self, name: &str) -> sdk_types::CvarValue {
        self.cvar_value_of(name)
    }
    fn cvar_set(&mut self, name: &str, value: &str) {
        let result = self.console.cvars.set_safe(
            name.as_bytes(),
            Some(value.as_bytes()),
            &mut self.console.out,
        );
        self.drain_console();
        if let Err(fault) = result {
            self.line(format!("cvar_set {name}: {fault:?}\n").into_bytes());
        }
    }
    fn cvar_value(&mut self, name: &str) -> sdk_types::CvarValue {
        self.cvar_value_of(name)
    }
    fn cvar_reset(&mut self, name: &str) {
        let result = self
            .console
            .cvars
            .set_safe(name.as_bytes(), None, &mut self.console.out);
        self.drain_console();
        if let Err(fault) = result {
            self.line(format!("cvar_reset {name}: {fault:?}\n").into_bytes());
        }
    }
    fn configstring(&mut self, index: usize) -> String {
        self.server
            .bulletin()
            .entry(index)
            .map(|entry| String::from_utf8_lossy(entry).into_owned())
            .unwrap_or_default()
    }
    fn set_configstring(&mut self, index: usize, value: &str) {
        if index >= server::ENTRIES {
            self.line(format!("SV_SetConfigstring: bad index {index}\n").into_bytes());
            return;
        }
        let readers: Vec<BulletinReader> = (0..self.max_clients())
            .map(|seat| BulletinReader {
                standing: match self.server.seats()[seat].state {
                    SeatState::Primed => Standing::Loading,
                    SeatState::Active => Standing::Present,
                    _ => Standing::Away,
                },
                hides_server_info: self.typed_sv_flags.get(seat).copied().unwrap_or(0)
                    & SVF_NOSERVERINFO
                    != 0,
            })
            .collect();
        let tell =
            self.server
                .bulletin_mut()
                .post(index, value.as_bytes(), self.facts.live, &readers);
        if let Ok(Some(tell)) = tell {
            let lines: Vec<Vec<u8>> = self
                .server
                .bulletin()
                .notices(index)
                .map(|notices| notices.map(|notice| notice.line()).collect())
                .unwrap_or_default();
            for seat in 0..self.max_clients() {
                if tell >> seat & 1 == 1 {
                    for line in &lines {
                        self.post(seat, line);
                    }
                }
            }
        }
        self.defer_queued();
    }
    fn userinfo(&mut self, seat: sdk_types::Seat) -> String {
        self.server
            .seats()
            .get(seat.index())
            .map(|slot| String::from_utf8_lossy(&slot.userinfo).into_owned())
            .unwrap_or_default()
    }
    fn set_userinfo(&mut self, seat: sdk_types::Seat, value: &str) {
        let Some(slot) = self.server.seats_mut().get_mut(seat.index()) else {
            return;
        };
        let text = value.as_bytes();
        let name = netcode::info::value(text, b"name");
        slot.name = name[..name.len().min(NAME_LIMIT)].to_vec();
        slot.userinfo = text[..text.len().min(1023)].to_vec();
    }
    fn send_console_command(&mut self, command: &str) {
        if !command.is_empty() {
            self.console_commands.push(command.as_bytes().to_vec());
        }
    }
    fn send_server_command(
        &mut self,
        seat: Option<sdk_types::Seat>,
        command: &str,
    ) -> Result<game_api::GameStep, sdk_types::ModuleFault> {
        if command.len() > 1022 {
            return Ok(sdk_types::HostStep::Done(()));
        }
        match seat {
            None => self.broadcast(command.as_bytes()),
            Some(seat) => {
                if seat.index() < self.max_clients() {
                    self.post(seat.index(), command.as_bytes());
                }
            }
        }
        self.next_queued_typed()
    }
    fn drop_client(
        &mut self,
        seat: sdk_types::Seat,
        reason: &str,
    ) -> Result<game_api::GameStep, sdk_types::ModuleFault> {
        if seat.index() >= self.max_clients() {
            return Ok(sdk_types::HostStep::Done(()));
        }
        self.queue.push(PendingTrap::DropClient {
            seat: seat.index(),
            reason: reason.as_bytes().to_vec(),
        });
        self.next_queued_typed()
    }
    fn link_entity(&mut self, world: &mut dyn game_api::WorldEntities, number: usize) {
        if number < self.typed_sv_flags.len() {
            self.typed_sv_flags[number] = world.entity(number).sv_flags;
        }
        if let Some(space) = self.space.as_ref() {
            let report = self.server.link_entity(world, space, number);
            if self.facts.loading {
                let absmin = world.entity(number).absmin;
                for _ in 0..report.crowded {
                    self.line(
                        format!(
                            "Object {number} touching 3 areas at {:.6} {:.6} {:.6}\n",
                            absmin[0], absmin[1], absmin[2]
                        )
                        .into_bytes(),
                    );
                }
            }
        }
    }
    fn unlink_entity(&mut self, world: &mut dyn game_api::WorldEntities, number: usize) {
        self.server.unlink_entity(world, number);
    }
    fn entities_in_box(
        &mut self,
        world: &dyn game_api::WorldEntities,
        mins: [f32; 3],
        maxs: [f32; 3],
        list: &mut [i32],
    ) -> usize {
        let query = Bounds { mins, maxs };
        let mut found = Found::default();
        self.server
            .area_entities(world, &query, list.len(), &mut found);
        for (slot, number) in list.iter_mut().zip(found.numbers.iter()) {
            *slot = i32::from(*number);
        }
        for _ in 0..found.overflows {
            self.line(b"SV_AreaEntities: MAXCOUNT\n".to_vec());
        }
        found.numbers.len()
    }
    fn trace(
        &mut self,
        world: &dyn game_api::WorldEntities,
        start: [f32; 3],
        mins: [f32; 3],
        maxs: [f32; 3],
        end: [f32; 3],
        pass_entity: i32,
        content_mask: i32,
    ) -> sdk_types::Trace {
        self.trace_typed(
            world,
            start,
            mins,
            maxs,
            end,
            pass_entity,
            content_mask,
            false,
        )
    }
    fn trace_capsule(
        &mut self,
        world: &dyn game_api::WorldEntities,
        start: [f32; 3],
        mins: [f32; 3],
        maxs: [f32; 3],
        end: [f32; 3],
        pass_entity: i32,
        content_mask: i32,
    ) -> sdk_types::Trace {
        self.trace_typed(
            world,
            start,
            mins,
            maxs,
            end,
            pass_entity,
            content_mask,
            true,
        )
    }
    // idtech3-skeletal S3: the typed server host answers hit
    // lists. S2 added the trait method and the server query on
    // a branch without the typed host; this is the join.
    fn trace_hits(
        &mut self,
        world: &dyn game_api::WorldEntities,
        query: &sdk_types::TraceQuery,
        out: &mut sdk_types::HitList,
    ) {
        let Some(space) = self.space.as_mut() else {
            out.clear();
            return;
        };
        let mut collision = Collision {
            space,
            scratch: self.scratch,
            rules: self.facts.rules,
            trig: &self.facts.trig,
        };
        let mut found = Found::default();
        match self
            .server
            .trace_hits(world, &mut collision, query, &mut found, out)
        {
            Ok(tally) => {
                for _ in 0..tally.overflows {
                    self.line(b"SV_AreaEntities: MAXCOUNT\n".to_vec());
                }
            }
            Err(error) => {
                out.clear();
                self.line(format!("trace_hits: {error:?}\n").into_bytes());
            }
        }
    }
    fn point_contents(
        &mut self,
        world: &dyn game_api::WorldEntities,
        point: [f32; 3],
        pass_entity: i32,
    ) -> i32 {
        let Some(space) = self.space.as_mut() else {
            return 0;
        };
        let mut collision = Collision {
            space,
            scratch: self.scratch,
            rules: self.facts.rules,
            trig: &self.facts.trig,
        };
        let mut found = Found::default();
        match self.server.point_contents(
            world,
            &mut collision,
            Vec3(point),
            pass_entity,
            &mut found,
        ) {
            Ok(probe) => {
                for _ in 0..probe.tally.overflows {
                    self.line(b"SV_AreaEntities: MAXCOUNT\n".to_vec());
                }
                probe.value
            }
            Err(error) => {
                self.line(format!("point_contents: {error:?}\n").into_bytes());
                0
            }
        }
    }
    fn in_pvs(&mut self, eye: [f32; 3], target: [f32; 3]) -> bool {
        match self.space.as_ref() {
            Some(space) => self
                .server
                .in_pvs(space, Vec3(eye), Vec3(target), self.facts.no_areas)
                .map(|glance| glance.seen)
                .unwrap_or(true),
            None => true,
        }
    }
    fn in_pvs_ignore_portals(&mut self, eye: [f32; 3], target: [f32; 3]) -> bool {
        match self.space.as_ref() {
            Some(space) => self
                .server
                .in_pvs_ignore_portals(space, Vec3(eye), Vec3(target))
                .map(|glance| glance.seen)
                .unwrap_or(true),
            None => true,
        }
    }
    fn set_brush_model(
        &mut self,
        world: &mut dyn game_api::WorldEntities,
        number: usize,
        name: &str,
    ) {
        // SV_SetBrushModel (sv_game.c:112) at typed
        // granularity: modelindex from "*N", bounds from
        // the submodel, bmodel set, contents -1, then link.
        let Some(rest) = name.strip_prefix('*') else {
            self.line(format!("SV_SetBrushModel: {name} isn't a brush model\n").into_bytes());
            return;
        };
        let index: i32 = rest.trim().parse().unwrap_or(0);
        world.set_modelindex(number, index);
        if let Some(bounds) = self.space.as_ref().and_then(|space| {
            space
                .submodel_handle(index)
                .ok()
                .and_then(|handle| space.bounds_of(handle).ok())
        }) {
            world.set_bounds(number, bounds.mins.0, bounds.maxs.0);
        }
        world.set_bmodel(number, true);
        world.set_contents(number, -1);
        self.link_entity(world, number);
    }
    fn user_cmd(&mut self, seat: sdk_types::Seat) -> Option<sdk_types::UserCmd> {
        self.server
            .seats()
            .get(seat.index())
            .map(|slot| slot.last_usercmd)
    }
    fn read_file(&mut self, name: &str) -> Option<Vec<u8>> {
        let (file, len) = self.engine.fs_open_read(name.as_bytes())?;
        let mut bytes = alloc::vec![0u8; len];
        let read = self.engine.fs_read(file, &mut bytes);
        bytes.truncate(read.max(0) as usize);
        self.engine.fs_close(file);
        Some(bytes)
    }
    fn write_file(&mut self, name: &str, bytes: &[u8]) -> bool {
        let Some(file) = self
            .engine
            .fs_open_write(name.as_bytes(), FsWriteMode::Write)
        else {
            return false;
        };
        let written = self.engine.fs_write(file, bytes);
        self.engine.fs_close(file);
        written == bytes.len()
    }
    fn file_list(&mut self, directory: &str, extension: &str) -> Vec<String> {
        self.engine
            .fs_file_list(directory.as_bytes(), extension.as_bytes())
            .iter()
            .map(|name| String::from_utf8_lossy(name).into_owned())
            .collect()
    }
    fn argv(&mut self) -> Vec<String> {
        self.command_argv
            .iter()
            .map(|arg| String::from_utf8_lossy(arg).into_owned())
            .collect()
    }
    fn real_time(&mut self) -> i32 {
        self.facts.real_time
    }
    fn server_info(&mut self) -> String {
        String::from_utf8_lossy(&self.facts.serverinfo).into_owned()
    }
    fn adjust_area_portal_state(&mut self, entity: usize, open: bool) {
        let areas = self
            .server
            .entities()
            .get(entity)
            .map(|data| data.areas)
            .unwrap_or([-1, -1]);
        if areas[1] != -1
            && let Some(space) = self.space.as_mut()
        {
            let _ = space.set_area_portal(areas[0], areas[1], open);
        }
    }
    fn areas_connected(&mut self, area1: i32, area2: i32) -> bool {
        match self.space.as_ref() {
            Some(space) => space
                .are_areas_joined(area1, area2, self.facts.no_areas)
                .unwrap_or(false),
            None => true,
        }
    }
    fn entity_contact(
        &mut self,
        world: &dyn game_api::WorldEntities,
        mins: [f32; 3],
        maxs: [f32; 3],
        entity: usize,
        capsule: bool,
    ) -> bool {
        let Some(space) = self.space.as_mut() else {
            return false;
        };
        let mut collision = Collision {
            space,
            scratch: self.scratch,
            rules: self.facts.rules,
            trig: &self.facts.trig,
        };
        let sweep = Sweep {
            start: Vec3([0.0; 3]),
            end: Vec3([0.0; 3]),
            bounds: ClipBounds {
                mins: Vec3(mins),
                maxs: Vec3(maxs),
            },
            mask: -1,
            capsule,
        };
        self.server
            .clip_to_entity(world, &mut collision, sweep, entity as i32)
            .map(|probe| probe.value.start_solid)
            .unwrap_or(false)
    }
    fn bot_allocate_client(&mut self) -> Option<sdk_types::Seat> {
        let now = self.server.clocks().server_time;
        match self.server.allocate_bot(now) {
            Some(seat) if seat < self.max_clients() => Some(sdk_types::Seat::new(seat as u32)),
            _ => None,
        }
    }
    fn bot_free_client(&mut self, seat: sdk_types::Seat) {
        if seat.index() < self.max_clients() {
            self.server.free_bot_client(seat.index());
            self.bot_clears.push(seat.index());
        }
    }
    fn entity_token(&mut self) -> Option<String> {
        // COM_Parse with line breaks, the entity-token trap
        // body at typed granularity. None only at the end
        // with an empty token (sv_game.c:425).
        let (text, at) = &*self.entity_parse;
        let mut lines = formats::tokens::Lines::start();
        let mut out = [0u8; formats::tokens::MAX_TOKEN];
        let next = formats::tokens::next(text.as_slice(), *at, true, &mut lines, &mut out);
        let end = out.iter().position(|&b| b == 0).unwrap_or(out.len());
        let token = out[..end].to_vec();
        match next {
            Some(next) => {
                self.entity_parse.1 = next;
                Some(String::from_utf8_lossy(&token).into_owned())
            }
            None => {
                self.entity_parse.1 = self.entity_parse.0.len();
                (!token.is_empty()).then(|| String::from_utf8_lossy(&token).into_owned())
            }
        }
    }
    fn debug_polygon_create(&mut self, color: i32, points: &[[f32; 3]]) -> Option<i32> {
        Some(self.engine.bot_debug_polygon_create(color, points))
    }
    fn debug_polygon_delete(&mut self, handle: i32) {
        self.engine.bot_debug_polygon_delete(handle);
    }
    fn resume(
        &mut self,
        _call: game_api::GameCall,
        _answer: game_api::GameAnswer,
    ) -> Result<game_api::GameStep, sdk_types::ModuleFault> {
        match self.pending.take() {
            Some(PendingTrap::DropClient { seat, reason }) => {
                let effects = self.server.finish_drop(seat, &reason);
                self.perform_typed(effects);
                self.next_queued_typed()
            }
            Some(_) => self.next_queued_typed(),
            None => Ok(sdk_types::HostStep::Done(())),
        }
    }
}

impl<E: Engine> Dispatch<'_, E> {
    #[allow(clippy::too_many_arguments)]
    fn trace_typed(
        &mut self,
        world: &dyn game_api::WorldEntities,
        start: [f32; 3],
        mins: [f32; 3],
        maxs: [f32; 3],
        end: [f32; 3],
        pass_entity: i32,
        content_mask: i32,
        capsule: bool,
    ) -> sdk_types::Trace {
        let Some(space) = self.space.as_mut() else {
            return sdk_types::Trace {
                end,
                ..sdk_types::Trace::default()
            };
        };
        let mut collision = Collision {
            space,
            scratch: self.scratch,
            rules: self.facts.rules,
            trig: &self.facts.trig,
        };
        let sweep = Sweep {
            start: Vec3(start),
            end: Vec3(end),
            bounds: ClipBounds {
                mins: Vec3(mins),
                maxs: Vec3(maxs),
            },
            mask: content_mask,
            capsule,
        };
        let mut found = Found::default();
        match self
            .server
            .trace_with_box(world, &mut collision, sweep, pass_entity, &mut found)
        {
            Ok(probe) => {
                for _ in 0..probe.tally.overflows {
                    self.line(b"SV_AreaEntities: MAXCOUNT\n".to_vec());
                }
                let hit_box = probe.value.hit_box;
                let trace = probe.value.trace;
                sdk_types::Trace {
                    fraction: trace.fraction,
                    end: trace.end_pos.0,
                    plane_normal: trace.plane.normal.0,
                    plane_dist: trace.plane.dist,
                    surface_flags: trace.surface_flags,
                    contents: trace.contents,
                    entity: trace.entity_num,
                    all_solid: trace.all_solid,
                    start_solid: trace.start_solid,
                    hit_box,
                }
            }
            Err(error) => {
                self.line(format!("trace: {error:?}\n").into_bytes());
                sdk_types::Trace {
                    end,
                    ..sdk_types::Trace::default()
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server_host::engine::PakChecksums;
    use crate::server_host::game::GuestBytes;
    use alloc::collections::BTreeMap;
    use alloc::vec;

    /// Recorded engine services for dispatch tests.
    #[derive(Default)]
    struct FakeEngine {
        now: i32,
        files: BTreeMap<Vec<u8>, Vec<u8>>,
        open: BTreeMap<u32, (Vec<u8>, usize)>,
        next_handle: u32,
        bot_answer: BotTrapAnswer,
        bot_traps: Vec<i32>,
        observed: Vec<(i32, i32)>,
        spoil: Option<i32>,
        spoiled: Vec<i32>,
        usercmds: Vec<(usize, bool)>,
        fail_read: bool,
    }

    impl Engine for FakeEngine {
        fn milliseconds(&mut self) -> i32 {
            self.now
        }
        fn send_packet(&mut self, _to: &Address, _packet: &[u8]) {}
        fn netchan_transmit(&mut self, _seat: usize, _message: &[u8]) {}
        fn netchan_transmit_next_fragment(&mut self, _seat: usize) -> (bool, usize) {
            (false, 0)
        }
        fn netchan_process(
            &mut self,
            _seat: usize,
            _packet: &[u8],
            _message: &mut Vec<u8>,
        ) -> bool {
            false
        }
        fn fs_open_read(&mut self, name: &[u8]) -> Option<(FileHandle, usize)> {
            let data = self.files.get(name)?.clone();
            self.next_handle += 1;
            let handle = self.next_handle;
            let len = data.len();
            self.open.insert(handle, (data, 0));
            Some((FileHandle::new(handle), len))
        }
        fn fs_read(&mut self, file: FileHandle, buffer: &mut [u8]) -> i32 {
            if self.fail_read {
                return -5;
            }
            let Some((data, at)) = self.open.get_mut(&file.raw()) else {
                return 0;
            };
            let n = buffer.len().min(data.len().saturating_sub(*at));
            buffer[..n].copy_from_slice(&data[*at..*at + n]);
            *at += n;
            n as i32
        }
        fn fs_write(&mut self, file: FileHandle, bytes: &[u8]) -> usize {
            let Some((data, at)) = self.open.get_mut(&file.raw()) else {
                return 0;
            };
            if *at + bytes.len() > data.len() {
                data.resize(*at + bytes.len(), 0);
            }
            data[*at..*at + bytes.len()].copy_from_slice(bytes);
            *at += bytes.len();
            bytes.len()
        }
        fn fs_open_write(&mut self, name: &[u8], mode: FsWriteMode) -> Option<FileHandle> {
            self.next_handle += 1;
            let handle = self.next_handle;
            let data = match mode {
                FsWriteMode::Write => Vec::new(),
                _ => self.files.get(name).cloned().unwrap_or_default(),
            };
            let at = if mode == FsWriteMode::Write {
                0
            } else {
                data.len()
            };
            self.open.insert(handle, (data, at));
            Some(FileHandle::new(handle))
        }
        fn fs_seek(&mut self, file: FileHandle, offset: i32, origin: FsSeek) -> i32 {
            let Some((data, at)) = self.open.get_mut(&file.raw()) else {
                return -1;
            };
            let base = match origin {
                FsSeek::Set => 0,
                FsSeek::Cur => *at as i32,
                FsSeek::End => data.len() as i32,
            };
            *at = (base + offset).max(0) as usize;
            0
        }
        fn fs_file_list(&mut self, path: &[u8], _extension: &[u8]) -> Vec<Vec<u8>> {
            self.files
                .keys()
                .filter(|name| name.starts_with(path))
                .cloned()
                .collect()
        }
        fn fs_close(&mut self, file: FileHandle) {
            if let Some((data, _)) = self.open.remove(&file.raw()) {
                // Written files land under their open name in
                // the real FS; the fake keeps one slot.
                self.files.insert(b"written".to_vec(), data);
            }
        }
        fn fs_checksums(&mut self) -> PakChecksums {
            PakChecksums::default()
        }
        fn bot_trap(&mut self, _world: &mut dyn BotWorld, trap: &Trap) -> BotTrapAnswer {
            self.bot_traps.push(trap.number);
            core::mem::take(&mut self.bot_answer)
        }
        fn bot_setup(&mut self, _world: &mut dyn BotWorld) -> BotTrapAnswer {
            core::mem::take(&mut self.bot_answer)
        }
        fn bot_shutdown(&mut self, _world: &mut dyn BotWorld) -> BotTrapAnswer {
            core::mem::take(&mut self.bot_answer)
        }
        fn bot_load_map(&mut self, _world: &mut dyn BotWorld, _name: &[u8]) -> BotTrapAnswer {
            core::mem::take(&mut self.bot_answer)
        }
        fn harness_game_trap(
            &mut self,
            trap: &Trap,
            ret: i32,
            _guest: &dyn GuestAccess,
        ) -> Option<i32> {
            self.observed.push((trap.number, ret));
            self.spoil.take()
        }
        fn bot_spoil_goal(&mut self, handle: i32) {
            self.spoiled.push(handle);
        }
        fn harness_usercmd(&mut self, seat: usize, loopback: bool, _cmd: &mut server::UserCmd) {
            self.usercmds.push((seat, loopback));
        }
        fn harness_entity_fault(&mut self, _bots: &[usize]) -> Option<usize> {
            None
        }
        fn harness_tick(&mut self, _tick: &crate::server_host::engine::HarnessTick) -> (i32, i32) {
            (0, 0)
        }
        fn bot_debug_polygon_create(&mut self, _color: i32, _points: &[[f32; 3]]) -> i32 {
            0
        }
        fn bot_debug_polygon_delete(&mut self, _id: i32) {}
    }

    struct Fixture {
        server: Server,
        engine: FakeEngine,
        console: Console,
        traps: Vec<Trap>,
        argv: Vec<Vec<u8>>,
        located: Option<LocatedData>,
        entity_parse: (Vec<u8>, usize),
        space: Option<Space>,
        scratch: Scratch,
        facts: TrapFacts,
        lines: Vec<Vec<u8>>,
        commands: Vec<Vec<u8>>,
        pending: Option<PendingTrap>,
        guest: GuestBytes,
    }

    impl Fixture {
        fn new() -> Self {
            let mut server = Server::new();
            server.resize(4, 64);
            Fixture {
                server,
                engine: FakeEngine::default(),
                console: Console::new(),
                traps: Vec::new(),
                argv: Vec::new(),
                located: None,
                entity_parse: (Vec::new(), 0),
                space: None,
                scratch: Scratch::default(),
                facts: TrapFacts {
                    max_clients: 4,
                    live: true,
                    trig: |angle| (angle.sin(), angle.cos()),
                    ..TrapFacts::default()
                },
                lines: Vec::new(),
                commands: Vec::new(),
                pending: None,
                guest: GuestBytes::new(1 << 16),
            }
        }

        fn dispatch(&mut self, trap: Trap) -> Result<TrapStep, Fault> {
            let mut dispatch = Dispatch {
                server: &mut self.server,
                engine: &mut self.engine,
                console: &mut self.console,
                traps: &mut self.traps,
                command_argv: &mut self.argv,
                located: &mut self.located,
                entity_parse: &mut self.entity_parse,
                space: &mut self.space,
                scratch: &mut self.scratch,
                facts: &self.facts,
                console_lines: &mut self.lines,
                console_commands: &mut self.commands,
                pending: &mut self.pending,
                record_traps: true,
                queue: Vec::new(),
                typed_sv_flags: [0; 64],
                bot_clears: Vec::new(),
                deferred: Vec::new(),
                unobserved: Vec::new(),
            };
            // Queue and unobserved live in the dispatch for
            // one call in production; tests that nest drive
            // nested_done through the same dispatch below.
            dispatch.dispatch(&trap, &mut self.guest)
        }

        /// Dispatches and, while the trap suspends, answers
        /// each nested call with Done, as the game would.
        fn run(&mut self, trap: Trap) -> Result<i32, Fault> {
            let mut dispatch = Dispatch {
                server: &mut self.server,
                engine: &mut self.engine,
                console: &mut self.console,
                traps: &mut self.traps,
                command_argv: &mut self.argv,
                located: &mut self.located,
                entity_parse: &mut self.entity_parse,
                space: &mut self.space,
                scratch: &mut self.scratch,
                facts: &self.facts,
                console_lines: &mut self.lines,
                console_commands: &mut self.commands,
                pending: &mut self.pending,
                record_traps: true,
                queue: Vec::new(),
                typed_sv_flags: [0; 64],
                bot_clears: Vec::new(),
                deferred: Vec::new(),
                unobserved: Vec::new(),
            };
            let mut step = dispatch.dispatch(&trap, &mut self.guest)?;
            loop {
                match step {
                    TrapStep::Answer(value) => return Ok(value),
                    TrapStep::Nested(call) => {
                        step = dispatch.nested_done(call, Ok(GameAnswer::Done), &mut self.guest)?;
                    }
                }
            }
        }

        fn put(&mut self, at: u32, text: &[u8]) {
            self.guest.write_bytes(at, text);
            self.guest.set_byte(at + text.len() as u32, 0);
        }

        fn text(&self, at: u32) -> Vec<u8> {
            self.guest.string(at)
        }
    }

    #[test]
    fn print_error_milliseconds_and_bad_trap() {
        let mut fx = Fixture::new();
        fx.engine.now = 1234;
        fx.put(100, b"hello\n");
        assert_eq!(fx.run(Trap::new(number::G_PRINT, &[100])).unwrap(), 0);
        assert_eq!(fx.lines, vec![b"hello\n".to_vec()]);
        assert_eq!(
            fx.run(Trap::new(number::G_MILLISECONDS, &[])).unwrap(),
            1234
        );
        fx.put(200, b"boom");
        assert_eq!(
            fx.run(Trap::new(number::G_ERROR, &[200])),
            Err(Fault::Drop(String::from("boom")))
        );
        // Unknown and remainder numbers take the default arm.
        for bad in [46, 99, 112, 212, 582, -1] {
            assert_eq!(
                fx.run(Trap::new(bad, &[])),
                Err(Fault::Drop(format!("Bad game system trap: {bad}"))),
                "{bad}"
            );
        }
        // The observer saw the answered traps, not the faults.
        assert_eq!(
            fx.engine.observed,
            vec![(number::G_PRINT, 0), (number::G_MILLISECONDS, 1234)]
        );
    }

    #[test]
    fn cvar_family_guest_copy_and_buffer_fills() {
        let mut fx = Fixture::new();
        fx.put(100, b"g_test");
        fx.put(200, b"42");
        // Register: guest copy at 1000.
        fx.run(Trap::new(number::G_CVAR_REGISTER, &[1000, 100, 200, 0]))
            .unwrap();
        let handle = fx.guest.word(1000);
        assert!(handle >= 0);
        assert_eq!(
            fx.guest.word(1004),
            fx.console
                .cvars
                .slot(handle as usize)
                .unwrap()
                .modification_count
        );
        assert_eq!(fx.guest.word(1012), 42);
        assert_eq!(fx.text(1016), b"42");
        // String buffer zero-fills past the text.
        fx.guest.write_bytes(2000, &[0xaa; 16]);
        fx.run(Trap::new(
            number::G_CVAR_VARIABLE_STRING_BUFFER,
            &[100, 2000, 16],
        ))
        .unwrap();
        assert_eq!(&fx.guest.data()[2000..2005], b"42\0\0\0");
        // Missing cvar touches one byte only.
        fx.put(300, b"g_missing");
        fx.guest.write_bytes(2100, &[0xaa; 8]);
        fx.run(Trap::new(
            number::G_CVAR_VARIABLE_STRING_BUFFER,
            &[300, 2100, 8],
        ))
        .unwrap();
        assert_eq!(fx.guest.byte(2100), 0);
        assert_eq!(fx.guest.byte(2101), 0xaa);
        assert_eq!(
            fx.run(Trap::new(number::G_CVAR_VARIABLE_INTEGER_VALUE, &[300]))
                .unwrap(),
            0
        );
        // Set, then update refreshes the copy.
        fx.put(400, b"7");
        fx.run(Trap::new(number::G_CVAR_SET, &[100, 400])).unwrap();
        fx.run(Trap::new(number::G_CVAR_UPDATE, &[1000])).unwrap();
        assert_eq!(fx.guest.word(1012), 7);
        assert_eq!(fx.text(1016), b"7");
    }

    #[test]
    fn argv_reads_host_tokenized_command() {
        let mut fx = Fixture::new();
        fx.argv = vec![b"say".to_vec(), b"hi there".to_vec()];
        assert_eq!(fx.run(Trap::new(number::G_ARGC, &[])).unwrap(), 2);
        fx.guest.write_bytes(1000, &[0xaa; 16]);
        fx.run(Trap::new(number::G_ARGV, &[1, 1000, 16])).unwrap();
        assert_eq!(fx.text(1000), b"hi there");
        assert_eq!(fx.guest.byte(1009), 0);
        // Out of range reads empty, still zero-filled.
        fx.guest.write_bytes(1100, &[0xaa; 8]);
        fx.run(Trap::new(number::G_ARGV, &[9, 1100, 8])).unwrap();
        assert!(fx.guest.data()[1100..1108].iter().all(|&b| b == 0));
    }

    #[test]
    fn fs_family_modes_handles_and_seek() {
        let mut fx = Fixture::new();
        fx.engine
            .files
            .insert(b"maps/x.txt".to_vec(), b"abcdef".to_vec());
        fx.put(100, b"maps/x.txt");
        // Read open returns the length, handle in guest.
        assert_eq!(
            fx.run(Trap::new(number::G_FS_FOPEN_FILE, &[100, 1000, 0]))
                .unwrap(),
            6
        );
        let handle = fx.guest.word(1000);
        assert!(handle > 0);
        fx.run(Trap::new(number::G_FS_READ, &[2000, 3, handle]))
            .unwrap();
        assert_eq!(&fx.guest.data()[2000..2003], b"abc");
        // Punch 3 negative: a failing packed read answers
        // the trap 0 as C does (sv_game.c:338) and leaves
        // guest memory untouched; the negative count itself
        // reaches the download domain through fs_read.
        fx.engine.fail_read = true;
        fx.guest.write_bytes(2050, &[0xaa; 4]);
        assert_eq!(
            fx.run(Trap::new(number::G_FS_READ, &[2050, 4, handle]))
                .unwrap(),
            0
        );
        assert_eq!(&fx.guest.data()[2050..2054], &[0xaa; 4]);
        fx.engine.fail_read = false;
        // Seek cur/end/set origins are 0/1/2.
        fx.run(Trap::new(number::G_FS_SEEK, &[handle, -1, 0]))
            .unwrap();
        fx.run(Trap::new(number::G_FS_READ, &[2010, 1, handle]))
            .unwrap();
        assert_eq!(fx.guest.byte(2010), b'c');
        assert_eq!(
            fx.run(Trap::new(number::G_FS_SEEK, &[handle, 0, 9])),
            Err(Fault::Fatal(String::from("Bad origin in FS_Seek")))
        );
        fx.run(Trap::new(number::G_FS_FCLOSE_FILE, &[handle]))
            .unwrap();
        // Missing file: -1, handle zero.
        fx.put(200, b"nope.txt");
        assert_eq!(
            fx.run(Trap::new(number::G_FS_FOPEN_FILE, &[200, 1000, 0]))
                .unwrap(),
            -1
        );
        assert_eq!(fx.guest.word(1000), 0);
        // Write mode, then append.
        fx.put(300, b"out.txt");
        assert_eq!(
            fx.run(Trap::new(number::G_FS_FOPEN_FILE, &[300, 1000, 1]))
                .unwrap(),
            0
        );
        let handle = fx.guest.word(1000);
        fx.put(2100, b"hi");
        fx.run(Trap::new(number::G_FS_WRITE, &[2100, 2, handle]))
            .unwrap();
        fx.run(Trap::new(number::G_FS_FCLOSE_FILE, &[handle]))
            .unwrap();
        assert_eq!(fx.engine.files[b"written".as_slice()], b"hi");
        // Bad mode and mutable extension are fatal; a relative
        // path is refused with a warning and no handle.
        assert!(matches!(
            fx.run(Trap::new(number::G_FS_FOPEN_FILE, &[300, 1000, 7])),
            Err(Fault::Fatal(_))
        ));
        fx.put(400, b"evil.qvm");
        assert!(matches!(
            fx.run(Trap::new(number::G_FS_FOPEN_FILE, &[400, 1000, 1])),
            Err(Fault::Fatal(_))
        ));
        fx.put(500, b"../escape.txt");
        assert_eq!(
            fx.run(Trap::new(number::G_FS_FOPEN_FILE, &[500, 1000, 1]))
                .unwrap(),
            -1
        );
        assert_eq!(fx.guest.word(1000), 0);
        // File list packing with the fit rule.
        fx.engine.files.insert(b"maps/y.txt".to_vec(), Vec::new());
        fx.put(600, b"maps/");
        fx.put(700, b".txt");
        fx.guest.write_bytes(3000, &[0xaa; 64]);
        let count = fx
            .run(Trap::new(number::G_FS_GETFILELIST, &[600, 700, 3000, 64]))
            .unwrap();
        assert_eq!(count, 2);
        assert_eq!(fx.text(3000), b"maps/x.txt");
        assert_eq!(fx.text(3011), b"maps/y.txt");
    }

    #[test]
    fn locate_then_world_traps_use_guest_layout() {
        let mut fx = Fixture::new();
        fx.space = Some(synthetic_space());
        fx.server.clear_world(fx.space.as_ref().unwrap()).unwrap();
        // Locate: entities at 4096, stride 1024, count 64;
        // players at 32768, stride 512.
        fx.run(Trap::new(
            number::G_LOCATE_GAME_DATA,
            &[4096, 64, 1024, 32768, 512],
        ))
        .unwrap();
        // Entity 3 at origin (64,0,0) in the cluster-0 leaf,
        // box +-8, contents solid.
        let at = 4096 + 3 * 1024;
        fx.guest.set_word(at, 3);
        fx.guest.set_vec3(at + 436, [-8.0, -8.0, -8.0]);
        fx.guest.set_vec3(at + 448, [8.0, 8.0, 8.0]);
        fx.guest.set_word(at + 460, 0x0200_0000);
        fx.guest.set_vec3(at + 488, [64.0, 0.0, 0.0]);
        fx.run(Trap::new(number::G_LINKENTITY, &[at as i32]))
            .unwrap();
        assert_eq!(fx.guest.word(at + 416), 1, "r.linked");
        assert_eq!(fx.guest.word(at + 420), 1, "r.linkcount");
        // Area query finds it.
        fx.guest.set_vec3(1000, [0.0, -16.0, -16.0]);
        fx.guest.set_vec3(1012, [128.0, 16.0, 16.0]);
        assert_eq!(
            fx.run(Trap::new(number::G_ENTITIES_IN_BOX, &[1000, 1012, 2000, 8]))
                .unwrap(),
            1
        );
        assert_eq!(fx.guest.word(2000), 3);
        // Trace from x=0 to x=128 hits the entity box at 56.
        fx.guest.set_vec3(1100, [0.0, 0.0, 0.0]);
        fx.guest.set_vec3(1112, [128.0, 0.0, 0.0]);
        fx.run(Trap::new(
            number::G_TRACE,
            &[3000, 1100, 0, 0, 1112, 1023, 0x0200_0000],
        ))
        .unwrap();
        assert!((fx.guest.float(3008) - 56.0 / 128.0).abs() < 0.01);
        assert_eq!(fx.guest.word(3052), 3, "trace entityNum");
        // Point contents inside the entity.
        fx.guest.set_vec3(1200, [64.0, 0.0, 0.0]);
        assert_eq!(
            fx.run(Trap::new(number::G_POINT_CONTENTS, &[1200, -1]))
                .unwrap(),
            0x0200_0000
        );
        // PVS: the synthetic map carries no vis data, so
        // every cluster sees every other (unvised).
        fx.guest.set_vec3(1300, [64.0, 0.0, 0.0]);
        fx.guest.set_vec3(1312, [96.0, 0.0, 0.0]);
        assert_eq!(
            fx.run(Trap::new(number::G_IN_PVS, &[1300, 1312])).unwrap(),
            1
        );
        fx.guest.set_vec3(1312, [320.0, 0.0, 0.0]);
        assert_eq!(
            fx.run(Trap::new(number::G_IN_PVS_IGNORE_PORTALS, &[1300, 1312]))
                .unwrap(),
            1
        );
        // Unlink clears the flag and the filing.
        fx.run(Trap::new(number::G_UNLINKENTITY, &[at as i32]))
            .unwrap();
        assert_eq!(fx.guest.word(at + 416), 0);
        assert_eq!(
            fx.run(Trap::new(number::G_ENTITIES_IN_BOX, &[1000, 1012, 2000, 8]))
                .unwrap(),
            0
        );
        // Bad s.number is the C drop.
        fx.guest.set_word(at, 9999);
        assert_eq!(
            fx.run(Trap::new(number::G_LINKENTITY, &[at as i32])),
            Err(Fault::Drop(String::from("SV_SvEntityForGentity: bad gEnt")))
        );
    }

    #[test]
    fn configstring_and_userinfo_traps() {
        let mut fx = Fixture::new();
        // Seat 1 active, seat 2 primed.
        fx.server.seats_mut()[1].state = SeatState::Active;
        fx.server.seats_mut()[2].state = SeatState::Primed;
        fx.put(100, b"hello cs");
        fx.run(Trap::new(number::G_SET_CONFIGSTRING, &[5, 100]))
            .unwrap();
        // Active seat told at once; primed seat owed.
        assert_eq!(fx.server.outbox().read(1, 1), b"cs 5 \"hello cs\"\n");
        assert_eq!(
            fx.server.owed_configstring_commands(2, false),
            vec![b"cs 5 \"hello cs\"\n".to_vec()]
        );
        // Unchanged post tells nobody.
        fx.run(Trap::new(number::G_SET_CONFIGSTRING, &[5, 100]))
            .unwrap();
        assert_eq!(fx.server.seats()[1].reliable.sequence, 1);
        // Get: whole buffer zero-filled past the text.
        fx.guest.write_bytes(2000, &[0xaa; 32]);
        fx.run(Trap::new(number::G_GET_CONFIGSTRING, &[5, 2000, 32]))
            .unwrap();
        assert_eq!(fx.text(2000), b"hello cs");
        assert!(fx.guest.data()[2009..2032].iter().all(|&b| b == 0));
        assert_eq!(
            fx.run(Trap::new(number::G_SET_CONFIGSTRING, &[1024, 100])),
            Err(Fault::Drop(String::from(
                "SV_SetConfigstring: bad index 1024"
            )))
        );
        assert_eq!(
            fx.run(Trap::new(number::G_GET_CONFIGSTRING, &[5, 2000, 0])),
            Err(Fault::Drop(String::from(
                "SV_GetConfigstring: bufferSize == 0"
            )))
        );
        // Userinfo set/get, name extracted.
        fx.put(300, b"\\name\\Grunt\\rate\\25000");
        fx.run(Trap::new(number::G_SET_USERINFO, &[1, 300]))
            .unwrap();
        assert_eq!(fx.server.seats()[1].name, b"Grunt");
        fx.run(Trap::new(number::G_GET_USERINFO, &[1, 2100, 64]))
            .unwrap();
        assert_eq!(fx.text(2100), b"\\name\\Grunt\\rate\\25000");
        assert_eq!(
            fx.run(Trap::new(number::G_SET_USERINFO, &[9, 300])),
            Err(Fault::Drop(String::from("SV_SetUserinfo: bad index 9")))
        );
    }

    #[test]
    fn drop_and_send_client_traps() {
        let mut fx = Fixture::new();
        fx.server.seats_mut()[1].state = SeatState::Active;
        fx.server.seats_mut()[1].name = b"Grunt".to_vec();
        fx.put(100, b"print \"hi\\n\"");
        // Broadcast posts to every seat; single post to one.
        fx.run(Trap::new(number::G_SEND_SERVER_COMMAND, &[-1, 100]))
            .unwrap();
        assert_eq!(fx.server.outbox().read(1, 1), b"print \"hi\\n\"");
        fx.run(Trap::new(number::G_SEND_SERVER_COMMAND, &[1, 100]))
            .unwrap();
        assert_eq!(fx.server.seats()[1].reliable.sequence, 2);
        // Out of range is silence.
        fx.run(Trap::new(number::G_SEND_SERVER_COMMAND, &[9, 100]))
            .unwrap();
        fx.run(Trap::new(number::G_DROP_CLIENT, &[9, 100])).unwrap();
        // Drop: nested disconnect, then zombie with the
        // disconnect command posted.
        fx.put(200, b"kicked");
        let step = fx
            .dispatch(Trap::new(number::G_DROP_CLIENT, &[1, 200]))
            .unwrap();
        assert_eq!(
            step,
            TrapStep::Nested(GameCall::ClientDisconnect { seat: 1 })
        );
        // Broadcast print went out before the disconnect call.
        assert_eq!(fx.server.outbox().read(1, 1), b"print \"Grunt^7 kicked\n\"");
        let mut dispatch = Dispatch {
            server: &mut fx.server,
            engine: &mut fx.engine,
            console: &mut fx.console,
            traps: &mut fx.traps,
            command_argv: &mut fx.argv,
            located: &mut fx.located,
            entity_parse: &mut fx.entity_parse,
            space: &mut fx.space,
            scratch: &mut fx.scratch,
            facts: &fx.facts,
            console_lines: &mut fx.lines,
            console_commands: &mut fx.commands,
            pending: &mut fx.pending,
            record_traps: true,
            queue: Vec::new(),
            typed_sv_flags: [0; 64],
            bot_clears: Vec::new(),
            deferred: Vec::new(),
            unobserved: Vec::new(),
        };
        let step = dispatch
            .nested_done(
                GameCall::ClientDisconnect { seat: 1 },
                Ok(GameAnswer::Done),
                &mut fx.guest,
            )
            .unwrap();
        assert_eq!(step, TrapStep::Answer(0));
        assert_eq!(fx.server.seats()[1].state, SeatState::Zombie);
    }

    #[test]
    fn bot_allocate_free_and_host_bot_cases() {
        let mut fx = Fixture::new();
        fx.run(Trap::new(
            number::G_LOCATE_GAME_DATA,
            &[4096, 64, 1024, 32768, 512],
        ))
        .unwrap();
        fx.server.clocks_mut().server_time = 5000;
        let seat = fx
            .run(Trap::new(number::G_BOT_ALLOCATE_CLIENT, &[]))
            .unwrap();
        assert_eq!(seat, 0);
        assert_eq!(fx.server.seats()[0].state, SeatState::Active);
        assert_eq!(fx.guest.word(4096), 0, "s.number written");
        // Console message: post, then the bot reads it once.
        fx.server.seats_mut()[0].reliable.sequence = 0;
        fx.server.post_server_command(0, b"print \"yo\"");
        assert_eq!(
            fx.run(Trap::new(
                number::BOTLIB_GET_CONSOLE_MESSAGE,
                &[0, 2000, 64]
            ))
            .unwrap(),
            1
        );
        assert_eq!(fx.text(2000), b"print \"yo\"");
        assert_eq!(
            fx.run(Trap::new(
                number::BOTLIB_GET_CONSOLE_MESSAGE,
                &[0, 2000, 64]
            ))
            .unwrap(),
            0
        );
        // Snapshot entity from the retained frame.
        fx.server.entity_ring_mut().states = vec![[abi::Word::from_i32(7); 52]];
        fx.server.seats_mut()[0].snapshot.ring.frame_mut(1).entities =
            server::Span { first: 0, count: 1 };
        fx.server.seats_mut()[0].netchan.outgoing_sequence = 1;
        assert_eq!(
            fx.run(Trap::new(number::BOTLIB_GET_SNAPSHOT_ENTITY, &[0, 0]))
                .unwrap(),
            7
        );
        assert_eq!(
            fx.run(Trap::new(number::BOTLIB_GET_SNAPSHOT_ENTITY, &[0, 1]))
                .unwrap(),
            -1
        );
        // Free: state free, name cleared, SVF_BOT cleared.
        fx.server.seats_mut()[0].name = b"Bot".to_vec();
        fx.guest.set_word(4096 + 424, SVF_BOT | 0x20);
        fx.run(Trap::new(number::G_BOT_FREE_CLIENT, &[0])).unwrap();
        assert_eq!(fx.server.seats()[0].state, SeatState::Free);
        assert!(fx.server.seats()[0].name.is_empty());
        assert_eq!(fx.guest.word(4096 + 424), 0x20);
        assert_eq!(
            fx.run(Trap::new(number::G_BOT_FREE_CLIENT, &[9])),
            Err(Fault::Drop(String::from(
                "SV_BotFreeClient: bad clientNum: 9"
            )))
        );
    }

    #[test]
    fn usercmd_token_and_real_time_traps() {
        let mut fx = Fixture::new();
        fx.server.seats_mut()[1].state = SeatState::Active;
        fx.server.seats_mut()[1].last_usercmd = server::UserCmd {
            server_time: 99,
            angles: [1, 2, 3],
            buttons: 4,
            weapon: 5,
            forward: -6,
            right: 7,
            up: -8,
        };
        fx.run(Trap::new(number::G_GET_USERCMD, &[1, 2000]))
            .unwrap();
        assert_eq!(fx.guest.word(2000), 99);
        assert_eq!(fx.guest.word(2016), 4);
        assert_eq!(fx.guest.byte(2020), 5);
        assert_eq!(fx.guest.byte(2021), (-6i8) as u8);
        assert_eq!(
            fx.run(Trap::new(number::G_GET_USERCMD, &[9, 2000])),
            Err(Fault::Drop(String::from("SV_GetUsercmd: bad clientNum:9")))
        );
        // Entity tokens walk the spawn text to the end.
        fx.entity_parse = (b"{ \"classname\" \"worldspawn\" }".to_vec(), 0);
        let mut tokens = Vec::new();
        loop {
            let more = fx
                .run(Trap::new(number::G_GET_ENTITY_TOKEN, &[2100, 64]))
                .unwrap();
            tokens.push(fx.text(2100));
            if more == 0 {
                break;
            }
        }
        assert_eq!(
            tokens,
            vec![
                b"{".to_vec(),
                b"classname".to_vec(),
                b"worldspawn".to_vec(),
                b"}".to_vec(),
                Vec::new(),
            ]
        );
        // Real time writes the facts' fields, answers epoch.
        fx.facts.real_time = 1_700_000_000;
        fx.facts.real_time_fields = [0, 13, 22, 14, 10, 123, 2, 317, 0];
        assert_eq!(
            fx.run(Trap::new(number::G_REAL_TIME, &[2200])).unwrap(),
            1_700_000_000
        );
        assert_eq!(fx.guest.word(2200 + 8), 22);
        assert_eq!(fx.guest.word(2200 + 20), 123);
    }

    #[test]
    fn botlib_range_and_captures() {
        // Classification boundaries.
        for (n, owner) in [
            (199, TrapOwner::Unknown),
            (200, TrapOwner::Botlib),
            (208, TrapOwner::Botlib),
            (209, TrapOwner::Core),
            (211, TrapOwner::Core),
            (212, TrapOwner::Unknown),
            (300, TrapOwner::Botlib),
            (318, TrapOwner::Botlib),
            (319, TrapOwner::Unknown),
            (400, TrapOwner::Botlib),
            (423, TrapOwner::Botlib),
            (424, TrapOwner::Unknown),
            (500, TrapOwner::Botlib),
            (581, TrapOwner::Botlib),
            (582, TrapOwner::Unknown),
            (100, TrapOwner::Core),
            (111, TrapOwner::Core),
            (112, TrapOwner::Unknown),
        ] {
            assert_eq!(classify(n), owner, "{n}");
        }
        let mut fx = Fixture::new();
        // A botlib trap answers through the adapter; the
        // observer's spoil verdict performs after it.
        fx.engine.bot_answer = BotTrapAnswer {
            value: 55,
            ..BotTrapAnswer::default()
        };
        fx.engine.spoil = Some(3);
        assert_eq!(
            fx.run(Trap::new(number::BOTLIB_AI_CHOOSE_LTG_ITEM, &[3]))
                .unwrap(),
            55
        );
        assert_eq!(fx.engine.bot_traps, vec![535]);
        assert_eq!(fx.engine.spoiled, vec![3]);
        // PRT_EXIT capture faults with the captured text.
        fx.engine.bot_answer = BotTrapAnswer {
            value: 0,
            exit: Some(b"^1Exit: no aas".to_vec()),
            client_commands: Vec::new(),
        };
        assert_eq!(
            fx.run(Trap::new(400, &[0])),
            Err(Fault::Drop(String::from("^1Exit: no aas")))
        );
        // Captured client command runs nested, argv tokenized,
        // then the trap answers the adapter's value.
        fx.server.seats_mut()[0].state = SeatState::Active;
        fx.engine.bot_answer = BotTrapAnswer {
            value: 9,
            exit: None,
            client_commands: vec![(0, b"say hello".to_vec())],
        };
        assert_eq!(fx.run(Trap::new(400, &[0])).unwrap(), 9);
        assert_eq!(fx.argv, vec![b"say".to_vec(), b"hello".to_vec()]);
    }

    #[test]
    fn remainder_and_trap_family_traps() {
        let mut fx = Fixture::new();
        fx.facts.serverinfo = b"\\mapname\\aggressor".to_vec();
        fx.facts.atan2 = |y, x| y.atan2(x);
        // Serverinfo from facts, zero-filled.
        fx.guest.write_bytes(1000, &[0xaa; 32]);
        fx.run(Trap::new(number::G_GET_SERVERINFO, &[1000, 32]))
            .unwrap();
        assert_eq!(fx.text(1000), b"\\mapname\\aggressor");
        assert_eq!(
            fx.run(Trap::new(number::G_GET_SERVERINFO, &[1000, 0])),
            Err(Fault::Drop(String::from(
                "SV_GetServerinfo: bufferSize == 0"
            )))
        );
        // Snapvector rounds halves away from zero.
        fx.guest.set_vec3(1100, [1.5, -1.5, 2.4]);
        fx.run(Trap::new(number::G_SNAPVECTOR, &[1100])).unwrap();
        assert_eq!(fx.guest.vec3(1100), [2.0, -2.0, 2.0]);
        // Send console command queues for execution.
        fx.put(1200, b"map_restart 0");
        fx.run(Trap::new(number::G_SEND_CONSOLE_COMMAND, &[0, 1200]))
            .unwrap();
        assert_eq!(fx.commands.last().unwrap(), b"map_restart 0");
        // Debug polygon through the engine service.
        assert_eq!(
            fx.run(Trap::new(number::G_DEBUG_POLYGON_CREATE, &[1, 0, 1300]))
                .unwrap(),
            0
        );
        fx.run(Trap::new(number::G_DEBUG_POLYGON_DELETE, &[0]))
            .unwrap();
        // TRAP_* memory: memset, memcpy, strncpy padding.
        fx.run(Trap::new(100, &[2000, 0x5a, 4])).unwrap();
        assert_eq!(&fx.guest.data()[2000..2004], &[0x5a; 4]);
        fx.run(Trap::new(101, &[2100, 2000, 4])).unwrap();
        assert_eq!(&fx.guest.data()[2100..2104], &[0x5a; 4]);
        fx.put(2200, b"hi");
        fx.guest.write_bytes(2300, &[0xaa; 8]);
        assert_eq!(fx.run(Trap::new(102, &[2300, 2200, 8])).unwrap(), 2300);
        assert_eq!(&fx.guest.data()[2300..2308], b"hi\0\0\0\0\0\0");
        // TRAP_* math through the facts' trig pair.
        let sin = fx
            .run(Trap::new(
                103,
                &[(core::f32::consts::FRAC_PI_2).to_bits() as i32],
            ))
            .unwrap();
        assert_eq!(f32::from_bits(sin as u32), 1.0);
        let sqrt = fx.run(Trap::new(106, &[9.0f32.to_bits() as i32])).unwrap();
        assert_eq!(f32::from_bits(sqrt as u32), 3.0);
        let floor = fx
            .run(Trap::new(110, &[(-1.5f32).to_bits() as i32]))
            .unwrap();
        assert_eq!(f32::from_bits(floor as u32), -2.0);
        let ceil = fx
            .run(Trap::new(111, &[(-1.5f32).to_bits() as i32]))
            .unwrap();
        assert_eq!(f32::from_bits(ceil as u32), -1.0);
        // AngleVectors with NULL outs writes only forward.
        fx.guest.set_vec3(2400, [0.0, 90.0, 0.0]);
        fx.guest.write_bytes(2500, &[0xaa; 12]);
        fx.run(Trap::new(108, &[2400, 2500, 0, 0])).unwrap();
        let forward = fx.guest.vec3(2500);
        assert!(forward[0].abs() < 0.001 && (forward[1] - 1.0).abs() < 0.001);
        assert_eq!(fx.guest.byte(0), 0, "NULL out did not write guest base");
    }

    #[test]
    #[ignore = "M3.12: trap transcript fixture needs the recorder scenario"]
    fn first_thousand_traps_match_c_recording() {
        // Blocker, exact (sharpened M3.10): spawn
        // sequencing landed, so cvar state, checksum,
        // configstrings, and entity parse order now
        // match the C recorder's inputs in principle.
        // What the dry run still cannot reproduce is the
        // recorder scenario itself
        // (harness/checks/qvm-traps/record.py): a live
        // listen server whose local client connects,
        // begins, and streams usercmds, two bots added
        // at the scenario's times, and FS contents as
        // the browser mounts them. Recording a fixture
        // from different inputs would compare different
        // games, not dispatch. Assigned to M3.12, whose
        // corpus ledger covers the same trap stream
        // through the flip; no bytes invented.
        todo!("M3.12: fixture recorded from C build, same seed; provenance in fixture")
    }

    /// EntityFields::SHARED against the C headers. Values
    /// recorded 2026-12-24 by compiling an offsetof probe
    /// with cc 14.2.0 against engine/code (q_shared.h,
    /// g_public.h): sizeof entityState_t 208, playerState_t
    /// 468, sharedEntity_t 516; s.number 0, s.modelindex 160,
    /// s.solid 176, r.linked 416, r.linkcount 420, r.svFlags
    /// 424, r.singleClient 428, r.bmodel 432, r.mins 436,
    /// r.maxs 448, r.contents 460, r.absmin 464, r.absmax
    /// 476, r.currentOrigin 488, r.currentAngles 500,
    /// r.ownerNum 512. The same probe caught write_player_ping
    /// writing word 16 where ps->ping is byte 452.
    #[test]
    fn entity_fields_match_c_offsetof() {
        let fields = EntityFields::SHARED;
        assert_eq!(fields.number, 0);
        assert_eq!(fields.modelindex, 160);
        assert_eq!(fields.solid, 176);
        assert_eq!(fields.linked, 416);
        assert_eq!(fields.linkcount, 420);
        assert_eq!(fields.sv_flags, 424);
        assert_eq!(fields.single_client, 428);
        assert_eq!(fields.bmodel, 432);
        assert_eq!(fields.mins, 436);
        assert_eq!(fields.maxs, 448);
        assert_eq!(fields.contents, 460);
        assert_eq!(fields.absmin, 464);
        assert_eq!(fields.absmax, 476);
        assert_eq!(fields.origin, 488);
        assert_eq!(fields.angles, 500);
        assert_eq!(fields.owner, 512);
    }

    /// Four leaves split on x = 0, 128, 256: solid, then
    /// clusters 0, 1, 2 in areas 0, 1, 1 (the dry run's
    /// synthetic map shape).
    fn synthetic_space() -> Space {
        let mut lumps: [Vec<u8>; 17] = core::array::from_fn(|_| Vec::new());
        lumps[0] = b"{\"classname\" \"worldspawn\"}\n\0".to_vec();
        lumps[1].extend_from_slice(&[0u8; 64]);
        lumps[1].extend_from_slice(&0_i32.to_le_bytes());
        lumps[1].extend_from_slice(&1_i32.to_le_bytes());
        for dist in [128.0_f32, 0.0, 256.0] {
            for f in [1.0_f32, 0.0, 0.0, dist] {
                lumps[2].extend_from_slice(&f.to_le_bytes());
            }
        }
        for (plane, front, back) in [(0_i32, 2_i32, 1_i32), (1, -2, -1), (2, -4, -3)] {
            for v in [plane, front, back] {
                lumps[3].extend_from_slice(&v.to_le_bytes());
            }
            lumps[3].extend_from_slice(&[0u8; 24]);
        }
        for (cluster, area) in [(-1_i32, -1_i32), (0, 0), (1, 1), (2, 1)] {
            lumps[4].extend_from_slice(&cluster.to_le_bytes());
            lumps[4].extend_from_slice(&area.to_le_bytes());
            lumps[4].extend_from_slice(&[0u8; 40]);
        }
        for f in [-4096.0_f32, -4096.0, -4096.0, 4096.0, 4096.0, 4096.0] {
            lumps[7].extend_from_slice(&f.to_le_bytes());
        }
        lumps[7].extend_from_slice(&[0u8; 16]);
        let mut out = Vec::new();
        out.extend_from_slice(b"IBSP");
        out.extend_from_slice(&46_i32.to_le_bytes());
        let mut offset = 8 + 17 * 8;
        for lump in &lumps {
            out.extend_from_slice(&(offset as i32).to_le_bytes());
            out.extend_from_slice(&(lump.len() as i32).to_le_bytes());
            offset += lump.len();
        }
        for lump in &lumps {
            out.extend_from_slice(lump);
        }
        let mut space = Space::default();
        space.load(&out, &mut Scratch::default()).unwrap();
        space
    }
}
