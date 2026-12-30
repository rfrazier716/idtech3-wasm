//! Assembled client drive (M6.6).
//!
//! One local and four remote full `ClientHost` instances plus
//! two bot seats against the Rust `ServerHost`, over the in-memory
//! transport and native UDP loopback (driver impairment proxy), under
//! a virtual clock. Impairment, reconnect, pure refusal,
//! packet-external pak refusal, and demo record/playback run in one
//! deterministic scenario family per transport. Optional asset paths
//! add real QVM guests and real pack-demo replay hashes.
//!
//! Output contract with check.py: `ledger ...` lines, `leg-pass` /
//! `leg-fail` per required leg, final line `done`.
//! Modes: `run [--fault NAME] [--qagame P] [--cgame P] [--bsp P]
//! [--demo P]...`, `stub`.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::net::UdpSocket;
use std::rc::Rc;
use std::time::Duration;

use client::{ClientCore, ClientSettings, Effect, Effects, PakFacts, SessionState};
use contracts::{FrameStep, InitInfo};
use host_native::UdpTransport;
use netcode::channel::{Link, Receiving, Sending, Verdict};
use netcode::transport::{
    AdapterError, Capabilities, Destination, EndpointFacts, EndpointId, InMemoryTransport, Inbound,
    IpFacts, Locality, ResolveError, SendOutcome, Transport,
};
use runtime::client_game::{
    CgameCall, CgameGuest, CgameTrapSink, CgameTrapStep, QvmCgame, QvmClient, QvmUi,
};
use runtime::engine::client::services::{FrameArgs, HostStep, InputService, RetainedServices};
use runtime::engine::client::ClientHost;
use runtime::engine::Composition;
use runtime::engine::server::{
    Address, AddressKind, BotTrapAnswer, BotWorld, Engine, FileHandle, FsSeek, FsWriteMode,
    HarnessTick, PacketFacts, PakChecksums, QueuedFacts, ResumeResult, ServerHost, Step, Trap,
    TrapFacts,
};
use runtime::guest::{GuestAccess, GuestBytes};
use runtime::output::Fault;
use runtime::qagame::{GameAnswer, GameCall, GameModule, Qagame, TrapSink, TrapStep};
use server::lobby::Clock;
use server::{Peer, SeatOccupant, SeatState, UserCmd};

const SERVER_ID: i32 = 30;
const CHECKSUM_FEED: i32 = 777;
const PROTOCOL: i32 = 71;
const SEATS: usize = 10;
const SERVER_ENDPOINT: EndpointId = EndpointId(0);
const SEED: u64 = 0x5eed_1337_c0de_0001;

const FAULTS: &[&str] = &[
    "local",
    "sequencing",
    "impairment",
    "bots",
    "reconnect",
    "pure",
    "packet-external-paks",
    "demo",
    "udp",
    "qvm",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FaultKind {
    None,
    Local,
    Sequencing,
    Impairment,
    Bots,
    Reconnect,
    Pure,
    PacketExternal,
    Demo,
    Udp,
    Qvm,
}

impl FaultKind {
    fn parse(name: Option<&str>) -> Self {
        match name {
            None => FaultKind::None,
            Some("local") => FaultKind::Local,
            Some("sequencing") => FaultKind::Sequencing,
            Some("impairment") => FaultKind::Impairment,
            Some("bots") => FaultKind::Bots,
            Some("reconnect") => FaultKind::Reconnect,
            Some("pure") => FaultKind::Pure,
            Some("packet-external-paks") => FaultKind::PacketExternal,
            Some("demo") => FaultKind::Demo,
            Some("udp") => FaultKind::Udp,
            Some("qvm") => FaultKind::Qvm,
            Some(other) => {
                eprintln!("unknown fault: {other}");
                std::process::exit(2);
            }
        }
    }
}

#[derive(Default, Clone)]
struct Assets {
    qagame: Option<Vec<u8>>,
    cgame: Option<Vec<u8>>,
    bsp: Option<Vec<u8>>,
    demos: Vec<(String, Vec<u8>)>,
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("stub") => println!("done"),
        Some("run") => {
            let mut fault = None;
            let mut assets = Assets::default();
            let mut i = 1;
            while i < args.len() {
                let value = args.get(i + 1).cloned().unwrap_or_default();
                match args[i].as_str() {
                    "--fault" => fault = Some(value),
                    "--qagame" => assets.qagame = std::fs::read(&value).ok(),
                    "--cgame" => assets.cgame = std::fs::read(&value).ok(),
                    "--bsp" => assets.bsp = std::fs::read(&value).ok(),
                    "--demo" => {
                        if let Ok(bytes) = std::fs::read(&value) {
                            let name = std::path::Path::new(&value)
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or(value.clone());
                            assets.demos.push((name, bytes));
                        }
                    }
                    other => {
                        eprintln!("unknown argument: {other}");
                        std::process::exit(2);
                    }
                }
                i += 2;
            }
            if let Some(name) = &fault
                && !FAULTS.contains(&name.as_str())
            {
                eprintln!("unknown fault: {name}");
                std::process::exit(2);
            }
            run(FaultKind::parse(fault.as_deref()), &assets);
            println!("done");
        }
        _ => {
            eprintln!(
                "usage: drive run [--fault NAME] [--qagame P] [--cgame P] [--bsp P] [--demo P]... | drive stub"
            );
            std::process::exit(2);
        }
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

fn capabilities() -> Capabilities {
    Capabilities {
        max_datagram: 2048,
        broadcast: true,
        multicast: false,
        discovery: true,
        master_server: false,
        authorize_server: false,
        resolve: true,
    }
}

/// Honest host pak facts matching the fake engine's checksums: the
/// pure report the server expects (cgame 111, ui -222, general
/// 111/-222/333 under feed 777, server id 30).
fn honest_paks() -> PakFacts {
    let mut paks = PakFacts {
        referenced_names: vec![
            b"baseq3/pak0".to_vec(),
            b"missionpack/pak2".to_vec(),
            b"baseoa/ok".to_vec(),
        ],
        referenced_checksums: b"111 -222 333 ".to_vec(),
        base_dir: b"baseq3".to_vec(),
        base_paks: 9,
        mission_dir: Some(b"missionpack".to_vec()),
        mission_paks: 4,
        current_game_dir: b"baseoa".to_vec(),
        cgame_pure_checksum: Some(111),
        ui_pure_checksum: Some(-222),
        general_pure_checksums: vec![111, -222, 333],
        checksum_feed: CHECKSUM_FEED,
        server_id: SERVER_ID,
        ..PakFacts::default()
    };
    paks.referenced_pure_report = ClientCore::expected_pure_report(&paks).unwrap();
    paks
}

// ---- client-side fakes -------------------------------------------------

enum TransportKind {
    Memory(InMemoryTransport),
    Udp(UdpTransport),
}

impl Transport for TransportKind {
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }

    fn capabilities(&self) -> Capabilities {
        match self {
            TransportKind::Memory(t) => t.capabilities(),
            TransportKind::Udp(t) => t.capabilities(),
        }
    }
    fn endpoint_facts(&self, id: EndpointId) -> Option<EndpointFacts> {
        match self {
            TransportKind::Memory(t) => t.endpoint_facts(id),
            TransportKind::Udp(t) => t.endpoint_facts(id),
        }
    }
    fn resolve(&mut self, text: &[u8]) -> Result<EndpointFacts, ResolveError> {
        match self {
            TransportKind::Memory(t) => t.resolve(text),
            TransportKind::Udp(t) => t.resolve(text),
        }
    }
    fn send(&mut self, dst: Destination, bytes: &[u8]) -> SendOutcome {
        match self {
            TransportKind::Memory(t) => t.send(dst, bytes),
            TransportKind::Udp(t) => t.send(dst, bytes),
        }
    }
    fn recv(&mut self) -> Result<Option<Inbound>, AdapterError> {
        match self {
            TransportKind::Memory(t) => t.recv(),
            TransportKind::Udp(t) => t.recv(),
        }
    }
}

/// Scripted cgame: init registers a command and reads gamestate/
/// glconfig; draw reads the current snapshot and updates the screen
/// once (nested draw). The qvm fault suppresses draws.
#[derive(Default)]
struct FakeStats {
    draws: usize,
    inits: usize,
    server_commands: Vec<Vec<u8>>,
}

struct FakeCgame {
    guest: GuestBytes,
    depth: usize,
    stats: Rc<RefCell<FakeStats>>,
    next_server_command: i32,
    suppress_draw: bool,
}

impl FakeCgame {
    fn new(suppress_draw: bool) -> Self {
        Self {
            guest: GuestBytes::new(65536),
            depth: 0,
            stats: Rc::new(RefCell::new(FakeStats::default())),
            next_server_command: 1,
            suppress_draw,
        }
    }
    fn trap(
        &mut self,
        sink: &mut dyn CgameTrapSink,
        number: i32,
        args: &[i32],
    ) -> Result<i32, Fault> {
        let trap = Trap::new(number, args);
        match sink.dispatch(&trap, &mut self.guest)? {
            CgameTrapStep::Answer(value) => Ok(value),
            CgameTrapStep::Nested(call) => {
                let value = self.call(sink, call)?;
                match sink.nested_done(call, Ok(value), &mut self.guest)? {
                    CgameTrapStep::Answer(value) => Ok(value),
                    CgameTrapStep::Nested(_) => Ok(0),
                }
            }
        }
    }
}

impl CgameGuest for FakeCgame {
    fn call(&mut self, sink: &mut dyn CgameTrapSink, call: CgameCall) -> Result<i32, Fault> {
        sink.enter(call, &self.guest);
        self.depth += 1;
        let result = (|| {
            match call {
                CgameCall::Init { .. } => {
                    self.stats.borrow_mut().inits += 1;
                    self.guest.write_bytes(100, b"scores\0");
                    self.trap(sink, 15, &[100])?; // CG_ADDCOMMAND
                    self.trap(sink, 50, &[1000])?; // CG_GETGAMESTATE
                    self.trap(sink, 49, &[22000])?; // CG_GETGLCONFIG
                    Ok(0)
                }
                CgameCall::DrawActiveFrame { .. } => {
                    if self.suppress_draw {
                        return Ok(0);
                    }
                    self.stats.borrow_mut().draws += 1;
                    if self.depth == 1 {
                        // Poll reliable server commands as a real
                        // cgame does: snapshot serverCommandSequence
                        // bounds CG_GETSERVERCOMMAND, argv carries
                        // the command text; print/disconnect
                        // intercepts settle in the domain.
                        self.trap(sink, 51, &[100, 104])?;
                        let snap_num =
                            i32::from_le_bytes(self.guest.data()[100..104].try_into().unwrap());
                        if self.trap(sink, 52, &[snap_num, 4000])? != 0 {
                            let tail = 4000 + 12 + 32 + 117 * 4 + 4 + 256 * 52 * 4;
                            let command_seq = i32::from_le_bytes(
                                self.guest.data()[tail + 4..tail + 8].try_into().unwrap(),
                            );
                            while self.next_server_command <= command_seq {
                                let got = self.trap(sink, 53, &[self.next_server_command])?;
                                if got != 0 {
                                    self.guest.write_bytes(2000, &[0u8; 512]);
                                    self.trap(sink, 9, &[2000, 512])?;
                                    let data = self.guest.data();
                                    let end = data[2000..2512]
                                        .iter()
                                        .position(|&b| b == 0)
                                        .unwrap_or(512);
                                    self.stats.borrow_mut().server_commands.push(data[2000..2000 + end].to_vec());
                                }
                                self.next_server_command += 1;
                            }
                        }
                        self.trap(sink, 17, &[])?; // CG_UPDATESCREEN
                    }
                    Ok(0)
                }
                _ => Ok(0),
            }
        })();
        self.depth -= 1;
        if let Ok(value) = result {
            sink.exit(call, value, &self.guest);
        }
        result
    }
    fn guest_data(&self) -> &[u8] {
        self.guest.data()
    }
}

enum GuestKind {
    Fake(FakeCgame),
    Real(QvmCgame),
}

impl CgameGuest for GuestKind {
    fn call(&mut self, sink: &mut dyn CgameTrapSink, call: CgameCall) -> Result<i32, Fault> {
        match self {
            GuestKind::Fake(g) => g.call(sink, call),
            GuestKind::Real(g) => g.call(sink, call),
        }
    }
    fn load(&mut self, image: &[u8]) -> Result<(), Fault> {
        match self {
            GuestKind::Fake(g) => g.load(image),
            GuestKind::Real(g) => g.load(image),
        }
    }
    fn unload(&mut self) {
        match self {
            GuestKind::Fake(g) => g.unload(),
            GuestKind::Real(g) => g.unload(),
        }
    }
    fn loaded(&self) -> bool {
        match self {
            GuestKind::Fake(g) => g.loaded(),
            GuestKind::Real(g) => g.loaded(),
        }
    }
    fn guest_data(&self) -> &[u8] {
        match self {
            GuestKind::Fake(g) => g.guest_data(),
            GuestKind::Real(g) => g.guest_data(),
        }
    }
}

#[derive(Default)]
struct Services {
    screen: Vec<client::ScreenCall>,
    lifecycle: Vec<client::LifecycleCall>,
    traps: Vec<i32>,
    frame_calls: usize,
}

impl RetainedServices for Services {
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
    fn render_frame(&mut self, _a: FrameArgs) -> client::Step {
        self.frame_calls += 1;
        client::Step::Done
    }
    fn audio_frame(&mut self, _a: FrameArgs) -> client::Step {
        self.frame_calls += 1;
        client::Step::Done
    }
    fn ui_frame(&mut self, _a: FrameArgs) -> client::Step {
        self.frame_calls += 1;
        client::Step::Done
    }
    fn console_frame(&mut self, _a: FrameArgs) -> client::Step {
        self.frame_calls += 1;
        client::Step::Done
    }
    fn cinematic_frame(&mut self, _a: FrameArgs) -> client::Step {
        self.frame_calls += 1;
        client::Step::Done
    }
    fn voice_frame(&mut self, _a: FrameArgs) -> client::Step {
        self.frame_calls += 1;
        client::Step::Done
    }
    fn avi_frame(&mut self, _a: FrameArgs) -> client::Step {
        self.frame_calls += 1;
        client::Step::Done
    }
    fn cgame_trap(&mut self, trap: &Trap, _guest: &mut dyn GuestAccess) -> Result<i32, Fault> {
        self.traps.push(trap.number);
        Ok(0)
    }
    fn screen_call(&mut self, call: client::ScreenCall, _a: FrameArgs) -> client::Step {
        self.screen.push(call);
        client::Step::Done
    }
    fn lifecycle_call(&mut self, call: &client::LifecycleCall, _a: FrameArgs) -> client::Step {
        self.lifecycle.push(call.clone());
        client::Step::Done
    }
}

#[derive(Default)]
struct Input {
    polls: usize,
}

impl InputService for Input {
    fn poll(&mut self, _core: &mut ClientCore) -> client::Step {
        self.polls += 1;
        client::Step::Done
    }
}

type Host = ClientHost;

#[derive(Clone, Copy)]
struct Spec {
    name: &'static str,
    ip: [u8; 4],
    port: u16,
    qport: i32,
    own_challenge: i32,
    local: bool,
}

impl Spec {
    fn display(&self) -> Vec<u8> {
        format!(
            "{}.{}.{}.{}:{}",
            self.ip[0], self.ip[1], self.ip[2], self.ip[3], self.port
        )
        .into_bytes()
    }
    fn peer(&self) -> Peer {
        let mut address = [0u8; 16];
        address[..4].copy_from_slice(&self.ip);
        Peer {
            kind: if self.local {
                server::peer_kind::LOOPBACK
            } else {
                server::peer_kind::IP
            },
            address,
            port: self.port,
            scope: 0,
        }
    }
}

fn address_of_peer(peer: Peer) -> Address {
    Address {
        kind: match peer.kind {
            server::peer_kind::LOOPBACK => AddressKind::Loopback,
            server::peer_kind::IP6 => AddressKind::Ip6,
            _ => AddressKind::Ip,
        },
        bytes: peer.address,
        port: peer.port,
        scope: peer.scope,
    }
}

struct ClientWrap {
    spec: Spec,
    peer: Peer,
    server_facts: EndpointFacts,
    host: Host,
    console: Vec<Vec<u8>>,
    errors: Vec<Vec<u8>>,
    demo_bytes: Vec<u8>,
    snap_times: BTreeSet<i32>,
    cgame_started: bool,
    seat: Option<usize>,
    fake_stats: Option<Rc<RefCell<FakeStats>>>,
    real_guest: bool,
}

impl ClientWrap {
    fn capture(&mut self, step: HostStep) {
        for effect in step.effects.effects {
            match effect {
                Effect::Console { line, .. } => self.console.push(line),
                Effect::Error { reason, .. } => self.errors.push(reason),
                Effect::FileAppend { bytes, .. } => self.demo_bytes.extend_from_slice(&bytes),
                _ => {}
            }
        }
        self.observe_snap();
    }
    fn capture_result(&mut self, step: Result<HostStep, Fault>) {
        match step {
            Ok(step) => self.capture(step),
            Err(fault) => self.errors.push(format!("frame {fault:?}").into_bytes()),
        }
    }
    fn observe_snap(&mut self) {
        if self.host.state.core.snap.summary.valid {
            self.snap_times
                .insert(self.host.state.core.snap.summary.server_time_ms);
        }
    }
    fn console_contains(&self, needle: &[u8]) -> bool {
        self.console.iter().any(|line| contains(line, needle))
    }
}

// ---- server-side fakes -------------------------------------------------

struct SeatChannel {
    endpoint: EndpointId,
    link: Link,
    sending: Sending,
    receiving: Receiving,
    held: Vec<u8>,
    pieces: Vec<u8>,
}

struct FakeEngine {
    now: i32,
    outbox: Vec<(Address, Vec<u8>)>,
    addresses: Vec<(Address, EndpointId)>,
    channels: Vec<Option<SeatChannel>>,
    setups: Vec<(usize, i32, i32)>,
    files: BTreeMap<Vec<u8>, Vec<u8>>,
    open: BTreeMap<u32, (Vec<u8>, usize)>,
    next_handle: u32,
    checksums: PakChecksums,
    thought: Vec<(usize, UserCmd)>,
    send_errors: Vec<String>,
}

impl FakeEngine {
    fn endpoint_for(&self, address: &Address) -> Option<EndpointId> {
        self.addresses
            .iter()
            .find(|(known, _)| known == address)
            .map(|(_, endpoint)| *endpoint)
    }
    fn send_to(&mut self, endpoint: EndpointId, address: Address, bytes: &[u8]) {
        let _ = endpoint;
        self.outbox.push((address, bytes.to_vec()));
    }
}

impl Engine for FakeEngine {
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn milliseconds(&mut self) -> i32 {
        self.now
    }
    fn send_packet(&mut self, to: &Address, packet: &[u8]) {
        match self.endpoint_for(to) {
            Some(endpoint) => self.send_to(endpoint, *to, packet),
            None => self
                .send_errors
                .push(format!("unknown address port {}", to.port)),
        }
    }
    fn netchan_transmit(&mut self, seat: usize, message: &[u8]) {
        let Some(channel) = self.channels.get_mut(seat).and_then(Option::as_mut) else {
            self.send_errors
                .push(format!("transmit without channel seat {seat}"));
            return;
        };
        let datagram = channel
            .sending
            .emit(&channel.link, message, &mut channel.held);
        let endpoint = channel.endpoint;
        let address = self
            .addresses
            .iter()
            .find(|(_, ep)| *ep == endpoint)
            .map(|(address, _)| *address);
        match address {
            Some(address) => self.send_to(endpoint, address, &datagram.bytes),
            None => self.send_errors.push(format!("no address seat {seat}")),
        }
    }
    fn netchan_setup(&mut self, seat: usize, peer: &Peer, qport: i32, challenge: i32, _c: bool) {
        self.setups.push((seat, qport, challenge));
        let endpoint = self
            .endpoint_for(&address_of_peer(*peer))
            .unwrap_or(EndpointId(u64::MAX));
        if seat >= self.channels.len() {
            self.channels.resize_with(seat + 1, || None);
        }
        self.channels[seat] = Some(SeatChannel {
            endpoint,
            link: Link {
                client: false,
                port: qport,
                challenge,
                checksummed: true,
            },
            sending: Sending::new(),
            receiving: Receiving::default(),
            held: vec![0; 16384],
            pieces: vec![0; 16384],
        });
    }
    fn netchan_transmit_next_fragment(&mut self, seat: usize) -> (bool, usize) {
        let Some(channel) = self.channels.get_mut(seat).and_then(Option::as_mut) else {
            return (false, 0);
        };
        if !channel.sending.unfinished {
            return (false, 0);
        }
        let datagram = channel.sending.next_fragment(&channel.link, &channel.held);
        let endpoint = channel.endpoint;
        let size = datagram.bytes.len();
        let remains = channel.sending.unfinished;
        if let Some(address) = self
            .addresses
            .iter()
            .find(|(_, ep)| *ep == endpoint)
            .map(|(address, _)| *address)
        {
            self.send_to(endpoint, address, &datagram.bytes);
        }
        (remains, size)
    }
    fn netchan_process(&mut self, seat: usize, packet: &[u8], message: &mut Vec<u8>) -> bool {
        let Some(channel) = self.channels.get_mut(seat).and_then(Option::as_mut) else {
            return false;
        };
        let mut buffer = packet.to_vec();
        buffer.resize(20000, 0);
        let arrival = channel.receiving.arrive(
            &channel.link,
            &mut buffer,
            packet.len(),
            &mut channel.pieces,
        );
        match arrival.verdict {
            Verdict::Whole | Verdict::Assembled => {
                message.clear();
                message.extend_from_slice(&buffer[arrival.position..arrival.size]);
                true
            }
            _ => false,
        }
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
    fn fs_close(&mut self, file: FileHandle) {
        self.open.remove(&file.raw());
    }
    fn fs_checksums(&mut self) -> PakChecksums {
        self.checksums.clone()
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
    fn harness_usercmd(&mut self, seat: usize, _loopback: bool, cmd: &mut UserCmd) {
        self.thought.push((seat, *cmd));
    }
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

/// Recording fake game script, shared with the scenario.
#[derive(Default)]
struct FakeGame {
    calls: Vec<GameCall>,
    traps_on_next_frame: Vec<Trap>,
}

impl FakeGame {
    fn count(&self, wanted: &dyn Fn(&GameCall) -> bool) -> usize {
        self.calls.iter().filter(|call| wanted(call)).count()
    }
}

/// The fake behind the qagame adapter; the module owns the
/// guest. Installed with `ServerHost::build_game_with`.
struct FakeModule {
    script: Rc<RefCell<FakeGame>>,
    guest: GuestBytes,
}

impl GameModule for FakeModule {
    fn call(&mut self, sink: &mut dyn TrapSink, call: GameCall) -> Result<GameAnswer, Fault> {
        let traps = {
            let mut script = self.script.borrow_mut();
            script.calls.push(call);
            if matches!(call, GameCall::RunFrame { .. }) {
                std::mem::take(&mut script.traps_on_next_frame)
            } else {
                Vec::new()
            }
        };
        for trap in traps {
            let mut step = sink.dispatch(&trap, &mut self.guest)?;
            while let TrapStep::Nested(nested) = step {
                let answer = self.call(sink, nested);
                step = sink.nested_done(nested, answer, &mut self.guest)?;
            }
        }
        Ok(match call {
            GameCall::ConsoleCommand => GameAnswer::Claimed(false),
            _ => GameAnswer::Done,
        })
    }
    fn guest_mut(&mut self) -> Option<&mut dyn GuestAccess> {
        Some(&mut self.guest)
    }
}

/// The concrete services behind the host's `dyn Engine`.
fn engine_mut(host: &mut ServerHost) -> &mut FakeEngine {
    host.engine_mut()
        .as_any_mut()
        .downcast_mut::<FakeEngine>()
        .expect("the scenario composes FakeEngine")
}

/// Synthetic map, same fixture shape as remote-clients: splits on
/// x = 0, 128, 256 into four leaves, unvised; eyes at x = 64.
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
        .load(&out, &mut Default::default())
        .expect("synthetic BSP loads");
    space
}

// ---- scenario ----------------------------------------------------------

#[derive(Default, Clone, Copy)]
struct Stats {
    datagrams: usize,
    delivered: usize,
    dropped: usize,
    duplicated: usize,
    reordered: usize,
    delayed: usize,
    frames: usize,
}

impl Stats {
    fn add(&mut self, other: Stats) {
        self.datagrams += other.datagrams;
        self.delivered += other.delivered;
        self.dropped += other.dropped;
        self.duplicated += other.duplicated;
        self.reordered += other.reordered;
        self.delayed += other.delayed;
        self.frames += other.frames;
    }
}

struct Delivery {
    due: i32,
    order: u64,
    from_client: Option<usize>,
    to_client: Option<usize>,
    bytes: Vec<u8>,
}

struct UdpProxy {
    /// Client sends here; driver forwards to the client from here.
    inbound: UdpSocket,
    /// Driver forwards to the server from here; server replies here.
    outbound: UdpSocket,
    client_addr: std::net::SocketAddr,
}

struct Scenario {
    fault: FaultKind,
    udp: bool,
    cgame_image: Option<Vec<u8>>,
    host: ServerHost,
    game: Rc<RefCell<FakeGame>>,
    clients: Vec<ClientWrap>,
    pending: Vec<Delivery>,
    order: u64,
    now: i32,
    rng: Cell<u64>,
    console: Vec<Vec<u8>>,
    guest: Vec<u8>,
    space: server::Space,
    lan: Vec<bool>,
    masters: Vec<Peer>,
    impair: bool,
    impair_counts: BTreeMap<(Option<usize>, Option<usize>), usize>,
    pak_correct: bool,
    proxies: Vec<UdpProxy>,
    server_socket: Option<UdpSocket>,
    stats: Stats,
}

fn specs() -> Vec<Spec> {
    vec![
        Spec {
            name: "Local",
            ip: [127, 0, 0, 1],
            port: 27960,
            qport: 5555,
            own_challenge: 6555,
            local: true,
        },
        Spec {
            name: "Alpha",
            ip: [203, 0, 113, 10],
            port: 27960,
            qport: 1111,
            own_challenge: 2111,
            local: false,
        },
        Spec {
            name: "Bravo",
            ip: [203, 0, 113, 11],
            port: 27961,
            qport: 2222,
            own_challenge: 3222,
            local: false,
        },
        Spec {
            name: "Charlie",
            ip: [198, 51, 100, 12],
            port: 27962,
            qport: 3333,
            own_challenge: 4333,
            local: false,
        },
        Spec {
            name: "Delta",
            ip: [192, 0, 2, 13],
            port: 27963,
            qport: 4444,
            own_challenge: 5444,
            local: false,
        },
    ]
}

impl Scenario {
    fn new(fault: FaultKind, udp: bool, assets: &Assets) -> Self {
        let specs = specs();
        let mut proxies = Vec::new();
        let mut server_socket = None;
        let mut server_addr = None;
        if udp {
            let socket = UdpSocket::bind("127.0.0.1:0").expect("bind server udp");
            socket.set_nonblocking(true).expect("server nonblocking");
            server_addr = Some(socket.local_addr().expect("server addr"));
            server_socket = Some(socket);
        }
        let mut clients = Vec::new();
        let mut addresses = Vec::new();
        for (index, spec) in specs.iter().enumerate() {
            let endpoint = EndpointId(index as u64 + 1);
            let locality = if spec.local && fault != FaultKind::Local {
                Locality::Local
            } else if spec.local {
                // Local fault: present the local client as remote, so
                // it takes the challenge path and no loopback seat.
                Locality::Remote
            } else {
                Locality::Remote
            };
            let (transport, server_facts, peer) = if udp {
                let client_transport =
                    UdpTransport::bind("127.0.0.1:0", capabilities()).expect("bind client udp");
                let client_addr = client_transport.local_addr().expect("client addr");
                let inbound = UdpSocket::bind("127.0.0.1:0").expect("bind proxy in");
                inbound.set_nonblocking(true).expect("proxy in nonblocking");
                let outbound = UdpSocket::bind("127.0.0.1:0").expect("bind proxy out");
                outbound
                    .set_nonblocking(true)
                    .expect("proxy out nonblocking");
                let proxy_in_addr = inbound.local_addr().expect("proxy in addr");
                let proxy_out_addr = outbound.local_addr().expect("proxy out addr");
                proxies.push(UdpProxy {
                    inbound,
                    outbound,
                    client_addr,
                });
                let mut transport = TransportKind::Udp(client_transport);
                let mut facts = transport
                    .resolve(proxy_in_addr.to_string().as_bytes())
                    .expect("resolve proxy");
                facts.locality = locality;
                facts.display = spec.display();
                let peer = Peer {
                    kind: if spec.local && fault != FaultKind::Local {
                        server::peer_kind::LOOPBACK
                    } else {
                        server::peer_kind::IP
                    },
                    address: {
                        let mut a = [0u8; 16];
                        a[..4].copy_from_slice(&[127, 0, 0, 1]);
                        a
                    },
                    port: proxy_out_addr.port(),
                    scope: 0,
                };
                (transport, facts, peer)
            } else {
                let server_facts = EndpointFacts {
                    id: SERVER_ENDPOINT,
                    display: b"203.0.113.1:27960".to_vec(),
                    locality,
                    ip: Some(IpFacts::V4 {
                        address: [203, 0, 113, 1],
                        port: 27960,
                    }),
                };
                let endpoints = vec![
                    server_facts.clone(),
                    EndpointFacts {
                        id: endpoint,
                        display: spec.display(),
                        locality,
                        ip: Some(IpFacts::V4 {
                            address: spec.ip,
                            port: spec.port,
                        }),
                    },
                ];
                (
                    TransportKind::Memory(InMemoryTransport::new(capabilities(), endpoints)),
                    server_facts,
                    {
                        let mut peer = spec.peer();
                        if spec.local && fault == FaultKind::Local {
                            peer.kind = server::peer_kind::IP;
                        }
                        peer
                    },
                )
            };
            addresses.push((address_of_peer(peer), endpoint));
            let settings = ClientSettings {
                client_challenge: spec.own_challenge,
                qport: spec.qport,
                gamename: b"baseoa".to_vec(),
                motd_enabled: false,
                standalone: true,
                userinfo: format!(
                    "\\name\\{}\\rate\\25000\\snaps\\20\\model\\sarge/default\\headmodel\\sarge/default\\color1\\4\\color2\\5\\handicap\\100",
                    spec.name
                )
                .into_bytes(),
                ..ClientSettings::default()
            };
            let (guest, fake_stats, real_guest, image) =
                if index == 0 && assets.cgame.is_some() {
                    let image = match (&assets.cgame, fault) {
                        (Some(image), FaultKind::Qvm) => {
                            let mut spoiled = image.clone();
                            for byte in spoiled.iter_mut().take(64) {
                                *byte = 0;
                            }
                            Some(spoiled)
                        }
                        (Some(image), _) => Some(image.clone()),
                        _ => None,
                    };
                    (GuestKind::Real(QvmCgame::empty()), None, true, image)
                } else {
                    let fake = FakeCgame::new(fault == FaultKind::Qvm);
                    let stats = Rc::clone(&fake.stats);
                    (GuestKind::Fake(fake), Some(stats), false, None)
                };
            fn no_server() -> Box<dyn contracts::ServerGame> {
                unreachable!("assembled client never builds the server game")
            }
            let mut host = ClientHost::new(
                Composition {
                    server: no_server,
                    client: None,
                },
                ClientCore::new(settings),
                Box::new(transport),
                Box::new(Services::default()),
                Box::new(Input::default()),
            );
            host.build_game_with(Box::new(QvmClient::with_guests(
                Box::new(QvmUi::empty()),
                Box::new(guest),
                image,
            )))
            .unwrap();
            let _ = host.client_init();
            host.state.core.cgame.screen_initialized = true;
            if index == 0 {
                host.state.core.lifecycle.local_server_running = true;
            }
            clients.push(ClientWrap {
                spec: *spec,
                peer,
                server_facts,
                host,
                console: Vec::new(),
                errors: Vec::new(),
                demo_bytes: Vec::new(),
                snap_times: BTreeSet::new(),
                cgame_started: false,
                seat: None,
                fake_stats,
                real_guest,
            });
        }
        let _ = server_addr;
        let mut files = BTreeMap::new();
        files.insert(
            b"baseoa/map-exists.pk3".to_vec(),
            (0..2500).map(|i| (i % 251) as u8).collect::<Vec<u8>>(),
        );
        files.insert(b"baseoa/ok.pk3".to_vec(), vec![7u8; 12]);
        files.insert(b"baseq3/pak0.pk3".to_vec(), vec![1u8; 64]);
        files.insert(b"missionpack/pak2.pk3".to_vec(), vec![2u8; 64]);
        files.insert(b"other/map.pk3".to_vec(), vec![3u8; 64]);
        let referenced_names = b"baseq3/pak0 missionpack/pak2 baseoa/map-exists baseoa/ok".to_vec();
        let engine = FakeEngine {
            now: 10_000,
            outbox: Vec::new(),
            addresses,
            channels: (0..SEATS).map(|_| None).collect(),
            setups: Vec::new(),
            files,
            open: BTreeMap::new(),
            next_handle: 0,
            checksums: PakChecksums {
                loaded: b"111 -222 333 ".to_vec(),
                referenced: b"111 -222 333 444 ".to_vec(),
                loaded_names: referenced_names.clone(),
                referenced_names,
                loaded_pure: Vec::new(),
            },
            thought: Vec::new(),
            send_errors: Vec::new(),
        };
        let game = Rc::new(RefCell::new(FakeGame::default()));
        let mut host = ServerHost::new(
            Composition {
                server: runtime::qagame::new,
                client: Some(runtime::client_game::new),
            },
            Box::new(engine),
        );
        host.build_game_with(Box::new(Qagame::new(Box::new(FakeModule {
            script: Rc::clone(&game),
            guest: GuestBytes::new(1 << 16),
        }))));
        host.server_mut().resize(SEATS, 64);
        host.server_mut().resize_snapshot_entities(SEATS, false);
        host.server_mut().clocks_mut().server_time = 10_000;
        host.server_mut().clocks_mut().map_time = 5_000;
        host.server_mut().clocks_mut().next_heartbeat = 0;
        let bulletin = host.server_mut().bulletin_mut();
        let _ = bulletin.post(
            0,
            b"\\sv_hostname\\assembled\\mapname\\aggressor",
            false,
            &[],
        );
        let _ = bulletin.post(
            1,
            format!("\\sv_serverid\\{SERVER_ID}\\sv_pure\\1").as_bytes(),
            false,
            &[],
        );
        let _ = bulletin.post(2, b"\\mapname\\aggressor", false, &[]);
        let _ = bulletin.post(3, b"\\motd\\assembled clients", false, &[]);
        // CS_GAME_VERSION (bg_public.h:20): the real cgame refuses
        // init on a mismatch, as the pack game posts it at spawn.
        let _ = bulletin.post(20, b"baseoa-1", false, &[]);
        let mut guest = vec![0u8; 1 << 16];
        for seat in 0..SEATS {
            let base = 32768 + seat * 1024;
            let put = |guest: &mut [u8], word: usize, value: i32| {
                guest[base + word * 4..base + word * 4 + 4].copy_from_slice(&value.to_le_bytes());
            };
            put(&mut guest, 0, 5000);
            put(&mut guest, 35, seat as i32);
            put(&mut guest, 41, 26);
            put(&mut guest, 5, 64.0f32.to_bits() as i32);
            put(&mut guest, 7, 64.0f32.to_bits() as i32);
            guest[seat * 1024..seat * 1024 + 4].copy_from_slice(&(seat as i32).to_le_bytes());
        }
        Scenario {
            fault,
            udp,
            cgame_image: assets.cgame.clone(),
            host,
            game,
            clients,
            pending: Vec::new(),
            order: 0,
            now: 10_000,
            rng: Cell::new(SEED),
            console: Vec::new(),
            guest,
            space: synthetic_space(),
            lan: vec![false; SEATS],
            masters: Vec::new(),
            impair: false,
            impair_counts: BTreeMap::new(),
            pak_correct: fault != FaultKind::PacketExternal,
            proxies,
            server_socket,
            stats: Stats::default(),
        }
    }

    fn intake_facts(&self) -> server::IntakeFacts {
        let (game_dir, game_paks, mission_paks): (
            &'static [u8],
            usize,
            Option<(&'static [u8], usize)>,
        ) = if self.pak_correct {
            (b"baseq3", 9, Some((b"missionpack", 4)))
        } else {
            (b"baseoa", 0, None)
        };
        server::IntakeFacts {
            now: self.now,
            generation: server::Generation {
                current: SERVER_ID,
                restarted: SERVER_ID - 10,
            },
            checksum_feed: CHECKSUM_FEED,
            pure: true,
            flood_protect: true,
            listen: true,
            game_running: true,
            drop_illegible: false,
            allow_download: 1,
            feed_server_id: SERVER_ID,
            purity_game: Some((111, -222)),
            game_dir,
            game_paks,
            mission_paks,
            voip: true,
        }
    }

    fn schedule(&mut self, from_client: Option<usize>, to_client: Option<usize>, bytes: Vec<u8>) {
        let mut delay = 0;
        let mut copies = 1usize;
        if self.impair {
            let count = {
                let entry = self
                    .impair_counts
                    .entry((from_client, to_client))
                    .or_insert(0);
                *entry += 1;
                *entry
            };
            match (from_client, to_client, count) {
                // Alpha's first impairment packet is delayed past its
                // successor (reorder); the redundant window recovers.
                (Some(1), None, 1) => {
                    if self.fault == FaultKind::Sequencing {
                        copies = 0;
                    } else {
                        delay = 100;
                        self.stats.reordered += 1;
                    }
                }
                (Some(1), None, 2) => copies = 2,
                (Some(1), None, _) if self.fault == FaultKind::Sequencing => copies = 0,
                // Delta loses one redundant usercmd packet outright.
                (Some(4), None, 1) => copies = 0,
                // Bravo's first impairment snapshot duplicates; the
                // impairment fault drops Bravo's snapshots instead.
                (None, Some(2), _) if self.fault == FaultKind::Impairment => copies = 0,
                (None, Some(2), 1) => copies = 2,
                (None, Some(3), 1) => {
                    delay = 100;
                    self.stats.reordered += 1;
                }
                (None, Some(0), 1) => {
                    delay = 50;
                    self.stats.reordered += 1;
                }
                _ => {}
            }
        }
        if copies == 0 {
            self.stats.dropped += 1;
            return;
        }
        if copies > 1 {
            self.stats.duplicated += copies - 1;
        }
        if delay > 0 {
            self.stats.delayed += 1;
        }
        for copy in 0..copies {
            self.order += 1;
            self.stats.datagrams += 1;
            self.pending.push(Delivery {
                due: self.now + delay + copy as i32,
                order: self.order,
                from_client,
                to_client,
                bytes: bytes.clone(),
            });
        }
    }

    fn drain_clients(&mut self) {
        for index in 0..self.clients.len() {
            if self.udp {
                let mut buffer = [0u8; 4096];
                loop {
                    match self.proxies[index].inbound.recv_from(&mut buffer) {
                        Ok((size, _)) => {
                            let bytes = buffer[..size].to_vec();
                            self.schedule(Some(index), None, bytes);
                        }
                        Err(_) => break,
                    }
                }
            } else {
                let mut sent = Vec::new();
                if let Some(TransportKind::Memory(transport)) = self.clients[index]
                    .host
                    .state
                    .transport
                    .as_any_mut()
                    .downcast_mut::<TransportKind>()
                {
                    while let Some((_, bytes)) = transport.take_sent() {
                        sent.push(bytes);
                    }
                }
                for bytes in sent {
                    self.schedule(Some(index), None, bytes);
                }
            }
        }
    }

    fn drain_server(&mut self) {
        let outbox = std::mem::take(&mut engine_mut(&mut self.host).outbox);
        for (address, bytes) in outbox {
            if let Some(index) = self
                .clients
                .iter()
                .position(|client| address_of_peer(client.peer) == address)
            {
                self.schedule(None, Some(index), bytes);
            }
        }
    }

    fn pump(&mut self) {
        loop {
            self.drain_clients();
            self.drain_server();
            let next = self
                .pending
                .iter()
                .enumerate()
                .filter(|(_, delivery)| delivery.due <= self.now)
                .min_by_key(|(_, delivery)| (delivery.due, delivery.order))
                .map(|(index, _)| index);
            let Some(index) = next else { break };
            let delivery = self.pending.remove(index);
            self.stats.delivered += 1;
            self.deliver(delivery);
        }
    }

    fn deliver(&mut self, delivery: Delivery) {
        let paks = honest_paks();
        match (delivery.from_client, delivery.to_client) {
            (_, Some(index)) => {
                if self.udp {
                    let proxy = &self.proxies[index];
                    let _ = proxy.inbound.send_to(&delivery.bytes, proxy.client_addr);
                    // Give the loopback socket a bounded chance to land.
                    for _ in 0..50 {
                        let step = self.clients[index].host.poll_transport(self.now, &paks);
                        let had = !step.effects.effects.is_empty();
                        self.clients[index].capture(step);
                        if had {
                            break;
                        }
                        std::thread::sleep(Duration::from_micros(200));
                    }
                } else {
                    let from = self.clients[index].server_facts.clone();
                    let step = self.clients[index].host.packet(
                        Inbound {
                            from,
                            bytes: delivery.bytes,
                        },
                        self.now,
                        &paks,
                    );
                    self.clients[index].capture(step);
                }
                self.maybe_init_cgame(index);
            }
            (Some(index), None) => {
                if self.udp {
                    if self.fault == FaultKind::Udp {
                        // UDP fault: the proxy forwards nowhere.
                        self.stats.dropped += 1;
                        return;
                    }
                    let server_addr = self
                        .server_socket
                        .as_ref()
                        .expect("server socket")
                        .local_addr()
                        .expect("server addr");
                    let _ = self.proxies[index]
                        .outbound
                        .send_to(&delivery.bytes, server_addr);
                    let mut buffer = [0u8; 4096];
                    let mut received = None;
                    for _ in 0..200 {
                        match self
                            .server_socket
                            .as_ref()
                            .expect("server socket")
                            .recv_from(&mut buffer)
                        {
                            Ok((size, _)) => {
                                received = Some(buffer[..size].to_vec());
                                break;
                            }
                            Err(_) => std::thread::sleep(Duration::from_micros(200)),
                        }
                    }
                    match received {
                        Some(bytes) => self.packet_to_server(index, &bytes),
                        None => self.stats.dropped += 1,
                    }
                } else {
                    self.packet_to_server(index, &delivery.bytes);
                }
            }
            (None, None) => {}
        }
    }

    fn maybe_init_cgame(&mut self, index: usize) {
        let client = &mut self.clients[index];
        if client.cgame_started || client.host.state.core.mapname.is_empty() {
            return;
        }
        if !matches!(
            client.host.state.core.state,
            SessionState::Connected | SessionState::Loading | SessionState::Primed
        ) {
            return;
        }
        match client.host.begin_session() {
            Ok(step) => {
                client.cgame_started = true;
                client.capture(step);
            }
            Err(fault) => {
                client.cgame_started = true;
                client
                    .errors
                    .push(format!("init_cgame {fault:?}").into_bytes());
            }
        }
    }
}

fn snapshot_facts<'a>(now: i32, lan: &'a [bool]) -> server::SnapshotFacts<'a> {
    server::SnapshotFacts {
        now_ms: now,
        pad_packets: 0,
        server_flags: 0,
        no_areas: true,
        game_running: true,
        rate: server::RateFacts {
            max_rate: 0,
            min_rate: 0,
            timescale: 1.0,
            lan_force_rate: false,
        },
        lan,
    }
}

fn snapshot_world<'a>(guest: &'a mut [u8], space: &'a server::Space) -> server::SnapshotWorld<'a> {
    server::SnapshotWorld {
        guest: server::GuestEntities::new(
            guest,
            server::GuestLayout {
                base: 0,
                stride: 1024,
                count: 64,
                fields: server::EntityFields::SHARED,
            },
        ),
        players: server::PlayerLayout {
            base: 32768,
            stride: 1024,
            count: SEATS,
        },
        space,
    }
}

impl Scenario {
    fn absorb(&mut self, console: Vec<server::lobby::Line>, step: Step) {
        for line in console {
            self.console.push(line.text);
        }
        if let Step::Request(request) = step {
            let outcome = self.host.resume(ResumeResult::Completed);
            for line in outcome.console {
                self.console.push(line);
            }
            let _ = request;
        }
    }

    fn packet_to_server(&mut self, index: usize, packet: &[u8]) {
        let peer = self.clients[index].peer;
        engine_mut(&mut self.host).now = self.now;
        let intake = self.intake_facts();
        let display = self.clients[index].spec.display();
        let local = self.clients[index].spec.local && self.fault != FaultKind::Local;
        let connect = server::ConnectFacts {
            private_clients: 0,
            private_password: b"",
            local,
            from_text: &display,
            userinfo: server::UserinfoFacts {
                unthrottled: local,
                address_text: if local { b"localhost" } else { &display },
                fps: 20,
            },
        };
        let facts = PacketFacts {
            clock: Clock {
                ms: self.now,
                server_time: self.now,
            },
            browser: server::Facts {
                gamename: b"baseoa",
                protocol: PROTOCOL,
                hostname: b"assembled-client",
                mapname: b"aggressor",
                private_seats: 0,
                gametype: 0,
                pure: 1,
                needpass: 0,
                voice: b"",
                min_ping: 0,
                max_ping: 0,
                game: b"",
            },
            scores: &[],
            serverinfo: b"\\sv_hostname\\assembled-client",
            single_player: false,
            rcon_password: b"secret",
            min_ping: 0.0,
            max_ping: 0.0,
            reconnect_limit: 0,
            protocol: PROTOCOL,
            legacy_protocol: 0,
            from_text: &display,
            from_lan: false,
            authorize: None,
            connect: &connect,
            intake: &intake,
            snapshot: snapshot_facts(self.now, &self.lan),
        };
        let rng = &self.rng;
        let mut draw = move || {
            let mut state = rng.get();
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            rng.set(state);
            (state >> 32) as i32
        };
        let mut world = snapshot_world(&mut self.guest, &self.space);
        match self
            .host
            .packet_event(peer, packet, &facts, Some(&mut world), &mut draw)
        {
            Ok(outcome) => self.absorb(outcome.console, outcome.step),
            Err(fault) => self
                .console
                .push(format!("packet_event fault {fault:?}").into_bytes()),
        }
        self.refresh_seats();
    }

    fn refresh_seats(&mut self) {
        for client in &mut self.clients {
            let peer = client.peer;
            client.seat = self.host.server().seats().iter().position(|slot| {
                slot.occupant == SeatOccupant::Client(peer) && slot.state != SeatState::Free
            });
        }
    }

    fn send_queued(&mut self) {
        let intake = self.intake_facts();
        let snapshot = snapshot_facts(self.now, &self.lan);
        let facts = QueuedFacts {
            intake: &intake,
            snapshot: &snapshot,
            dl_rate: 0,
        };
        match self.host.send_queued(&facts) {
            Ok(outcome) => self.absorb(outcome.console, outcome.step),
            Err(fault) => self
                .console
                .push(format!("send_queued fault {fault:?}").into_bytes()),
        }
    }

    fn server_frame(&mut self) {
        engine_mut(&mut self.host).now = self.now;
        let master_names: Vec<&[u8]> = vec![b"master.example"];
        let facts = server::FrameFacts {
            snapshot: snapshot_facts(self.now, &self.lan),
            killserver: false,
            running: true,
            cl_paused: false,
            sv_paused: false,
            fps: 20,
            fps_value: 20.0,
            dedicated: false,
            bot_enable: true,
            timeout_secs: 2,
            zombie_secs: 2,
            serverinfo: None,
            systeminfo: None,
            heartbeat: server::HeartbeatFacts {
                public: false,
                masters: &self.masters,
                master_names: &master_names,
                message: b"QuakeArena-1",
            },
        };
        let mut world = snapshot_world(&mut self.guest, &self.space);
        match self.host.frame(50, &facts, Some(&mut world)) {
            Ok(outcome) => self.absorb(outcome.console, outcome.step),
            Err(fault) => self
                .console
                .push(format!("frame fault {fault:?}").into_bytes()),
        }
        self.now = self.host.server().clocks().server_time;
        engine_mut(&mut self.host).now = self.now;
        self.send_queued();
        self.refresh_seats();
    }

    /// One 50 ms tick: local client frames with the Rust server leg,
    /// the other clients frame beside it, packets pump both ways.
    fn tick(&mut self) {
        self.now += 50;
        self.stats.frames += 1;
        let paks = honest_paks();
        self.pump();
        let mut local = self.clients.remove(0);
        let now = self.now;
        let scenario = &mut *self;
        let mut server_leg = |_msec: i32| -> Effects {
            scenario.server_frame();
            Effects::default()
        };
        let step = local
            .host
            .frame_with_server(50, now, &paks, &mut server_leg);
        local.capture_result(step);
        local.observe_snap();
        self.clients.insert(0, local);
        for index in 1..self.clients.len() {
            let step = self.clients[index].host.frame(50, self.now, &paks);
            self.clients[index].capture_result(step);
            self.clients[index].observe_snap();
            self.maybe_init_cgame(index);
        }
        self.pump();
        self.drain_server();
        self.pump();
    }

    fn ticks(&mut self, count: usize) {
        for _ in 0..count {
            self.tick();
        }
    }

    fn connect_all(&mut self) {
        for index in 0..self.clients.len() {
            let facts = self.clients[index].server_facts.clone();
            let step = self.clients[index].host.connect_to(facts, self.now);
            self.clients[index].capture(step);
            self.clients[index]
                .host
                .set_binding(b'w' as i32, b"+forward");
        }
        self.pump();
        for _ in 0..40 {
            self.tick();
            if self
                .clients
                .iter()
                .all(|client| client.host.state.core.state == SessionState::Active)
            {
                break;
            }
        }
    }

    fn client_states(&self) -> Vec<String> {
        self.clients
            .iter()
            .map(|client| {
                format!(
                    "{}:{:?}:seat{:?}",
                    client.spec.name, client.host.state.core.state, client.seat
                )
            })
            .collect()
    }

    fn press_forward(&mut self) {
        for client in &mut self.clients {
            let step = client.host.input_key_event(b'w' as i32, true, self.now as u32);
            client.capture(step);
            client.host.mouse_event(24, -8);
        }
    }
}

// ---- scenario family ---------------------------------------------------

struct FamilyResult {
    legs: BTreeMap<&'static str, (bool, String)>,
    stats: Stats,
    ledger: Vec<String>,
    snapshots: usize,
    usercmds: usize,
    demo_hash: u64,
}

fn fnv(hash: &mut u64, bytes: &[u8]) {
    for byte in bytes {
        *hash ^= u64::from(*byte);
        *hash = hash.wrapping_mul(0x100_0000_01b3);
    }
}

fn client_state_hash(core: &ClientCore) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for configstring in &core.configstrings {
        fnv(&mut hash, configstring);
        fnv(&mut hash, &[0xff]);
    }
    if core.snap.summary.valid {
        for word in &core.snap.player {
            fnv(&mut hash, &word.as_i32().to_le_bytes());
        }
        for entity in &core.snap.entities {
            for word in entity {
                fnv(&mut hash, &word.as_i32().to_le_bytes());
            }
        }
    }
    hash
}

fn run_family(fault: FaultKind, udp: bool, assets: &Assets) -> FamilyResult {
    let label = if udp { "udp" } else { "memory" };
    let mut legs: BTreeMap<&'static str, (bool, String)> = BTreeMap::new();
    let mut scenario = Scenario::new(fault, udp, assets);
    scenario.connect_all();
    // Activation asserted at the original connect_all bound
    // (40 ticks) before the settle window; settle only keeps
    // frame volume at the floor after cp/write ordering began
    // activating clients sooner. Floor unchanged.
    let active_at_bound = scenario
        .clients
        .iter()
        .all(|client| client.host.state.core.state == SessionState::Active);
    scenario.ticks(20);
    let states = scenario.client_states();
    let seats: BTreeSet<usize> = scenario.clients.iter().filter_map(|c| c.seat).collect();
    let local_seat = scenario.clients[0].seat;
    let local_loopback = local_seat.is_some_and(|seat| {
        matches!(scenario.host.server().seats()[seat].occupant, SeatOccupant::Client(peer) if peer.kind == server::peer_kind::LOOPBACK)
    });
    let all_active = active_at_bound;
    legs.insert(
        "local-four-remote",
        (
            all_active && seats.len() == 5 && local_loopback,
            format!(
                "{label} states={} seats={} loopback={local_loopback}",
                states.join(","),
                seats.len()
            ),
        ),
    );

    // Bots: two allocated seats, bot frames run, no botlib thinking.
    let mut bot_seats = Vec::new();
    if fault != FaultKind::Bots {
        for name in ["BotOne", "BotTwo"] {
            if let Some(seat) = scenario.host.server_mut().allocate_bot(scenario.now) {
                let userinfo = format!("\\name\\{name}\\model\\sarge/default");
                scenario.host.server_mut().seats_mut()[seat].userinfo = userinfo.into_bytes();
                bot_seats.push(seat);
            }
        }
    }
    scenario.ticks(4);
    let bot_frames = scenario
        .game
        .borrow()
        .count(&|call| matches!(call, GameCall::BotAiStartFrame { .. }));
    let bots_active = bot_seats.len() == 2
        && bot_seats.iter().all(|&seat| {
            let state = &scenario.host.server().seats()[seat];
            state.occupant == SeatOccupant::Bot && state.state == SeatState::Active
        });
    legs.insert(
        "bots",
        (
            bots_active && bot_frames >= 2,
            format!("{label} bot_seats={bot_seats:?} bot_frames={bot_frames}"),
        ),
    );

    // Impairment window: forward held, reliable command broadcast
    // once, usercmds thought, snapshots keep arriving.
    scenario.press_forward();
    let thought_before = engine_mut(&mut scenario.host).thought.len();
    let snaps_before: Vec<usize> = scenario
        .clients
        .iter()
        .map(|c| c.snap_times.len())
        .collect();
    scenario.impair = true;
    for seat in 0..SEATS {
        if scenario.host.server().seats()[seat].state == SeatState::Active {
            let _ = scenario
                .host
                .server_mut()
                .post_server_command(seat, b"print \"assembled-check\\n\"");
        }
    }
    scenario.ticks(12);
    scenario.impair = false;
    let snaps_window: Vec<usize> = scenario
        .clients
        .iter()
        .map(|c| c.snap_times.len())
        .collect();
    let thought_window = engine_mut(&mut scenario.host).thought.len();
    scenario.ticks(8);
    let thought_after = engine_mut(&mut scenario.host).thought.len();
    let snaps_after: Vec<usize> = scenario
        .clients
        .iter()
        .map(|c| c.snap_times.len())
        .collect();
    let bravo_grew = snaps_window[2] > snaps_before[2];
    let all_grew = snaps_after
        .iter()
        .zip(&snaps_before)
        .all(|(after, before)| after > before);
    let alpha_seat = scenario.clients[1].seat;
    let alpha_thought = engine_mut(&mut scenario.host).thought[..thought_window]
        .iter()
        .skip(thought_before)
        .filter(|(seat, cmd)| Some(*seat) == alpha_seat && cmd.forward > 0)
        .map(|(_, cmd)| cmd.server_time)
        .collect::<BTreeSet<_>>()
        .len();
    let prints: Vec<usize> = scenario
        .clients
        .iter()
        .map(|client| {
            let console = client
                .console
                .iter()
                .filter(|line| contains(line, b"assembled-check"))
                .count();
            let guest = match &client.fake_stats {
                Some(stats) => stats
                    .borrow()
                    .server_commands
                    .iter()
                    .filter(|line| contains(line, b"assembled-check"))
                    .count(),
                None => 0,
            };
            console + guest
        })
        .collect();
    let impairment_ok = bravo_grew
        && all_grew
        && thought_after > thought_before
        && prints.iter().all(|&count| count == 1);
    legs.insert(
        "impairment",
        (
            impairment_ok,
            format!(
                "{label} snaps={snaps_before:?}->{snaps_after:?} thought={thought_before}->{thought_after} prints={prints:?} dropped={} duplicated={} reordered={} delayed={}",
                scenario.stats.dropped, scenario.stats.duplicated, scenario.stats.reordered, scenario.stats.delayed
            ),
        ),
    );
    legs.insert(
        "sequencing",
        (
            alpha_thought >= 4,
            format!("{label} alpha_forward_thought={alpha_thought}"),
        ),
    );

    // Packet-external paks: Alpha asks for base/mission paks the
    // server must refuse by identity, not serve.
    let alpha_errors_before = scenario.clients[1].errors.len();
    for name in [&b"baseq3/pak0.pk3"[..], b"missionpack/pak2.pk3"] {
        {
            let core = &mut scenario.clients[1].host.state.core;
            core.download_name = name.to_vec();
            core.download_temp_name = name.to_vec();
            core.download_temp_name.extend_from_slice(b".tmp");
            core.download_block = 0;
            core.download_count = 0;
            core.download_size = 0;
            core.download_open = false;
            core.download = client::DownloadState::Requested {
                name: name.to_vec(),
            };
            let mut command = b"download ".to_vec();
            command.extend_from_slice(name);
            let _ = core.add_reliable_command(&command, false);
        }
        scenario.ticks(6);
    }
    let alpha_lines: Vec<&Vec<u8>> = scenario.clients[1].errors[alpha_errors_before..]
        .iter()
        .collect();
    let refused = [
        b"baseq3/pak0.pk3".as_slice(),
        b"missionpack/pak2.pk3".as_slice(),
    ]
    .iter()
    .all(|name| {
        alpha_lines.iter().any(|line| {
            (contains(line, b"Cannot autodownload id pk3 file")
                || contains(line, b"Cannot autodownload Team Arena file"))
                && contains(line, name)
        })
    });
    let served = scenario.clients[1].host.state.core.download_open;
    legs.insert(
        "packet-external-paks",
        (
            refused && !served,
            format!(
                "{label} refused={refused} downloading={served} lines={}",
                alpha_lines.len()
            ),
        ),
    );

    // Demo record on the local client, then playback into a fresh
    // host; final state hash must match the recorded client's.
    let demo_started = {
        let paks = honest_paks();
        let step = scenario.clients[0]
            .host
            .start_record(Some(b"demos/assembled.dm_71"), &paks);
        scenario.clients[0].capture(step);
        scenario.clients[0].host.state.core.demo_recording
    };
    scenario.ticks(10);
    let recorded_hash = client_state_hash(&scenario.clients[0].host.state.core);
    let recorded_map = scenario.clients[0].host.state.core.mapname.clone();
    let stop_step = scenario.clients[0].host.stop_record();
    scenario.clients[0].capture(stop_step);
    let mut demo_bytes = scenario.clients[0].demo_bytes.clone();
    if fault == FaultKind::Demo && demo_bytes.len() > 16 {
        demo_bytes.truncate(64);
    }
    let playback = {
        let settings = ClientSettings {
            gamename: b"baseoa".to_vec(),
            motd_enabled: false,
            standalone: true,
            ..ClientSettings::default()
        };
        let endpoints = vec![EndpointFacts {
            id: SERVER_ENDPOINT,
            display: b"203.0.113.1:27960".to_vec(),
            locality: Locality::Remote,
            ip: None,
        }];
        fn no_server() -> Box<dyn contracts::ServerGame> {
            unreachable!("demo playback never builds the server game")
        }
        let mut host = ClientHost::new(
            Composition {
                server: no_server,
                client: None,
            },
            ClientCore::new(settings),
            Box::new(TransportKind::Memory(InMemoryTransport::new(
                capabilities(),
                endpoints,
            ))),
            Box::new(Services::default()),
            Box::new(Input::default()),
        );
        host.build_game_with(Box::new(QvmClient::with_guests(
            Box::new(QvmUi::empty()),
            Box::new(GuestKind::Fake(FakeCgame::new(false))),
            None,
        )))
        .unwrap();
        let paks = honest_paks();
        let mut console = Vec::new();
        let mut errors = Vec::new();
        let step = host.state.core
            .start_demo_playback(b"demos/assembled.dm_71", true, 71);
        for effect in step.effects {
            if let Effect::Console { line, .. } = effect {
                console.push(line);
            }
        }
        let mut final_hash = 0_u64;
        let mut final_valid = false;
        let mut final_map = Vec::new();
        let mut offset = 0usize;
        while offset + 8 <= demo_bytes.len() {
            let seq = i32::from_le_bytes(demo_bytes[offset..offset + 4].try_into().unwrap());
            let len = i32::from_le_bytes(demo_bytes[offset + 4..offset + 8].try_into().unwrap());
            if len < 0 {
                break;
            }
            let len = len as usize;
            if offset + 8 + len > demo_bytes.len() {
                break;
            }
            let record = &demo_bytes[offset..offset + 8 + len];
            let step = host.feed_demo(record, false, seq * 50, &paks);
            for effect in step.effects.effects {
                match effect {
                    Effect::Console { line, .. } => console.push(line),
                    Effect::Error { reason, .. } => errors.push(reason),
                    _ => {}
                }
            }
            if host.state.core.snap.summary.valid {
                final_hash = client_state_hash(&host.state.core);
                final_valid = true;
                final_map = host.state.core.mapname.clone();
            }
            offset += 8 + len;
        }
        (final_hash, final_valid, final_map, console, errors)
    };
    let (playback_hash, playback_valid, playback_map, _playback_console, playback_errors) =
        playback;
    let demo_ok = demo_started
        && demo_bytes.len() > 64
        && playback_valid
        && playback_map == recorded_map
        && playback_hash == recorded_hash
        && playback_errors.is_empty();
    legs.insert(
        "demo-playback",
        (
            demo_ok,
            format!(
                "{label} started={demo_started} bytes={} valid={playback_valid} map_match={} hash_match={} errors={}",
                demo_bytes.len(),
                playback_map == recorded_map,
                playback_hash == recorded_hash,
                playback_errors.len()
            ),
        ),
    );

    // Pure refusal: Delta reports wrong checksums and is dropped
    // with the C wording; the fault sends the honest report instead.
    let delta_seat = scenario.clients[4].seat;
    let report = if fault == FaultKind::Pure {
        ClientCore::expected_pure_report(&honest_paks()).unwrap()
    } else {
        b"cp 30 111 -222 @ 999 888".to_vec()
    };
    let _ = scenario.clients[4]
        .host.state.core
        .add_reliable_command(&report, false);
    scenario.ticks(6);
    let delta_dropped = delta_seat
        .is_some_and(|seat| scenario.host.server().seats()[seat].state != SeatState::Active);
    let unpure_seen = scenario
        .console
        .iter()
        .any(|line| contains(line, b"Unpure Client"))
        || scenario.clients.iter().any(|client| {
            client.console_contains(b"Unpure")
                || client.errors.iter().any(|line| contains(line, b"Unpure"))
        });
    legs.insert(
        "pure-refusal",
        (
            delta_dropped && unpure_seen,
            format!("{label} delta_dropped={delta_dropped} unpure_seen={unpure_seen}"),
        ),
    );

    // Reconnect: Delta comes back with a fresh client challenge and
    // reaches Active with gamestate and a snapshot again.
    let snaps_delta_before = scenario.clients[4].snap_times.len();
    if fault == FaultKind::Reconnect {
        let step = scenario.clients[4].host.disconnect(b"reconnect fault");
        scenario.clients[4].capture(step);
        scenario.ticks(6);
    } else {
        let step = scenario.clients[4].host.reconnect(scenario.now, 9999);
        scenario.clients[4].capture(step);
        scenario.clients[4].cgame_started = false;
        scenario.pump();
        for _ in 0..40 {
            scenario.tick();
            if scenario.clients[4].host.state.core.state == SessionState::Active {
                break;
            }
        }
        scenario.ticks(4);
    }
    let reconnected = scenario.clients[4].host.state.core.state == SessionState::Active
        && !scenario.clients[4].host.state.core.mapname.is_empty()
        && scenario.clients[4].snap_times.len() > snaps_delta_before;
    legs.insert(
        "reconnect",
        (
            reconnected,
            format!(
                "{label} state={:?} mapname={} snaps={snaps_delta_before}->{}",
                scenario.clients[4].host.state.core.state,
                String::from_utf8_lossy(&scenario.clients[4].host.state.core.mapname),
                scenario.clients[4].snap_times.len()
            ),
        ),
    );

    // Cgame guests: init ran everywhere; draws ran (real QVM for the
    // local client when the cgame asset is present).
    let draws: Vec<String> = scenario
        .clients
        .iter()
        .map(|client| match &client.fake_stats {
            Some(stats) => {
                let stats = stats.borrow();
                format!("fake:{}/{}", stats.inits, stats.draws)
            }
            None => format!("real:traps={}", client.host.state.cgame_events),
        })
        .collect();
    let guests_ok = scenario
        .clients
        .iter()
        .all(|client| match &client.fake_stats {
            Some(stats) => {
                let stats = stats.borrow();
                stats.inits >= 1 && stats.draws >= 1
            }
            None => client.real_guest && client.host.state.cgame_loaded && client.host.state.cgame_events > 0,
        });
    legs.insert(
        "qvm-guests",
        (
            guests_ok,
            format!(
                "{label} guests={} errors={:?}",
                draws.join(","),
                scenario.clients[0]
                    .errors
                    .iter()
                    .map(|line| String::from_utf8_lossy(line).into_owned())
                    .collect::<Vec<_>>()
            ),
        ),
    );

    let snapshots: usize = scenario.clients.iter().map(|c| c.snap_times.len()).sum();
    let usercmds = engine_mut(&mut scenario.host).thought.len();
    let ledger = vec![format!(
        "ledger family={label} clients=5 seats={} bots={} datagrams={} delivered={} dropped={} duplicated={} reordered={} delayed={} frames={} snapshots={snapshots} usercmds={usercmds} demo_bytes={} demo_hash={:016x} recorded_hash={:016x}",
        seats.len(),
        bot_seats.len(),
        scenario.stats.datagrams,
        scenario.stats.delivered,
        scenario.stats.dropped,
        scenario.stats.duplicated,
        scenario.stats.reordered,
        scenario.stats.delayed,
        scenario.stats.frames,
        demo_bytes.len(),
        playback_hash,
        recorded_hash,
    )];
    FamilyResult {
        legs,
        stats: scenario.stats,
        ledger,
        snapshots,
        usercmds,
        demo_hash: playback_hash,
    }
}

// ---- optional real assets ----------------------------------------------

/// Real qagame init/run-frame leg (assets only): the pack game guest
/// beside the Rust server host on the real BSP. Returns a ledger line
/// and whether init located entities and ran frames.
fn real_qagame_leg(assets: &Assets) -> Option<(bool, String)> {
    let (image, bsp) = (assets.qagame.as_ref()?, assets.bsp.as_ref()?);
    let mut space = server::Space::default();
    if space.load(bsp, &mut Default::default()).is_err() {
        return Some((false, "ledger real_qagame=bsp-load-failed".to_string()));
    }
    let entity_text = space.entity_bytes().map(|b| b.to_vec()).unwrap_or_default();
    let mut files = BTreeMap::new();
    files.insert(b"baseoa/ok.pk3".to_vec(), vec![7u8; 12]);
    let engine = FakeEngine {
        now: 10_000,
        outbox: Vec::new(),
        addresses: Vec::new(),
        channels: (0..SEATS).map(|_| None).collect(),
        setups: Vec::new(),
        files,
        open: BTreeMap::new(),
        next_handle: 0,
        checksums: PakChecksums {
            loaded: b"111 -222 333 ".to_vec(),
            referenced: b"111 -222 333 444 ".to_vec(),
            loaded_names: b"baseoa/ok".to_vec(),
            referenced_names: b"baseoa/ok".to_vec(),
            loaded_pure: Vec::new(),
        },
        thought: Vec::new(),
        send_errors: Vec::new(),
    };
    // The adapter loads vm/qagame.qvm through the engine FS
    // at init; seed it with the pack image.
    let mut engine = engine;
    engine
        .files
        .insert(b"vm/qagame.qvm".to_vec(), image.clone());
    let mut host = ServerHost::new(
        Composition {
            server: runtime::qagame::new,
            client: Some(runtime::client_game::new),
        },
        Box::new(engine),
    );
    host.server_mut().resize(SEATS, 1024);
    host.server_mut().resize_snapshot_entities(SEATS, true);
    let _ = host.server_mut().clear_world(&space);
    host.set_space(space);
    host.set_entity_parse(entity_text);
    host.set_trap_facts(TrapFacts {
        max_clients: SEATS as i32,
        live: true,
        loading: true,
        dedicated: true,
        trig: |angle| (angle.sin(), angle.cos()),
        ..TrapFacts::default()
    });
    let mut ok = true;
    let mut detail = String::new();
    match host.spawn_game(InitInfo {
        level_time: 5_000,
        random_seed: 42,
        restart: false,
    }) {
        Ok(()) => {}
        Err(fault) => {
            ok = false;
            detail.push_str(&format!(" init_fault={fault:?}"));
        }
    }
    for frame in 0..20 {
        match host.frame_step(FrameStep::Tick {
            time: 5_000 + frame * 50,
        }) {
            Ok(()) => {}
            Err(fault) => {
                ok = false;
                detail.push_str(&format!(" frame_fault={fault:?}"));
                break;
            }
        }
    }
    let located = usize::from(host.located().is_some());
    (
        ok && located > 0,
        format!("ledger real_qagame=1 located={located}{detail}"),
    )
        .into()
}

/// Real pack-demo replay (assets only): per-demo state hashes as a
/// printed regression ledger, never compared goldens.
fn real_demo_ledger(assets: &Assets) -> (bool, Vec<String>) {
    let mut lines = Vec::new();
    let mut all_ok = true;
    let mut total_snapshots = 0usize;
    for (name, bytes) in &assets.demos {
        let protocol: i32 = name
            .rsplit(".dm_")
            .next()
            .and_then(|tail| tail.parse().ok())
            .unwrap_or(71);
        let mut core = ClientCore::default();
        core.settings.shownet = 2;
        let paks = honest_paks();
        let _ = core.start_demo_playback(name.as_bytes(), true, protocol);
        let mut messages = 0usize;
        let mut snapshots = 0usize;
        let mut gamestates = 0usize;
        let mut server_commands = 0usize;
        let mut errors = 0usize;
        let mut final_hash = 0_u64;
        let mut final_valid = false;
        let mut final_map = Vec::new();
        let mut final_snap_time = 0;
        let mut offset = 0usize;
        while offset + 8 <= bytes.len() {
            let seq = i32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
            let len = i32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap());
            if len < 0 {
                break;
            }
            let len = len as usize;
            if offset + 8 + len > bytes.len() {
                break;
            }
            let record = &bytes[offset..offset + 8 + len];
            let step = core.feed_demo(record, false, seq * 50, &paks);
            messages += 1;
            for effect in &step.effects {
                match effect {
                    Effect::Console { line, .. } => {
                        if contains(line, b"svc_snapshot") {
                            snapshots += 1;
                        }
                        if contains(line, b"svc_gamestate") {
                            gamestates += 1;
                        }
                        if contains(line, b"svc_serverCommand") {
                            server_commands += 1;
                        }
                    }
                    Effect::Error { .. } => errors += 1,
                    _ => {}
                }
            }
            if core.snap.summary.valid {
                final_hash = client_state_hash(&core);
                final_valid = true;
                final_map = core.mapname.clone();
                final_snap_time = core.snap.summary.server_time_ms;
            }
            offset += 8 + len;
        }
        total_snapshots += snapshots;
        let ok = final_valid && errors == 0 && snapshots > 0;
        all_ok &= ok;
        lines.push(format!(
            "ledger demo={name} messages={messages} gamestates={gamestates} snapshots={snapshots} server_commands={server_commands} mapname={} final_snap_time={final_snap_time} state_hash={final_hash:016x} errors={errors}",
            String::from_utf8_lossy(&final_map)
        ));
    }
    lines.push(format!(
        "ledger demos={} total_snapshots={total_snapshots}",
        assets.demos.len()
    ));
    (all_ok, lines)
}

fn run(fault: FaultKind, assets: &Assets) {
    let has_assets = assets.qagame.is_some() && assets.cgame.is_some() && !assets.demos.is_empty();
    println!(
        "ledger assets={} demos={}",
        usize::from(has_assets),
        assets.demos.len()
    );
    let memory = run_family(fault, false, assets);
    let udp = run_family(fault, true, assets);
    for line in &memory.ledger {
        println!("{line}");
    }
    for line in &udp.ledger {
        println!("{line}");
    }
    let mut stats = memory.stats;
    stats.add(udp.stats);
    println!(
        "ledger clients=10 scenarios=2 datagrams={} delivered={} dropped={} duplicated={} reordered={} delayed={} frames={} snapshots={} usercmds={} demo_hash={:016x}",
        stats.datagrams,
        stats.delivered,
        stats.dropped,
        stats.duplicated,
        stats.reordered,
        stats.delayed,
        stats.frames,
        memory.snapshots + udp.snapshots,
        memory.usercmds + udp.usercmds,
        memory.demo_hash,
    );
    // Required legs: both transports must pass the shared legs; the
    // transport legs name each family.
    let shared = [
        "local-four-remote",
        "bots",
        "impairment",
        "reconnect",
        "pure-refusal",
        "packet-external-paks",
        "demo-playback",
        "qvm-guests",
    ];
    for leg in shared {
        let (memory_ok, memory_detail) = &memory.legs[leg];
        let (udp_ok, udp_detail) = &udp.legs[leg];
        let ok = *memory_ok && *udp_ok;
        println!(
            "{} {leg} {memory_detail} | {udp_detail}",
            if ok { "leg-pass" } else { "leg-fail" }
        );
    }
    let sequencing_ok = memory.legs["sequencing"].0 && udp.legs["sequencing"].0;
    println!(
        "{} sequencing {} | {}",
        if sequencing_ok {
            "leg-pass"
        } else {
            "leg-fail"
        },
        memory.legs["sequencing"].1,
        udp.legs["sequencing"].1
    );
    let memory_ok = memory.legs.values().all(|(ok, _)| *ok);
    let udp_ok = udp.legs.values().all(|(ok, _)| *ok);
    println!(
        "{} in-memory-transport family=memory legs={}",
        if memory_ok { "leg-pass" } else { "leg-fail" },
        memory.legs.len()
    );
    println!(
        "{} udp-transport family=udp legs={}",
        if udp_ok { "leg-pass" } else { "leg-fail" },
        udp.legs.len()
    );
    if has_assets {
        if let Some((ok, line)) = real_qagame_leg(assets) {
            println!("{line}");
            println!(
                "{} real-qagame {}",
                if ok { "leg-pass" } else { "leg-fail" },
                line
            );
        }
        let (ok, lines) = real_demo_ledger(assets);
        for line in &lines {
            println!("{line}");
        }
        println!(
            "{} real-demo-ledger demos={}",
            if ok { "leg-pass" } else { "leg-fail" },
            assets.demos.len()
        );
    }
}
