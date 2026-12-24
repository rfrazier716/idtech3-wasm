//! Spawn and lifecycle state machine (M3.10 scaffold).
//!
//! Design: `docs/architecture.md`, Server host, Errors and
//! requests; sequence tables in the M3.10 scaffold progress
//! entry. C order is behavior: every stage below names the
//! `sv_init.c` / `sv_ccmds.c` / `sv_game.c` lines it replaces.
//!
//! The shim contract: an entry returns [`Step::Request`] and
//! no Rust frame is live while the shim performs it; the shim
//! then calls `resume` with the [`ResumeResult`]. Two requests
//! are re-entries rather than C operations: `Spawn` and
//! `Shutdown` instruct the shim to call the `spawn` /
//! `shutdown` host entry after the current entry has unwound
//! (C called `SV_SpawnServer` nested inside `Cbuf` execution;
//! Rust unwinds first, then runs the sequence at top level).
//! `MapRestart` likewise re-enters through `map_restart`.
//!
//! Raise rule: a stage that can raise in C is either a request
//! (performed shim-side), a value the host turns into
//! `RaiseDrop`/`RaiseFatal` after unwinding, or an engine
//! service under its cannot-raise precondition. The audit
//! table is in the progress entry; no stage calls a raising C
//! operation directly.

use alloc::vec::Vec;

use server::MapOrder;

use super::{EngineRequest, ResumeResult, Step};

/// Plain values one lifecycle entry is judged with, read by
/// the shim from the console and platform before the call.
/// Never cvar pointers. Spawn fills most of these once; the
/// host keeps the settled copy in its spawn state so frame
/// and trap facts stop arriving piecemeal.
#[derive(Clone, Debug)]
pub struct LifecycleFacts {
    /// `com_dedicated->integer`.
    pub dedicated: bool,
    /// `com_sv_running->integer` before the entry runs.
    pub running: bool,
    /// `sv_maxclients->integer` as latched for this spawn.
    pub max_clients: i32,
    /// `sv_maxclients->modified` (spawn checks it when
    /// already running, sv_init.c:556).
    pub max_clients_modified: bool,
    /// `com_frameTime`: becomes `sv.serverId` at spawn and
    /// at in-place restart (sv_init.c:602, sv_ccmds.c:448).
    pub frame_time: i32,
    /// `Com_Milliseconds()` at entry: the `GAME_INIT`
    /// random seed (sv_game.c:905) and half the checksum
    /// feed (sv_init.c:589). Under the harness virtual
    /// clock this is deterministic; that is the corpus
    /// contract, not a new determinism claim (G4).
    pub milliseconds: i32,
    /// The two `rand()` draws of the checksum feed
    /// (sv_init.c:589), shim-drawn so the host stays pure:
    /// `((rand0 << 16) ^ rand1) ^ milliseconds`.
    pub checksum_rand: [u32; 2],
    /// `sv_pure->integer` (sv_init.c:690).
    pub pure: bool,
    /// `bot_enable` latch read at game load
    /// (sv_game.c:943).
    pub bot_enable: bool,
    /// `sv_killserver->integer` at shutdown: 2 suppresses
    /// the local-client disconnect (sv_init.c:904).
    pub killserver: i32,
    /// `com_errorEntered`: suppresses the final message
    /// (sv_init.c:873).
    pub error_entered: bool,
    /// Platform `sin`/`cos` pair for trap facts, as the
    /// binder passes musl's today (binder/src/clip.rs:94).
    /// Binder-supplied function pointers, never host libm:
    /// the wasm product's trig is musl's, and a native
    /// dry run that substituted host trig would diverge
    /// from the corpus silently.
    pub trig: fn(f64) -> (f64, f64),
    /// Platform `atan2`, same provenance as `trig`.
    pub atan2: fn(f64, f64) -> f64,
    /// `Com_RealTime` answer at entry (epoch seconds and
    /// the nine `qtime_t` fields, common.c:769), read by
    /// the shim. Wall time is the one nondeterministic
    /// trap fact; the harness virtual clock pins it, and
    /// outside the harness the game already saw wall time
    /// in C. No new nondeterminism is introduced.
    pub real_time: i32,
    pub real_time_fields: [i32; 9],
}

/// What kind of spawn the sequence is running. The
/// distinction is observable: a respawn (the `map_restart`
/// changed-cvars path, M3.9b) writes no `sv_cheats` around
/// the spawn where a plain `map` writes it after
/// (sv_ccmds.c map family vs :471 restart family), and an
/// in-place restart is not a spawn at all (no FS restart,
/// no CM load, no hunk clear).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpawnKind {
    /// `map`/`devmap`/`spmap`/`spdevmap` order: cvar
    /// writes before, `sv_cheats` after, per the order.
    Ordered,
    /// `map_restart` with changed maxclients/gametype:
    /// respawn the current map, no `sv_cheats` write.
    Respawn,
}

/// One spawn in flight, stage by stage in C's order
/// (sv_init.c:517-740). The host holds this between
/// requests; `resume` advances it. Stages that are pure
/// Rust run inside one entry call; the sequence stops only
/// at request stages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpawnStage {
    /// `SV_ShutdownGameProgs` (sv_init.c:525): game
    /// shutdown call if loaded, module freed. Pure Rust
    /// plus the game call; a `G_ERROR` here is
    /// `RaiseDrop` after unwind, as C's longjmp was.
    ShutdownOldGame,
    /// Banner prints (sv_init.c:527-528), then
    /// `CL_MapLoading` request (:532): may drop to menu.
    ClientMapLoading,
    /// `CL_ShutdownAll(qfalse)` request (sv_init.c:535).
    ClientShutdownAll,
    /// `Hunk_Clear` request (sv_init.c:538). After this
    /// no hunk mark is set, which is the botlib
    /// `HunkAlloc` precondition (sv_bot.c:309): marks are
    /// set only at the end of spawn (`Hunk_SetMark`,
    /// sv_init.c:727) and botlib runs between, so the
    /// adapter's assert holds by construction. Fill
    /// asserts the stage order in a test.
    HunkClear,
    /// `CM_ClearMap` + startup-or-change-maxclients +
    /// pak-reference clear + snapshot ring sizing +
    /// server-bit toggle + `nextmap` + old-server-time
    /// stamps + `SV_ClearServer` + `cl_paused` clear
    /// (sv_init.c:541-586). Pure Rust domain work plus
    /// cvar writes returned as console lines/requests;
    /// `SV_Startup`'s already-initialized fatal
    /// (sv_init.c:372) is a value: `RaiseFatal`.
    PrepareLevel,
    /// Checksum feed settled, `FS_Restart(feed)` request
    /// (sv_init.c:589-590). Raises inside FS restart
    /// cross no Rust frame.
    FsRestart,
    /// `CM_LoadMap(maps/<map>.bsp)` request
    /// (sv_init.c:592): raises `ERR_DROP` on a bad map
    /// (cm_load.c:618,630 and lump checks). The resume
    /// result carries the whole-file checksum
    /// (cm_load.c:621; see the AAS verdict in the
    /// progress entry) and the entity string.
    CmLoadMap,
    /// `mapname`/`sv_mapChecksum`/`sv_serverid` writes,
    /// world clear, `SS_LOADING`, observer setup request
    /// (ledger open may raise `ERR_FATAL`,
    /// sv_harness.c:108; net schedule likewise,
    /// sv_net_harness.c:76 — both shim-side, before the
    /// first frame), game load + `GAME_INIT`
    /// (sv_init.c:595-616; `VM_Create` failure is
    /// `RaiseFatal`, sv_game.c:953). Botlib setup and
    /// map load happen inside `GAME_INIT` through the
    /// `BOTLIB_SETUP`/`BOTLIB_LOAD_MAP` traps, under the
    /// capture rule and the no-marks precondition above.
    InitGame,
    /// Three settle frames: `GAME_RUN_FRAME` +
    /// `BOTAI_START_FRAME`, clocks +100 each
    /// (sv_init.c:619-625), then baselines
    /// (`SV_CreateBaseline`, :321).
    SettleAndBaseline,
    /// Per-seat reconnect in seat order (sv_init.c:633-
    /// 678): `killBots` drops bots, `GAME_CLIENT_CONNECT`
    /// refusal drops with the denial text, humans go
    /// `CS_CONNECTED` awaiting gamestate, bots go active
    /// and `GAME_CLIENT_BEGIN`. One more settle frame
    /// (:681-684).
    ReconnectSeats,
    /// Pure-pak cvar writes and `SV_TouchFile` reads
    /// through the fs service, referenced-pak writes,
    /// systeminfo/serverinfo configstrings, `SS_GAME`
    /// (sv_init.c:686-724).
    PublishInfo,
    /// Heartbeat (master resolution is the caller's, as
    /// in M3.6), `Hunk_SetMark` request (sv_init.c:727),
    /// dedicated renderer restart request (:729-735,
    /// non-dedicated build only; the shim decides),
    /// closing banner (:737). `sv_cheats` write for
    /// `Ordered` spawns rides the outcome after this
    /// stage; `Respawn` writes none.
    Finish,
}

/// One in-place `map_restart` in flight
/// (sv_ccmds.c:436-525). No requests: nothing here raises
/// except through the game, which is values. The whole
/// sequence runs in one entry call; it is a stage enum
/// only so tests can name the order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestartStage {
    /// Server-bit toggle, new server id, primed seats'
    /// old-server-time from `sv.restartTime`
    /// (sv_ccmds.c:444-462).
    Retag,
    /// `SS_LOADING` + restarting flag,
    /// `SV_RestartGameProgs` (sv_ccmds.c:468-471):
    /// `GAME_SHUTDOWN(restart)`, module restart in place
    /// (failure is `RaiseFatal`, sv_game.c:923),
    /// `GAME_INIT(restart)`.
    RestartGame,
    /// Three settle frames, no bot frame
    /// (sv_ccmds.c:474-479), `SS_GAME`, restarting clear.
    Settle,
    /// Per-seat `map_restart` server command, reconnect,
    /// denial drop naming the delay, enter world with
    /// last usercmd when active else none
    /// (sv_ccmds.c:485-518), one last frame (:521-524).
    ReconnectSeats,
}

/// One shutdown in flight (sv_init.c:863-907).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShutdownStage {
    /// Not running: return at once (sv_init.c:864).
    /// Otherwise banner, `NET_LeaveMulticast6` request,
    /// final message twice ignoring rate unless error
    /// entered (sv_init.c:866-875, :833-855): print +
    /// disconnect commands and a forced snapshot per
    /// connected non-loopback seat, through the wrapper.
    FinalMessage,
    /// Operator commands removed (host console state),
    /// `SV_MasterShutdown` request, game shutdown progs,
    /// clear level, free seats, lobby clear,
    /// `sv_running`/`ui_singlePlayerActive` writes,
    /// closing banner (sv_init.c:877-901).
    Teardown,
    /// `CL_Disconnect(qfalse)` request unless
    /// `sv_killserver == 2` (sv_init.c:904-905).
    ClientDisconnect,
}

/// The sequence the host is in the middle of, held between
/// requests. `None` between sequences; a second lifecycle
/// entry while one is pending is a shim bug and answers
/// `RaiseFatal` with C's nearest text (fill names it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingSequence {
    Spawn {
        map: Vec<u8>,
        order: MapOrder,
        kind: SpawnKind,
        stage: SpawnStage,
        /// Whole-file map checksum from `CM_LoadMap`,
        /// once known; written to `sv_mapChecksum` and
        /// read back by botlib as the AAS check
        /// (be_aas_file.c:385).
        checksum: Option<i32>,
    },
    Restart {
        delay: i32,
        stage: RestartStage,
    },
    Shutdown {
        final_message: Vec<u8>,
        stage: ShutdownStage,
    },
}

/// How one lifecycle entry settled: the step for the shim
/// and the console lines printed, in order. Cvar writes
/// the sequence makes ride `commands` as one
/// `RunCommand` request when the sequence completes, in
/// C's order, as frame corrections do (M3.6); writes C
/// makes mid-sequence that later stages read back
/// (`sv_mapChecksum` for botlib, `sv_serverid`) are host
/// state first and console writes second, so no stage
/// waits on the shim for its own write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LifecycleOutcome {
    pub step: Step,
    pub console: Vec<Vec<u8>>,
}

/// The request a spawn stage stops at, if any. Pure
/// stages answer `None` and run through. This table is
/// the binding stage/request correspondence; the fill
/// implements the stages against it.
pub fn spawn_request(stage: &SpawnStage, map: &[u8], checksum_feed: i32) -> Option<EngineRequest> {
    match stage {
        SpawnStage::ClientMapLoading => Some(EngineRequest::ClientMapLoading),
        SpawnStage::ClientShutdownAll => Some(EngineRequest::ClientShutdownAll),
        SpawnStage::HunkClear => Some(EngineRequest::HunkClear),
        SpawnStage::FsRestart => Some(EngineRequest::FsRestart { checksum_feed }),
        SpawnStage::CmLoadMap => Some(EngineRequest::CmLoadMap { map: map.to_vec() }),
        SpawnStage::InitGame => Some(EngineRequest::ObserverSetup),
        SpawnStage::Finish => Some(EngineRequest::HunkSetMark),
        SpawnStage::ShutdownOldGame
        | SpawnStage::PrepareLevel
        | SpawnStage::SettleAndBaseline
        | SpawnStage::ReconnectSeats
        | SpawnStage::PublishInfo => None,
    }
}

/// Whether a resume result is the one the pending stage
/// waits for. A mismatch is a shim bug; the fill answers
/// `RaiseFatal` rather than guessing.
pub fn resume_matches(stage: &SpawnStage, result: &ResumeResult) -> bool {
    match (stage, result) {
        (SpawnStage::CmLoadMap, ResumeResult::MapLoaded { .. }) => true,
        (SpawnStage::CmLoadMap, _) => false,
        (_, ResumeResult::MapLoaded { .. }) => false,
        _ => true,
    }
}

#[cfg(test)]
mod tests {

    // Acceptance tests for the M3.10 fill. Each is ignored
    // with real assertions sketched in its body comment;
    // the fill removes #[ignore] and writes them against a
    // fake Engine recording requests in order and the
    // scripted fake game. No assertion here is weakened
    // to pass against the scaffold.

    #[test]
    #[ignore = "M3.10 fill: spawn sequence order"]
    fn spawn_requests_in_c_order() {
        // spawn(aggressor, ordered) over a fresh host:
        // requests exactly [ClientMapLoading,
        // ClientShutdownAll, HunkClear, FsRestart{feed},
        // CmLoadMap{aggressor}, ObserverSetup, HunkSetMark]
        // interleaved with GAME_INIT, 3 settle ticks,
        // baselines, reconnect, 1 settle tick; banner
        // lines byte-exact; sv_cheats command after Done
        // for Ordered, absent for Respawn.
        todo!("M3.10 fill")
    }

    #[test]
    #[ignore = "M3.10 fill: shutdown sequence order"]
    fn shutdown_requests_in_c_order() {
        // shutdown over a running host with one human and
        // one bot seat: final message twice (print +
        // disconnect + forced snapshot, loopback skipped),
        // then [LeaveMulticast, MasterShutdown] requests,
        // game shutdown, seats freed, ClientDisconnect
        // unless killserver == 2; not-running shutdown is
        // Done with no lines and no requests.
        todo!("M3.10 fill")
    }

    #[test]
    #[ignore = "M3.10 fill: restart paths"]
    fn restart_in_place_and_respawn_paths() {
        // map_restart(delay) runs Retag -> RestartGame ->
        // Settle -> ReconnectSeats with no EngineRequest;
        // denial drop line names the delay; primed seat
        // old-server-time comes from restartTime. The
        // changed-cvars respawn goes through spawn with
        // SpawnKind::Respawn and writes no sv_cheats.
        todo!("M3.10 fill")
    }

    #[test]
    #[ignore = "M3.10 fill: raise mid-spawn recovery"]
    fn raise_mid_spawn_leaves_recoverable_state() {
        // CmLoadMap resume Failed (bad map): outcome is
        // RaiseDrop with C's text, pending sequence
        // cleared, server not running, seats as C left
        // them (connected seats keep state, old game
        // already shut down); a following spawn of a good
        // map completes. GAME_INIT G_ERROR likewise.
        todo!("M3.10 fill")
    }

    #[test]
    #[ignore = "M3.10 fill: max-clients change"]
    fn change_max_clients_carries_connected_seats() {
        // Spawn running with seats 0 and 3 connected,
        // max_clients_modified with a smaller latch:
        // bound never below highest connected + 1, seats
        // carried by index, others zeroed, snapshot ring
        // resized (dedicated seats*32*256, local *4*256).
        todo!("M3.10 fill")
    }

    #[test]
    #[ignore = "M3.10 fill: every EngineRequest exercised"]
    fn every_engine_request_kind_is_exercised() {
        // Plan acceptance: each EngineRequest variant is
        // produced by a named sequence or entry test:
        // ClientMapLoading/ClientShutdownAll/HunkClear/
        // FsRestart/CmLoadMap/ObserverSetup/HunkSetMark
        // (spawn), LeaveMulticast/MasterShutdown/
        // ClientDisconnect (shutdown), Spawn/MapRestart/
        // Shutdown (operator + frame killserver),
        // RunCommand (rcon/operator/corrections),
        // RaiseDrop/RaiseFatal (fault paths). The fill
        // makes this a match with no wildcard so a new
        // variant fails compilation until exercised.
        todo!("M3.10 fill")
    }

    #[test]
    #[ignore = "M3.10 fill: dry run spawn to shutdown"]
    fn dry_run_spawn_match_restart_map_change_shutdown() {
        // Plan scope: host dry run does spawn -> match
        // frames -> map_restart -> map change -> shutdown
        // over the fake engine/game, and the real-QVM leg
        // when dist assets are present. Transcript
        // fixture: spawn inputs now match the C recorder
        // scenario, so recording first-1000 traps is
        // unblocked in principle; verdict in the scaffold
        // progress entry (record in fill if the recorder
        // scenario is reproducible in the dry run, else
        // M3.12 corpus ledger).
        todo!("M3.10 fill")
    }
}
