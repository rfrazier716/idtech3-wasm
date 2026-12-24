//! The host dry run (M3.1): a `ServerHost` over a fake `Engine`
//! (recorded sends, a scripted clock, in-memory FS) and a scripted
//! fake game behind the same `call_game` interface the real QVM uses
//! from M3.7. M3.2-M3.9 grow this file slice by slice; acceptance an
//! item cannot reach yet is an ignored test naming the slice that
//! unblocks it. Design: `docs/architecture.md`, Host dry run.

use std::collections::BTreeMap;

use runtime::output::Fault;
use runtime::server_host::{
    Address, Engine, FileHandle, Game, GameAnswer, GameCall, PakChecksums, ServerHost, Trap,
    TrapSink,
};

/// Recorded sends, a scripted clock, in-memory FS.
#[derive(Default)]
struct FakeEngine {
    now: i32,
    sent: Vec<(Address, Vec<u8>)>,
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

    fn netchan_transmit(&mut self, _seat: usize, _message: &[u8]) {}

    fn netchan_transmit_next_fragment(&mut self, _seat: usize) -> bool {
        false
    }

    fn netchan_process(&mut self, _seat: usize, _packet: &[u8]) -> bool {
        true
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

#[test]
#[ignore = "M3.2: seat lifecycle over the fake game, incl. connect refuse"]
fn dry_run_seat_lifecycle() {
    todo!("M3.2: seats: connect, enter, drop")
}

#[test]
#[ignore = "M3.3: linking and sector counts vs recorded C expectation"]
fn dry_run_sector_counts() {
    todo!("M3.3: world: linking, sectors, traces, PVS")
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
