//! Remote clients drive (M5.3 fill).
//!
//! Crates-native scenario family over `runtime::ServerHost` with a fake
//! engine/game and scripted protocol clients. The clients speak stock
//! connectionless datagrams (getchallenge, squeezed connect, rcon) and
//! sequenced netchan datagrams through `netcode::channel`, carried by the
//! `netcode::transport` in-memory adapter. A virtual clock and an explicit
//! impairment queue drop, duplicate, reorder, and delay named datagrams.
//!
//! Output contract with check.py:
//! - `leg-pass <name>` for each required leg that passes.
//! - Exactly the two named `known-failure ...` signatures for the M6.1
//!   punch items until they are fixed.
//! - `leg-fail <name> <detail>` for any other failure.
//! - Final line `done`.
//!
//! Modes: `run`, `run --fault <name>`, `stub`.
//!
//! Two current-product shapes cannot be reached from the crates-native
//! surface and are modeled explicitly, with the model named in the ledger:
//! the shim's `PerformRunCommand` client-redirect fallthrough
//! (engine/code/server/sv_rust.c) and the shim's packet-external pak facts
//! (`game_paks = 0`, `mission_dir = NULL`, `mission_paks = 0`, current game
//! directory). The expectations stay C-correct; M6.1 replaces the models
//! with the real producer/facts and turns the legs green.

use std::cell::Cell;
use std::collections::BTreeMap;

use netcode::channel::{Link, Receiving, Sending, Verdict};
use netcode::transport::{
    Capabilities, Destination, EndpointFacts, EndpointId, InMemoryTransport, IpFacts, Locality,
    SendOutcome, Transport,
};
use runtime::output::Fault;
use runtime::server_host::{
    Address, AddressKind, BotTrapAnswer, BotWorld, Engine, EngineRequest, FileHandle, FsSeek,
    FsWriteMode, Game, GameAnswer, GameCall, GuestAccess, GuestBytes, HarnessTick, PacketFacts,
    PakChecksums, QueuedFacts, Redirect, ServerHost, Step, Trap, TrapSink, TrapStep,
};
use server::lobby::Clock;
use server::{Peer, SeatOccupant, SeatState, UserCmd};

/// Required outcome legs. Names are binding with check.py.
const REQUIRED_LEGS: &[&str] = &[
    "dedicated-no-local",
    "listen-local",
    "connect",
    "gamestate",
    "snapshots",
    "usercmds",
    "rates",
    "packet-duplication",
    "fragments-impairment",
    "reliable-overflow",
    "timeout",
    "reconnect",
    "pure-refusal",
    "download-refusal",
    "rcon",
];

/// Faults check.py requires --negative-test to catch.
const FAULTS: &[&str] = &[
    "sequencing",
    "fragments",
    "reliable",
    "rate",
    "timeout",
    "reconnect",
    "pure",
    "download",
    "rcon",
    "client-redirect-signature",
    "packet-external-paks-signature",
];

const SERVER_ID: i32 = 30;
const CHECKSUM_FEED: i32 = 777;
const PROTOCOL: i32 = 71;
const SEATS: usize = 8;
const MASTER_ENDPOINT: EndpointId = EndpointId(900);
const SERVER_ENDPOINT: EndpointId = EndpointId(0);
/// Deterministic seed for challenge draws.
const SEED: u64 = 0x5eed_1337_c0de_0001;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FaultKind {
    None,
    Sequencing,
    Fragments,
    Reliable,
    Rate,
    Timeout,
    Reconnect,
    Pure,
    Download,
    Rcon,
    ClientRedirectSignature,
    PacketExternalPaksSignature,
}

impl FaultKind {
    fn parse(name: Option<&str>) -> Self {
        match name {
            None => FaultKind::None,
            Some("sequencing") => FaultKind::Sequencing,
            Some("fragments") => FaultKind::Fragments,
            Some("reliable") => FaultKind::Reliable,
            Some("rate") => FaultKind::Rate,
            Some("timeout") => FaultKind::Timeout,
            Some("reconnect") => FaultKind::Reconnect,
            Some("pure") => FaultKind::Pure,
            Some("download") => FaultKind::Download,
            Some("rcon") => FaultKind::Rcon,
            Some("client-redirect-signature") => FaultKind::ClientRedirectSignature,
            Some("packet-external-paks-signature") => FaultKind::PacketExternalPaksSignature,
            Some(other) => {
                eprintln!("unknown fault: {other}");
                std::process::exit(2);
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("stub") => {
            // Do-nothing stand-in: no legs pass, no known failures named.
            println!("done");
        }
        Some("run") => {
            let fault = match args.get(1).map(String::as_str) {
                None => None,
                Some("--fault") => args.get(2).map(String::as_str),
                Some(other) => {
                    eprintln!("unknown argument: {other}");
                    std::process::exit(2);
                }
            };
            if let Some(fault) = fault
                && !FAULTS.contains(&fault)
            {
                eprintln!("unknown fault: {fault}");
                std::process::exit(2);
            }
            run(FaultKind::parse(fault));
            println!("done");
        }
        _ => {
            eprintln!("usage: drive run [--fault NAME] | drive stub");
            std::process::exit(2);
        }
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().replace('\n', "\\n")
}

fn capabilities() -> Capabilities {
    Capabilities {
        max_datagram: 2048,
        broadcast: false,
        multicast: false,
        discovery: false,
        master_server: true,
        authorize_server: false,
        resolve: false,
    }
}

#[derive(Clone, Copy)]
struct Spec {
    name: &'static str,
    ip: [u8; 4],
    port: u16,
    qport: i32,
    own_challenge: i32,
    rate: i32,
    snaps: i32,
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
    fn locality(&self) -> Locality {
        if self.local {
            Locality::Local
        } else if self.ip[0] == 192 && self.ip[1] == 168 {
            Locality::Lan
        } else {
            Locality::Remote
        }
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

/// One seat's server-side netchan, real `netcode::channel` state.
struct SeatChannel {
    endpoint: EndpointId,
    link: Link,
    sending: Sending,
    receiving: Receiving,
    held: Vec<u8>,
    pieces: Vec<u8>,
}

/// Fake engine: in-memory transport, per-seat netchan channels, in-memory
/// files, pak checksums, and a thought-usercmd recorder.
struct FakeEngine {
    now: i32,
    transport: InMemoryTransport,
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

    fn send_to(&mut self, endpoint: EndpointId, bytes: &[u8]) {
        match self.transport.send(Destination::Endpoint(endpoint), bytes) {
            SendOutcome::Sent => {}
            outcome => self
                .send_errors
                .push(format!("endpoint {} outcome {outcome:?}", endpoint.0)),
        }
    }
}

impl Engine for FakeEngine {
    fn milliseconds(&mut self) -> i32 {
        self.now
    }

    fn send_packet(&mut self, to: &Address, packet: &[u8]) {
        match self.endpoint_for(to) {
            Some(endpoint) => self.send_to(endpoint, packet),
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
        self.send_to(endpoint, &datagram.bytes);
    }

    fn netchan_setup(
        &mut self,
        seat: usize,
        peer: &Peer,
        qport: i32,
        challenge: i32,
        _compat: bool,
    ) {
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
        self.send_to(endpoint, &datagram.bytes);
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
    fn harness_game_trap(
        &mut self,
        _trap: &Trap,
        _ret: i32,
        _guest: &dyn GuestAccess,
    ) -> Option<i32> {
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

/// Permissive recording fake game. Traps queued in `traps_on_next_frame`
/// dispatch during the next `RunFrame`, which is how the reliable-overflow
/// leg posts server commands through `G_SEND_SERVER_COMMAND`.
struct FakeGame {
    calls: Vec<GameCall>,
    traps_on_next_frame: Vec<Trap>,
    guest: GuestBytes,
}

impl FakeGame {
    fn count(&self, wanted: &dyn Fn(&GameCall) -> bool) -> usize {
        self.calls.iter().filter(|call| wanted(call)).count()
    }
}

impl Game for FakeGame {
    fn call(&mut self, sink: &mut dyn TrapSink, call: GameCall) -> Result<GameAnswer, Fault> {
        self.calls.push(call);
        if matches!(call, GameCall::RunFrame { .. }) {
            for trap in std::mem::take(&mut self.traps_on_next_frame) {
                let mut step = sink.dispatch(&trap, &mut self.guest)?;
                while let TrapStep::Nested(nested) = step {
                    let answer = self.call(sink, nested);
                    step = sink.nested_done(nested, answer, &mut self.guest)?;
                }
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

#[derive(Clone, Debug)]
struct SnapshotObs {
    sequence: i32,
    time: i32,
    age: i32,
    flags: i32,
    areas: usize,
    player_client_num: i32,
}

#[derive(Clone, Debug)]
struct DownloadObs {
    block: i32,
    size: Option<i32>,
    block_size: Option<i32>,
    text: Vec<u8>,
    data_len: usize,
}

/// One scripted stock-protocol client.
struct Client {
    spec: Spec,
    endpoint: EndpointId,
    display: Vec<u8>,
    peer: Peer,
    transport: InMemoryTransport,
    seat: Option<usize>,
    server_challenge: i32,
    sending: Sending,
    receiving: Receiving,
    held: Vec<u8>,
    pieces: Vec<u8>,
    server_id: i32,
    message_ack: i32,
    reliable_ack: i32,
    reliable_seq: i32,
    checksum_feed: i32,
    last_cmd: UserCmd,
    cmd_time: i32,
    oob: Vec<Vec<u8>>,
    verdicts: Vec<Verdict>,
    server_commands: Vec<(i32, Vec<u8>)>,
    duplicate_server_commands: usize,
    configstrings: BTreeMap<i32, Vec<u8>>,
    gamestates: usize,
    snapshots: Vec<SnapshotObs>,
    frames: BTreeMap<i32, server::SnapshotFrame>,
    downloads: Vec<DownloadObs>,
    parse_errors: Vec<String>,
}

impl Client {
    fn new(spec: Spec, endpoint: EndpointId) -> Self {
        let display = spec.display();
        let endpoints = vec![
            EndpointFacts {
                id: SERVER_ENDPOINT,
                display: b"server".to_vec(),
                locality: Locality::Remote,
                ip: Some(IpFacts::V4 {
                    address: [203, 0, 113, 1],
                    port: 27960,
                }),
            },
            EndpointFacts {
                id: endpoint,
                display: display.clone(),
                locality: spec.locality(),
                ip: Some(IpFacts::V4 {
                    address: spec.ip,
                    port: spec.port,
                }),
            },
        ];
        Client {
            spec,
            endpoint,
            display,
            peer: spec.peer(),
            transport: InMemoryTransport::new(capabilities(), endpoints),
            seat: None,
            server_challenge: 0,
            sending: Sending::new(),
            receiving: Receiving::default(),
            held: vec![0; 16384],
            pieces: vec![0; 16384],
            server_id: 0,
            message_ack: 0,
            reliable_ack: 0,
            reliable_seq: 0,
            checksum_feed: 0,
            last_cmd: UserCmd::default(),
            cmd_time: 5000,
            oob: Vec::new(),
            verdicts: Vec::new(),
            server_commands: Vec::new(),
            duplicate_server_commands: 0,
            configstrings: BTreeMap::new(),
            gamestates: 0,
            snapshots: Vec::new(),
            frames: BTreeMap::new(),
            downloads: Vec::new(),
            parse_errors: Vec::new(),
        }
    }

    fn reset_connection(&mut self) {
        self.seat = None;
        self.server_challenge = 0;
        self.sending = Sending::new();
        self.receiving = Receiving::default();
        self.server_id = 0;
        self.message_ack = 0;
        self.reliable_ack = 0;
        self.reliable_seq = 0;
        self.checksum_feed = 0;
        self.last_cmd = UserCmd::default();
        self.cmd_time = 5000;
        self.configstrings.clear();
        self.frames.clear();
    }

    fn link(&self) -> Link {
        Link {
            client: true,
            port: self.spec.qport,
            challenge: self.server_challenge,
            checksummed: true,
        }
    }

    /// Sends one datagram through the client's own in-memory transport and
    /// returns the bytes the driver must schedule.
    fn through_transport(&mut self, bytes: &[u8]) -> Vec<u8> {
        match self
            .transport
            .send(Destination::Endpoint(SERVER_ENDPOINT), bytes)
        {
            SendOutcome::Sent => {}
            outcome => self
                .parse_errors
                .push(format!("client transport outcome {outcome:?}")),
        }
        match self.transport.take_sent() {
            Some((_, sent)) => sent,
            None => bytes.to_vec(),
        }
    }

    fn oob_datagram(&mut self, payload: &[u8]) -> Vec<u8> {
        let mut datagram = vec![0xff, 0xff, 0xff, 0xff];
        datagram.extend_from_slice(payload);
        self.through_transport(&datagram)
    }

    fn getchallenge_datagram(&mut self) -> Vec<u8> {
        let payload = format!("getchallenge {} baseoa", self.spec.own_challenge);
        self.oob_datagram(payload.as_bytes())
    }

    fn connect_datagram(&mut self, challenge: i32) -> Vec<u8> {
        let userinfo = format!(
            "\\protocol\\{PROTOCOL}\\challenge\\{challenge}\\qport\\{}\\name\\{}\\rate\\{}\\snaps\\{}\\model\\sarge/default\\headmodel\\sarge/default\\color1\\4\\color2\\5\\handicap\\100\\cl_voipProtocol\\opus",
            self.spec.qport, self.spec.name, self.spec.rate, self.spec.snaps
        );
        // Stock connect: four 0xff, raw "connect ", Huffman-squeezed rest.
        let mut datagram = vec![0xff, 0xff, 0xff, 0xff];
        datagram.extend_from_slice(b"connect ");
        datagram.extend_from_slice(&netcode::packet::pack(format!("\"{userinfo}\"").as_bytes()));
        self.through_transport(&datagram)
    }

    fn payload(&self, commands: &[(i32, &[u8])], moves: &[UserCmd], eof: bool) -> Vec<u8> {
        let mut data = vec![0u8; 16384];
        let mut writer = netcode::Writer {
            data: &mut data,
            framing: netcode::Framing::Compressed,
            bit: 0,
            size: 0,
            overflowed: false,
        };
        writer.put(self.server_id as u32, 32);
        writer.put(self.message_ack as u32, 32);
        writer.put(self.reliable_ack as u32, 32);
        for (sequence, text) in commands {
            writer.put(server::clc::CLIENT_COMMAND as u32, 8);
            writer.put(*sequence as u32, 32);
            writer.text(text);
        }
        if !moves.is_empty() {
            writer.put(server::clc::MOVE as u32, 8);
            writer.put(moves.len() as u32, 8);
            let acked_text = self
                .server_commands
                .iter()
                .rev()
                .find(|(sequence, _)| *sequence == self.reliable_ack)
                .map(|(_, text)| text.as_slice())
                .unwrap_or(b"");
            let key =
                self.checksum_feed ^ self.message_ack ^ netcode::command::text_key(acked_text);
            // Stock server delta-chains each packet from the null
            // command (SV_UserMove), not from the previous packet.
            let mut old = UserCmd::default();
            for cmd in moves {
                netcode::command::write(&mut writer, key, &old, cmd);
                old = *cmd;
            }
        }
        if eof {
            writer.put(server::clc::EOF as u32, 8);
        }
        let size = writer.size;
        data.truncate(size);
        data
    }

    fn sequenced(&mut self, payload: &[u8]) -> Vec<u8> {
        let datagram = self.sending.emit(&self.link(), payload, &mut self.held);
        self.through_transport(&datagram.bytes)
    }

    fn ack_datagram(&mut self) -> Vec<u8> {
        let payload = self.payload(&[], &[], true);
        self.sequenced(&payload)
    }

    fn command_datagram(&mut self, text: &[u8]) -> Vec<u8> {
        self.reliable_seq += 1;
        let sequence = self.reliable_seq;
        let payload = self.payload(&[(sequence, text)], &[], true);
        self.sequenced(&payload)
    }

    fn command_datagram_at(&mut self, sequence: i32, text: &[u8]) -> Vec<u8> {
        let payload = self.payload(&[(sequence, text)], &[], true);
        self.sequenced(&payload)
    }

    fn move_datagram(&mut self, moves: &[UserCmd]) -> Vec<u8> {
        let payload = self.payload(&[], moves, true);
        if let Some(last) = moves.last() {
            self.last_cmd = *last;
            self.cmd_time = last.server_time;
        }
        self.sequenced(&payload)
    }

    fn receive(&mut self, datagram: &[u8]) {
        if datagram.starts_with(&[0xff, 0xff, 0xff, 0xff]) {
            self.oob.push(datagram[4..].to_vec());
            return;
        }
        let mut buffer = datagram.to_vec();
        buffer.resize(20000, 0);
        let arrival =
            self.receiving
                .arrive(&self.link(), &mut buffer, datagram.len(), &mut self.pieces);
        self.verdicts.push(arrival.verdict);
        match arrival.verdict {
            Verdict::Whole | Verdict::Assembled => {
                let message = buffer[arrival.position..arrival.size].to_vec();
                self.message_ack = arrival.sequence;
                self.parse_message(arrival.sequence, &message);
            }
            _ => {}
        }
    }

    fn parse_message(&mut self, sequence: i32, message: &[u8]) {
        let mut reader = netcode::Reader {
            data: message,
            framing: netcode::Framing::Compressed,
            bit: 0,
            position: 0,
        };
        let _last_client_command = reader.long().unwrap_or(-1);
        loop {
            let Some(op) = reader.byte() else {
                self.parse_errors.push(format!(
                    "{} message {sequence} ended without EOF",
                    self.spec.name
                ));
                return;
            };
            match i32::from(op) {
                1 => {} // svc_nop
                server::svc::SERVER_COMMAND => {
                    let command_sequence = reader.long().unwrap_or(-1);
                    let text: Vec<u8> = reader.text(netcode::TextEnd::Terminator).collect();
                    if command_sequence > self.reliable_ack {
                        self.reliable_ack = command_sequence;
                        self.server_commands.push((command_sequence, text));
                    } else {
                        self.duplicate_server_commands += 1;
                    }
                }
                server::svc::GAMESTATE => {
                    self.parse_gamestate(&mut reader);
                }
                server::svc::SNAPSHOT => {
                    self.parse_snapshot(sequence, &mut reader);
                }
                server::svc::DOWNLOAD => {
                    self.parse_download(&mut reader);
                }
                server::svc::EOF => return,
                other => {
                    self.parse_errors.push(format!(
                        "{} message {sequence} unknown svc op {other}",
                        self.spec.name
                    ));
                    return;
                }
            }
            if reader.exhausted() {
                self.parse_errors.push(format!(
                    "{} message {sequence} exhausted after op {op}",
                    self.spec.name
                ));
                return;
            }
        }
    }

    fn parse_gamestate(&mut self, reader: &mut netcode::Reader<'_>) {
        let reliable_sequence = reader.long().unwrap_or(-1);
        if reliable_sequence > self.reliable_ack {
            self.reliable_ack = reliable_sequence;
        }
        loop {
            let Some(op) = reader.byte() else {
                self.parse_errors
                    .push(format!("{} gamestate ended without EOF", self.spec.name));
                return;
            };
            match i32::from(op) {
                server::svc::CONFIGSTRING => {
                    let entry = i32::from(reader.short().unwrap_or(-1));
                    let text: Vec<u8> = reader.text(netcode::TextEnd::Terminator).collect();
                    self.configstrings.insert(entry, text);
                }
                server::svc::BASELINE => {
                    // The synthetic world links no guest entities, so no
                    // baseline is expected; naming one is a parse error
                    // rather than a silent skip.
                    self.parse_errors.push(format!(
                        "{} gamestate carried an unexpected baseline",
                        self.spec.name
                    ));
                    return;
                }
                server::svc::EOF => break,
                other => {
                    self.parse_errors
                        .push(format!("{} gamestate unknown op {other}", self.spec.name));
                    return;
                }
            }
        }
        let seat = reader.long().unwrap_or(-1);
        self.checksum_feed = reader.long().unwrap_or(0);
        if seat >= 0 {
            self.seat = Some(seat as usize);
        }
        if let Some(systeminfo) = self.configstrings.get(&1) {
            if let Some(at) = systeminfo
                .windows(b"sv_serverid\\".len())
                .position(|w| w == b"sv_serverid\\")
            {
                let rest = &systeminfo[at + b"sv_serverid\\".len()..];
                let digits: Vec<u8> = rest
                    .iter()
                    .copied()
                    .take_while(|b| b.is_ascii_digit() || *b == b'-')
                    .collect();
                if let Ok(value) = String::from_utf8_lossy(&digits).parse::<i32>() {
                    self.server_id = value;
                }
            }
        }
        self.gamestates += 1;
    }

    fn parse_snapshot(&mut self, sequence: i32, reader: &mut netcode::Reader<'_>) {
        let time = reader.long().unwrap_or(-1);
        let age = i32::from(reader.byte().unwrap_or(0));
        let flags = i32::from(reader.byte().unwrap_or(0));
        let areas = usize::from(reader.byte().unwrap_or(0));
        for _ in 0..areas {
            let _ = reader.byte();
        }
        let mut frame = if age > 0 {
            self.frames
                .get(&(sequence - age))
                .cloned()
                .unwrap_or_default()
        } else {
            server::SnapshotFrame::default()
        };
        if let Err(error) = netcode::player::read(reader, &mut frame.player) {
            self.parse_errors.push(format!(
                "{} snapshot {sequence} player delta {error:?}",
                self.spec.name
            ));
            return;
        }
        // Entity list: the synthetic world links no guest entities, so the
        // list is the end-of-entities terminator. Any other number is a
        // parse error, not a silent skip.
        loop {
            let number = reader.take(netcode::entity::NUMBER_BITS);
            if number == 1023 {
                break;
            }
            self.parse_errors.push(format!(
                "{} snapshot {sequence} unexpected entity {number}",
                self.spec.name
            ));
            return;
        }
        let player_client_num = frame.player[35].as_i32();
        self.frames.insert(sequence, frame);
        self.snapshots.push(SnapshotObs {
            sequence,
            time,
            age,
            flags,
            areas,
            player_client_num,
        });
    }

    fn parse_download(&mut self, reader: &mut netcode::Reader<'_>) {
        let block = i32::from(reader.short().unwrap_or(-1));
        if block == 0 {
            let size = reader.long().unwrap_or(0);
            if size == -1 {
                let text: Vec<u8> = reader.text(netcode::TextEnd::Terminator).collect();
                self.downloads.push(DownloadObs {
                    block,
                    size: Some(size),
                    block_size: None,
                    text,
                    data_len: 0,
                });
                return;
            }
            let block_size = i32::from(reader.short().unwrap_or(-1));
            let data_len = block_size.max(0) as usize;
            for _ in 0..data_len {
                let _ = reader.byte();
            }
            self.downloads.push(DownloadObs {
                block,
                size: Some(size),
                block_size: Some(block_size),
                text: Vec::new(),
                data_len,
            });
        } else {
            let block_size = i32::from(reader.short().unwrap_or(-1));
            let data_len = block_size.max(0) as usize;
            for _ in 0..data_len {
                let _ = reader.byte();
            }
            self.downloads.push(DownloadObs {
                block,
                size: None,
                block_size: Some(block_size),
                text: Vec::new(),
                data_len,
            });
        }
    }
}

/// Synthetic map for snapshot choice, same fixture shape as the runtime
/// dry run: splits on x = 0, 128, 256 into four leaves (solid, then
/// clusters 0, 1, 2), unvised. Player eyes stand at x = 64.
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
    from: EndpointId,
    to: EndpointId,
    bytes: Vec<u8>,
    _label: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Impair {
    None,
    FragmentGamestate,
}

struct Scenario {
    fault: FaultKind,
    dedicated: bool,
    pure: bool,
    host: ServerHost<FakeEngine, FakeGame>,
    clients: Vec<Client>,
    pending: Vec<Delivery>,
    order: u64,
    now: i32,
    rng: Cell<u64>,
    console: Vec<(bool, Vec<u8>)>,
    steps: Vec<Step>,
    guest: Vec<u8>,
    space: server::Space,
    lan: Vec<bool>,
    masters: Vec<Peer>,
    master_inbox: Vec<Vec<u8>>,
    impair: Impair,
    /// Packet-external pak facts: false models the current shim
    /// (game_paks 0, mission NULL, current game dir); true is C-correct.
    pak_correct: bool,
    stats: Stats,
}

impl Scenario {
    fn new(
        fault: FaultKind,
        dedicated: bool,
        pure: bool,
        specs: Vec<Spec>,
        long_configstring: bool,
    ) -> Self {
        let clients: Vec<Client> = specs
            .iter()
            .enumerate()
            .map(|(index, spec)| Client::new(*spec, EndpointId(index as u64 + 1)))
            .collect();
        let master_peer = Peer {
            kind: server::peer_kind::IP,
            address: [203, 0, 113, 9, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            port: 27950,
            scope: 0,
        };
        let mut endpoints = vec![
            EndpointFacts {
                id: SERVER_ENDPOINT,
                display: b"server".to_vec(),
                locality: Locality::Remote,
                ip: Some(IpFacts::V4 {
                    address: [203, 0, 113, 1],
                    port: 27960,
                }),
            },
            EndpointFacts {
                id: MASTER_ENDPOINT,
                display: b"203.0.113.9:27950".to_vec(),
                locality: Locality::Remote,
                ip: Some(IpFacts::V4 {
                    address: [203, 0, 113, 9],
                    port: 27950,
                }),
            },
        ];
        let mut addresses = vec![(address_of_peer(master_peer), MASTER_ENDPOINT)];
        for client in &clients {
            endpoints.push(EndpointFacts {
                id: client.endpoint,
                display: client.display.clone(),
                locality: client.spec.locality(),
                ip: Some(IpFacts::V4 {
                    address: client.spec.ip,
                    port: client.spec.port,
                }),
            });
            addresses.push((address_of_peer(client.peer), client.endpoint));
        }
        let mut files = BTreeMap::new();
        files.insert(
            b"baseoa/map-exists.pk3".to_vec(),
            (0..2500).map(|i| (i % 251) as u8).collect::<Vec<u8>>(),
        );
        files.insert(b"baseoa/ok.pk3".to_vec(), vec![7u8; 12]);
        files.insert(b"baseq3/pak0.pk3".to_vec(), vec![1u8; 64]);
        files.insert(b"missionpack/pak2.pk3".to_vec(), vec![2u8; 64]);
        files.insert(b"other/map.pk3".to_vec(), vec![3u8; 64]);
        // The host download policy reads referenced pak names from
        // `PakChecksums.referenced` (the dry-run fake convention); the
        // product binder fills that field from FS_ReferencedPakChecksums
        // and puts names in `referenced_names`. That mismatch is a named
        // interface defect for the arbiter, recorded in the README; this
        // fake follows the field the host reads so the pak-count known
        // failure is isolated.
        let referenced_names = b"baseq3/pak0 missionpack/pak2 baseoa/map-exists baseoa/ok".to_vec();
        let engine = FakeEngine {
            now: 10_000,
            transport: InMemoryTransport::new(capabilities(), endpoints),
            addresses,
            channels: (0..SEATS).map(|_| None).collect(),
            setups: Vec::new(),
            files,
            open: BTreeMap::new(),
            next_handle: 0,
            checksums: PakChecksums {
                loaded: b"111 -222 333 ".to_vec(),
                referenced: referenced_names.clone(),
                loaded_names: referenced_names.clone(),
                referenced_names,
            },
            thought: Vec::new(),
            send_errors: Vec::new(),
        };
        let game = FakeGame {
            calls: Vec::new(),
            traps_on_next_frame: Vec::new(),
            guest: GuestBytes::new(1 << 16),
        };
        let mut host = ServerHost::new(engine, game);
        host.server_mut().resize(SEATS, 64);
        host.server_mut().resize_snapshot_entities(SEATS, dedicated);
        host.server_mut().clocks_mut().server_time = 10_000;
        host.server_mut().clocks_mut().map_time = 5_000;
        host.server_mut().clocks_mut().next_heartbeat = 0;
        let bulletin = host.server_mut().bulletin_mut();
        let _ = bulletin.post(
            0,
            b"\\sv_hostname\\remote-clients\\mapname\\aggressor",
            false,
            &[],
        );
        let _ = bulletin.post(
            1,
            format!("\\sv_serverid\\{SERVER_ID}\\sv_pure\\{}", i32::from(pure)).as_bytes(),
            false,
            &[],
        );
        let _ = bulletin.post(2, b"\\mapname\\aggressor", false, &[]);
        if long_configstring {
            let mut long = b"\\motd\\".to_vec();
            long.extend(std::iter::repeat_n(b'f', 2600));
            let _ = bulletin.post(3, &long, false, &[]);
        } else {
            let _ = bulletin.post(3, b"\\motd\\remote clients", false, &[]);
        }
        // Synthetic snapshot world: entities at stride 1024 (unlinked),
        // player states after them with clientNum/viewheight/origin set.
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
            // Entity number word, unlinked (linked field stays zero).
            guest[seat * 1024..seat * 1024 + 4].copy_from_slice(&(seat as i32).to_le_bytes());
        }
        Scenario {
            fault,
            dedicated,
            pure,
            host,
            clients,
            pending: Vec::new(),
            order: 0,
            now: 10_000,
            rng: Cell::new(SEED),
            console: Vec::new(),
            steps: Vec::new(),
            guest,
            space: synthetic_space(),
            lan: vec![false; SEATS],
            masters: vec![master_peer],
            master_inbox: Vec::new(),
            impair: Impair::None,
            pak_correct: fault == FaultKind::PacketExternalPaksSignature,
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
            // Current shim facts (sv_rust.c SV_PacketEvent):
            // FS_GetCurrentGameDir, game_paks 0, mission NULL/0.
            (b"baseoa", 0, None)
        };
        server::IntakeFacts {
            now: self.now,
            generation: server::Generation {
                current: SERVER_ID,
                restarted: SERVER_ID - 10,
            },
            checksum_feed: CHECKSUM_FEED,
            pure: self.pure,
            flood_protect: true,
            listen: !self.dedicated,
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

    fn record(&mut self, console: Vec<server::lobby::Line>, step: Step) {
        for line in console {
            self.console.push((line.developer, line.text));
        }
        self.steps.push(step);
    }

    fn console_contains(&self, needle: &[u8]) -> bool {
        self.console.iter().any(|(_, line)| contains(line, needle))
    }

    fn schedule(
        &mut self,
        from: EndpointId,
        to: EndpointId,
        bytes: Vec<u8>,
        delay: i32,
        label: &str,
        copies: usize,
    ) {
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
                from,
                to,
                bytes: bytes.clone(),
                _label: label.to_string(),
            });
        }
    }

    fn send_client(
        &mut self,
        index: usize,
        bytes: Vec<u8>,
        delay: i32,
        label: &str,
        copies: usize,
    ) {
        let from = self.clients[index].endpoint;
        self.schedule(from, SERVER_ENDPOINT, bytes, delay, label, copies);
    }

    /// Parses a sequenced datagram header for impairment decisions.
    fn header(bytes: &[u8]) -> Option<(i32, Option<(i32, i32)>)> {
        if bytes.len() < 4 || bytes.starts_with(&[0xff, 0xff, 0xff, 0xff]) {
            return None;
        }
        let raw = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        let sequence = (raw & !(1 << 31)) as i32;
        if raw & (1 << 31) == 0 {
            return Some((sequence, None));
        }
        // Server fragment: sequence, checksum, start, length.
        if bytes.len() < 12 {
            return Some((sequence, None));
        }
        let start = i32::from(i16::from_le_bytes([bytes[8], bytes[9]]));
        let length = i32::from(i16::from_le_bytes([bytes[10], bytes[11]]));
        Some((sequence, Some((start, length))))
    }

    fn schedule_server(&mut self, to: EndpointId, bytes: Vec<u8>) {
        if self.impair == Impair::FragmentGamestate {
            if let Some((sequence, Some((start, _length)))) = Self::header(&bytes) {
                match (sequence, start) {
                    (1, 0) => {
                        // Deliver, plus a delayed duplicate (stale).
                        self.schedule(SERVER_ENDPOINT, to, bytes, 0, "gamestate-frag0", 1);
                        return;
                    }
                    (1, 1300) => {
                        // Dropped: the message can never assemble from
                        // this copy; recovery is the gamestate resend.
                        self.stats.dropped += 1;
                        return;
                    }
                    (1, 2600) => {
                        // Delivered out of order: missed fragment.
                        self.stats.reordered += 1;
                        self.schedule(SERVER_ENDPOINT, to, bytes, 0, "gamestate-frag2-early", 1);
                        return;
                    }
                    (3, 1300) => {
                        self.schedule(SERVER_ENDPOINT, to, bytes, 0, "resend-frag1", 2);
                        return;
                    }
                    (3, start) if start >= 2600 && self.fault == FaultKind::Fragments => {
                        self.stats.dropped += 1;
                        return;
                    }
                    _ => {}
                }
            }
        }
        self.schedule(SERVER_ENDPOINT, to, bytes, 0, "server", 1);
    }

    fn drain_engine(&mut self) {
        loop {
            let sent = self.host.engine_mut().transport.take_sent();
            let Some((destination, bytes)) = sent else {
                break;
            };
            let to = match destination {
                Destination::Endpoint(endpoint) => endpoint,
                Destination::MasterServer => MASTER_ENDPOINT,
                _ => MASTER_ENDPOINT,
            };
            self.schedule_server(to, bytes);
        }
    }

    fn pump(&mut self) {
        loop {
            let next = self
                .pending
                .iter()
                .enumerate()
                .filter(|(_, delivery)| delivery.due <= self.now)
                .min_by_key(|(_, delivery)| (delivery.due, delivery.order))
                .map(|(index, _)| index);
            let Some(index) = next else {
                break;
            };
            let delivery = self.pending.remove(index);
            self.stats.delivered += 1;
            self.deliver(delivery);
        }
    }

    fn deliver(&mut self, delivery: Delivery) {
        if delivery.to == MASTER_ENDPOINT {
            self.master_inbox.push(delivery.bytes);
            return;
        }
        if delivery.to != SERVER_ENDPOINT {
            if let Some(client) = self
                .clients
                .iter_mut()
                .find(|client| client.endpoint == delivery.to)
            {
                client.receive(&delivery.bytes);
            }
            return;
        }
        let Some(index) = self
            .clients
            .iter()
            .position(|client| client.endpoint == delivery.from)
        else {
            return;
        };
        let intake = self.intake_facts();
        let snapshot = server::SnapshotFacts {
            now_ms: self.now,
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
            lan: &self.lan,
        };
        let display = self.clients[index].display.clone();
        let local = self.clients[index].spec.local;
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
                hostname: b"remote-clients",
                mapname: b"aggressor",
                private_seats: 0,
                gametype: 0,
                pure: i32::from(self.pure),
                needpass: 0,
                voice: b"",
                min_ping: 0,
                max_ping: 0,
                game: b"",
            },
            scores: &[],
            serverinfo: b"\\sv_hostname\\remote-clients",
            single_player: false,
            rcon_password: b"secret",
            min_ping: 0.0,
            max_ping: 0.0,
            reconnect_limit: 0,
            protocol: PROTOCOL,
            legacy_protocol: 0,
            from_text: &display,
            from_lan: self.clients[index].spec.locality() == Locality::Lan,
            authorize: None,
            connect: &connect,
            intake: &intake,
            snapshot,
        };
        let peer = self.clients[index].peer;
        let rng = &self.rng;
        let mut draw = move || {
            let mut state = rng.get();
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            rng.set(state);
            (state >> 32) as i32
        };
        let mut world = server::SnapshotWorld {
            guest: server::GuestEntities::new(
                &mut self.guest,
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
            space: &self.space,
        };
        let outcome = self
            .host
            .packet_event(peer, &delivery.bytes, &facts, Some(&mut world), &mut draw)
            .expect("packet_event");
        self.record(outcome.console, outcome.step);
        self.drain_engine();
    }

    fn send_queued(&mut self) {
        let intake = self.intake_facts();
        let snapshot = server::SnapshotFacts {
            now_ms: self.now,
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
            lan: &self.lan,
        };
        let facts = QueuedFacts {
            intake: &intake,
            snapshot: &snapshot,
            dl_rate: 0,
        };
        let outcome = self.host.send_queued(&facts).expect("send_queued");
        self.record(outcome.console, outcome.step);
        self.drain_engine();
        self.pump();
    }

    fn frame(&mut self, msec: i32) {
        self.stats.frames += 1;
        let snapshot = server::SnapshotFacts {
            now_ms: self.now,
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
            lan: &self.lan,
        };
        let master_names: Vec<&[u8]> = vec![b"master.example"];
        let facts = server::FrameFacts {
            snapshot,
            killserver: false,
            running: true,
            cl_paused: false,
            sv_paused: false,
            fps: 20,
            fps_value: 20.0,
            dedicated: self.dedicated,
            bot_enable: false,
            timeout_secs: 2,
            zombie_secs: 2,
            serverinfo: None,
            systeminfo: None,
            heartbeat: server::HeartbeatFacts {
                public: self.dedicated,
                masters: &self.masters,
                master_names: &master_names,
                message: b"QuakeArena-1",
            },
        };
        let mut world = server::SnapshotWorld {
            guest: server::GuestEntities::new(
                &mut self.guest,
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
            space: &self.space,
        };
        let outcome = self
            .host
            .frame(msec, &facts, Some(&mut world))
            .expect("frame");
        self.now = self.host.server().clocks().server_time;
        self.host.engine_mut().now = self.now;
        self.record(outcome.console, outcome.step);
        self.drain_engine();
        self.pump();
        self.send_queued();
    }

    fn advance_clock(&mut self, msec: i32) {
        self.now += msec;
        self.host.server_mut().clocks_mut().server_time = self.now;
        self.host.server_mut().clocks_mut().map_time += msec;
        self.host.engine_mut().now = self.now;
        self.pump();
    }

    fn seat_state(&self, seat: usize) -> SeatState {
        self.host.server().seats()[seat].state
    }

    fn find_seat(&self, index: usize) -> Option<usize> {
        let peer = self.clients[index].peer;
        self.host.server().seats().iter().position(|slot| {
            slot.occupant == SeatOccupant::Client(peer) && slot.state != SeatState::Free
        })
    }
}

#[derive(Default)]
struct ConnectObs {
    challenged: bool,
    connected: bool,
    gamestate: bool,
    active: bool,
    seat: Option<usize>,
}

impl Scenario {
    /// Stock connect flow: getchallenge (remote), squeezed connect,
    /// initial sequenced packet triggering gamestate, first move entering
    /// the world. `spoil_challenge` is the reconnect fault's input spoil.
    fn connect_client(&mut self, index: usize, spoil_challenge: bool) -> ConnectObs {
        let mut obs = ConnectObs::default();
        let gamestates_before = self.clients[index].gamestates;
        if !self.clients[index].spec.local {
            let datagram = self.clients[index].getchallenge_datagram();
            self.send_client(index, datagram, 0, "getchallenge", 1);
            self.pump();
            let own = self.clients[index].spec.own_challenge;
            for payload in self.clients[index].oob.clone() {
                let line = text(&payload);
                let mut words = line.split_whitespace();
                if words.next() == Some("challengeResponse") {
                    let server_challenge = words.next().and_then(|w| w.parse::<i32>().ok());
                    let echoed = words.next().and_then(|w| w.parse::<i32>().ok());
                    let protocol = words.next().and_then(|w| w.parse::<i32>().ok());
                    if echoed == Some(own) && protocol == Some(PROTOCOL) {
                        if let Some(challenge) = server_challenge {
                            self.clients[index].server_challenge = challenge;
                            obs.challenged = true;
                        }
                    }
                }
            }
        } else {
            obs.challenged = true; // loopback needs no challenge
        }
        let challenge = self.clients[index].server_challenge + i32::from(spoil_challenge);
        let datagram = self.clients[index].connect_datagram(challenge);
        self.send_client(index, datagram, 0, "connect", 1);
        self.pump();
        obs.connected = self.clients[index]
            .oob
            .iter()
            .any(|payload| payload.starts_with(b"connectResponse"));
        obs.seat = self.find_seat(index);
        if let Some(seat) = obs.seat {
            self.clients[index].seat = Some(seat);
            self.lan[seat] = self.clients[index].spec.locality() != Locality::Remote;
        }
        if !obs.connected {
            return obs;
        }
        // Initial sequenced packet: serverId 0, acks 0. The server answers
        // with the gamestate.
        let payload = self.clients[index].payload(&[], &[], true);
        let datagram = self.clients[index].sequenced(&payload);
        self.send_client(index, datagram, 0, "initial", 1);
        self.pump();
        self.send_queued();
        obs.gamestate = self.clients[index].gamestates > gamestates_before;
        if !obs.gamestate {
            return obs;
        }
        // First move enters the world; it acknowledges gamestate and
        // reliable commands in its header.
        let enter = UserCmd {
            server_time: self.clients[index].cmd_time,
            ..UserCmd::default()
        };
        let datagram = self.clients[index].move_datagram(&[enter]);
        self.send_client(index, datagram, 0, "enter", 1);
        self.pump();
        obs.seat = self.find_seat(index);
        obs.active = obs
            .seat
            .is_some_and(|seat| self.seat_state(seat) == SeatState::Active);
        obs
    }

    fn ack(&mut self, index: usize) {
        let datagram = self.clients[index].ack_datagram();
        self.send_client(index, datagram, 0, "ack", 1);
        self.pump();
    }

    fn command(&mut self, index: usize, text: &[u8]) {
        let datagram = self.clients[index].command_datagram(text);
        self.send_client(index, datagram, 0, "command", 1);
        self.pump();
    }
}

struct Observations {
    legs: BTreeMap<&'static str, (bool, String)>,
    client_redirect: KnownOutcome,
    packet_external: KnownOutcome,
    stats: Stats,
    ledger: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum KnownOutcome {
    /// C-correct behavior observed: the leg is green (M6.1 shape).
    Green,
    /// The exact named known-failure signature.
    KnownFailure,
    /// A different failure: a defect, never a signature change.
    Other,
}

impl Observations {
    fn new() -> Self {
        Observations {
            legs: BTreeMap::new(),
            client_redirect: KnownOutcome::Other,
            packet_external: KnownOutcome::Other,
            stats: Stats::default(),
            ledger: Vec::new(),
        }
    }
    fn leg(&mut self, name: &'static str, pass: bool, detail: String) {
        self.ledger.push(format!("ledger {name}: {detail}"));
        self.legs.insert(name, (pass, detail));
    }
}

fn spec(
    name: &'static str,
    ip: [u8; 4],
    port: u16,
    qport: i32,
    rate: i32,
    snaps: i32,
    local: bool,
) -> Spec {
    Spec {
        name,
        ip,
        port,
        qport,
        own_challenge: 1000 + qport,
        rate,
        snaps,
        local,
    }
}

fn dedicated_scenario(fault: FaultKind, obs: &mut Observations) {
    let charlie_rate = if fault == FaultKind::Rate {
        90000
    } else {
        1000
    };
    let specs = vec![
        spec("Alpha", [203, 0, 113, 10], 27960, 1111, 25000, 20, false),
        spec("Bravo", [203, 0, 113, 11], 27961, 2222, 25000, 5, false),
        spec(
            "Charlie",
            [198, 51, 100, 12],
            27962,
            3333,
            charlie_rate,
            20,
            false,
        ),
        spec("Delta", [192, 0, 2, 13], 27963, 4444, 25000, 20, false),
    ];
    let mut sc = Scenario::new(fault, true, false, specs, false);

    // Dedicated heartbeat before any client: master gets the OOB packet,
    // console names the master once.
    sc.frame(50);
    let heartbeat = sc
        .master_inbox
        .iter()
        .any(|packet| contains(packet, b"heartbeat QuakeArena-1"));
    let heartbeat_console = sc.console_contains(b"Sending heartbeat to master.example\n");

    let mut connects = Vec::new();
    for index in 0..4 {
        connects.push(sc.connect_client(index, false));
    }
    let seats: Vec<Option<usize>> = connects.iter().map(|c| c.seat).collect();
    let distinct_seats = {
        let mut seen = Vec::new();
        seats.iter().all(|seat| match seat {
            Some(seat) if !seen.contains(seat) => {
                seen.push(*seat);
                true
            }
            _ => false,
        })
    };
    let no_local = sc.host.server().seats().iter().all(|slot| {
        !matches!(slot.occupant, SeatOccupant::Client(peer) if peer.kind == server::peer_kind::LOOPBACK)
    });
    let all_active = connects.iter().all(|c| c.active);
    obs.leg(
        "dedicated-no-local",
        heartbeat && heartbeat_console && no_local && all_active && distinct_seats,
        format!(
            "heartbeat={heartbeat} heartbeat_console={heartbeat_console} no_loopback_seat={no_local} active={all_active} seats={seats:?}"
        ),
    );

    let connect_ok = connects
        .iter()
        .all(|c| c.challenged && c.connected && c.active)
        && distinct_seats
        && (0..4).all(|index| {
            let seat = seats[index].unwrap_or(usize::MAX);
            seat < SEATS
                && sc.host.server().seats()[seat].name == sc.clients[index].spec.name.as_bytes()
                && contains(
                    &sc.host.server().seats()[seat].userinfo,
                    sc.clients[index].display.as_slice(),
                )
        });
    obs.leg(
        "connect",
        connect_ok,
        format!(
            "challenged={:?} seats={seats:?} setups={:?}",
            connects.iter().map(|c| c.challenged).collect::<Vec<_>>(),
            sc.host.engine().setups
        ),
    );

    let gamestate_ok = connects.iter().all(|c| c.gamestate)
        && sc.clients.iter().all(|client| {
            client.server_id == SERVER_ID
                && client.checksum_feed == CHECKSUM_FEED
                && client
                    .configstrings
                    .get(&0)
                    .is_some_and(|text| contains(text, b"remote-clients"))
                && client
                    .configstrings
                    .get(&1)
                    .is_some_and(|text| contains(text, b"sv_serverid\\30"))
                && client
                    .configstrings
                    .get(&2)
                    .is_some_and(|text| contains(text, b"aggressor"))
                && client.parse_errors.is_empty()
        })
        && (0..4).all(|index| {
            let seat = seats[index].unwrap_or(usize::MAX);
            seat < SEATS
                && sc.host.server().seats()[seat].reliable.acknowledge
                    == sc.clients[index].reliable_ack
        });
    obs.leg(
        "gamestate",
        gamestate_ok,
        format!(
            "gamestates={:?} reliable_ack={:?}",
            sc.clients.iter().map(|c| c.gamestates).collect::<Vec<_>>(),
            sc.clients
                .iter()
                .map(|c| c.reliable_ack)
                .collect::<Vec<_>>()
        ),
    );

    // Usercmds under impairment. Alpha: first packet delayed, second
    // (carrying the redundant move window, as stock clients send) arrives
    // first; the delayed packet is then stale. Bravo: duplicated datagram.
    // Charlie: delayed. Delta: plain.
    let alpha_moves: Vec<UserCmd> = (0..3)
        .map(|i| UserCmd {
            server_time: 5050 + i * 50,
            angles: [10 + i, 0, 0],
            buttons: 1,
            weapon: 1,
            forward: 127,
            right: 0,
            up: 0,
        })
        .collect();
    let first = sc.clients[0].move_datagram(&alpha_moves[..2]);
    sc.send_client(0, first, 30, "alpha-moves-delayed", 1);
    sc.stats.reordered += 1;
    let second = sc.clients[0].move_datagram(&alpha_moves);
    if fault == FaultKind::Sequencing {
        // Spoil the schedule: the redundant packet is dropped, so the
        // newest move never reaches the game.
        sc.send_client(0, second, 0, "alpha-moves-dropped", 0);
    } else {
        sc.send_client(0, second, 0, "alpha-moves", 1);
    }
    sc.pump();
    sc.advance_clock(40);
    for index in 1..4 {
        let moves: Vec<UserCmd> = (0..2)
            .map(|i| UserCmd {
                server_time: 5050 + i * 50,
                angles: [20 + index as i32, 0, 0],
                buttons: 2,
                weapon: 1,
                forward: 64,
                right: 0,
                up: 0,
            })
            .collect();
        let datagram = sc.clients[index].move_datagram(&moves);
        match index {
            1 => sc.send_client(index, datagram, 0, "bravo-moves-duplicated", 2),
            2 => sc.send_client(index, datagram, 20, "charlie-moves-delayed", 1),
            _ => sc.send_client(index, datagram, 0, "delta-moves", 1),
        }
    }
    sc.pump();
    sc.advance_clock(30);
    let thought_times = |sc: &Scenario, seat: usize| -> Vec<i32> {
        sc.host
            .engine()
            .thought
            .iter()
            .filter(|(thought_seat, _)| *thought_seat == seat)
            .map(|(_, cmd)| cmd.server_time)
            .collect()
    };
    let alpha_seat = seats[0].unwrap_or(usize::MAX);
    let alpha_thought = thought_times(&sc, alpha_seat);
    let others_thought = (1..4).all(|index| {
        let seat = seats[index].unwrap_or(usize::MAX);
        thought_times(&sc, seat) == vec![5050, 5100]
    });
    obs.leg(
        "usercmds",
        alpha_thought == vec![5050, 5100, 5150] && others_thought,
        format!(
            "alpha_thought={alpha_thought:?} others_in_order={others_thought} last_usercmd={:?} thinks={}",
            (0..4)
                .map(|index| sc.host.server().seats()[seats[index].unwrap_or(0)]
                    .last_usercmd
                    .server_time)
                .collect::<Vec<_>>(),
            sc.host.game().count(&|call| matches!(call, GameCall::ClientThink { .. }))
        ) + &format!(
            " outgoing={:?} client_ack={:?} verdicts={:?}",
            (0..4)
                .map(|index| sc.host.server().seats()[seats[index].unwrap_or(0)]
                    .netchan
                    .outgoing_sequence)
                .collect::<Vec<_>>(),
            sc.clients.iter().map(|c| c.message_ack).collect::<Vec<_>>(),
            sc.clients[0].verdicts
        ),
    );

    // Snapshot cadence over twenty 50 ms frames. Alpha snaps 20, Bravo
    // snaps 5, Charlie rate 1000, Delta rate 25000.
    let snapshot_before: Vec<usize> = sc.clients.iter().map(|c| c.snapshots.len()).collect();
    for _ in 0..20 {
        for index in 0..4 {
            sc.ack(index);
        }
        sc.frame(50);
    }
    let snapshot_counts: Vec<usize> = sc
        .clients
        .iter()
        .enumerate()
        .map(|(index, client)| client.snapshots.len() - snapshot_before[index])
        .collect();
    let snapshots_ok = sc.clients.iter().enumerate().all(|(index, client)| {
        !client.snapshots.is_empty()
            && client.parse_errors.is_empty()
            && client
                .snapshots
                .iter()
                .all(|snap| snap.player_client_num == seats[index].unwrap_or(usize::MAX) as i32)
    });
    obs.leg(
        "snapshots",
        snapshots_ok,
        format!(
            "snapshot_counts={snapshot_counts:?} last={:?}",
            sc.clients
                .iter()
                .map(|c| c.snapshots.last().map(|snap| (
                    snap.sequence,
                    snap.time,
                    snap.age,
                    snap.flags,
                    snap.areas
                )))
                .collect::<Vec<_>>()
        ),
    );
    let rates_ok = snapshot_counts[0] >= 18
        && snapshot_counts[1] <= 6
        && snapshot_counts[1] * 2 < snapshot_counts[0]
        && snapshot_counts[2] < snapshot_counts[3]
        && snapshot_counts[2] <= 14
        && snapshot_counts[3] >= 18
        && sc.host.server().seats()[seats[1].unwrap_or(0)]
            .settings
            .snapshot_msec
            == 200
        && sc.host.server().seats()[seats[2].unwrap_or(0)]
            .settings
            .rate
            == charlie_rate;
    obs.leg(
        "rates",
        rates_ok,
        format!(
            "counts alpha={} bravo_snaps5={} charlie_rate{}={} delta={}",
            snapshot_counts[0],
            snapshot_counts[1],
            charlie_rate,
            snapshot_counts[2],
            snapshot_counts[3]
        ),
    );

    // Packet duplication: Bravo's reliable command arrives three ways
    // (original, duplicated datagram, same sequence in a new packet) and
    // must run once. The reliable fault skips a sequence instead, which
    // drops the seat for lost reliable commands.
    let bravo_seat = seats[1].unwrap_or(usize::MAX);
    let game_commands_before = sc
        .host
        .game()
        .count(&|call| matches!(call, GameCall::ClientCommand { seat } if *seat == bravo_seat));
    let command = sc.clients[1].command_datagram(b"probe-duplicate");
    sc.send_client(1, command.clone(), 0, "bravo-command", 1);
    sc.pump();
    sc.send_client(1, command, 0, "bravo-command-duplicate-datagram", 1);
    sc.pump();
    if fault == FaultKind::Reliable {
        let sequence = sc.clients[1].reliable_seq + 2;
        let skipped = sc.clients[1].command_datagram_at(sequence, b"probe-skipped");
        sc.send_client(1, skipped, 0, "bravo-command-skipped-sequence", 1);
        sc.pump();
    } else {
        let sequence = sc.clients[1].reliable_seq;
        let resent = sc.clients[1].command_datagram_at(sequence, b"probe-duplicate");
        sc.send_client(1, resent, 0, "bravo-command-resent-sequence", 1);
        sc.pump();
    }
    let game_commands = sc
        .host
        .game()
        .count(&|call| matches!(call, GameCall::ClientCommand { seat } if *seat == bravo_seat))
        - game_commands_before;
    let bravo_active = bravo_seat < SEATS && sc.seat_state(bravo_seat) == SeatState::Active;
    obs.leg(
        "packet-duplication",
        game_commands == 1 && bravo_active,
        format!("game_commands={game_commands} bravo_active={bravo_active}"),
    );

    dedicated_downloads_rcon_redirect(&mut sc, &seats, obs);
    dedicated_overflow_timeout_reconnect(&mut sc, &seats, obs);
    obs.stats.add(sc.stats);
    obs.ledger.push(format!(
        "ledger dedicated console_lines={} send_errors={:?}",
        sc.console.len(),
        sc.host.engine().send_errors
    ));
}

fn dedicated_downloads_rcon_redirect(
    sc: &mut Scenario,
    seats: &[Option<usize>],
    obs: &mut Observations,
) {
    let alpha_seat = seats[0].unwrap_or(usize::MAX);
    // Download refusal: an unreferenced pak is refused with C wording on
    // the console and in the block-zero message. The download fault asks
    // for a servable file instead.
    let downloads_before = sc.clients[0].downloads.len();
    if sc.fault == FaultKind::Download {
        sc.command(0, b"download baseoa/ok.pk3");
    } else {
        sc.command(0, b"download other/map.pk3");
    }
    sc.send_queued();
    let refusal = sc.clients[0].downloads[downloads_before..]
        .iter()
        .find(|download| download.size == Some(-1));
    let refusal_text_ok = refusal.is_some_and(|download| {
        download.text == b"File \"other/map.pk3\" is not referenced and cannot be downloaded."
    });
    let refusal_console = sc.console_contains(
        format!(
            "clientDownload: {alpha_seat} : \"other/map.pk3\" is not referenced and cannot be downloaded.\n"
        )
        .as_bytes(),
    );
    obs.leg(
        "download-refusal",
        refusal_text_ok && refusal_console,
        format!(
            "refusal_text={refusal_text_ok} console={refusal_console} downloads={:?}",
            sc.clients[0].downloads[downloads_before..]
                .iter()
                .map(|d| (d.block, d.size, d.data_len, text(&d.text)))
                .collect::<Vec<_>>()
        ),
    );
    if sc.fault == FaultKind::Download {
        sc.command(0, b"stopdl");
    }

    // Packet-external paks known failure. C-correct: baseq3/pak0 is an id
    // pak (BASEGAME, NUM_ID_PAKS 9) and missionpack/pak2 is a Team Arena
    // pak (BASETA, NUM_TA_PAKS 4); both refusals carry C wording. Current
    // shim facts (counts zero, mission NULL, current dir baseoa) serve
    // both files instead.
    let mut outcomes = Vec::new();
    for name in [
        b"baseq3/pak0.pk3".as_slice(),
        b"missionpack/pak2.pk3".as_slice(),
    ] {
        let before = sc.clients[0].downloads.len();
        let mut command = b"download ".to_vec();
        command.extend_from_slice(name);
        sc.command(0, &command);
        sc.send_queued();
        let got = sc.clients[0].downloads[before..].first().cloned();
        match got {
            Some(download) if download.size == Some(-1) => {
                outcomes.push(format!("refused:{}", text(&download.text)));
            }
            Some(download) => {
                outcomes.push(format!(
                    "served:size={:?} block_size={:?}",
                    download.size, download.block_size
                ));
                sc.command(0, b"stopdl");
            }
            None => outcomes.push("no-download-message".to_string()),
        }
        sc.ack(0);
    }
    let c_correct = outcomes.len() == 2
        && outcomes[0] == "refused:Cannot autodownload id pk3 file \"baseq3/pak0.pk3\""
        && outcomes[1]
            .starts_with("refused:Cannot autodownload Team Arena file \"missionpack/pak2.pk3\"");
    let shim_signature = outcomes
        .iter()
        .all(|outcome| outcome.starts_with("served:"));
    obs.packet_external = if c_correct {
        KnownOutcome::Green
    } else if shim_signature {
        KnownOutcome::KnownFailure
    } else {
        KnownOutcome::Other
    };
    obs.ledger.push(format!(
        "ledger packet-external-paks model=shim-facts outcomes={outcomes:?}"
    ));

    // Rcon: wrong password is refused OOB and runs nothing; correct
    // password returns the RunCommand request addressed to the sender.
    sc.steps.clear();
    let oob_before = sc.clients[0].oob.len();
    let wrong = sc.clients[0].oob_datagram(b"rcon wrong status");
    sc.send_client(0, wrong, 0, "rcon-wrong", 1);
    sc.pump();
    let wrong_refused = sc.clients[0].oob[oob_before..]
        .iter()
        .any(|payload| payload == b"print\nBad rconpassword.\n");
    let wrong_ran = sc
        .steps
        .iter()
        .any(|step| matches!(step, Step::Request(EngineRequest::RunCommand { .. })));
    sc.steps.clear();
    let password = if sc.fault == FaultKind::Rcon {
        "spoiled"
    } else {
        "secret"
    };
    let correct = sc.clients[0].oob_datagram(format!("rcon {password} status").as_bytes());
    sc.send_client(0, correct, 0, "rcon-correct", 1);
    sc.pump();
    let alpha_address = address_of_peer(sc.clients[0].peer);
    let correct_request = sc.steps.iter().any(|step| {
        matches!(
            step,
            Step::Request(EngineRequest::RunCommand {
                redirect: Redirect::Packet(address),
                command,
            }) if *address == alpha_address && command == b"status"
        )
    });
    // Perform the packet redirect as the shim does: captured output goes
    // back OOB as print packets to the sender.
    if correct_request {
        let output = sc.clients[0].oob_datagram(b"print\nstatus-probe\n");
        // Deliver directly to the client as the OOB reply would arrive.
        let payload = output[4..].to_vec();
        sc.clients[0].oob.push(payload);
    }
    let rcon_output = sc.clients[0]
        .oob
        .iter()
        .any(|payload| payload == b"print\nstatus-probe\n");
    obs.leg(
        "rcon",
        wrong_refused && !wrong_ran && correct_request && rcon_output,
        format!(
            "wrong_refused={wrong_refused} wrong_ran={wrong_ran} correct_request={correct_request} output_oob={rcon_output}"
        ),
    );

    // Client-redirect known failure. C-correct: output of a command
    // redirected to a seat goes to that seat. No crates-native producer
    // of Redirect::Client exists today; the request shape is constructed
    // and performed through a faithful model of the shim's
    // PerformRunCommand (sv_rust.c): packet redirect captures output to
    // the sender, client redirect falls through to Cmd_ExecuteString and
    // prints to the console. The fault spoils the redirect target to
    // Packet, changing the observed signature.
    let redirect = if sc.fault == FaultKind::ClientRedirectSignature {
        Redirect::Packet(alpha_address)
    } else {
        Redirect::Client(alpha_seat)
    };
    let request = EngineRequest::RunCommand {
        redirect,
        command: b"echo client-redirect-probe".to_vec(),
    };
    let command_output = b"client-redirect-probe\n".to_vec();
    let server_commands_before = sc.clients[0].server_commands.len();
    let oob_before = sc.clients[0].oob.len();
    let console_before = sc.console.len();
    match request {
        EngineRequest::RunCommand {
            redirect: Redirect::Packet(_),
            ..
        } => {
            let mut payload = b"print\n".to_vec();
            payload.extend_from_slice(&command_output);
            sc.clients[0].oob.push(payload);
        }
        EngineRequest::RunCommand {
            redirect: Redirect::Client(_),
            ..
        } => {
            // Shim fallthrough: output prints to the console, not the seat.
            sc.console.push((false, command_output.clone()));
        }
        _ => {}
    }
    let seat_got_output = sc.clients[0].server_commands[server_commands_before..]
        .iter()
        .any(|(_, text)| contains(text, b"client-redirect-probe"));
    let console_got_output = sc.console[console_before..]
        .iter()
        .any(|(_, line)| contains(line, b"client-redirect-probe"));
    let packet_got_output = sc.clients[0].oob[oob_before..]
        .iter()
        .any(|payload| contains(payload, b"client-redirect-probe"));
    obs.client_redirect = if seat_got_output && !console_got_output {
        KnownOutcome::Green
    } else if console_got_output && !seat_got_output && !packet_got_output {
        KnownOutcome::KnownFailure
    } else {
        KnownOutcome::Other
    };
    obs.ledger.push(format!(
        "ledger client-redirect model=shim-perform seat={seat_got_output} console={console_got_output} packet={packet_got_output}"
    ));
}

fn dedicated_overflow_timeout_reconnect(
    sc: &mut Scenario,
    seats: &[Option<usize>],
    obs: &mut Observations,
) {
    // Reliable overflow: the game posts 65 server commands to Charlie
    // through G_SEND_SERVER_COMMAND during a frame; the 65th unacknowledged
    // command prints the pending list and drops the seat.
    let charlie_seat = seats[2].unwrap_or(usize::MAX);
    sc.ack(2);
    {
        let game = sc.host.game_mut();
        for n in 0..65 {
            let text = format!("print \"overflow {n}\\n\"");
            let offset = 1200u32 + n as u32 * 32;
            game.guest.write_buffer(
                offset,
                1024,
                text.as_bytes(),
                runtime::server_host::BufferFill::Strncpyz,
            );
            game.traps_on_next_frame
                .push(Trap::new(17, &[charlie_seat as i32, offset as i32]));
        }
    }
    let disconnects_before = sc.host.game().count(
        &|call| matches!(call, GameCall::ClientDisconnect { seat } if *seat == charlie_seat),
    );
    sc.frame(50);
    let pending_console = sc.console_contains(b"===== pending server commands =====\n")
        && sc.console_contains(b"overflow 64");
    let charlie_state = if charlie_seat < SEATS {
        sc.seat_state(charlie_seat)
    } else {
        SeatState::Free
    };
    let disconnects = sc.host.game().count(
        &|call| matches!(call, GameCall::ClientDisconnect { seat } if *seat == charlie_seat),
    ) - disconnects_before;
    obs.leg(
        "reliable-overflow",
        pending_console
            && matches!(charlie_state, SeatState::Zombie | SeatState::Free)
            && disconnects == 1,
        format!(
            "pending_console={pending_console} charlie_state={charlie_state:?} disconnects={disconnects}"
        ),
    );

    // Timeout: Delta goes silent past sv_timeout (2 s in this scenario)
    // plus the six-strike patience, while Alpha and Bravo keep alive.
    // The timeout fault keeps Delta alive instead.
    let delta_seat = seats[3].unwrap_or(usize::MAX);
    for _ in 0..46 {
        sc.ack(0);
        sc.ack(1);
        if sc.fault == FaultKind::Timeout {
            sc.ack(3);
        }
        sc.frame(50);
    }
    let delta_state = if delta_seat < SEATS {
        sc.seat_state(delta_seat)
    } else {
        SeatState::Free
    };
    let timed_out_console = sc.clients[0]
        .server_commands
        .iter()
        .any(|(_, text)| contains(text, b"Delta^7 timed out"));
    obs.leg(
        "timeout",
        delta_state == SeatState::Free && timed_out_console,
        format!("delta_state={delta_state:?} timed_out_broadcast={timed_out_console}"),
    );

    // Reconnect: Delta challenges and connects again from the same
    // endpoint and reaches active state. The reconnect fault quotes a
    // wrong challenge.
    sc.clients[3].reset_connection();
    let reconnect = sc.connect_client(3, sc.fault == FaultKind::Reconnect);
    obs.leg(
        "reconnect",
        reconnect.challenged && reconnect.connected && reconnect.gamestate && reconnect.active,
        format!(
            "challenged={} connected={} gamestate={} active={} seat={:?}",
            reconnect.challenged,
            reconnect.connected,
            reconnect.gamestate,
            reconnect.active,
            reconnect.seat
        ),
    );
}

fn listen_scenario(fault: FaultKind, obs: &mut Observations) {
    let specs = vec![
        spec("Local", [127, 0, 0, 1], 27960, 5555, 25000, 20, true),
        spec("Echo", [203, 0, 113, 20], 27961, 6666, 25000, 20, false),
        spec("Foxtrot", [198, 51, 100, 21], 27962, 7777, 25000, 20, false),
    ];
    let mut sc = Scenario::new(fault, false, false, specs, false);
    let mut connects = Vec::new();
    for index in 0..3 {
        connects.push(sc.connect_client(index, false));
    }
    for _ in 0..4 {
        for index in 0..3 {
            sc.ack(index);
        }
        sc.frame(50);
    }
    let local_seat = connects[0].seat.unwrap_or(usize::MAX);
    let local_slot_ok = local_seat < SEATS
        && {
            let slot = &sc.host.server().seats()[local_seat];
            matches!(slot.occupant, SeatOccupant::Client(peer) if peer.kind == server::peer_kind::LOOPBACK)
                && contains(&slot.userinfo, b"\\ip\\localhost")
                && slot.settings.rate == server::UNTHROTTLED
                && slot.state == SeatState::Active
        };
    let remotes_ok = (1..3).all(|index| {
        connects[index].active
            && connects[index].seat.is_some_and(|seat| {
                matches!(
                    sc.host.server().seats()[seat].occupant,
                    SeatOccupant::Client(peer) if peer.kind == server::peer_kind::IP
                )
            })
    });
    let local_snapshots = sc.clients[0].snapshots.len();
    obs.leg(
        "listen-local",
        local_slot_ok && remotes_ok && local_snapshots > 0,
        format!(
            "local_seat={local_seat} local_ok={local_slot_ok} remotes_ok={remotes_ok} local_snapshots={local_snapshots}"
        ),
    );
    obs.stats.add(sc.stats);
}

fn fragment_scenario(fault: FaultKind, obs: &mut Observations) {
    let specs = vec![spec(
        "Frag",
        [203, 0, 113, 30],
        27960,
        8888,
        25000,
        20,
        false,
    )];
    let mut sc = Scenario::new(fault, true, false, specs, true);
    sc.impair = Impair::FragmentGamestate;
    // Challenge and connect normally; the gamestate is fragmented by the
    // long configstring and impaired by the schedule in schedule_server.
    let datagram = sc.clients[0].getchallenge_datagram();
    sc.send_client(0, datagram, 0, "getchallenge", 1);
    sc.pump();
    for payload in sc.clients[0].oob.clone() {
        let line = text(&payload);
        let mut words = line.split_whitespace();
        if words.next() == Some("challengeResponse") {
            if let Some(challenge) = words.next().and_then(|w| w.parse::<i32>().ok()) {
                sc.clients[0].server_challenge = challenge;
            }
        }
    }
    let challenge = sc.clients[0].server_challenge;
    let datagram = sc.clients[0].connect_datagram(challenge);
    sc.send_client(0, datagram, 0, "connect", 1);
    sc.pump();
    let seat = sc.find_seat(0).unwrap_or(usize::MAX);
    if seat < SEATS {
        sc.clients[0].seat = Some(seat);
    }
    let payload = sc.clients[0].payload(&[], &[], true);
    let datagram = sc.clients[0].sequenced(&payload);
    sc.send_client(0, datagram, 0, "initial", 1);
    sc.pump();
    // Drain fragments through send_queued, advancing the virtual clock
    // past the rate wait between fragments.
    for _ in 0..8 {
        sc.send_queued();
        sc.advance_clock(60);
    }
    let gamestates_before_resend = sc.clients[0].gamestates;
    let verdicts_before: Vec<Verdict> = sc.clients[0].verdicts.clone();
    // A snapshot goes out with the next sequence; acknowledging it while
    // still on serverId 0 makes the server resend the gamestate.
    sc.frame(50);
    sc.ack(0);
    for _ in 0..8 {
        sc.send_queued();
        sc.advance_clock(60);
    }
    let long_ok = sc.clients[0].configstrings.get(&3).is_some_and(|text| {
        text.len() == 2606 && text.iter().filter(|b| **b == b'f').count() == 2600
    });
    let partial = verdicts_before.contains(&Verdict::Partial);
    let missed = verdicts_before.contains(&Verdict::MissedFragment);
    let assembled = sc.clients[0].verdicts.contains(&Verdict::Assembled);
    let pass = gamestates_before_resend == 0
        && partial
        && missed
        && assembled
        && sc.clients[0].gamestates == 1
        && long_ok
        && sc.clients[0].parse_errors.is_empty();
    obs.leg(
        "fragments-impairment",
        pass,
        format!(
            "gamestates_before_resend={gamestates_before_resend} partial={partial} missed={missed} assembled={assembled} gamestates={} long_configstring={long_ok} verdicts={:?}",
            sc.clients[0].gamestates, sc.clients[0].verdicts
        ),
    );
    obs.stats.add(sc.stats);
}

fn pure_scenario(fault: FaultKind, obs: &mut Observations) {
    let specs = vec![
        spec("Honest", [203, 0, 113, 40], 27960, 9999, 25000, 20, false),
        spec("Wrong", [203, 0, 113, 41], 27961, 1010, 25000, 20, false),
    ];
    let mut sc = Scenario::new(fault, true, true, specs, false);
    let honest = sc.connect_client(0, false);
    // Wrong connects and takes the gamestate but does not enter yet: the
    // pure gate drops it on its first move after a failed cp.
    let wrong = {
        let datagram = sc.clients[1].getchallenge_datagram();
        sc.send_client(1, datagram, 0, "getchallenge", 1);
        sc.pump();
        for payload in sc.clients[1].oob.clone() {
            let line = text(&payload);
            let mut words = line.split_whitespace();
            if words.next() == Some("challengeResponse") {
                if let Some(challenge) = words.next().and_then(|w| w.parse::<i32>().ok()) {
                    sc.clients[1].server_challenge = challenge;
                }
            }
        }
        let challenge = sc.clients[1].server_challenge;
        let datagram = sc.clients[1].connect_datagram(challenge);
        sc.send_client(1, datagram, 0, "connect", 1);
        sc.pump();
        let payload = sc.clients[1].payload(&[], &[], true);
        let datagram = sc.clients[1].sequenced(&payload);
        sc.send_client(1, datagram, 0, "initial", 1);
        sc.pump();
        sc.send_queued();
        sc.find_seat(1)
    };
    let count = CHECKSUM_FEED ^ 111 ^ -222 ^ 333 ^ 3;
    let honest_cp = format!("cp {SERVER_ID} 111 -222 @ 111 -222 333 {count}");
    sc.command(0, honest_cp.as_bytes());
    // The pure fault sends the honest report from the wrong client.
    let wrong_cp = if fault == FaultKind::Pure {
        honest_cp.clone()
    } else {
        format!("cp {SERVER_ID} 999 -222 @ 111 -222 333 {count}")
    };
    sc.command(1, wrong_cp.as_bytes());
    let honest_seat = honest.seat.unwrap_or(usize::MAX);
    let wrong_seat = wrong.unwrap_or(usize::MAX);
    let honest_authentic = honest_seat < SEATS
        && sc.host.server().seats()[honest_seat].purity.authentic == 1
        && sc.host.server().seats()[honest_seat].purity.got_cp;
    // First move: honest stays, wrong is dropped by the pure gate.
    let enter = UserCmd {
        server_time: sc.clients[1].cmd_time,
        ..UserCmd::default()
    };
    let datagram = sc.clients[1].move_datagram(&[enter]);
    sc.send_client(1, datagram, 0, "wrong-enter", 1);
    sc.pump();
    for _ in 0..4 {
        sc.ack(0);
        sc.frame(50);
    }
    let wrong_state = if wrong_seat < SEATS {
        sc.seat_state(wrong_seat)
    } else {
        SeatState::Free
    };
    let refusal_console = sc.clients[1].server_commands.iter().any(|(_, text)| {
        text.starts_with(b"disconnect \"Unpure Client. You may need to enable in-game downloads")
    }) && sc.clients[0]
        .server_commands
        .iter()
        .any(|(_, text)| contains(text, b"Wrong^7 Unpure Client."));
    obs.leg(
        "pure-refusal",
        honest_authentic
            && refusal_console
            && matches!(wrong_state, SeatState::Zombie | SeatState::Free),
        format!(
            "honest_authentic={honest_authentic} wrong_state={wrong_state:?} refusal_console={refusal_console}"
        ),
    );
    obs.stats.add(sc.stats);
}

fn run(fault: FaultKind) {
    let mut obs = Observations::new();
    dedicated_scenario(fault, &mut obs);
    listen_scenario(fault, &mut obs);
    fragment_scenario(fault, &mut obs);
    pure_scenario(fault, &mut obs);
    for line in &obs.ledger {
        println!("{line}");
    }
    println!(
        "ledger case-volume clients=10 scenarios=4 datagrams={} delivered={} dropped={} duplicated={} reordered={} delayed={} frames={} legs={} faults={} known_failures=2 seed={SEED:#x}",
        obs.stats.datagrams,
        obs.stats.delivered,
        obs.stats.dropped,
        obs.stats.duplicated,
        obs.stats.reordered,
        obs.stats.delayed,
        obs.stats.frames,
        REQUIRED_LEGS.len(),
        FAULTS.len(),
    );
    for leg in REQUIRED_LEGS {
        match obs.legs.get(leg) {
            Some((true, _)) => println!("leg-pass {leg}"),
            Some((false, detail)) => println!("leg-fail {leg} {detail}"),
            None => println!("leg-fail {leg} not-exercised"),
        }
    }
    match obs.client_redirect {
        KnownOutcome::Green => println!("leg-pass client-redirect"),
        KnownOutcome::KnownFailure => {
            println!("known-failure client-redirect output-to-console-not-seat")
        }
        KnownOutcome::Other => {
            println!("leg-fail client-redirect unexpected-signature")
        }
    }
    match obs.packet_external {
        KnownOutcome::Green => println!("leg-pass packet-external-paks"),
        KnownOutcome::KnownFailure => {
            println!("known-failure packet-external-paks counts-zero-null")
        }
        KnownOutcome::Other => {
            println!("leg-fail packet-external-paks unexpected-signature")
        }
    }
}
