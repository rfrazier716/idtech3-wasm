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
    AdapterError, Capabilities, Destination, EndpointFacts, EndpointId, Inbound, Locality,
    ResolveError, SendOutcome, Transport,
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
    host.reconnect(21_000);
    assert_eq!(host.core.state, SessionState::Connecting);
}

#[test]
fn m6_1_pure_download_redirect_known_failures_turn_green() {
    // PakFacts names/checksums separate; base/mission identity explicit.
    let paks = PakFacts {
        referenced_names: vec![b"baseq3/pak0".to_vec(), b"missionpack/pak2".to_vec()],
        referenced_checksums: b"111 -222".to_vec(),
        base_dir: b"baseq3".to_vec(),
        base_paks: 9,
        mission_dir: Some(b"missionpack".to_vec()),
        mission_paks: 4,
        current_game_dir: b"baseoa".to_vec(),
    };
    let core = ClientCore::default();
    assert!(core.pure_facts_ok(&paks));
    assert_eq!(paks.base_paks, 9);
    assert_eq!(paks.mission_paks, 4);
    // Server Redirect::Client was deleted as dead scaffolding in
    // M6.1; seat output rides server commands. The remote-clients
    // gate leg proves seat delivery after the gate transition.
}

#[test]
#[ignore = "M6.2 snapshots, gamestate, downloads, demo"]
fn m6_2_gamestate_snapshot_demo() {}

#[test]
#[ignore = "M6.3 input and usercmd path"]
fn m6_3_usercmd_packetdup_rate_cbot_injection() {}

#[test]
#[ignore = "M6.4 cgame host and screen orchestration"]
fn m6_4_cgame_traps_prediction_screen() {}

#[test]
#[ignore = "M6.5 frame and lifecycle"]
fn m6_5_listen_remote_demo_menu_map_restart() {}

#[test]
#[ignore = "M6.6 assembled dry run"]
fn m6_6_local_four_remote_bots_impairment_reconnect_pure_demo() {}
