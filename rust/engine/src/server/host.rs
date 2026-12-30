//! The typed server host: owns the server state ([`ServerState`]:
//! the server domain, the platform services, the console, the entity
//! store), builds the server game from the [`Composition`] at spawn,
//! and drives it only through [`ServerGame`] with a [`ServerCtx`] over
//! the state. It also owns frame order, the spawn/packet state
//! machine and operator commands as console commands. It never names
//! a game or the QVM: the qagame adapter (`runtime::qagame`, legacy
//! tier) plugs in through the composition like a native game would.
//!
//! The call protocol: one entry point runs at a time. Work a
//! capability call schedules for another entry point (a drop a post
//! overflowed) waits in the state and runs after the entry point
//! returns, in the order it was scheduled; queued console text waits
//! for the frame or entry to hand it to the console. Nothing
//! re-enters the game. (The qagame adapter takes its overflow drops
//! nested instead, inside the trap, as C ran them; see its docs.)
//!
//! Performance is measured here: [`ServerHost::frame`] is the server
//! frame, the unit the slice's within-noise acceptance compares.
//! Design: `docs/architecture.md`, Server host.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use contracts::{
    Admission, ConnectInfo, FrameStep, GameFault, InitInfo, Seat, ServerCtx, ServerGame,
};
use server::lobby::{Act, Authorize, Clock, Connect, Facts as LobbyFacts, Line, Seat as LobbySeat};

use server::{
    ConnectFacts, ConnectOutcome, ConnectStep, DownloadOpen, DownloadWrite, DropStep, FrameAction,
    FrameEffect, FrameFacts, GameVerdict, IntakeFacts, ItemStep, MapOrder, MessageStep, MoveStep,
    NextTransmit, OperatorEffect, OperatorFacts, OrderEffect, OrderFacts, Peer, PostStep, Reader,
    SeatEffect, SeatOccupant, SeatState, Sitter, SnapshotFacts, SnapshotFault, SnapshotWorld,
    Standing, TransmitStep, UcmdStep, UserinfoFacts, UserinfoOutcome,
};

use super::lifecycle::{
    LifecycleFacts, LifecycleOutcome, PendingSequence, ShutdownStage, SpawnKind, SpawnStage,
};
use super::services::{Address, AddressKind, Engine, FileHandle, FsWriteMode};
use super::state::{LocatedData, ServerState, TrapFacts};
use crate::Composition;
use crate::commands::Handler;
use crate::console::Outcome as ConsoleOutcome;
use crate::cvars::flag;
use crate::output::Fault;
use crate::tokens::Tokens;

/// How a seat operation settled at the host: the seat it concerned
/// connect comes back as `RaiseFatal`), and the console lines the
/// operation printed, in order. Send and outbox effects are
/// performed by the host as they arise, interleaved with game calls
/// in C's order; console lines are returned because printing them
/// is the caller's console, not an engine service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeatOutcome {
    pub seat: Option<usize>,
    pub step: Step,
    pub console: Vec<Line>,
}

/// Plain values one datagram is judged against, read by the
/// host entry's caller from the runtime console and the spawn
/// state: the lobby's facts minus the seat views (the host
/// builds those from its own seats, with `scores` for the
/// browser answers), what a connect needs, and what intake
/// needs. Never cvar pointers.
#[derive(Clone, Copy, Debug)]
pub struct PacketFacts<'a> {
    /// The clock read once for this packet (`Sys_Milliseconds`
    /// and `svs.time`).
    pub clock: Clock,
    /// What the browser answers describe.
    pub browser: server::Facts<'a>,
    /// Each seat's score for the browser answers, by seat
    /// index (`persistant[PERS_SCORE]`, read from the guest by
    /// the caller until trap dispatch owns it, M3.7); seats
    /// past the end read as zero.
    pub scores: &'a [i32],
    /// `Cvar_InfoString(CVAR_SERVERINFO)`.
    pub serverinfo: &'a [u8],
    /// `g_gametype == GT_SINGLE_PLAYER || ui_singlePlayerActive`.
    pub single_player: bool,
    /// `sv_rconPassword->string`.
    pub rcon_password: &'a [u8],
    /// `sv_minPing` and `sv_maxPing` (`->value`).
    pub min_ping: f32,
    pub max_ping: f32,
    /// `sv_reconnectlimit->integer`.
    pub reconnect_limit: i32,
    /// `com_protocol->integer`.
    pub protocol: i32,
    /// `com_legacyprotocol`; zero without LEGACY_PROTOCOL.
    pub legacy_protocol: i32,
    /// `NET_AdrToString(from)`, host-spelled (E7).
    pub from_text: &'a [u8],
    /// `Sys_IsLANAddress(from)`, computed by the caller.
    pub from_lan: bool,
    /// `None` in a STANDALONE build.
    pub authorize: Option<Authorize<'a>>,
    /// What a connect the lobby lets in is judged with.
    pub connect: &'a ConnectFacts<'a>,
    /// What a seat packet's intake is judged with.
    pub intake: &'a IntakeFacts,
    /// What a snapshot sent from inside intake (the unpure
    /// drop's `SnapshotNow`) is judged with (M3.6).
    pub snapshot: SnapshotFacts<'a>,
}

/// (an rcon command comes back as `RunCommand`, an oversize
/// transmit as `RaiseDrop`) and the console lines it printed,
/// in order, lobby lines first as C prints them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PacketOutcome {
    pub step: Step,
    pub console: Vec<Line>,
}

/// How one round of download messages settled
/// (`SV_SendDownloadMessages`): blocks sent, console lines in
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadOutcome {
    pub sent: usize,
    pub console: Vec<Line>,
    pub step: Step,
}

/// killserver comes back as its request), the console lines
/// it printed in order, and how many game ticks ran.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameOutcome {
    pub step: Step,
    pub console: Vec<Line>,
    pub ticks: i32,
}

/// The snapshot world and the facts it is judged with,
/// bundled for the intake path: a snapshot can be sent from
/// inside a client command (the unpure drop), so the world
/// travels with the packet.
pub struct SnapshotContext<'a, 'w, 'g> {
    pub facts: SnapshotFacts<'a>,
    /// The world a `SnapshotNow` composes from. `None` in
    /// the product (M3.11): the host builds the world from
    /// its own located guest and collision space at the
    /// point of use, because the guest slice lives in the
    /// game field and cannot be lent across an entry call
    /// that also borrows the host. The dry run lends its
    /// synthetic world explicitly.
    pub world: Option<&'w mut SnapshotWorld<'g>>,
}

/// Plain values `send_queued` is judged with: what download
/// rounds need, what rate pacing needs, and `sv_dlRate`
/// (0 is unpaced, as C reads it).
#[derive(Clone, Copy, Debug)]
pub struct QueuedFacts<'a> {
    pub intake: &'a IntakeFacts,
    pub snapshot: &'a SnapshotFacts<'a>,
    pub dl_rate: i32,
}

/// What one `send_queued` round settled: C's `timeVal`, the
/// console lines the download rounds printed, and a raise
/// step a download transmit stopped at. The plain `i32`
/// return dropped the lines and the rate cvar corrections
/// (punch 3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueuedOutcome {
    pub time_val: i32,
    pub console: Vec<Line>,
    pub step: Step,
}

/// Where a command's output is redirected: nowhere, or back to the
/// packet's sender (rcon, sv_main.c SVC_RemoteCommand). There is no
/// client-seat redirect producer in C or Rust: seat output rides
/// server commands (`print "..."`), so the former Client arm was dead
/// scaffolding and was deleted in M6.1 with producer evidence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Redirect {
    None,
    Packet(Address),
}

/// A C operation that may raise, or that re-enters the server at the
/// top level. The state machine returns it as a request and no Rust
/// [`ServerHost::resume`] with the result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineRequest {
    /// `CL_MapLoading`: may drop to menu (sv_init.c:532).
    ClientMapLoading,
    /// `CL_ShutdownAll(qfalse)` (sv_init.c:535).
    /// M3.10 scaffold addition.
    ClientShutdownAll,
    /// `FS_Restart(checksum_feed)` (sv_init.c:590).
    /// M3.10 scaffold: the feed rides along; the M3.1
    /// shape named neither it nor the map below.
    FsRestart { checksum_feed: i32 },
    /// `CM_LoadMap(maps/<map>.bsp)` (sv_init.c:592):
    /// raises `ERR_DROP` on a bad map. The resume
    /// result is [`ResumeResult::MapLoaded`].
    CmLoadMap { map: Vec<u8> },
    /// `Hunk_Clear`: frees under live pointers
    /// (sv_init.c:538). After it no hunk mark is set,
    /// the botlib precondition (lifecycle.rs).
    HunkClear,
    /// `Hunk_SetMark` at the end of spawn
    /// (sv_init.c:727). M3.10 scaffold addition.
    HunkSetMark,
    /// ledger open may raise `ERR_FATAL`
    /// (sv_harness.c:108), net schedule likewise
    /// (sv_net_harness.c:76). M3.10 scaffold addition;
    /// per-tick observer calls stay services.
    ObserverSetup,
    /// `NET_JoinMulticast6` at startup (sv_init.c:400):
    /// failure, but it is not an engine service, so it
    /// rides a request like its leave twin. M3.10 fill
    /// amendment: the scaffold table omitted it.
    JoinMulticast,
    /// `NET_LeaveMulticast6` (sv_init.c:868).
    /// M3.10 scaffold addition.
    LeaveMulticast,
    /// `SV_MasterShutdown` (sv_init.c:878): heartbeat
    /// to masters with the down state; resolution and
    /// M3.10 scaffold addition.
    MasterShutdown,
    /// `CL_Disconnect(qfalse)` at shutdown end
    /// (sv_init.c:905), suppressed when
    /// `sv_killserver == 2`. M3.10 scaffold addition.
    ClientDisconnect,
    /// Rcon / operator command execution under a redirect.
    /// (M3.4 scaffold amendment: the command text rides along;
    /// the M3.1 shape named only the redirect, which the rcon
    /// act cannot be performed from.)
    RunCommand {
        redirect: Redirect,
        command: Vec<u8>,
    },
    /// `SV_Shutdown(reason)` (M3.9a `killserver`): drops
    /// every seat, shuts the game down and may re-enter at
    /// the top level, so it runs with no Rust frame live;
    /// M3.10 owns the sequence behind it.
    Shutdown(Vec<u8>),
    /// `SV_SpawnServer(map, order.kick_bots)` with the
    /// map order's cvar writes around it (M3.9b `map`
    /// family and the `map_restart` respawn): raises on a
    /// bad map and re-enters, so it runs with no Rust
    /// frame live; M3.10 owns the sequence behind it.
    Spawn {
        map: Vec<u8>,
        order: MapOrder,
        kind: SpawnKind,
    },
    /// The in-place `map_restart` sequence (M3.9b):
    /// game restart, settle frames, seats reconnect and
    /// re-enter, denied seats dropped naming `delay`.
    /// M3.10 owns the sequence behind it.
    MapRestart { delay: i32 },
    /// `Com_Error(ERR_DROP)` after Rust has unwound.
    RaiseDrop(String),
    /// `Com_Error(ERR_FATAL)` after Rust has unwound.
    RaiseFatal(String),
}

/// The operator commands this host registers, in
/// `SV_AddOperatorCommands` order (sv_ccmds.c:2142) within
/// each slice; the index is the `Handler::Operator` value.
/// `say`/`tell`/`sayto` register only when dedicated, as
/// C registers them (:2180). M3.9b appended its names
/// after M3.9a's (indexes already handed out never move),
/// in C's relative order: `banUser`/`banClient` register
/// only when not standalone (:2153), and the demo build
/// has no `devmap`/`spmap`/`spdevmap` (:2171, a build
/// fact the binder settles, not a runtime gate here).
/// Indexes 10.. are [`server::Server::operator_orders`]'
/// names; below that, `operator_command`'s.
pub const OPERATOR_COMMANDS: [&[u8]; 29] = [
    b"heartbeat",
    b"status",
    b"serverinfo",
    b"systeminfo",
    b"dumpuser",
    b"sectorlist",
    b"killserver",
    b"say",
    b"tell",
    b"sayto",
    b"kick",
    b"banUser",
    b"banClient",
    b"kickbots",
    b"kickall",
    b"kicknum",
    b"clientkick",
    b"map_restart",
    b"map",
    b"devmap",
    b"spmap",
    b"spdevmap",
    b"rehashbans",
    b"listbans",
    b"banaddr",
    b"exceptaddr",
    b"bandel",
    b"exceptdel",
    b"flushbans",
];

/// The authorize server's address as the binder resolved
/// it for a `banUser`/`banClient` command (arbiter ruling
/// M3.9b: resolution is the binder's, handed in as facts,
/// no new crossing; the `ask_authority` precedent). C
/// resolves `authorize.quake3arena.com` once, caches it in
/// `svs.authorizeAddress`, and prints the resolution when
/// it happens; which of those states this command is in
/// is the caller's fact, and the prints and the send are
/// the host's, in C's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthorizeAddress {
    /// Cached from an earlier resolve: no prints, the
    /// send goes to this peer at `PORT_AUTHORIZE`.
    Cached(Peer),
    /// Resolved for this command: the resolving and
    /// resolved lines print, then the send.
    Resolved(Peer),
    /// Resolution was attempted for this command and
    /// failed: the resolving and couldn't-resolve lines
    /// print, and nothing is sent.
    ResolveFailed,
    /// `NA_BAD`: nothing prints, nothing is sent.
    Bad,
}

/// Plain values one operator command needs that the host
/// cannot read itself: guest scores and caller-spelled
/// addresses (E7). Running, map name, seat limit and the
/// info strings come from the host's own console cvars
/// (`com_sv_running`, `sv_mapname`, `sv_maxclients`,
/// `Cvar_InfoString`/`_Big` over `flag::SERVERINFO`/
/// `SYSTEMINFO`), as plain values, never cvar pointers.
#[derive(Clone, Copy, Debug)]
pub struct OperatorHostFacts<'a> {
    /// Each seat's score by index
    /// (`persistant[PERS_SCORE]`); past the end, zero.
    pub scores: &'a [i32],
    /// Each seat's address, spelled by the caller
    /// (`NET_AdrToString`); past the end, empty.
    pub addresses: &'a [&'a [u8]],
    /// `com_frameTime == sv.serverId` (M3.9b
    /// `map_restart`): the frame clock and server id are
    /// spawn state the host does not own until M3.10.
    pub same_frame: bool,
    /// `sv_maxclients->modified || sv_gametype->modified`
    /// (M3.9b `map_restart`): cvar modified flags are the
    /// caller's console fact until the binder shares one
    /// console (M3.11).
    pub changed: bool,
    /// The authorize address for `banUser`/`banClient`,
    /// resolved by the binder (see [`AuthorizeAddress`]).
    pub authorize: AuthorizeAddress,
}

/// How one operator command settled at the host: the step
/// `EngineRequest::Shutdown`) and the console lines it
/// printed, in order, overflow-drop lines interleaved
/// where their post arose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperatorHostOutcome {
    pub step: Step,
    pub console: Vec<Line>,
}

/// cannot read from its console or spawn state (M3.11
/// entry wrappers): the sender's spelling and
/// classification (E7), the authorize resolution and its
/// cache, the purity pk3 answer, and the build-constant
/// pak directories. Everything else `packet_entry` reads
/// from the shared console, as `SV_LobbyFacts` read the
/// cvar records.
#[derive(Clone, Debug)]
pub struct PacketExternal {
    pub clock_ms: i32,
    pub from_text: Vec<u8>,
    pub from_lan: bool,
    pub from_local: bool,
    /// `com_dedicated->integer`: a listen server
    /// (`dedicated == 0` with the server running) has no
    /// flood protection.
    pub dedicated: i32,
    /// `None` in a STANDALONE build.
    pub authorize: Option<AuthorizeExternal>,
    pub purity_game: Option<(i32, i32)>,
    pub game_dir: &'static [u8],
    pub game_paks: usize,
    pub mission_paks: Option<(&'static [u8], usize)>,
}

/// (`svs.authorizeAddress`); the game directory and
/// strictness text are console reads the wrapper makes.
#[derive(Clone, Copy, Debug)]
pub struct AuthorizeExternal {
    pub standalone: bool,
    pub server: Option<Peer>,
}

/// the heartbeat text the caller chose, and the info
/// strings when their modified flags are set (the wrapper
/// clears the flags after the frame, as C clears
/// `cvar_modifiedFlags`).
#[derive(Clone, Debug)]
pub struct FrameExternal {
    pub dedicated: i32,
    pub cl_paused: bool,
    pub heartbeat_public: bool,
    pub masters: Vec<Peer>,
    pub master_names: Vec<Vec<u8>>,
    pub heartbeat_message: Vec<u8>,
    pub serverinfo: Option<Vec<u8>>,
    pub systeminfo: Option<Vec<u8>>,
}

/// frame-clock comparison and the modified pair are C
/// the wrapper reads from the guest and the seats.
#[derive(Clone, Copy, Debug)]
pub struct OperatorExternal {
    pub same_frame: bool,
    pub changed: bool,
    pub authorize: AuthorizeAddress,
}

/// How far a host entry got: finished, or stopped at a request for
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Done,
    Request(EngineRequest),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResumeResult {
    Completed,
    /// `CM_LoadMap` finished: the whole-file checksum
    /// (cm_load.c:621) spawn writes to `sv_mapChecksum`
    /// and botlib checks the AAS header against
    /// (be_aas_file.c:385), and the map entity string
    /// (`CM_EntityString`) the entity-token trap walks.
    /// M3.10 scaffold addition.
    MapLoaded {
        checksum: i32,
        entity_string: Vec<u8>,
    },
    /// The request failed in a way the state machine must hear about
    /// as a value rather than a raise, with the reason text.
    Failed(Vec<u8>),
}

/// The typed server host.
pub struct ServerHost {
    composition: Composition,
    state: ServerState,
    /// Built from `composition.server` at spawn, dropped at final
    /// shutdown (stock `gvm`). `None` before the first spawn and
    /// after shutdown.
    game: Option<Box<dyn ServerGame>>,
    /// When the next download round may go (`dlNextRound`,
    /// sv_main.c:1638): `send_queued` paces download rounds
    /// by `sv_dlRate` against it. The queues it paces are
    /// the domain's; only this stamp is the host's, as C
    /// keeps it in a static.
    dl_next_round: i32,
    /// The lifecycle sequence in flight between
    /// requests (lifecycle.rs).
    pending_sequence: Option<PendingSequence>,
    /// Facts the running spawn settled, kept so frame
    /// and trap facts derive from spawn state instead
    /// of arriving piecemeal. Also the pending sequence's
    /// facts: `resume` takes no facts argument, so the
    /// entry settles them here.
    spawn_facts: Option<LifecycleFacts>,
    /// `svs.initialized`: startup ran and shutdown has
    /// not cleared it (sv_init.c:372, :896).
    initialized: bool,
    /// `com_sv_running` as this host settled it.
    running: bool,
    /// `sv.state == SS_LOADING`.
    loading: bool,
    /// `sv.restarting` during an in-place restart.
    restarting: bool,
    /// `sv.serverId` / `sv.restartedServerId` /
    /// `sv.checksumFeed` (sv_init.c:602-604).
    server_id: i32,
    restarted_server_id: i32,
    checksum_feed: i32,
    /// `svs.snapFlagServerBit`, toggled per spawn and
    /// in-place restart (SNAPFLAG_SERVERCOUNT = 4).
    snap_flag: i32,
    /// The map the running spawn loaded (`mapname`).
    map_name: Vec<u8>,
    /// Cvar writes the running sequence made, in C's
    /// order, riding one `RunCommand` at completion
    /// (lifecycle.rs outcome contract).
    pending_commands: Vec<u8>,
}

impl ServerHost {
    /// A host over the app's platform services, with the games the
    /// app composed. No game is built until the first spawn.
    pub fn new(composition: Composition, engine: Box<dyn Engine>) -> Self {
        ServerHost {
            composition,
            state: ServerState::with_services(engine),
            game: None,
            dl_next_round: 0,
            pending_sequence: None,
            spawn_facts: None,
            initialized: false,
            running: false,
            loading: false,
            restarting: false,
            server_id: 0,
            restarted_server_id: 0,
            checksum_feed: 0,
            snap_flag: 0,
            map_name: Vec::new(),
            pending_commands: Vec::new(),
        }
    }

    pub fn state(&self) -> &ServerState {
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut ServerState {
        &mut self.state
    }

    pub fn server(&self) -> &server::Server {
        &self.state.core.server
    }

    pub fn server_mut(&mut self) -> &mut server::Server {
        &mut self.state.core.server
    }

    /// The platform services the app composed in.
    pub fn engine(&self) -> &dyn Engine {
        &*self.state.core.engine
    }

    pub fn engine_mut(&mut self) -> &mut dyn Engine {
        &mut *self.state.core.engine
    }

    /// Whether a server game is built (stock `gvm != NULL`).
    pub fn game_loaded(&self) -> bool {
        self.game.is_some()
    }

    /// Traps the qagame adapter dispatched, when recording.
    pub fn traps(&self) -> &[super::services::Trap] {
        &self.state.core.traps
    }

    /// Whether dispatched traps are recorded. Tests and dry runs
    /// read the recording; the live host turns it off at init, as
    /// an unbounded recording OOMs the wasm heap within a map load.
    pub fn set_record_traps(&mut self, record: bool) {
        self.state.core.record_traps = record;
        if !record {
            self.state.core.traps = Vec::new();
        }
    }

    pub fn set_console(&mut self, console: crate::console::Console) -> crate::console::Console {
        core::mem::replace(&mut self.state.core.console, console)
    }

    pub fn console(&self) -> &crate::console::Console {
        &self.state.core.console
    }

    pub fn console_mut(&mut self) -> &mut crate::console::Console {
        &mut self.state.core.console
    }

    /// Where the game located its arrays, as the store mirrors them.
    pub fn located(&self) -> Option<LocatedData> {
        self.state.store.located()
    }

    pub fn set_space(&mut self, space: server::Space) {
        self.state.core.space = Some(space);
    }

    /// The map entity text `World::map_entities` answers
    /// (`CM_EntityString`); the game's parse point restarts at
    /// each init.
    pub fn set_entity_parse(&mut self, text: Vec<u8>) {
        self.state.core.map_entities = text;
    }

    pub fn set_trap_facts(&mut self, facts: TrapFacts) {
        self.state.core.facts = facts;
    }

    /// Lines the game printed (and capability warnings) since the
    /// last take.
    pub fn take_trap_console(&mut self) -> Vec<Vec<u8>> {
        core::mem::take(&mut self.state.core.lines)
    }

    /// The seat entity's `SVF_NOSERVERINFO` from the store, false
    /// before the game located its data, as the resend then
    /// includes server info.
    fn seat_hides_server_info(&mut self, seat: usize) -> bool {
        self.state.store.entity_word(seat, |fields| fields.sv_flags) & 0x200 != 0
    }

    /// One forced cvar write (`Cvar_Set`) on the shared
    /// console, its printed lines joining `console` in order.
    fn set_cvar_forced(&mut self, name: &[u8], value: &[u8], console: &mut Vec<Line>) {
        let (cvars, out) = self.state.core.console.cvars_and_out();
        cvars.set(name, Some(value), true, out);
        for text in self.state.core.console.out.take() {
            console.push(Line {
                developer: false,
                text,
            });
        }
    }

    fn drain_trap_console(&mut self, console: &mut Vec<Line>) {
        for text in core::mem::take(&mut self.state.core.lines) {
            console.push(Line {
                developer: false,
                text,
            });
        }
    }

    /// Enters the game with a context over the state, then runs the
    /// drops its capability calls scheduled (a post that overflowed
    /// a seat's reliable queue), in order, as full host drops. A
    /// fault ends the game in progress: no scheduled work runs after
    /// it, as C's longjmp skipped the rest of the frame.
    fn call<R>(
        &mut self,
        entry: impl FnOnce(&mut dyn ServerGame, &mut ServerCtx<'_>) -> Result<R, GameFault>,
    ) -> Result<R, Fault> {
        let Some(game) = self.game.as_deref_mut() else {
            return Err(Fault::Drop(String::from(
                "server game entered before spawn",
            )));
        };
        let result = entry(game, &mut ServerCtx::new(&mut self.state));
        let answer = match result {
            Ok(answer) => answer,
            Err(fault) => {
                self.state.core.overflow_drops.clear();
                return Err(fault.into());
            }
        };
        let drops = core::mem::take(&mut self.state.core.overflow_drops);
        for (seat, reason) in drops {
            let outcome = self.drop_client(seat, &reason)?;
            self.state
                .core
                .lines
                .extend(outcome.console.into_iter().map(|line| line.text));
        }
        Ok(answer)
    }

    // The typed entry points, one per `ServerGame` method. The host
    // frame and the seat and lifecycle flows below call these at C's
    // points; they are public for the contract tests and tools.

    /// Builds the composition's game without entering it, for
    /// drivers and tests that run entry points directly rather
    /// than through a spawn. A spawn rebuilds it.
    pub fn build_game(&mut self) {
        self.game = self.composition.server.map(|constructor| constructor());
    }

    /// Installs a specific game without entering it, for
    /// drivers that script the game and keep its state. A
    /// spawn rebuilds from the composition.
    pub fn build_game_with(&mut self, game: Box<dyn ServerGame>) {
        self.game = Some(game);
    }

    /// Builds the game on a fresh spawn (keeps it on a restart in
    /// place) and initializes the level.
    pub fn spawn_game(&mut self, info: InitInfo) -> Result<(), Fault> {
        if !info.restart || self.game.is_none() {
            let Some(constructor) = self.composition.server else {
                return Err(Fault::Drop(String::from("no game registered")));
            };
            self.game = Some(constructor());
        }
        self.call(|game, ctx| game.init(ctx, info))
    }

    /// Shuts the game down; a final shutdown that returns also drops
    /// it and forgets the store's layout (`SV_ShutdownGameProgs`).
    pub fn shutdown_game(&mut self, restart: bool) -> Result<(), Fault> {
        if self.game.is_none() {
            return Ok(());
        }
        // A fault inside the shutdown call keeps the game, as C's
        // longjmp skipped `VM_Free` and left `gvm` set.
        self.call(|game, ctx| game.shutdown(ctx, restart))?;
        if !restart {
            self.game = None;
            self.state.store.clear();
        }
        Ok(())
    }

    /// One step of the game's frame.
    pub fn frame_step(&mut self, step: FrameStep) -> Result<(), Fault> {
        self.call(|game, ctx| game.frame(ctx, step))
    }

    pub fn client_connect_game(
        &mut self,
        seat: usize,
        info: ConnectInfo,
    ) -> Result<Admission, Fault> {
        let seat = self.seat(seat)?;
        self.call(|game, ctx| game.client_connect(ctx, seat, info))
    }

    pub fn client_begin_game(&mut self, seat: usize) -> Result<(), Fault> {
        let seat = self.seat(seat)?;
        self.call(|game, ctx| game.client_begin(ctx, seat))
    }

    /// `argv` is the tokenized command the game reads through
    /// `Commands`.
    pub fn client_command_game(&mut self, seat: usize, argv: &[&[u8]]) -> Result<(), Fault> {
        let seat = self.seat(seat)?;
        self.state.set_argv(argv);
        self.call(|game, ctx| game.client_command(ctx, seat))
    }

    pub fn client_think_game(&mut self, seat: usize) -> Result<(), Fault> {
        let seat = self.seat(seat)?;
        self.call(|game, ctx| game.client_think(ctx, seat))
    }

    pub fn client_disconnect_game(&mut self, seat: usize) -> Result<(), Fault> {
        let seat = self.seat(seat)?;
        self.call(|game, ctx| game.client_disconnect(ctx, seat))
    }

    pub fn console_command_game(&mut self, argv: &[&[u8]]) -> Result<bool, Fault> {
        self.state.set_argv(argv);
        self.call(|game, ctx| game.console_command(ctx))
    }

    /// A seat the domain named, as a contract seat.
    fn seat(&self, seat: usize) -> Result<Seat, Fault> {
        Seat::new(seat as i32, self.state.core.server.seats().len() as u32)
            .ok_or_else(|| Fault::Drop(alloc::format!("bad client slot: {seat}")))
    }

    /// `GAME_CLIENT_USERINFO_CHANGED`, through `client_command`
    /// with argv `userinfo <text>` (the contract's userinfo rule).
    /// The argv in place before is restored after, so the argv a
    /// later game call sees is the one C left.
    pub fn userinfo_changed_game(&mut self, seat: usize, userinfo: &[u8]) -> Result<(), Fault> {
        let saved = core::mem::take(&mut self.state.core.argv);
        let result = self.client_command_game(seat, &[b"userinfo", userinfo]);
        self.state.core.argv = saved;
        result
    }

    /// When the next master heartbeat is due
    /// (`svs.nextHeartbeatTime`, in the domain clocks).
    pub fn next_heartbeat(&self) -> i32 {
        self.state.core.server.clocks().next_heartbeat
    }

    /// The tokenized client command under consultation.
    pub fn command_argv(&self) -> &[Vec<u8>] {
        &self.state.core.argv
    }

    // Seat lifecycle orchestration (M3.2 scaffold): the domain runs
    // to each game consultation, this host makes the call naming the
    // seat by index (no reference held across it), performs effects
    // in C's order, and settles. A `Fault` from the game (G_ERROR)
    // propagates for the entry to raise after unwinding.

    /// Connects a client the lobby let in: seat choice, the
    /// only-bots eviction drop when it arises, `GAME_CLIENT_CONNECT`
    /// (first time, not a bot), and settling, including the
    /// overlong-userinfo drop-then-finish path. `now` is `svs.time`.
    pub fn connect_client(
        &mut self,
        from: Peer,
        connect: Connect,
        now: i32,
        facts: &ConnectFacts<'_>,
    ) -> Result<SeatOutcome, Fault> {
        let mut console = Vec::new();
        loop {
            match self
                .state
                .core
                .server
                .begin_connect(from, connect.clone(), now, facts)
            {
                ConnectStep::Refused { effects } => {
                    self.perform(effects, &mut console)?;
                    return Ok(SeatOutcome {
                        seat: None,
                        step: Step::Done,
                        console,
                    });
                }
                ConnectStep::FatalLocal { message } => {
                    return Ok(SeatOutcome {
                        seat: None,
                        step: Step::Request(EngineRequest::RaiseFatal(
                            String::from_utf8_lossy(&message).into_owned(),
                        )),
                        console,
                    });
                }
                ConnectStep::EvictBot { seat } => {
                    let outcome = self.drop_client(seat, b"only bots on server")?;
                    console.extend(outcome.console);
                }
                ConnectStep::AskGame { seat, reconnect } => {
                    if reconnect {
                        // `Com_Printf("%s:reconnect\n",
                        // NET_AdrToString(from))` (sv_client.c:595):
                        // the from-spelling, not the userinfo
                        // stamp that reads `localhost` locally.
                        let mut text = facts.from_text.to_vec();
                        text.extend_from_slice(b":reconnect\n");
                        console.push(Line {
                            developer: false,
                            text,
                        });
                    }
                    // `Netchan_Setup` before the game sees
                    // per-seat channel is stamped here, before
                    // any transmit or process for the seat.
                    self.state.core.engine.netchan_setup(
                        seat,
                        &from,
                        connect.qport,
                        connect.challenge,
                        connect.compat,
                    );
                    let answer = self.client_connect_game(
                        seat,
                        ConnectInfo {
                            first_time: true,
                            is_bot: false,
                        },
                    )?;
                    self.drain_trap_console(&mut console);
                    let verdict = match answer {
                        Admission::Admit => GameVerdict::Accepted,
                        Admission::Refuse(reason) => GameVerdict::Refused(reason),
                    };
                    match self
                        .state
                        .core
                        .server
                        .settle_connect(seat, verdict, now, &facts.userinfo)
                    {
                        ConnectOutcome::Refused { effects, .. }
                        | ConnectOutcome::Connected { effects, .. } => {
                            self.perform(effects, &mut console)?;
                        }
                        ConnectOutcome::DropThenFinish {
                            reason, effects, ..
                        } => {
                            self.perform(effects, &mut console)?;
                            let outcome = self.drop_client(seat, &reason)?;
                            console.extend(outcome.console);
                            let effects =
                                self.state.core.server.finish_connect_after_drop(seat, now);
                            self.perform(effects, &mut console)?;
                        }
                    }
                    return Ok(SeatOutcome {
                        seat: Some(seat),
                        step: Step::Done,
                        console,
                    });
                }
            }
        }
    }

    /// Drops a seat with `reason`: effects before the game call,
    /// `GAME_CLIENT_DISCONNECT`, then finishing effects. Dropping a
    /// zombie is a no-op outcome.
    pub fn drop_client(&mut self, seat: usize, reason: &[u8]) -> Result<SeatOutcome, Fault> {
        let mut console = Vec::new();
        match self.state.core.server.begin_drop(seat, reason) {
            DropStep::AlreadyZombie => Ok(SeatOutcome {
                seat: Some(seat),
                step: Step::Done,
                console,
            }),
            DropStep::AskGame { effects, .. } => {
                // The broadcast print precedes the game call, as in
                // C (sv_client.c:817).
                self.perform(effects, &mut console)?;
                self.client_disconnect_game(seat)?;
                self.drain_trap_console(&mut console);
                let effects = self.state.core.server.finish_drop(seat, reason);
                self.perform(effects, &mut console)?;
                Ok(SeatOutcome {
                    seat: Some(seat),
                    step: Step::Done,
                    console,
                })
            }
        }
    }

    /// Enters a primed seat into the world, resends the
    /// configstrings it is owed, then calls
    /// `GAME_CLIENT_BEGIN` (`SV_ClientEnterWorld`,
    /// sv_client.c:944). `hides_server_info` is the guest
    /// entity's `SVF_NOSERVERINFO`, read by the caller until
    /// trap dispatch owns the guest view (M3.7). The resend
    /// itself is M3.4's fill: `perform` posts
    /// `Server::owed_configstring_commands` for the
    /// `ResendConfigstrings` effect, which needs this flag
    /// threaded to it.
    pub fn enter_world(
        &mut self,
        seat: usize,
        cmd: Option<server::UserCmd>,
        hides_server_info: bool,
    ) -> Result<SeatOutcome, Fault> {
        let mut console = Vec::new();
        let effects = self.state.core.server.enter_world(seat, cmd);
        self.perform_resending(effects, &mut console, hides_server_info)?;
        // The seat entity number is written before the begin call
        // (sv_client.c:958), a between-call store write the game
        // sees at its next entry.
        self.state
            .store
            .set_entity_word(seat, |fields| fields.number, seat as i32);
        self.client_begin_game(seat)?;
        self.drain_trap_console(&mut console);
        Ok(SeatOutcome {
            seat: Some(seat),
            step: Step::Done,
            console,
        })
    }

    /// Replaces a seat's userinfo, drops it first if the read says
    /// so, and calls `GAME_CLIENT_USERINFO_CHANGED` either way, as
    /// C does (sv_client.c:1885).
    pub fn update_userinfo(
        &mut self,
        seat: usize,
        userinfo: &[u8],
        facts: &UserinfoFacts<'_>,
    ) -> Result<SeatOutcome, Fault> {
        let mut console = Vec::new();
        match self
            .state
            .core
            .server
            .update_userinfo(seat, userinfo, facts)
        {
            UserinfoOutcome::Updated { effects } => self.perform(effects, &mut console)?,
            UserinfoOutcome::Drop { reason, effects } => {
                self.perform(effects, &mut console)?;
                let outcome = self.drop_client(seat, &reason)?;
                console.extend(outcome.console);
            }
        }
        self.userinfo_changed_game(seat, userinfo)?;
        self.drain_trap_console(&mut console);
        Ok(SeatOutcome {
            seat: Some(seat),
            step: Step::Done,
            console,
        })
    }

    /// Performs domain effects in C's order. Console lines are
    /// collected for the outcome; sends and outbox posts happen as
    /// they arise. A post that overflows drops its seat, game
    /// disconnect included, so performing can consult the game
    /// and fail with its fault (M3.4 scaffold: the signature
    /// carries that now; the overflow body lands in the fill).
    /// Effects whose service lands in a later slice (download
    /// close M3.5, bot guest marks M3.7, frame acknowledgement
    /// recording M3.6, the usercmd observer M3.7) are named
    /// no-ops until then; the domain state they concern is
    /// already settled. `ClearUserinfo` is a permanent no-op:
    /// `SV_SetUserinfo` posts no configstring (sv_init.c:290),
    /// and the domain already cleared userinfo and name.
    /// `Reply` payloads are framed out-of-band
    /// (`NET_OutOfBandPrint`: four 0xff bytes, then the text,
    /// net_chan.c:467), as every OOB send in this host is.
    fn perform(&mut self, effects: Vec<SeatEffect>, console: &mut Vec<Line>) -> Result<(), Fault> {
        self.perform_resending(effects, console, false)
    }

    /// [`ServerHost::perform`], with the entering seat's
    /// `SVF_NOSERVERINFO` flag for its `ResendConfigstrings`
    /// effect (`SV_UpdateConfigstrings` reads it from the
    /// guest entity, sv_init.c:215).
    fn perform_resending(
        &mut self,
        effects: Vec<SeatEffect>,
        console: &mut Vec<Line>,
        hides_server_info: bool,
    ) -> Result<(), Fault> {
        for effect in effects {
            match effect {
                SeatEffect::Console(line) => console.push(line),
                SeatEffect::Reply { to, payload } => {
                    self.send_oob(to, &payload);
                }
                SeatEffect::Broadcast(command) => {
                    for seat in 0..self.state.core.server.seats().len() {
                        self.post(seat, &command, console)?;
                    }
                }
                SeatEffect::ToSeat { seat, command } => self.post(seat, &command, console)?,
                SeatEffect::Heartbeat => {
                    // `SV_Heartbeat_f` only arms the clock
                    // (sv_ccmds.c:2004); the frame sends it (M3.6).
                    self.state.core.server.clocks_mut().next_heartbeat = -9999999;
                }
                SeatEffect::FreeNetchanQueue { seat } => {
                    self.state.core.server.free_netchan_queue(seat);
                }
                SeatEffect::ResendConfigstrings { seat } => {
                    for command in self
                        .state
                        .core
                        .server
                        .owed_configstring_commands(seat, hides_server_info)
                    {
                        self.post(seat, &command, console)?;
                    }
                }
                SeatEffect::CloseDownload { handle, .. } => {
                    // The domain state is already settled; only
                    // the file close is the engine's (M3.5).
                    if let Some(handle) = handle {
                        self.state.core.engine.fs_close(FileHandle::new(handle));
                    }
                }
                SeatEffect::MessageAcked { seat, message, now } => {
                    self.state
                        .core
                        .server
                        .note_message_acked(seat, message, now);
                }
                SeatEffect::BotFree { seat } => {
                    // `SV_BotFreeClient`'s guest half: clear
                    // `SVF_BOT` on the seat's entity
                    // (sv_bot.c:86). Inside a trap, dispatch
                    // does the same through its guest borrow.
                    let flags = self.state.store.entity_word(seat, |fields| fields.sv_flags);
                    self.state
                        .store
                        .set_entity_word(seat, |fields| fields.sv_flags, flags & !0x8);
                }
                // `SnapshotNow` is intercepted by
                // `perform_ucmd`, the only path that produces
                // it, where the snapshot world is in hand; it
                // never reaches here. `UsercmdObserved` is
                // observed before recording at its call sites
                // (move intake, the user-command trap), where
                // the fault mutation lands; the effect only
                // names the event.
                SeatEffect::SnapshotNow { .. }
                | SeatEffect::ClearUserinfo { .. }
                | SeatEffect::UsercmdObserved { .. } => {}
            }
        }
        Ok(())
    }

    /// Posts one reliable command to a seat through the
    /// domain's sequencing (`SV_AddServerCommand`): on
    /// overflow the pending list prints into `console` and
    /// the seat drops (`Server command overflow`), game
    /// disconnect included, with the drop's console lines in
    /// order after the list.
    fn post(&mut self, seat: usize, command: &[u8], console: &mut Vec<Line>) -> Result<(), Fault> {
        match self.state.core.server.post_server_command(seat, command) {
            PostStep::Posted(_) => Ok(()),
            PostStep::Overflow {
                console: pending,
                reason,
            } => {
                console.extend(pending);
                let outcome = self.drop_client(seat, &reason)?;
                console.extend(outcome.console);
                Ok(())
            }
        }
    }

    /// One out-of-band datagram (`NET_OutOfBandPrint`,
    /// net_chan.c:467): four 0xff bytes, then the text exactly
    /// as spelled. Every OOB send goes through here, so the
    /// framing exists once.
    fn send_oob(&mut self, to: Peer, payload: &[u8]) {
        let mut framed = alloc::vec![0xff, 0xff, 0xff, 0xff];
        framed.extend_from_slice(payload);
        self.state.core.engine.send_packet(&address_of(to), &framed);
    }

    // Host entries: the shapes `binder/src/server_host.rs` will call
    // from M3.11. Bodies name their owning slices.

    /// `SV_Init` (sv_init.c:747): operator commands,
    /// cvar registration, bot cvars, `rehashbans` as a
    /// command request (`Cbuf_AddText`, sv_init.c:831).
    /// `SV_BotInitBotLib` is import-table wiring in the
    /// adapter, not a host call: botlib setup proper
    /// runs inside `GAME_INIT` through the
    /// `BOTLIB_SETUP` trap service, as C calls it.
    pub fn init(&mut self, facts: &LifecycleFacts) -> LifecycleOutcome {
        let mut console = Vec::new();
        if self.pending_sequence.is_some() {
            return Self::raise_outcome(
                Fault::Fatal(alloc::string::String::from(
                    "SV_Init: lifecycle sequence in progress",
                )),
                console,
            );
        }
        self.spawn_facts = Some(facts.clone());
        self.register_operator_commands(facts.dedicated, facts.standalone);
        // Cvar registration in C's order (sv_init.c:753-830,
        // bot cvars sv_bot.c:485-518). Flags are C's;
        // `MASTER_SERVER_NAME` is master.quake3arena.com
        // (qcommon.h), MAX_MASTER_SERVERS is 5.
        use crate::cvars::flag;
        let serverinfo = flag::SERVERINFO;
        let systeminfo = flag::SYSTEMINFO;
        let archive = flag::ARCHIVE;
        let rom = flag::ROM;
        let latch = flag::LATCH;
        let temp = flag::TEMP;
        let cheat = flag::CHEAT;
        let registrations: &[(&[u8], &[u8], u32)] = &[
            (b"dmflags", b"0", serverinfo),
            (b"fraglimit", b"20", serverinfo),
            (b"timelimit", b"0", serverinfo),
            (b"g_gametype", b"0", serverinfo | latch),
            (b"sv_keywords", b"", serverinfo),
            (b"mapname", b"nomap", serverinfo | rom),
            (b"sv_privateClients", b"0", serverinfo),
            (b"sv_hostname", b"noname", serverinfo | archive),
            (b"sv_maxclients", b"8", serverinfo | latch),
            (b"sv_minRate", b"0", archive | serverinfo),
            (b"sv_maxRate", b"0", archive | serverinfo),
            (b"sv_dlRate", b"100", archive | serverinfo),
            (b"sv_minPing", b"0", archive | serverinfo),
            (b"sv_maxPing", b"0", archive | serverinfo),
            (b"sv_floodProtect", b"1", archive | serverinfo),
            (b"sv_cheats", b"1", systeminfo | rom),
            (b"sv_serverid", b"0", systeminfo | rom),
            (b"sv_pure", b"1", systeminfo),
            (b"sv_voip", b"1", latch),
            (b"sv_voipProtocol", b"opus", systeminfo | rom),
            (b"sv_paks", b"", systeminfo | rom),
            (b"sv_pakNames", b"", systeminfo | rom),
            (b"sv_referencedPaks", b"", systeminfo | rom),
            (b"sv_referencedPakNames", b"", systeminfo | rom),
            (b"rconPassword", b"", temp),
            (b"sv_privatePassword", b"", temp),
            (b"sv_fps", b"20", temp),
            // common.c Com_Init: com_timescale default 1.
            // Without it the frame pace reads 0 and floors
            // every tick to 1 ms.
            (b"timescale", b"1", cheat | systeminfo),
            (b"sv_timeout", b"200", temp),
            (b"sv_zombietime", b"2", temp),
            (b"nextmap", b"", temp),
            (b"sv_allowDownload", b"0", serverinfo),
            (b"sv_dlURL", b"", serverinfo | archive),
            (b"sv_master1", b"master.quake3arena.com", 0),
            (b"sv_master2", b"directory.ioquake3.org", 0),
            (b"sv_master3", b"", archive),
            (b"sv_master4", b"", archive),
            (b"sv_master5", b"", archive),
            (b"sv_reconnectlimit", b"3", 0),
            (b"sv_showloss", b"0", 0),
            (b"sv_padPackets", b"0", 0),
            (b"sv_killserver", b"0", 0),
            (b"sv_mapChecksum", b"", rom),
            (b"sv_lanForceRate", b"1", archive),
            (b"sv_strictAuth", b"1", archive),
            (b"sv_banFile", b"serverbans.dat", archive),
            // Bot cvars (SV_BotInitCvars).
            (b"bot_enable", b"1", 0),
            (b"bot_developer", b"0", cheat),
            (b"bot_debug", b"0", cheat),
            (b"bot_maxdebugpolys", b"2", 0),
            (b"bot_groundonly", b"1", 0),
            (b"bot_reachability", b"0", 0),
            (b"bot_visualizejumppads", b"0", cheat),
            (b"bot_forceclustering", b"0", 0),
            (b"bot_forcereachability", b"0", 0),
            (b"bot_forcewrite", b"0", 0),
            (b"bot_aasoptimize", b"0", 0),
            (b"bot_saveroutingcache", b"0", 0),
            (b"bot_thinktime", b"100", cheat),
            (b"bot_reloadcharacters", b"0", 0),
            (b"bot_testichat", b"0", 0),
            (b"bot_testrchat", b"0", 0),
            (b"bot_testsolid", b"0", cheat),
            (b"bot_testclusters", b"0", cheat),
            (b"bot_fastchat", b"0", 0),
            (b"bot_nochat", b"0", 0),
            (b"bot_pause", b"0", cheat),
            (b"bot_report", b"0", cheat),
            (b"bot_grapple", b"0", 0),
            (b"bot_rocketjump", b"1", 0),
            (b"bot_challenge", b"0", 0),
            (b"bot_minplayers", b"0", 0),
            (b"bot_interbreedchar", b"", cheat),
            (b"bot_interbreedbots", b"10", cheat),
            (b"bot_interbreedcycle", b"20", cheat),
            (b"bot_interbreedwrite", b"", cheat),
        ];
        for (name, value, flags) in registrations {
            if let Err(fault) = self.state.core.console.cvars.get(
                name,
                value,
                *flags,
                &mut self.state.core.console.out,
            ) {
                self.drain_console_out(&mut console);
                return Self::raise_outcome(fault, console);
            }
        }
        self.drain_console_out(&mut console);
        self.populate_trap_facts(facts);
        LifecycleOutcome {
            step: Step::Request(EngineRequest::RunCommand {
                redirect: Redirect::None,
                command: b"rehashbans\n".to_vec(),
            }),
            console,
        }
    }

    /// `SV_SpawnServer` (sv_init.c:517): the stage
    /// sequence in lifecycle.rs, stopping at request
    /// unwinding from an `EngineRequest::Spawn`.
    /// M3.10 scaffold signature; fill implements.
    pub fn spawn(
        &mut self,
        map: &[u8],
        order: MapOrder,
        kind: SpawnKind,
        facts: &LifecycleFacts,
    ) -> LifecycleOutcome {
        let mut console = Vec::new();
        if self.pending_sequence.is_some() {
            return Self::raise_outcome(
                Fault::Fatal(alloc::string::String::from(
                    "SV_SpawnServer: lifecycle sequence in progress",
                )),
                console,
            );
        }
        self.spawn_facts = Some(facts.clone());
        self.pending_commands.clear();
        // The map order's writes before the spawn
        // (SV_Map_f, sv_ccmds.c:321-332): gametype, and
        // single-player warmup off with eight latched
        // seats. A respawn writes none of them.
        if kind == SpawnKind::Ordered {
            if let Some(gametype) = order.gametype {
                self.cvar_set(
                    b"g_gametype",
                    &alloc::format!("{gametype}").into_bytes(),
                    &mut console,
                );
            }
            if order.single_player {
                self.cvar_set(b"g_doWarmup", b"0", &mut console);
                self.cvar_set(b"sv_maxclients", b"8", &mut console);
            }
        }
        self.pending_sequence = Some(PendingSequence::Spawn {
            map: map.to_vec(),
            order,
            kind,
            stage: SpawnStage::ShutdownOldGame,
            checksum: None,
        });
        // ShutdownOldGame, then the banner, then stop at
        // CL_MapLoading (sv_init.c:525-532).
        if let Err(fault) = self.shutdown_game_progs_inner(&mut console) {
            self.pending_sequence = None;
            return Self::raise_outcome(fault, console);
        }
        Self::lc_line(
            &mut console,
            b"------ Server Initialization ------\n".to_vec(),
        );
        let mut banner = b"Server: ".to_vec();
        banner.extend_from_slice(map);
        banner.push(b'\n');
        Self::lc_line(&mut console, banner);
        self.set_spawn_stage(SpawnStage::ClientMapLoading);
        LifecycleOutcome {
            step: Step::Request(EngineRequest::ClientMapLoading),
            console,
        }
    }

    /// In-place `map_restart` (sv_ccmds.c:436): no
    /// after unwinding from `EngineRequest::MapRestart`.
    /// M3.10 scaffold signature; fill implements.
    pub fn map_restart(&mut self, delay: i32, facts: &LifecycleFacts) -> LifecycleOutcome {
        let mut console = Vec::new();
        if self.pending_sequence.is_some() {
            return Self::raise_outcome(
                Fault::Fatal(alloc::string::String::from(
                    "SV_MapRestart_f: lifecycle sequence in progress",
                )),
                console,
            );
        }
        if !self.running && !facts.running {
            Self::lc_line(&mut console, b"Server is not running.\n".to_vec());
            return LifecycleOutcome {
                step: Step::Done,
                console,
            };
        }
        self.spawn_facts = Some(facts.clone());
        self.pending_commands.clear();
        // Retag (sv_ccmds.c:449-462).
        self.snap_flag ^= 4;
        self.server_id = facts.frame_time;
        self.cvar_set(
            b"sv_serverid",
            &alloc::format!("{}", facts.frame_time).into_bytes(),
            &mut console,
        );
        let restart_at = self.state.core.server.clocks().restart_at;
        for slot in self.state.core.server.seats_mut() {
            if slot.state == SeatState::Primed {
                slot.timing.old_server_time = restart_at;
            }
        }
        // RestartGame (sv_ccmds.c:468-471): SS_LOADING,
        // restarting, shutdown(restart), module restart
        // in place, init(restart). No requests.
        self.loading = true;
        self.restarting = true;
        self.populate_trap_facts(facts);
        let restarted = (|| -> Result<(), Fault> {
            if self.game.is_some() {
                self.shutdown_game(true)?;
                self.drain_trap_lines(&mut console);
                // The game restarts in place (`VM_Restart`), its
                // parse point and located arrays reset with it.
                self.spawn_game(InitInfo {
                    level_time: self.state.core.server.clocks().map_time,
                    random_seed: facts.milliseconds,
                    restart: true,
                })?;
                self.drain_trap_lines(&mut console);
            }
            // Settle: three frames, no bot frame
            // (sv_ccmds.c:474-479), then SS_GAME.
            self.settle_frames(&mut console, false, 3)?;
            Ok(())
        })();
        self.loading = false;
        self.restarting = false;
        if let Err(fault) = restarted {
            return Self::raise_outcome(fault, console);
        }
        self.populate_trap_facts(facts);
        // ReconnectSeats, then one last frame
        // (sv_ccmds.c:485-524).
        if let Err(fault) = self.reconnect_seats(&mut console, false, Some(delay)) {
            return Self::raise_outcome(fault, console);
        }
        if let Err(fault) = self.settle_frames(&mut console, false, 1) {
            return Self::raise_outcome(fault, console);
        }
        self.finish_outcome(console)
    }

    /// `SV_Shutdown(finalmsg)` (sv_init.c:863): the
    /// this after unwinding from
    /// `EngineRequest::Shutdown`. M3.10 scaffold
    /// signature; fill implements.
    pub fn shutdown(&mut self, final_message: &[u8], facts: &LifecycleFacts) -> LifecycleOutcome {
        let mut console = Vec::new();
        if self.pending_sequence.is_some() {
            return Self::raise_outcome(
                Fault::Fatal(alloc::string::String::from(
                    "SV_Shutdown: lifecycle sequence in progress",
                )),
                console,
            );
        }
        // Not running: return at once (sv_init.c:864).
        if !self.running && !facts.running {
            return LifecycleOutcome {
                step: Step::Done,
                console,
            };
        }
        self.spawn_facts = Some(facts.clone());
        self.pending_commands.clear();
        let mut banner = b"----- Server Shutdown (".to_vec();
        banner.extend_from_slice(final_message);
        banner.extend_from_slice(b") -----\n");
        Self::lc_line(&mut console, banner);
        self.pending_sequence = Some(PendingSequence::Shutdown {
            final_message: final_message.to_vec(),
            stage: ShutdownStage::FinalMessage,
        });
        LifecycleOutcome {
            step: Step::Request(EngineRequest::LeaveMulticast),
            console,
        }
    }

    /// `SV_Frame` (M3.6 frame body, M3.10 sequencing):
    /// begin, ping calculation, the bot frame at its named
    /// point, one `GAME_RUN_FRAME` per tick at the tick's
    /// map time (index-based, no reference held across the
    /// call), then finish: timeout drops performed as full
    /// drops, snapshot sends composed in the domain and
    /// transmitted through the M3.4 wrapper, the heartbeat
    /// sent out-of-band to the resolved masters. A snapshot
    /// fault or game fault comes back as the raise C made.
    pub fn frame(
        &mut self,
        msec: i32,
        facts: &FrameFacts<'_>,
        mut world: Option<&mut SnapshotWorld<'_>>,
    ) -> Result<FrameOutcome, Fault> {
        let mut console = Vec::new();
        // Cvar corrections are `Cvar_Set` writes in C
        // (sv_main.c:1339-1441), forced past cheat protection;
        // routing them through a `set` command request was
        // refused for `timescale` every frame (M3.11 live
        // defect). They settle in the shared console here, in
        // `map_restart` still rides back as a command request.
        let mut commands: Vec<u8> = Vec::new();
        let plan = self.state.core.server.begin_frame(msec, facts);
        // A listen server's bot frame runs before the hold
        // check and the configstring settle (sv_main.c:1448),
        // so it goes before the first tell effect; a
        // dedicated server's runs after ping calculation.
        let mut listen_bot_at = if facts.dedicated {
            None
        } else {
            plan.bot_frame_at
        };
        for effect in plan.effects {
            match effect {
                FrameEffect::Seat(effect) => self.perform(alloc::vec![effect], &mut console)?,
                FrameEffect::SetPaused(paused) => {
                    self.set_cvar_forced(
                        b"sv_paused",
                        if paused { b"1" } else { b"0" },
                        &mut console,
                    );
                }
                FrameEffect::CorrectFps => {
                    self.set_cvar_forced(b"sv_fps", b"10", &mut console);
                }
                FrameEffect::CorrectTimescale(value) => {
                    let text = alloc::format!("{value:.6}");
                    self.set_cvar_forced(b"timescale", text.as_bytes(), &mut console);
                }
                FrameEffect::TellConfigstring { entry, seats } => {
                    if let Some(at) = listen_bot_at.take() {
                        self.frame_step(FrameStep::Begin { time: at })?;
                        self.drain_trap_console(&mut console);
                    }
                    let lines: Vec<Vec<u8>> = self
                        .state
                        .core
                        .server
                        .bulletin()
                        .notices(entry)
                        .map(|notices| notices.map(|notice| notice.line()).collect())
                        .unwrap_or_default();
                    for seat in seats {
                        for line in &lines {
                            self.post(seat, line, &mut console)?;
                        }
                    }
                }
            }
        }
        if let Some(at) = listen_bot_at.take() {
            self.frame_step(FrameStep::Begin { time: at })?;
            self.drain_trap_console(&mut console);
        }
        let request = |commands: Vec<u8>| {
            if commands.is_empty() {
                Step::Done
            } else {
                Step::Request(EngineRequest::RunCommand {
                    redirect: Redirect::None,
                    command: commands,
                })
            }
        };
        match plan.action {
            FrameAction::Run => {}
            FrameAction::Hold(server::Hold::Restart) => {
                commands.extend_from_slice(b"map_restart 0\n");
                return Ok(FrameOutcome {
                    step: request(commands),
                    console,
                    ticks: 0,
                });
            }
            // Killserver and the wrap holds are shutdown-plus-
            // map sequences M3.10 owns (the map name is not in
            // the facts); the frame names them and runs no
            // tick, as the scaffold decided.
            // M3.10 scaffold: killserver is the shutdown
            // sequence plus clearing the cvar, in C's
            // re-enters through `shutdown` after unwind.
            FrameAction::KillServer => {
                self.set_cvar_forced(b"sv_killserver", b"0", &mut console);
                return Ok(FrameOutcome {
                    step: Step::Request(EngineRequest::Shutdown(b"Server was killed".to_vec())),
                    console,
                    ticks: 0,
                });
            }
            FrameAction::NotRunning | FrameAction::Paused | FrameAction::Hold(_) => {
                return Ok(FrameOutcome {
                    step: request(commands),
                    console,
                    ticks: 0,
                });
            }
        }
        match world.as_deref_mut() {
            Some(world) => self.state.core.server.calc_pings(world),
            None => self.calc_pings_internal(),
        }
        if facts.dedicated
            && let Some(at) = plan.bot_frame_at
        {
            self.frame_step(FrameStep::Begin { time: at })?;
            self.drain_trap_console(&mut console);
        }
        // `SV_Frame`'s ticks, which the harness observer follows
        // (sv_main.c:1526); spawn's settle ticks are not.
        self.state.core.frame_ticks = true;
        for _ in 0..plan.ticks {
            let time = self.state.core.server.tick_clocks(plan.tick_ms);
            let ran = self.frame_step(FrameStep::Tick { time });
            if let Err(fault) = ran {
                self.state.core.frame_ticks = false;
                return Err(fault);
            }
            self.drain_trap_console(&mut console);
        }
        self.state.core.frame_ticks = false;
        let finish = self.state.core.server.finish_frame(facts);
        self.perform(finish.timeouts.effects, &mut console)?;
        for seat in &finish.timeouts.dropped {
            let outcome = self.drop_client(*seat, b"timed out")?;
            console.extend(outcome.console);
            // Free at once, no zombie wait (sv_main.c:1336).
            self.state.core.server.release_zombie(*seat);
        }
        if finish.sends.correct_max_rate {
            self.set_cvar_forced(b"sv_MaxRate", b"1000", &mut console);
        }
        if finish.sends.correct_min_rate {
            self.set_cvar_forced(b"sv_minRate", b"1000", &mut console);
        }
        for turn in &finish.sends.turns {
            if !turn.send
                || finish.timeouts.dropped.contains(&turn.seat)
                || self.state.core.server.seats()[turn.seat].state == SeatState::Free
            {
                continue;
            }
            let outcome = match world.as_deref_mut() {
                Some(world) => self.send_client_snapshot(turn.seat, world, &facts.snapshot)?,
                None => self.send_client_snapshot_internal(turn.seat, &facts.snapshot)?,
            };
            console.extend(outcome.console);
            if outcome.step != Step::Done {
                // The raise C made inside the transmit; the
                // snapshot clock stamp after it is not reached.
                return Ok(FrameOutcome {
                    step: outcome.step,
                    console,
                    ticks: plan.ticks,
                });
            }
            let now = self.state.core.server.clocks().server_time;
            self.state.core.server.seats_mut()[turn.seat]
                .timing
                .last_snapshot_at = now;
        }
        if finish.heartbeat_due {
            // `NET_OutOfBandPrint` heartbeat to each resolved
            // master (sv_main.c:368), with C's "Sending
            // heartbeat to %s" line naming the master cvar
            // string once per master (sv_main.c:359): a
            // master resolving to both families is named
            // once and sent to twice (punch 3).
            let mut payload = alloc::vec![];
            payload.extend_from_slice(b"heartbeat ");
            payload.extend_from_slice(facts.heartbeat.message);
            payload.push(b'\n');
            let mut named: Option<&[u8]> = None;
            for (index, master) in facts.heartbeat.masters.iter().enumerate() {
                let name = facts
                    .heartbeat
                    .master_names
                    .get(index)
                    .copied()
                    .unwrap_or(b"");
                if named != Some(name) {
                    let mut line = alloc::vec![];
                    line.extend_from_slice(b"Sending heartbeat to ");
                    line.extend_from_slice(name);
                    line.push(b'\n');
                    console.push(Line {
                        developer: false,
                        text: line,
                    });
                    named = Some(name);
                }
                self.send_oob(*master, &payload);
            }
        }
        for text in core::mem::take(&mut self.state.core.commands) {
            commands.extend_from_slice(&text);
            if text.last() != Some(&10) {
                commands.push(10);
            }
        }
        Ok(FrameOutcome {
            step: request(commands),
            console,
            ticks: plan.ticks,
        })
    }

    /// `SV_FrameMsec` (M3.6): milliseconds until the next
    /// frame is due, from the setting's float value and the
    /// banked residual.
    pub fn frame_msec(&self, fps_value: Option<f32>) -> i32 {
        self.state.core.server.frame_msec(fps_value)
    }

    /// Sends one seat its snapshot now
    /// (`SV_SendClientSnapshot`): compose in the domain,
    /// record the frame, transmit through the wrapper. A
    /// bot seat builds and sends nothing. This performs the
    /// `SnapshotNow` effect and each seat of the send round.
    pub fn send_client_snapshot(
        &mut self,
        seat: usize,
        world: &mut SnapshotWorld<'_>,
        facts: &SnapshotFacts<'_>,
    ) -> Result<SeatOutcome, Fault> {
        let composed = self
            .state
            .core
            .server
            .compose_snapshot(seat, world, facts)
            .map_err(snapshot_fault)?;
        self.perform_composed(seat, composed)
    }

    /// `SV_SendClientSnapshot` over the host's own world
    /// (M3.11): the guest slice and collision space are
    /// host fields, lent to the domain compose through
    /// split borrows and dropped before effects perform,
    /// so no reference crosses a game call. Without a
    /// located game and a loaded map there is nothing to
    /// compose from; the send is a no-op, as the
    /// final-message path already settles it.
    pub fn send_client_snapshot_internal(
        &mut self,
        seat: usize,
        facts: &SnapshotFacts<'_>,
    ) -> Result<SeatOutcome, Fault> {
        let state = &mut self.state;
        let composed = {
            let Some(space) = state.core.space.as_ref() else {
                return Ok(SeatOutcome {
                    seat: Some(seat),
                    step: Step::Done,
                    console: Vec::new(),
                });
            };
            let Some(mut world) = state.store.world(space) else {
                return Ok(SeatOutcome {
                    seat: Some(seat),
                    step: Step::Done,
                    console: Vec::new(),
                });
            };
            state
                .core
                .server
                .compose_snapshot(seat, &mut world, facts)
                .map_err(snapshot_fault)?
        };
        self.perform_composed(seat, composed)
    }

    /// `SV_CalcPings` over the host's own world; without
    /// one the guest ping writes have nowhere to land and
    /// the calculation is skipped (the frame only reaches
    /// here running, which in the product means located).
    fn calc_pings_internal(&mut self) {
        let state = &mut self.state;
        let Some(space) = state.core.space.as_ref() else {
            return;
        };
        let Some(mut world) = state.store.world(space) else {
            return;
        };
        state.core.server.calc_pings(&mut world);
    }

    fn perform_composed(
        &mut self,
        seat: usize,
        composed: server::ComposedSnapshot,
    ) -> Result<SeatOutcome, Fault> {
        let mut console = Vec::new();
        self.perform(composed.effects, &mut console)?;
        if composed.build_only {
            // A bot builds and sends nothing; stamping its
            // snapshot clock is the send round's, as C stamps
            // after `SV_SendClientSnapshot` returns
            // (sv_snapshot.c:953), so the `SnapshotNow` path
            // leaves the cleared clock cleared.
            return Ok(SeatOutcome {
                seat: Some(seat),
                step: Step::Done,
                console,
            });
        }
        let step = self.transmit_message(seat, composed.message)?;
        Ok(SeatOutcome {
            seat: Some(seat),
            step,
            console,
        })
    }

    /// `SV_PacketEvent` (sv_main.c:1063 product arm): the lobby
    /// answers the datagram, console lines first, then the act
    /// is performed in C's order. A reply goes out framed
    /// out-of-band; a connect goes through `connect_client`;
    /// rcon comes back as `RunCommand` under a packet redirect;
    /// an authorize ask goes through `ask_authority`; game
    /// traffic takes the translated port, runs
    /// `Engine::netchan_process`, and, unless the seat is a
    /// zombie (which processes only, so its final reliable
    /// message can retransmit), stamps the last packet time
    /// and executes the message. (M3.4 scaffold amendment: the
    /// M3.1 shape took an address and returned a bare `Step`;
    /// the lobby needs the peer, the facts, and the draw, and
    /// the caller needs the console lines.)
    pub fn packet_event(
        &mut self,
        from: Peer,
        packet: &[u8],
        facts: &PacketFacts<'_>,
        world: Option<&mut SnapshotWorld<'_>>,
        draw: &mut impl FnMut() -> i32,
    ) -> Result<PacketOutcome, Fault> {
        // The seat views the lobby judges against, built per
        // datagram as C fills them (`SV_LobbyFacts`,
        // sv_main.c:966): occupancy and peer for routing, the
        // sitter for the browser answers.
        // Names are cloned out first: the sitter views borrow
        // them while the lobby mutates inside the server.
        let names: Vec<Vec<u8>> = self
            .state
            .core
            .server
            .seats()
            .iter()
            .map(|slot| slot.name.clone())
            .collect();
        let seats: Vec<LobbySeat<'_>> = self
            .state
            .core
            .server
            .seats()
            .iter()
            .enumerate()
            .map(|(index, slot)| LobbySeat {
                in_use: slot.state != SeatState::Free,
                peer: match slot.occupant {
                    SeatOccupant::Client(peer) => peer,
                    // `NA_BOT` (1 in the engine's numbering):
                    // never matches a socket sender, which is
                    // what routing needs of it.
                    SeatOccupant::Bot => Peer {
                        kind: 1,
                        ..Peer::default()
                    },
                    SeatOccupant::Nobody => Peer::default(),
                },
                qport: slot.qport,
                last_connect_time: slot.timing.connected_at,
                sitter: Sitter {
                    present: slot.state >= SeatState::Connected,
                    bot: slot.is_bot(),
                    score: if slot.state >= SeatState::Connected {
                        facts.scores.get(index).copied().unwrap_or(0)
                    } else {
                        0
                    },
                    ping: slot.timing.ping,
                    name: &names[index],
                },
            })
            .collect();
        let lobby_facts = LobbyFacts {
            seats: &seats,
            browser: facts.browser,
            serverinfo: facts.serverinfo,
            single_player: facts.single_player,
            rcon_password: facts.rcon_password,
            min_ping: facts.min_ping,
            max_ping: facts.max_ping,
            reconnect_limit: facts.reconnect_limit,
            protocol: facts.protocol,
            legacy_protocol: facts.legacy_protocol,
            from_text: facts.from_text,
            from_lan: facts.from_lan,
            authorize: facts.authorize,
        };
        let answer = self.state.core.server.lobby_mut().packet(
            facts.clock,
            &from,
            packet,
            &lobby_facts,
            draw,
        );
        // The console lines first, in order, then the act
        // (sv_main.c:1096).
        let mut console = answer.console;
        let step = match answer.act {
            Act::Drop => Step::Done,
            Act::Reply { to, oob } => {
                for payload in &oob {
                    self.send_oob(to, payload);
                }
                Step::Done
            }
            Act::Connect(connect) => {
                let outcome =
                    self.connect_client(from, connect, facts.clock.server_time, facts.connect)?;
                console.extend(outcome.console);
                outcome.step
            }
            Act::Rcon { command } => Step::Request(EngineRequest::RunCommand {
                redirect: Redirect::Packet(address_of(from)),
                command,
            }),
            Act::Authorize(pending) => {
                let outcome = self.ask_authority(from, pending, facts)?;
                console.extend(outcome.console);
                outcome.step
            }
            Act::Game { seat, new_port } => {
                if let Some(port) = new_port
                    && let SeatOccupant::Client(peer) =
                        &mut self.state.core.server.seats_mut()[seat].occupant
                {
                    peer.port = port;
                }
                let mut message = Vec::new();
                if self
                    .state
                    .core
                    .engine
                    .netchan_process(seat, packet, &mut message)
                {
                    // The legacy decode half of
                    // `SV_Netchan_Process` (sv_net_chan.c:270),
                    // after the channel accepted the packet.
                    self.state
                        .core
                        .server
                        .decode_client_packet(seat, &mut message);
                    // A zombie processes only, so its final
                    // reliable message can retransmit
                    // (sv_main.c:1118).
                    if self.state.core.server.seats()[seat].state != SeatState::Zombie {
                        self.state.core.server.seats_mut()[seat]
                            .timing
                            .last_packet_at = facts.clock.server_time;
                        let outcome = self.execute_client_message(
                            seat,
                            &message,
                            facts.intake,
                            facts.connect,
                            &mut SnapshotContext {
                                facts: facts.snapshot,
                                world,
                            },
                        )?;
                        console.extend(outcome.console);
                        outcome.step
                    } else {
                        Step::Done
                    }
                } else {
                    Step::Done
                }
            }
        };
        Ok(PacketOutcome { step, console })
    }

    /// Executes one decoded client message for a seat
    /// (`SV_ExecuteClientMessage`): the domain judges the head
    /// and each item, this host consults the game between
    /// items (userinfo changed, client command, enter world,
    /// think), drops where the domain says drop, and resends
    /// the gamestate where it says resend, all in packet
    /// order.
    pub fn execute_client_message(
        &mut self,
        seat: usize,
        message: &[u8],
        facts: &IntakeFacts,
        connect: &ConnectFacts<'_>,
        snapshot: &mut SnapshotContext<'_, '_, '_>,
    ) -> Result<SeatOutcome, Fault> {
        let mut console = Vec::new();
        let mut cursor = match self
            .state
            .core
            .server
            .begin_client_message(seat, message, facts)
        {
            MessageStep::Ignored { effects } => {
                self.perform(effects, &mut console)?;
                return Ok(SeatOutcome {
                    seat: Some(seat),
                    step: Step::Done,
                    console,
                });
            }
            MessageStep::Drop { reason, effects } => {
                self.perform(effects, &mut console)?;
                let outcome = self.drop_client(seat, &reason)?;
                console.extend(outcome.console);
                return Ok(SeatOutcome {
                    seat: Some(seat),
                    step: outcome.step,
                    console,
                });
            }
            MessageStep::ResendGamestate { effects } => {
                self.perform(effects, &mut console)?;
                let outcome = self.send_client_gamestate(seat, facts.checksum_feed)?;
                console.extend(outcome.console);
                return Ok(SeatOutcome {
                    seat: Some(seat),
                    step: outcome.step,
                    console,
                });
            }
            MessageStep::Read { cursor, effects } => {
                self.perform(effects, &mut console)?;
                cursor
            }
        };
        loop {
            match self
                .state
                .core
                .server
                .next_client_item(seat, message, &mut cursor, facts)
            {
                ItemStep::End { effects } | ItemStep::BadByte { effects } => {
                    self.perform(effects, &mut console)?;
                    break;
                }
                ItemStep::Drop { reason, effects } => {
                    self.perform(effects, &mut console)?;
                    let outcome = self.drop_client(seat, &reason)?;
                    console.extend(outcome.console);
                    return Ok(SeatOutcome {
                        seat: Some(seat),
                        step: outcome.step,
                        console,
                    });
                }
                ItemStep::Command(item) => {
                    // `clientCommand: %s : %i : %s`
                    // (sv_client.c:2056), printed for every
                    // command that runs or drops the seat; the
                    // domain carries it in the drop effects,
                    // and the running command's line is spelled
                    // here from the item it judged.
                    let name = self.state.core.server.seats()[seat].name.clone();
                    let mut text = alloc::vec![];
                    text.extend_from_slice(b"clientCommand: ");
                    text.extend_from_slice(&name);
                    text.extend_from_slice(b" : ");
                    text.extend_from_slice(alloc::format!("{}", item.sequence).as_bytes());
                    text.extend_from_slice(b" : ");
                    text.extend_from_slice(&item.text);
                    text.push(b'\n');
                    console.push(Line {
                        developer: true,
                        text,
                    });
                    let outcome = self.execute_client_command(
                        seat,
                        &item.text,
                        item.heeded,
                        facts,
                        connect,
                        snapshot,
                    )?;
                    console.extend(outcome.console);
                    // Recorded after execution, zombie or not,
                    // as C records it (sv_client.c:2066): a
                    // gamestate the handler sent still
                    // acknowledges the previous command.
                    self.state
                        .core
                        .server
                        .finish_client_command(seat, item.sequence, &item.text);
                    if self.state.core.server.seats()[seat].state == SeatState::Zombie {
                        return Ok(SeatOutcome {
                            seat: Some(seat),
                            step: outcome.step,
                            console,
                        });
                    }
                }
                ItemStep::Moves(step) => {
                    let step = self.perform_moves(seat, step, facts, &mut console)?;
                    return Ok(SeatOutcome {
                        seat: Some(seat),
                        step,
                        console,
                    });
                }
            }
        }
        Ok(SeatOutcome {
            seat: Some(seat),
            step: Step::Done,
            console,
        })
    }

    /// Performs one judged move batch in C's order
    /// (`SV_UserMove` after the gate): effects, entering the
    /// world before the drop or the thinks, each think
    /// recorded then consulted while the seat stays active
    /// (`SV_ClientThink`, sv_client.c:2084).
    fn perform_moves(
        &mut self,
        seat: usize,
        step: MoveStep,
        facts: &IntakeFacts,
        console: &mut Vec<Line>,
    ) -> Result<Step, Fault> {
        match step {
            MoveStep::ResendGamestate { effects } => {
                self.perform(effects, console)?;
                let outcome = self.send_client_gamestate(seat, facts.checksum_feed)?;
                console.extend(outcome.console);
                Ok(outcome.step)
            }
            MoveStep::Ignore { effects } | MoveStep::Idle { effects } => {
                self.perform(effects, console)?;
                Ok(Step::Done)
            }
            MoveStep::Drop {
                enter,
                reason,
                effects,
            } => {
                self.perform(effects, console)?;
                if let Some(cmd) = enter {
                    let hides = self.seat_hides_server_info(seat);
                    let outcome = self.enter_world(seat, Some(cmd), hides)?;
                    console.extend(outcome.console);
                }
                let outcome = self.drop_client(seat, &reason)?;
                console.extend(outcome.console);
                Ok(outcome.step)
            }
            MoveStep::Run {
                enter,
                think,
                effects,
            } => {
                self.perform(effects, console)?;
                if let Some(cmd) = enter {
                    let hides = self.seat_hides_server_info(seat);
                    let outcome = self.enter_world(seat, Some(cmd), hides)?;
                    console.extend(outcome.console);
                }
                for mut cmd in think {
                    // `Harness_MatchUsercmd` before recording
                    // (sv_client.c:2085): its fault mutation
                    // is what the seat records and thinks with.
                    let loopback = matches!(
                        self.state.core.server.seats()[seat].occupant,
                        server::SeatOccupant::Client(peer)
                            if peer.kind == server::peer_kind::LOOPBACK
                    );
                    self.state
                        .core
                        .engine
                        .harness_usercmd(seat, loopback, &mut cmd);
                    let effects = self.state.core.server.note_think(seat, cmd);
                    self.perform(effects, console)?;
                    if self.state.core.server.seats()[seat].state == SeatState::Active {
                        self.client_think_game(seat)?;
                        self.drain_trap_console(console);
                    }
                }
                Ok(Step::Done)
            }
        }
    }

    /// Executes one reliable client command
    /// (`SV_ExecuteClientCommand`, sv_client.c:1958), also the
    /// bot code's entry (sv_bot.c:426, M3.7): tokenize, run
    /// the engine's own commands (`userinfo` and `disconnect`
    /// here, the rest of the `ucmds` table through
    /// `execute_ucmd`, M3.5), and pass
    /// an unknown command to the game when `heeded`, the game
    /// is running, and the seat is primed or active; an
    /// unheeded unknown is ignored with its developer line.
    pub fn execute_client_command(
        &mut self,
        seat: usize,
        text: &[u8],
        heeded: bool,
        facts: &IntakeFacts,
        connect: &ConnectFacts<'_>,
        snapshot: &mut SnapshotContext<'_, '_, '_>,
    ) -> Result<SeatOutcome, Fault> {
        // `Cmd_TokenizeString` (sv_client.c:1963): the argv
        // the game reads through its traps from M3.7.
        let mut words = Tokens::default();
        words.split(text, false);
        let name = words.arg(0).to_vec();
        // The engine's own commands run heeded or not
        // (sv_client.c:1965).
        match name.as_slice() {
            b"userinfo" => {
                let userinfo = words.arg(1).to_vec();
                return self.update_userinfo(seat, &userinfo, &connect.userinfo);
            }
            b"disconnect" => return self.drop_client(seat, b"disconnected"),
            b"cp" | b"vdr" | b"download" | b"nextdl" | b"stopdl" | b"donedl" | b"voip" => {
                let argv: Vec<Vec<u8>> =
                    (0..words.count()).map(|n| words.arg(n).to_vec()).collect();
                return self.execute_ucmd(seat, &argv, facts, snapshot);
            }
            _ => {}
        }
        // Unknown: to the game when heeded, the game is
        // running, and the seat is primed or active, with the
        // argv sanitized first (sv_client.c:1974); unheeded,
        // ignored with its developer line. A heeded unknown
        // that reaches no game is silent, as C is.
        let mut console = Vec::new();
        if heeded {
            let state = self.state.core.server.seats()[seat].state;
            if facts.game_running && matches!(state, SeatState::Primed | SeatState::Active) {
                words.sanitize();
                let argv: Vec<&[u8]> = (0..words.count()).map(|n| words.arg(n)).collect();
                self.client_command_game(seat, &argv)?;
                self.drain_trap_console(&mut console);
            }
        } else {
            let seat_name = self.state.core.server.seats()[seat].name.clone();
            let mut line = alloc::vec![];
            line.extend_from_slice(b"client text ignored for ");
            line.extend_from_slice(&seat_name);
            line.extend_from_slice(b": ");
            line.extend_from_slice(&name);
            line.push(b'\n');
            console.push(Line {
                developer: true,
                text: line,
            });
        }
        Ok(SeatOutcome {
            seat: Some(seat),
            step: Step::Done,
            console,
        })
    }

    /// The engine client commands beyond `userinfo` and
    /// `disconnect`: the rest of the `ucmds` table
    /// (sv_client.c:1934). `argv` is the tokenized command,
    /// name first. Dispatch, decided by the M3.5 scaffold:
    /// `cp` builds the purity expectation from `facts` and
    /// the engine's checksums service and calls
    /// `Server::verify_paks`, returning early with no lines
    /// when not pure, as C does (sv_client.c:1685); `vdr`
    /// calls `reset_purity`; `download`, `nextdl`, `stopdl`,
    /// and `donedl` call the domain download commands (the
    /// `nextdl` block number is `atoi` of its argument, the
    /// `download` name its first argument or empty); `voip`
    /// calls `voice_command` — the web build defines
    /// `USE_VOIP`, so it is live, not reported-only. Effects
    /// perform in order; a `UcmdStep::Drop` is a full
    /// `drop_client`, a `ResendGamestate` is
    /// `send_client_gamestate` at `facts.checksum_feed`.
    /// No other name reaches here: the table in
    /// `execute_client_command` is the only caller.
    pub fn execute_ucmd(
        &mut self,
        seat: usize,
        argv: &[Vec<u8>],
        facts: &IntakeFacts,
        snapshot: &mut SnapshotContext<'_, '_, '_>,
    ) -> Result<SeatOutcome, Fault> {
        let step = match argv.first().map(Vec::as_slice) {
            Some(b"cp") => {
                // Not pure: silent, as C returns before any
                // pk3 lookup (sv_client.c:1685).
                if !facts.pure {
                    return Ok(SeatOutcome {
                        seat: Some(seat),
                        step: Step::Done,
                        console: Vec::new(),
                    });
                }
                let checksums = self.state.core.engine.fs_checksums();
                let expected = server::Expectation {
                    game: facts.purity_game,
                    loaded: if checksums.loaded_pure.is_empty() {
                        &checksums.loaded
                    } else {
                        &checksums.loaded_pure
                    },
                    feed: facts.checksum_feed,
                    feed_server_id: facts.feed_server_id,
                };
                let words: Vec<&[u8]> = argv[1..].iter().map(Vec::as_slice).collect();
                self.state.core.server.verify_paks(seat, &words, &expected)
            }
            Some(b"vdr") => self.state.core.server.reset_purity(seat),
            Some(b"download") => {
                let name = argv.get(1).map(Vec::as_slice).unwrap_or(&[]);
                self.state.core.server.begin_download(seat, name)
            }
            Some(b"nextdl") => {
                let block = crate::number::atoi(argv.get(1).map(Vec::as_slice).unwrap_or(&[]));
                self.state.core.server.next_download(seat, block, facts.now)
            }
            Some(b"stopdl") => self.state.core.server.stop_download(seat),
            Some(b"donedl") => self.state.core.server.done_download(seat),
            Some(b"voip") => self.state.core.server.voice_command(seat, argv),
            // The table in execute_client_command is the only
            // caller, so no other name arrives; one that did
            // would be ignored, as an unknown ucmd is.
            _ => {
                return Ok(SeatOutcome {
                    seat: Some(seat),
                    step: Step::Done,
                    console: Vec::new(),
                });
            }
        };
        let mut console = Vec::new();
        let step = self.perform_ucmd(seat, step, facts, snapshot, &mut console)?;
        Ok(SeatOutcome {
            seat: Some(seat),
            step,
            console,
        })
    }

    /// Performs one judged client command's effects in C's
    /// order, then its arm: a drop is a full `drop_client`
    /// with the `SnapshotNow` effect sent before it through
    /// [`ServerHost::send_client_snapshot`] (M3.6), a
    /// gamestate resend is `send_client_gamestate`.
    fn perform_ucmd(
        &mut self,
        seat: usize,
        step: UcmdStep,
        facts: &IntakeFacts,
        snapshot: &mut SnapshotContext<'_, '_, '_>,
        console: &mut Vec<Line>,
    ) -> Result<Step, Fault> {
        // `SnapshotNow` is intercepted here, where the
        // snapshot world is in hand, and sent through
        // `send_client_snapshot` in effect order, before the
        // drop that follows it (sv_client.c:1705). A raise
        // from the snapshot ends the command, as C's longjmp
        // ended it before the drop ran.
        match step {
            UcmdStep::Done { effects } => {
                if let Some(step) = self.perform_with_snapshot(effects, snapshot, console)? {
                    return Ok(step);
                }
                Ok(Step::Done)
            }
            UcmdStep::Drop { reason, effects } => {
                if let Some(step) = self.perform_with_snapshot(effects, snapshot, console)? {
                    return Ok(step);
                }
                let outcome = self.drop_client(seat, &reason)?;
                console.extend(outcome.console);
                Ok(outcome.step)
            }
            UcmdStep::ResendGamestate { effects } => {
                if let Some(step) = self.perform_with_snapshot(effects, snapshot, console)? {
                    return Ok(step);
                }
                let outcome = self.send_client_gamestate(seat, facts.checksum_feed)?;
                console.extend(outcome.console);
                Ok(outcome.step)
            }
        }
    }

    /// Performs effects in order, sending any `SnapshotNow`
    /// where it arises. Returns the step a snapshot transmit
    /// stopped at (an oversize raise), which ends the
    /// command; `None` when every effect performed.
    fn perform_with_snapshot(
        &mut self,
        effects: Vec<SeatEffect>,
        snapshot: &mut SnapshotContext<'_, '_, '_>,
        console: &mut Vec<Line>,
    ) -> Result<Option<Step>, Fault> {
        for effect in effects {
            match effect {
                SeatEffect::SnapshotNow { seat } => {
                    let outcome = match snapshot.world.as_deref_mut() {
                        Some(world) => self.send_client_snapshot(seat, world, &snapshot.facts)?,
                        None => self.send_client_snapshot_internal(seat, &snapshot.facts)?,
                    };
                    console.extend(outcome.console);
                    if outcome.step != Step::Done {
                        return Ok(Some(outcome.step));
                    }
                }
                other => self.perform(alloc::vec![other], console)?,
            }
        }
        Ok(None)
    }

    /// Sends one seat its next download block
    /// (`SV_WriteDownloadToClient` as `SV_SendDownloadMessages`
    /// drives it, sv_client.c:1462): judge and open through
    /// the domain steps around `Engine::fs_open_read`, read
    /// through `Engine::fs_read`, and transmit the composed
    /// message through the M3.4 wrapper, never around it.
    /// The outcome's seat is `seat`; an idle seat sends
    /// nothing and prints nothing. When the frame calls this
    /// (rate pacing) is M3.6's.
    pub fn send_download_message(
        &mut self,
        seat: usize,
        facts: &IntakeFacts,
    ) -> Result<SeatOutcome, Fault> {
        Ok(self.download_round(seat, facts)?.0)
    }

    /// One seat's download round, and whether a message went
    /// out (C's return value: a refusal and a block both
    /// count, idle does not).
    fn download_round(
        &mut self,
        seat: usize,
        facts: &IntakeFacts,
    ) -> Result<(SeatOutcome, bool), Fault> {
        let mut console = Vec::new();
        let idle = |console| {
            (
                SeatOutcome {
                    seat: Some(seat),
                    step: Step::Done,
                    console,
                },
                false,
            )
        };
        {
            let slot = &self.state.core.server.seats()[seat];
            if slot.state == SeatState::Free || slot.download.name.is_empty() {
                return Ok(idle(console));
            }
        }
        // Judge and open, when the file is not open yet. The
        // policy is built only then, as C reads the cvars and
        // the referenced list only on the first call.
        if self.state.core.server.seats()[seat]
            .download
            .handle
            .is_none()
        {
            let checksums = self.state.core.engine.fs_checksums();
            let policy = server::DownloadPolicy {
                referenced: &checksums.referenced_names,
                allow: facts.allow_download,
                pure: facts.pure,
                game: server::Paks {
                    dir: facts.game_dir,
                    count: facts.game_paks,
                },
                mission: facts
                    .mission_paks
                    .map(|(dir, count)| server::Paks { dir, count }),
            };
            match self.state.core.server.download_open_step(seat, &policy) {
                DownloadOpen::Ready => {}
                DownloadOpen::Refused { effects, message } => {
                    self.perform(effects, &mut console)?;
                    let step = self.transmit_message(seat, message)?;
                    return Ok((
                        SeatOutcome {
                            seat: Some(seat),
                            step,
                            console,
                        },
                        true,
                    ));
                }
                DownloadOpen::Open { name } => {
                    let opened = self
                        .state
                        .core
                        .engine
                        .fs_open_read(&name)
                        .map(|(handle, len)| (handle.raw(), len as i32));
                    match self
                        .state
                        .core
                        .server
                        .settle_download_open(seat, opened, facts.pure)
                    {
                        DownloadOpen::Ready => {
                            // `clientDownload: %d : beginning
                            // "%s"` (sv_client.c:1340), printed
                            // here because Ready carries no
                            // effects and the host opened it.
                            let mut text = alloc::vec![];
                            text.extend_from_slice(b"clientDownload: ");
                            text.extend_from_slice(alloc::format!("{seat}").as_bytes());
                            text.extend_from_slice(b" : beginning \"");
                            text.extend_from_slice(&name);
                            text.extend_from_slice(b"\"\n");
                            console.push(Line {
                                developer: false,
                                text,
                            });
                        }
                        DownloadOpen::Refused { effects, message } => {
                            self.perform(effects, &mut console)?;
                            let step = self.transmit_message(seat, message)?;
                            return Ok((
                                SeatOutcome {
                                    seat: Some(seat),
                                    step,
                                    console,
                                },
                                true,
                            ));
                        }
                        DownloadOpen::Open { .. } => {
                            unreachable!("settle answers Ready or Refused")
                        }
                    }
                }
            }
        }
        // Write one block, reading through the engine. The
        // fields split so the read closure borrows the engine
        // while the domain settles the seat.
        let write = {
            let super::state::Core { server, engine, .. } = &mut self.state.core;
            server.write_download_block(seat, facts.now, &mut |handle, buffer| {
                engine.fs_read(FileHandle::new(handle), buffer)
            })
        };
        match write {
            DownloadWrite::Idle { effects } => {
                self.perform(effects, &mut console)?;
                Ok(idle(console))
            }
            DownloadWrite::Block { effects, message } => {
                self.perform(effects, &mut console)?;
                let step = self.transmit_message(seat, message)?;
                Ok((
                    SeatOutcome {
                        seat: Some(seat),
                        step,
                        console,
                    },
                    true,
                ))
            }
        }
    }

    /// One round of download messages to every seat that
    /// wants one (`SV_SendDownloadMessages`,
    /// sv_client.c:1456): seats in index order, each through
    /// [`ServerHost::send_download_message`]; returns how
    /// many blocks went out (C's `numDLs`), the console lines
    /// in order, and the step (an oversize transmit would
    /// come back `RaiseDrop`, as the wrapper judges it).
    pub fn send_download_messages(
        &mut self,
        facts: &IntakeFacts,
    ) -> Result<DownloadOutcome, Fault> {
        let mut sent = 0;
        let mut console = Vec::new();
        let mut step = Step::Done;
        for seat in 0..self.state.core.server.seats().len() {
            let (outcome, went) = self.download_round(seat, facts)?;
            if went {
                sent += 1;
            }
            console.extend(outcome.console);
            if step == Step::Done {
                step = outcome.step;
            }
        }
        Ok(DownloadOutcome {
            sent,
            console,
            step,
        })
    }

    /// Sends a seat its gamestate (`SV_SendClientGameState`
    /// through `SV_SendMessageToClient`): compose in the
    /// domain, record the frame, transmit through the
    /// wrapper. An oversize gamestate comes back as
    /// `RaiseDrop`, as `Netchan_Transmit` raised it.
    pub fn send_client_gamestate(
        &mut self,
        seat: usize,
        checksum_feed: i32,
    ) -> Result<SeatOutcome, Fault> {
        let gamestate = self.state.core.server.build_gamestate(seat, checksum_feed);
        let mut console = Vec::new();
        self.perform(gamestate.effects, &mut console)?;
        let step = self.transmit_message(seat, gamestate.message)?;
        Ok(SeatOutcome {
            seat: Some(seat),
            step,
            console,
        })
    }

    /// Sends one composed message to a seat through the
    /// wrapper (`SV_SendMessageToClient`, sv_snapshot.c:756):
    /// the frame record is M3.6's ring, the transmit decision
    /// is the domain's, the engine service carries the bytes.
    /// Oversize comes back as `RaiseDrop` with C's text.
    pub fn transmit_message(&mut self, seat: usize, message: Vec<u8>) -> Result<Step, Fault> {
        let now = self.state.core.server.clocks().server_time;
        self.state
            .core
            .server
            .record_message(seat, message.len() as i32, now);
        let now_ms = self.state.core.engine.milliseconds();
        match self
            .state
            .core
            .server
            .prepare_transmit(seat, message, now_ms)
        {
            TransmitStep::Send { bytes } => {
                self.state.core.engine.netchan_transmit(seat, &bytes);
                Ok(Step::Done)
            }
            TransmitStep::Queued => Ok(Step::Done),
            TransmitStep::Oversize { length } => Ok(Step::Request(EngineRequest::RaiseDrop(
                alloc::format!("Netchan_Transmit: length = {length}"),
            ))),
        }
    }

    /// Sends the next fragment or queued message for a seat
    /// (`SV_Netchan_TransmitNextFragment`); true when
    /// something went out. Rate pacing around it is M3.6's.
    pub fn transmit_next_fragment(&mut self, seat: usize) -> bool {
        let now_ms = self.state.core.engine.milliseconds();
        match self.state.core.server.next_transmit(seat, now_ms) {
            NextTransmit::Fragment => {
                let (remains, size) = self.state.core.engine.netchan_transmit_next_fragment(seat);
                self.state
                    .core
                    .server
                    .note_fragment_sent(seat, remains, size, now_ms);
                true
            }
            NextTransmit::Send { bytes } => {
                self.state.core.engine.netchan_transmit(seat, &bytes);
                true
            }
            NextTransmit::Idle => false,
        }
    }

    /// The authorize-server ask (`SV_AskAuthority`,
    /// sv_client.c:87): send the ask out-of-band, and answer
    /// the challenge at once when the entry was already
    /// answered or the wait timed out, sending the fallback
    /// `challengeResponse` to `from` after marking the entry
    /// answered, in C's order (sv_client.c:134). Performed
    /// from `packet_event`'s authorize act. (M3.4 amendment:
    /// `from` joined the signature so the fallback send lives
    /// here, not at the call site.)
    pub fn ask_authority(
        &mut self,
        from: Peer,
        pending: server::lobby::Pending,
        facts: &PacketFacts<'_>,
    ) -> Result<PacketOutcome, Fault> {
        // `SV_AskAuthority` (sv_client.c:87). The authorize
        // server's address arrives resolved in the facts: C
        // resolves `authorize.quake3arena.com` once and caches
        // it in `svs.authorizeAddress`, printing the
        // resolution; the host has no resolver service, so the
        // caller owns resolving and caching, and `None` here
        // is C's still-`NA_BAD` after a failed resolve.
        let mut console = Vec::new();
        let server = facts.authorize.and_then(|auth| auth.server);
        match server {
            None => {
                console.push(Line {
                    developer: false,
                    text: b"Couldn't resolve auth server address\n".to_vec(),
                });
            }
            Some(_) if pending.timed_out => {
                console.push(Line {
                    developer: true,
                    text: b"authorize server timed out\n".to_vec(),
                });
            }
            Some(peer) => {
                let mut line = alloc::vec![];
                line.extend_from_slice(b"sending getIpAuthorize for ");
                line.extend_from_slice(facts.from_text);
                line.push(b'\n');
                console.push(Line {
                    developer: true,
                    text: line,
                });
                self.send_oob(peer, &pending.ask);
                return Ok(PacketOutcome {
                    step: Step::Done,
                    console,
                });
            }
        }
        // Let them in: the entry is marked answered at server
        // time (`idt3_rs_sv_challenge_answered`), then the
        // fallback `challengeResponse` goes to the sender
        // (sv_client.c:134), in that order.
        self.state
            .core
            .server
            .lobby_mut()
            .authorize_unreached(pending.entry, facts.clock.server_time);
        self.send_oob(from, &pending.response);
        Ok(PacketOutcome {
            step: Step::Done,
            console,
        })
    }

    /// `SV_SendQueuedPackets` (M3.6 verdict): one round of
    /// queued netchan messages and fragments, rate-paced per
    /// seat, then download rounds paced by `sv_dlRate`
    /// against `dl_next_round`. The queues are already the
    /// domain's (M3.4 wrapper, M3.5 downloads); the packet-
    /// delay queue is inside `NET_SendPacket` and stays
    /// behind the `send_packet` service, so this entry asks
    /// the engine for nothing new and adds no crossing.
    /// Returns milliseconds until it expects to be called
    /// next, as C returns `timeVal`.
    pub fn send_queued(&mut self, facts: &QueuedFacts<'_>) -> Result<QueuedOutcome, Fault> {
        // `SV_SendQueuedPackets` (sv_main.c:1635): queued
        // netchan messages first, then download rounds.
        // Returns milliseconds until it expects to be called
        // next, C's `timeVal`.
        let mut time_val = i32::MAX;
        // `SV_SendQueuedMessages` (sv_client.c:1435): one
        // round per seat, rate-paced; the shortest wait
        // until a seat may send again. Rate cvar corrections
        // ride back as in the send round (sv_main.c:1610,
        // punch 3).
        let mut console = Vec::new();
        let mut step = Step::Done;
        let mut queued_wait = -1;
        for seat in 0..self.state.core.server.seats().len() {
            if self.state.core.server.seats()[seat].state == SeatState::Free {
                continue;
            }
            let rate = self.state.core.server.rate_msec(seat, facts.snapshot);
            if rate.correct_max_rate {
                self.set_cvar_forced(b"sv_MaxRate", b"1000", &mut console);
            }
            if rate.correct_min_rate {
                self.set_cvar_forced(b"sv_minRate", b"1000", &mut console);
            }
            let mut next = rate.wait;
            if next == 0 {
                next = if self.transmit_next_fragment(seat) {
                    self.state.core.server.rate_msec(seat, facts.snapshot).wait
                } else {
                    -1
                };
            }
            if next >= 0 && (queued_wait == -1 || queued_wait > next) {
                queued_wait = next;
            }
        }
        if queued_wait >= 0 {
            time_val = queued_wait;
        }
        if facts.dl_rate != 0 {
            let dl_start = self.state.core.engine.milliseconds();
            let delta = self.dl_next_round.wrapping_sub(dl_start);
            if delta > 0 {
                if delta < time_val {
                    time_val = delta + 1;
                }
            } else {
                let outcome = self.send_download_messages(facts.intake)?;
                console.extend(outcome.console);
                if step == Step::Done {
                    step = outcome.step;
                }
                if outcome.sent > 0 {
                    let delta = self.state.core.engine.milliseconds().wrapping_sub(dl_start);
                    let mut delay = 1000i32
                        .wrapping_mul(outcome.sent as i32)
                        .wrapping_mul(server::DOWNLOAD_BLOCK_SIZE as i32)
                        / facts.dl_rate.wrapping_mul(1024);
                    if delay <= delta + 1 {
                        if time_val > 2 {
                            time_val = 2;
                        }
                        self.dl_next_round = dl_start.wrapping_add(delta).wrapping_add(1);
                    } else {
                        self.dl_next_round = dl_start.wrapping_add(delay);
                        delay -= delta;
                        if delay < time_val {
                            time_val = delay;
                        }
                    }
                }
            }
        } else {
            let outcome = self.send_download_messages(facts.intake)?;
            console.extend(outcome.console);
            if step == Step::Done {
                step = outcome.step;
            }
            if outcome.sent > 0 {
                time_val = 0;
            }
        }
        Ok(QueuedOutcome {
            time_val,
            console,
            step,
        })
    }

    /// `SV_GameCommand` (sv_game.c:967): a console command
    /// forwarded to the game, tokenized into the argv the
    /// argv traps read, answering whether the game claimed
    /// it. The caller gates on the server running a game
    /// (`sv.state == SS_GAME`), as C does. Landed in M3.8:
    /// the M3.7 todo survived its slice, and the bot dry
    /// run reaches `addbot` only through here.
    pub fn game_command(&mut self, command: &[u8]) -> Result<bool, Fault> {
        let mut words = Tokens::default();
        words.split(command, false);
        let argv: Vec<&[u8]> = (0..words.count()).map(|n| words.arg(n)).collect();
        self.console_command_game(&argv)
    }

    /// `SV_AddOperatorCommands` for this host's names:
    /// registers [`OPERATOR_COMMANDS`] on the host's
    /// console as `Handler::Operator`, chat names only
    /// when `dedicated` and `banUser`/`banClient` only
    /// when not `standalone` (`com_standalone`, M3.9b).
    /// Idempotent as C's static guard is: a name already
    /// listed keeps its first handler (the console warns,
    /// as `Cmd_AddCommand` does). Completion functions
    /// (`sayto`/`map` names) stay outside Rust, as
    /// `Command::completion` is.
    pub fn register_operator_commands(&mut self, dedicated: bool, standalone: bool) {
        for (index, name) in OPERATOR_COMMANDS.iter().enumerate() {
            if (7..10).contains(&index) && !dedicated {
                continue;
            }
            if (11..13).contains(&index) && standalone {
                continue;
            }
            // A second registration is C's static guard: the
            // names are already ours and nothing warns. A
            // name somebody else holds warns and keeps its
            // first handler, as `Cmd_AddCommand` does.
            if self
                .state
                .core
                .console
                .commands
                .find(name)
                .is_some_and(|command| command.handler == Handler::Operator(index))
            {
                continue;
            }
            self.state
                .core
                .console
                .add_command(name, Handler::Operator(index));
        }
    }

    /// Runs operator command `op` (an [`OPERATOR_COMMANDS`]
    /// index, from `console::Outcome::Operator`) against
    /// the console's current tokens: builds the domain
    /// facts from the console cvars and `facts`, asks
    /// `Server::operator_command`, and performs its effects
    /// in order (prints collected, posts through the outbox
    /// sequencing with overflow drops, `killserver` as the
    /// shutdown request). A name the domain does not claim
    /// is a host bug, not a fallthrough: registration and
    /// the domain table are the same list.
    pub fn operator_command(
        &mut self,
        op: usize,
        facts: &OperatorHostFacts<'_>,
    ) -> Result<OperatorHostOutcome, Fault> {
        if op >= OPERATOR_COMMANDS.len() {
            return Err(Fault::Fatal(alloc::format!(
                "operator command index {op} is not registered"
            )));
        }
        let mut console = Vec::new();
        let running = self.state.core.console.cvars.integer(b"sv_running") != 0;
        let map_name = self.state.core.console.cvars.string(b"mapname").to_vec();
        let seat_limit = self
            .state
            .core
            .console
            .cvars
            .integer(b"sv_maxclients")
            .max(0) as usize;
        let serverinfo = self.state.core.console.cvars.info_string(
            flag::SERVERINFO,
            false,
            &mut self.state.core.console.out,
        );
        let systeminfo = self.state.core.console.cvars.info_string(
            flag::SYSTEMINFO,
            true,
            &mut self.state.core.console.out,
        );
        // Warnings the info strings raised print before the
        // command's own lines, where C prints them.
        for text in self.state.core.console.out.take() {
            console.push(Line {
                developer: false,
                text,
            });
        }
        let domain_facts = OperatorFacts {
            running,
            map_name: &map_name,
            seat_limit,
            scores: facts.scores,
            addresses: facts.addresses,
            serverinfo: &serverinfo,
            systeminfo: &systeminfo,
        };
        if op >= 22 {
            return self.ban_command(op, facts, running, seat_limit, console);
        }
        if op >= 10 {
            return self.operator_orders(op, facts, &domain_facts, console);
        }
        let Some(outcome) = self
            .state
            .core
            .server
            .operator_command(&self.state.core.console.tokens, &domain_facts)
        else {
            return Err(Fault::Fatal(alloc::format!(
                "operator command {} is not the domain's",
                String::from_utf8_lossy(OPERATOR_COMMANDS[op])
            )));
        };
        let mut step = Step::Done;
        for effect in outcome.effects {
            match effect {
                OperatorEffect::Print(line) => console.push(line),
                OperatorEffect::Post { seat, command } => match seat {
                    Some(seat) => self.post(seat, &command, &mut console)?,
                    None => {
                        // Broadcast: every seat under the
                        // limit in order, free ones included;
                        // the outbox refuses unprimed seats.
                        let seats = seat_limit.min(self.state.core.server.seats().len());
                        for seat in 0..seats {
                            self.post(seat, &command, &mut console)?;
                        }
                    }
                },
                OperatorEffect::KillServer => {
                    step = Step::Request(EngineRequest::Shutdown(b"killserver".to_vec()));
                }
            }
        }
        Ok(OperatorHostOutcome { step, console })
    }

    /// Runs a ban operator command (index 22.. in
    /// [`OPERATOR_COMMANDS`]) through `Lobby::bans`, then
    /// performs its file request through the engine FS
    /// services: read `<game dir>/<sv_banFile>` into
    /// `read_bans` when it opens, or write the text over it
    /// (`SV_BanOrder`, sv_ccmds.c). Address arguments resolve
    /// through the engine's spell service (the existing
    /// `idt3_c_sv_spell` seam).
    fn ban_command(
        &mut self,
        op: usize,
        facts: &OperatorHostFacts<'_>,
        running: bool,
        seat_limit: usize,
        mut console: Vec<Line>,
    ) -> Result<OperatorHostOutcome, Fault> {
        use server::lobby::{BanFacts, BanFile, BanOrder, BanSeat};
        let order = match OPERATOR_COMMANDS[op] {
            b"rehashbans" => BanOrder::Rehash,
            b"listbans" => BanOrder::List,
            b"banaddr" => BanOrder::Add { exception: false },
            b"exceptaddr" => BanOrder::Add { exception: true },
            b"bandel" => BanOrder::Delete { exception: false },
            b"exceptdel" => BanOrder::Delete { exception: true },
            _ => BanOrder::Flush,
        };
        let argv: Vec<Vec<u8>> = (0..self.state.core.console.tokens.count())
            .map(|i| self.state.core.console.tokens.arg(i).to_vec())
            .collect();
        let argv_refs: Vec<&[u8]> = argv.iter().map(Vec::as_slice).collect();
        let seats: Vec<BanSeat<'_>> = self
            .state
            .core
            .server
            .seats()
            .iter()
            .enumerate()
            .take(seat_limit)
            .map(|(index, slot)| {
                let (family, bytes) = match slot.occupant {
                    SeatOccupant::Client(peer) => {
                        let family = match peer.kind {
                            2 => server::Family::Loopback,
                            4 => server::Family::V4,
                            5 => server::Family::V6,
                            _ => server::Family::Other,
                        };
                        (family, peer.address)
                    }
                    _ => (server::Family::Other, [0; 16]),
                };
                BanSeat {
                    in_use: slot.state != SeatState::Free,
                    address: server::Address { family, bytes },
                    text: facts.addresses.get(index).copied().unwrap_or(&[]),
                }
            })
            .collect();
        let ban_file = self.state.core.console.cvars.string(b"sv_banFile").to_vec();
        let ban_facts = BanFacts {
            running,
            ban_file: !ban_file.is_empty(),
            seats: &seats,
        };
        let mut resolve = |text: &[u8]| self.state.core.engine.spell(text);
        let outcome =
            self.state
                .core
                .server
                .lobby_mut()
                .bans(order, &argv_refs, &ban_facts, &mut resolve);
        console.extend(outcome.console);
        if let Some(file) = outcome.file {
            let game = self.state.core.console.cvars.string(b"fs_game").to_vec();
            let mut path = if game.is_empty() {
                b"baseoa".to_vec()
            } else {
                game
            };
            path.push(b'/');
            path.extend_from_slice(&ban_file);
            match file {
                BanFile::Read => {
                    if let Some((handle, len)) = self.state.core.engine.fs_open_read(&path) {
                        let mut bytes = alloc::vec![0u8; len];
                        let read = self.state.core.engine.fs_read(handle, &mut bytes);
                        bytes.truncate(read.max(0) as usize);
                        self.state.core.engine.fs_close(handle);
                        let mut resolve = |text: &[u8]| self.state.core.engine.spell(text);
                        self.state
                            .core
                            .server
                            .lobby_mut()
                            .read_bans(&bytes, &mut resolve);
                    }
                }
                BanFile::Write(text) => {
                    if let Some(handle) = self
                        .state
                        .core
                        .engine
                        .fs_open_write(&path, FsWriteMode::Write)
                    {
                        self.state.core.engine.fs_write(handle, &text);
                        self.state.core.engine.fs_close(handle);
                    }
                }
            }
        }
        Ok(OperatorHostOutcome {
            step: Step::Done,
            console,
        })
    }

    /// Runs an M3.9b operator command (index 10.. in
    /// [`OPERATOR_COMMANDS`]): builds [`OrderFacts`] from
    /// the console cvars (`g_gametype`, `g_doWarmup`),
    /// `facts` (`same_frame`, `changed`) and, for the
    /// `map` family, the level file's existence through
    /// the engine (`fs_open_read` of
    /// [`server::map_file_name`] over `Cmd_Argv(1)`, closed
    /// at once; C's `FS_ReadFile(expanded, NULL)`), asks
    /// [`server::Server::operator_orders`], and performs
    /// its effects in order through
    /// [`ServerHost::perform_orders`]. A name the domain
    /// does not claim is a host bug, as in
    /// [`ServerHost::operator_command`].
    fn operator_orders(
        &mut self,
        op: usize,
        facts: &OperatorHostFacts<'_>,
        domain_facts: &OperatorFacts<'_>,
        mut console: Vec<Line>,
    ) -> Result<OperatorHostOutcome, Fault> {
        let name = OPERATOR_COMMANDS[op];
        let map_family = matches!(name, b"map" | b"devmap" | b"spmap" | b"spdevmap");
        let map_present = if map_family && self.state.core.console.tokens.count() >= 2 {
            let expanded = server::map_file_name(self.state.core.console.tokens.arg(1));
            match self.state.core.engine.fs_open_read(&expanded) {
                Some((file, _len)) => {
                    self.state.core.engine.fs_close(file);
                    true
                }
                None => false,
            }
        } else {
            false
        };
        let order_facts = OrderFacts {
            // `sv_gametype` is the `g_gametype` cvar
            // (sv_init.c:757).
            gametype: self.state.core.console.cvars.integer(b"g_gametype"),
            warmup: self.state.core.console.cvars.value(b"g_doWarmup") != 0.0,
            changed: facts.changed,
            same_frame: facts.same_frame,
            map_present,
        };
        let Some(outcome) = self.state.core.server.operator_orders(
            &self.state.core.console.tokens,
            domain_facts,
            &order_facts,
        ) else {
            return Err(Fault::Fatal(alloc::format!(
                "operator command {} is not the domain's",
                String::from_utf8_lossy(name)
            )));
        };
        let step = self.perform_orders(outcome.effects, facts.authorize, &mut console)?;
        Ok(OperatorHostOutcome { step, console })
    }

    /// Performs [`OrderEffect`]s in C's order: prints
    /// collected; drops through
    /// [`ServerHost::drop_client`] with the zombie
    /// `lastPacketTime` stamp after each; `BanAuthorize`
    /// through [`ServerHost::ban_authorize`]; `Spawn` and
    /// `RestartInPlace` stop the walk as
    /// [`EngineRequest::Spawn`]/[`EngineRequest::MapRestart`]
    /// (nothing after them is performed, as no Rust frame
    /// is live while they run); `WarmupConfigstring`
    /// posts `CS_WARMUP` through the domain bulletin.
    fn perform_orders(
        &mut self,
        effects: Vec<OrderEffect>,
        authorize: AuthorizeAddress,
        console: &mut Vec<Line>,
    ) -> Result<Step, Fault> {
        for effect in effects {
            match effect {
                OrderEffect::Print(line) => console.push(line),
                OrderEffect::Drop { seat, reason } => {
                    let outcome = self.drop_client(seat, &reason)?;
                    console.extend(outcome.console);
                    // The zombie stamp, after each drop as C
                    // stamps it (`cl->lastPacketTime =
                    // svs.time`).
                    let now = self.state.core.server.clocks().server_time;
                    if let Some(slot) = self.state.core.server.seats_mut().get_mut(seat) {
                        slot.timing.last_packet_at = now;
                    }
                }
                OrderEffect::BanAuthorize { seat } => {
                    self.ban_authorize(seat, authorize, console);
                }
                OrderEffect::Spawn {
                    map,
                    order,
                    respawn,
                } => {
                    let kind = if respawn {
                        SpawnKind::Respawn
                    } else {
                        SpawnKind::Ordered
                    };
                    return Ok(Step::Request(EngineRequest::Spawn { map, order, kind }));
                }
                OrderEffect::RestartInPlace { delay } => {
                    return Ok(Step::Request(EngineRequest::MapRestart { delay }));
                }
                OrderEffect::WarmupConfigstring(at) => {
                    self.post_warmup_configstring(at, console)?;
                }
            }
        }
        Ok(Step::Done)
    }

    /// `SV_SetConfigstring(CS_WARMUP, "<at>")` for a
    /// scheduled restart: the bulletin post and the tell,
    /// as trap dispatch performs a set-configstring.
    fn post_warmup_configstring(&mut self, at: i32, console: &mut Vec<Line>) -> Result<(), Fault> {
        const CS_WARMUP: usize = 5;
        let readers: Vec<Reader> = (0..self.state.core.server.seats().len())
            .map(|seat| Reader {
                standing: match self.state.core.server.seats()[seat].state {
                    SeatState::Primed => Standing::Loading,
                    SeatState::Active => Standing::Present,
                    _ => Standing::Away,
                },
                hides_server_info: self.seat_hides_server_info(seat),
            })
            .collect();
        let text = alloc::format!("{at}");
        let tell = self
            .state
            .core
            .server
            .post_configstring(CS_WARMUP, text.as_bytes(), true, &readers)
            .map_err(|_| {
                Fault::Drop(alloc::format!("SV_SetConfigstring: bad index {CS_WARMUP}"))
            })?;
        if let Some(seats) = tell {
            let lines: Vec<Vec<u8>> = self
                .state
                .core
                .server
                .bulletin()
                .notices(CS_WARMUP)
                .map(|notices| notices.map(|notice| notice.line()).collect())
                .unwrap_or_default();
            for seat in seats {
                for line in &lines {
                    self.post(seat, line, console)?;
                }
            }
        }
        Ok(())
    }

    /// The authorize-server half of `banUser`/`banClient`
    /// (sv_ccmds.c:837): resolution prints when the binder
    /// resolved for this command (failure prints
    /// `Couldn't resolve address\n` and stops), then,
    /// unless the address is bad, send `banUser a.b.c.d`
    /// out of band with the seat's IPv4 bytes to the
    /// authorize peer at `PORT_AUTHORIZE` and print
    /// `<name> was banned from coming back\n`. Resolution
    /// itself is the binder's fact ([`AuthorizeAddress`],
    /// arbiter ruling M3.9b); the prints and the send are
    /// here, in C's order.
    fn ban_authorize(&mut self, seat: usize, authorize: AuthorizeAddress, console: &mut Vec<Line>) {
        const PORT_AUTHORIZE: u16 = 27952;
        let print = |console: &mut Vec<Line>, text: Vec<u8>| {
            console.push(Line {
                developer: false,
                text,
            });
        };
        let server = match authorize {
            AuthorizeAddress::Bad => return,
            AuthorizeAddress::ResolveFailed => {
                print(console, b"Resolving authorize.quake3arena.com\n".to_vec());
                print(console, b"Couldn't resolve address\n".to_vec());
                return;
            }
            AuthorizeAddress::Resolved(peer) => {
                print(console, b"Resolving authorize.quake3arena.com\n".to_vec());
                let ip = peer.address;
                print(
                    console,
                    alloc::format!(
                        "authorize.quake3arena.com resolved to {}.{}.{}.{}:{}\n",
                        ip[0],
                        ip[1],
                        ip[2],
                        ip[3],
                        PORT_AUTHORIZE
                    )
                    .into_bytes(),
                );
                peer
            }
            AuthorizeAddress::Cached(peer) => peer,
        };
        let (ip, name) = match self.state.core.server.seats().get(seat) {
            Some(slot) => {
                let ip = match slot.occupant {
                    SeatOccupant::Client(peer) => peer.address,
                    _ => [0; 16],
                };
                (ip, slot.name.clone())
            }
            None => ([0; 16], Vec::new()),
        };
        let payload = alloc::format!("banUser {}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3]);
        self.send_oob(
            Peer {
                port: PORT_AUTHORIZE,
                ..server
            },
            payload.as_bytes(),
        );
        let mut text = name;
        text.extend_from_slice(b" was banned from coming back\n");
        print(console, text);
    }

    /// One console line end to end (cmd.c
    /// `Cmd_ExecuteString` order): the console runs it
    /// (builtins, cvars, foreign and operator commands);
    /// when nobody claims it and the server is running, the
    /// game is offered it (`SV_GameCommand`, through
    /// [`ServerHost::game_command`]); still unclaimed is
    /// the caller's (client game, ui, forward). Console
    /// output the line printed rides back in order.
    pub fn console_command(
        &mut self,
        line: &[u8],
        facts: &OperatorHostFacts<'_>,
    ) -> Result<OperatorHostOutcome, Fault> {
        let outcome = self.state.core.console.execute(line);
        let mut console: Vec<Line> = self
            .state
            .core
            .console
            .out
            .take()
            .into_iter()
            .map(|text| Line {
                developer: false,
                text,
            })
            .collect();
        match outcome {
            ConsoleOutcome::Operator(op) => {
                let mut ran = self.operator_command(op, facts)?;
                console.append(&mut ran.console);
                Ok(OperatorHostOutcome {
                    step: ran.step,
                    console,
                })
            }
            ConsoleOutcome::Done => Ok(OperatorHostOutcome {
                step: Step::Done,
                console,
            }),
            ConsoleOutcome::Unclaimed => {
                if self.state.core.console.cvars.integer(b"sv_running") != 0 {
                    self.game_command(line)?;
                    self.drain_trap_console(&mut console);
                }
                Ok(OperatorHostOutcome {
                    step: Step::Done,
                    console,
                })
            }
            // Engine commands and script reads are the
            ConsoleOutcome::Foreign(_) | ConsoleOutcome::ReadScript { .. } => {
                Ok(OperatorHostOutcome {
                    step: Step::Request(EngineRequest::RunCommand {
                        redirect: Redirect::None,
                        command: line.to_vec(),
                    }),
                    console,
                })
            }
        }
    }

    // Lifecycle helpers (M3.10 fill): the stage bodies
    // `resume` advances, in C's order. Console lines are
    // `Line`s like every entry's; cvar writes settle in
    // the host console at once and ride
    // `pending_commands` to the completion outcome.

    fn lc_line(console: &mut Vec<Vec<u8>>, text: Vec<u8>) {
        console.push(text);
    }

    fn drain_console_out(&mut self, console: &mut Vec<Vec<u8>>) {
        console.extend(self.state.core.console.out.take());
    }

    /// Trap-printed lines into a lifecycle console.
    fn drain_trap_lines(&mut self, console: &mut Vec<Vec<u8>>) {
        console.extend(core::mem::take(&mut self.state.core.lines));
    }

    /// `Line`s from a seat operation into a lifecycle
    /// console (developer flag is the frame's concern;
    /// lifecycle lines are plain text).
    fn merge_lines(console: &mut Vec<Vec<u8>>, lines: Vec<Line>) {
        console.extend(lines.into_iter().map(|line| line.text));
    }

    /// One `Cvar_Set`: settled in the shared console now
    /// (later stages read it back). No command text
    /// rides to the shim: replaying writes as set
    /// commands refused ROM cvars and latched-variable
    /// restarts looped spawn in scenes (M3.12).
    fn cvar_set(&mut self, name: &[u8], value: &[u8], console: &mut Vec<Vec<u8>>) {
        self.state.core.console.cvars.set(
            name,
            Some(value),
            true,
            &mut self.state.core.console.out,
        );
        self.drain_console_out(console);
    }

    /// Sequence completion: the queued cvar writes ride
    /// one `RunCommand`, as frame corrections do; the
    /// not resume after it.
    fn finish_outcome(&mut self, console: Vec<Vec<u8>>) -> LifecycleOutcome {
        let commands = core::mem::take(&mut self.pending_commands);
        LifecycleOutcome {
            step: if commands.is_empty() {
                Step::Done
            } else {
                Step::Request(EngineRequest::RunCommand {
                    redirect: Redirect::None,
                    command: commands,
                })
            },
            console,
        }
    }

    fn raise_outcome(fault: Fault, console: Vec<Vec<u8>>) -> LifecycleOutcome {
        LifecycleOutcome {
            step: Step::Request(match fault {
                Fault::Drop(text) => EngineRequest::RaiseDrop(text),
                Fault::Fatal(text) => EngineRequest::RaiseFatal(text),
            }),
            console,
        }
    }

    fn set_spawn_stage(&mut self, stage: SpawnStage) {
        if let Some(PendingSequence::Spawn { stage: at, .. }) = &mut self.pending_sequence {
            *at = stage;
        }
    }

    fn lifecycle_facts(&self) -> LifecycleFacts {
        self.spawn_facts.clone().unwrap_or(LifecycleFacts {
            dedicated: false,
            standalone: false,
            running: self.running,
            max_clients: self.state.core.server.seats().len() as i32,
            max_clients_modified: false,
            frame_time: 0,
            milliseconds: 0,
            checksum_rand: [0, 0],
            pure: false,
            bot_enable: true,
            killserver: 0,
            error_entered: false,
            trig: |_| (0.0, 1.0),
            atan2: |_, _| 0.0,
            real_time: 0,
            real_time_fields: [0; 9],
            harness_seed: 0,
        })
    }

    /// `SV_ShutdownGameProgs` body (sv_game.c:870):
    /// shutdown call, module unload, located layout
    /// forgotten. No-op with no game.
    fn shutdown_game_progs_inner(&mut self, console: &mut Vec<Vec<u8>>) -> Result<(), Fault> {
        if self.game.is_none() {
            return Ok(());
        }
        let result = self.shutdown_game(false);
        self.drain_trap_lines(console);
        result
    }

    /// Settle frames: `GAME_RUN_FRAME` at the map clock,
    /// the bot frame at the same time when `bot`, then
    /// both clocks +100 (sv_init.c:619-625).
    fn settle_frames(
        &mut self,
        console: &mut Vec<Vec<u8>>,
        bot: bool,
        count: i32,
    ) -> Result<(), Fault> {
        for _ in 0..count {
            let time = self.state.core.server.clocks().map_time;
            self.frame_step(FrameStep::Tick { time })?;
            self.drain_trap_lines(console);
            if bot && self.cvar_int(b"bot_enable") != 0 {
                self.frame_step(FrameStep::Begin { time })?;
                self.drain_trap_lines(console);
            }
            let clocks = self.state.core.server.clocks_mut();
            clocks.map_time = clocks.map_time.wrapping_add(100);
            clocks.server_time = clocks.server_time.wrapping_add(100);
        }
        Ok(())
    }

    /// The reconnect walk shared by spawn
    /// (sv_init.c:633-678) and in-place restart
    /// (sv_ccmds.c:485-518). `restart_delay` names the
    /// restart form: `map_restart` command first,
    /// denial line naming the delay, every accepted
    /// seat enters the world. Spawn form: humans go
    /// `CS_CONNECTED`, bots go active and begin.
    fn reconnect_seats(
        &mut self,
        console: &mut Vec<Vec<u8>>,
        kill_bots: bool,
        restart_delay: Option<i32>,
    ) -> Result<(), Fault> {
        for seat in self.state.core.server.connected_seats() {
            if self.state.core.server.seats()[seat].state < SeatState::Connected {
                continue;
            }
            let is_bot = self.state.core.server.seats()[seat].is_bot();
            if restart_delay.is_some() {
                let mut lines = Vec::new();
                self.post(seat, b"map_restart\n", &mut lines)?;
                Self::merge_lines(console, lines);
                if self.state.core.server.seats()[seat].state < SeatState::Connected {
                    continue;
                }
            } else if kill_bots && is_bot {
                let outcome = self.drop_client(seat, b"")?;
                Self::merge_lines(console, outcome.console);
                continue;
            }
            let was_active = self.state.core.server.seats()[seat].state == SeatState::Active;
            let last_cmd = self.state.core.server.seats()[seat].last_usercmd;
            let answer = self.client_connect_game(
                seat,
                ConnectInfo {
                    first_time: false,
                    is_bot,
                },
            )?;
            self.drain_trap_lines(console);
            match answer {
                Admission::Refuse(reason) => {
                    let outcome = self.drop_client(seat, &reason)?;
                    Self::merge_lines(console, outcome.console);
                    if let Some(delay) = restart_delay {
                        Self::lc_line(
                            console,
                            alloc::format!(
                                "SV_MapRestart_f({delay}): dropped client {seat} - denied!\n"
                            )
                            .into_bytes(),
                        );
                    }
                }
                _ => {
                    if let Some(_delay) = restart_delay {
                        let hides = self.seat_hides_server_info(seat);
                        let outcome = self.enter_world(
                            seat,
                            if was_active { Some(last_cmd) } else { None },
                            hides,
                        )?;
                        Self::merge_lines(console, outcome.console);
                    } else if is_bot {
                        let slot = &mut self.state.core.server.seats_mut()[seat];
                        slot.state = SeatState::Active;
                        slot.snapshot.delta_message = -1;
                        slot.timing.last_snapshot_at = 0;
                        // `ent->s.number = i` (sv_init.c:668).
                        self.state
                            .store
                            .set_entity_word(seat, |fields| fields.number, seat as i32);
                        self.client_begin_game(seat)?;
                        self.drain_trap_lines(console);
                    } else {
                        self.state.core.server.seats_mut()[seat].state = SeatState::Connected;
                    }
                }
            }
        }
        Ok(())
    }

    /// PublishInfo (sv_init.c:686-724): pak cvars, touch
    /// the client qvms under pure, systeminfo and
    /// serverinfo configstrings. `SS_GAME` is the
    /// caller's next settle.
    fn publish_info(&mut self, facts: &LifecycleFacts, console: &mut Vec<Vec<u8>>) {
        let checksums = self.state.core.engine.fs_checksums();
        if facts.pure {
            self.cvar_set(b"sv_paks", &checksums.loaded, console);
            if checksums.loaded.is_empty() {
                Self::lc_line(
                    console,
                    b"WARNING: sv_pure set but no PK3 files loaded\n".to_vec(),
                );
            }
            self.cvar_set(b"sv_pakNames", &checksums.loaded_names, console);
            for name in [&b"vm/cgame.qvm"[..], &b"vm/ui.qvm"[..]] {
                if let Some((file, _len)) = self.state.core.engine.fs_open_read(name) {
                    self.state.core.engine.fs_close(file);
                }
            }
        } else {
            self.cvar_set(b"sv_paks", b"", console);
            self.cvar_set(b"sv_pakNames", b"", console);
        }
        self.cvar_set(b"sv_referencedPaks", &checksums.referenced, console);
        self.cvar_set(
            b"sv_referencedPakNames",
            &checksums.referenced_names,
            console,
        );
        let systeminfo = self.state.core.console.cvars.info_string(
            flag::SYSTEMINFO,
            true,
            &mut self.state.core.console.out,
        );
        self.drain_console_out(console);
        let serverinfo = self.state.core.console.cvars.info_string(
            flag::SERVERINFO,
            false,
            &mut self.state.core.console.out,
        );
        self.drain_console_out(console);
        // Still SS_LOADING: entries change only, the
        // gamestate carries them (live = false).
        let readers: Vec<Reader> = (0..self.state.core.server.seats().len())
            .map(|_| Reader {
                standing: Standing::Away,
                hides_server_info: false,
            })
            .collect();
        let _ = self
            .state
            .core
            .server
            .post_configstring(1, &systeminfo, false, &readers);
        let _ = self
            .state
            .core
            .server
            .post_configstring(0, &serverinfo, false, &readers);
    }

    /// `SV_FinalMessage` (sv_init.c:833): twice, ignoring
    /// rate; print and disconnect to every connected
    /// non-loopback seat, forced snapshot per seat.
    /// The snapshot needs the world the host holds
    /// (located guest, collision space); without it the
    /// posts still go, as they are the message.
    fn final_message(&mut self, message: &[u8], console: &mut Vec<Vec<u8>>) -> Result<(), Fault> {
        let facts = self.lifecycle_facts();
        for _ in 0..2 {
            for seat in self.state.core.server.connected_seats() {
                let loopback = matches!(
                    self.state.core.server.seats()[seat].occupant,
                    SeatOccupant::Client(peer) if peer.kind == server::peer_kind::LOOPBACK
                );
                if !loopback {
                    let mut print = b"print \"".to_vec();
                    print.extend_from_slice(message);
                    print.extend_from_slice(b"\n\"\n");
                    let mut disconnect = b"disconnect \"".to_vec();
                    disconnect.extend_from_slice(message);
                    disconnect.push(b'"');
                    let mut lines = Vec::new();
                    self.post(seat, &print, &mut lines)?;
                    self.post(seat, &disconnect, &mut lines)?;
                    Self::merge_lines(console, lines);
                }
                self.state.core.server.seats_mut()[seat]
                    .timing
                    .last_snapshot_at = 0;
                self.forced_snapshot(seat, &facts, console)?;
            }
        }
        Ok(())
    }

    /// One forced snapshot for the final message, when
    /// the host holds the world to build it from.
    fn forced_snapshot(
        &mut self,
        seat: usize,
        facts: &LifecycleFacts,
        console: &mut Vec<Vec<u8>>,
    ) -> Result<(), Fault> {
        if self.state.core.space.is_none() || self.state.store.located().is_none() {
            return Ok(());
        }
        let snapshot_facts = SnapshotFacts {
            now_ms: facts.milliseconds,
            pad_packets: 0,
            server_flags: self.snap_flag as u32,
            no_areas: self.state.core.facts.no_areas,
            game_running: !self.loading,
            rate: server::RateFacts {
                max_rate: self.state.core.console.cvars.integer(b"sv_maxRate"),
                min_rate: self.state.core.console.cvars.integer(b"sv_minRate"),
                timescale: 1.0,
                lan_force_rate: self.state.core.console.cvars.integer(b"sv_lanForceRate") != 0,
            },
            lan: &[],
        };
        let composed = {
            let state = &mut self.state;
            let space = state.core.space.as_ref().expect("checked above");
            let mut world = state.store.world(space).expect("checked above");
            state
                .core
                .server
                .compose_snapshot(seat, &mut world, &snapshot_facts)
                .map_err(snapshot_fault)?
        };
        let mut lines = Vec::new();
        self.perform(composed.effects, &mut lines)?;
        Self::merge_lines(console, lines);
        if !composed.build_only {
            let _step = self.transmit_message(seat, composed.message)?;
        }
        Ok(())
    }

    /// `SV_ShutdownGameProgs` (sv_game.c:870): game
    /// shutdown call, module unload; no-op with no
    /// game. Also spawn's first stage and shutdown's
    /// teardown stage. M3.10 scaffold signature.
    pub fn shutdown_game_progs(&mut self) -> LifecycleOutcome {
        let mut console = Vec::new();
        match self.shutdown_game_progs_inner(&mut console) {
            Ok(()) => LifecycleOutcome {
                step: Step::Done,
                console,
            },
            Err(fault) => Self::raise_outcome(fault, console),
        }
    }

    /// performed an [`EngineRequest`]; a result that
    /// does not match the pending stage, or a resume
    /// bug), never a guess. M3.10 scaffold signature.
    pub fn resume(&mut self, result: ResumeResult) -> LifecycleOutcome {
        let mut console = Vec::new();
        let Some(pending) = self.pending_sequence.clone() else {
            // A standalone request completed (init's
            // `rehashbans` RunCommand): nothing was pending.
            return LifecycleOutcome {
                step: Step::Done,
                console,
            };
        };
        let facts = self.lifecycle_facts();
        match pending {
            PendingSequence::Spawn {
                map,
                order,
                kind,
                stage,
                checksum,
            } => {
                if !super::lifecycle::resume_matches(&stage, &result) {
                    // Shim bug: keep the sequence so the
                    // right result can still land.
                    return Self::raise_outcome(
                        Fault::Fatal(alloc::string::String::from(
                            "SV_Resume: result does not match the pending spawn stage",
                        )),
                        console,
                    );
                }
                if let ResumeResult::Failed(message) = &result {
                    // at CM_LoadMap is ERR_DROP); the
                    // sequence ends where C's longjmp left
                    // it: old game shut down, seats as they
                    // were, server not running.
                    self.pending_sequence = None;
                    self.running = false;
                    self.loading = false;
                    return Self::raise_outcome(
                        Fault::Drop(String::from_utf8_lossy(message).into_owned()),
                        console,
                    );
                }
                match stage {
                    SpawnStage::ClientMapLoading => {
                        self.set_spawn_stage(SpawnStage::ClientShutdownAll);
                        LifecycleOutcome {
                            step: Step::Request(EngineRequest::ClientShutdownAll),
                            console,
                        }
                    }
                    SpawnStage::ClientShutdownAll => {
                        self.set_spawn_stage(SpawnStage::HunkClear);
                        LifecycleOutcome {
                            step: Step::Request(EngineRequest::HunkClear),
                            console,
                        }
                    }
                    SpawnStage::HunkClear => {
                        // PrepareLevel (sv_init.c:541-586).
                        // No hunk mark is set from here to
                        // Finish: the botlib precondition.
                        let effective_max = if order.single_player {
                            8
                        } else {
                            facts.max_clients
                        };
                        let mut joined = false;
                        if !facts.running && !self.running {
                            // SV_Startup (sv_init.c:370).
                            if self.initialized {
                                self.pending_sequence = None;
                                return Self::raise_outcome(
                                    Fault::Fatal(alloc::string::String::from(
                                        "SV_Startup: svs.initialized",
                                    )),
                                    console,
                                );
                            }
                            let bound = self
                                .state
                                .core
                                .server
                                .startup(effective_max, facts.dedicated);
                            if let Some(write) = bound.write {
                                self.cvar_set(
                                    b"sv_maxclients",
                                    &alloc::format!("{write}").into_bytes(),
                                    &mut console,
                                );
                            }
                            self.initialized = true;
                            self.running = true;
                            if self.state.core.console.cvars.integer(b"sv_killserver") != 0 {
                                self.cvar_set(b"sv_killserver", b"0", &mut console);
                            }
                            self.cvar_set(b"sv_running", b"1", &mut console);
                            joined = true;
                        } else if facts.max_clients_modified {
                            let bound = self
                                .state
                                .core
                                .server
                                .change_max_clients(effective_max, facts.dedicated);
                            if let Some(write) = bound.write {
                                self.cvar_set(
                                    b"sv_maxclients",
                                    &alloc::format!("{write}").into_bytes(),
                                    &mut console,
                                );
                            }
                        }
                        // Snapshot entities on the hunk,
                        // counter reset (sv_init.c:559).
                        let seats = self.state.core.server.seats().len();
                        self.state
                            .core
                            .server
                            .resize_snapshot_entities(seats, facts.dedicated);
                        self.snap_flag ^= 4;
                        self.cvar_set(b"nextmap", b"map_restart 0", &mut console);
                        let map_time = self.state.core.server.clocks().map_time;
                        for seat in self.state.core.server.connected_seats() {
                            self.state.core.server.seats_mut()[seat]
                                .timing
                                .old_server_time = map_time;
                        }
                        self.state.core.server.clear_level();
                        self.cvar_set(b"cl_paused", b"0", &mut console);
                        self.checksum_feed =
                            (((facts.checksum_rand[0] << 16) ^ facts.checksum_rand[1]) as i32)
                                ^ facts.milliseconds;
                        self.map_name = map.clone();
                        if joined {
                            self.set_spawn_stage(SpawnStage::PrepareLevel);
                            return LifecycleOutcome {
                                step: Step::Request(EngineRequest::JoinMulticast),
                                console,
                            };
                        }
                        self.set_spawn_stage(SpawnStage::FsRestart);
                        LifecycleOutcome {
                            step: Step::Request(EngineRequest::FsRestart {
                                checksum_feed: self.checksum_feed,
                            }),
                            console,
                        }
                    }
                    SpawnStage::PrepareLevel => {
                        // JoinMulticast done; FS restart next.
                        self.set_spawn_stage(SpawnStage::FsRestart);
                        LifecycleOutcome {
                            step: Step::Request(EngineRequest::FsRestart {
                                checksum_feed: self.checksum_feed,
                            }),
                            console,
                        }
                    }
                    SpawnStage::FsRestart => {
                        self.set_spawn_stage(SpawnStage::CmLoadMap);
                        LifecycleOutcome {
                            step: Step::Request(EngineRequest::CmLoadMap { map }),
                            console,
                        }
                    }
                    SpawnStage::CmLoadMap => {
                        let ResumeResult::MapLoaded {
                            checksum: loaded,
                            entity_string,
                        } = result
                        else {
                            unreachable!("resume_matches checked");
                        };
                        if let Some(PendingSequence::Spawn { checksum, .. }) =
                            &mut self.pending_sequence
                        {
                            *checksum = Some(loaded);
                        }
                        self.state.core.map_entities = entity_string;
                        // InitGame writes (sv_init.c:595-616),
                        // before the game loads.
                        self.cvar_set(b"mapname", &map, &mut console);
                        self.cvar_set(
                            b"sv_mapChecksum",
                            &alloc::format!("{loaded}").into_bytes(),
                            &mut console,
                        );
                        self.server_id = facts.frame_time;
                        self.restarted_server_id = facts.frame_time;
                        self.cvar_set(
                            b"sv_serverid",
                            &alloc::format!("{}", facts.frame_time).into_bytes(),
                            &mut console,
                        );
                        if let Some(space) = self.state.core.space.as_ref() {
                            let _ = self.state.core.server.clear_world(space);
                        }
                        self.loading = true;
                        self.populate_trap_facts(&facts);
                        self.set_spawn_stage(SpawnStage::InitGame);
                        let _ = checksum;
                        LifecycleOutcome {
                            step: Step::Request(EngineRequest::ObserverSetup),
                            console,
                        }
                    }
                    SpawnStage::InitGame => {
                        // SV_InitGameProgs + settle +
                        // baselines + reconnect + publish
                        // (sv_init.c:613-727).
                        let spawned = (|| -> Result<(), Fault> {
                            // bot_enable latch (sv_game.c:943).
                            self.cvar_set(
                                b"bot_enable",
                                if facts.bot_enable { b"1" } else { b"0" },
                                &mut console,
                            );
                            self.populate_trap_facts(&facts);
                            self.spawn_game(InitInfo {
                                level_time: self.state.core.server.clocks().map_time,
                                random_seed: facts.milliseconds,
                                restart: false,
                            })?;
                            self.drain_trap_lines(&mut console);
                            self.settle_frames(&mut console, true, 3)?;
                            // Baselines from the located guest.
                            if let Some(mut entities) = self.state.store.entities() {
                                self.state.core.server.create_baselines(&mut entities);
                            }
                            self.reconnect_seats(&mut console, order.kick_bots, None)?;
                            self.settle_frames(&mut console, true, 1)?;
                            self.publish_info(&facts, &mut console);
                            Ok(())
                        })();
                        if let Err(fault) = spawned {
                            self.pending_sequence = None;
                            self.loading = false;
                            return Self::raise_outcome(fault, console);
                        }
                        self.loading = false;
                        self.running = true;
                        self.populate_trap_facts(&facts);
                        // Heartbeat now (sv_init.c:725):
                        // arm in the past; the frame sends.
                        self.state.core.server.clocks_mut().next_heartbeat = -9999999;
                        self.set_spawn_stage(SpawnStage::Finish);
                        LifecycleOutcome {
                            step: Step::Request(EngineRequest::HunkSetMark),
                            console,
                        }
                    }
                    SpawnStage::Finish => {
                        self.pending_sequence = None;
                        Self::lc_line(
                            &mut console,
                            b"-----------------------------------\n".to_vec(),
                        );
                        // sv_cheats after an ordered spawn
                        // only (SV_Map_f); a respawn writes
                        // none (M3.9b flag, closed here).
                        if kind == SpawnKind::Ordered {
                            self.cvar_set(
                                b"sv_cheats",
                                if order.cheats { b"1" } else { b"0" },
                                &mut console,
                            );
                        }
                        self.finish_outcome(console)
                    }
                    SpawnStage::ShutdownOldGame
                    | SpawnStage::SettleAndBaseline
                    | SpawnStage::ReconnectSeats
                    | SpawnStage::PublishInfo => Self::raise_outcome(
                        Fault::Fatal(alloc::string::String::from(
                            "SV_Resume: spawn stage waits for no result",
                        )),
                        console,
                    ),
                }
            }
            PendingSequence::Shutdown {
                final_message,
                stage,
            } => {
                if let ResumeResult::Failed(message) = &result {
                    self.pending_sequence = None;
                    return Self::raise_outcome(
                        Fault::Drop(String::from_utf8_lossy(message).into_owned()),
                        console,
                    );
                }
                if matches!(result, ResumeResult::MapLoaded { .. }) {
                    return Self::raise_outcome(
                        Fault::Fatal(alloc::string::String::from(
                            "SV_Resume: result does not match the pending shutdown stage",
                        )),
                        console,
                    );
                }
                match stage {
                    ShutdownStage::FinalMessage => {
                        // Final message, then master
                        // shutdown request (sv_init.c:868-878).
                        // Operator-command removal is a
                        // no-op in C (#if 0, sv_ccmds.c:2201).
                        if !facts.error_entered
                            && let Err(fault) = self.final_message(&final_message, &mut console)
                        {
                            self.pending_sequence = None;
                            return Self::raise_outcome(fault, console);
                        }
                        self.pending_sequence = Some(PendingSequence::Shutdown {
                            final_message,
                            stage: ShutdownStage::Teardown,
                        });
                        LifecycleOutcome {
                            step: Step::Request(EngineRequest::MasterShutdown),
                            console,
                        }
                    }
                    ShutdownStage::Teardown => {
                        if let Err(fault) = self.shutdown_game_progs_inner(&mut console) {
                            self.pending_sequence = None;
                            return Self::raise_outcome(fault, console);
                        }
                        self.state.core.server.clear_all();
                        self.initialized = false;
                        self.running = false;
                        self.loading = false;
                        self.cvar_set(b"sv_running", b"0", &mut console);
                        self.cvar_set(b"ui_singlePlayerActive", b"0", &mut console);
                        Self::lc_line(&mut console, b"---------------------------\n".to_vec());
                        if facts.killserver == 2 {
                            self.pending_sequence = None;
                            return self.finish_outcome(console);
                        }
                        self.pending_sequence = Some(PendingSequence::Shutdown {
                            final_message,
                            stage: ShutdownStage::ClientDisconnect,
                        });
                        LifecycleOutcome {
                            step: Step::Request(EngineRequest::ClientDisconnect),
                            console,
                        }
                    }
                    ShutdownStage::ClientDisconnect => {
                        self.pending_sequence = None;
                        self.finish_outcome(console)
                    }
                }
            }
            PendingSequence::Restart { .. } => Self::raise_outcome(
                Fault::Fatal(alloc::string::String::from(
                    "SV_Resume: restart waits for no result",
                )),
                console,
            ),
        }
    }

    // entries call these; the dry run keeps calling the
    // fact-taking entries directly.

    fn cvar_int(&self, name: &[u8]) -> i32 {
        self.state.core.console.cvars.integer(name)
    }

    fn cvar_text(&self, name: &[u8]) -> Vec<u8> {
        self.state.core.console.cvars.string(name).to_vec()
    }

    /// Each seat's score from the guest
    /// (`persistant[PERS_SCORE]`, byte 248 of the player
    /// state), zero without a located game.
    fn seat_scores(&mut self) -> Vec<i32> {
        let count = self.state.core.server.seats().len();
        (0..count)
            .map(|seat| self.state.store.player_word(seat, 248))
            .collect()
    }

    /// Per-seat LAN flags through the classify service;
    /// bot and free seats read as not LAN.
    fn seat_lan(&mut self) -> Vec<bool> {
        let peers: Vec<Option<Peer>> = self
            .state
            .core
            .server
            .seats()
            .iter()
            .map(|slot| match slot.occupant {
                SeatOccupant::Client(peer) => Some(peer),
                _ => None,
            })
            .collect();
        peers
            .into_iter()
            .map(|peer| peer.is_some_and(|peer| self.state.core.engine.classify(&peer).1))
            .collect()
    }

    fn snapshot_facts<'a>(&self, now_ms: i32, lan: &'a [bool]) -> SnapshotFacts<'a> {
        SnapshotFacts {
            now_ms,
            pad_packets: self.cvar_int(b"sv_padPackets"),
            server_flags: self.snap_flag as u32,
            no_areas: self.state.core.facts.no_areas,
            game_running: self.running && !self.loading,
            rate: server::RateFacts {
                max_rate: self.cvar_int(b"sv_maxRate"),
                min_rate: self.cvar_int(b"sv_minRate"),
                timescale: self.state.core.console.cvars.value(b"timescale"),
                lan_force_rate: self.cvar_int(b"sv_lanForceRate") != 0,
            },
            lan,
        }
    }

    fn intake_facts(&self, ext: &PacketExternal) -> IntakeFacts {
        IntakeFacts {
            now: self.state.core.server.clocks().server_time,
            generation: server::Generation {
                current: self.server_id,
                restarted: self.restarted_server_id,
            },
            checksum_feed: self.checksum_feed,
            pure: self.cvar_int(b"sv_pure") != 0,
            flood_protect: self.cvar_int(b"sv_floodProtect") != 0,
            listen: ext.dedicated == 0,
            game_running: self.running && !self.loading,
            drop_illegible: false,
            allow_download: self.cvar_int(b"sv_allowDownload"),
            feed_server_id: self.server_id,
            purity_game: ext.purity_game,
            game_dir: ext.game_dir,
            game_paks: ext.game_paks,
            mission_paks: ext.mission_paks,
            voip: self.cvar_int(b"sv_voip") != 0,
        }
    }

    /// `SV_PacketEvent` as the binder entry runs it: facts
    /// built from the console and spawn state, the world
    /// internal. The draw is the binder's existing
    /// `idt3_c_ref_rand` seam.
    pub fn packet_entry(
        &mut self,
        from: Peer,
        packet: &[u8],
        ext: &PacketExternal,
        draw: &mut impl FnMut() -> i32,
    ) -> Result<PacketOutcome, Fault> {
        let scores = self.seat_scores();
        let lan = self.seat_lan();
        let gamename = self.cvar_text(b"com_gamename");
        let hostname = self.cvar_text(b"sv_hostname");
        let mapname = self.cvar_text(b"mapname");
        let voice = self.cvar_text(b"sv_voipProtocol");
        let game_dir = self.cvar_text(b"fs_game");
        let rcon_password = self.cvar_text(b"rconPassword");
        let private_password = self.cvar_text(b"sv_privatePassword");
        let strict = self.cvar_text(b"sv_strictAuth");
        let serverinfo = self.state.core.console.cvars.info_string(
            flag::SERVERINFO,
            false,
            &mut self.state.core.console.out,
        );
        let protocol = self.cvar_int(b"com_protocol");
        let legacy = self.cvar_int(b"com_legacyprotocol");
        let authorize_game: &[u8] = if game_dir.is_empty() {
            ext.game_dir
        } else {
            &game_dir
        };
        let address_text: &[u8] = if ext.from_local {
            b"localhost"
        } else {
            &ext.from_text
        };
        let intake = self.intake_facts(ext);
        let connect = ConnectFacts {
            private_clients: self.cvar_int(b"sv_privateClients"),
            private_password: &private_password,
            local: ext.from_local,
            from_text: &ext.from_text,
            userinfo: UserinfoFacts {
                unthrottled: ext.from_lan
                    && ext.dedicated != 2
                    && self.cvar_int(b"sv_lanForceRate") == 1,
                address_text,
                fps: self.cvar_int(b"sv_fps"),
            },
        };
        let facts = PacketFacts {
            clock: server::lobby::Clock {
                ms: ext.clock_ms,
                server_time: self.state.core.server.clocks().server_time,
            },
            browser: server::Facts {
                gamename: &gamename,
                protocol: if legacy > 0 { legacy } else { protocol },
                hostname: &hostname,
                mapname: &mapname,
                private_seats: self.cvar_int(b"sv_privateClients"),
                gametype: self.cvar_int(b"g_gametype"),
                pure: self.cvar_int(b"sv_pure"),
                needpass: self.cvar_int(b"g_needpass"),
                voice: &voice,
                min_ping: self.cvar_int(b"sv_minPing"),
                max_ping: self.cvar_int(b"sv_maxPing"),
                game: &game_dir,
            },
            scores: &scores,
            serverinfo: &serverinfo,
            single_player: self.cvar_int(b"g_gametype") == 2
                || self
                    .state
                    .core
                    .console
                    .cvars
                    .value(b"ui_singlePlayerActive")
                    != 0.0,
            rcon_password: &rcon_password,
            min_ping: self.state.core.console.cvars.value(b"sv_minPing"),
            max_ping: self.state.core.console.cvars.value(b"sv_maxPing"),
            reconnect_limit: self.cvar_int(b"sv_reconnectlimit"),
            protocol,
            legacy_protocol: legacy,
            from_text: &ext.from_text,
            from_lan: ext.from_lan,
            authorize: ext.authorize.map(|auth| server::lobby::Authorize {
                standalone: auth.standalone,
                server: auth.server,
                game: authorize_game,
                strict: &strict,
            }),
            connect: &connect,
            intake: &intake,
            snapshot: self.snapshot_facts(ext.clock_ms, &lan),
        };
        self.packet_event(from, packet, &facts, None, draw)
    }

    /// `SV_Frame` as the binder entry runs it.
    pub fn frame_entry(&mut self, msec: i32, ext: &FrameExternal) -> Result<FrameOutcome, Fault> {
        let lan = self.seat_lan();
        let now_ms = self.state.core.engine.milliseconds();
        let master_names: Vec<&[u8]> = ext
            .master_names
            .iter()
            .map(|name| name.as_slice())
            .collect();
        // SV_Frame settles modified serverinfo/systeminfo
        // cvars into configstrings 0/1. The binder host
        // supplies the strings from the C cvar table; the
        // raw host owns this console, so compute them here
        // when the caller did not. Without this a
        // map_restart sv_serverid change never reaches the
        // client and its messages stay pre-restart forever.
        let serverinfo_owned = match &ext.serverinfo {
            Some(text) => Some(text.clone()),
            None if self.state.core.console.cvars.modified_flags & flag::SERVERINFO != 0 => {
                Some(self.state.core.console.cvars.info_string(
                    flag::SERVERINFO,
                    false,
                    &mut self.state.core.console.out,
                ))
            }
            None => None,
        };
        let systeminfo_owned = match &ext.systeminfo {
            Some(text) => Some(text.clone()),
            None if self.state.core.console.cvars.modified_flags & flag::SYSTEMINFO != 0 => {
                Some(self.state.core.console.cvars.info_string(
                    flag::SYSTEMINFO,
                    true,
                    &mut self.state.core.console.out,
                ))
            }
            None => None,
        };
        let facts = FrameFacts {
            snapshot: self.snapshot_facts(now_ms, &lan),
            killserver: self.cvar_int(b"sv_killserver") != 0,
            running: self.running,
            cl_paused: ext.cl_paused,
            sv_paused: self.cvar_int(b"sv_paused") != 0,
            fps: self.cvar_int(b"sv_fps"),
            fps_value: self.state.core.console.cvars.value(b"sv_fps"),
            dedicated: ext.dedicated != 0,
            bot_enable: self.cvar_int(b"bot_enable") != 0,
            timeout_secs: self.cvar_int(b"sv_timeout"),
            zombie_secs: self.cvar_int(b"sv_zombietime"),
            serverinfo: serverinfo_owned.as_deref(),
            systeminfo: systeminfo_owned.as_deref(),
            heartbeat: server::HeartbeatFacts {
                public: ext.heartbeat_public,
                masters: &ext.masters,
                master_names: &master_names,
                message: &ext.heartbeat_message,
            },
        };
        let outcome = self.frame(msec, &facts, None)?;
        // The info strings settled into configstrings;
        // clear their modified flags as C does.
        if serverinfo_owned.is_some() {
            self.state.core.console.cvars.modified_flags &= !flag::SERVERINFO;
        }
        if systeminfo_owned.is_some() {
            self.state.core.console.cvars.modified_flags &= !flag::SYSTEMINFO;
        }
        Ok(outcome)
    }

    /// `SV_SendQueuedPackets` entry.
    pub fn send_queued_entry(&mut self) -> Result<QueuedOutcome, Fault> {
        let lan = self.seat_lan();
        let now_ms = self.state.core.engine.milliseconds();
        let ext = PacketExternal {
            clock_ms: now_ms,
            from_text: Vec::new(),
            from_lan: false,
            from_local: false,
            dedicated: self.cvar_int(b"com_dedicated"),
            authorize: None,
            purity_game: None,
            // Pak identity is BASEGAME/BASETA, not the
            // content game directory (q_shared.h):
            // baseq3/NUM_ID_PAKS and missionpack/NUM_TA_PAKS.
            game_dir: b"baseq3",
            game_paks: 9,
            mission_paks: Some((b"missionpack", 4)),
        };
        let intake = self.intake_facts(&ext);
        let snapshot = self.snapshot_facts(now_ms, &lan);
        let facts = QueuedFacts {
            intake: &intake,
            snapshot: &snapshot,
            dl_rate: self.cvar_int(b"sv_dlRate"),
        };
        self.send_queued(&facts)
    }

    /// One operator command as the binder runs it from
    /// `idt3_rs_cmd_execute`'s Operator arm: scores from
    /// the guest, addresses spelled through classify.
    pub fn operator_entry(
        &mut self,
        op: usize,
        ext: &OperatorExternal,
    ) -> Result<OperatorHostOutcome, Fault> {
        let scores = self.seat_scores();
        // A bot seat spells "bot", as C's NET_AdrToString
        // does for NA_BOT (net_ip.c:469-470); the status
        // table's address column carries it (found M4.2:
        // Rust printed blank). Nobody spells empty.
        let occupants: Vec<SeatOccupant> = self
            .state
            .core
            .server
            .seats()
            .iter()
            .map(|slot| slot.occupant)
            .collect();
        let addresses: Vec<Vec<u8>> = occupants
            .into_iter()
            .map(|occupant| match occupant {
                SeatOccupant::Client(peer) => self.state.core.engine.classify(&peer).0,
                SeatOccupant::Bot => b"bot".to_vec(),
                SeatOccupant::Nobody => Vec::new(),
            })
            .collect();
        let address_refs: Vec<&[u8]> = addresses.iter().map(Vec::as_slice).collect();
        let facts = OperatorHostFacts {
            scores: &scores,
            addresses: &address_refs,
            same_frame: ext.same_frame,
            changed: ext.changed,
            authorize: ext.authorize,
        };
        self.operator_command(op, &facts)
    }

    /// `SV_GameCommand` over the console's current tokens;
    /// unclaimed without a running game, as C gates it.
    pub fn game_command_entry(&mut self) -> Result<bool, Fault> {
        if !self.running || self.loading {
            return Ok(false);
        }
        let line = self.state.core.console.tokens.line().to_vec();
        self.game_command(&line)
    }

    /// `SV_FrameMsec`: 1 before `sv_fps` is registered
    /// (before `SV_Init`), as C answers for a null cvar.
    pub fn frame_msec_entry(&self) -> i32 {
        if self.state.core.console.cvars.find(b"sv_fps").is_none() {
            return 1;
        }
        self.frame_msec(Some(self.state.core.console.cvars.value(b"sv_fps")))
    }

    /// Whether a lifecycle sequence is between requests;
    /// the binder's resume routing reads it.
    pub fn sequence_pending(&self) -> bool {
        self.pending_sequence.is_some()
    }

    pub fn populate_trap_facts(&mut self, facts: &LifecycleFacts) {
        let serverinfo = self.state.core.console.cvars.info_string(
            flag::SERVERINFO,
            false,
            &mut self.state.core.console.out,
        );
        let warnings = self.state.core.console.out.take();
        self.state.core.lines.extend(warnings);
        self.state.core.facts.max_clients = if self.state.core.server.seats().is_empty() {
            facts.max_clients
        } else {
            self.state.core.server.seats().len() as i32
        };
        // `live` is SS_GAME or restarting (configstring
        // posts broadcast); loading is SS_LOADING.
        self.state.core.facts.live = (self.running && !self.loading) || self.restarting;
        self.state.core.facts.loading = self.loading;
        self.state.core.facts.dedicated = facts.dedicated;
        self.state.core.facts.trig = facts.trig;
        self.state.core.facts.atan2 = facts.atan2;
        self.state.core.facts.real_time = facts.real_time;
        self.state.core.facts.real_time_fields = facts.real_time_fields;
        self.state.core.facts.serverinfo = serverinfo;
        self.state.core.facts.harness_seed = facts.harness_seed;
    }
}

/// A snapshot fault as the raise C made for it, returned
/// after Rust has unwound: drops for the choice refusals,
/// fatal for the wire number and the ring wrap.
fn snapshot_fault(fault: SnapshotFault) -> Fault {
    match fault {
        SnapshotFault::BadClientNum(_) => {
            Fault::Drop(String::from("SV_SvEntityForGentity: bad gEnt"))
        }
        SnapshotFault::MaskedClientOver31 => {
            Fault::Drop(String::from("SVF_CLIENTMASK: clientNum >= 32"))
        }
        SnapshotFault::AreaOutOfRange => Fault::Drop(String::from("area >= cm.numAreas")),
        SnapshotFault::BadLeaf => Fault::Drop(String::from("CM_LeafArea: bad number")),
        SnapshotFault::BadNumber(number) => Fault::Fatal(alloc::format!(
            "MSG_WriteDeltaEntity: Bad entity number: {number}"
        )),
        SnapshotFault::RingWrapped => {
            Fault::Fatal(String::from("svs.nextSnapshotEntities wrapped"))
        }
    }
}

/// A lobby peer as an engine address. Peer kinds are the engine's
/// numbers (challenges::kind); anything else is not a sendable
/// address and reads as loopback, which the send path handles in C.
fn address_of(peer: Peer) -> Address {
    let kind = match peer.kind {
        server::peer_kind::IP => AddressKind::Ip,
        server::peer_kind::IP6 => AddressKind::Ip6,
        _ => AddressKind::Loopback,
    };
    Address {
        kind,
        bytes: peer.address,
        port: peer.port,
        scope: peer.scope,
    }
}
