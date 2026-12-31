//! M5.4 client-host scaffold acceptance tests.
//!
//! Each ignored test names the M6 slice that unblocks it. Fakes here
//! are the scaffold shape executors fill against: fake transport,
//! fake cgame, fake retained services.

use client::{ClientCore, ClientSettings, PakFacts, SessionState, Step};
use runtime::client_game::{
    CgameCall, CgameDispatch, CgameGuest, CgameTrapSink, CgameTrapStep, QvmClient, QvmUi,
};
use runtime::engine::Composition;
use runtime::engine::client::ClientHost;
use runtime::engine::client::services::{
    EXPECTED_FLIP_CROSSINGS, FrameArgs, HostAction, InputService, Request, RetainedServices,
};
use runtime::engine::contracts::SessionEndReason;
use runtime::guest::{GuestAccess, GuestBytes, Trap};
use runtime::transport::{
    AdapterError, Capabilities, Destination, EndpointFacts, EndpointId, InMemoryTransport, Inbound,
    Locality, ResolveError, SendOutcome, Transport,
};

struct FakeTransport;
impl Transport for FakeTransport {
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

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
    /// Cgame traps settled, of any kind.
    trap_count: usize,
    /// Answer pak facts that name how far the guest got.
    tracks_paks: bool,
    trap_numbers: Vec<i32>,
    last_guest: Vec<u8>,
    draw_enters: usize,
}
impl RetainedServices for FakeServices {
    fn pak_facts(&mut self) -> Option<PakFacts> {
        self.tracks_paks.then(|| PakFacts {
            referenced_pure_report: format!("after {} traps", self.trap_count).into_bytes(),
            ..PakFacts::default()
        })
    }
    fn guest_trap_hook(
        &mut self,
        kind: i32,
        after: bool,
        trap: &Trap,
        _: &dyn GuestAccess,
        _: i32,
    ) {
        if kind == 0 && after {
            self.trap_count += 1;
            self.trap_numbers.push(trap.number);
        }
    }
    fn guest_call_hook(
        &mut self,
        kind: i32,
        after: bool,
        export: (i32, [i32; 3], usize),
        guest: &dyn GuestAccess,
        _: i32,
    ) {
        if kind == 0 && after {
            self.last_guest = guest.data().to_vec();
        }
        if kind == 0 && !after && export.0 == 3 {
            self.draw_enters += 1;
        }
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn screen_call(&mut self, call: client::ScreenCall, _args: FrameArgs) -> Step {
        self.screen.push(call);
        Step::Done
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

fn no_server() -> Box<dyn runtime::engine::contracts::ServerGame> {
    unreachable!("client tests never build the server game")
}

fn make_host<T: Transport + 'static>(
    core: ClientCore,
    transport: T,
    services: FakeServices,
) -> ClientHost {
    let mut host = ClientHost::new(
        Composition {
            server: no_server,
            client: None,
        },
        core,
        Box::new(transport),
        Box::new(services),
        Box::new(FakeInput),
    );
    host.build_game_with(Box::new(QvmClient::with_guests(
        Box::new(QvmUi::empty()),
        Box::new(FakeCgame::default()),
        None,
    )))
    .unwrap();
    host
}

fn host_transport(host: &mut ClientHost) -> &mut InMemoryTransport {
    host.state
        .transport
        .as_any_mut()
        .downcast_mut::<InMemoryTransport>()
        .expect("in-memory transport")
}

fn services(host: &mut ClientHost) -> &mut FakeServices {
    host.state
        .services
        .as_any_mut()
        .downcast_mut::<FakeServices>()
        .expect("fake services")
}

struct FakeInput;
impl InputService for FakeInput {
    fn poll(&mut self, _core: &mut ClientCore) -> Step {
        Step::Done
    }
}

#[test]
fn scaffold_host_composes_with_fakes() {
    let host = make_host(
        ClientCore::default(),
        FakeTransport,
        FakeServices::default(),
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
    let mut host = make_host(
        ClientCore::new(settings),
        transport,
        FakeServices::default(),
    );
    host.client_init();
    host.connect(EndpointId(1), 10_000);
    assert_eq!(host.state.core.state, SessionState::Connecting);
    assert!(host_transport(&mut host).take_sent().is_some());
    host.packet(
        Inbound {
            from: facts.clone(),
            bytes: b"\xff\xff\xff\xffchallengeResponse 777 42 71".to_vec(),
        },
        10_100,
        &PakFacts::default(),
    );
    assert_eq!(host.state.core.state, SessionState::Challenging);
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
    assert_eq!(host.state.core.state, SessionState::Connected);
    host.state.core.settings.timeout_ms = 10;
    for i in 0..6 {
        host.frame(16, 20_000 + i, &PakFacts::default()).unwrap();
    }
    assert_eq!(host.state.core.state, SessionState::Disconnected);
    host.reconnect(21_000, 4242);
    assert_eq!(host.state.core.state, SessionState::Connecting);
    assert_eq!(host.state.core.challenge, 4242);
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
    let mut host = make_host(ClientCore::default(), transport, FakeServices::default());
    host.state.core.state = SessionState::Active;
    host.state.core.server = Some(EndpointId(1));
    host.state.core.pure_server = true;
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
    assert_eq!(host.state.core.state, SessionState::Active);
    assert!(
        !host
            .state
            .core
            .reliable_out
            .iter()
            .any(|(_, c)| c.starts_with(b"cp "))
    );
    // Browser host boundary: local scan destinations and global
    // request through adapter resolution.
    host.local_servers_scan();
    let mut destinations = Vec::new();
    while let Some((destination, _)) = host_transport(&mut host).take_sent() {
        destinations.push(destination);
    }
    assert_eq!(destinations.len(), 16);
    host.state.core.settings.master_servers[0] = b"203.0.113.1:27960".to_vec();
    host.global_servers_request(1, b"71", &[]);
    let (_, bytes) = host_transport(&mut host).take_sent().unwrap();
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
    let mut host = make_host(
        ClientCore::new(settings),
        transport,
        FakeServices::default(),
    );
    host.state.core.state = SessionState::Connected;
    host.state.core.server = Some(EndpointId(1));
    host.state.core.challenge = 42;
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
    assert_eq!(host.state.core.mapname, b"aggressor");
    assert!(host.state.core.snap.summary.valid);
    assert_eq!(host.state.core.snap.summary.server_time_ms, 10000);
    // Duplicate datagram is stale at the channel: no reparse.
    host.state.core.mapname = b"changed".to_vec();
    host.packet(
        Inbound {
            from: facts,
            bytes: datagram.bytes,
        },
        10_050,
        &PakFacts::default(),
    );
    assert_eq!(host.state.core.mapname, b"changed");
}

#[test]
fn m6_3_usercmd_packetdup_rate_cbot_injection() {
    use client::{InputAction, SessionState, UserCmd};
    let mut host = make_host(
        ClientCore::default(),
        FakeTransport,
        FakeServices::default(),
    );
    host.state.core.state = SessionState::Active;
    host.state.core.server = Some(EndpointId(1));
    host.state.core.server_time_ms = 10_000;
    host.state.core.snap.summary.valid = true;
    host.state.core.snap.summary.message_num = 0;
    host.set_binding(b'w' as i32, b"+forward");
    host.input_key_event(b'w' as i32, true, 1000);
    host.mouse_event(10, 0);
    host.state.core.input.old_frame_time_ms = 1000;
    let step = host.send_cmd(1050);
    assert!(
        step.effects
            .effects
            .iter()
            .any(|e| matches!(e, client::Effect::Send { .. }))
    );
    assert_eq!(
        host.state.core.cmd_at(host.state.core.cmd_number).forward,
        127
    );
    // maxpackets gate: immediate second send at same realtime is
    // choked for a remote server (30/s => 33ms), cmd still created.
    let before = host.state.core.cmd_number;
    let step = host.send_cmd(1051);
    assert_eq!(host.state.core.cmd_number, before + 1);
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
fn pure_report_is_read_after_cgame_init() {
    let report = |tracks_paks| {
        let mut host = make_host(
            ClientCore::default(),
            FakeTransport,
            FakeServices {
                tracks_paks,
                ..FakeServices::default()
            },
        );
        host.state.core.configstrings = vec![Vec::new(); 1024];
        host.state.core.server_id = 500;
        host.state.last_paks = Some(PakFacts {
            referenced_pure_report: b"from the packet".to_vec(),
            ..PakFacts::default()
        });
        host.begin_session().unwrap();
        let traps = services(&mut host).trap_count;
        let sent = host
            .state
            .core
            .reliable_out
            .iter()
            .map(|(_, command)| command)
            .find(|command| command.starts_with(b"cp "))
            .expect("a pure report")
            .clone();
        (String::from_utf8(sent).unwrap(), traps)
    };
    let (sent, traps) = report(true);
    assert!(traps > 0);
    assert_eq!(sent, format!("cp 500 after {traps} traps"));
    assert_eq!(report(false).0, "cp 500 from the packet");
}

#[test]
fn m6_4_cgame_traps_prediction_screen() {
    use client::{SessionState, StereoFrame};
    let mut host = make_host(
        ClientCore::default(),
        FakeTransport,
        FakeServices::default(),
    );
    // Gamestate/snapshot/server-command state as M6.2 parse leaves it.
    host.state.core.configstrings = vec![Vec::new(); 1024];
    host.state.core.configstrings[0] = br"\mapname\aggressor".to_vec();
    host.state.core.configstrings[2] = b"hello".to_vec();
    host.state.core.server_message_sequence = 3;
    host.state.core.last_executed_server_command = 5;
    host.state.core.client_num = 0;
    host.state.core.server_commands = vec![Vec::new(); 64];
    host.state.core.server_command_sequence = 6;
    host.state.core.server_commands[6] = b"print \"hi\"".to_vec();
    host.state.core.snap.summary.valid = true;
    host.state.core.snap.summary.message_num = 3;
    host.state.core.snap.summary.server_time_ms = 10_000;
    host.state.core.snap.server_command_num = 6;
    host.state.core.snapshot_ring = vec![client::Snapshot::default(); 32];
    host.state.core.snapshot_ring[3] = host.state.core.snap.clone();
    host.state.core.new_snapshots = true;
    host.state.core.cmds = vec![client::UserCmd::default(); 64];
    host.state.core.cmd_number = 1;
    host.state.core.cmds[1].forward = 127;
    host.state.core.cgame.screen_initialized = true;
    host.state.screen_facts.demo_recording = true;

    host.begin_session().unwrap();
    assert_eq!(host.state.core.state, SessionState::Primed);
    assert!(host.state.core.is_cgame_command(b"scores"));
    // Gamestate guest image: configstring 2 packed after serverinfo.
    let guest = services(&mut host).last_guest.clone();
    let offset = i32::from_le_bytes(guest[1000 + 8..1000 + 12].try_into().unwrap());
    assert!(offset > 1);
    assert_eq!(&guest[1000 + 4096 + offset as usize..][..5], b"hello");

    // First snapshot + screen: cgame draw, demo overlay, console.
    let effects = host.state.core.set_cgame_time(9_900);
    host.perform(effects);
    let step = host.update_screen().unwrap();
    let _ = step;
    assert_eq!(host.state.core.state, SessionState::Active);
    assert_eq!(host.state.core.server_time_ms, 10_000);
    // Server command delivered to cgame argv exactly once.
    assert_eq!(host.state.core.command_argv[0], b"print");
    assert_eq!(host.state.core.last_executed_server_command, 6);
    // Trap order: init traps, then draw traps, nested draw
    // inside CG_UPDATESCREEN, screen calls in cl_scrn order.
    // Recorded through the services hooks (the transcript
    // itself is adapter-owned now).
    {
        let traps = services(&mut host).trap_numbers.clone();
        assert_eq!(&traps[..3], &[15, 50, 49]);
        assert_eq!(&traps[3..9], &[51, 52, 54, 55, 53, 7]);
        assert_eq!(traps[9], 17);
        assert_eq!(
            services(&mut host).draw_enters,
            2,
            "outer draw plus nested updatescreen draw"
        );
    }
    assert!(
        services(&mut host)
            .screen
            .contains(&client::ScreenCall::DrawDemoRecording)
    );
    assert!(
        services(&mut host)
            .screen
            .contains(&client::ScreenCall::ConsoleDraw)
    );
    // Console command claim through argv traps.
    let (claimed, _) = host
        .session_console_command(vec![b"scores".to_vec()])
        .unwrap();
    assert!(claimed);
    // Shutdown clears catcher/started and unloads.
    host.state.core.input.catcher = client::KEYCATCH_CGAME;
    host.end_session(SessionEndReason::Disconnect).unwrap();
    assert!(!host.state.core.cgame.started);
    assert_eq!(host.state.core.input.catcher & client::KEYCATCH_CGAME, 0);
    let _ = StereoFrame::Center;
}

#[test]
fn m6_5_listen_remote_demo_menu_map_restart() {
    let mut host = make_host(
        ClientCore::default(),
        FakeTransport,
        FakeServices::default(),
    );
    let init = host.client_init();
    assert!(init.effects.effects.iter().any(|e| matches!(
        e,
        client::Effect::Console { line, .. } if line.starts_with(b"----- Client Initialization")
    )));
    // Menu frame while disconnected: main menu + tail order.
    host.frame(16, 1000, &PakFacts::default()).unwrap();
    #[cfg(feature = "harness")]
    {
        let tail: Vec<_> = host
            .state
            .lifecycle_transcript
            .iter()
            .rev()
            .take(5)
            .collect();
        assert_eq!(
            tail,
            vec![
                &client::LifecycleCall::ConsoleRun,
                &client::LifecycleCall::RunCinematic,
                &client::LifecycleCall::VoiceFrame,
                &client::LifecycleCall::AudioUpdate,
                &client::LifecycleCall::SetMainMenu
            ]
        );
    }
    // Listen server: map loading, server frame leg, map change.
    let step = host.local_server(true, b"oa_shouse", 2000);
    assert!(
        step.requests
            .iter()
            .any(|r| matches!(r, Request::LocalServer { start: true, .. }))
    );
    let mut server_frames = 0;
    host.frame_with_server(16, 2016, &PakFacts::default(), &mut |msec| {
        server_frames += msec;
        client::Effects::default()
    })
    .unwrap();
    assert_eq!(server_frames, 16);
    host.map_loading(b"oa_dm1", 3000);
    assert_eq!(host.state.core.mapname, b"oa_dm1".to_vec());
    // Restart paths keep order; error drop returns to menu.
    host.state.core.state = SessionState::Active;
    let fx = host.vid_restart(false, &PakFacts::default());
    assert!(fx.requests.contains(&Request::RestartRenderer));
    host.snd_restart(true, &PakFacts::default());
    let fx = host.error_drop(b"boom");
    assert!(fx.effects.effects.iter().any(|e| matches!(
        e,
        client::Effect::Error { code: 1, reason } if reason == b"boom"
    )));
    // Com_Error host leg disconnects; domain error alone does not
    // duplicate that leg. Explicit drop reaches menu state.
    host.drop_to_menu(true);
    assert_eq!(host.state.core.state, SessionState::Disconnected);
    // Demo + cinematic send gate.
    host.state.core.demo_playing = true;
    assert!(!host.state.core.ready_to_send_packet(4000));
    host.state.core.demo_playing = false;
    host.state.core.cgame.cinematic = true;
    assert!(!host.state.core.ready_to_send_packet(4000));
    assert!(host.state.core.write_packet().effects.is_empty());
    host.state.core.cgame.cinematic = false;
    host.client_shutdown(b"quit", true);
    assert!(!host.state.core.lifecycle.running);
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
    use Request;
    let mut host = make_host(
        ClientCore::default(),
        FakeTransport,
        FakeServices::default(),
    );
    host.client_init();
    // Realtime accumulates by msec; caller readings that jump or
    // go backwards do not assign it.
    host.frame(16, 10_000, &PakFacts::default()).unwrap();
    assert_eq!(host.state.core.realtime_ms, 16);
    host.frame(16, 5, &PakFacts::default()).unwrap();
    assert_eq!(host.state.core.realtime_ms, 32);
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
    assert_eq!(host.state.core.realtime_ms, 1_000);
    assert_eq!(host.state.core.last_packet_ms, 1_000);
    host.frame(50, 900, &PakFacts::default()).unwrap();
    assert_eq!(host.state.core.realtime_ms, 1_050);
    // Auto-record through the frame leg: start while active with
    // the stamp-server-map name, stop on leaving active.
    host.state.core.settings.auto_record_demo = true;
    host.state.core.settings.auto_record_stamp = b"20261224210000".to_vec();
    host.state.core.settings.server_name = b"203.0.113.1:27960".to_vec();
    host.state.core.mapname = b"maps/oa_shouse.bsp".to_vec();
    host.state.core.state = SessionState::Active;
    host.state.core.snap.summary.valid = true;
    let step = host.frame(16, 1_066, &PakFacts::default()).unwrap();
    assert!(host.state.core.demo_recording);
    assert!(step.effects.effects.iter().any(|e| matches!(
        e,
        client::Effect::Lifecycle {
            call: client::LifecycleCall::StartAutoRecordDemo { name }
        } if name == b"20261224210000-203.0.113.1.27960-oa_shouse"
    )));
    host.state.core.state = SessionState::Primed;
    let step = host.frame(16, 1_082, &PakFacts::default()).unwrap();
    assert!(!host.state.core.demo_recording);
    assert!(step.effects.effects.iter().any(|e| matches!(
        e,
        client::Effect::Lifecycle {
            call: client::LifecycleCall::StopAutoRecordDemo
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
    let mut host = make_host(
        ClientCore::default(),
        FakeTransport,
        FakeServices::default(),
    );
    host.state.defer_host_actions = true;
    let mut guest = GuestBytes::new(65536);
    guest.write_bytes(100, b"boom %s\0");
    // External trap dispatch through the adapter sink over
    // the host state, as the deleted legacy leg exposed it.
    let dispatch = |host: &mut ClientHost, trap: &Trap, guest: &mut GuestBytes| {
        let mut effects = Vec::new();
        let mut requests = Vec::new();
        let mut transcript = runtime::observe::Record::default();
        let mut actions = Vec::new();
        let mut sink = CgameDispatch {
            core: &mut host.state.core,
            services: &mut *host.state.services,
            effects: &mut effects,
            requests: &mut requests,
            transcript: &mut transcript,
            frame: FrameArgs::default(),
            screen_facts: host.state.screen_facts,
            pending_screen: Vec::new(),
            pending_trap: None,
            actions: &mut actions,
            defer: host.state.defer_host_actions,
        };
        let step = sink.dispatch(trap, guest);
        (step, actions)
    };
    let (err, _) = dispatch(&mut host, &Trap::new(1, &[100]), &mut guest);
    assert_eq!(
        err.unwrap_err(),
        runtime::Fault::Drop("boom %s".to_string())
    );
    let (err, _) = dispatch(&mut host, &Trap::new(999, &[]), &mut guest);
    assert_eq!(
        err.unwrap_err(),
        runtime::Fault::Drop("Bad cgame system trap: 999".to_string())
    );
    host.state.core.input.catcher = client::KEYCATCH_CONSOLE;
    let (step, actions) = dispatch(
        &mut host,
        &Trap::new(62, &[client::KEYCATCH_CGAME]),
        &mut guest,
    );
    assert_eq!(step.unwrap(), CgameTrapStep::Answer(0));
    assert_eq!(
        host.state.core.input.catcher,
        client::KEYCATCH_CGAME | client::KEYCATCH_CONSOLE
    );
    assert!(services(&mut host).traps.is_empty());
    assert!(actions.iter().any(|a| matches!(
        a,
        HostAction::Effect(client::Effect::Lifecycle {
            call: client::LifecycleCall::SetKeyCatcher { .. }
        })
    )));
}
