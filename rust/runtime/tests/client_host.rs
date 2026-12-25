//! M5.4 client-host scaffold acceptance tests.
//!
//! Each ignored test names the M6 slice that unblocks it. Fakes here
//! are the scaffold shape executors fill against: fake transport,
//! fake cgame, fake retained services.

use client::{ClientCore, ClientSettings, PakFacts, SessionState, Step};
use runtime::ClientHost;
use runtime::client_host::{
    CgameGuest, EXPECTED_FLIP_CROSSINGS, FrameArgs, InputService, RetainedServices,
};
use runtime::transport::{
    AdapterError, Capabilities, Destination, EndpointFacts, EndpointId, InMemoryTransport, Inbound,
    Locality, ResolveError, SendOutcome, Transport,
};

struct FakeTransport;
impl Transport for FakeTransport {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            max_datagram: 1400,
            broadcast: false,
            multicast: false,
            discovery: false,
            master_server: false,
            authorize_server: false,
            resolve: false,
        }
    }
    fn endpoint_facts(&self, id: EndpointId) -> Option<EndpointFacts> {
        Some(EndpointFacts {
            id,
            display: b"fake".to_vec(),
            locality: Locality::Unknown,
            ip: None,
        })
    }
    fn resolve(&mut self, _text: &[u8]) -> Result<EndpointFacts, ResolveError> {
        Err(ResolveError::Unsupported)
    }
    fn send(&mut self, _dst: Destination, _bytes: &[u8]) -> SendOutcome {
        SendOutcome::Sent
    }
    fn recv(&mut self) -> Result<Option<Inbound>, AdapterError> {
        Ok(None)
    }
}

struct FakeCgame;
impl CgameGuest for FakeCgame {
    fn init(&mut self, _server_time_ms: i32) -> Step {
        Step::Done
    }
    fn shutdown(&mut self) -> Step {
        Step::Done
    }
    fn draw_active_frame(&mut self, _args: FrameArgs) -> Step {
        Step::Done
    }
    fn trap(&mut self, _trap: i32, _args: &[i32]) -> i32 {
        0
    }
}

struct FakeServices;
impl RetainedServices for FakeServices {
    fn render_frame(&mut self, _args: FrameArgs) -> Step {
        Step::Done
    }
    fn audio_frame(&mut self, _args: FrameArgs) -> Step {
        Step::Done
    }
    fn ui_frame(&mut self, _args: FrameArgs) -> Step {
        Step::Done
    }
    fn console_frame(&mut self, _args: FrameArgs) -> Step {
        Step::Done
    }
    fn cinematic_frame(&mut self, _args: FrameArgs) -> Step {
        Step::Done
    }
    fn voice_frame(&mut self, _args: FrameArgs) -> Step {
        Step::Done
    }
    fn avi_frame(&mut self, _args: FrameArgs) -> Step {
        Step::Done
    }
}

struct FakeInput;
impl InputService for FakeInput {
    fn poll(&mut self, _core: &mut ClientCore) -> Step {
        Step::Done
    }
}

#[test]
fn scaffold_host_composes_with_fakes() {
    let host = ClientHost::new(
        ClientCore::default(),
        FakeTransport,
        FakeCgame,
        FakeServices,
        FakeInput,
    );
    assert!(host.browser_entries(client::BrowserList::Global).is_empty());
    assert!(!EXPECTED_FLIP_CROSSINGS.is_empty());
    assert!(
        EXPECTED_FLIP_CROSSINGS
            .iter()
            .all(|(_, owner)| !owner.is_empty())
    );
}

#[test]
fn m6_1_connect_challenge_reconnect_timeout() {
    use runtime::transport::{Capabilities, InMemoryTransport, IpFacts, Locality};
    let facts = EndpointFacts {
        id: EndpointId(1),
        display: b"203.0.113.1:27960".to_vec(),
        locality: Locality::Remote,
        ip: Some(IpFacts::V4 {
            address: [203, 0, 113, 1],
            port: 27960,
        }),
    };
    let transport = InMemoryTransport::new(
        Capabilities {
            max_datagram: 1400,
            broadcast: false,
            multicast: false,
            discovery: false,
            master_server: false,
            authorize_server: true,
            resolve: false,
        },
        vec![facts.clone()],
    );
    let settings = ClientSettings {
        client_challenge: 42,
        qport: 27961,
        userinfo: br"\name\Tester\rate\25000\snaps\20\model\sarge/default".to_vec(),
        ..ClientSettings::default()
    };
    let mut host = ClientHost::new(
        ClientCore::new(settings),
        transport,
        FakeCgame,
        FakeServices,
        FakeInput,
    );
    host.connect(EndpointId(1), 10_000);
    assert_eq!(host.core.state, SessionState::Connecting);
    assert!(host.transport.take_sent().is_some());
    host.packet(
        Inbound {
            from: facts.clone(),
            bytes: b"\xff\xff\xff\xffchallengeResponse 777 42 71".to_vec(),
        },
        10_100,
        &PakFacts::default(),
    );
    assert_eq!(host.core.state, SessionState::Challenging);
    // Connect packet goes out next frame, not inline.
    host.frame(FrameArgs {
        now_ms: 10_101,
        ..FrameArgs::default()
    });
    host.packet(
        Inbound {
            from: facts,
            bytes: b"\xff\xff\xff\xffconnectResponse 777".to_vec(),
        },
        10_200,
        &PakFacts::default(),
    );
    assert_eq!(host.core.state, SessionState::Connected);
    host.core.settings.timeout_ms = 10;
    for i in 0..6 {
        host.frame(FrameArgs {
            now_ms: 20_000 + i,
            ..FrameArgs::default()
        });
    }
    assert_eq!(host.core.state, SessionState::Disconnected);
    host.reconnect(21_000, 4242);
    assert_eq!(host.core.state, SessionState::Connecting);
    assert_eq!(host.core.challenge, 4242);
}

#[test]
fn m6_1_pure_facts_judgment_used_by_host() {
    let mut paks = PakFacts {
        referenced_names: vec![b"baseq3/pak0".to_vec(), b"missionpack/pak2".to_vec()],
        referenced_checksums: b"111 -222 ".to_vec(),
        base_dir: b"baseq3".to_vec(),
        base_paks: 9,
        mission_dir: Some(b"missionpack".to_vec()),
        mission_paks: 4,
        current_game_dir: b"baseoa".to_vec(),
        cgame_pure_checksum: Some(111),
        ui_pure_checksum: Some(-222),
        general_pure_checksums: vec![111, -222, 333],
        checksum_feed: 0x1234_5678,
        server_id: 500,
        referenced_pure_report: Vec::new(),
        ..PakFacts::default()
    };
    paks.referenced_pure_report = client::ClientCore::expected_pure_report(&paks).unwrap();
    let core = ClientCore::default();
    assert!(core.pure_facts_ok(&paks));
    // Host uses the judgment: bad report on a pure server
    // disconnects with three packet writes in the transport.
    let facts = EndpointFacts {
        id: EndpointId(1),
        display: b"203.0.113.1:27960".to_vec(),
        locality: Locality::Remote,
        ip: Some(runtime::transport::IpFacts::V4 {
            address: [203, 0, 113, 1],
            port: 27960,
        }),
    };
    let transport = InMemoryTransport::new(
        Capabilities {
            max_datagram: 1400,
            broadcast: true,
            multicast: true,
            discovery: true,
            master_server: true,
            authorize_server: true,
            resolve: true,
        },
        vec![facts.clone()],
    );
    let mut host = ClientHost::new(
        ClientCore::default(),
        transport,
        FakeCgame,
        FakeServices,
        FakeInput,
    );
    host.core.state = SessionState::Active;
    host.core.server = Some(EndpointId(1));
    host.core.pure_server = true;
    let mut bad = paks.clone();
    bad.referenced_pure_report = b"111 -222 @ 1".to_vec();
    host.packet(
        Inbound {
            from: facts.clone(),
            bytes: b"\xff\xff\xff\xffprint\nhi\n".to_vec(),
        },
        1000,
        &bad,
    );
    assert_eq!(host.core.state, SessionState::Disconnected);
    let mut sent = 0;
    while host.transport.take_sent().is_some() {
        sent += 1;
    }
    assert_eq!(sent, 3);
    // Browser host boundary: local scan destinations and global
    // request through adapter resolution.
    host.local_servers_scan();
    let mut destinations = Vec::new();
    while let Some((destination, _)) = host.transport.take_sent() {
        destinations.push(destination);
    }
    assert_eq!(destinations.len(), 16);
    host.core.settings.master_servers[0] = b"203.0.113.1:27960".to_vec();
    host.global_servers_request(1, b"71", &[]);
    let (_, bytes) = host.transport.take_sent().unwrap();
    assert!(bytes.ends_with(b"getservers 71"));
}

#[test]
fn m6_2_gamestate_snapshot_demo() {
    use netcode::channel::{Link, Sending};
    use netcode::{Framing, Writer};
    let facts = EndpointFacts {
        id: EndpointId(1),
        display: b"203.0.113.1:27960".to_vec(),
        locality: Locality::Remote,
        ip: Some(runtime::transport::IpFacts::V4 {
            address: [203, 0, 113, 1],
            port: 27960,
        }),
    };
    let transport = InMemoryTransport::new(
        Capabilities {
            max_datagram: 1400,
            broadcast: false,
            multicast: false,
            discovery: false,
            master_server: false,
            authorize_server: false,
            resolve: false,
        },
        vec![facts.clone()],
    );
    let settings = ClientSettings {
        client_challenge: 42,
        qport: 27961,
        ..ClientSettings::default()
    };
    let mut host = ClientHost::new(
        ClientCore::new(settings),
        transport,
        FakeCgame,
        FakeServices,
        FakeInput,
    );
    host.core.state = SessionState::Connected;
    host.core.server = Some(EndpointId(1));
    host.core.challenge = 42;
    // Server-side datagram: gamestate then snapshot, channel-sequenced.
    let mut buffer = vec![0u8; 16384];
    let size = {
        let mut w = Writer {
            data: &mut buffer,
            framing: Framing::Compressed,
            bit: 0,
            size: 0,
            overflowed: false,
        };
        w.put(0, 32);
        w.put(2, 8);
        w.put(5, 32);
        w.put(3, 8);
        w.put(0, 16);
        w.text(br"\mapname\aggressor");
        w.put(3, 8);
        w.put(1, 16);
        w.text(br"\sv_serverid\77\sv_pure\0");
        w.put(8, 8);
        w.put(2, 32);
        w.put(1234, 32);
        w.put(7, 8);
        w.put(10000, 32);
        w.put(0, 8);
        w.put(0, 8);
        w.put(0, 8);
        let null = [abi::Word::default(); 117];
        netcode::player::write(&mut w, &null, &null);
        w.put(1023, 10);
        w.put(8, 8);
        w.size
    };
    buffer.truncate(size);
    let link = Link {
        client: false,
        port: 27961,
        challenge: 42,
        checksummed: true,
    };
    let mut sending = Sending::new();
    let mut held = vec![0u8; 16384];
    let datagram = sending.emit(&link, &buffer, &mut held);
    host.packet(
        Inbound {
            from: facts.clone(),
            bytes: datagram.bytes.clone(),
        },
        10_000,
        &PakFacts::default(),
    );
    assert_eq!(host.core.mapname, b"aggressor");
    assert!(host.core.snap.summary.valid);
    assert_eq!(host.core.snap.summary.server_time_ms, 10000);
    // Duplicate datagram is stale at the channel: no reparse.
    host.core.mapname = b"changed".to_vec();
    host.packet(
        Inbound {
            from: facts,
            bytes: datagram.bytes,
        },
        10_050,
        &PakFacts::default(),
    );
    assert_eq!(host.core.mapname, b"changed");
}

#[test]
fn m6_3_usercmd_packetdup_rate_cbot_injection() {
    use client::{InputAction, SessionState, UserCmd};
    let mut host = ClientHost::new(
        ClientCore::default(),
        FakeTransport,
        FakeCgame,
        FakeServices,
        FakeInput,
    );
    host.core.state = SessionState::Active;
    host.core.server = Some(EndpointId(1));
    host.core.server_time_ms = 10_000;
    host.core.snap.summary.valid = true;
    host.core.snap.summary.message_num = 0;
    host.set_binding(b'w' as i32, b"+forward");
    host.key_event(b'w' as i32, true, 1000);
    host.mouse_event(10, 0);
    host.core.input.old_frame_time_ms = 1000;
    let step = host.send_cmd(1050);
    assert!(
        step.effects
            .effects
            .iter()
            .any(|e| matches!(e, client::Effect::Send { .. }))
    );
    assert_eq!(host.core.cmd_at(host.core.cmd_number).forward, 127);
    // maxpackets gate: immediate second send at same realtime is
    // choked for a remote server (30/s => 33ms), cmd still created.
    let before = host.core.cmd_number;
    let step = host.send_cmd(1051);
    assert_eq!(host.core.cmd_number, before + 1);
    assert!(
        !step
            .effects
            .effects
            .iter()
            .any(|e| matches!(e, client::Effect::Send { .. }))
    );
    // cbot injection through same ring, then packetdup resend.
    host.inject_usercmd(UserCmd {
        server_time_ms: 10_100,
        forward: 127,
        buttons: 1,
        ..UserCmd::default()
    });
    let step = host.send_cmd(1100);
    assert!(
        step.effects
            .effects
            .iter()
            .any(|e| matches!(e, client::Effect::Send { .. }))
    );
    let _ = InputAction::Forward;
}

#[test]
#[ignore = "M6.4 cgame host and screen orchestration"]
fn m6_4_cgame_traps_prediction_screen() {}

#[test]
#[ignore = "M6.5 frame and lifecycle"]
fn m6_5_listen_remote_demo_menu_map_restart() {}

#[test]
#[ignore = "M6.6 assembled dry run"]
fn m6_6_local_four_remote_bots_impairment_reconnect_pure_demo() {}
