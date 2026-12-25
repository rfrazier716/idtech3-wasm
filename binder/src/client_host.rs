//! The client host C ABI (M7.1 flip behind `IDT3_RUST_CLIENT`).
//!
//! `runtime::ClientHost` is authoritative for session, parse, input,
//! cgame dispatch, screen and frame order. Retained C (UI, console,
//! cinematics, AVI, VoIP, renderer, sound, filesystem, collision)
//! stays behind service callbacks in `cl_rust.c`; the shim mirrors
//! the handful of `cls`/`clc`/`cl` fields retained readers use.
//! Raising work returns as requests in the answer; the shim performs
//! it with no Rust frame live and resumes. No longjmp crosses Rust.
//!
//! The cgame guest is the C-loaded QVM (`CL_InitCGame` retained):
//! `ShimGuest::call` enters `VM_Call` through the shim, traps
//! re-enter `idt3_rs_client_cgame_trap`, domain traps answer from
//! Rust state, service traps delegate to the retained C handler.
//! CG_UPDATESCREEN nesting is performed inside the trap entry,
//! exactly as C recursion lays it out.

#![allow(dead_code)]

use alloc::boxed::Box;
use alloc::format;
use alloc::collections::VecDeque;
use alloc::vec::Vec;
use core::ffi::{c_char, c_void};

use runtime::client_host::{
    CgameCall, CgameGuest, CgameTrapSink, CgameTrapStep, FrameArgs, InputService, Request,
    RetainedServices, Resume,
};
use runtime::output::Fault;
use runtime::server_host::{GuestAccess, Trap};
use runtime::transport::{
    Capabilities, Destination, EndpointFacts, EndpointId, Inbound, IpFacts, Locality,
    ResolveError, SendOutcome, Transport,
};
use runtime::{ClientCore, ClientHost, PakFacts, SessionState, Step};

/// Endpoint facts as the shim spells them (netadr_t facts).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CEndpoint {
    pub id: u64,
    pub locality: i32, // 0 unknown 1 local 2 lan 3 remote
    pub ip_kind: i32,  // 0 none 4 v4 6 v6
    pub ip: [u8; 16],
    pub port: i32,
    pub display: [u8; 64],
}

impl CEndpoint {
    fn facts(&self) -> EndpointFacts {
        let end = self.display.iter().position(|b| *b == 0).unwrap_or(64);
        EndpointFacts {
            id: EndpointId(self.id),
            display: self.display[..end].to_vec(),
            locality: match self.locality {
                1 => Locality::Local,
                2 => Locality::Lan,
                3 => Locality::Remote,
                _ => Locality::Unknown,
            },
            ip: match self.ip_kind {
                4 => Some(IpFacts::V4 {
                    address: [self.ip[0], self.ip[1], self.ip[2], self.ip[3]],
                    port: self.port as u16,
                }),
                6 => Some(IpFacts::V6 {
                    address: self.ip,
                    port: self.port as u16,
                    scope: 0,
                }),
                _ => None,
            },
        }
    }
}

/// Mirror facts the shim writes into retained globals after entries.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CMirror {
    pub state: i32, // connstate_t
    pub realtime: i32,
    pub frametime: i32,
    pub real_frametime: i32,
    pub framecount: i32,
    pub connect_packet_count: i32,
    pub server_time: i32,
    pub snap_valid: i32,
    pub snap_server_time: i32,
    pub demo_playing: i32,
    pub ui_started: i32,
    pub key_catcher: i32,
    pub num_local: i32,
    pub num_global: i32,
    pub num_favorite: i32,
    pub snap_message_num: i32,
    pub snap_num_entities: i32,
    pub snap_parse_entities_num: i32,
    pub incoming_seq: i32,
    pub server_cmd_seq: i32,
    pub reliable_seq: i32,
    pub reliable_ack: i32,
    pub snap_flags: i32,
    pub server_name: [u8; 64],
    pub server_message: [u8; 128],
}

impl Default for CMirror {
    fn default() -> Self {
        Self { state:0,realtime:0,frametime:0,real_frametime:0,framecount:0,connect_packet_count:0,server_time:0,snap_valid:0,snap_server_time:0,demo_playing:0,ui_started:0,key_catcher:0,num_local:0,num_global:0,num_favorite:0,snap_message_num:0,snap_num_entities:0,snap_parse_entities_num:0,incoming_seq:0,server_cmd_seq:0,reliable_seq:0,reliable_ack:0,snap_flags:0,server_name:[0;64],server_message:[0;128] }
    }
}

/// One host entry answer: console lines + requests in an arena,
/// valid until the next entry. Request codes mirror cl_rust.h.
#[repr(C)]
pub struct CAnswer {
    pub step: i32, // 0 done 1 request 2 error
    pub request: i32,
    pub value: i32,
    pub text: *const c_char,
    pub arena: *const u8,
    pub lines: *const CLine,
    pub line_count: i32,
    pub mirror: CMirror,
}

impl Default for CAnswer {
    fn default() -> Self {
        Self {
            step: 0,
            request: 0,
            value: 0,
            text: core::ptr::null(),
            arena: core::ptr::null(),
            lines: core::ptr::null(),
            line_count: 0,
            mirror: CMirror::default(),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CLine {
    pub developer: i32,
    pub start: i32,
    pub end: i32,
}

unsafe extern "C" {
    /// Send one datagram to a shim endpoint id. 0 sent, 1 would-block,
    /// 2 unknown, 3 error. Cannot raise: NET_SendPacket drops.
    fn idt3_c_client_send(id: u64, bytes: *const u8, len: i32) -> i32;
    /// Broadcast/multicast/master/authorize destination send.
    fn idt3_c_client_send_dest(kind: i32, port: i32, bytes: *const u8, len: i32) -> i32;
    /// Resolve a name to endpoint facts. 0 ok.
    fn idt3_c_client_resolve(name: *const u8, len: i32, out: *mut CEndpoint) -> i32;
    /// Retained service/screen/lifecycle call by code (cl_rust.h).
    /// Cannot raise under the shim's stated preconditions; raising
    /// work rides requests instead.
    fn idt3_c_client_service(code: i32, a: i32, b: i32, text: *const u8, len: i32) -> i32;
    /// Retained cgame service trap handler (cl_cgame.c switch).
    fn idt3_c_client_cgame_service_trap(args: *const i32, count: i32) -> i32;
    /// VM_Call(cgvm, export, a, b, c); traps re-enter the binder.
    fn idt3_c_client_cgame_call(export: i32, a: i32, b: i32, c: i32) -> i32;
    fn idt3_c_client_cgame_loaded() -> i32;
    fn idt3_c_client_cgame_data(base: *mut *mut u8, mask: *mut u32);
    /// Cvar plain value by name into buf; returns length or -1.
    fn idt3_c_client_cvar(name: *const u8, len: i32, buf: *mut u8, cap: i32) -> i32;
    /// Pak facts text by query (referenced names/checksums/report).
    fn idt3_c_client_pak_text(query: i32, buf: *mut u8, cap: i32) -> i32;
    fn idt3_c_client_now_ms() -> i32;
}

fn cvar(name: &[u8]) -> Vec<u8> {
    let mut buf = [0u8; 512];
    let n = unsafe { idt3_c_client_cvar(name.as_ptr(), name.len() as i32, buf.as_mut_ptr(), 512) };
    if n <= 0 {
        Vec::new()
    } else {
        buf[..(n as usize).min(512)].to_vec()
    }
}
fn cvar_i(name: &[u8], default: i32) -> i32 {
    let v = cvar(name);
    core::str::from_utf8(&v)
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(default)
}
fn cvar_f(name: &[u8], default: f32) -> f32 {
    let v = cvar(name);
    core::str::from_utf8(&v)
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(default)
}

pub struct ShimTransport {
    inbox: VecDeque<Inbound>,
    known: Vec<EndpointFacts>,
}

impl ShimTransport {
    fn remember(&mut self, facts: &EndpointFacts) {
        if let Some(slot) = self.known.iter_mut().find(|f| f.id == facts.id) {
            *slot = facts.clone();
        } else {
            self.known.push(facts.clone());
        }
    }
}

impl Transport for ShimTransport {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            max_datagram: 1400,
            broadcast: true,
            multicast: true,
            discovery: true,
            master_server: true,
            authorize_server: true,
            resolve: true,
        }
    }
    fn endpoint_facts(&self, id: EndpointId) -> Option<EndpointFacts> {
        self.known.iter().find(|f| f.id == id).cloned()
    }
    fn resolve(&mut self, name: &[u8]) -> Result<EndpointFacts, ResolveError> {
        let mut out = CEndpoint {
            id: 0,
            locality: 0,
            ip_kind: 0,
            ip: [0; 16],
            port: 0,
            display: [0; 64],
        };
        let rc = unsafe { idt3_c_client_resolve(name.as_ptr(), name.len() as i32, &mut out) };
        if rc != 0 {
            return Err(ResolveError::NotFound);
        }
        let facts = out.facts();
        self.remember(&facts);
        Ok(facts)
    }
    fn send(&mut self, dst: Destination, bytes: &[u8]) -> SendOutcome {
        if bytes.len() > 1400 && !matches!(dst, Destination::Endpoint(_)) {
            // Sequenced packets fragment in the channel; connectionless
            // oversize is the domain's wording, not a transport drop.
        }
        let rc = match dst {
            Destination::Endpoint(id) => unsafe {
                idt3_c_client_send(id.0, bytes.as_ptr(), bytes.len() as i32)
            },
            Destination::Broadcast { port } => unsafe {
                idt3_c_client_send_dest(0, i32::from(port), bytes.as_ptr(), bytes.len() as i32)
            },
            Destination::Multicast { port } => unsafe {
                idt3_c_client_send_dest(1, i32::from(port), bytes.as_ptr(), bytes.len() as i32)
            },
            Destination::MasterServer => unsafe {
                idt3_c_client_send_dest(2, 0, bytes.as_ptr(), bytes.len() as i32)
            },
            Destination::AuthorizeServer => unsafe {
                idt3_c_client_send_dest(3, 0, bytes.as_ptr(), bytes.len() as i32)
            },
        };
        match rc {
            0 => SendOutcome::Sent,
            1 => SendOutcome::WouldBlock,
            2 => SendOutcome::UnknownEndpoint,
            _ => SendOutcome::Error(runtime::transport::AdapterError { code: 1 }),
        }
    }
    fn recv(&mut self) -> Result<Option<Inbound>, runtime::transport::AdapterError> {
        Ok(self.inbox.pop_front())
    }
}

pub struct ShimServices;

fn service(code: i32, a: i32, b: i32, text: &[u8]) -> i32 {
    unsafe { idt3_c_client_service(code, a, b, text.as_ptr(), text.len() as i32) }
}

// Service codes mirror cl_rust.h IDT3_SVC_*.
impl RetainedServices for ShimServices {
    fn render_frame(&mut self, _args: FrameArgs) -> Step {
        Step::Done
    }
    fn audio_frame(&mut self, _args: FrameArgs) -> Step {
        service(40, 0, 0, b"");
        Step::Done
    }
    fn ui_frame(&mut self, _args: FrameArgs) -> Step {
        Step::Done
    }
    fn console_frame(&mut self, _args: FrameArgs) -> Step {
        service(42, 0, 0, b"");
        Step::Done
    }
    fn cinematic_frame(&mut self, _args: FrameArgs) -> Step {
        service(41, 0, 0, b"");
        Step::Done
    }
    fn voice_frame(&mut self, _args: FrameArgs) -> Step {
        service(43, 0, 0, b"");
        Step::Done
    }
    fn avi_frame(&mut self, _args: FrameArgs) -> Step {
        service(44, 0, 0, b"");
        Step::Done
    }
    fn cgame_trap(&mut self, trap: &Trap, _guest: &mut dyn GuestAccess) -> Result<i32, Fault> {
        let mut args = [0i32; 16];
        args[0] = trap.number;
        for (i, a) in trap.args.iter().take(15).enumerate() {
            args[i + 1] = *a;
        }
        Ok(unsafe { idt3_c_client_cgame_service_trap(args.as_ptr(), 16) })
    }
    fn screen_call(&mut self, call: client::ScreenCall, args: FrameArgs) -> Step {
        use client::ScreenCall as S;
        let (code, a) = match call {
            S::BeginFrame(stereo) => (50, stereo.as_i32()),
            S::UiIsFullscreen => (51, 0),
            S::WideAspectClear => (52, 0),
            S::DrawCinematic => (53, 0),
            S::StopAllSounds => (54, 0),
            S::UiSetActiveMenuMain => (55, 0),
            S::UiRefresh => (56, args.now_ms),
            S::UiDrawConnectScreen { loading } => (57, loading as i32),
            S::CgameDrawActiveFrame(_) => (58, 0), // host guest call performs
            S::DrawDemoRecording => (59, 0),
            S::DrawVoipMeter => (60, 0),
            S::ConsoleDraw => (61, 0),
            S::DrawDebugGraph => (62, 0),
            S::EndFrame => (63, 0),
        };
        service(code, a, args.server_time_ms, b"");
        Step::Done
    }
    fn ui_is_fullscreen(&mut self) -> bool {
        service(51, 0, 0, b"") != 0
    }
    fn lifecycle_call(&mut self, call: &client::LifecycleCall, _args: FrameArgs) -> Step {
        use client::LifecycleCall as L;
        let (code, text): (i32, &[u8]) = match call {
            L::InitConsole => (1, b""),
            L::InitInput => (2, b""),
            L::InitRenderer => (3, b""),
            L::InitUi => (4, b""),
            L::InitSound => (5, b""),
            L::ShutdownCgame => (6, b""),
            L::ShutdownUi => (7, b""),
            L::ShutdownRenderer => (8, b""),
            L::ShutdownSound => (9, b""),
            L::ShutdownInput => (10, b""),
            L::ShutdownConsole => (11, b""),
            L::DisableSounds => (12, b""),
            L::StopAllSounds => (54, b""),
            L::ClearSoundBuffer => (13, b""),
            L::StopCinematic => (14, b""),
            L::RunCinematic => (41, b""),
            L::CloseAvi => (15, b""),
            L::VoiceCleanup => (16, b""),
            L::SetMainMenu => (55, b""),
            L::SetNoMenu => (17, b""),
            L::FlushMemory => (18, b""),
            L::LoadMap { mapname } => (19, mapname),
            L::LocalServerStart { mapname } => (20, mapname),
            L::LocalServerStop { reason } => (21, reason),
            L::RestartRenderer => (22, b""),
            L::RestartSound => (23, b""),
            L::UpdateScreen => (24, b""),
            L::AudioUpdate => (40, b""),
            L::VoiceFrame => (43, b""),
            L::ConsoleRun => (42, b""),
            L::AviFrame => (44, b""),
            L::StartAutoRecordDemo { name } => (78, name),
            L::StopAutoRecordDemo => (79, b""),
        };
        if code != 0 {
            service(code, 0, 0, text);
        }
        Step::Done
    }
}

pub struct ShimInput;
impl InputService for ShimInput {
    fn poll(&mut self, _core: &mut ClientCore) -> Step {
        Step::Done // SDL events arrive as CL_KeyEvent/MouseEvent entries
    }
}

pub struct ShimGuest {
    /// Trap sink slot in BinderClient, set around VM_Call; nested
    /// updatescreen replaces and restores it. Address is stable:
    /// BinderClient is boxed in the console Engine.
    pub sink_slot: *mut Option<*mut (dyn CgameTrapSink + 'static)>,
}
impl CgameGuest for ShimGuest {
    fn call(&mut self, sink: &mut dyn CgameTrapSink, call: CgameCall) -> Result<i32, Fault> {
        let (export, args, _n) = call.export();
        let prev = unsafe { *self.sink_slot };
        unsafe {
            *self.sink_slot = Some(core::mem::transmute::<
                *mut (dyn CgameTrapSink + '_),
                *mut (dyn CgameTrapSink + 'static),
            >(sink as *mut (dyn CgameTrapSink + '_)))
        };
        // Draw goes through retained CL_CGameRendering (harness
        // scene/ledger legs live there, cl_cgame.c:888-922).
        let value = if export == 3 {
            service(83, args[1], args[0], &[])
        } else {
            unsafe { idt3_c_client_cgame_call(export, args[0], args[1], args[2]) }
        };
        unsafe { *self.sink_slot = prev };
        Ok(value)
    }
    fn loaded(&self) -> bool {
        unsafe { idt3_c_client_cgame_loaded() != 0 }
    }
}

struct GuestMem {
    base: *mut u8,
    mask: u32,
}
impl GuestAccess for GuestMem {
    fn size(&self) -> u32 {
        self.mask.wrapping_add(1)
    }
    fn byte(&self, address: u32) -> u8 {
        unsafe { *self.base.add((address & self.mask) as usize) }
    }
    fn set_byte(&mut self, address: u32, value: u8) {
        unsafe { *self.base.add((address & self.mask) as usize) = value }
    }
    fn data_mut(&mut self) -> &mut [u8] {
        unsafe { core::slice::from_raw_parts_mut(self.base, self.size() as usize) }
    }
    fn data(&self) -> &[u8] {
        unsafe { core::slice::from_raw_parts(self.base, self.size() as usize) }
    }
}

type Host = ClientHost<ShimTransport, ShimGuest, ShimServices, ShimInput>;

pub struct BinderClient {
    sink: Option<*mut (dyn CgameTrapSink + 'static)>,
    frame_count: u32,
    cached_paks: Option<PakFacts>,
    host: Host,
    arena: Vec<u8>,
    lines: Vec<CLine>,
    text: Vec<u8>,
    pending_requests: VecDeque<Request>,
    mirrored_cs: Vec<Vec<u8>>,
    mirrored_browser: Vec<u8>,
    answer_depth: u32,
    prev_state: client::SessionState,
}

fn client(e: *mut crate::console::Engine) -> Option<&'static mut BinderClient> {
    let e = unsafe { &mut *e };
    e.client_mut().as_deref_mut()
}

fn pak_facts() -> PakFacts {
    let text = |q: i32| {
        let mut buf = alloc::vec![0u8; 8192];
        let n = unsafe { idt3_c_client_pak_text(q, buf.as_mut_ptr(), 8192) };
        if n <= 0 {
            Vec::new()
        } else {
            buf.truncate((n as usize).min(8192));
            buf
        }
    };
    let names = text(1);
    // FS_ReferencedPakPureChecksums report: "cgame ui @ general...
    // folded" (files.c:3979). Parse it back into the judgment
    // inputs; checksum_feed is recovered from the folded token.
    let report = text(3);
    let tokens: Vec<&[u8]> = report
        .split(|b| *b <= b' ')
        .filter(|t| !t.is_empty())
        .collect();
    let parse_i32 = |t: &[u8]| {
        core::str::from_utf8(t)
            .ok()
            .and_then(|s| s.parse::<i32>().ok())
    };
    let (cgame_sum, ui_sum, general, feed) =
        if tokens.len() >= 4 && tokens[2] == b"@" {
            let general: Vec<i32> = tokens[3..tokens.len() - 1]
                .iter()
                .filter_map(|t| parse_i32(t))
                .collect();
            let folded = parse_i32(tokens[tokens.len() - 1]).unwrap_or(0);
            let mut feed = folded ^ general.len() as i32;
            for sum in &general {
                feed ^= sum;
            }
            (parse_i32(tokens[0]), parse_i32(tokens[1]), general, feed)
        } else {
            (None, None, Vec::new(), 0)
        };
    PakFacts {
        cgame_pure_checksum: cgame_sum,
        ui_pure_checksum: ui_sum,
        general_pure_checksums: general,
        checksum_feed: feed,
        referenced_names: names
            .split(|b| *b == b' ')
            .filter(|s| !s.is_empty())
            .map(|s| s.to_vec())
            .collect(),
        referenced_checksums: text(2),
        base_dir: b"baseq3".to_vec(),
        base_paks: 9,
        mission_dir: Some(b"missionpack".to_vec()),
        mission_paks: 4,
        current_game_dir: cvar(b"fs_game"),
        referenced_pure_report: report,
        ..PakFacts::default()
    }
}

fn refresh_settings(host: &mut Host) {
    host.core.input.catcher = cvar_i(b"keycatcher", 0);
    host.screen_facts.ui_fullscreen = cvar_i(b"ui_fullscreen", 0) != 0;
    host.screen_facts.vid_width = cvar_i(b"vid_width", 640);
    host.screen_facts.vid_height = cvar_i(b"vid_height", 480);
    host.core.glconfig = {
        let mut buf = alloc::vec![0u8; 16384];
        let n = unsafe { idt3_c_client_pak_text(10, buf.as_mut_ptr(), 16384) };
        if n <= 0 {
            Vec::new()
        } else {
            buf.truncate((n as usize).min(16384));
            buf
        }
    };
    let s = &mut host.core.settings;
    s.qport = cvar_i(b"net_qport", 0);
    s.rate = cvar_i(b"rate", 25000);
    s.snaps = cvar_i(b"snaps", 20);
    s.max_packets = cvar_i(b"cl_maxpackets", 30);
    s.packet_dup = cvar_i(b"cl_packetdup", 1);
    s.timeout_ms = cvar_i(b"cl_timeout", 200) * 1000;
    s.allow_download = cvar_i(b"cl_allowDownload", 0);
    s.auto_record_demo = cvar_i(b"cl_autoRecordDemo", 0) != 0;
    s.timedemo = cvar_i(b"timedemo", 0) != 0;
    s.shownet = cvar_i(b"cl_shownet", 0);
    s.time_nudge = cvar_i(b"cl_timeNudge", 0);
    s.timescale = cvar_f(b"timescale", 1.0);
    s.freeze_demo = cvar_i(b"cl_freezeDemo", 0) != 0;
    s.show_time_delta = cvar_i(b"cl_showTimeDelta", 0) != 0;
    s.yaw_speed = cvar_f(b"cl_yawspeed", 140.0);
    s.pitch_speed = cvar_f(b"cl_pitchspeed", 140.0);
    s.angle_speed_key = cvar_f(b"cl_anglespeedkey", 1.5);
    s.run = cvar_i(b"cl_run", 1) != 0;
    s.sensitivity = cvar_f(b"sensitivity", 5.0);
    s.mouse_accel = cvar_f(b"cl_mouseAccel", 0.0);
    s.freelook = cvar_i(b"cl_freelook", 1) != 0;
    s.mouse_pitch = cvar_f(b"m_pitch", 0.022);
    s.mouse_yaw = cvar_f(b"m_yaw", 0.022);
    s.mouse_forward = cvar_f(b"m_forward", 0.25);
    s.mouse_side = cvar_f(b"m_side", 0.25);
    s.mouse_filter = cvar_i(b"m_filter", 0) != 0;
    s.lan_force_packets = cvar_i(b"cl_lanForcePackets", 1) != 0;
    s.userinfo = {
        let mut buf = alloc::vec![0u8; 1024];
        let n = unsafe { idt3_c_client_pak_text(9, buf.as_mut_ptr(), 1024) };
        if n <= 0 {
            Vec::new()
        } else {
            buf.truncate((n as usize).min(1024));
            buf
        }
    };
    s.rcon_password = cvar(b"rconPassword");
    s.auto_record_stamp = cvar(b"cl_autoRecordStamp");
    if s.gamename.is_empty() {
        s.gamename = b"Quake3Arena".to_vec();
    }
    if s.protocol == 0 {
        s.protocol = 71;
        s.legacy_protocol = 68;
    }
}

impl BinderClient {
    fn mirror(&self) -> CMirror {
        let core = &self.host.core;
        let mut m = CMirror {
            state: match core.state {
                SessionState::Disconnected => 1,
                SessionState::Connecting => 3,
                SessionState::Challenging => 4,
                SessionState::Connected => 5,
                SessionState::Loading => 6,
                SessionState::Primed => 7,
                SessionState::Active | SessionState::Demo => 8,
            },
            realtime: core.realtime_ms,
            frametime: core.lifecycle.frametime_ms,
            real_frametime: core.lifecycle.real_frametime_ms,
            framecount: core.lifecycle.frame_count,
            connect_packet_count: core.connect_packet_count,
            server_time: core.server_time_ms,
            snap_valid: core.snap.summary.valid as i32,
            snap_server_time: core.snap.summary.server_time_ms,
            demo_playing: core.demo_playing as i32,
            ui_started: core.lifecycle.ui_started as i32,
            key_catcher: core.input.catcher,
            num_local: core.local_servers.len() as i32,
            num_global: core.num_global_servers,
            num_favorite: core.favorite_servers.len() as i32,
            snap_message_num: core.snap.summary.message_num,
            snap_num_entities: core.snap.entities.len() as i32,
            snap_parse_entities_num: core.snap.parse_entities_num,
            incoming_seq: core.incoming.sequence,
            server_cmd_seq: core.server_command_sequence,
            reliable_seq: core.reliable_sequence,
            reliable_ack: core.reliable_acknowledge,
            snap_flags: core.snap.snap_flags,
            ..CMirror::default()
        };
        let name = &core.settings.server_name;
        m.server_name[..name.len().min(63)].copy_from_slice(&name[..name.len().min(63)]);
        let msg = &core.server_message;
        m.server_message[..msg.len().min(127)].copy_from_slice(&msg[..msg.len().min(127)]);
        m
    }

    fn answer(&mut self, step: runtime::client_host::HostStep, out: *mut CAnswer) {
        // Reentrant answers (CG_INIT traps during LoadLevel) append
        // console lines; only the outermost answer clears, so init
        // prints reach the settle print instead of being discarded.
        if self.answer_depth == 0 {
            self.arena.clear();
            self.lines.clear();
        }
        self.answer_depth += 1;
        self.host.cgame_transcript.clear();
        self.host.lifecycle_transcript.clear();
        for effect in &step.effects.effects {
            match effect {
                client::Effect::Console { line, developer } => {
                    let start = self.arena.len() as i32;
                    self.arena.extend_from_slice(line);
                    self.lines.push(CLine {
                        developer: *developer as i32,
                        start,
                        end: self.arena.len() as i32,
                    });
                }
                client::Effect::Error { reason }
                    if reason.starts_with(b"pure pak facts refused") =>
                {
                    // Superseded by the fresh cp queued at
                    // LoadLevel above (C order InitCGame -> cp).
                }
                client::Effect::Error { reason } => {
                    let start = self.arena.len() as i32;
                    self.arena.extend_from_slice(reason);
                    self.lines.push(CLine {
                        developer: 0,
                        start,
                        end: self.arena.len() as i32,
                    });
                }
                client::Effect::FileCreate { path } => {
                    service(70, 0, 0, path);
                }
                client::Effect::FileAppend { path, bytes } => {
                    service(71, bytes.len() as i32, 0, path);
                    // bytes ride a second service call with text=bytes
                    unsafe {
                        idt3_c_client_service(72, 0, 0, bytes.as_ptr(), bytes.len() as i32)
                    };
                }
                client::Effect::FileRename { from, to } => {
                    service(73, 0, 0, from);
                    service(74, 0, 0, to);
                }
                client::Effect::FileClose { path } => {
                    service(75, 0, 0, path);
                }
                client::Effect::RestartFilesystem {
                    checksum_feed,
                    conditional,
                } => {
                    service(76, *checksum_feed, *conditional as i32, b"");
                }
                client::Effect::LoadLevel {
                    mapname,
                    checksum_feed,
                    client_num,
                } => {
                    // Mirror configstrings into retained cl.gameState
                    // (CL_ParseGamestate packing, cl_parse.c:482-507)
                    // before retained CL_InitCGame reads it.
                    service(82, 0, 0, b"");
                    for (i, value) in self.host.core.configstrings.iter().enumerate() {
                        if !value.is_empty() {
                            service(81, i as i32, 0, value);
                        }
                    }
                    // CG_INIT args read clc.serverMessageSequence /
                    // lastExecutedServerCommand (cl_cgame.c:842).
                    service(
                        85,
                        self.host.core.server_message_sequence,
                        self.host.core.last_executed_server_command,
                        b"",
                    );
                    service(77, *checksum_feed, *client_num, mapname);
                    // Retained CL_InitCGame loaded the guest and ran
                    // CG_INIT through the trap entry; domain state
                    // Loading -> Primed (cl_cgame.c CL_InitCGame).
                    self.host.core.finish_cgame_init();
                    // CL_SendPureChecksums after CL_InitCGame
                    // (cl_main.c:2159): cgame pak is referenced
                    // only now, so report is read fresh here.
                    let mut paks = pak_facts();
                    paks.server_id = self.host.core.server_id;
                    let _ = self.host.core.send_pure_checksums(&paks);
                    // Three writes after cp (cl_main.c:2162-2164);
                    // domain writes in this step were deferred by
                    // runtime perform until here.
                    for _ in 0..3 {
                        let fx = self.host.core.write_packet();
                        for effect in &fx.effects {
                            if let client::Effect::Send { to, bytes } = effect {
                                let _ = self.host.send_destination(*to, bytes);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        for req in step.requests {
            self.pending_requests.push_back(req);
        }
        // Configstring mirror: retained readers (UI, configstring
        // dump) read cl.gameState; cs updates after load must land.
        if self.host.core.configstrings != self.mirrored_cs {
            service(82, 0, 0, b"");
            for (i, value) in self.host.core.configstrings.iter().enumerate() {
                if !value.is_empty() {
                    service(81, i as i32, 0, value);
                }
            }
            self.mirrored_cs = self.host.core.configstrings.clone();
        }
        // Browser entry mirror: retained LAN_GetServerInfo reads
        // cls server arrays (cl_ui.c:265); Rust owns the lists.
        {
            let mut blob = Vec::new();
            for (list, which) in [
                (0, client::BrowserList::Local),
                (1, client::BrowserList::Global),
                (2, client::BrowserList::Favorites),
            ] {
                for (i, e) in self.host.browser_entries(which).iter().enumerate() {
                    blob.extend_from_slice(
                        format!(
                            "{list}:{i}:{:?}:{:?}:{:?}:{}:{}:{}:{}:{}:{}:{}:{}:{}\n",
                            e.hostname, e.mapname, e.game, e.clients, e.max_clients,
                            e.ping_ms, e.game_type, e.net_type, e.min_ping, e.max_ping,
                            alloc::string::String::from_utf8_lossy(&e.endpoint.display), e.human_players
                        )
                        .as_bytes(),
                    );
                }
            }
            if blob != self.mirrored_browser {
                for (list, which) in [
                    (0, client::BrowserList::Local),
                    (1, client::BrowserList::Global),
                    (2, client::BrowserList::Favorites),
                ] {
                    for (i, e) in self.host.browser_entries(which).iter().enumerate() {
                        let text = format!(
                            "\\hostname\\{}\\mapname\\{}\\clients\\{}\\sv_maxclients\\{}\\ping\\{}\\minping\\{}\\maxping\\{}\\game\\{}\\gametype\\{}\\nettype\\{}\\addr\\{}\\punkbuster\\{}\\g_needpass\\{}\\g_humanplayers\\{}",
                            alloc::string::String::from_utf8_lossy(&e.hostname),
                            alloc::string::String::from_utf8_lossy(&e.mapname),
                            e.clients, e.max_clients, e.ping_ms, e.min_ping, e.max_ping,
                            alloc::string::String::from_utf8_lossy(&e.game), e.game_type, e.net_type,
                            alloc::string::String::from_utf8_lossy(&e.endpoint.display),
                            e.punkbuster, e.need_pass, e.human_players
                        );
                        service(86, list, i as i32, text.as_bytes());
                    }
                }
                self.mirrored_browser = blob;
            }
        }
        // Snapshot payload mirror for retained readers (harness
        // state sample / net client state): ps words then entity
        // words, service 84. Rust parse stays authoritative.
        if self.host.core.snap.summary.valid {
            let snap = &self.host.core.snap;
            let mut payload = Vec::with_capacity((117 + snap.entities.len() * 52) * 4);
            for w in snap.player.iter() {
                payload.extend_from_slice(&w.as_u32().to_le_bytes());
            }
            for e in snap.entities.iter() {
                for w in e.iter() {
                    payload.extend_from_slice(&w.as_u32().to_le_bytes());
                }
            }
            service(84, snap.parse_entities_num, snap.entities.len() as i32, &payload);
        }
        // Retained CL_FirstSnapshot leg (cl_cgame.c:1000): RNG
        // reseed, activeAction, Mumble/VoIP init on primed->active.
        let state = self.host.core.state;
        if self.prev_state == client::SessionState::Primed
            && state == client::SessionState::Active
        {
            service(88, self.host.core.snap.snap_flags, 0, &[]);
        }
        self.prev_state = state;
        self.answer_depth -= 1;
        self.fill(out);
    }

    /// Print accumulated console lines now (external traps with
    /// no settle to print them). No-op inside an outer answer:
    /// the outer settle prints appended lines.
    fn flush_lines(&mut self) {
        if self.answer_depth > 0 {
            return;
        }
        for line in &self.lines {
            let text = &self.arena[line.start as usize..line.end as usize];
            service(87, line.developer, 0, text);
        }
        self.arena.clear();
        self.lines.clear();
    }

    fn fill(&mut self, out: *mut CAnswer) {
        let (step, request, text) = match self.pending_requests.front() {
            None => (0, 0, Vec::new()),
            Some(Request::LoadMap { mapname }) => (1, 1, mapname.clone()),
            Some(Request::DropToMenu { reason }) => (1, 2, reason.clone()),
            Some(Request::RestartRenderer) => (1, 3, Vec::new()),
            Some(Request::RestartSound) => (1, 4, Vec::new()),
            Some(Request::RunCommand { command, .. }) => (1, 5, command.clone()),
            Some(Request::LocalServer { start, mapname }) => {
                (1, if *start { 6 } else { 7 }, mapname.clone())
            }
        };
        self.text = text;
        self.text.push(0);
        unsafe {
            *out = CAnswer {
                step,
                request,
                value: 0,
                text: self.text.as_ptr() as *const c_char,
                arena: self.arena.as_ptr(),
                lines: self.lines.as_ptr(),
                line_count: self.lines.len() as i32,
                mirror: self.mirror(),
            };
        }
    }
}

fn no_client(out: *mut CAnswer) {
    unsafe {
        *out = CAnswer {
            step: 0,
            request: 0,
            value: 0,
            text: core::ptr::null(),
            arena: core::ptr::null(),
            lines: core::ptr::null(),
            line_count: 0,
            mirror: CMirror::default(),
        };
    }
}

unsafe fn bytes<'a>(p: *const u8, len: i32) -> &'a [u8] {
    if p.is_null() || len <= 0 {
        &[]
    } else {
        unsafe { core::slice::from_raw_parts(p, len as usize) }
    }
}

/// # Safety
/// Shim-only entry; `out` writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_client_init(e: *mut crate::console::Engine, out: *mut CAnswer) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CLIENT_INIT);
    let core = ClientCore::default();
    let host = ClientHost::new(
        core,
        ShimTransport {
            inbox: VecDeque::new(),
            known: Vec::new(),
        },
        ShimGuest { sink_slot: core::ptr::null_mut() },
        ShimServices,
        ShimInput,
    );
    let mut boxed = Box::new(BinderClient {
        sink: None,
        frame_count: 0,
        cached_paks: None,
        host,
        arena: Vec::new(),
        lines: Vec::new(),
        text: Vec::new(),
        pending_requests: VecDeque::new(),
        mirrored_cs: Vec::new(),
        mirrored_browser: Vec::new(),
        answer_depth: 0,
        prev_state: client::SessionState::Disconnected,
    });
    boxed.host.cgame.sink_slot = &mut boxed.sink;
    let engine = unsafe { &mut *e };
    *engine.client_mut() = Some(boxed);
    let c = client(e).unwrap();
    refresh_settings(&mut c.host);
    let step = c.host.client_init();
    c.answer(step, out);
}

/// # Safety
/// Shim-only entry; `out` writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_client_frame(e: *mut crate::console::Engine, msec: i32, phase: i32, out: *mut CAnswer) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CLIENT_FRAME);
    let Some(c) = client(e) else {
        return no_client(out);
    };
    if phase != 2 {
        c.frame_count += 1;
    }
    if phase != 2 && c.frame_count % 30 == 1 {
        refresh_settings(&mut c.host);
        c.cached_paks = Some(pak_facts());
    }
    let now = unsafe { idt3_c_client_now_ms() };
    let paks = c.cached_paks.clone().unwrap_or_default();
    // phase: 0 full frame, 1 head through set-cgame-time,
    // 2 screen tail (demo feed sits between 1 and 2).
    let result = match phase {
        1 => c.host.frame_head(msec, &paks, &mut |_| client::Effects::default()),
        2 => c.host.frame_tail(),
        _ => c.host.frame(msec, now, &paks),
    };
    match result {
        Ok(step) => c.answer(step, out),
        Err(fault) => {
            let step = c.host.error_drop(format!("{fault:?}").as_bytes());
            c.answer(step, out);
        }
    }
}

/// # Safety
/// Shim-only entry; packet readable for len.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_client_packet(e: *mut crate::console::Engine, 
    from: *const CEndpoint,
    packet: *const u8,
    len: i32,
    out: *mut CAnswer,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CLIENT_PACKET);
    let Some(c) = client(e) else {
        return no_client(out);
    };
    let facts = unsafe { &*from }.facts();
    c.host.transport.remember(&facts);
    let now = c.host.core.realtime_ms;
    let paks = pak_facts();
    let inbound = Inbound {
        from: facts,
        bytes: unsafe { bytes(packet, len) }.to_vec(),
    };
    let step = c.host.packet(inbound, now, &paks);
    c.answer(step, out);
}

/// Command entry: kind mirrors cl_rust.h IDT3_CMD_*; text is the
/// joined arguments. Connect resolves through the transport.
///
/// # Safety
/// Shim-only entry; text readable for len.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_client_command(e: *mut crate::console::Engine, 
    kind: i32,
    text: *const u8,
    len: i32,
    out: *mut CAnswer,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CLIENT_COMMAND);
    let Some(c) = client(e) else {
        return no_client(out);
    };
    refresh_settings(&mut c.host);
    let text = unsafe { bytes(text, len) }.to_vec();
    let now = c.host.core.realtime_ms;
    let paks = pak_facts();
    let step = match kind {
        1 => {
            // connect <server>
            match c.host.transport.resolve(&text) {
                Ok(facts) => {
                    c.host.core.settings.server_name = text.clone();
                    c.host.connect_to(facts, now)
                }
                Err(_) => c.host.error_drop(b"couldn't resolve address"),
            }
        }
        2 => c.host.disconnect(b"disconnect"),
        3 => c.host.reconnect(now, now ^ 0x5eed),
        4 => c.host.local_servers_scan(),
        5 => c.host.global_servers_request(0, b"", &[]),
        6 => c.host.rcon(&text),
        7 => c.host.start_record(Some(&text), &paks),
        8 => c.host.stop_record(),
        9 => {
            // demo <name>: retained CL_WalkDemoExt opened the file
            // and CL_ReadDemoMessage fed the gamestate record
            // through resume kind 9 before this command entry.
            if c.host.core.configstrings.iter().any(|v| !v.is_empty()) {
                c.host.core.demo_playing = true;
                c.host.core.demo_name = text.clone();
                runtime::client_host::HostStep::default()
            } else {
                runtime::client_host::HostStep::from(
                    c.host.core.start_demo_playback(&text, true, 71),
                )
            }
        }
        10 => c.host.drop_to_menu(true),
        11 => {
            // CL_MapLoading resolves localhost into serverAddress
            // (cl_main.c:1320) before CL_CheckForResend.
            if let Ok(facts) = c.host.transport.resolve(b"localhost") {
                c.host.core.server = Some(facts.id);
                c.host.core.server_facts = Some(facts);
                c.host.core.settings.server_name = b"localhost".to_vec();
            }
            c.host.map_loading(&text, now)
        }
        12 => c.host.vid_restart(false, &paks),
        13 => c.host.snd_restart(false, &paks),
        14 => {
            // +forward/-attack console commands: text is the
            // command name, key number absent (typed/scripted).
            let effects = c.host.core.input_command(&text, None, 0);
            runtime::client_host::HostStep::from(effects)
        }
        15 => {
            // CL_AddReliableCommand / forwarded console command
            // (cl_main.c:583,1508): queue on the Rust reliable ring.
            let effects = c.host.core.add_reliable_command(&text, false);
            runtime::client_host::HostStep::from(effects)
        }
        _ => runtime::client_host::HostStep::default(),
    };
    c.answer(step, out);
}

/// # Safety
/// Shim-only entry.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_client_input_event(e: *mut crate::console::Engine, 
    kind: i32,
    a: i32,
    b: i32,
    time_ms: i32,
    out: *mut CAnswer,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CLIENT_INPUT_EVENT);
    let Some(c) = client(e) else {
        return no_client(out);
    };
    let step = match kind {
        1 => c.host.key_event(a, b != 0, time_ms as u32),
        2 => {
            c.host.mouse_event(a, b);
            runtime::client_host::HostStep::default()
        }
        3 => c.host.joystick_event(a, b),
        _ => runtime::client_host::HostStep::default(),
    };
    c.answer(step, out);
}

/// Resume after shim performed a request; also demo feed (kind 9,
/// text=file bytes chunk, value=eof) and cgame init (kind 10).
///
/// # Safety
/// Shim-only entry; text readable for len.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_client_request_resume(e: *mut crate::console::Engine, 
    kind: i32,
    value: i32,
    text: *const u8,
    len: i32,
    out: *mut CAnswer,
) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CLIENT_REQUEST_RESUME);
    let Some(c) = client(e) else {
        return no_client(out);
    };
    let now = c.host.core.realtime_ms;
    let paks = pak_facts();
    let step = match kind {
        9 => c
            .host
            .feed_demo(unsafe { bytes(text, len) }, value != 0, now, &paks),
        10 => match c.host.init_cgame(None) {
            Ok(step) => step,
            Err(fault) => c.host.error_drop(format!("{fault:?}").as_bytes()),
        },
        11 => match c.host.shutdown_cgame() {
            Ok(step) => step,
            Err(_) => runtime::client_host::HostStep::default(),
        },
        12 => c.host.client_shutdown(unsafe { bytes(text, len) }, value != 0),
        _ => {
            c.pending_requests.pop_front();
            c.host.resume(Resume::Done)
        }
    };
    c.answer(step, out);
}

/// Browser entry read for retained UI: fills display/ping/etc.
/// Returns 0 when index out of range.
///
/// # Safety
/// Cgame trap re-entry from VM_Call. Domain traps answer from Rust
/// state; service traps delegate to retained C. Updatescreen
/// nesting performs the nested draw before returning.
///
/// # Safety
/// Shim-only entry; args readable for count.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_client_cgame_trap(e: *mut crate::console::Engine, args: *const i32, count: i32) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CLIENT_CGAME_TRAP);
    let argv: Vec<i32> = unsafe { core::slice::from_raw_parts(args, count.max(0) as usize) }
        .to_vec();
    if argv.is_empty() {
        return 0;
    }
    let trap = Trap::new(argv[0], &argv[1..]);
    let mut base: *mut u8 = core::ptr::null_mut();
    let mut mask: u32 = 0;
    unsafe { idt3_c_client_cgame_data(&mut base, &mut mask) };
    let mut guest = GuestMem { base, mask };
    let Some(sink) = client(e).and_then(|c| c.sink) else {
        // Trap outside a host guest call: retained CL_InitCGame
        // runs CG_INIT through VM_Call. Domain traps still answer
        // from Rust state; service traps delegate inside dispatch.
        let Some(c) = client(e) else { return 0 };
        let step = match c.host.dispatch_external_trap(&trap, &mut guest) {
            Ok((step, effects, requests)) => {
                let mut out = CAnswer::default();
                c.answer(
                    runtime::client_host::HostStep {
                        effects: client::Effects {
                            effects,
                            step: Some(client::Step::Done),
                        },
                        requests,
                    },
                    &mut out,
                );
                c.flush_lines();
                step
            }
            Err(_) => return 0,
        };
        return match step {
            CgameTrapStep::Answer(value) => value,
            CgameTrapStep::Nested(call) => {
                let (export, a, _n) = call.export();
                // Nested draw through retained rendering too
                // (harness scene/ledger legs, cl_cgame.c:888-922).
                let value = if export == 3 {
                    service(83, a[1], a[0], &[])
                } else {
                    unsafe { idt3_c_client_cgame_call(export, a[0], a[1], a[2]) }
                };
                let Some(c) = client(e) else { return 0 };
                match c.host.nested_external_trap(call, Ok(value), &mut guest) {
                    Ok((CgameTrapStep::Answer(v), effects, requests)) => {
                        let mut out = CAnswer::default();
                        c.answer(
                            runtime::client_host::HostStep {
                                effects: client::Effects {
                                    effects,
                                    step: Some(client::Step::Done),
                                },
                                requests,
                            },
                            &mut out,
                        );
                        c.flush_lines();
                        v
                    }
                    _ => 0,
                }
            }
        };
    };
    let sink = unsafe { &mut *sink };
    match sink.dispatch(&trap, &mut guest) {
        Ok(CgameTrapStep::Answer(value)) => value,
        Ok(CgameTrapStep::Nested(call)) => {
            let (export, a, _n) = call.export();
            let value = if export == 3 {
                service(83, a[1], a[0], &[])
            } else {
                unsafe { idt3_c_client_cgame_call(export, a[0], a[1], a[2]) }
            };
            match sink.nested_done(call, Ok(value), &mut guest) {
                Ok(CgameTrapStep::Answer(v)) => v,
                _ => 0,
            }
        }
        Err(_) => 0,
    }
}

pub fn _unused(_: *mut c_void) {}
