//! The host dry run (M3.1): a `ServerHost` over a fake `Engine`
//! (recorded sends, a scripted clock, in-memory FS) and a scripted
//! fake game behind the same `call_game` interface the real QVM uses
//! from M3.7. M3.2-M3.9 grow this file slice by slice; acceptance an
//! item cannot reach yet is an ignored test naming the slice that
//! unblocks it. Design: `docs/architecture.md`, Host dry run.

use std::collections::BTreeMap;

use runtime::output::Fault;
use runtime::server_host::{
    Address, Engine, FileHandle, Game, GameAnswer, GameCall, PakChecksums, ServerHost, Step, Trap,
    TrapSink,
};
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
    /// packet's payload is the packet itself past a four-byte
    /// sequence, as the service contract normalizes it.
    process_verdicts: Vec<bool>,
    /// Scripted `netchan_transmit_next_fragment` remains flags.
    fragment_remains: Vec<bool>,
    files: BTreeMap<Vec<u8>, Vec<u8>>,
    open: BTreeMap<u32, (Vec<u8>, usize)>,
    next_handle: u32,
}

impl Engine for FakeEngine {
    fn milliseconds(&mut self) -> i32 {
        self.now
    }

    fn send_packet(&mut self, to: &Address, packet: &[u8]) {
        self.sent.push((*to, packet.to_vec()));
    }

    fn netchan_transmit(&mut self, seat: usize, message: &[u8]) {
        self.transmitted.push((seat, message.to_vec()));
    }

    fn netchan_transmit_next_fragment(&mut self, _seat: usize) -> bool {
        if self.fragment_remains.is_empty() {
            false
        } else {
            self.fragment_remains.remove(0)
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
            message.extend_from_slice(packet.get(4..).unwrap_or(&[]));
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

    fn fs_read(&mut self, file: FileHandle, buffer: &mut [u8]) -> usize {
        let Some((name, pos)) = self.open.get_mut(&file.raw()) else {
            return 0;
        };
        let data = &self.files[name];
        let n = buffer.len().min(data.len().saturating_sub(*pos));
        buffer[..n].copy_from_slice(&data[*pos..*pos + n]);
        *pos += n;
        n
    }

    fn fs_write(&mut self, _file: FileHandle, bytes: &[u8]) -> usize {
        bytes.len()
    }

    fn fs_close(&mut self, file: FileHandle) {
        self.open.remove(&file.raw());
    }

    fn fs_checksums(&mut self) -> PakChecksums {
        PakChecksums::default()
    }
}

/// Answers game calls from a script and records every call in order.
/// A call the script does not expect next is a test failure, which is
/// what makes call order assertable.
#[derive(Default)]
struct FakeGame {
    script: Vec<GameCall>,
    calls: Vec<GameCall>,
    /// Traps to dispatch into the host on the next call.
    traps_on_next_call: Vec<Trap>,
    /// Denial text for the next `ClientConnect`, when scripted.
    refuse_next_connect: Option<Vec<u8>>,
}

impl Game for FakeGame {
    fn call(&mut self, sink: &mut dyn TrapSink, call: GameCall) -> Result<GameAnswer, Fault> {
        let expected = self.script.first().copied();
        assert_eq!(expected, Some(call), "fake game called out of script");
        self.script.remove(0);
        self.calls.push(call);
        for trap in std::mem::take(&mut self.traps_on_next_call) {
            sink.dispatch(trap)?;
        }
        if matches!(call, GameCall::ClientConnect { .. })
            && let Some(reason) = self.refuse_next_connect.take()
        {
            return Ok(GameAnswer::Refused(reason));
        }
        Ok(GameAnswer::Done)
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
        traps_on_next_call: vec![Trap {
            number: 0,
            seat: None,
        }],
        ..FakeGame::default()
    };
    let mut host = ServerHost::new(FakeEngine::default(), game);
    assert!(host.server().seats().is_empty());
    assert!(host.traps().is_empty());

    let script = host.game().script.clone();
    for call in script {
        assert_eq!(host.call_game(call), Ok(GameAnswer::Done));
    }

    // Every scripted call arrived, in order, and the trap dispatched
    // during Init was recorded by the host.
    assert_eq!(host.game().calls.len(), 7);
    assert!(host.game().script.is_empty());
    assert_eq!(
        host.traps(),
        [Trap {
            number: 0,
            seat: None
        }]
    );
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
    let mut host = ServerHost::new(FakeEngine::default(), game);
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
#[ignore = "M3.7: real QVM spawn, then sector counts vs recorded C sectorlist"]
fn dry_run_sector_counts() {
    let mut host = ServerHost::new(FakeEngine::default(), FakeGame::default());
    host.server_mut().resize(0, 1024);

    // A guest entity array in a byte slice, as `LocateGameData`
    // will describe it from M3.7: base offset, stride past the
    // shared part, count, stock field layout.
    let layout = server::GuestLayout {
        base: 0,
        stride: 1024,
        count: 1024,
        fields: server::EntityFields::SHARED,
    };
    let mut memory = vec![0u8; layout.stride * layout.count];
    let _guest = server::GuestEntities::new(&mut memory, layout);

    assert_eq!(SECTORLIST_AGGRESSOR.iter().sum::<usize>(), 37);
    todo!("M3.7: spawn aggressor, link spawned entities, compare sector counts")
}

#[test]
#[ignore = "M3.6: frame body over 600 frames with one bot"]
fn dry_run_six_hundred_frames() {
    todo!("M3.6: snapshots, rate, schedule, liveness, the frame body")
}

#[test]
#[ignore = "M3.7: real QVM leg, loads dist/baseoa when present, skips otherwise"]
fn dry_run_real_qvm() {
    todo!("M3.7: game VM ownership and trap dispatch core")
}

#[test]
#[ignore = "M3.7: drop inside a trap re-enters with ClientDisconnect"]
fn dry_run_drop_inside_a_trap() {
    todo!("M3.7: nested call_game from trap dispatch")
}

/// M3.4 acceptance in the dry run, written against the scaffold
/// signatures: the fill removes `#[ignore]` and writes the
/// bodies; the assertions sketched in each comment are the
/// contract. Client packets are composed with the `netcode`
/// codec in the fill, as a real client composes them; server
/// messages are decoded back with the codec and compared by
/// value, never by invented byte streams.
#[test]
#[ignore = "M3.4 fill"]
fn dry_run_packet_event_answers_connectionless_and_routes_seat_traffic() {
    todo!(
        "M3.4: getinfo reply framed OOB; seat packet processes and executes; zombie processes only"
    )
}

#[test]
fn dry_run_gamestate_transmits_and_primes_the_seat() {
    let mut host = ServerHost::new(FakeEngine::default(), FakeGame::default());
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
    // plus the wrapper's own svc_EOF byte at the end.
    assert_eq!(host.engine().transmitted.len(), 1);
    let (seat, bytes) = &host.engine().transmitted[0];
    assert_eq!(*seat, 1);
    assert_eq!(bytes.last(), Some(&8));
    // The sequence mirror advanced past the gamestate.
    assert_eq!(host.server().seats()[1].netchan.outgoing_sequence, 2);
}

#[test]
#[ignore = "M3.4 fill"]
fn dry_run_moves_enter_the_world_and_think_in_order() {
    todo!("M3.4: primed seat enters on first move, ClientBegin then ClientThink per due move")
}

#[test]
#[ignore = "M3.4 fill"]
fn dry_run_userinfo_command_updates_seat_and_tells_game() {
    todo!("M3.4: userinfo ucmd rereads settings and calls ClientUserinfoChanged")
}

#[test]
#[ignore = "M3.4 fill"]
fn dry_run_disconnect_command_drops_the_seat() {
    todo!("M3.4: disconnect ucmd drops with reason disconnected; packet ends at zombie")
}

#[test]
#[ignore = "M3.4 fill"]
fn dry_run_unknown_command_reaches_game_only_when_heeded() {
    todo!("M3.4: unknown command calls ClientCommand with argv set; flood-unheeded is ignored")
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
    let mut host = ServerHost::new(FakeEngine::default(), game);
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
    let mut host = ServerHost::new(FakeEngine::default(), FakeGame::default());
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
    assert_eq!(host.engine().transmitted[1].1, b"queued\x08");
    assert!(!host.transmit_next_fragment(1));
    // Oversize comes back as RaiseDrop with C's text, and
    // nothing reaches the engine.
    let step = host
        .transmit_message(1, vec![0u8; server::MAX_MESSAGE])
        .expect("transmit");
    assert_eq!(
        step,
        Step::Request(runtime::server_host::EngineRequest::RaiseDrop(format!(
            "Netchan_Transmit: length = {}",
            server::MAX_MESSAGE + 1
        )))
    );
    assert_eq!(host.engine().transmitted.len(), 2);
}
