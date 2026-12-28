//! M5.4 client-host scaffold acceptance tests.
//!
//! Each ignored test names the M6 slice that unblocks it. Fakes here
//! are the scaffold shape executors fill against: fake transport,
//! fake cgame, fake retained services.

use client::{ClientCore, ClientSettings, PakFacts, SessionState, Step};
use runtime::ClientHost;
use runtime::client_host::{
    CgameCall, CgameEvent, CgameGuest, CgameTrapSink, CgameTrapStep, EXPECTED_FLIP_CROSSINGS,
    FrameArgs, InputService, RetainedServices,
};
use runtime::server_host::{GuestAccess, GuestBytes, Trap};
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

/// Scripted cgame: on Init registers a command and reads gamestate;
/// on Draw reads snapshot/usercmd/server command and updates screen
/// once (nested draw guard via depth); console command claims
/// "scores". Guest memory is a real GuestBytes allocation.
struct FakeCgame {
    guest: GuestBytes,
    depth: usize,
    claimed: bool,
}
impl Default for FakeCgame {
    fn default() -> Self {
        Self {
            guest: GuestBytes::new(65536),
            depth: 0,
            claimed: false,
        }
    }
}
impl FakeCgame {
    fn trap(
        &mut self,
        sink: &mut dyn CgameTrapSink,
        number: i32,
        args: &[i32],
    ) -> Result<i32, runtime::Fault> {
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
    fn call(
        &mut self,
        sink: &mut dyn CgameTrapSink,
        call: CgameCall,
    ) -> Result<i32, runtime::Fault> {
        sink.enter(call, &self.guest);
        self.depth += 1;
        let result = (|| {
            match call {
                CgameCall::Init { .. } => {
                    self.guest.write_bytes(100, b"scores\0");
                    self.trap(sink, 15, &[100])?; // CG_ADDCOMMAND
                    self.trap(sink, 50, &[1000])?; // CG_GETGAMESTATE
                    self.trap(sink, 49, &[22000])?; // CG_GETGLCONFIG
                    Ok(0)
                }
                CgameCall::DrawActiveFrame { .. } => {
                    if self.depth == 1 {
                        self.trap(sink, 51, &[100, 104])?; // current snapshot
                        self.trap(sink, 52, &[3, 1000])?; // get snapshot 3
                        self.trap(sink, 54, &[])?; // current cmd
                        self.trap(sink, 55, &[1, 200])?; // get usercmd 1
                        self.trap(sink, 53, &[6])?; // server command 6
                        self.trap(sink, 7, &[])?; // argc after delivery
                        self.trap(sink, 17, &[])?; // update screen (nested draw)
                    }
                    Ok(0)
                }
                CgameCall::ConsoleCommand => {
                    let argc = self.trap(sink, 7, &[])?;
                    self.claimed = argc > 0;
                    Ok(self.claimed as i32)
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

#[derive(Default)]
struct FakeServices {
    screen: Vec<client::ScreenCall>,
    traps: Vec<i32>,
}
impl RetainedServices for FakeServices {
    fn screen_call(&mut self, call: client::ScreenCall, _args: FrameArgs) -> Step {
        self.screen.push(call);
        Step::Done
    }
    fn ui_is_fullscreen(&mut self) -> bool {
        false
    }
    fn cgame_trap(
        &mut self,
        trap: &Trap,
        _guest: &mut dyn GuestAccess,
    ) -> Result<i32, runtime::Fault> {
        self.traps.push(trap.number);
        Ok(0)
    }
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
        FakeCgame::default(),
        FakeServices::default(),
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
        FakeCgame::default(),
        FakeServices::default(),
        FakeInput,
    );
    host.client_init();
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
    host.frame(16, 10_101, &PakFacts::default()).unwrap();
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
        host.frame(16, 20_000 + i, &PakFacts::default()).unwrap();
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
    // C client always sends cp and lets the server judge
    // (cl_main.c:1914): bad report queues cp, no self-disconnect.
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
        FakeCgame::default(),
        FakeServices::default(),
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
    assert_eq!(host.core.state, SessionState::Active);
    assert!(
        !host
            .core
            .reliable_out
            .iter()
            .any(|(_, c)| c.starts_with(b"cp "))
    );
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
        FakeCgame::default(),
        FakeServices::default(),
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
        FakeCgame::default(),
        FakeServices::default(),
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
fn m6_4_cgame_traps_prediction_screen() {
    use client::{SessionState, StereoFrame};
    let mut host = ClientHost::new(
        ClientCore::default(),
        FakeTransport,
        FakeCgame::default(),
        FakeServices::default(),
        FakeInput,
    );
    // Gamestate/snapshot/server-command state as M6.2 parse leaves it.
    host.core.configstrings = vec![Vec::new(); 1024];
    host.core.configstrings[0] = br"\mapname\aggressor".to_vec();
    host.core.configstrings[2] = b"hello".to_vec();
    host.core.server_message_sequence = 3;
    host.core.last_executed_server_command = 5;
    host.core.client_num = 0;
    host.core.server_commands = vec![Vec::new(); 64];
    host.core.server_command_sequence = 6;
    host.core.server_commands[6] = b"print \"hi\"".to_vec();
    host.core.snap.summary.valid = true;
    host.core.snap.summary.message_num = 3;
    host.core.snap.summary.server_time_ms = 10_000;
    host.core.snap.server_command_num = 6;
    host.core.snapshot_ring = vec![client::Snapshot::default(); 32];
    host.core.snapshot_ring[3] = host.core.snap.clone();
    host.core.new_snapshots = true;
    host.core.cmds = vec![client::UserCmd::default(); 64];
    host.core.cmd_number = 1;
    host.core.cmds[1].forward = 127;
    host.core.cgame.screen_initialized = true;
    host.screen_facts.demo_recording = true;

    host.init_cgame(None).unwrap();
    assert_eq!(host.core.state, SessionState::Primed);
    assert!(host.core.is_cgame_command(b"scores"));
    // Gamestate guest image: configstring 2 packed after serverinfo.
    let guest = host.cgame.guest_data().to_vec();
    let offset = i32::from_le_bytes(guest[1000 + 8..1000 + 12].try_into().unwrap());
    assert!(offset > 1);
    assert_eq!(&guest[1000 + 4096 + offset as usize..][..5], b"hello");

    // First snapshot + screen: cgame draw, demo overlay, console.
    let step = host.cgame_frame(9_900).unwrap();
    let _ = step;
    assert_eq!(host.core.state, SessionState::Active);
    assert_eq!(host.core.server_time_ms, 10_000);
    // Server command delivered to cgame argv exactly once.
    assert_eq!(host.core.command_argv[0], b"print");
    assert_eq!(host.core.last_executed_server_command, 6);
    // Trap order: init traps, then draw traps, nested draw inside
    // CG_UPDATESCREEN, screen calls in cl_scrn order.
    let traps: Vec<i32> = host
        .cgame_transcript
        .iter()
        .filter_map(|e| match e {
            CgameEvent::Trap { number, .. } => Some(*number),
            _ => None,
        })
        .collect();
    assert_eq!(&traps[..3], &[15, 50, 49]);
    assert_eq!(&traps[3..9], &[51, 52, 54, 55, 53, 7]);
    assert_eq!(traps[9], 17);
    let enters = host
        .cgame_transcript
        .iter()
        .filter(|e| matches!(e, CgameEvent::Enter(CgameCall::DrawActiveFrame { .. })))
        .count();
    assert_eq!(enters, 2, "outer draw plus nested updatescreen draw");
    assert!(
        host.services
            .screen
            .contains(&client::ScreenCall::DrawDemoRecording)
    );
    assert!(
        host.services
            .screen
            .contains(&client::ScreenCall::ConsoleDraw)
    );
    // Console command claim through argv traps.
    let (claimed, _) = host
        .cgame_console_command(vec![b"scores".to_vec()])
        .unwrap();
    assert!(claimed);
    // Shutdown clears catcher/started and unloads.
    host.core.input.catcher = client::KEYCATCH_CGAME;
    host.shutdown_cgame().unwrap();
    assert!(!host.core.cgame.started);
    assert_eq!(host.core.input.catcher & client::KEYCATCH_CGAME, 0);
    let _ = StereoFrame::Center;
}

#[test]
fn m6_5_listen_remote_demo_menu_map_restart() {
    use client::LifecycleCall;
    let mut host = ClientHost::new(
        ClientCore::default(),
        FakeTransport,
        FakeCgame::default(),
        FakeServices::default(),
        FakeInput,
    );
    let init = host.client_init();
    assert!(init.effects.effects.iter().any(|e| matches!(
        e,
        client::Effect::Console { line, .. } if line.starts_with(b"----- Client Initialization")
    )));
    // Menu frame while disconnected: main menu + tail order.
    host.frame(16, 1000, &PakFacts::default()).unwrap();
    let tail: Vec<_> = host.lifecycle_transcript.iter().rev().take(5).collect();
    assert_eq!(
        tail,
        vec![
            &LifecycleCall::ConsoleRun,
            &LifecycleCall::RunCinematic,
            &LifecycleCall::VoiceFrame,
            &LifecycleCall::AudioUpdate,
            &LifecycleCall::SetMainMenu
        ]
    );
    // Listen server: map loading, server frame leg, map change.
    let step = host.local_server(true, b"oa_shouse", 2000);
    assert!(step.requests.iter().any(|r| matches!(
        r,
        runtime::client_host::Request::LocalServer { start: true, .. }
    )));
    let mut server_frames = 0;
    host.frame_with_server(16, 2016, &PakFacts::default(), &mut |msec| {
        server_frames += msec;
        client::Effects::default()
    })
    .unwrap();
    assert_eq!(server_frames, 16);
    host.map_loading(b"oa_dm1", 3000);
    assert_eq!(host.core.mapname, b"oa_dm1".to_vec());
    // Restart paths keep order; error drop returns to menu.
    host.core.state = SessionState::Active;
    let fx = host.vid_restart(false, &PakFacts::default());
    assert!(
        fx.requests
            .contains(&runtime::client_host::Request::RestartRenderer)
    );
    host.snd_restart(true, &PakFacts::default());
    let fx = host.error_drop(b"boom");
    assert!(fx.effects.effects.iter().any(|e| matches!(
        e,
        client::Effect::Error { code: 1, reason } if reason == b"boom"
    )));
    // Com_Error host leg disconnects; domain error alone does not
    // duplicate that leg. Explicit drop reaches menu state.
    host.drop_to_menu(true);
    assert_eq!(host.core.state, SessionState::Disconnected);
    // Demo + cinematic send gate.
    host.core.demo_playing = true;
    assert!(!host.core.ready_to_send_packet(4000));
    host.core.demo_playing = false;
    host.core.cgame.cinematic = true;
    assert!(!host.core.ready_to_send_packet(4000));
    assert!(host.core.write_packet().effects.is_empty());
    host.core.cgame.cinematic = false;
    host.client_shutdown(b"quit", true);
    assert!(!host.core.lifecycle.running);
}

#[test]
fn m6_6_local_four_remote_bots_impairment_reconnect_pure_demo() {
    // The assembled scenario itself is the crates-native harness
    // check (one local + four remote ClientHosts, bots, impairment,
    // reconnect, pure/packet-external refusal, demo playback, over
    // in-memory and UDP transports, with faults and a stub). This
    // test pins the check's contract so the acceptance cannot be
    // deleted or renamed silently; the check runs in the sweep and
    // in B3 with pack assets.
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let check = root.join("harness/checks/assembled-client");
    let manifest = std::fs::read_to_string(check.join("check.json")).expect("check.json");
    for crate_name in ["idt3-runtime", "idt3-client", "idt3-server", "idt3-netcode"] {
        assert!(manifest.contains(crate_name), "root crate {crate_name}");
    }
    assert!(manifest.contains("--negative-test"));
    let drive = std::fs::read_to_string(check.join("drive.rs")).expect("drive.rs");
    for leg in [
        "local-four-remote",
        "bots",
        "impairment",
        "reconnect",
        "pure-refusal",
        "packet-external-paks",
        "demo-playback",
        "in-memory-transport",
        "udp-transport",
        "qvm-guests",
        "sequencing",
    ] {
        assert!(drive.contains(leg), "leg {leg}");
    }
    for fault in [
        "local",
        "sequencing",
        "impairment",
        "bots",
        "reconnect",
        "pure",
        "demo",
        "udp",
        "qvm",
    ] {
        assert!(drive.contains(fault), "fault {fault}");
    }
}

#[test]
fn m7_1_frame_realtime_accumulation_auto_record_restart_requests() {
    use client::LifecycleCall;
    use runtime::client_host::Request;
    let mut host = ClientHost::new(
        ClientCore::default(),
        FakeTransport,
        FakeCgame::default(),
        FakeServices::default(),
        FakeInput,
    );
    host.client_init();
    // Realtime accumulates by msec; caller readings that jump or
    // go backwards do not assign it.
    host.frame(16, 10_000, &PakFacts::default()).unwrap();
    assert_eq!(host.core.realtime_ms, 16);
    host.frame(16, 5, &PakFacts::default()).unwrap();
    assert_eq!(host.core.realtime_ms, 32);
    // A packet arrival reading ahead is observed monotonically;
    // the next frame accumulates on top of it.
    host.packet(
        Inbound {
            from: EndpointFacts {
                id: EndpointId(1),
                display: b"203.0.113.1:27960".to_vec(),
                locality: Locality::Remote,
                ip: None,
            },
            bytes: b"\xff\xff\xff\xffprint\nhello\n".to_vec(),
        },
        1_000,
        &PakFacts::default(),
    );
    assert_eq!(host.core.realtime_ms, 1_000);
    assert_eq!(host.core.last_packet_ms, 1_000);
    host.frame(50, 900, &PakFacts::default()).unwrap();
    assert_eq!(host.core.realtime_ms, 1_050);
    // Auto-record through the frame leg: start while active with
    // the stamp-server-map name, stop on leaving active.
    host.core.settings.auto_record_demo = true;
    host.core.settings.auto_record_stamp = b"20261224210000".to_vec();
    host.core.settings.server_name = b"203.0.113.1:27960".to_vec();
    host.core.mapname = b"maps/oa_shouse.bsp".to_vec();
    host.core.state = SessionState::Active;
    host.core.snap.summary.valid = true;
    let step = host.frame(16, 1_066, &PakFacts::default()).unwrap();
    assert!(host.core.demo_recording);
    assert!(step.effects.effects.iter().any(|e| matches!(
        e,
        client::Effect::Lifecycle {
            call: LifecycleCall::StartAutoRecordDemo { name }
        } if name == b"20261224210000-203.0.113.1.27960-oa_shouse"
    )));
    host.core.state = SessionState::Primed;
    let step = host.frame(16, 1_082, &PakFacts::default()).unwrap();
    assert!(!host.core.demo_recording);
    assert!(step.effects.effects.iter().any(|e| matches!(
        e,
        client::Effect::Lifecycle {
            call: LifecycleCall::StopAutoRecordDemo
        }
    )));
    // Restart variants reach the request mapping from the real
    // vid/snd restart paths.
    let fx = host.vid_restart(false, &PakFacts::default());
    assert!(fx.requests.contains(&Request::RestartRenderer));
    let fx = host.snd_restart(false, &PakFacts::default());
    assert!(fx.requests.contains(&Request::RestartSound));
    assert!(fx.requests.contains(&Request::RestartRenderer));
}

#[test]
fn m71b_trap_faults_and_catcher_deferred() {
    // M7.1b must-fix 1/3: CG_ERROR and bad traps fault with C
    // wording (never silent 0), and CG_KEY_SETCATCHER reaches the
    // retained Key_SetCatcher leg even in deferred product mode.
    let mut host = ClientHost::new(
        ClientCore::default(),
        FakeTransport,
        FakeCgame::default(),
        FakeServices::default(),
        FakeInput,
    );
    host.defer_host_actions = true;
    let mut guest = GuestBytes::new(65536);
    guest.write_bytes(100, b"boom %s\0");
    let err = host
        .dispatch_external_trap(&Trap::new(1, &[100]), &mut guest)
        .unwrap_err();
    assert_eq!(err, runtime::Fault::Drop("boom %s".to_string()));
    let err = host
        .dispatch_external_trap(&Trap::new(999, &[]), &mut guest)
        .unwrap_err();
    assert_eq!(
        err,
        runtime::Fault::Drop("Bad cgame system trap: 999".to_string())
    );
    host.core.input.catcher = client::KEYCATCH_CONSOLE;
    let (step, _, _, actions) = host
        .dispatch_external_trap(&Trap::new(62, &[client::KEYCATCH_CGAME]), &mut guest)
        .unwrap();
    assert_eq!(step, CgameTrapStep::Answer(0));
    assert_eq!(
        host.core.input.catcher,
        client::KEYCATCH_CGAME | client::KEYCATCH_CONSOLE
    );
    assert!(host.services.traps.is_empty());
    assert!(actions.iter().any(|a| matches!(
        a,
        runtime::client_host::HostAction::Effect(client::Effect::Lifecycle {
            call: client::LifecycleCall::SetKeyCatcher { .. }
        })
    )));
}

#[test]
fn client_host_erased_ui_guest_drives_nested_updatescreen_and_unwinds_faults() {
    use runtime::client_host::{UiCall, UiFileLoader, UiGuest, UiTrapSink};
    use sdk_types::HostStep;

    struct ScriptedUi {
        guest: GuestBytes,
        budget: usize,
        refreshes: usize,
        queried_cs: Vec<u8>,
    }
    impl ScriptedUi {
        fn new(budget: usize) -> Self {
            Self {
                guest: GuestBytes::new(4096),
                budget,
                refreshes: 0,
                queried_cs: Vec::new(),
            }
        }
        fn drive_trap(
            &mut self,
            sink: &mut dyn UiTrapSink,
            trap: Trap,
        ) -> Result<i32, runtime::Fault> {
            let mut step = sink.dispatch(&trap, &mut self.guest)?;
            loop {
                match step {
                    HostStep::Done(value) => return Ok(value),
                    HostStep::Nested(nested) => {
                        let answer = self.call(sink, nested);
                        step = sink.nested_done(nested, answer, &mut self.guest)?;
                    }
                }
            }
        }
    }
    impl UiGuest for ScriptedUi {
        fn call(&mut self, sink: &mut dyn UiTrapSink, call: UiCall) -> Result<i32, runtime::Fault> {
            sink.enter(call, &self.guest);
            let result = match call {
                UiCall::KeyEvent { .. } => self.drive_trap(sink, Trap::new(28, &[])),
                UiCall::Refresh { .. } => {
                    self.refreshes += 1;
                    // Immediate query during nested step: read configstring 1.
                    let ok = self.drive_trap(sink, Trap::new(45, &[1, 100, 32]))?;
                    assert_eq!(ok, 1);
                    self.queried_cs = self.guest.string(100);
                    if self.budget > 0 {
                        self.budget -= 1;
                        self.drive_trap(sink, Trap::new(28, &[]))?;
                    }
                    Ok(0)
                }
                _ => Ok(0),
            };
            if let Ok(v) = result {
                sink.exit(call, v, &self.guest);
            }
            result
        }
    }
    struct NoLoader;
    impl UiFileLoader for NoLoader {
        fn load(&mut self, _name: &str) -> Option<Vec<u8>> {
            None
        }
    }

    // Depth-2 nested UI_UPDATESCREEN settles cleanly via erased slot.
    let mut host = ClientHost::new(
        ClientCore::default(),
        FakeTransport,
        FakeCgame::default(),
        FakeServices::default(),
        FakeInput,
    )
    .with_ui_guest(Box::new(ScriptedUi::new(1)));
    host.core.cgame.screen_initialized = true;
    host.core.state = SessionState::Connecting;
    host.core.configstrings = vec![Vec::new(), b"dm17".to_vec()];

    let (val, _, _, _, _) = host
        .call_ui(
            UiCall::KeyEvent {
                key: 27,
                down: true,
            },
            &mut NoLoader,
            FrameArgs {
                now_ms: 1000,
                ..FrameArgs::default()
            },
        )
        .unwrap();
    assert_eq!(val, 0);
    assert_eq!(host.core.cgame.screen_recursive, 0);
    assert_eq!(
        host.services
            .screen
            .iter()
            .filter(|c| **c == client::ScreenCall::EndFrame)
            .count(),
        2
    );

    // Depth-3 nested UI_UPDATESCREEN faults cleanly and leaves
    // screen_recursive reset to 0 for subsequent frames.
    host.set_ui_guest(Box::new(ScriptedUi::new(2)));
    let err = host
        .call_ui(
            UiCall::KeyEvent {
                key: 27,
                down: true,
            },
            &mut NoLoader,
            FrameArgs {
                now_ms: 1050,
                ..FrameArgs::default()
            },
        )
        .unwrap_err();
    assert_eq!(
        err,
        runtime::Fault::Fatal(String::from("SCR_UpdateScreen: recursively called"))
    );
    assert_eq!(host.core.cgame.screen_recursive, 0);
}
