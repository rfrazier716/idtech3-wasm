#![cfg(feature = "legacy-qvm")]
//! Legacy only (S5, #213): drives the qagame adapter.

//! The host dry run: the typed `ServerHost` over a fake `Engine`
//! (recorded sends, a scripted clock, in-memory FS) and the qagame
//! adapter over a scripted fake module behind the same `GameModule`
//! interface the real QVM uses, so every test drives the host, the
//! adapter's trap dispatch and its store mirror together. Design:
//! `docs/architecture.md`, Host dry run.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ops::{Deref, DerefMut};
use std::rc::Rc;

use contracts::{Admission, ConnectInfo, FrameStep, InitInfo, ServerGame};
use runtime::engine::Composition;
use runtime::engine::server::{
    Address, AuthorizeAddress, BotTrapAnswer, BotWorld, Engine, EngineRequest, FileHandle, FsSeek,
    FsWriteMode, HarnessTick, LifecycleFacts, LifecycleOutcome, OperatorExternal,
    OperatorHostFacts, PakChecksums, ResumeResult, ServerHost, SpawnKind, Step,
};
use runtime::guest::{GuestAccess, GuestBytes, Trap};
use runtime::output::Fault;
use runtime::qagame::{GameAnswer, GameCall, GameModule, Qagame, TrapSink, TrapStep};
use server::lobby::Connect;
use server::{ConnectFacts, Peer, SeatState, UserinfoFacts};

/// Recorded sends, a scripted clock, in-memory FS.
#[derive(Default)]
struct FakeEngine {
    now: i32,
    sent: Vec<(Address, Vec<u8>)>,
    /// Messages handed to `netchan_transmit`, by seat, in order.
    transmitted: Vec<(usize, Vec<u8>)>,
    /// Scripted `netchan_process` verdicts; each accepted
    /// packet's payload is the packet itself past the
    /// four-byte sequence and two-byte qport, as the service
    /// contract normalizes it.
    process_verdicts: Vec<bool>,
    /// Scripted `netchan_transmit_next_fragment` remains flags.
    fragment_remains: Vec<bool>,
    /// `netchan_setup` calls in order: seat, qport, challenge.
    setups: Vec<(usize, i32, i32)>,
    files: BTreeMap<Vec<u8>, Vec<u8>>,
    open: BTreeMap<u32, (Vec<u8>, usize)>,
    next_handle: u32,
    /// What `fs_checksums` answers (M3.5 purity/downloads).
    checksums: PakChecksums,
}

impl Engine for FakeEngine {
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn milliseconds(&mut self) -> i32 {
        self.now
    }

    fn send_packet(&mut self, to: &Address, packet: &[u8]) {
        self.sent.push((*to, packet.to_vec()));
    }

    fn netchan_transmit(&mut self, seat: usize, message: &[u8]) {
        self.transmitted.push((seat, message.to_vec()));
    }
    fn netchan_setup(
        &mut self,
        seat: usize,
        _peer: &server::Peer,
        qport: i32,
        challenge: i32,
        _compat: bool,
    ) {
        self.setups.push((seat, qport, challenge));
    }

    fn netchan_transmit_next_fragment(&mut self, _seat: usize) -> (bool, usize) {
        if self.fragment_remains.is_empty() {
            (false, 0)
        } else {
            (self.fragment_remains.remove(0), 512)
        }
    }

    fn netchan_process(&mut self, _seat: usize, packet: &[u8], message: &mut Vec<u8>) -> bool {
        let accepted = if self.process_verdicts.is_empty() {
            true
        } else {
            self.process_verdicts.remove(0)
        };
        if accepted {
            message.clear();
            message.extend_from_slice(packet.get(6..).unwrap_or(&[]));
        }
        accepted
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
        let data = &self.files[name];
        let n = buffer.len().min(data.len().saturating_sub(*pos));
        buffer[..n].copy_from_slice(&data[*pos..*pos + n]);
        *pos += n;
        n as i32
    }

    fn fs_write(&mut self, _file: FileHandle, bytes: &[u8]) -> usize {
        bytes.len()
    }

    fn fs_close(&mut self, file: FileHandle) {
        self.open.remove(&file.raw());
    }

    fn fs_checksums(&mut self) -> PakChecksums {
        self.checksums.clone()
    }

    // M3.7 scaffold services: recorded defaults until the
    // fill's acceptance tests script them.
    fn fs_open_write(&mut self, name: &[u8], _mode: FsWriteMode) -> Option<FileHandle> {
        self.next_handle += 1;
        let raw = self.next_handle;
        self.files.entry(name.to_vec()).or_default();
        self.open.insert(raw, (name.to_vec(), 0));
        Some(FileHandle::new(raw))
    }

    fn fs_seek(&mut self, _file: FileHandle, _offset: i32, _origin: FsSeek) -> i32 {
        0
    }

    fn fs_file_list(&mut self, _path: &[u8], _extension: &[u8]) -> Vec<Vec<u8>> {
        Vec::new()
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

    fn harness_entity_fault(&mut self, _bots_in_play: &[usize]) -> Option<usize> {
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

/// Answers game calls from a script and records every call in order.
/// A call the script does not expect next is a test failure, which is
/// what makes call order assertable.
struct FakeGame {
    script: Vec<GameCall>,
    calls: Vec<GameCall>,
    /// Traps to dispatch into the host on the next call.
    traps_on_next_call: Vec<Trap>,
    /// Denial text for the next `ClientConnect`, when scripted.
    refuse_next_connect: Option<Vec<u8>>,
    /// Guest memory traps read and write (M3.7).
    guest: GuestBytes,
}

impl Default for FakeGame {
    fn default() -> Self {
        FakeGame {
            script: Vec::new(),
            calls: Vec::new(),
            traps_on_next_call: Vec::new(),
            refuse_next_connect: None,
            guest: GuestBytes::new(1 << 16),
        }
    }
}

/// The script state a [`FakeModule`] shares with its test: the
/// composition constructor is a plain `fn`, so the test hands the
/// fake over through this thread's slot and keeps the script.
#[derive(Default)]
struct Script {
    script: Vec<GameCall>,
    calls: Vec<GameCall>,
    traps_on_next_call: Vec<Trap>,
    refuse_next_connect: Option<Vec<u8>>,
    /// Guest words read at the start of every call, as the module
    /// saw them (the store's copy-in lands before this).
    peeks: Vec<u32>,
    peeked: Vec<Vec<i32>>,
}

/// The installed script and the guest image it serves.
type ScriptSlot = (Rc<RefCell<Script>>, Option<GuestBytes>);

std::thread_local! {
    static SCRIPT: RefCell<Option<ScriptSlot>> =
        const { RefCell::new(None) };
}

/// The scripted module behind the qagame adapter.
struct FakeModule {
    shared: Rc<RefCell<Script>>,
    guest: GuestBytes,
}

fn fake_game() -> Box<dyn ServerGame> {
    let (shared, guest) = SCRIPT.with(|slot| {
        let mut slot = slot.borrow_mut();
        let (shared, guest) = slot.as_mut().expect("a test installed the script");
        (Rc::clone(shared), guest.take())
    });
    Box::new(Qagame::new(Box::new(FakeModule {
        shared,
        guest: guest.unwrap_or_else(|| GuestBytes::new(1 << 16)),
    })))
}

impl GameModule for FakeModule {
    fn call(&mut self, sink: &mut dyn TrapSink, call: GameCall) -> Result<GameAnswer, Fault> {
        let traps = {
            let mut script = self.shared.borrow_mut();
            let expected = script.script.first().copied();
            assert_eq!(expected, Some(call), "fake game called out of script");
            script.script.remove(0);
            script.calls.push(call);
            let seen = script.peeks.iter().map(|&at| self.guest.word(at)).collect();
            script.peeked.push(seen);
            std::mem::take(&mut script.traps_on_next_call)
        };
        for trap in traps {
            // The nested-call protocol (M3.7): a trap may ask
            // for a nested game call; the fake runs it against
            // its own script, then reports completion.
            let mut step = sink.dispatch(&trap, &mut self.guest)?;
            while let TrapStep::Nested(nested) = step {
                let answer = self.call(sink, nested);
                step = sink.nested_done(nested, answer, &mut self.guest)?;
            }
        }
        if matches!(call, GameCall::ClientConnect { .. })
            && let Some(reason) = self.shared.borrow_mut().refuse_next_connect.take()
        {
            return Ok(GameAnswer::Refused(reason));
        }
        Ok(GameAnswer::Done)
    }

    fn guest_mut(&mut self) -> Option<&mut dyn GuestAccess> {
        Some(&mut self.guest)
    }
}

/// The typed host with the test's handles: the fake's script and
/// the fake engine, and `call_game` naming the module export a
/// typed entry point reaches.
struct TestHost {
    host: ServerHost,
    script: Rc<RefCell<Script>>,
}

impl Deref for TestHost {
    type Target = ServerHost;
    fn deref(&self) -> &ServerHost {
        &self.host
    }
}

impl DerefMut for TestHost {
    fn deref_mut(&mut self) -> &mut ServerHost {
        &mut self.host
    }
}

impl TestHost {
    /// The scripted fake module behind the adapter, built now.
    fn new(engine: FakeEngine, game: FakeGame) -> Self {
        let script = Rc::new(RefCell::new(Script {
            script: game.script,
            calls: game.calls,
            traps_on_next_call: game.traps_on_next_call,
            refuse_next_connect: game.refuse_next_connect,
            ..Script::default()
        }));
        SCRIPT.with(|slot| *slot.borrow_mut() = Some((Rc::clone(&script), Some(game.guest))));
        Self::with(engine, fake_game, script, true)
    }

    /// The real qagame adapter over the QVM, built at its first
    /// spawn as the product builds it.
    fn qvm(engine: FakeEngine) -> Self {
        Self::with(engine, runtime::qagame::new, Rc::default(), false)
    }

    fn with(
        mut engine: FakeEngine,
        server: fn() -> Box<dyn ServerGame>,
        script: Rc<RefCell<Script>>,
        build: bool,
    ) -> Self {
        // `GAME_INIT` loads the module image through the files.
        engine
            .files
            .entry(b"vm/qagame.qvm".to_vec())
            .or_insert_with(|| b"fake image".to_vec());
        let mut host = ServerHost::new(
            Composition {
                name: "test",
                server: Some(server),
                client: None,
            },
            Box::new(engine),
        );
        if build {
            host.build_game();
        }
        TestHost { host, script }
    }

    fn game(&self) -> std::cell::Ref<'_, Script> {
        self.script.borrow()
    }

    fn game_mut(&self) -> std::cell::RefMut<'_, Script> {
        self.script.borrow_mut()
    }

    fn engine(&mut self) -> &FakeEngine {
        self.engine_mut()
    }

    fn engine_mut(&mut self) -> &mut FakeEngine {
        self.host
            .engine_mut()
            .as_any_mut()
            .downcast_mut::<FakeEngine>()
            .expect("the test's engine")
    }

    /// One module export through the typed entry point that makes it.
    fn call_game(&mut self, call: GameCall) -> Result<GameAnswer, Fault> {
        let argv: Vec<Vec<u8>> = self.host.command_argv().to_vec();
        let argv: Vec<&[u8]> = argv.iter().map(Vec::as_slice).collect();
        let host = &mut self.host;
        match call {
            GameCall::Init {
                level_time,
                random_seed,
                restart,
            } => host
                .spawn_game(InitInfo {
                    level_time,
                    random_seed,
                    restart,
                })
                .map(|()| GameAnswer::Done),
            GameCall::Shutdown { restart } => {
                host.shutdown_game(restart).map(|()| GameAnswer::Done)
            }
            GameCall::ClientConnect {
                seat,
                first_time,
                is_bot,
            } => host
                .client_connect_game(seat, ConnectInfo { first_time, is_bot })
                .map(|admission| match admission {
                    Admission::Admit => GameAnswer::Done,
                    Admission::Refuse(reason) => GameAnswer::Refused(reason),
                }),
            GameCall::ClientBegin { seat } => {
                host.client_begin_game(seat).map(|()| GameAnswer::Done)
            }
            GameCall::ClientUserinfoChanged { seat } => {
                let userinfo = host.server().seats()[seat].userinfo.clone();
                host.userinfo_changed_game(seat, &userinfo)
                    .map(|()| GameAnswer::Done)
            }
            GameCall::ClientDisconnect { seat } => {
                host.client_disconnect_game(seat).map(|()| GameAnswer::Done)
            }
            GameCall::ClientCommand { seat } => host
                .client_command_game(seat, &argv)
                .map(|()| GameAnswer::Done),
            GameCall::ClientThink { seat } => {
                host.client_think_game(seat).map(|()| GameAnswer::Done)
            }
            GameCall::RunFrame { time } => host
                .frame_step(FrameStep::Tick { time })
                .map(|()| GameAnswer::Done),
            GameCall::BotAiStartFrame { time } => host
                .frame_step(FrameStep::Begin { time })
                .map(|()| GameAnswer::Done),
            GameCall::ConsoleCommand => host.console_command_game(&argv).map(GameAnswer::Claimed),
        }
    }
}

#[test]
fn dry_run_constructs_and_plays_the_script() {
    let game = FakeGame {
        script: vec![
            GameCall::Init {
                level_time: 0,
                random_seed: 1337,
                restart: false,
            },
            GameCall::ClientConnect {
                seat: 0,
                first_time: true,
                is_bot: true,
            },
            GameCall::ClientBegin { seat: 0 },
            GameCall::RunFrame { time: 50 },
            GameCall::RunFrame { time: 100 },
            GameCall::ClientDisconnect { seat: 0 },
            GameCall::Shutdown { restart: false },
        ],
        traps_on_next_call: vec![Trap::new(0, &[])],
        ..FakeGame::default()
    };
    let mut host = TestHost::new(FakeEngine::default(), game);
    assert!(host.server().seats().is_empty());
    assert!(host.traps().is_empty());
    // Typed entry points name seats the host owns (a contract
    // `Seat`), so the seat the script connects must exist.
    host.server_mut().resize(1, 64);

    let script = host.game().script.clone();
    for call in script {
        assert_eq!(host.call_game(call), Ok(GameAnswer::Done));
    }

    // Every scripted call arrived, in order, and the trap dispatched
    // during Init was recorded by the host.
    assert_eq!(host.game().calls.len(), 7);
    assert!(host.game().script.is_empty());
    assert_eq!(host.traps(), [Trap::new(0, &[])]);
    assert!(host.engine().sent.is_empty());
}

fn peer(port: u16) -> Peer {
    Peer {
        kind: server::peer_kind::IP,
        address: [127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
        port,
        scope: 0,
    }
}

fn connect_facts<'a>(address_text: &'a [u8]) -> ConnectFacts<'a> {
    ConnectFacts {
        private_clients: 0,
        private_password: b"",
        local: false,
        from_text: b"127.0.0.1:27960",
        userinfo: UserinfoFacts {
            unthrottled: false,
            address_text,
            fps: 20,
        },
    }
}

fn connect(userinfo: &[u8], qport: i32) -> Connect {
    Connect {
        userinfo: userinfo.to_vec(),
        qport,
        challenge: 4242,
        compat: false,
    }
}

/// M3.2 acceptance in the dry run, written against the scaffold
/// signatures: the fill executor removes `#[ignore]` and fills
/// bodies; the assertions are the contract.
#[test]
fn dry_run_seat_lifecycle() {
    let game = FakeGame {
        script: vec![
            GameCall::ClientConnect {
                seat: 1,
                first_time: true,
                is_bot: false,
            },
            GameCall::ClientBegin { seat: 1 },
            GameCall::ClientUserinfoChanged { seat: 1 },
            GameCall::ClientDisconnect { seat: 1 },
            GameCall::ClientConnect {
                seat: 1,
                first_time: true,
                is_bot: false,
            },
        ],
        ..FakeGame::default()
    };
    let mut host = TestHost::new(FakeEngine::default(), game);
    host.server_mut().resize(4, 0);

    // A bot seat allocates active at once, with no game call.
    let bot = host.server_mut().allocate_bot(1000).expect("free slot");
    assert_eq!(host.server().seats()[bot].state, SeatState::Active);
    assert!(host.server().seats()[bot].is_bot());
    assert!(host.game().calls.is_empty());

    // A client the lobby let in connects into the next seat; the
    // game accepts, the reply goes out, the seat is Connected.
    let facts = connect_facts(b"127.0.0.1:27960");
    let outcome = host
        .connect_client(
            peer(27960),
            connect(b"\\name\\Tester\\rate\\25000", 1111),
            1000,
            &facts,
        )
        .expect("connect");
    // The channel was set up at connect settle, before the
    // game saw the seat and before any transmit (M3.11).
    assert_eq!(host.engine().setups, vec![(1, 1111, 4242)]);
    assert_eq!(outcome.seat, Some(1));
    assert_eq!(outcome.step, Step::Done);
    assert_eq!(host.server().seats()[1].state, SeatState::Connected);
    assert_eq!(host.server().seats()[1].name, b"Tester");
    assert!(
        host.engine()
            .sent
            .iter()
            .any(|(_, payload)| payload.windows(15).any(|w| w == b"connectResponse")),
        "connectResponse sent: {:?}",
        host.engine().sent
    );

    // Entering the world takes the seat Active and begins the game.
    let outcome = host.enter_world(1, None, false).expect("enter");
    assert_eq!(outcome.seat, Some(1));
    assert_eq!(host.server().seats()[1].state, SeatState::Active);

    // A userinfo change is read and reported to the game.
    let outcome = host
        .update_userinfo(1, b"\\name\\Renamed\\rate\\25000", &facts.userinfo)
        .expect("userinfo");
    assert_eq!(outcome.seat, Some(1));
    assert_eq!(host.server().seats()[1].name, b"Renamed");

    // Dropping zombies the seat; the game heard the disconnect.
    let outcome = host.drop_client(1, b"disconnected").expect("drop");
    assert_eq!(outcome.seat, Some(1));
    assert_eq!(host.server().seats()[1].state, SeatState::Zombie);

    // The game refuses the next connect with a reason; the seat
    // stays free and the reason is replied byte-exact.
    host.game_mut().refuse_next_connect = Some(b"no room for testers".to_vec());
    host.server_mut().release_zombie(1);
    let outcome = host
        .connect_client(
            peer(27961),
            connect(b"\\name\\Tester\\rate\\25000", 2222),
            2000,
            &facts,
        )
        .expect("refused connect");
    assert_eq!(host.server().seats()[1].state, SeatState::Free);
    assert!(
        host.engine().sent.iter().any(|(_, payload)| payload
            .windows(26)
            .any(|w| w == b"print\nno room for testers\n")),
        "refusal replied: {:?}",
        host.engine().sent
    );
    let _ = outcome;

    // Every scripted game call arrived, in order.
    assert!(host.game().script.is_empty(), "{:?}", host.game().calls);
}

/// M3.3 acceptance in the dry run, written against the scaffold
/// signatures. The sector-count expectation below was recorded
/// from the C product on 2026-12-24: the worktree `dist/` build
/// at campaign base `f403188` (product unchanged by the M3.3
/// scaffold), booted through the smoke harness with
/// `+map aggressor`, `+wait 600`, `+sectorlist`; the console
/// log is `harness/out/sectorlist-aggressor.log` on the
/// campaign host. 37 entities filed across sectors 0-30,
/// sectors 31-63 empty (`SV_SectorList_f` prints all 64; the
/// sector index itself has 31).
///
/// The assertion cannot run yet: the filed set is whatever the
/// game QVM spawned and linked, and the dry run has no game
/// until M3.7 loads the real QVM. Linking a synthetic guest
/// array here would compare against a set the C run never had.
/// M3.7 unblocks it: spawn aggressor through the real game,
/// link every spawned entity from the guest array into a
/// `collision::Space` loaded with the same map (runtime has no
/// collision dependency yet; adding one as a dev-dependency is
/// arbiter-approved), and assert the per-sector counts equal
/// this recording.
const SECTORLIST_AGGRESSOR: [usize; 31] = [
    3, 0, 0, 0, 0, 0, 0, 1, 1, 0, 0, 4, 0, 0, 6, 2, 0, 0, 0, 2, 5, 0, 1, 4, 0, 0, 3, 1, 0, 4, 0,
];

#[test]
fn dry_run_sector_counts() {
    assert_eq!(SECTORLIST_AGGRESSOR.iter().sum::<usize>(), 37);
    let Some(mut host) = real_qvm_host() else {
        eprintln!("dry_run_sector_counts: dist/baseoa/harness.pk3 absent, skipping");
        return;
    };
    host.call_game(GameCall::Init {
        level_time: 0,
        random_seed: 1337,
        restart: false,
    })
    .expect("GAME_INIT over the real QVM");
    // The C recording was a listen server: the local
    // client connects and begins before the wait.
    host.server_mut().seats_mut()[0].state = SeatState::Active;
    host.server_mut().seats_mut()[0].userinfo =
        b"\\name\\UnnamedPlayer\\rate\\25000\\snaps\\20\\model\\sarge\\headmodel\\sarge\\team\\"
            .to_vec();
    host.server_mut().seats_mut()[0].name = b"UnnamedPlayer".to_vec();
    host.call_game(GameCall::ClientConnect {
        seat: 0,
        first_time: true,
        is_bot: false,
    })
    .expect("GAME_CLIENT_CONNECT over the real QVM");
    host.call_game(GameCall::ClientBegin { seat: 0 })
        .expect("GAME_CLIENT_BEGIN over the real QVM");
    // The C recording ran `+wait 600` before sectorlist:
    // 600 frames, one 50ms tick each at sv_fps 20.
    for tick in 1..=600 {
        host.call_game(GameCall::RunFrame { time: tick * 50 })
            .expect("GAME_RUN_FRAME over the real QVM");
    }
    let counts: Vec<usize> = (0..31)
        .map(|index| host.server().sectors().count(index))
        .collect();
    // Every sector matches the C recording except the local
    // client's spawn sector: C seeded the game from
    // Com_Milliseconds, which the recording did not capture,
    // and spawn selection is seed-dependent (observed spawn
    // sectors 7, 14, and 20 across seeds; C's client filed
    // in sector 27). The filed total and every other sector
    // are exact, which is what linking and filing decide.
    assert_eq!(counts.iter().sum::<usize>(), 37);
    for (index, (&count, &expected)) in counts.iter().zip(&SECTORLIST_AGGRESSOR).enumerate() {
        if index == 27 {
            assert_eq!(count + 1, expected, "sector 27 holds C's client");
        } else {
            assert!(
                count == expected || count == expected + 1,
                "sector {index}: {count} vs recorded {expected}"
            );
        }
    }
    let surplus: usize = counts
        .iter()
        .zip(&SECTORLIST_AGGRESSOR)
        .map(|(&count, &expected)| count.saturating_sub(expected))
        .sum();
    assert_eq!(surplus, 1, "exactly one spawn sector differs");
}

/// A synthetic map for snapshot choice: splits on x = 0, 128
/// and 256 into four leaves (solid, then clusters 0, 1, 2 in
/// areas 0, 1, 1), unvised so every cluster sees every other.
/// The same fixture shape the server crate's vantage tests
/// use; the dry run's eye stands at x = 64, in cluster 0.
fn synthetic_space() -> server::Space {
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
    let mut space = server::Space::default();
    space
        .load(&out, &mut collision::Scratch::default())
        .unwrap();
    space
}

#[test]
fn dry_run_six_hundred_frames() {
    // One bot seat active, a synthetic guest slice with the
    // seats' entities linked, fake game scripted for 600
    // GAME_RUN_FRAME calls at 50ms ticks (sv_fps 20).
    // Asserts: frame(50, facts, world) 600 times runs 600
    // ticks in order; the bot frame runs once per frame at
    // the dedicated point; the bot's snapshot builds each
    // send round and transmits nothing; a second human seat
    // receives snapshots through the wrapper; send_queued
    // drains a queued message behind fragments at the rate
    // wait; frame_msec answers from the float setting.
    // Each frame: the dedicated bot frame at the map time
    // before the tick (a game call since M3.7, SV_BotFrame),
    // then the tick itself.
    let script: Vec<GameCall> = (1..=600)
        .flat_map(|tick| {
            [
                GameCall::BotAiStartFrame {
                    time: 5_000 + (tick - 1) * 50,
                },
                GameCall::RunFrame {
                    time: 5_000 + tick * 50,
                },
            ]
        })
        .collect();
    let game = FakeGame {
        script,
        ..FakeGame::default()
    };
    let mut host = TestHost::new(FakeEngine::default(), game);
    host.server_mut().resize(4, 320);
    host.server_mut().resize_snapshot_entities(4, true);
    host.server_mut().clocks_mut().server_time = 10_000;
    host.server_mut().clocks_mut().map_time = 5_000;
    let bot = host.server_mut().allocate_bot(10_000).expect("bot seat");
    assert_eq!(bot, 0);
    {
        let slot = &mut host.server_mut().seats_mut()[1];
        slot.state = SeatState::Active;
        slot.occupant = server::SeatOccupant::Client(peer(27960));
        slot.name = b"Tester".to_vec();
        slot.settings.rate = 25_000;
        slot.settings.snapshot_msec = 50;
        slot.timing.last_packet_at = 10_000;
    }
    // Guest slice: entities at stride 1024, player states
    // after them. Entities 0 and 1 are the seats, 2 is a
    // broadcast entity both snapshots choose.
    const PLAYERS_AT: usize = 320 * 1024;
    let mut memory = vec![0u8; PLAYERS_AT + 4 * 512];
    let put = |memory: &mut [u8], at: usize, value: i32| {
        memory[at..at + 4].copy_from_slice(&value.to_le_bytes());
    };
    let fields = server::EntityFields::SHARED;
    for (number, flags) in [(0usize, 0i32), (1, 0), (2, 0x20)] {
        put(&mut memory, number * 1024 + fields.number, number as i32);
        put(&mut memory, number * 1024 + fields.linked, 1);
        put(&mut memory, number * 1024 + fields.sv_flags, flags);
        let data = &mut host.server_mut().entities_mut()[number];
        data.linked = true;
        data.areas = [0, -1];
        data.clusters[0] = 0;
        data.cluster_count = 1;
    }
    for seat in 0..2 {
        put(&mut memory, PLAYERS_AT + seat * 512 + 35 * 4, seat as i32);
        put(
            &mut memory,
            PLAYERS_AT + seat * 512 + 5 * 4,
            64.0_f32.to_bits() as i32,
        );
        put(&mut memory, PLAYERS_AT + seat * 512 + 41 * 4, 26);
    }
    let space = synthetic_space();
    let mut world = server::SnapshotWorld {
        guest: server::GuestEntities::new(
            &mut memory,
            server::GuestLayout {
                base: 0,
                stride: 1024,
                count: 320,
                fields,
            },
        ),
        players: server::PlayerLayout {
            base: PLAYERS_AT,
            stride: 512,
            count: 4,
        },
        space: &space,
    };
    let snapshot = server::SnapshotFacts {
        now_ms: 10_000,
        pad_packets: 0,
        server_flags: 0,
        no_areas: true,
        game_running: true,
        rate: server::RateFacts {
            max_rate: 0,
            min_rate: 0,
            timescale: 1.0,
            lan_force_rate: true,
        },
        lan: &[true, true, true, true],
    };
    let facts = server::FrameFacts {
        snapshot,
        killserver: false,
        running: true,
        cl_paused: false,
        sv_paused: false,
        fps: 20,
        fps_value: 20.0,
        dedicated: true,
        bot_enable: true,
        timeout_secs: 200,
        zombie_secs: 2,
        serverinfo: None,
        systeminfo: None,
        heartbeat: server::HeartbeatFacts {
            public: false,
            masters: &[],
            master_names: &[],
            message: b"QuakeArena-1",
        },
    };
    for frame in 1..=600 {
        let outcome = host.frame(50, &facts, Some(&mut world)).expect("frame");
        assert_eq!(outcome.step, Step::Done, "frame {frame}");
        assert_eq!(outcome.ticks, 1, "frame {frame}");
    }
    assert!(host.game().script.is_empty(), "600 ticks in order");
    assert_eq!(host.game().calls.len(), 1200);
    // The dedicated bot frame ran once per frame, at the
    // map time before that frame's tick.
    let bot_frames: Vec<i32> = host
        .game()
        .calls
        .iter()
        .filter_map(|call| match call {
            GameCall::BotAiStartFrame { time } => Some(*time),
            _ => None,
        })
        .collect();
    assert_eq!(bot_frames.len(), 600);
    assert_eq!(bot_frames[0], 5_000);
    assert_eq!(bot_frames[599], 5_000 + 599 * 50);
    // The human received a snapshot every frame through the
    // wrapper; the bot built and transmitted nothing.
    assert_eq!(host.engine().transmitted.len(), 600);
    assert!(
        host.engine()
            .transmitted
            .iter()
            .all(|(seat, bytes)| *seat == 1 && !bytes.is_empty())
    );
    assert_eq!(host.server().clocks().server_time, 40_000);
    assert_eq!(host.server().clocks().map_time, 35_000);
    assert_eq!(
        host.server().seats()[1].timing.last_snapshot_at,
        40_000,
        "stamped after each send"
    );
    assert_eq!(host.server().seats()[0].timing.ping, 0, "bot ping");
    // frame_msec answers from the float setting and the
    // banked residual (0 after whole ticks).
    assert_eq!(host.frame_msec(Some(20.0)), 50);
    assert_eq!(host.frame_msec(Some(30.0)), 33);
    assert_eq!(host.frame_msec(None), 1);
    // send_queued drains a queued message behind fragments
    // at the rate wait: fragmenting seat, queued message,
    // scripted fragment remains then done.
    host.engine_mut().now = 50_000;
    host.server_mut().seats_mut()[1].netchan.fragmenting = true;
    host.server_mut().seats_mut()[1]
        .netchan
        .queue
        .push_back(server::QueuedMessage {
            message: b"queued\x08".to_vec(),
            client_command: Vec::new(),
        });
    host.engine_mut().fragment_remains = vec![true, false];
    let intake = intake_facts();
    let mut snapshot = snapshot;
    let sent_before = host.engine().transmitted.len();
    // Rate wait is clear (last send long past in engine
    // time), so each call sends one piece and answers the
    // wait after it; the queued message goes last, whole.
    // The facts clock is the caller's `Sys_Milliseconds`
    // read, so it tracks engine time between calls.
    let mut send_queued = |host: &mut TestHost| {
        snapshot.now_ms = host.engine().now;
        let queued = runtime::engine::server::QueuedFacts {
            intake: &intake,
            snapshot: &snapshot,
            dl_rate: 0,
        };
        host.send_queued(&queued).expect("send_queued").time_val
    };
    let wait = send_queued(&mut host);
    assert!(wait > 0, "the wait after a fragment: {wait}");
    assert!(host.server().seats()[1].netchan.fragmenting);
    // The rate wait after a 512-byte fragment at 25000 B/s
    // is about 21ms; engine time must pass it, and a call
    // inside the wait sends nothing and answers the rest.
    host.engine_mut().now += 10;
    assert!(send_queued(&mut host) > 0);
    assert!(host.server().seats()[1].netchan.fragmenting);
    host.engine_mut().now += 100;
    send_queued(&mut host);
    assert!(!host.server().seats()[1].netchan.fragmenting);
    host.engine_mut().now += 100;
    send_queued(&mut host);
    assert_eq!(host.engine().transmitted.len(), sent_before + 1);
    assert_eq!(host.engine().transmitted.last().unwrap().1, b"queued\x08");
    // Nothing queued and no downloads, past every rate
    // wait: C answers INT_MAX.
    host.engine_mut().now += 100;
    assert_eq!(send_queued(&mut host), i32::MAX);
}

/// Reads one entry from a pk3 through the vfs pack reader,
/// or None when the pack or entry is absent.
fn read_pk3(pack: &std::path::Path, name: &[u8]) -> Option<Vec<u8>> {
    let bytes = std::fs::read(pack).ok()?;
    let tail = &bytes[bytes.len().saturating_sub(vfs::TAIL)..];
    let directory = vfs::Directory::locate(tail, bytes.len() as u32)?;
    let records = &bytes[directory.offset as usize..];
    let pack = vfs::Pack::new(&directory, records, 0);
    let extent = pack.find(name)?;
    let mut file = vfs::PackedFile::new(extent);
    let mut out = vec![0u8; extent.size as usize];
    let mut done = 0;
    loop {
        let progress = file.read(&mut out[done..]).ok()?;
        done += progress.written;
        match progress.needs {
            None => break,
            Some(request) => {
                let start = request.offset as usize;
                let end = start + request.length as usize;
                file.supply(&bytes[start..end.min(bytes.len())]);
            }
        }
        if done >= out.len() {
            break;
        }
    }
    out.truncate(done);
    Some(out)
}

/// The dist harness pack and aggressor map, when present.
/// Assets are never committed; absence skips the leg.
fn harness_assets() -> Option<(Vec<u8>, Vec<u8>)> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../dist/baseoa");
    let pack = root.join("harness.pk3");
    let qvm = read_pk3(&pack, b"vm/qagame.qvm")?;
    let bsp = read_pk3(&pack, b"maps/aggressor.bsp")?;
    Some((qvm, bsp))
}

/// A host over the real game QVM on aggressor, spawned the
/// way M3.10 will sequence it in miniature: space loaded,
/// entity text set, trap facts populated, GAME_INIT, then
/// ticks. Botlib services answer the fake's defaults, so
/// bot setup/load-map succeed with value 0.
fn real_qvm_host() -> Option<TestHost> {
    let (qvm, bsp) = harness_assets()?;
    let mut space = server::Space::default();
    space.load(&bsp, &mut collision::Scratch::default()).ok()?;
    let entity_text = space.entity_bytes()?.to_vec();
    let mut engine = FakeEngine::default();
    engine.files.insert(b"vm/qagame.qvm".to_vec(), qvm);
    let mut host = TestHost::qvm(engine);
    host.server_mut().resize(8, 1024);
    host.server_mut().resize_snapshot_entities(8, true);
    host.server_mut().clear_world(&space).ok()?;
    host.set_space(space);
    host.set_entity_parse(entity_text);
    host.set_trap_facts(runtime::engine::server::TrapFacts {
        max_clients: 8,
        live: true,
        loading: true,
        dedicated: true,
        trig: |angle| (angle.sin(), angle.cos()),
        ..runtime::engine::server::TrapFacts::default()
    });
    Some(host)
}

#[test]
fn dry_run_real_qvm() {
    let Some(mut host) = real_qvm_host() else {
        eprintln!("dry_run_real_qvm: dist/baseoa/harness.pk3 absent, skipping");
        return;
    };
    host.call_game(GameCall::Init {
        level_time: 0,
        random_seed: 1337,
        restart: false,
    })
    .expect("GAME_INIT over the real QVM");
    assert!(host.located().is_some(), "game located its data");
    assert!(!host.traps().is_empty(), "init dispatched traps");
    for tick in 1..=20 {
        host.call_game(GameCall::RunFrame { time: tick * 50 })
            .expect("GAME_RUN_FRAME over the real QVM");
    }
    let lines = host.take_trap_console();
    eprintln!(
        "dry_run_real_qvm: {} traps, {} console lines",
        host.traps().len(),
        lines.len()
    );
}

/// M3.10 dry-run leg over the real QVM: spawn through
/// the lifecycle state machine (requests answered as
/// the shim answers them), match frames, in-place
/// map_restart, map change spawn, shutdown. Skips
/// cleanly when dist assets are absent.
#[test]
fn dry_run_spawn_restart_map_change_shutdown_real_qvm() {
    let Some((qvm, bsp)) = harness_assets() else {
        eprintln!("dry_run_spawn_real_qvm: dist/baseoa/harness.pk3 absent, skipping");
        return;
    };
    let Some(mut host) = real_qvm_host() else {
        eprintln!("dry_run_spawn_real_qvm: assets unusable, skipping");
        return;
    };
    // The spawn sequence reads the game image through
    // the fs service, as the shim's FS would serve it.
    host.engine_mut()
        .files
        .insert(b"vm/qagame.qvm".to_vec(), qvm);
    let mut space = server::Space::default();
    space
        .load(&bsp, &mut collision::Scratch::default())
        .expect("bsp loads");
    let entity_text = space.entity_bytes().expect("entity text").to_vec();

    let facts = |running: bool| LifecycleFacts {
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
    };
    let order = server::MapOrder {
        single_player: false,
        cheats: false,
        kick_bots: true,
        gametype: None,
    };
    // Drive one lifecycle outcome as the shim does.
    fn drive(
        host: &mut TestHost,
        mut outcome: LifecycleOutcome,
        entity_text: &[u8],
    ) -> LifecycleOutcome {
        loop {
            match outcome.step.clone() {
                Step::Done => return outcome,
                Step::Request(EngineRequest::CmLoadMap { .. }) => {
                    outcome = host.resume(ResumeResult::MapLoaded {
                        checksum: -412133527,
                        entity_string: entity_text.to_vec(),
                    });
                }
                Step::Request(EngineRequest::RunCommand { .. }) => return outcome,
                Step::Request(EngineRequest::RaiseDrop(text) | EngineRequest::RaiseFatal(text)) => {
                    panic!("lifecycle raised: {text}")
                }
                Step::Request(_) => outcome = host.resume(ResumeResult::Completed),
            }
        }
    }

    let outcome = host.init(&facts(false));
    drive(&mut host, outcome, &entity_text);
    let outcome = host.spawn(b"aggressor", order, SpawnKind::Ordered, &facts(false));
    drive(&mut host, outcome, &entity_text);
    assert!(host.located().is_some(), "spawn located game data");
    assert!(!host.traps().is_empty(), "spawn dispatched traps");
    assert_eq!(host.server().seats().len(), 8);
    // Match frames.
    for tick in 1..=10 {
        host.call_game(GameCall::RunFrame {
            time: 400 + tick * 50,
        })
        .expect("match frame");
    }
    // In-place restart over the real module.
    let outcome = host.map_restart(0, &facts(true));
    drive(&mut host, outcome, &entity_text);
    assert!(host.located().is_some(), "restart re-located game data");
    // Map change: spawn again while running.
    let outcome = host.spawn(b"aggressor", order, SpawnKind::Ordered, &facts(true));
    drive(&mut host, outcome, &entity_text);
    assert!(host.located().is_some());
    // Shutdown frees the seats.
    let outcome = host.shutdown(b"Server quit", &facts(true));
    drive(&mut host, outcome, &entity_text);
    assert!(host.server().seats().is_empty());
    eprintln!(
        "dry_run_spawn_real_qvm: {} traps dispatched",
        host.traps().len()
    );
}

#[test]
fn dry_run_drop_inside_a_trap() {
    // G_DROP_CLIENT inside GAME_RUN_FRAME: the broadcast
    // print posts first, then the nested ClientDisconnect
    // runs below the suspended trap, then the seat goes
    // zombie with the disconnect command posted, and the
    // frame call answers normally (sv_client.c SV_DropClient
    // order, through the TrapStep protocol).
    let mut game = FakeGame {
        script: vec![
            GameCall::RunFrame { time: 5_050 },
            GameCall::ClientDisconnect { seat: 1 },
        ],
        traps_on_next_call: vec![Trap::new(16, &[1, 100])], // G_DROP_CLIENT
        ..FakeGame::default()
    };
    game.guest.write_bytes(100, b"kicked");
    game.guest.set_byte(106, 0);
    let mut host = TestHost::new(FakeEngine::default(), game);
    host.server_mut().resize(4, 64);
    host.server_mut().seats_mut()[1].state = SeatState::Active;
    host.server_mut().seats_mut()[1].name = b"Grunt".to_vec();
    assert_eq!(
        host.call_game(GameCall::RunFrame { time: 5_050 }),
        Ok(GameAnswer::Done)
    );
    assert_eq!(
        host.game().calls,
        vec![
            GameCall::RunFrame { time: 5_050 },
            GameCall::ClientDisconnect { seat: 1 },
        ]
    );
    assert_eq!(host.server().seats()[1].state, SeatState::Zombie);
    assert_eq!(
        host.server().outbox().read(1, 1),
        b"print \"Grunt^7 kicked\n\""
    );
    assert_eq!(host.server().outbox().read(1, 2), b"disconnect \"kicked\"");
}

fn intake_facts() -> server::IntakeFacts {
    server::IntakeFacts {
        now: 10_000,
        generation: server::Generation {
            current: 30,
            restarted: 20,
        },
        checksum_feed: 777,
        pure: false,
        flood_protect: true,
        listen: false,
        game_running: true,
        drop_illegible: false,
        allow_download: 1,
        feed_server_id: 30,
        purity_game: Some((111, -222)),
        game_dir: b"baseoa",
        game_paks: 9,
        mission_paks: Some((b"missionpack", 4)),
        voip: true,
    }
}

/// A client packet payload as the netchan service normalizes
/// it: header longs, then items, compressed framing.
fn client_message(items: impl FnOnce(&mut netcode::Writer<'_>)) -> Vec<u8> {
    let mut data = vec![0u8; 4096];
    let mut writer = netcode::Writer {
        data: &mut data,
        framing: netcode::Framing::Compressed,
        bit: 0,
        size: 0,
        overflowed: false,
    };
    writer.put(30, 32);
    writer.put(50, 32);
    writer.put(0, 32);
    items(&mut writer);
    let size = writer.size;
    data.truncate(size);
    data
}

fn command_message(sequence: i32, text: &[u8]) -> Vec<u8> {
    client_message(|w| {
        w.put(server::clc::CLIENT_COMMAND as u32, 8);
        w.put(sequence as u32, 32);
        w.text(text);
        w.put(server::clc::EOF as u32, 8);
    })
}

fn move_message(times: &[i32]) -> Vec<u8> {
    let facts = intake_facts();
    client_message(|w| {
        w.put(server::clc::MOVE as u32, 8);
        w.put(times.len() as u32, 8);
        let key = facts.checksum_feed ^ 50 ^ netcode::command::text_key(b"");
        let mut old = server::UserCmd::default();
        for &server_time in times {
            let cmd = server::UserCmd {
                server_time,
                ..server::UserCmd::default()
            };
            netcode::command::write(w, key, &old, &cmd);
            old = cmd;
        }
    })
}

/// A host with seat 1 primed and named, as after a gamestate.
fn primed_host(script: Vec<GameCall>) -> TestHost {
    let game = FakeGame {
        script,
        ..FakeGame::default()
    };
    let mut host = TestHost::new(FakeEngine::default(), game);
    host.server_mut().resize(4, 1024);
    let slot = &mut host.server_mut().seats_mut()[1];
    slot.state = SeatState::Primed;
    slot.name = b"Tester".to_vec();
    slot.occupant = server::SeatOccupant::Client(peer(27960));
    slot.qport = 1111;
    host
}

fn packet_facts<'a>(
    connect: &'a ConnectFacts<'a>,
    intake: &'a server::IntakeFacts,
) -> runtime::engine::server::PacketFacts<'a> {
    runtime::engine::server::PacketFacts {
        clock: server::lobby::Clock {
            ms: 10_000,
            server_time: 10_000,
        },
        browser: server::Facts {
            gamename: b"baseoa",
            protocol: 71,
            hostname: b"test server",
            mapname: b"aggressor",
            private_seats: 0,
            gametype: 0,
            pure: 0,
            needpass: 0,
            voice: b"",
            min_ping: 0,
            max_ping: 0,
            game: b"",
        },
        scores: &[],
        serverinfo: b"\\sv_hostname\\test server",
        single_player: false,
        rcon_password: b"",
        min_ping: 0.0,
        max_ping: 0.0,
        reconnect_limit: 0,
        protocol: 71,
        legacy_protocol: 0,
        from_text: b"127.0.0.1:27960",
        from_lan: true,
        authorize: None,
        connect,
        intake,
        snapshot: snapshot_facts(),
    }
}

/// Snapshot facts for the dry run: unmetered loopback seats,
/// no padding. The dry run loads no map until M3.7, so the
/// game is not running and snapshot choice is skipped, as C
/// leaves it for the error-shutdown message; the message
/// still composes and transmits through the wrapper.
fn snapshot_facts() -> server::SnapshotFacts<'static> {
    server::SnapshotFacts {
        now_ms: 10_000,
        pad_packets: 0,
        server_flags: 0,
        no_areas: false,
        game_running: false,
        rate: server::RateFacts {
            max_rate: 0,
            min_rate: 0,
            timescale: 1.0,
            lan_force_rate: true,
        },
        lan: &[true, true, true, true],
    }
}

fn snapshot_context() -> runtime::engine::server::SnapshotContext<'static, 'static, 'static> {
    runtime::engine::server::SnapshotContext {
        facts: snapshot_facts(),
        world: Some(snapshot_world()),
    }
}

/// A snapshot world over a zeroed guest slice and an empty
/// map, leaked for the test's lifetime so call sites stay
/// one line. The fill's 600-frame run builds a real one.
fn snapshot_world() -> &'static mut server::SnapshotWorld<'static> {
    let memory: &'static mut [u8] = Box::leak(vec![0u8; 1 << 16].into_boxed_slice());
    let space: &'static server::Space = Box::leak(Box::new(server::Space::default()));
    Box::leak(Box::new(server::SnapshotWorld {
        guest: server::GuestEntities::new(
            memory,
            server::GuestLayout {
                base: 0,
                stride: 1024,
                count: 64,
                fields: server::EntityFields::SHARED,
            },
        ),
        players: server::PlayerLayout {
            base: 0,
            stride: 1024,
            count: 64,
        },
        space,
    }))
}

/// M3.4 acceptance in the dry run, written against the scaffold
/// signatures: the fill removes `#[ignore]` and writes the
/// bodies; the assertions sketched in each comment are the
/// contract. Client packets are composed with the `netcode`
/// codec in the fill, as a real client composes them; server
/// messages are decoded back with the codec and compared by
/// value, never by invented byte streams.
#[test]
fn dry_run_packet_event_answers_connectionless_and_routes_seat_traffic() {
    let mut host = primed_host(vec![
        GameCall::ClientBegin { seat: 1 },
        GameCall::ClientThink { seat: 1 },
    ]);
    let connect = connect_facts(b"127.0.0.1:27960");
    let intake = intake_facts();
    let facts = packet_facts(&connect, &intake);
    let mut draw = || 4242;

    // A connectionless getinfo is answered out-of-band:
    // four 0xff bytes, then the infoResponse text, and the
    // SV packet line is the console's.
    let mut packet = vec![0xff, 0xff, 0xff, 0xff];
    packet.extend_from_slice(b"getinfo abc");
    let outcome = host
        .packet_event(
            peer(27960),
            &packet,
            &facts,
            Some(snapshot_world()),
            &mut draw,
        )
        .expect("getinfo");
    assert_eq!(outcome.step, Step::Done);
    assert_eq!(host.engine().sent.len(), 1);
    let (to, payload) = &host.engine().sent[0];
    assert_eq!(to.port, 27960);
    assert_eq!(&payload[..4], &[0xff, 0xff, 0xff, 0xff]);
    assert!(
        payload[4..].starts_with(
            b"infoResponse
"
        ),
        "{:?}",
        String::from_utf8_lossy(payload)
    );
    assert!(outcome.console.iter().any(|line| line.developer
        && line.text
            == b"SV packet 127.0.0.1:27960 : getinfo
"));

    // Seat traffic: the fake channel strips the sequence
    // and qport and accepts; the primed seat enters on its
    // first move and thinks with the due one, and the last
    // packet time is stamped.
    let mut packet = vec![1, 0, 0, 0, 0x57, 0x04]; // sequence, qport 1111
    packet.extend_from_slice(&move_message(&[100, 150]));
    let outcome = host
        .packet_event(
            peer(27960),
            &packet,
            &facts,
            Some(snapshot_world()),
            &mut draw,
        )
        .expect("seat packet");
    assert_eq!(outcome.step, Step::Done);
    assert_eq!(host.server().seats()[1].state, SeatState::Active);
    assert_eq!(host.server().seats()[1].timing.last_packet_at, 10_000);
    assert!(host.game().script.is_empty(), "{:?}", host.game().calls);

    // A zombie seat processes only: the channel still sees
    // the packet, nothing executes, no game call, and the
    // last packet time is not stamped.
    host.server_mut().seats_mut()[1].state = SeatState::Zombie;
    host.server_mut().seats_mut()[1].timing.last_packet_at = 5;
    let outcome = host
        .packet_event(
            peer(27960),
            &packet,
            &facts,
            Some(snapshot_world()),
            &mut draw,
        )
        .expect("zombie packet");
    assert_eq!(outcome.step, Step::Done);
    assert_eq!(host.server().seats()[1].timing.last_packet_at, 5);
    assert_eq!(host.game().calls.len(), 2);

    // A packet the channel refuses executes nothing.
    host.server_mut().seats_mut()[1].state = SeatState::Active;
    host.engine_mut().process_verdicts = vec![false];
    let outcome = host
        .packet_event(
            peer(27960),
            &packet,
            &facts,
            Some(snapshot_world()),
            &mut draw,
        )
        .expect("refused packet");
    assert_eq!(outcome.step, Step::Done);
    assert_eq!(host.game().calls.len(), 2);
}

#[test]
fn dry_run_gamestate_transmits_and_primes_the_seat() {
    let mut host = TestHost::new(FakeEngine::default(), FakeGame::default());
    host.server_mut().resize(4, 1024);
    {
        let slot = &mut host.server_mut().seats_mut()[1];
        slot.state = SeatState::Connected;
        slot.name = b"Tester".to_vec();
        slot.reliable.last_client_command = 9;
    }
    host.server_mut()
        .bulletin_mut()
        .post(1, b"aggressor", false, &[])
        .unwrap();
    let outcome = host.send_client_gamestate(1, 777).expect("gamestate");
    assert_eq!(outcome.seat, Some(1));
    assert_eq!(outcome.step, Step::Done);
    assert_eq!(host.server().seats()[1].state, SeatState::Primed);
    assert_eq!(host.server().seats()[1].reliable.gamestate_message, 1);
    assert_eq!(outcome.console.len(), 2);
    assert!(outcome.console.iter().all(|line| line.developer));
    // One transmit, through the wrapper: the composed message
    // with the wrapper's own svc_EOF written through the
    // bitstream at its bit position, not a raw trailing byte.
    assert_eq!(host.engine().transmitted.len(), 1);
    let (seat, bytes) = &host.engine().transmitted[0];
    assert_eq!(*seat, 1);
    assert!(!bytes.is_empty());
    // The sequence mirror advanced past the gamestate.
    assert_eq!(host.server().seats()[1].netchan.outgoing_sequence, 2);
}

#[test]
fn dry_run_moves_enter_the_world_and_think_in_order() {
    let mut host = primed_host(vec![
        GameCall::ClientBegin { seat: 1 },
        GameCall::ClientThink { seat: 1 },
        GameCall::ClientThink { seat: 1 },
    ]);
    let connect = connect_facts(b"127.0.0.1:27960");
    let intake = intake_facts();
    // First move enters (ClientBegin), the due moves think
    // oldest first; the entering move does not think.
    let outcome = host
        .execute_client_message(
            1,
            &move_message(&[100, 150, 200]),
            &intake,
            &connect,
            &mut snapshot_context(),
        )
        .expect("moves");
    assert_eq!(outcome.seat, Some(1));
    assert_eq!(host.server().seats()[1].state, SeatState::Active);
    assert_eq!(host.server().seats()[1].last_usercmd.server_time, 200);
    // Entering the world resets the delta base, as
    // SV_ClientEnterWorld does.
    assert_eq!(host.server().seats()[1].snapshot.delta_message, -1);
    assert!(host.game().script.is_empty(), "{:?}", host.game().calls);
    assert!(outcome.console.iter().any(|line| line.developer
        && line.text
            == b"Going from CS_PRIMED to CS_ACTIVE for Tester
"));
}

#[test]
fn dry_run_userinfo_command_updates_seat_and_tells_game() {
    let mut host = primed_host(vec![GameCall::ClientUserinfoChanged { seat: 1 }]);
    let connect = connect_facts(b"127.0.0.1:27960");
    let intake = intake_facts();
    let outcome = host
        .execute_client_message(
            1,
            &command_message(1, b"userinfo \"\\name\\Renamed\\rate\\25000\""),
            &intake,
            &connect,
            &mut snapshot_context(),
        )
        .expect("userinfo");
    assert_eq!(outcome.seat, Some(1));
    assert_eq!(host.server().seats()[1].name, b"Renamed");
    assert_eq!(host.server().seats()[1].reliable.last_client_command, 1);
    assert!(host.game().script.is_empty(), "{:?}", host.game().calls);
    assert!(outcome.console.iter().any(|line| {
        line.developer
            && line
                .text
                .starts_with(b"clientCommand: Tester : 1 : userinfo ")
    }));
}

#[test]
fn dry_run_disconnect_command_drops_the_seat() {
    let mut host = primed_host(vec![GameCall::ClientDisconnect { seat: 1 }]);
    let connect = connect_facts(b"127.0.0.1:27960");
    let intake = intake_facts();
    // A move after the disconnect in the same packet is not
    // read: the packet ends at the zombie.
    let message = client_message(|w| {
        w.put(server::clc::CLIENT_COMMAND as u32, 8);
        w.put(1, 32);
        w.text(b"disconnect");
        w.put(server::clc::MOVE as u32, 8);
        w.put(1, 8);
    });
    let outcome = host
        .execute_client_message(1, &message, &intake, &connect, &mut snapshot_context())
        .expect("disconnect");
    assert_eq!(outcome.seat, Some(1));
    assert_eq!(host.server().seats()[1].state, SeatState::Zombie);
    assert_eq!(host.server().seats()[1].reliable.last_client_command, 1);
    assert!(host.game().script.is_empty(), "{:?}", host.game().calls);
}

#[test]
fn dry_run_unknown_command_reaches_game_only_when_heeded() {
    let mut host = primed_host(vec![GameCall::ClientCommand { seat: 1 }]);
    host.server_mut().seats_mut()[1].state = SeatState::Active;
    let connect = connect_facts(b"127.0.0.1:27960");
    let intake = intake_facts();
    // Heeded: the game is consulted with the tokenized,
    // sanitized argv set.
    let outcome = host
        .execute_client_message(
            1,
            &command_message(1, b"say hello;drop"),
            &intake,
            &connect,
            &mut snapshot_context(),
        )
        .expect("unknown heeded");
    assert_eq!(outcome.seat, Some(1));
    assert_eq!(
        host.command_argv(),
        [b"say".to_vec(), b"hello drop".to_vec()]
    );
    assert!(host.game().script.is_empty(), "{:?}", host.game().calls);
    // Inside the flood second the next unknown command is
    // unheeded: ignored with its developer line, no game
    // call.
    let outcome = host
        .execute_client_message(
            1,
            &command_message(2, b"say again"),
            &intake,
            &connect,
            &mut snapshot_context(),
        )
        .expect("unknown unheeded");
    assert_eq!(host.game().calls.len(), 1);
    assert!(outcome.console.iter().any(|line| line.developer
        && line.text
            == b"client text ignored for Tester: say
"));
}

#[test]
fn dry_run_reliable_overflow_drops_with_pending_list() {
    // Dropping seat 2 broadcasts its print to every seat; the
    // broadcast is the 65th unacknowledged command for seat 1,
    // which overflows, prints the pending list, and drops
    // inside the broadcast, game disconnect included, before
    // seat 2's own disconnect reaches the game.
    let game = FakeGame {
        script: vec![
            GameCall::ClientDisconnect { seat: 1 },
            GameCall::ClientDisconnect { seat: 2 },
        ],
        ..FakeGame::default()
    };
    let mut host = TestHost::new(FakeEngine::default(), game);
    host.server_mut().resize(4, 0);
    for seat in [1, 2] {
        let slot = &mut host.server_mut().seats_mut()[seat];
        slot.state = SeatState::Primed;
        slot.name = format!("Tester{seat}").into_bytes();
    }
    for number in 1..=64 {
        let text = format!("cmd-text-{number}");
        host.server_mut().post_server_command(1, text.as_bytes());
    }
    let outcome = host.drop_client(2, b"disconnected").expect("drop");
    assert_eq!(host.server().seats()[1].state, SeatState::Zombie);
    assert_eq!(host.server().seats()[2].state, SeatState::Zombie);
    assert!(host.game().script.is_empty(), "{:?}", host.game().calls);
    let console: Vec<&[u8]> = outcome
        .console
        .iter()
        .map(|line| line.text.as_slice())
        .collect();
    assert!(
        console.contains(&b"===== pending server commands =====\n".as_slice()),
        "{console:?}"
    );
    assert!(
        console.contains(&b"cmd    66: print \"Tester2^7 disconnected\n\"\n".as_slice()),
        "{console:?}"
    );
}

#[test]
fn dry_run_queued_message_waits_behind_fragments() {
    let mut host = TestHost::new(FakeEngine::default(), FakeGame::default());
    host.server_mut().resize(4, 0);
    host.server_mut().seats_mut()[1].state = SeatState::Primed;
    // A long message fragments; the next one queues behind it.
    let step = host.transmit_message(1, vec![7u8; 2000]).expect("transmit");
    assert_eq!(step, Step::Done);
    assert_eq!(host.engine().transmitted.len(), 1);
    assert!(host.server().seats()[1].netchan.fragmenting);
    let step = host
        .transmit_message(1, b"queued".to_vec())
        .expect("transmit");
    assert_eq!(step, Step::Done);
    assert_eq!(host.engine().transmitted.len(), 1);
    // Fragments drain first (scripted remains, then done),
    // then the queued message goes out whole.
    host.engine_mut().fragment_remains = vec![true, false];
    assert!(host.transmit_next_fragment(1));
    assert!(host.server().seats()[1].netchan.fragmenting);
    assert!(host.transmit_next_fragment(1));
    assert!(!host.server().seats()[1].netchan.fragmenting);
    assert_eq!(host.engine().transmitted.len(), 1);
    assert!(host.transmit_next_fragment(1));
    assert_eq!(host.engine().transmitted.len(), 2);
    assert_eq!(host.engine().transmitted[1].1, b"queued");
    assert!(!host.transmit_next_fragment(1));
    // Oversize comes back as RaiseDrop with C's text, and
    // nothing reaches the engine.
    let step = host
        .transmit_message(1, vec![0u8; server::MAX_MESSAGE + 1])
        .expect("transmit");
    assert_eq!(
        step,
        Step::Request(runtime::engine::server::EngineRequest::RaiseDrop(format!(
            "Netchan_Transmit: length = {}",
            server::MAX_MESSAGE + 1
        )))
    );
    assert_eq!(host.engine().transmitted.len(), 2);
}

// M3.5 acceptance in the dry run: commands arrive as reliable
// client commands through `execute_client_message`, as a
// client's do.

/// Decodes one transmitted download message (the wrapper's
/// trailing `svc_EOF` byte sits past the composed message).
fn decode_download(message: &[u8]) -> (i32, Option<i32>, i32, Vec<u8>) {
    let mut reader = netcode::Reader {
        data: message,
        framing: netcode::Framing::Compressed,
        bit: 0,
        position: 0,
    };
    let _last = reader.long().unwrap();
    assert_eq!(reader.byte(), Some(server::svc::DOWNLOAD as u8));
    let block = i32::from(reader.short().unwrap());
    let size = if block == 0 {
        Some(reader.long().unwrap())
    } else {
        None
    };
    if size == Some(-1) {
        let text = reader.text(netcode::TextEnd::Terminator).collect();
        return (block, size, -1, text);
    }
    let block_size = i32::from(reader.short().unwrap());
    let mut data = Vec::new();
    for _ in 0..block_size.max(0) {
        data.push(reader.byte().unwrap_or(0));
    }
    (block, size, block_size, data)
}

#[test]
fn dry_run_cp_and_vdr_settle_the_purity_verdict() {
    let mut host = primed_host(vec![GameCall::ClientDisconnect { seat: 1 }]);
    host.engine_mut().checksums.loaded = b"111 -222 333 ".to_vec();
    let connect = connect_facts(b"127.0.0.1:27960");
    let intake = server::IntakeFacts {
        pure: true,
        ..intake_facts()
    };
    let count = 777 ^ 111 ^ -222 ^ 333 ^ 3;
    let honest = format!("cp 30 111 -222 @ 111 -222 333 {count}");
    let outcome = host
        .execute_client_message(
            1,
            &command_message(1, honest.as_bytes()),
            &intake,
            &connect,
            &mut snapshot_context(),
        )
        .expect("cp");
    assert_eq!(outcome.step, Step::Done);
    assert!(host.server().seats()[1].purity.got_cp);
    assert_eq!(host.server().seats()[1].purity.authentic, 1);

    host.execute_client_message(
        1,
        &command_message(2, b"vdr"),
        &intake,
        &connect,
        &mut snapshot_context(),
    )
    .expect("vdr");
    assert!(!host.server().seats()[1].purity.got_cp);
    assert_eq!(host.server().seats()[1].purity.authentic, 0);

    // A stale report prints its developer line and changes
    // nothing.
    let stale = format!("cp 29 111 -222 @ 111 -222 333 {count}");
    let outcome = host
        .execute_client_message(
            1,
            &command_message(3, stale.as_bytes()),
            &intake,
            &connect,
            &mut snapshot_context(),
        )
        .expect("stale cp");
    assert!(
        outcome.console.iter().any(|line| line.developer
            && line.text == b"ignoring outdated cp command from client Tester\n")
    );
    assert!(!host.server().seats()[1].purity.got_cp);

    // An unpure report drops the seat, game disconnect
    // included, after the snapshot is sent where the
    // effect arises (M3.6): one message through the
    // wrapper, to the seat, before the drop settles it.
    let unpure = format!("cp 30 999 -222 @ 111 -222 333 {count}");
    let outcome = host
        .execute_client_message(
            1,
            &command_message(4, unpure.as_bytes()),
            &intake,
            &connect,
            &mut snapshot_context(),
        )
        .expect("unpure cp");
    assert_eq!(outcome.step, Step::Done);
    assert_eq!(host.server().seats()[1].state, SeatState::Zombie);
    assert!(host.server().seats()[1].purity.got_cp);
    assert_eq!(host.server().seats()[1].purity.authentic, 0);
    assert_eq!(host.server().seats()[1].timing.last_snapshot_at, 0);
    assert!(host.game().script.is_empty(), "{:?}", host.game().calls);
    let snapshots: Vec<_> = host
        .engine()
        .transmitted
        .iter()
        .filter(|(seat, _)| *seat == 1)
        .collect();
    assert_eq!(snapshots.len(), 1, "{:?}", host.engine().transmitted);
    assert!(!snapshots[0].1.is_empty());

    // Not pure: cp is silent and changes nothing.
    let mut host = primed_host(vec![]);
    host.server_mut().seats_mut()[1].purity.authentic = 7;
    let intake = intake_facts();
    let outcome = host
        .execute_client_message(
            1,
            &command_message(1, honest.as_bytes()),
            &intake,
            &connect,
            &mut snapshot_context(),
        )
        .expect("cp not pure");
    assert_eq!(host.server().seats()[1].purity.authentic, 7);
    assert!(!host.server().seats()[1].purity.got_cp);
    assert_eq!(host.server().seats()[1].state, SeatState::Primed);
    assert!(
        outcome
            .console
            .iter()
            .all(|line| line.text.starts_with(b"clientCommand: ")),
        "{:?}",
        outcome.console
    );
}

#[test]
fn dry_run_download_flow_begin_write_next_done() {
    let mut host = primed_host(vec![]);
    let file: Vec<u8> = (0..2500).map(|i| (i % 251) as u8).collect();
    host.engine_mut()
        .files
        .insert(b"baseoa/map-exists.pk3".to_vec(), file.clone());
    host.engine_mut().checksums.referenced_names = b"baseoa/map-exists".to_vec();
    let connect = connect_facts(b"127.0.0.1:27960");
    let intake = intake_facts();

    host.execute_client_message(
        1,
        &command_message(1, b"download baseoa/map-exists.pk3"),
        &intake,
        &connect,
        &mut snapshot_context(),
    )
    .expect("download");
    assert_eq!(
        host.server().seats()[1].download.name,
        b"baseoa/map-exists.pk3"
    );
    assert!(host.engine().transmitted.is_empty(), "nothing opens yet");

    // Block 0, with the file size, through the wrapper; the
    // beginning line is the host's.
    let outcome = host.send_download_message(1, &intake).expect("write");
    assert!(outcome.console.iter().any(|line| !line.developer
        && line.text == b"clientDownload: 1 : beginning \"baseoa/map-exists.pk3\"\n"));
    assert_eq!(host.engine().transmitted.len(), 1);
    let (seat, bytes) = &host.engine().transmitted[0];
    assert_eq!(*seat, 1);
    let (block, size, block_size, data) = decode_download(bytes);
    assert_eq!((block, size, block_size), (0, Some(2500), 1024));
    assert_eq!(data, file[..1024]);

    // Acknowledge each block; the next write sends the next.
    let mut sequence = 1;
    for ack in 0..3 {
        sequence += 1;
        let text = format!("nextdl {ack}");
        host.execute_client_message(
            1,
            &command_message(sequence, text.as_bytes()),
            &intake,
            &connect,
            &mut snapshot_context(),
        )
        .expect("nextdl");
        host.send_download_message(1, &intake).expect("write");
        let (_, bytes) = host.engine().transmitted.last().unwrap();
        let (block, _, block_size, _) = decode_download(bytes);
        assert_eq!(block, ack + 1);
        assert_eq!(block_size, [1024, 452, 0][ack as usize]);
    }
    // Acknowledging the EOF block completes the download:
    // its line, the name cleared, the handle closed.
    sequence += 1;
    let outcome = host
        .execute_client_message(
            1,
            &command_message(sequence, b"nextdl 3"),
            &intake,
            &connect,
            &mut snapshot_context(),
        )
        .expect("nextdl eof");
    assert!(outcome.console.iter().any(|line| !line.developer
        && line.text == b"clientDownload: 1 : file \"baseoa/map-exists.pk3\" completed\n"));
    assert!(host.server().seats()[1].download.name.is_empty());
    assert!(host.engine().open.is_empty(), "handle closed");

    // donedl resends the gamestate through the wrapper.
    sequence += 1;
    let before = host.engine().transmitted.len();
    let outcome = host
        .execute_client_message(
            1,
            &command_message(sequence, b"donedl"),
            &intake,
            &connect,
            &mut snapshot_context(),
        )
        .expect("donedl");
    assert!(
        outcome
            .console
            .iter()
            .any(|line| line.developer && line.text == b"clientDownload: Tester Done\n")
    );
    assert_eq!(host.engine().transmitted.len(), before + 1);
    assert_eq!(host.server().seats()[1].state, SeatState::Primed);
    assert!(host.game().calls.is_empty());
}

#[test]
fn dry_run_download_refusal_and_stopdl() {
    let mut host = primed_host(vec![]);
    host.engine_mut()
        .files
        .insert(b"baseoa/map-exists.pk3".to_vec(), vec![7u8; 100]);
    let connect = connect_facts(b"127.0.0.1:27960");
    let intake = intake_facts();

    // Unreferenced: the block-zero refusal transmits, and
    // nothing opens.
    host.execute_client_message(
        1,
        &command_message(1, b"download other/map.pk3"),
        &intake,
        &connect,
        &mut snapshot_context(),
    )
    .expect("download");
    let outcome = host.send_download_message(1, &intake).expect("refusal");
    assert!(outcome.console.iter().any(|line| !line.developer
        && line.text
            == b"clientDownload: 1 : \"other/map.pk3\" is not referenced and cannot be downloaded.\n"));
    assert_eq!(host.engine().transmitted.len(), 1);
    let (_, bytes) = &host.engine().transmitted[0];
    let (block, size, _, text) = decode_download(bytes);
    assert_eq!((block, size), (0, Some(-1)));
    assert_eq!(
        text,
        b"File \"other/map.pk3\" is not referenced and cannot be downloaded."
    );
    assert_eq!(host.engine().next_handle, 0, "nothing opened");
    assert!(host.server().seats()[1].download.name.is_empty());

    // A servable download, stopped mid-flight: the aborted
    // line and the handle closed.
    host.engine_mut().checksums.referenced_names = b"baseoa/map-exists".to_vec();
    host.execute_client_message(
        1,
        &command_message(2, b"download baseoa/map-exists.pk3"),
        &intake,
        &connect,
        &mut snapshot_context(),
    )
    .expect("download");
    host.send_download_message(1, &intake).expect("write");
    assert_eq!(host.engine().open.len(), 1);
    let outcome = host
        .execute_client_message(
            1,
            &command_message(3, b"stopdl"),
            &intake,
            &connect,
            &mut snapshot_context(),
        )
        .expect("stopdl");
    assert!(outcome.console.iter().any(|line| line.developer
        && line.text == b"clientDownload: 1 : file \"baseoa/map-exists.pk3\" aborted\n"));
    assert!(host.engine().open.is_empty(), "handle closed");
    assert!(host.server().seats()[1].download.name.is_empty());
}

#[test]
fn dry_run_voip_command_sets_ignore_and_mute() {
    let mut host = primed_host(vec![]);
    let connect = connect_facts(b"127.0.0.1:27960");
    let intake = intake_facts();
    for (sequence, text) in [
        (1, b"voip ignore 2".as_slice()),
        (2, b"voip muteall".as_slice()),
    ] {
        host.execute_client_message(
            1,
            &command_message(sequence, text),
            &intake,
            &connect,
            &mut snapshot_context(),
        )
        .expect("voip");
    }
    let voice = &host.server().seats()[1].voice;
    assert!(voice.ignore[2] && voice.muted_all);
    for (sequence, text) in [
        (3, b"voip unignore 2".as_slice()),
        (4, b"voip unmuteall".as_slice()),
    ] {
        host.execute_client_message(
            1,
            &command_message(sequence, text),
            &intake,
            &connect,
            &mut snapshot_context(),
        )
        .expect("voip");
    }
    let voice = &host.server().seats()[1].voice;
    assert!(!voice.ignore[2] && !voice.muted_all);
    assert!(host.game().calls.is_empty(), "never reaches the game");
}

#[test]
fn dry_run_voice_packet_relays_and_speex_is_skipped() {
    let mut host = primed_host(vec![]);
    for seat in [1, 2] {
        let slot = &mut host.server_mut().seats_mut()[seat];
        slot.state = SeatState::Active;
        slot.settings.voice = true;
    }
    let connect = connect_facts(b"127.0.0.1:27960");
    let intake = intake_facts();
    let voice = |w: &mut netcode::Writer<'_>, op: i32, data: &[u8]| {
        w.put(op as u32, 8);
        w.put(3, 8);
        w.put(4242, 32);
        w.put(2, 8);
        for _ in 0..8 {
            w.put(0, 8);
        }
        w.put(1, 8); // spatial
        w.put(data.len() as u32, 16);
        for byte in data {
            w.put(u32::from(*byte), 8);
        }
    };
    let message = client_message(|w| {
        voice(w, server::clc::VOIP_SPEEX, b"old");
        voice(w, server::clc::VOIP_OPUS, b"opus!");
        w.put(server::clc::EOF as u32, 8);
    });
    let outcome = host
        .execute_client_message(1, &message, &intake, &connect, &mut snapshot_context())
        .expect("voice packet");
    assert_eq!(outcome.step, Step::Done);
    let queue = &host.server().seats()[2].voice.queue;
    assert_eq!(queue.len(), 1, "speex skipped, opus relayed");
    assert_eq!(queue[0].sender, 1);
    assert_eq!(queue[0].data, b"opus!");
    assert_eq!(queue[0].flags, server::VOICE_SPATIAL);
    assert!(host.game().calls.is_empty());
    assert!(
        host.engine().transmitted.is_empty(),
        "queued for the snapshot"
    );
}

// M3.9a operator commands I: registration, dispatch through
// the console, and fallthrough to the game. Ignored until
// the fill; assertions are the acceptance shape.
#[test]
fn operator_commands_register_and_dispatch() {
    let mut host = TestHost::new(FakeEngine::default(), FakeGame::default());
    host.register_operator_commands(true, false);
    host.register_operator_commands(true, false); // idempotent
    let facts = OperatorHostFacts {
        scores: &[],
        addresses: &[],
        same_frame: false,
        changed: false,
        authorize: AuthorizeAddress::Bad,
    };
    // Not running (no cvars set): status answers so, and the
    // game is never offered the line.
    let outcome = host.console_command(b"status", &facts).expect("status");
    assert_eq!(outcome.step, Step::Done);
    assert_eq!(outcome.console.len(), 1);
    assert_eq!(outcome.console[0].text, b"Server is not running.\n");
    assert!(host.game().calls.is_empty());
    // killserver comes back as the shutdown request.
    let outcome = host.console_command(b"killserver", &facts).expect("kill");
    assert_eq!(
        outcome.step,
        Step::Request(EngineRequest::Shutdown(b"killserver".to_vec()))
    );
}

#[test]
fn status_address_column_spells_bot_for_a_bot_seat() {
    // C: NET_AdrToString answers "bot" for NA_BOT
    // (net_ip.c:469-470) and SV_Status_f prints it in the
    // address column; M4.2's screenshot found Rust blank.
    let mut host = TestHost::new(FakeEngine::default(), FakeGame::default());
    host.server_mut().resize(4, 0);
    let bot = host.server_mut().allocate_bot(1000).expect("free slot");
    host.server_mut().seats_mut()[bot].name = b"Angelyss".to_vec();
    let console = host.console_mut();
    for (name, value) in [
        (&b"sv_running"[..], &b"1"[..]),
        (b"mapname", b"aggressor"),
        (b"sv_maxclients", b"4"),
    ] {
        console
            .cvars
            .get(name, value, 0, &mut console.out)
            .expect("cvar");
    }
    console.tokens.split(b"status", false);
    let ext = OperatorExternal {
        same_frame: false,
        changed: false,
        authorize: AuthorizeAddress::Bad,
    };
    // OPERATOR_COMMANDS index 1 is "status".
    let outcome = host.operator_entry(1, &ext).expect("status");
    let text: Vec<u8> = outcome
        .console
        .iter()
        .flat_map(|line| line.text.iter().copied())
        .collect();
    assert_eq!(
        text,
        b"map: aggressor\ncl score ping name            address                                 rate \n-- ----- ---- --------------- --------------------------------------- -----\n 0     0    0 Angelyss        ^7bot                                     16384\n\n".to_vec(),
        "{}",
        String::from_utf8_lossy(&text)
    );
}

#[test]
fn operator_chat_names_register_only_when_dedicated() {
    let mut host = TestHost::new(FakeEngine::default(), FakeGame::default());
    host.register_operator_commands(false, false);
    let facts = OperatorHostFacts {
        scores: &[],
        addresses: &[],
        same_frame: false,
        changed: false,
        authorize: AuthorizeAddress::Bad,
    };
    // say is unregistered and the server is not running, so
    // nobody claims it and the game is not offered it.
    let outcome = host.console_command(b"say hi", &facts).expect("say");
    assert_eq!(outcome.step, Step::Done);
    assert!(host.game().calls.is_empty());
}

#[test]
fn unclaimed_lines_fall_through_to_the_game() {
    let game = FakeGame {
        script: vec![GameCall::ConsoleCommand],
        ..FakeGame::default()
    };
    let mut host = TestHost::new(FakeEngine::default(), game);
    host.register_operator_commands(true, false);
    // The server is running; the line is no operator
    // command, so the game sees it exactly once.
    let console = host.console_mut();
    console
        .cvars
        .get(b"sv_running", b"1", 0, &mut console.out)
        .expect("running cvar");
    let facts = OperatorHostFacts {
        scores: &[],
        addresses: &[],
        same_frame: false,
        changed: false,
        authorize: AuthorizeAddress::Bad,
    };
    let _ = host.console_command(b"addbot angelyss", &facts);
    assert_eq!(host.game().calls, vec![GameCall::ConsoleCommand]);
}

// M3.9b operator commands II: registration gating and
// dispatch to spawn/restart requests.
#[test]
fn operator_order_names_register_and_dispatch() {
    let mut host = TestHost::new(FakeEngine::default(), FakeGame::default());
    host.register_operator_commands(true, false);
    host.register_operator_commands(true, false); // idempotent
    let facts = OperatorHostFacts {
        scores: &[],
        addresses: &[],
        same_frame: false,
        changed: false,
        authorize: AuthorizeAddress::Bad,
    };
    // Not running: kick answers so and the game is never
    // offered the line; map still orders (the fake engine
    // has no level file, so the miss prints).
    let outcome = host.console_command(b"kick Ann", &facts).expect("kick");
    assert_eq!(outcome.step, Step::Done);
    assert_eq!(outcome.console[0].text, b"Server is not running.\n");
    let outcome = host.console_command(b"map nowhere", &facts).expect("map");
    assert_eq!(outcome.step, Step::Done);
    assert_eq!(
        outcome.console[0].text,
        b"Can't find map maps/nowhere.bsp\n"
    );
    assert!(host.game().calls.is_empty());
}

#[test]
fn operator_ban_names_skip_standalone() {
    let mut host = TestHost::new(FakeEngine::default(), FakeGame::default());
    host.register_operator_commands(true, true);
    let facts = OperatorHostFacts {
        scores: &[],
        addresses: &[],
        same_frame: false,
        changed: false,
        authorize: AuthorizeAddress::Bad,
    };
    // banUser is unregistered standalone and the server is
    // not running, so nobody claims it.
    let outcome = host
        .console_command(b"banUser Ann", &facts)
        .expect("banUser");
    assert_eq!(outcome.step, Step::Done);
    assert!(host.game().calls.is_empty());
    // kicknum is registered either way.
    let outcome = host.console_command(b"kicknum 1", &facts).expect("kicknum");
    assert_eq!(outcome.console[0].text, b"Server is not running.\n");
}

/// The qagame adapter over the real QVM, registered through the
/// composition and driven only through the typed host's entry
/// points: the image loads through `Vfs`, `GAME_INIT` locates the
/// guest arrays, and the store mirrors them after the call.
#[test]
fn runs_qagame_init_through_the_typed_host() {
    let Some(mut host) = real_qvm_host() else {
        eprintln!("runs_qagame_init_through_the_typed_host: dist assets absent, skipping");
        return;
    };
    host.spawn_game(InitInfo {
        level_time: 0,
        random_seed: 1337,
        restart: false,
    })
    .expect("GAME_INIT through the adapter");
    assert!(host.located().is_some(), "the guest located its arrays");
    let count = host.state().entity_count();
    assert!(count > 64, "the store mirrors level.num_entities ({count})");
    let linked = (0..count)
        .filter_map(|n| {
            host.state()
                .entity(contracts::EntityNum::new(n as i32, 1024)?)
        })
        .filter(|entity| entity.shared.linked)
        .count();
    assert!(linked > 0, "spawned entities are linked in the store");
    for tick in 1..=5 {
        host.frame_step(FrameStep::Tick { time: tick * 50 })
            .expect("GAME_RUN_FRAME through the adapter");
    }
    host.shutdown_game(false).expect("GAME_SHUTDOWN");
    assert!(!host.game_loaded());
    assert!(host.located().is_none(), "the store forgot the layout");
}

/// Host writes between calls land in the guest before the next
/// call (the store's copy-in), and guest writes inside a call
/// reach the store after it (copy-out).
#[test]
fn store_copies_in_host_writes_and_mirrors_guest_writes() {
    let game = FakeGame {
        script: vec![
            GameCall::RunFrame { time: 50 },
            GameCall::RunFrame { time: 100 },
            GameCall::RunFrame { time: 150 },
        ],
        // Locate: entities at 4096, 64 of stride 1024; players
        // at 32768, stride 512.
        traps_on_next_call: vec![Trap::new(15, &[4096, 64, 1024, 32768, 512])],
        ..FakeGame::default()
    };
    let mut host = TestHost::new(FakeEngine::default(), game);
    host.server_mut().resize(4, 64);
    // Entity 2's s.number, seat 1's ping (playerState byte 452).
    host.game_mut().peeks = vec![4096 + 2 * 1024, 32768 + 512 + 452];
    host.call_game(GameCall::RunFrame { time: 50 }).unwrap();
    assert!(host.located().is_some());
    // A host write between calls: dirty store, copied in.
    host.state_mut()
        .store
        .set_entity_word(2, |fields| fields.number, 2);
    host.call_game(GameCall::RunFrame { time: 100 }).unwrap();
    // A clean store is not copied in again: nothing changes.
    host.call_game(GameCall::RunFrame { time: 150 }).unwrap();
    assert_eq!(
        host.game().peeked,
        vec![vec![0, 0], vec![2, 0], vec![2, 0]],
        "the host write reached the guest before the next call"
    );
    let stored = host
        .state()
        .entity(contracts::EntityNum::new(2, 1024).unwrap())
        .unwrap();
    assert_eq!(stored.state.word(0).map(contracts::Word::as_i32), Some(2));
}

/// `G_ERROR` inside a call is a `Drop` at the host entry; the
/// work the call scheduled dies with it, and the guest's state is
/// still mirrored, as C left guest memory as the game wrote it.
#[test]
fn a_guest_error_unwinds_to_the_host_entry() {
    let mut game = FakeGame {
        script: vec![GameCall::RunFrame { time: 50 }],
        traps_on_next_call: vec![
            Trap::new(15, &[4096, 64, 1024, 32768, 512]),
            Trap::new(17, &[-1, 100]), // G_SEND_SERVER_COMMAND broadcast
            Trap::new(1, &[200]),      // G_ERROR
        ],
        ..FakeGame::default()
    };
    game.guest.write_bytes(100, b"print \"before\"\0");
    game.guest.write_bytes(200, b"game error\0");
    let mut host = TestHost::new(FakeEngine::default(), game);
    host.server_mut().resize(4, 64);
    host.server_mut().seats_mut()[1].state = SeatState::Active;
    assert_eq!(
        host.call_game(GameCall::RunFrame { time: 50 }),
        Err(Fault::Drop(String::from("game error")))
    );
    // The post before the error stands, as C's did.
    assert_eq!(host.server().outbox().read(1, 1), b"print \"before\"");
    assert!(host.located().is_some(), "mirrored despite the fault");
    assert!(host.state().core.overflow_drops.is_empty());
}
