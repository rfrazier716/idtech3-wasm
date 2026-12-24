//! Game trap dispatch: the `SV_GameSystemCalls` switch
//! (sv_game.c:303) as host code. M3.7 scaffold: the trap table,
//! the dispatch state, and binding signatures; bodies are
//! `todo!()` for the fill (core) and M3.8 (remainder).
//!
//! The table. 58 non-botlib cases: 46 `G_*` plus 12 `TRAP_*`.
//! Core (M3.7 fill, 39): the plan's families — print, error,
//! milliseconds, cvars (5), argv (2), fs (6), locate, drop/send
//! client, configstrings (2), userinfo (2), link/unlink, trace
//! (2 with capsule), contents, PVS (2), area entities, usercmd,
//! entity token, real time, bot allocate/free — plus the three
//! host-answered `BOTLIB_*` cases that never reach botlib
//! (`GET_SNAPSHOT_ENTITY` sv_bot.c:629, `GET_CONSOLE_MESSAGE`
//! sv_bot.c:571, `USER_COMMAND` sv_game.c:478). Remainder
//! (M3.8, 20): send-console-command, entity contact (2),
//! brush model, serverinfo, area portal state, areas
//! connected, debug polygons (2), snapvector, and the 12
//! math/memory `TRAP_*`. Every other `BOTLIB_*` number
//! (200-211, 300-319, 400-423, 500-583 with gaps) goes to the
//! botlib adapter seam whole; the adapter's C switch is
//! generated from the same ranges, so a number the game invents
//! inside a range reaches botlib exactly as C's switch would
//! have fallen to `default` only outside them — see
//! [`classify`]. An unknown number is `Fault::Drop` with C's
//! text (`Bad game system trap: %ld`, sv_game.c:858).
//!
//! Observer order (ledger byte identity): the harness observer
//! fires after dispatch returns, with the trap words and the
//! return value, as `Harness_MatchGameTrap` does
//! (sv_harness.c:255): dispatch, then the goal-spoil fault for
//! `BOTLIB_AI_CHOOSE_LTG_ITEM`, then `TrapAdd` hashing
//! `args[0..10]` and the return, then `ObserveBot` reading
//! guest structs the trap filled. Dispatch therefore records
//! the trap, answers it, and only then calls
//! `Engine::harness_game_trap`; a trap that faults (`G_ERROR`)
//! is never observed, as C's longjmp skips the observer.

use alloc::vec::Vec;

use collision::{Rules, Scratch, Space};
use server::{GuestLayout, PlayerLayout, Server};

use super::engine::{BotTrapAnswer, Engine};
use super::game::{GameAnswer, GameCall, GuestAccess, Trap, TrapSink, TrapStep};
use crate::console::Console;
use crate::output::Fault;

/// Trap numbers (`gameImport_t`, g_public.h:105-383). Only the
/// non-botlib cases are named; botlib ranges are in
/// [`classify`].
#[allow(dead_code)] // scaffold: the fill's dispatch reads these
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
    /// `TRAP_*` math/memory traps follow the botlib ranges in
    /// the C switch (sv_game.c:814) but their numbers are the
    /// shared `trap_t` values; the fill reads them from
    /// q_shared.h and names them here. Classification only
    /// needs the range until then.
    pub const TRAP_FIRST: i32 = 100;
}

/// Who answers a trap number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrapOwner {
    /// M3.7 core dispatch in this module.
    Core,
    /// M3.8 remainder dispatch in this module.
    Remainder,
    /// The botlib adapter seam (`Engine::bot_trap`), whole.
    Botlib,
    /// No case: `Fault::Drop`, C's default arm.
    Unknown,
}

/// Assigns a trap number to its owner. Botlib ranges are the
/// `gameImport_t` blocks (g_public.h:233-383) minus the three
/// host-answered cases; a gap inside a block (e.g. 212-299) is
/// `Unknown`, as C's switch has no case for it.
pub fn classify(_number: i32) -> TrapOwner {
    todo!("M3.7 fill: trap table classification")
}

/// Where `LocateGameData` put the guest arrays
/// (`SV_LocateGameData`, sv_game.c:264): entity base/stride/
/// count and player-state base/stride, as guest offsets. The
/// field layout is `EntityFields::SHARED`; the fill verifies
/// it against the C `offsetof` values the binder arms receive
/// today (`SV_GentityLayout`, sv_world.c:853) by recording
/// those values with provenance in a test, never by inventing
/// offsets. Until the trap fires, world traps have no layout
/// and answer as C would with `sv.gentities` NULL only where
/// C checks; the game locates during `GAME_INIT`, before any
/// other trap that needs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocatedData {
    pub entities: GuestLayout,
    pub players: PlayerLayout,
}

/// Plain values trap dispatch is judged with, read by the host
/// entry from the console and spawn state before each game
/// call. Never cvar pointers.
#[derive(Clone, Debug, Default)]
pub struct TrapFacts {
    /// `sv_maxclients->integer`: seat bounds every trap checks.
    pub max_clients: i32,
    /// `sv.state == SS_GAME || sv.restarting`: configstring
    /// posts broadcast (sv_init.c:129).
    pub live: bool,
    /// Still spawning: crowded-area link prints
    /// (sv_world.c:464).
    pub loading: bool,
    /// `cm_noAreas`: PVS ignores areas.
    pub no_areas: bool,
    /// Collision rules from cvars (`cm_noCurves` and friends),
    /// as the binder assembles them today.
    pub rules: Rules,
    /// `Cvar_InfoString(CVAR_SERVERINFO)` for `G_GET_SERVERINFO`
    /// (M3.8) — carried now so the facts shape is stable.
    pub serverinfo: Vec<u8>,
}

/// A trap suspended on a nested game call: what
/// [`TrapSink::nested_done`] must finish, named by seat index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingTrap {
    /// `G_DROP_CLIENT`: domain drop begun, disconnect call in
    /// flight; finish and perform effects on completion.
    DropClient { seat: usize, reason: Vec<u8> },
    /// `BOTLIB_USER_COMMAND`: usercmd recorded, think call in
    /// flight; nothing to settle, answer zero.
    UserCommand { seat: usize },
    /// A captured botlib `BotClientCommand`: client command
    /// call in flight; then answer the `EA_*` trap zero.
    BotClientCommand { seat: usize, command: Vec<u8> },
}

/// Trap dispatch while a game call is suspended. Holds split
/// borrows of the host's fields, never the game itself (see
/// `game.rs` module docs). Console lines the traps print
/// (`G_PRINT`, crowded-area, tally overflow) accumulate in
/// `console_lines` for the host entry to return, in order,
/// interleaved with effects as C printed them.
#[allow(dead_code)] // scaffold: fields read by the fill dispatch
pub struct Dispatch<'a, E: Engine> {
    pub server: &'a mut Server,
    pub engine: &'a mut E,
    pub console: &'a mut Console,
    pub traps: &'a mut Vec<Trap>,
    pub command_argv: &'a [Vec<u8>],
    pub located: &'a mut Option<LocatedData>,
    /// Entity spawn text and parse offset (`sv.entityParsePoint`,
    /// set from `CM_EntityString` at spawn, sv_game.c:893;
    /// M3.10 fills it, M3.7's token trap consumes it).
    pub entity_parse: &'a mut (Vec<u8>, usize),
    pub space: &'a mut Option<Space>,
    pub scratch: &'a mut Scratch,
    pub facts: &'a TrapFacts,
    pub console_lines: &'a mut Vec<Vec<u8>>,
    pub pending: &'a mut Option<PendingTrap>,
}

#[allow(dead_code)] // scaffold: called by the fill dispatch
impl<E: Engine> Dispatch<'_, E> {
    /// Answers one core trap. Each arm is written against its
    /// C case in the fill; the families and their C lines:
    /// print/error/milliseconds (sv_game.c:305-312), cvars
    /// (:313-326, guest `vmCvar_t` copy at the masked address:
    /// handle, modificationCount, value, integer, string[256],
    /// q_shared.h:945), argv (:327-331), fs (:336-351, modes
    /// through `Engine::fs_open_write`/`fs_open_read`, handle
    /// written to guest, length returned), locate (:352),
    /// drop/send (:355-360), link/unlink/box (:361-368),
    /// trace/contents/PVS (:373-388, `trace_t` written to
    /// guest), configstrings/userinfo (:389-400), bot
    /// allocate/free (:410-415), usercmd/token/real-time
    /// (:416-438), host bot cases (:474-487).
    fn core(&mut self, _trap: &Trap, _guest: &mut dyn GuestAccess) -> Result<TrapStep, Fault> {
        todo!("M3.7 fill: core trap dispatch")
    }

    /// Hands a botlib-range trap to the adapter and settles
    /// its captures: `PRT_EXIT` becomes `Fault::Drop` after
    /// the call, captured client commands run as nested calls
    /// before the trap answers (EA bodies do nothing after
    /// `BotClientCommand`, be_ea.c:51-137, so capture-then-run
    /// is order-exact).
    fn botlib(&mut self, _trap: &Trap, _guest: &mut dyn GuestAccess) -> Result<TrapStep, Fault> {
        todo!("M3.7 fill: botlib adapter dispatch and captures")
    }

    /// Settles a botlib answer's captures. Split from
    /// [`Dispatch::botlib`] so the lifecycle services
    /// (setup/shutdown/load-map) settle the same way.
    pub fn settle_bot(&mut self, _answer: BotTrapAnswer) -> Result<TrapStep, Fault> {
        todo!("M3.7 fill: PRT_EXIT and client-command captures")
    }
}

impl<E: Engine> TrapSink for Dispatch<'_, E> {
    fn dispatch(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<TrapStep, Fault> {
        // Scaffold behavior, kept from M3.1 so the dry run
        // stays green: record and answer zero. The fill
        // replaces this with record, classify, dispatch, then
        // the harness observer with the return value (module
        // docs); remainder traps then answer through the M3.8
        // arms, never silent zero.
        let _ = guest;
        self.traps.push(*trap);
        Ok(TrapStep::Answer(0))
    }

    fn nested_done(
        &mut self,
        _call: GameCall,
        _answer: Result<GameAnswer, Fault>,
        _guest: &mut dyn GuestAccess,
    ) -> Result<TrapStep, Fault> {
        todo!("M3.7 fill: finish the pending trap")
    }
}

#[cfg(test)]
mod tests {
    // Acceptance for the fill, per trap family. Bodies are the
    // contract; each names its C case.
    #[test]
    #[ignore = "M3.7 fill: core traps"]
    fn print_error_milliseconds_and_bad_trap() {
        todo!("M3.7: G_PRINT line, G_ERROR Fault::Drop text, default arm text")
    }

    #[test]
    #[ignore = "M3.7 fill: core traps"]
    fn cvar_family_guest_copy_and_buffer_fills() {
        todo!("M3.7: register/update/set/int/string, missing-cvar first-byte fill")
    }

    #[test]
    #[ignore = "M3.7 fill: core traps"]
    fn argv_reads_host_tokenized_command() {
        todo!("M3.7: argc/argv bounds and fills (Cmd_ArgvBuffer)")
    }

    #[test]
    #[ignore = "M3.7 fill: core traps"]
    fn fs_family_modes_handles_and_seek() {
        todo!("M3.7: fopen modes, read/write/close, getfilelist, seek origins")
    }

    #[test]
    #[ignore = "M3.7 fill: core traps"]
    fn locate_then_world_traps_use_guest_layout() {
        todo!("M3.7: link/unlink/box/trace/contents/PVS over located entities")
    }

    #[test]
    #[ignore = "M3.7 fill: core traps"]
    fn configstring_and_userinfo_traps() {
        todo!("M3.7: post/get, bad index faults, unset first-byte fill, broadcast")
    }

    #[test]
    #[ignore = "M3.7 fill: core traps"]
    fn drop_and_send_client_traps() {
        todo!("M3.7: nested disconnect, broadcast -1, out-of-range silence")
    }

    #[test]
    #[ignore = "M3.7 fill: core traps"]
    fn bot_allocate_free_and_host_bot_cases() {
        todo!("M3.7: allocate/free seat interplay, snapshot entity, console message")
    }

    #[test]
    #[ignore = "M3.7 fill: core traps"]
    fn usercmd_token_and_real_time_traps() {
        todo!("M3.7: last usercmd copy, entity token parse, qtime fields")
    }

    #[test]
    #[ignore = "M3.7 fill: botlib adapter"]
    fn botlib_range_and_captures() {
        todo!("M3.7: classify ranges, PRT_EXIT fault, EA client command nested")
    }

    #[test]
    #[ignore = "M3.7 fill: trap transcript fixture"]
    fn first_thousand_traps_match_c_recording() {
        todo!("M3.7: fixture recorded from C build, same seed; provenance in fixture")
    }
}
