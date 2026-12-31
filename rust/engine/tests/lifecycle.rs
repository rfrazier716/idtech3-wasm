//! The spawn, restart and shutdown stage machines, pinned through
//! the typed host with a fake game registered by a non-capturing
//! constructor (its state in a thread-local, as the composition
//! constructor is a plain fn pointer).

use contracts::{
    Admission, ConnectInfo, FrameStep, GameFault, InitInfo, Seat, ServerCtx, ServerGame,
};
use engine::Composition;
use engine::server::{
    Address, AuthorizeAddress, BotTrapAnswer, BotWorld, Engine, EngineRequest, FileHandle, FsSeek,
    FsWriteMode, HarnessTick, LifecycleFacts, LifecycleOutcome, OperatorHostFacts, PakChecksums,
    Redirect, ResumeResult, ServerHost, SpawnKind, Step, Trap,
};
use std::boxed::Box;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::string::{String, ToString};

use server::{MapOrder, Peer, SeatOccupant, SeatState};

#[derive(Default)]
struct FakeEngine {
    files: BTreeMap<Vec<u8>, Vec<u8>>,
    open: BTreeMap<u32, (Vec<u8>, usize)>,
    next_handle: u32,
    sent: Vec<Vec<u8>>,
}

impl Engine for FakeEngine {
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }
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
    fn netchan_process(&mut self, _seat: usize, _packet: &[u8], _message: &mut Vec<u8>) -> bool {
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
    fn harness_game_trap(&mut self, _trap: &Trap, _ret: i32, _guest: &mut [u8]) -> Option<i32> {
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

/// The game entries the fake saw, in order (the old module
/// export numbering, for the C-order assertions).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GameCall {
    Init {
        level_time: i32,
        random_seed: i32,
        restart: bool,
    },
    Shutdown {
        restart: bool,
    },
    ClientConnect {
        seat: usize,
        first_time: bool,
        is_bot: bool,
    },
    ClientBegin {
        seat: usize,
    },
    ClientCommand {
        seat: usize,
    },
    ClientThink {
        seat: usize,
    },
    ClientDisconnect {
        seat: usize,
    },
    RunFrame {
        time: i32,
    },
    BotAiStartFrame {
        time: i32,
    },
    ConsoleCommand,
}

/// What the fake game recorded and how it answers. The
/// composition constructor is a plain `fn`, so the fake's
/// state lives here, one per test thread.
#[derive(Default)]
struct FakeLog {
    calls: Vec<GameCall>,
    loads: usize,
    restarts: usize,
    unloads: usize,
    refuse_seat: Option<usize>,
    fault_on_init: bool,
}

std::thread_local! {
    static LOG: RefCell<FakeLog> = RefCell::new(FakeLog::default());
}

fn log<R>(f: impl FnOnce(&mut FakeLog) -> R) -> R {
    LOG.with(|log| f(&mut log.borrow_mut()))
}

struct FakeGame;

fn fake_game() -> Box<dyn ServerGame> {
    Box::new(FakeGame)
}

impl ServerGame for FakeGame {
    fn init(&mut self, _ctx: &mut ServerCtx<'_>, info: InitInfo) -> Result<(), GameFault> {
        log(|log| {
            if info.restart {
                log.restarts += 1;
            } else {
                log.loads += 1;
            }
            log.calls.push(GameCall::Init {
                level_time: info.level_time,
                random_seed: info.random_seed,
                restart: info.restart,
            });
            if log.fault_on_init {
                return Err(GameFault::Drop(String::from("init boom")));
            }
            Ok(())
        })
    }
    fn frame(&mut self, _ctx: &mut ServerCtx<'_>, step: FrameStep) -> Result<(), GameFault> {
        log(|log| {
            log.calls.push(match step {
                FrameStep::Begin { time } => GameCall::BotAiStartFrame { time },
                FrameStep::Tick { time } => GameCall::RunFrame { time },
            })
        });
        Ok(())
    }
    fn client_connect(
        &mut self,
        _ctx: &mut ServerCtx<'_>,
        seat: Seat,
        info: ConnectInfo,
    ) -> Result<Admission, GameFault> {
        log(|log| {
            log.calls.push(GameCall::ClientConnect {
                seat: seat.index(),
                first_time: info.first_time,
                is_bot: info.is_bot,
            });
            Ok(if log.refuse_seat == Some(seat.index()) {
                Admission::Refuse(b"denied here".to_vec())
            } else {
                Admission::Admit
            })
        })
    }
    fn client_begin(&mut self, _ctx: &mut ServerCtx<'_>, seat: Seat) -> Result<(), GameFault> {
        log(|log| log.calls.push(GameCall::ClientBegin { seat: seat.index() }));
        Ok(())
    }
    fn client_command(&mut self, _ctx: &mut ServerCtx<'_>, seat: Seat) -> Result<(), GameFault> {
        log(|log| {
            log.calls
                .push(GameCall::ClientCommand { seat: seat.index() })
        });
        Ok(())
    }
    fn client_think(&mut self, _ctx: &mut ServerCtx<'_>, seat: Seat) -> Result<(), GameFault> {
        log(|log| log.calls.push(GameCall::ClientThink { seat: seat.index() }));
        Ok(())
    }
    fn client_disconnect(&mut self, _ctx: &mut ServerCtx<'_>, seat: Seat) -> Result<(), GameFault> {
        log(|log| {
            log.calls
                .push(GameCall::ClientDisconnect { seat: seat.index() })
        });
        Ok(())
    }
    fn console_command(&mut self, _ctx: &mut ServerCtx<'_>) -> Result<bool, GameFault> {
        log(|log| log.calls.push(GameCall::ConsoleCommand));
        Ok(false)
    }
    fn shutdown(&mut self, _ctx: &mut ServerCtx<'_>, restart: bool) -> Result<(), GameFault> {
        log(|log| {
            log.calls.push(GameCall::Shutdown { restart });
            if !restart {
                log.unloads += 1;
            }
        });
        Ok(())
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

fn make_host() -> ServerHost {
    log(|log| *log = FakeLog::default());
    let mut engine = FakeEngine::default();
    engine
        .files
        .insert(b"vm/qagame.qvm".to_vec(), b"fake image".to_vec());
    engine
        .files
        .insert(b"maps/aggressor.bsp".to_vec(), b"bsp".to_vec());
    ServerHost::new(
        Composition {
            name: "test",
            server: Some(fake_game),
            client: None,
        },
        Box::new(engine),
    )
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
    host: &mut ServerHost,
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

fn spawn(host: &mut ServerHost, running: bool) -> Vec<EngineRequest> {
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
    let calls = log(|log| log.calls.clone());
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
    assert_eq!(log(|log| log.loads), 1);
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
    assert_eq!(log(|log| log.unloads), 1);
    assert!(log(|log| log
        .calls
        .contains(&GameCall::Shutdown { restart: false })));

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
    log(|log| log.calls.clear());
    // Active human, primed human, active bot; the bot
    // is refused on reconnect.
    host.server_mut().seats_mut()[0].state = SeatState::Active;
    host.server_mut().seats_mut()[0].occupant = SeatOccupant::Client(Peer::default());
    host.server_mut().seats_mut()[1].state = SeatState::Primed;
    host.server_mut().seats_mut()[1].occupant = SeatOccupant::Client(Peer::default());
    host.server_mut().seats_mut()[2].state = SeatState::Active;
    host.server_mut().seats_mut()[2].occupant = SeatOccupant::Bot;
    host.server_mut().clocks_mut().restart_at = 1234;
    log(|log| log.refuse_seat = Some(2));

    let outcome = host.map_restart(5, &facts(true));
    // No lifecycle requests; cvar writes ride the
    // completion RunCommand only.
    assert!(matches!(
        outcome.step,
        Step::Done | Step::Request(EngineRequest::RunCommand { .. })
    ));
    let calls = log(|log| log.calls.clone());
    assert_eq!(calls.first(), Some(&GameCall::Shutdown { restart: true }));
    assert!(calls.contains(&GameCall::Init {
        level_time: 400,
        random_seed: 1337,
        restart: true,
    }));
    assert_eq!(log(|log| log.restarts), 1);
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
    log(|log| log.fault_on_init = true);
    let outcome = host.spawn(b"aggressor", order(), SpawnKind::Ordered, &facts(false));
    let (requests, final_outcome) = drive(&mut host, outcome);
    assert!(matches!(
        final_outcome.step,
        Step::Request(EngineRequest::RaiseDrop(_))
    ));
    assert!(requests.contains(&EngineRequest::ObserverSetup));
    log(|log| log.fault_on_init = false);
    let requests = spawn(&mut host, true);
    assert!(requests.contains(&EngineRequest::HunkSetMark));
}

#[test]
fn change_max_clients_carries_connected_seats() {
    let mut host = make_host();
    spawn(&mut host, false);
    for seat in [0usize, 3] {
        host.server_mut().seats_mut()[seat].state = SeatState::Active;
        host.server_mut().seats_mut()[seat].name = format!("seat{seat}").into_bytes();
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
        host.frame_step(FrameStep::Tick { time: tick * 50 })
            .expect("match frame");
        host.frame_step(FrameStep::Begin { time: tick * 50 })
            .expect("bot frame");
    }
    let outcome = host.map_restart(0, &facts(true));
    assert!(matches!(
        outcome.step,
        Step::Done | Step::Request(EngineRequest::RunCommand { .. })
    ));
    // Map change: spawn again while running; the old
    // game shuts down first.
    let unloads = log(|log| log.unloads);
    spawn(&mut host, true);
    assert_eq!(log(|log| log.unloads), unloads + 1);
    let outcome = host.shutdown(b"Server quit", &facts(true));
    let (requests, _final) = drive(&mut host, outcome);
    assert!(requests.contains(&EngineRequest::ClientDisconnect));
    assert!(host.server().seats().is_empty());
}
