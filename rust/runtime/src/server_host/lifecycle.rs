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
    /// `com_standalone->integer != 0`: gates the
    /// `banUser`/`banClient` registration (M3.11 fill:
    /// `init` hardcoded false before; the scaffold
    /// named this a shim fact).
    pub standalone: bool,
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
    /// `harness_seed` cvar: seeds the Rust botlib RNG stream
    /// at bot setup, mirroring C `BotLib_Rand` seeding
    /// (sv_harness.c). Zero outside the harness.
    pub harness_seed: i32,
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
    // A failed request is a legitimate answer at any
    // request stage (the shim-side raise as a value);
    // the M3.10 fill amended the scaffold table, which
    // matched it as a mismatch at CmLoadMap.
    if matches!(result, ResumeResult::Failed(_)) {
        return true;
    }
    match (stage, result) {
        (SpawnStage::CmLoadMap, ResumeResult::MapLoaded { .. }) => true,
        (SpawnStage::CmLoadMap, _) => false,
        (_, ResumeResult::MapLoaded { .. }) => false,
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        Address, AuthorizeAddress, BotTrapAnswer, BotWorld, Engine, FileHandle, FsSeek,
        FsWriteMode, Game, GameAnswer, GameCall, GuestAccess, GuestBytes, HarnessTick,
        OperatorHostFacts, PakChecksums, Redirect, ServerHost, Trap, TrapSink, TrapStep,
    };
    use super::*;
    use crate::output::Fault;
    use alloc::collections::BTreeMap;
    use alloc::string::{String, ToString};
    use alloc::vec;
    use server::{MapOrder, Peer, SeatOccupant, SeatState};

    #[derive(Default)]
    struct FakeEngine {
        files: BTreeMap<Vec<u8>, Vec<u8>>,
        open: BTreeMap<u32, (Vec<u8>, usize)>,
        next_handle: u32,
        sent: Vec<Vec<u8>>,
    }

    impl Engine for FakeEngine {
        fn milliseconds(&mut self) -> i32 {
            1337
        }
        fn send_packet(&mut self, _to: &Address, packet: &[u8]) {
            self.sent.push(packet.to_vec());
        }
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
            true
        }
        fn fs_open_read(&mut self, name: &[u8]) -> Option<(FileHandle, usize)> {
            let len = self.files.get(name)?.len();
            self.next_handle += 1;
            let raw = self.next_handle;
            self.open.insert(raw, (name.to_vec(), 0));
            Some((FileHandle::new(raw), len))
        }
        fn fs_read(&mut self, file: FileHandle, buffer: &mut [u8]) -> i32 {
            let Some((name, pos)) = self.open.get_mut(&file.raw()) else {
                return 0;
            };
            let data = self.files[name].clone();
            let n = buffer.len().min(data.len().saturating_sub(*pos));
            buffer[..n].copy_from_slice(&data[*pos..*pos + n]);
            *pos += n;
            n as i32
        }
        fn fs_write(&mut self, _file: FileHandle, bytes: &[u8]) -> usize {
            bytes.len()
        }
        fn fs_open_write(&mut self, _name: &[u8], _mode: FsWriteMode) -> Option<FileHandle> {
            self.next_handle += 1;
            Some(FileHandle::new(self.next_handle))
        }
        fn fs_seek(&mut self, _file: FileHandle, _offset: i32, _origin: FsSeek) -> i32 {
            0
        }
        fn fs_file_list(&mut self, _path: &[u8], _extension: &[u8]) -> Vec<Vec<u8>> {
            Vec::new()
        }
        fn fs_close(&mut self, file: FileHandle) {
            self.open.remove(&file.raw());
        }
        fn fs_checksums(&mut self) -> PakChecksums {
            PakChecksums::default()
        }
        fn bot_trap(&mut self, _world: &mut dyn BotWorld, _trap: &Trap) -> BotTrapAnswer {
            BotTrapAnswer::default()
        }
        fn bot_setup(&mut self, _world: &mut dyn BotWorld) -> BotTrapAnswer {
            BotTrapAnswer::default()
        }
        fn bot_shutdown(&mut self, _world: &mut dyn BotWorld) -> BotTrapAnswer {
            BotTrapAnswer::default()
        }
        fn bot_load_map(&mut self, _world: &mut dyn BotWorld, _name: &[u8]) -> BotTrapAnswer {
            BotTrapAnswer::default()
        }
        fn harness_game_trap(
            &mut self,
            _trap: &Trap,
            _ret: i32,
            _guest: &dyn GuestAccess,
        ) -> Option<i32> {
            None
        }
        fn bot_spoil_goal(&mut self, _handle: i32) {}
        fn harness_usercmd(&mut self, _seat: usize, _loopback: bool, _cmd: &mut server::UserCmd) {}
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

    #[derive(Default)]
    struct FakeGame {
        calls: Vec<GameCall>,
        loads: usize,
        restarts: usize,
        unloads: usize,
        refuse_seat: Option<usize>,
        fault_on_init: bool,
        guest: Option<GuestBytes>,
    }

    impl Game for FakeGame {
        fn call(&mut self, _sink: &mut dyn TrapSink, call: GameCall) -> Result<GameAnswer, Fault> {
            self.calls.push(call);
            if self.fault_on_init && matches!(call, GameCall::Init { .. }) {
                return Err(Fault::Drop(alloc::string::String::from("init boom")));
            }
            if let GameCall::ClientConnect { seat, .. } = call
                && self.refuse_seat == Some(seat)
            {
                return Ok(GameAnswer::Refused(b"denied here".to_vec()));
            }
            Ok(GameAnswer::Done)
        }
        fn guest_mut(&mut self) -> Option<&mut dyn GuestAccess> {
            Some(self.guest.get_or_insert_with(|| GuestBytes::new(1 << 16)) as &mut dyn GuestAccess)
        }
        fn load(&mut self, _image: &[u8]) -> Result<(), Fault> {
            self.loads += 1;
            Ok(())
        }
        fn restart(&mut self) -> Result<(), Fault> {
            self.restarts += 1;
            Ok(())
        }
        fn unload(&mut self) {
            self.unloads += 1;
        }
    }

    fn facts(running: bool) -> LifecycleFacts {
        LifecycleFacts {
            dedicated: true,
            standalone: false,
            running,
            max_clients: 8,
            max_clients_modified: false,
            frame_time: 4242,
            milliseconds: 1337,
            checksum_rand: [3, 5],
            pure: false,
            bot_enable: true,
            killserver: 0,
            error_entered: false,
            trig: |angle| (angle.sin(), angle.cos()),
            atan2: |y, x| y.atan2(x),
            real_time: 0,
            real_time_fields: [0; 9],
            harness_seed: 0,
        }
    }

    fn make_host() -> ServerHost<FakeEngine, FakeGame> {
        let mut engine = FakeEngine::default();
        engine
            .files
            .insert(b"vm/qagame.qvm".to_vec(), b"fake image".to_vec());
        engine
            .files
            .insert(b"maps/aggressor.bsp".to_vec(), b"bsp".to_vec());
        ServerHost::new(engine, FakeGame::default())
    }

    fn order() -> MapOrder {
        MapOrder {
            single_player: false,
            cheats: true,
            kick_bots: true,
            gametype: None,
        }
    }

    /// Drives a lifecycle outcome to completion as the
    /// shim does: record each request, answer it, resume.
    /// Returns every request in order and the final
    /// outcome. A `RunCommand` ends the sequence (the
    /// shim executes it; nothing resumes).
    fn drive(
        host: &mut ServerHost<FakeEngine, FakeGame>,
        mut outcome: LifecycleOutcome,
    ) -> (Vec<EngineRequest>, LifecycleOutcome) {
        let mut requests = Vec::new();
        loop {
            match outcome.step.clone() {
                Step::Done => return (requests, outcome),
                Step::Request(request) => {
                    requests.push(request.clone());
                    outcome = match request {
                        EngineRequest::CmLoadMap { .. } => host.resume(ResumeResult::MapLoaded {
                            checksum: -412133527,
                            entity_string: b"{ }".to_vec(),
                        }),
                        EngineRequest::RunCommand { .. }
                        | EngineRequest::RaiseDrop(_)
                        | EngineRequest::RaiseFatal(_)
                        | EngineRequest::Spawn { .. }
                        | EngineRequest::MapRestart { .. }
                        | EngineRequest::Shutdown(_) => return (requests, outcome),
                        _ => host.resume(ResumeResult::Completed),
                    };
                }
            }
        }
    }

    fn spawn(host: &mut ServerHost<FakeEngine, FakeGame>, running: bool) -> Vec<EngineRequest> {
        let outcome = host.spawn(b"aggressor", order(), SpawnKind::Ordered, &facts(running));
        let (requests, _final) = drive(host, outcome);
        requests
    }

    #[test]
    fn spawn_requests_in_c_order() {
        let mut host = make_host();
        let outcome = host.spawn(b"aggressor", order(), SpawnKind::Ordered, &facts(false));
        assert!(
            outcome
                .console
                .iter()
                .any(|line| line == b"------ Server Initialization ------\n")
        );
        assert!(
            outcome
                .console
                .iter()
                .any(|line| line == b"Server: aggressor\n")
        );
        let (requests, final_outcome) = drive(&mut host, outcome);
        // C order, with the startup multicast join after
        // PrepareLevel and the cvar writes riding the
        // final RunCommand. HunkClear precedes InitGame
        // (botlib no-marks), HunkSetMark follows it.
        let kinds: Vec<&str> = requests
            .iter()
            .map(|request| match request {
                EngineRequest::ClientMapLoading => "map-loading",
                EngineRequest::ClientShutdownAll => "shutdown-all",
                EngineRequest::HunkClear => "hunk-clear",
                EngineRequest::JoinMulticast => "join-multicast",
                EngineRequest::FsRestart { .. } => "fs-restart",
                EngineRequest::CmLoadMap { .. } => "cm-load",
                EngineRequest::ObserverSetup => "observer",
                EngineRequest::HunkSetMark => "hunk-mark",
                EngineRequest::RunCommand { .. } => "run-command",
                _ => "other",
            })
            .collect();
        assert_eq!(
            kinds,
            vec![
                "map-loading",
                "shutdown-all",
                "hunk-clear",
                "join-multicast",
                "fs-restart",
                "cm-load",
                "observer",
                "hunk-mark",
            ]
        );
        // Checksum feed: ((3 << 16) ^ 5) ^ 1337.
        assert!(requests.contains(&EngineRequest::FsRestart {
            checksum_feed: ((3 << 16) ^ 5) ^ 1337,
        }));
        assert!(requests.contains(&EngineRequest::CmLoadMap {
            map: b"aggressor".to_vec(),
        }));
        // Cvar writes settle in the shared console; no
        // RunCommand replays them (M3.12 scenes loop).
        assert_eq!(final_outcome.step, Step::Done);
        assert_eq!(host.console().cvars.integer(b"sv_cheats"), 1);
        assert_eq!(host.console().cvars.integer(b"sv_mapChecksum"), -412133527);
        assert_eq!(host.console().cvars.integer(b"sv_serverid"), 4242);
        assert!(
            final_outcome
                .console
                .iter()
                .any(|line| line == b"-----------------------------------\n")
        );
        // GAME_INIT, three settle ticks with bot frames,
        // one more after reconnect.
        let calls = &host.game().calls;
        assert_eq!(
            calls.first(),
            Some(&GameCall::Init {
                level_time: 0,
                random_seed: 1337,
                restart: false,
            })
        );
        assert_eq!(
            calls
                .iter()
                .filter(|call| matches!(call, GameCall::RunFrame { .. }))
                .count(),
            4
        );
        assert_eq!(
            calls
                .iter()
                .filter(|call| matches!(call, GameCall::BotAiStartFrame { .. }))
                .count(),
            4
        );
        assert_eq!(host.game().loads, 1);
        assert_eq!(host.server().seats().len(), 8);

        // Respawn writes no sv_cheats.
        let outcome = host.spawn(
            b"aggressor",
            MapOrder {
                single_player: false,
                cheats: false,
                kick_bots: false,
                gametype: None,
            },
            SpawnKind::Respawn,
            &facts(true),
        );
        let (_requests, final_outcome) = drive(&mut host, outcome);
        if let Step::Request(EngineRequest::RunCommand { command, .. }) = &final_outcome.step {
            assert!(
                !String::from_utf8_lossy(command).contains("sv_cheats"),
                "respawn wrote sv_cheats"
            );
        }
    }

    #[test]
    fn shutdown_requests_in_c_order() {
        let mut host = make_host();
        spawn(&mut host, false);
        // Human, bot, loopback human.
        let peer = |kind: u8| Peer {
            kind,
            address: [127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
            port: 27960,
            scope: 0,
        };
        for (seat, occupant) in [
            (0, SeatOccupant::Client(peer(server::peer_kind::IP))),
            (1, SeatOccupant::Bot),
            (2, SeatOccupant::Client(peer(server::peer_kind::LOOPBACK))),
        ] {
            host.server_mut().seats_mut()[seat].state = SeatState::Active;
            host.server_mut().seats_mut()[seat].occupant = occupant;
        }
        let outcome = host.shutdown(b"Server was killed", &facts(true));
        assert!(
            outcome
                .console
                .iter()
                .any(|line| { line == b"----- Server Shutdown (Server was killed) -----\n" })
        );
        let (requests, _final) = drive(&mut host, outcome);
        let kinds: Vec<&str> = requests
            .iter()
            .map(|request| match request {
                EngineRequest::LeaveMulticast => "leave",
                EngineRequest::MasterShutdown => "master",
                EngineRequest::ClientDisconnect => "disconnect",
                EngineRequest::RunCommand { .. } => "run-command",
                _ => "other",
            })
            .collect();
        assert_eq!(kinds, vec!["leave", "master", "disconnect"]);
        // Final message twice: the human seat's reliable
        // sequence advanced by print+disconnect per round.
        // Seats are freed and the array emptied by clear.
        assert!(host.server().seats().is_empty());
        assert_eq!(host.game().unloads, 1);
        assert!(
            host.game()
                .calls
                .contains(&GameCall::Shutdown { restart: false })
        );

        // Not running: Done, no lines, no requests.
        let outcome = host.shutdown(b"again", &facts(false));
        assert_eq!(outcome.step, Step::Done);
        assert!(outcome.console.is_empty());

        // killserver == 2 suppresses the disconnect.
        spawn(&mut host, false);
        let mut kill = facts(true);
        kill.killserver = 2;
        let outcome = host.shutdown(b"killed", &kill);
        let (requests, _final) = drive(&mut host, outcome);
        assert!(!requests.contains(&EngineRequest::ClientDisconnect));
    }

    #[test]
    fn restart_in_place_and_respawn_paths() {
        let mut host = make_host();
        spawn(&mut host, false);
        host.game_mut().calls.clear();
        // Active human, primed human, active bot; the bot
        // is refused on reconnect.
        host.server_mut().seats_mut()[0].state = SeatState::Active;
        host.server_mut().seats_mut()[0].occupant = SeatOccupant::Client(Peer::default());
        host.server_mut().seats_mut()[1].state = SeatState::Primed;
        host.server_mut().seats_mut()[1].occupant = SeatOccupant::Client(Peer::default());
        host.server_mut().seats_mut()[2].state = SeatState::Active;
        host.server_mut().seats_mut()[2].occupant = SeatOccupant::Bot;
        host.server_mut().clocks_mut().restart_at = 1234;
        host.game_mut().refuse_seat = Some(2);

        let outcome = host.map_restart(5, &facts(true));
        // No lifecycle requests; cvar writes ride the
        // completion RunCommand only.
        assert!(matches!(
            outcome.step,
            Step::Done | Step::Request(EngineRequest::RunCommand { .. })
        ));
        let calls = &host.game().calls;
        assert_eq!(calls.first(), Some(&GameCall::Shutdown { restart: true }));
        assert!(calls.contains(&GameCall::Init {
            level_time: 400,
            random_seed: 1337,
            restart: true,
        }));
        assert_eq!(host.game().restarts, 1);
        // Primed seat took restartTime as oldServerTime.
        assert_eq!(host.server().seats()[1].timing.old_server_time, 1234);
        // Denial drop names the delay; bot seat zombie.
        assert!(
            outcome
                .console
                .iter()
                .any(|line| { line == b"SV_MapRestart_f(5): dropped client 2 - denied!\n" })
        );
        // A dropped bot frees at once, no zombie.
        assert_eq!(host.server().seats()[2].state, SeatState::Free);
        // Accepted seats entered the world again.
        assert_eq!(host.server().seats()[0].state, SeatState::Active);
        assert_eq!(host.server().seats()[1].state, SeatState::Active);
        assert!(calls.contains(&GameCall::ClientBegin { seat: 0 }));
    }

    #[test]
    fn raise_mid_spawn_leaves_recoverable_state() {
        let mut host = make_host();
        // Drive to CmLoadMap, then fail it (bad map).
        let mut outcome = host.spawn(b"badmap", order(), SpawnKind::Ordered, &facts(false));
        loop {
            match outcome.step.clone() {
                Step::Request(EngineRequest::CmLoadMap { .. }) => break,
                Step::Request(_) => outcome = host.resume(ResumeResult::Completed),
                Step::Done => panic!("spawn finished before CmLoadMap"),
            }
        }
        let outcome = host.resume(ResumeResult::Failed(
            b"Couldn't load maps/badmap.bsp".to_vec(),
        ));
        assert_eq!(
            outcome.step,
            Step::Request(EngineRequest::RaiseDrop(
                "Couldn't load maps/badmap.bsp".to_string()
            ))
        );
        // Pending cleared, server not running.
        let outcome = host.shutdown(b"x", &facts(false));
        assert_eq!(outcome.step, Step::Done);
        // A following spawn of a good map completes.
        // Startup already ran, so running is the fact.
        let requests = spawn(&mut host, true);
        assert!(requests.contains(&EngineRequest::HunkSetMark));

        // GAME_INIT G_ERROR likewise raises drop and a
        // later spawn completes.
        let mut host = make_host();
        host.game_mut().fault_on_init = true;
        let outcome = host.spawn(b"aggressor", order(), SpawnKind::Ordered, &facts(false));
        let (requests, final_outcome) = drive(&mut host, outcome);
        assert!(matches!(
            final_outcome.step,
            Step::Request(EngineRequest::RaiseDrop(_))
        ));
        assert!(requests.contains(&EngineRequest::ObserverSetup));
        host.game_mut().fault_on_init = false;
        let requests = spawn(&mut host, true);
        assert!(requests.contains(&EngineRequest::HunkSetMark));
    }

    #[test]
    fn change_max_clients_carries_connected_seats() {
        let mut host = make_host();
        spawn(&mut host, false);
        for seat in [0usize, 3] {
            host.server_mut().seats_mut()[seat].state = SeatState::Active;
            host.server_mut().seats_mut()[seat].name = alloc::format!("seat{seat}").into_bytes();
        }
        let mut shrunk = facts(true);
        shrunk.max_clients = 2;
        shrunk.max_clients_modified = true;
        let outcome = host.spawn(b"aggressor", order(), SpawnKind::Ordered, &shrunk);
        let (_requests, _final) = drive(&mut host, outcome);
        // Bound never below highest connected + 1.
        assert_eq!(host.server().seats().len(), 4);
        assert_eq!(host.server().seats()[0].name, b"seat0");
        assert_eq!(host.server().seats()[3].name, b"seat3");
        assert_eq!(host.server().entity_ring().states.len(), 4 * 32 * 256);
    }

    #[test]
    fn every_engine_request_kind_is_exercised() {
        // Exhaustive match, no wildcard: a new variant
        // fails compilation until it is exercised below.
        fn name(request: &EngineRequest) -> &'static str {
            match request {
                EngineRequest::ClientMapLoading => "ClientMapLoading",
                EngineRequest::ClientShutdownAll => "ClientShutdownAll",
                EngineRequest::FsRestart { .. } => "FsRestart",
                EngineRequest::CmLoadMap { .. } => "CmLoadMap",
                EngineRequest::HunkClear => "HunkClear",
                EngineRequest::HunkSetMark => "HunkSetMark",
                EngineRequest::ObserverSetup => "ObserverSetup",
                EngineRequest::JoinMulticast => "JoinMulticast",
                EngineRequest::LeaveMulticast => "LeaveMulticast",
                EngineRequest::MasterShutdown => "MasterShutdown",
                EngineRequest::ClientDisconnect => "ClientDisconnect",
                EngineRequest::RunCommand { .. } => "RunCommand",
                EngineRequest::Shutdown(_) => "Shutdown",
                EngineRequest::Spawn { .. } => "Spawn",
                EngineRequest::MapRestart { .. } => "MapRestart",
                EngineRequest::RaiseDrop(_) => "RaiseDrop",
                EngineRequest::RaiseFatal(_) => "RaiseFatal",
            }
        }
        let mut seen: Vec<&'static str> = Vec::new();
        let mut host = make_host();
        // Init: RunCommand (rehashbans).
        let outcome = host.init(&facts(false));
        if let Step::Request(request) = &outcome.step {
            seen.push(name(request));
        }
        // Spawn + shutdown sequences.
        for request in spawn(&mut host, false) {
            seen.push(name(&request));
        }
        let outcome = host.shutdown(b"done", &facts(true));
        let (requests, _final) = drive(&mut host, outcome);
        for request in &requests {
            seen.push(name(request));
        }
        // Operator re-entries: killserver, map,
        // map_restart in place.
        spawn(&mut host, false);
        let operator_facts = OperatorHostFacts {
            scores: &[],
            addresses: &[],
            same_frame: false,
            changed: false,
            authorize: AuthorizeAddress::Bad,
        };
        for line in [
            &b"killserver"[..],
            &b"map aggressor"[..],
            &b"map_restart 0"[..],
        ] {
            let outcome = host
                .console_command(line, &operator_facts)
                .expect("operator command");
            if let Step::Request(request) = &outcome.step {
                seen.push(name(request));
            }
        }
        // RaiseFatal: a resume result that does not match
        // the pending stage (the sequence is kept).
        // RaiseDrop: failed map load.
        let mut host = make_host();
        let mut outcome = host.spawn(b"badmap", order(), SpawnKind::Ordered, &facts(false));
        loop {
            match outcome.step.clone() {
                Step::Request(EngineRequest::CmLoadMap { .. }) => break,
                Step::Request(_) => outcome = host.resume(ResumeResult::Completed),
                Step::Done => panic!("spawn finished early"),
            }
        }
        let outcome = host.resume(ResumeResult::Completed);
        if let Step::Request(request) = &outcome.step {
            seen.push(name(request));
        }
        let outcome = host.resume(ResumeResult::Failed(b"bad map".to_vec()));
        if let Step::Request(request) = &outcome.step {
            seen.push(name(request));
        }
        for expected in [
            "ClientMapLoading",
            "ClientShutdownAll",
            "FsRestart",
            "CmLoadMap",
            "HunkClear",
            "HunkSetMark",
            "ObserverSetup",
            "JoinMulticast",
            "LeaveMulticast",
            "MasterShutdown",
            "ClientDisconnect",
            "RunCommand",
            "Shutdown",
            "Spawn",
            "MapRestart",
            "RaiseDrop",
            "RaiseFatal",
        ] {
            assert!(
                seen.contains(&expected),
                "{expected} not exercised: {seen:?}"
            );
        }
        let _ = Redirect::None;
        let _ = TrapStep::Answer(0);
    }

    #[test]
    fn dry_run_spawn_match_restart_map_change_shutdown() {
        // Spawn -> match frames -> map_restart -> map
        // change -> shutdown over the fake engine/game.
        // The real-QVM leg lives in the integration dry
        // run (tests/server_host.rs), where dist assets
        // gate it. Transcript fixture verdict: spawn
        // inputs now match, but the C recorder scenario
        // (listen client usercmd stream, two bot add
        // times, browser FS) is not reproducible in this
        // dry run; the fixture stays assigned to M3.12's
        // corpus ledger. No bytes invented.
        let mut host = make_host();
        let outcome = host.init(&facts(false));
        assert!(matches!(
            outcome.step,
            Step::Request(EngineRequest::RunCommand { .. })
        ));
        spawn(&mut host, false);
        // Match: run frames and bot frames.
        for tick in 1..=10 {
            host.call_game(GameCall::RunFrame { time: tick * 50 })
                .expect("match frame");
            host.call_game(GameCall::BotAiStartFrame { time: tick * 50 })
                .expect("bot frame");
        }
        let outcome = host.map_restart(0, &facts(true));
        assert!(matches!(
            outcome.step,
            Step::Done | Step::Request(EngineRequest::RunCommand { .. })
        ));
        // Map change: spawn again while running; the old
        // game shuts down first.
        let unloads = host.game().unloads;
        spawn(&mut host, true);
        assert_eq!(host.game().unloads, unloads + 1);
        let outcome = host.shutdown(b"Server quit", &facts(true));
        let (requests, _final) = drive(&mut host, outcome);
        assert!(requests.contains(&EngineRequest::ClientDisconnect));
        assert!(host.server().seats().is_empty());
    }
}
