//! Game trap dispatch: the `SV_GameSystemCalls` switch
//! (sv_game.c:303) as adapter code, decoding each trap frame into a
//! capability call on the scope the typed host lends
//! (`engine::server::Scope`, reached through `ServerCtx::legacy`).
//!
//! Who answers a trap:
//!
//! - Contract traps (print, milliseconds, real time, cvars, argv,
//!   file lists, configstrings, server commands, userinfo, usercmds,
//!   serverinfo, `EXEC_APPEND` console text, and the world: link,
//!   brush models, traces, contents, PVS, area queries, portals,
//!   entity tokens) call the contract traits (`World`, `Net`,
//!   `Cvars`, `Commands`, `Vfs`, `Clock`, `Log`) on a scope over the
//!   guest's own memory, so entities are read from and linked into
//!   the guest array at the moment of the trap, as C read
//!   `sv.gentities`.
//! - Legacy traps call the scope's legacy set only: botlib (every
//!   `BOTLIB_*` number, the three host-answered ones included), bot
//!   seat allocation, `EXEC_NOW`/`EXEC_INSERT` console text, the file
//!   handle traps (handle numbers are the services' and guest
//!   visible), debug polygons, and the re-entrant traps below.
//! - Pure traps (`TRAP_*` math and memory, `G_SNAPVECTOR`,
//!   `G_LOCATE_GAME_DATA`, the entity-token parse point) answer here.
//!
//! Every number not in [`classify`] is `Fault::Drop` with C's text
//! (`Bad game system trap: %ld`, sv_game.c:858). No trap calls the
//! game: a trap that needs a nested game call (`G_DROP_CLIENT`, a
//! post that overflowed a seat, `BOTLIB_USER_COMMAND`, a captured bot
//! client command) returns [`TrapStep::Nested`], and the module runs
//! it below the suspended trap (`protocol` module docs).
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
//! seats overflow in one trap.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use contracts::{Audience, CvarFlags, CvarHandle, EntityNum, Seat, TraceRequest, TraceResult};
use engine::server::{
    BotTrapAnswer, ExecWhen, FileHandle, FsSeek, FsWriteMode, LocatedData, MAX_FILE_HANDLES, Scope,
    ServerState,
};
use server::{EntityFields, GuestLayout, PlayerLayout};

use super::protocol::{GameAnswer, GameCall, TrapSink, TrapStep};
use crate::cvars::GuestCopy;
use crate::guest::{BufferFill, GuestAccess, Trap};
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
    /// Answered in this module.
    Core,
    /// The botlib service (`Scope::botlib`), whole.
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

/// A trap suspended on a nested game call: what
/// [`TrapSink::nested_done`] must finish.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingTrap {
    /// `G_DROP_CLIENT` (or a reliable-command overflow drop):
    /// drop begun, disconnect call in flight; finish on
    /// completion, then answer zero.
    DropClient { seat: Seat, reason: Vec<u8> },
    /// `BOTLIB_USER_COMMAND`: usercmd recorded, think call in
    /// flight; nothing to settle, answer zero.
    UserCommand { seat: Seat },
    /// A captured botlib `BotClientCommand`: client command
    /// call in flight; then answer the botlib trap with
    /// `value`, the botlib's return.
    BotClientCommand {
        seat: Seat,
        command: Vec<u8>,
        value: i32,
    },
}

/// Trap dispatch while one outermost module call runs: the typed
/// host's state (lent through `ServerCtx::legacy`) and the adapter's
/// own trap-side state. Never the module itself.
pub struct Dispatch<'a> {
    pub state: &'a mut ServerState,
    /// `G_LOCATE_GAME_DATA`'s layout (adapter-owned).
    pub located: &'a mut Option<LocatedData>,
    /// `sv.entityParsePoint` into `World::map_entities`.
    pub entity_parse: &'a mut usize,
    pub pending: Option<PendingTrap>,
    /// Nested work queued behind the pending trap, in order
    /// (module docs). Local to one outermost call: a fault drops
    /// it with the call, as C's longjmp dropped the rest.
    pub queue: Vec<PendingTrap>,
    /// Traps suspended on nested calls, awaiting their
    /// observer call when they answer (module docs).
    pub unobserved: Vec<Trap>,
}

/// `MAX_GENTITIES` (q_shared.h:1086): `s.number` bounds.
const MAX_GENTITIES: i32 = 1024;

impl<'a> Dispatch<'a> {
    pub fn new(
        state: &'a mut ServerState,
        located: &'a mut Option<LocatedData>,
        entity_parse: &'a mut usize,
    ) -> Self {
        Dispatch {
            state,
            located,
            entity_parse,
            pending: None,
            queue: Vec::new(),
            unobserved: Vec::new(),
        }
    }
}

impl Dispatch<'_> {
    /// Runs `f` on the scope over the guest's memory, then queues
    /// the drops its posts overflowed, in order.
    fn with<R>(&mut self, guest: &mut dyn GuestAccess, f: impl FnOnce(&mut Scope<'_>) -> R) -> R {
        let located = *self.located;
        let (value, drops) = self.state.guest_scope(guest.data_mut(), located, |scope| {
            let value = f(scope);
            (value, scope.take_overflow_drops())
        });
        for (seat, reason) in drops {
            self.queue.push(PendingTrap::DropClient { seat, reason });
        }
        value
    }

    /// A seat the guest named, bounded as traps bound it
    /// (`sv_maxclients`, capped by the seat array).
    fn seat(&mut self, client: i32) -> Option<Seat> {
        self.state
            .guest_scope(&mut [], None, |scope| scope.seat(client))
    }

    fn max_clients(&mut self) -> usize {
        self.state
            .guest_scope(&mut [], None, |scope| scope.max_clients())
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
    /// with, and EA bodies issue game commands (`say` and kin).
    fn start_pending(
        &mut self,
        pending: PendingTrap,
        guest: &mut dyn GuestAccess,
    ) -> Result<TrapStep, Fault> {
        match pending {
            PendingTrap::DropClient { seat, reason } => {
                let plan = self.with(guest, |scope| scope.begin_drop(seat, &reason));
                if !plan.disconnect {
                    return self.next_queued(0, guest);
                }
                self.pending = Some(PendingTrap::DropClient { seat, reason });
                Ok(TrapStep::Nested(GameCall::ClientDisconnect {
                    seat: seat.index(),
                }))
            }
            PendingTrap::BotClientCommand {
                seat,
                command,
                value,
            } => {
                let may = self.with(guest, |scope| scope.seat_may_command(seat.index()));
                if !may {
                    return self.next_queued(value, guest);
                }
                let mut words = Tokens::default();
                words.split(&command, false);
                words.sanitize();
                let argv = (0..words.count()).map(|n| words.arg(n).to_vec()).collect();
                self.with(guest, |scope| scope.set_argv(argv));
                self.pending = Some(PendingTrap::BotClientCommand {
                    seat,
                    command,
                    value,
                });
                Ok(TrapStep::Nested(GameCall::ClientCommand {
                    seat: seat.index(),
                }))
            }
            PendingTrap::UserCommand { seat } => {
                self.pending = Some(PendingTrap::UserCommand { seat });
                Ok(TrapStep::Nested(GameCall::ClientThink {
                    seat: seat.index(),
                }))
            }
        }
    }

    /// Settles a botlib answer's captures. A captured `PRT_EXIT`
    /// faults after the call, with the captured text; captured
    /// client commands queue and the first starts before the trap
    /// answers (EA bodies do nothing after `BotClientCommand`,
    /// be_ea.c:51-137, so capture-then-run is order-exact).
    pub fn settle_bot(
        &mut self,
        answer: BotTrapAnswer,
        guest: &mut dyn GuestAccess,
    ) -> Result<TrapStep, Fault> {
        if let Some(exit) = answer.exit {
            return Err(Fault::Drop(String::from_utf8_lossy(&exit).into_owned()));
        }
        for (seat, command) in answer.client_commands {
            let Some(seat) = Seat::new(seat as i32, u32::MAX) else {
                continue;
            };
            self.queue.push(PendingTrap::BotClientCommand {
                seat,
                command,
                value: answer.value,
            });
        }
        self.next_queued(answer.value, guest)
    }

    /// A botlib-range trap, whole, through the legacy set.
    fn botlib(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<TrapStep, Fault> {
        let answer = self.with(guest, |scope| scope.botlib(trap));
        self.settle_bot(answer, guest)
    }

    /// `SV_SvEntityForGentity`'s check (sv_game.c:60): the
    /// entity number is the guest `s.number` at the pointer,
    /// bounded by `MAX_GENTITIES`, not pointer arithmetic.
    fn entity_number(&self, at: i32, guest: &dyn GuestAccess) -> Result<EntityNum, Fault> {
        let number = guest.word(at as u32);
        EntityNum::new(number, MAX_GENTITIES as u32)
            .ok_or_else(|| Fault::Drop(String::from("SV_SvEntityForGentity: bad gEnt")))
    }

    /// `Cvar_Update` (cvar.c:1393) of the guest `vmCvar_t` at `at`
    /// through `Cvars::read`: unchanged copies are left alone, a
    /// changed one is rewritten whole.
    fn update_cvar_copy(&mut self, guest: &mut dyn GuestAccess, at: u32) -> Result<(), Fault> {
        let handle = guest.word(at);
        let count = guest.word(at.wrapping_add(4));
        let copy = self.with(guest, |scope| -> Result<Option<GuestCopy>, Fault> {
            let read = contracts::Cvars::read(scope, CvarHandle(handle as u32))?;
            let Some(read) = read else {
                return Ok(None); // cleared by a cvar_restart
            };
            if read.modification_count == count {
                return Ok(None);
            }
            if read.string.len() + 1 > crate::cvars::GUEST_TEXT {
                return Err(Fault::Drop(format!(
                    "Cvar_Update: src {} length {} exceeds MAX_CVAR_VALUE_STRING",
                    String::from_utf8_lossy(read.string),
                    read.string.len()
                )));
            }
            Ok(Some(GuestCopy {
                handle,
                modification_count: read.modification_count,
                value: read.value,
                integer: read.integer,
                string: read.string.to_vec(),
            }))
        })?;
        if let Some(copy) = copy {
            write_cvar_copy(guest, at, &copy);
        }
        Ok(())
    }

    /// Answers one trap. Each arm is written against its
    /// C case (sv_game.c:305-487); the families and their
    /// quirks are named at the arm.
    fn core(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<TrapStep, Fault> {
        use contracts::{Clock, Commands, Cvars, Log, Net, Vfs, World};
        use number::*;
        let answer = |value: i32| Ok(TrapStep::Answer(value));
        let string = |guest: &dyn GuestAccess, n: usize| guest.string(trap.arg(n) as u32);
        match trap.number {
            G_PRINT => {
                let text = string(guest, 1);
                self.with(guest, |scope| scope.print(&text));
                answer(0)
            }
            G_ERROR => Err(Fault::Drop(
                String::from_utf8_lossy(&string(guest, 1)).into_owned(),
            )),
            G_MILLISECONDS => answer(self.with(guest, |scope| scope.milliseconds())),
            G_CVAR_REGISTER => {
                // `Cvar_Register` (cvar.c:1325): the guest copy
                // gets the handle and modificationCount -1,
                // then `Cvar_Update` fills it. vmCvar_t layout
                // verified 2026-12-24: handle 0, count 4,
                // value 8, integer 12, string 16 (272 bytes).
                let at = trap.arg(1) as u32;
                let name = string(guest, 2);
                let value = string(guest, 3);
                let flags = CvarFlags(trap.arg(4));
                let handle = self.with(guest, |scope| scope.register(&name, &value, flags))?;
                // VMA(0) is NULL (VM_ArgPtr, vm.c:772): a
                // NULL copy registers without a guest copy
                // (cvar.c:1376), it does not write at the
                // guest base. The real game registers
                // sv_cheats and gamename that way.
                if at != 0 {
                    guest.set_word(at, handle.0 as i32);
                    guest.set_word(at.wrapping_add(4), -1);
                    self.update_cvar_copy(guest, at)?;
                }
                answer(0)
            }
            G_CVAR_UPDATE => {
                self.update_cvar_copy(guest, trap.arg(1) as u32)?;
                answer(0)
            }
            G_CVAR_SET => {
                let name = string(guest, 1);
                // VMA(0) is NULL: Cvar_Set2 resets to the
                // default (cvar.c:534), it does not set the
                // empty string. The game resets the team
                // client-number cvars this way.
                let value = (trap.arg(2) != 0).then(|| string(guest, 2));
                self.with(guest, |scope| scope.set(&name, value.as_deref()))?;
                answer(0)
            }
            G_CVAR_VARIABLE_INTEGER_VALUE => {
                let name = string(guest, 1);
                answer(self.with(guest, |scope| scope.integer(&name)))
            }
            G_CVAR_VARIABLE_STRING_BUFFER => {
                // Missing cvar touches one byte, present cvar
                // zero-fills the buffer (cvar.c:150).
                let name = string(guest, 1);
                let at = trap.arg(2) as u32;
                match self.with(guest, |scope| scope.string(&name).map(<[u8]>::to_vec)) {
                    Some(text) => guest.write_buffer(at, trap.arg(3), &text, BufferFill::Strncpyz),
                    None => guest.set_byte(at, 0),
                }
                answer(0)
            }
            G_ARGC => answer(self.with(guest, |scope| scope.argc()) as i32),
            G_ARGV => {
                // `Cmd_ArgvBuffer` (cmd.c): out of range reads
                // empty, always `Q_strncpyz`.
                let text = match usize::try_from(trap.arg(1)) {
                    Ok(index) => self.with(guest, |scope| scope.argv(index).to_vec()),
                    Err(_) => Vec::new(),
                };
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
                    self.state
                        .core
                        .engine
                        .fs_close(FileHandle::new(handle as u32));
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
                let path = string(guest, 1);
                let extension = string(guest, 2);
                let at = trap.arg(3) as u32;
                let bufsize = trap.arg(4);
                guest.set_byte(at, 0);
                let names = self.with(guest, |scope| scope.list(&path, &extension));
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
                answer(self.state.core.engine.fs_seek(
                    FileHandle::new(handle as u32),
                    trap.arg(2),
                    origin,
                ))
            }
            G_LOCATE_GAME_DATA => {
                // Stored unchecked in C (sv_game.c:264); bases
                // are masked guest offsets here, negative
                // counts and strides clamp to zero where C
                // would walk backwards.
                let mask = guest.size() - 1;
                let max_clients = self.max_clients();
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
                        count: max_clients,
                    },
                });
                answer(0)
            }
            G_DROP_CLIENT => {
                // Out of range is silence (sv_game.c:108).
                let Some(seat) = self.seat(trap.arg(1)) else {
                    return answer(0);
                };
                let reason = string(guest, 2);
                self.queue.push(PendingTrap::DropClient { seat, reason });
                self.next_queued(0, guest)
            }
            G_SEND_SERVER_COMMAND => {
                let text = string(guest, 2);
                let to = match trap.arg(1) {
                    -1 => Some(Audience::All),
                    client => self.seat(client).map(Audience::Seat),
                };
                if let Some(to) = to {
                    self.with(guest, |scope| scope.send_command(to, &text))?;
                }
                self.next_queued(0, guest)
            }
            G_SET_CONFIGSTRING => {
                let index = trap.arg(1);
                let text = string(guest, 2);
                self.with(guest, |scope| scope.set_configstring(index as u32, &text))?;
                self.next_queued(0, guest)
            }
            G_GET_CONFIGSTRING => {
                let (index, bufsize) = (trap.arg(1), trap.arg(3));
                if bufsize < 1 {
                    return Err(Fault::Drop(format!(
                        "SV_GetConfigstring: bufferSize == {bufsize}"
                    )));
                }
                // The product arm reads through the bulletin,
                // which zero-fills the whole buffer even for
                // an empty entry (binder cs_read); the
                // reference arm's first-byte-only unset path
                // is not what the ledger hashes today.
                let text = self.with(guest, |scope| {
                    scope.configstring(index as u32).map(<[u8]>::to_vec)
                })?;
                guest.write_buffer(trap.arg(2) as u32, bufsize, &text, BufferFill::Strncpyz);
                answer(0)
            }
            G_SET_USERINFO => {
                let index = trap.arg(1);
                let Some(seat) = self.seat(index) else {
                    return Err(Fault::Drop(format!("SV_SetUserinfo: bad index {index}")));
                };
                let text = string(guest, 2);
                self.with(guest, |scope| scope.set_userinfo(seat, &text))?;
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
                let text = self.with(guest, |scope| scope.userinfo(seat).to_vec());
                guest.write_buffer(trap.arg(2) as u32, bufsize, &text, BufferFill::Strncpyz);
                answer(0)
            }
            G_LINKENTITY | G_UNLINKENTITY => {
                let number = self.entity_number(trap.arg(1), guest)?;
                if trap.number == G_LINKENTITY {
                    self.with(guest, |scope| scope.link(number))?;
                } else {
                    self.with(guest, |scope| scope.unlink(number))?;
                }
                answer(0)
            }
            G_ENTITIES_IN_BOX => {
                let mins = guest.vec3(trap.arg(1) as u32);
                let maxs = guest.vec3(trap.arg(2) as u32);
                let limit = trap.arg(4).max(0) as usize;
                let found = self.with(guest, |scope| scope.entities_in_box(mins, maxs, limit));
                for (i, number) in found.iter().enumerate() {
                    guest.set_word(
                        (trap.arg(3) as u32).wrapping_add(4 * i as u32),
                        number.index() as i32,
                    );
                }
                answer(found.len() as i32)
            }
            G_TRACE | G_TRACECAPSULE => {
                // NULL mins/maxs are the origin in C
                // (`SV_Trace`, sv_world.c:746): VMA(0) is
                // NULL, not the guest base.
                let bounds = |arg: i32| {
                    if arg == 0 {
                        [0.0; 3]
                    } else {
                        guest.vec3(arg as u32)
                    }
                };
                let request = TraceRequest {
                    start: guest.vec3(trap.arg(2) as u32),
                    end: guest.vec3(trap.arg(5) as u32),
                    mins: bounds(trap.arg(3)),
                    maxs: bounds(trap.arg(4)),
                    pass_entity: trap.arg(6),
                    content_mask: trap.arg(7),
                    capsule: trap.number == G_TRACECAPSULE,
                };
                let trace = self.with(guest, |scope| scope.trace(&request))?;
                write_trace(guest, trap.arg(1) as u32, &trace);
                answer(0)
            }
            G_POINT_CONTENTS => {
                let point = guest.vec3(trap.arg(1) as u32);
                let pass = trap.arg(2);
                answer(self.with(guest, |scope| scope.point_contents(point, pass))?)
            }
            G_IN_PVS | G_IN_PVS_IGNORE_PORTALS => {
                let eye = guest.vec3(trap.arg(1) as u32);
                let target = guest.vec3(trap.arg(2) as u32);
                let ignore = trap.number == G_IN_PVS_IGNORE_PORTALS;
                answer(self.with(guest, |scope| scope.in_pvs(eye, target, ignore))? as i32)
            }
            G_BOT_ALLOCATE_CLIENT => {
                // First free seat, Active at once, guest
                // `s.number` written (sv_bot.c:44). The seat
                // array is sized to sv_maxclients at spawn, so
                // the domain's first-free is C's.
                match self.with(guest, |scope| scope.allocate_bot_seat()) {
                    Some(seat) => answer(seat.index() as i32),
                    None => answer(-1),
                }
            }
            G_BOT_FREE_CLIENT => {
                let client = trap.arg(1);
                let Some(seat) = self.seat(client) else {
                    return Err(Fault::Drop(format!(
                        "SV_BotFreeClient: bad clientNum: {client}"
                    )));
                };
                self.with(guest, |scope| scope.free_bot_seat(seat));
                answer(0)
            }
            G_GET_USERCMD => {
                let client = trap.arg(1);
                let Some(seat) = self.seat(client) else {
                    return Err(Fault::Drop(format!(
                        "SV_GetUsercmd: bad clientNum:{client}"
                    )));
                };
                let cmd = self.with(guest, |scope| scope.usercmd(seat));
                write_usercmd(guest, trap.arg(2) as u32, &cmd);
                answer(0)
            }
            G_GET_ENTITY_TOKEN => {
                // `COM_Parse` with line breaks allowed
                // (q_shared.c:336), through the same Rust
                // tokenizer the product binder calls. Return
                // false only at the end with an empty token
                // (sv_game.c:425).
                let at = *self.entity_parse;
                let (next, token, len) = self.with(guest, |scope| {
                    let text = scope.map_entities();
                    let mut lines = formats::tokens::Lines::start();
                    let mut out = [0u8; formats::tokens::MAX_TOKEN];
                    let next = formats::tokens::next(text, at, true, &mut lines, &mut out);
                    let end = out.iter().position(|&b| b == 0).unwrap_or(out.len());
                    (next, out[..end].to_vec(), text.len())
                });
                guest.write_buffer(
                    trap.arg(1) as u32,
                    trap.arg(2),
                    &token,
                    BufferFill::Strncpyz,
                );
                match next {
                    Some(next) => {
                        *self.entity_parse = next;
                        answer(1)
                    }
                    None => {
                        *self.entity_parse = len;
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
                let time = self.with(guest, |scope| scope.real_time());
                let at = trap.arg(1) as u32;
                if at != 0 {
                    let fields = [
                        time.sec, time.min, time.hour, time.mday, time.mon, time.year, time.wday,
                        time.yday, time.isdst,
                    ];
                    for (i, field) in fields.iter().enumerate() {
                        guest.set_word(at.wrapping_add(4 * i as u32), *field);
                    }
                }
                answer(time.seconds)
            }
            BOTLIB_GET_SNAPSHOT_ENTITY => {
                // The seat's current frame, entity `sequence`
                // in it (sv_bot.c:629). Out-of-range seat or
                // sequence answers -1 where C reads past the
                // client array.
                let Some(seat) = self.seat(trap.arg(1)) else {
                    return answer(-1);
                };
                let sequence = trap.arg(2);
                answer(self.with(guest, |scope| scope.snapshot_entity(seat, sequence)))
            }
            BOTLIB_GET_CONSOLE_MESSAGE => {
                // `SV_BotGetConsoleMessage` (sv_bot.c:571):
                // the packet stamp moves before the check, an
                // empty command leaves the buffer untouched.
                let Some(seat) = self.seat(trap.arg(1)) else {
                    return answer(0);
                };
                match self.with(guest, |scope| scope.console_message(seat)) {
                    Some(text) => {
                        guest.write_buffer(
                            trap.arg(2) as u32,
                            trap.arg(3),
                            &text,
                            BufferFill::Strncpyz,
                        );
                        answer(1)
                    }
                    None => answer(0),
                }
            }
            BOTLIB_USER_COMMAND => {
                // `SV_ClientThink` (sv_client.c:2084): observer
                // first (its fault may mutate the cmd), record
                // unconditionally, think only when Active.
                // Out of range is silence (sv_game.c:478).
                let Some(seat) = self.seat(trap.arg(1)) else {
                    return answer(0);
                };
                let cmd = read_usercmd(guest, trap.arg(2) as u32);
                if self.with(guest, |scope| scope.record_bot_usercmd(seat, cmd)) {
                    self.queue.push(PendingTrap::UserCommand { seat });
                    self.next_queued(0, guest)
                } else {
                    answer(0)
                }
            }
            G_SEND_CONSOLE_COMMAND => {
                // Cbuf_ExecuteText (sv_game.c:332): every exec
                // position is queued for the host to execute
                // after the entry. C executes `EXEC_NOW` at once
                // inside the trap; the one-entry delay is the
                // recorded quirk (vstr nextmap). `EXEC_APPEND`
                // is the contract's queue; the other positions
                // are the legacy set's.
                let text = string(guest, 2);
                match trap.arg(1) {
                    2 => self.with(guest, |scope| scope.queue(&text)),
                    0 => self.with(guest, |scope| scope.queue_console(ExecWhen::Now, &text)),
                    _ => self.with(guest, |scope| scope.queue_console(ExecWhen::Insert, &text)),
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
                let text = self.with(guest, |scope| scope.serverinfo());
                guest.write_buffer(trap.arg(1) as u32, trap.arg(2), &text, BufferFill::Strncpyz);
                answer(0)
            }
            G_SET_BRUSH_MODEL => {
                // SV_SetBrushModel (sv_game.c:112): modelindex
                // from "*N", bounds from the submodel, bmodel
                // set, contents -1, then link.
                let number = self.entity_number(trap.arg(1), guest)?;
                let name = string(guest, 2);
                self.with(guest, |scope| scope.set_brush_model(number, &name))?;
                answer(0)
            }
            G_ADJUST_AREA_PORTAL_STATE => {
                let number = self.entity_number(trap.arg(1), guest)?;
                let open = trap.arg(2) != 0;
                self.with(guest, |scope| scope.set_area_portal(number, open))?;
                answer(0)
            }
            G_AREAS_CONNECTED => {
                let (a, b) = (trap.arg(1), trap.arg(2));
                answer(i32::from(
                    self.with(guest, |scope| scope.areas_connected(a, b)),
                ))
            }
            G_ENTITY_CONTACT | G_ENTITY_CONTACTCAPSULE => {
                // SV_EntityContact (sv_game.c:228): a zero-move
                // sweep of the box against the entity alone;
                // startsolid is the answer.
                let mins = guest.vec3(trap.arg(1) as u32);
                let maxs = guest.vec3(trap.arg(2) as u32);
                let number = self.entity_number(trap.arg(3), guest)?;
                let capsule = trap.number == G_ENTITY_CONTACTCAPSULE;
                let touching = self.with(guest, |scope| {
                    scope.entity_contact(mins, maxs, number, capsule)
                })?;
                answer(i32::from(touching))
            }
            G_DEBUG_POLYGON_CREATE => {
                let count = trap.arg(2).clamp(0, 128) as usize;
                let at = trap.arg(3) as u32;
                let points: Vec<[f32; 3]> =
                    (0..count).map(|i| guest.vec3(at + i as u32 * 12)).collect();
                answer(
                    self.state
                        .core
                        .engine
                        .bot_debug_polygon_create(trap.arg(1), &points),
                )
            }
            G_DEBUG_POLYGON_DELETE => {
                self.state.core.engine.bot_debug_polygon_delete(trap.arg(1));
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
            103 => answer(
                ((self.state.core.facts.trig)(f64::from(trap.float_arg(1))).0 as f32).to_bits()
                    as i32,
            ),
            104 => answer(
                ((self.state.core.facts.trig)(f64::from(trap.float_arg(1))).1 as f32).to_bits()
                    as i32,
            ),
            105 => answer(
                ((self.state.core.facts.atan2)(
                    f64::from(trap.float_arg(1)),
                    f64::from(trap.float_arg(2)),
                ) as f32)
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
                    let (s, c) = (self.state.core.facts.trig)(radians);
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
        let name = guest.string(trap.arg(1) as u32);
        let at = trap.arg(2) as u32;
        let answer = |value: i32| Ok(TrapStep::Answer(value));
        match trap.arg(3) {
            0 => match self.state.core.engine.fs_open_read(&name) {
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
                    self.with(guest, |scope| {
                        scope.print_line(
                            format!("WARNING: refusing to create relative path \"{shown}\"\n")
                                .into_bytes(),
                        )
                    });
                    guest.set_word(at, 0);
                    return answer(-1);
                }
                let mode = match mode {
                    1 => FsWriteMode::Write,
                    2 => FsWriteMode::Append,
                    _ => FsWriteMode::AppendSync,
                };
                match self.state.core.engine.fs_open_write(&name, mode) {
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
                let n = self.state.core.engine.fs_read(file, &mut buffer);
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
                let n = self.state.core.engine.fs_write(file, &buffer);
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
fn write_trace(guest: &mut dyn GuestAccess, at: u32, trace: &TraceResult) {
    guest.set_word(at, trace.all_solid as i32);
    guest.set_word(at.wrapping_add(4), trace.start_solid as i32);
    guest.set_float(at.wrapping_add(8), trace.fraction);
    guest.set_vec3(at.wrapping_add(12), trace.end_pos);
    guest.set_vec3(at.wrapping_add(24), trace.plane.normal);
    guest.set_float(at.wrapping_add(36), trace.plane.dist);
    guest.set_byte(at.wrapping_add(40), trace.plane.kind);
    guest.set_byte(at.wrapping_add(41), trace.plane.signbits);
    guest.set_byte(at.wrapping_add(42), 0);
    guest.set_byte(at.wrapping_add(43), 0);
    guest.set_word(at.wrapping_add(44), trace.surface_flags);
    guest.set_word(at.wrapping_add(48), trace.contents);
    guest.set_word(at.wrapping_add(52), trace.entity.word());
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

impl TrapSink for Dispatch<'_> {
    fn dispatch(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<TrapStep, Fault> {
        self.with(guest, |scope| scope.record_trap(trap));
        self.state
            .core
            .engine
            .transcript_before_trap(trap, guest.data());
        let step = match classify(trap.number) {
            TrapOwner::Core => self.core(trap, guest),
            TrapOwner::Botlib => self.botlib(trap, guest),
            TrapOwner::Unknown => Err(Fault::Drop(format!(
                "Bad game system trap: {}",
                trap.number
            ))),
        }?;
        match step {
            TrapStep::Answer(value) => {
                self.state
                    .core
                    .engine
                    .transcript_after_trap(trap, value, guest.data());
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
        self.state
            .core
            .engine
            .transcript_before_call(call.export(), depth, guest.data());
    }

    fn nested_exit(&mut self, call: GameCall, value: i32, depth: usize, guest: &dyn GuestAccess) {
        self.state
            .core
            .engine
            .transcript_after_call(call.export(), value, depth, guest.data());
    }

    fn top_exit(&mut self, call: GameCall, value: i32, guest: &dyn GuestAccess) {
        self.state
            .core
            .engine
            .transcript_after_call(call.export(), value, 1, guest.data());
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
                self.with(guest, |scope| scope.finish_drop(seat, &reason));
                self.next_queued(0, guest)?
            }
            Some(PendingTrap::UserCommand { .. }) => self.next_queued(0, guest)?,
            Some(PendingTrap::BotClientCommand { value, .. }) => self.next_queued(value, guest)?,
            None => TrapStep::Answer(0),
        };
        if let TrapStep::Answer(value) = step
            && let Some(trap) = self.unobserved.pop()
        {
            self.state
                .core
                .engine
                .transcript_after_trap(&trap, value, guest.data());
            self.observe(&trap, value, guest);
        }
        Ok(step)
    }
}

impl Dispatch<'_> {
    /// The harness observer after a trap answers
    /// (`Harness_MatchGameTrap`, sv_harness.c:255): the
    /// service hashes and reads guest structs, and its
    /// goal-spoil verdict performs before the guest resumes.
    fn observe(&mut self, trap: &Trap, value: i32, guest: &mut dyn GuestAccess) {
        let engine = &mut self.state.core.engine;
        if let Some(handle) = engine.harness_game_trap(trap, value, guest.data_mut()) {
            engine.bot_spoil_goal(handle);
        }
    }
}

/// `floor` for the trap path (core has none): exact for
/// every finite f32, identity for inf/NaN as C's floor is.
fn floor_f32(value: f32) -> f32 {
    if !value.is_finite() || value == 0.0 {
        return value;
    }
    let truncated = (value as i64) as f32;
    if value < 0.0 && truncated != value {
        truncated - 1.0
    } else if value.abs() >= 8388608.0 {
        value
    } else {
        truncated
    }
}

/// `ceil`, as [`floor_f32`].
fn ceil_f32(value: f32) -> f32 {
    if !value.is_finite() || value == 0.0 {
        return value;
    }
    let truncated = (value as i64) as f32;
    if value > 0.0 && truncated != value {
        truncated + 1.0
    } else if value.abs() >= 8388608.0 {
        value
    } else {
        truncated
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guest::GuestBytes;
    use alloc::boxed::Box;
    use alloc::collections::BTreeMap;
    use alloc::vec;
    use collision::{Scratch, Space};
    use engine::server::{Address, BotWorld, Engine, HarnessTick, PakChecksums, TrapFacts};
    use server::SeatState;

    /// `SVF_BOT` (g_public.h:41).
    const SVF_BOT: i32 = 0x8;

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
        fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
            self
        }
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
        fn harness_game_trap(&mut self, trap: &Trap, ret: i32, _guest: &mut [u8]) -> Option<i32> {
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
        fn harness_tick(&mut self, _tick: &HarnessTick) -> (i32, i32) {
            (0, 0)
        }
        fn bot_debug_polygon_create(&mut self, _color: i32, _points: &[[f32; 3]]) -> i32 {
            0
        }
        fn bot_debug_polygon_delete(&mut self, _id: i32) {}
    }

    struct Fixture {
        state: ServerState,
        located: Option<LocatedData>,
        entity_parse: usize,
        guest: GuestBytes,
    }

    impl Fixture {
        fn new() -> Self {
            let mut state = ServerState::with_services(Box::new(FakeEngine::default()));
            state.core.server.resize(4, 64);
            state.core.facts = TrapFacts {
                max_clients: 4,
                live: true,
                trig: |angle| (angle.sin(), angle.cos()),
                ..TrapFacts::default()
            };
            Fixture {
                state,
                located: None,
                entity_parse: 0,
                guest: GuestBytes::new(1 << 16),
            }
        }

        fn engine(&mut self) -> &mut FakeEngine {
            self.state
                .core
                .engine
                .as_any_mut()
                .downcast_mut::<FakeEngine>()
                .unwrap()
        }

        fn dispatch(&mut self, trap: Trap) -> Result<TrapStep, Fault> {
            let mut dispatch =
                Dispatch::new(&mut self.state, &mut self.located, &mut self.entity_parse);
            dispatch.dispatch(&trap, &mut self.guest)
        }

        /// Dispatches and, while the trap suspends, answers
        /// each nested call with Done, as the game would.
        fn run(&mut self, trap: Trap) -> Result<i32, Fault> {
            self.run_logged(trap).map(|(value, _)| value)
        }

        /// As [`Fixture::run`], also naming the nested calls.
        fn run_logged(&mut self, trap: Trap) -> Result<(i32, Vec<GameCall>), Fault> {
            let mut dispatch =
                Dispatch::new(&mut self.state, &mut self.located, &mut self.entity_parse);
            let mut nested = Vec::new();
            let mut step = dispatch.dispatch(&trap, &mut self.guest)?;
            loop {
                match step {
                    TrapStep::Answer(value) => return Ok((value, nested)),
                    TrapStep::Nested(call) => {
                        nested.push(call);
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
        fx.engine().now = 1234;
        fx.put(100, b"hello\n");
        assert_eq!(fx.run(Trap::new(number::G_PRINT, &[100])).unwrap(), 0);
        assert_eq!(fx.state.core.lines, vec![b"hello\n".to_vec()]);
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
            fx.engine().observed,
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
            fx.state
                .core
                .console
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
        fx.state.core.argv = vec![b"say".to_vec(), b"hi there".to_vec()];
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
        fx.engine()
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
        fx.engine().fail_read = true;
        fx.guest.write_bytes(2050, &[0xaa; 4]);
        assert_eq!(
            fx.run(Trap::new(number::G_FS_READ, &[2050, 4, handle]))
                .unwrap(),
            0
        );
        assert_eq!(&fx.guest.data()[2050..2054], &[0xaa; 4]);
        fx.engine().fail_read = false;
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
        assert_eq!(fx.engine().files[b"written".as_slice()], b"hi");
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
        fx.engine().files.insert(b"maps/y.txt".to_vec(), Vec::new());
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
        fx.state.core.space = Some(synthetic_space());
        fx.state
            .core
            .server
            .clear_world(fx.state.core.space.as_ref().unwrap())
            .unwrap();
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
        fx.state.core.server.seats_mut()[1].state = SeatState::Active;
        fx.state.core.server.seats_mut()[2].state = SeatState::Primed;
        fx.put(100, b"hello cs");
        fx.run(Trap::new(number::G_SET_CONFIGSTRING, &[5, 100]))
            .unwrap();
        // Active seat told at once; primed seat owed.
        assert_eq!(
            fx.state.core.server.outbox().read(1, 1),
            b"cs 5 \"hello cs\"\n"
        );
        assert_eq!(
            fx.state.core.server.owed_configstring_commands(2, false),
            vec![b"cs 5 \"hello cs\"\n".to_vec()]
        );
        // Unchanged post tells nobody.
        fx.run(Trap::new(number::G_SET_CONFIGSTRING, &[5, 100]))
            .unwrap();
        assert_eq!(fx.state.core.server.seats()[1].reliable.sequence, 1);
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
        assert_eq!(fx.state.core.server.seats()[1].name, b"Grunt");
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
        fx.state.core.server.seats_mut()[1].state = SeatState::Active;
        fx.state.core.server.seats_mut()[1].name = b"Grunt".to_vec();
        fx.put(100, b"print \"hi\\n\"");
        // Broadcast posts to every seat; single post to one.
        fx.run(Trap::new(number::G_SEND_SERVER_COMMAND, &[-1, 100]))
            .unwrap();
        assert_eq!(fx.state.core.server.outbox().read(1, 1), b"print \"hi\\n\"");
        fx.run(Trap::new(number::G_SEND_SERVER_COMMAND, &[1, 100]))
            .unwrap();
        assert_eq!(fx.state.core.server.seats()[1].reliable.sequence, 2);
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
        assert_eq!(
            fx.state.core.server.outbox().read(1, 1),
            b"print \"Grunt^7 kicked\n\""
        );
        assert_eq!(fx.state.core.server.seats()[1].state, SeatState::Active);
        // Run whole: the disconnect nests, then the drop finishes.
        let mut fx = Fixture::new();
        fx.state.core.server.seats_mut()[1].state = SeatState::Active;
        fx.state.core.server.seats_mut()[1].name = b"Grunt".to_vec();
        fx.put(200, b"kicked");
        let (value, nested) = fx
            .run_logged(Trap::new(number::G_DROP_CLIENT, &[1, 200]))
            .unwrap();
        assert_eq!(nested, vec![GameCall::ClientDisconnect { seat: 1 }]);
        let step = TrapStep::Answer(value);
        assert_eq!(step, TrapStep::Answer(0));
        assert_eq!(fx.state.core.server.seats()[1].state, SeatState::Zombie);
    }

    #[test]
    fn bot_allocate_free_and_host_bot_cases() {
        let mut fx = Fixture::new();
        fx.run(Trap::new(
            number::G_LOCATE_GAME_DATA,
            &[4096, 64, 1024, 32768, 512],
        ))
        .unwrap();
        fx.state.core.server.clocks_mut().server_time = 5000;
        let seat = fx
            .run(Trap::new(number::G_BOT_ALLOCATE_CLIENT, &[]))
            .unwrap();
        assert_eq!(seat, 0);
        assert_eq!(fx.state.core.server.seats()[0].state, SeatState::Active);
        assert_eq!(fx.guest.word(4096), 0, "s.number written");
        // Console message: post, then the bot reads it once.
        fx.state.core.server.seats_mut()[0].reliable.sequence = 0;
        fx.state.core.server.post_server_command(0, b"print \"yo\"");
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
        fx.state.core.server.entity_ring_mut().states = vec![[abi::Word::from_i32(7); 52]];
        fx.state.core.server.seats_mut()[0]
            .snapshot
            .ring
            .frame_mut(1)
            .entities = server::Span { first: 0, count: 1 };
        fx.state.core.server.seats_mut()[0]
            .netchan
            .outgoing_sequence = 1;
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
        fx.state.core.server.seats_mut()[0].name = b"Bot".to_vec();
        fx.guest.set_word(4096 + 424, SVF_BOT | 0x20);
        fx.run(Trap::new(number::G_BOT_FREE_CLIENT, &[0])).unwrap();
        assert_eq!(fx.state.core.server.seats()[0].state, SeatState::Free);
        assert!(fx.state.core.server.seats()[0].name.is_empty());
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
        fx.state.core.server.seats_mut()[1].state = SeatState::Active;
        fx.state.core.server.seats_mut()[1].last_usercmd = server::UserCmd {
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
        fx.state.core.map_entities = b"{ \"classname\" \"worldspawn\" }".to_vec();
        fx.entity_parse = 0;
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
        fx.state.core.facts.real_time = 1_700_000_000;
        fx.state.core.facts.real_time_fields = [0, 13, 22, 14, 10, 123, 2, 317, 0];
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
        fx.engine().bot_answer = BotTrapAnswer {
            value: 55,
            ..BotTrapAnswer::default()
        };
        fx.engine().spoil = Some(3);
        assert_eq!(
            fx.run(Trap::new(number::BOTLIB_AI_CHOOSE_LTG_ITEM, &[3]))
                .unwrap(),
            55
        );
        assert_eq!(fx.engine().bot_traps, vec![535]);
        assert_eq!(fx.engine().spoiled, vec![3]);
        // PRT_EXIT capture faults with the captured text.
        fx.engine().bot_answer = BotTrapAnswer {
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
        fx.state.core.server.seats_mut()[0].state = SeatState::Active;
        fx.engine().bot_answer = BotTrapAnswer {
            value: 9,
            exit: None,
            client_commands: vec![(0, b"say hello".to_vec())],
        };
        assert_eq!(fx.run(Trap::new(400, &[0])).unwrap(), 9);
        assert_eq!(fx.state.core.argv, vec![b"say".to_vec(), b"hello".to_vec()]);
    }

    #[test]
    fn remainder_and_trap_family_traps() {
        let mut fx = Fixture::new();
        fx.state.core.facts.serverinfo = b"\\mapname\\aggressor".to_vec();
        fx.state.core.facts.atan2 = |y, x| y.atan2(x);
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
        assert_eq!(fx.state.core.commands.last().unwrap(), b"map_restart 0");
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
