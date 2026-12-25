//! `ClientHost`: composition root for the Rust client beside the
//! product (M5.4 scaffold).
//!
//! Owns cgame VM lifecycle/trap routing, frame order with
//! `ServerHost`, transport intake, and retained-service calls. Raising
//! C operations return as [`Request`] values and resume after the shim
//! performs them with no Rust frame live. Direct services must be
//! unable to raise under a stated precondition; that justification is
//! copied into `binder/seams.toml` when a symbol lands.
//!
//! Browser transport follows the existing Generals web shape without
//! portal coupling: one negotiated DataChannel per peer opened
//! unordered/no-retransmit, drop-on-not-open, opaque endpoint identity
//! assigned outside the engine, pluggable signaling outside the
//! contract, loopback peer behind the same interface.

use alloc::vec::Vec;
use client::{
    BrowserEntry, BrowserList, ClientCore, Effects, PakFacts, RedirectTarget, Step, UserCmd,
};
use netcode::transport::{EndpointId, Inbound, SendOutcome, Transport};

/// Operations that may raise or re-enter at the top level. The shim
/// performs them; Rust resumes with the result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Load/restart the map and cgame guest. Owner: M6.5 frame/lifecycle.
    LoadMap { mapname: Vec<u8> },
    /// Drop to menu / disconnect with console wording. Owner: M6.5.
    DropToMenu { reason: Vec<u8> },
    /// Renderer restart. Retained renderer shim: Phase 9.
    RestartRenderer,
    /// Sound restart. Retained sound glue: Phase 9.
    RestartSound,
    /// Run a console command under a redirect, capturing output to
    /// the named target. Console: 8.1; client-seat routing: M6.1.
    RunCommand {
        command: Vec<u8>,
        redirect: RedirectTarget,
        capture: bool,
    },
    /// Start/stop a local server. Frame order: M6.5.
    LocalServer { start: bool, mapname: Vec<u8> },
}

/// Result the shim returns when it performs a [`Request`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resume {
    Done,
    Failed {
        reason: Vec<u8>,
    },
    Captured {
        target: RedirectTarget,
        bytes: Vec<u8>,
    },
}

/// One host step: ordered domain effects, raising requests in order,
/// and the outcome. Nothing reaches the product through a side
/// channel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostStep {
    pub effects: Effects,
    pub requests: Vec<Request>,
}

impl From<Effects> for HostStep {
    fn from(effects: Effects) -> Self {
        Self {
            effects,
            requests: Vec::new(),
        }
    }
}

/// Arguments retained services and the cgame guest read. Guest memory
/// stays guest-owned; these are offsets/times, not mirrored structs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameArgs {
    pub now_ms: i32,
    pub server_time_ms: i32,
    pub snapshot_num: i32,
    pub usercmd_time_ms: i32,
}

/// Cgame guest surface. Trap dispatch bodies land in M6.4; prediction
/// movement stays in the guest.
pub trait CgameGuest {
    fn init(&mut self, server_time_ms: i32) -> Step;
    fn shutdown(&mut self) -> Step;
    fn draw_active_frame(&mut self, args: FrameArgs) -> Step;
    fn trap(&mut self, trap: i32, args: &[i32]) -> i32;
}

/// Retained services with later owners. Every call site names its
/// owner; nothing is silently dropped at deletion.
pub trait RetainedServices {
    /// Renderer scene/screen calls. Owner: Phase 9 renderer shim.
    fn render_frame(&mut self, args: FrameArgs) -> Step;
    /// Audio playback/positioning. Owner: Phase 9 sound glue.
    fn audio_frame(&mut self, args: FrameArgs) -> Step;
    /// UI host/menu. Owner: 8.1.
    fn ui_frame(&mut self, args: FrameArgs) -> Step;
    /// Console draw/input editing. Owner: 8.1.
    fn console_frame(&mut self, args: FrameArgs) -> Step;
    /// Cinematics. Owner: 8.1.
    fn cinematic_frame(&mut self, args: FrameArgs) -> Step;
    /// VoIP/Mumble voice. Owner: 8.3.
    fn voice_frame(&mut self, args: FrameArgs) -> Step;
    /// AVI capture. Owner: 8.4.
    fn avi_frame(&mut self, args: FrameArgs) -> Step;
}

/// Input service intake. SDL/platform input remains Phase 9; gameplay
/// key/button meaning is M6.3.
pub trait InputService {
    fn poll(&mut self, core: &mut ClientCore) -> Step;
}

/// Expected flip crossings, named before bodies fill. Each lands with
/// a `binder/seams.toml` entry in the same commit, pointer lifetimes,
/// cannot-raise justification for Rust-to-C, and a later owner. A new
/// crossing with no later owner is a scope defect.
pub const EXPECTED_FLIP_CROSSINGS: &[(&str, &str)] = &[
    ("idt3_rs_client_init", "Phase 9 binder deletion"),
    ("idt3_rs_client_frame", "Phase 9 binder deletion"),
    ("idt3_rs_client_packet", "Phase 9 binder deletion"),
    ("idt3_rs_client_connect", "Phase 9 binder deletion"),
    ("idt3_rs_client_disconnect", "Phase 9 binder deletion"),
    (
        "idt3_rs_client_browser",
        "8.1 UI host reads through ClientHost",
    ),
    ("idt3_rs_client_request_resume", "Phase 9 binder deletion"),
    ("idt3_rs_client_cgame_trap", "Phase 9 binder deletion"),
    ("idt3_rs_client_input_event", "Phase 9 platform input"),
    (
        "idt3_rs_client_retained_service",
        "8.1/8.3/8.4/Phase 9 by service",
    ),
];

/// Client host beside the product. No product wiring in M5.4.
pub struct ClientHost<T, G, S, I> {
    pub core: ClientCore,
    pub transport: T,
    pub cgame: G,
    pub services: S,
    pub input: I,
    pub requests: Vec<Request>,
}

impl<T, G, S, I> ClientHost<T, G, S, I>
where
    T: Transport,
    G: CgameGuest,
    S: RetainedServices,
    I: InputService,
{
    pub fn new(core: ClientCore, transport: T, cgame: G, services: S, input: I) -> Self {
        Self {
            core,
            transport,
            cgame,
            services,
            input,
            requests: Vec::new(),
        }
    }

    /// M6.1 connection/session over transport intake.
    pub fn connect(&mut self, server: EndpointId, now_ms: i32) -> HostStep {
        self.core.connect(server, now_ms).into()
    }

    /// M6.1/M6.2 packet intake: connectionless, gamestate, snapshots,
    /// server commands, downloads.
    pub fn packet(&mut self, _inbound: Inbound, _now_ms: i32, _paks: &PakFacts) -> HostStep {
        Effects::unimplemented("M6.1/M6.2 packet intake").into()
    }

    /// Resume after the shim performs a raising request.
    pub fn resume(&mut self, _resume: Resume) -> HostStep {
        Effects::unimplemented("M6.5 frame and lifecycle").into()
    }

    /// M6.3 usercmd generation and packet writing, including cbot
    /// injection through the client core.
    pub fn usercmd(&mut self, now_ms: i32) -> Result<UserCmd, Step> {
        self.core.make_usercmd(now_ms)
    }

    pub fn inject_usercmd(&mut self, cmd: UserCmd) -> Step {
        self.core.inject_usercmd(cmd)
    }

    /// M6.4/M6.5 frame order: transport intake, cgame frame, screen
    /// orchestration, retained services, local-server interaction.
    pub fn frame(&mut self, _args: FrameArgs) -> HostStep {
        Effects::unimplemented("M6.5 frame and lifecycle").into()
    }

    /// Send one datagram through the transport contract. Send failure
    /// and backpressure stay explicit outcomes.
    pub fn send_datagram(&mut self, dst: EndpointId, bytes: &[u8]) -> SendOutcome {
        self.transport
            .send(netcode::transport::Destination::Endpoint(dst), bytes)
    }

    /// Retained UI server-browser read surface (8.1).
    pub fn browser_entries(&self, list: BrowserList) -> Vec<&BrowserEntry> {
        self.core.browser_entries(list)
    }
}
