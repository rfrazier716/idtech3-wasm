//! The client host C ABI. The Rust client is the only product
//! client since the M7.3 deletion; there is no C-client fallback.
//!
//! `runtime::ClientHost` is authoritative for session, parse, input,
//! cgame dispatch, screen and frame order. Retained C (UI, console,
//! cinematics, AVI, VoIP, renderer, sound, filesystem, collision)
//! stays behind service callbacks in `cl_rust.c`; the shim mirrors
//! the handful of `cls`/`clc`/`cl` fields retained readers use.
//! M7.1b: ordered host actions return in the answer; shim settle
//! performs them with no Rust frame live and resumes two-phase legs.
//! Synchronous retained calls run under C Com_CaptureError, so a
//! retained Com_Error longjmps only through retained C to the C
//! wrapper and returns code/message to Rust. Pending errors raise
//! in settle/vm_rust.c after Rust returns, before guest resume.
//!
//! The cgame guest is the C-loaded QVM (`CL_InitCGame` retained).
//! Product guest calls (init, draw, shutdown, console, key/mouse)
//! are retained settle/shim calls with no Rust host frame live;
//! traps enter `idt3_rs_client_cgame_trap` as external dispatch,
//! domain traps answer from Rust state, service traps delegate to
//! the retained C handler under error capture, and ordered trap
//! actions settle in the shim before the trap value returns.
//! Deferred CG_UPDATESCREEN queues screen/draw actions; it does
//! not nest a guest call inside the trap entry.

#![allow(dead_code)]

use alloc::boxed::Box;
use alloc::format;
use alloc::collections::VecDeque;
use alloc::vec;
use alloc::vec::Vec;
use core::ffi::{c_char, c_void};

use runtime::client_host::{
    CgameCall, CgameGuest, CgameSink, CgameTrapSink, CgameTrapStep, FrameArgs, HostAction, InputService,
    Request, RetainedServices, Resume, UiCall, UiFileLoader,
};
use runtime::cinematics::{CinRequest, CinStatus};
use runtime::console_ui::{ConsoleConfig, ConsoleEffect, ConsoleFacts};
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
    pub scope: i32,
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
                    scope: self.scope as u32,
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
    pub server_id: i32,
    pub server_name: [u8; 64],
    pub server_message: [u8; 128],
    pub view_angles: [f32; 3],
    pub parse_entities_num: i32,
}

impl Default for CMirror {
    fn default() -> Self {
        Self { state:0,realtime:0,frametime:0,real_frametime:0,framecount:0,connect_packet_count:0,server_time:0,snap_valid:0,snap_server_time:0,demo_playing:0,ui_started:0,key_catcher:0,num_local:0,num_global:0,num_favorite:0,snap_message_num:0,snap_num_entities:0,snap_parse_entities_num:0,incoming_seq:0,server_cmd_seq:0,reliable_seq:0,reliable_ack:0,snap_flags:0,server_id:0,server_name:[0;64],server_message:[0;128],view_angles:[0.0;3],parse_entities_num:0 }
    }
}

/// One host entry answer: console lines + requests in an arena,
/// valid until the next entry. Request codes mirror cl_rust.h.
#[repr(C)]
pub struct CAnswer {
    pub step: i32, // 0 done 1 legacy request 2 error
    pub request: i32,
    pub value: i32,
    pub text: *const c_char,
    pub arena: *const u8,
    pub lines: *const CLine,
    pub line_count: i32,
    pub actions: *const CAction,
    pub action_count: i32,
    pub mirror: CMirror,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CAction { pub kind:i32, pub a:i32, pub b:i32, pub c:i32, pub start:i32, pub end:i32 }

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
            actions: core::ptr::null(),
            action_count: 0,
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
    fn idt3_c_client_send(id: u64, bytes: *const u8, len: i32, err_code: *mut i32, err_msg: *mut u8, err_cap: i32) -> i32;
    /// Broadcast/multicast/master/authorize destination send.
    fn idt3_c_client_send_dest(kind: i32, port: i32, bytes: *const u8, len: i32, err_code: *mut i32, err_msg: *mut u8, err_cap: i32) -> i32;
    /// Resolve a name to endpoint facts. 0 ok.
    fn idt3_c_client_resolve(name: *const u8, len: i32, out: *mut CEndpoint, err_code: *mut i32, err_msg: *mut u8, err_cap: i32) -> i32;
    /// Retained service/screen/lifecycle call by code (cl_rust.h).
    /// Cannot raise under the shim's stated preconditions; raising
    /// work rides requests instead.
    fn idt3_c_client_service(code: i32, a: i32, b: i32, text: *const u8, len: i32, err_code: *mut i32, err_msg: *mut u8, err_cap: i32) -> i32;
    /// Retained cgame service trap handler (cl_cgame.c switch).
    fn idt3_c_client_cgame_service_trap(args: *const i32, count: i32, err_code: *mut i32, err_msg: *mut u8, err_cap: i32) -> i32;
    /// VM_Call(cgvm, export, a, b, c); traps re-enter the binder.
    fn idt3_c_client_cgame_data(base: *mut *mut u8, mask: *mut u32);
    /// Cvar plain value by name into buf; returns length or -1.
    fn idt3_c_client_cvar(name: *const u8, len: i32, buf: *mut u8, cap: i32, err_code: *mut i32, err_msg: *mut u8, err_cap: i32) -> i32;
    /// Pak facts text by query (referenced names/checksums/report).
    fn idt3_c_client_pak_text(query: i32, buf: *mut u8, cap: i32, err_code: *mut i32, err_msg: *mut u8, err_cap: i32) -> i32;
    fn idt3_c_client_now_ms() -> i32;
    /// Retained UI service trap handler with explicit guest
    /// base/mask (Rust-owned guest; no C uivm dereference).
    fn idt3_c_client_ui_service_trap(args: *const i32, count: i32, base: *mut u8, mask: u32, err_code: *mut i32, err_msg: *mut u8, err_cap: i32) -> i32;
    /// servercache.dat bytes through the storage leg: kind 0
    /// read (size query when buf null), 1 write home state.
    fn idt3_c_client_cache_file(kind: i32, buf: *mut u8, cap: i32, err_code: *mut i32, err_msg: *mut u8, err_cap: i32) -> i32;
    /// Transcript recorder hook: kind 0 load, 1 before call,
    /// 2 after call, 3 before trap, 4 after trap, 5 free.
    fn idt3_c_client_ui_transcript(kind: i32, call: i32, args: *const i32, count: i32, value: i32, base: *mut u8, mask: u32);
    /// VFS file bytes: size query when buf null, else read.
    fn idt3_c_client_read_file(name: *const u8, len: i32, buf: *mut u8, cap: i32, err_code: *mut i32, err_msg: *mut u8, err_cap: i32) -> i32;
    /// Cinematic settlement: 1 draw 2 upload 3 audio 4 alter.
    fn idt3_c_client_cin_settle(kind: i32, a: i32, b: i32, c: i32, d: i32, bytes: *const u8, len: i32, err_code: *mut i32, err_msg: *mut u8, err_cap: i32) -> i32;
    /// E4.5 microphone capture read: fills i16 mono samples,
    /// returns count. SDL capture stays C beside the leg.
    fn idt3_c_client_capture(buf: *mut i16, cap: i32) -> i32;
}

fn read_file(name: &str) -> Option<Vec<u8>> {
    let mut err = ErrBuf::new();
    let n = unsafe { idt3_c_client_read_file(name.as_ptr(), name.len() as i32, core::ptr::null_mut(), 0, &mut err.code, err.msg.as_mut_ptr(), 512) };
    err.check();
    if n <= 0 { return None; }
    let mut buf = alloc::vec![0u8; n as usize];
    let mut err = ErrBuf::new();
    let got = unsafe { idt3_c_client_read_file(name.as_ptr(), name.len() as i32, buf.as_mut_ptr(), n, &mut err.code, err.msg.as_mut_ptr(), 512) };
    err.check();
    if got != n { return None; }
    Some(buf)
}
struct FileLoader;
impl UiFileLoader for FileLoader {
    fn load(&mut self, name: &str) -> Option<Vec<u8>> { read_file(name) }
}
fn cin_settle(kind: i32, a: i32, b: i32, c: i32, d: i32, bytes: &[u8]) -> i32 {
    let mut err = ErrBuf::new();
    let v = unsafe { idt3_c_client_cin_settle(kind, a, b, c, d, bytes.as_ptr(), bytes.len() as i32, &mut err.code, err.msg.as_mut_ptr(), 512) };
    err.check(); v
}

/// Pending error lives in C (common.c Com_SetPendingError, first
/// wins), raised by shim settle / vm_rust.c after Rust returns.
/// Service code 99 is the set-pending leg; it cannot raise.
fn set_pending(code:i32,msg:&[u8]){
    let mut err=ErrBuf::new();
    unsafe{ idt3_c_client_service(99,code,0,msg.as_ptr(),msg.len() as i32,&mut err.code,err.msg.as_mut_ptr(),512); }
}
struct ErrBuf{ code:i32, msg:[u8;512] }
impl ErrBuf{ fn new()->Self{Self{code:0,msg:[0;512]}} fn check(&self)->bool{ if self.code!=0{ let end=self.msg.iter().position(|b|*b==0).unwrap_or(512); set_pending(self.code,&self.msg[..end]); true } else {false} } }
fn cvar(name: &[u8]) -> Vec<u8> {
    let mut buf = [0u8; 512];
    let mut err=ErrBuf::new(); let n = unsafe { idt3_c_client_cvar(name.as_ptr(), name.len() as i32, buf.as_mut_ptr(), 512, &mut err.code, err.msg.as_mut_ptr(), 512) }; err.check();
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
    resolve_overrides: Vec<(Vec<u8>, i32, i32)>, // name, family, default port
    deferred_sends: Vec<HostAction>,
    defer_sends: bool,
}

impl ShimTransport {
    fn resolve_family(&mut self, name:&[u8], family:i32, default_port:i32)->Result<EndpointFacts,ResolveError>{
        let mut encoded=Vec::new(); encoded.extend_from_slice(format!("{family}:{default_port}:").as_bytes()); encoded.extend_from_slice(name);
        let mut out=CEndpoint{id:0,locality:0,ip_kind:0,ip:[0;16],port:0,scope:0,display:[0;64]};
        let mut err=ErrBuf::new();
        let rc=unsafe{idt3_c_client_resolve(encoded.as_ptr(),encoded.len() as i32,&mut out,&mut err.code,err.msg.as_mut_ptr(),512)};
        err.check(); if rc!=0{return Err(ResolveError::NotFound);} let facts=out.facts(); self.remember(&facts); Ok(facts)
    }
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
        let (family,port)=self.resolve_overrides.iter().find(|(n,_,_)|n==name).map(|(_,f,p)|(*f,*p)).unwrap_or((0,27960));
        self.resolve_family(name,family,port)
    }
    fn send(&mut self, dst: Destination, bytes: &[u8]) -> SendOutcome {
        if self.defer_sends {
            // Synchronous domain sends (cp/writes after LoadLevel,
            // trap reliable commands) become ordered actions; settle
            // sends with no Rust frame live.
            self.deferred_sends.push(HostAction::Effect(client::Effect::Send{to:dst,bytes:bytes.to_vec()}));
            return SendOutcome::Sent;
        }
        let mut err=ErrBuf::new();
        let rc = match dst {
            Destination::Endpoint(id) => unsafe { idt3_c_client_send(id.0, bytes.as_ptr(), bytes.len() as i32,&mut err.code,err.msg.as_mut_ptr(),512) },
            Destination::Broadcast { port } => unsafe { idt3_c_client_send_dest(0, i32::from(port), bytes.as_ptr(), bytes.len() as i32,&mut err.code,err.msg.as_mut_ptr(),512) },
            Destination::Multicast { port } => unsafe { idt3_c_client_send_dest(1, i32::from(port), bytes.as_ptr(), bytes.len() as i32,&mut err.code,err.msg.as_mut_ptr(),512) },
            Destination::MasterServer => unsafe { idt3_c_client_send_dest(2, 0, bytes.as_ptr(), bytes.len() as i32,&mut err.code,err.msg.as_mut_ptr(),512) },
            Destination::AuthorizeServer => unsafe { idt3_c_client_send_dest(3, 0, bytes.as_ptr(), bytes.len() as i32,&mut err.code,err.msg.as_mut_ptr(),512) },
        };
        err.check();
        match rc { 0=>SendOutcome::Sent,1=>SendOutcome::WouldBlock,2=>SendOutcome::UnknownEndpoint,_=>SendOutcome::Error(runtime::transport::AdapterError{code:1}) }
    }
    fn recv(&mut self) -> Result<Option<Inbound>, runtime::transport::AdapterError> {
        Ok(self.inbox.pop_front())
    }
}

pub struct ShimServices {
    /// Owning BinderClient, for cache seed/save legs that
    /// need host browser state during a UI trap. Set at
    /// client init; null before.
    client: *mut BinderClient,
}

fn service(code: i32, a: i32, b: i32, text: &[u8]) -> i32 {
    let mut err=ErrBuf::new();
    let v=unsafe { idt3_c_client_service(code, a, b, text.as_ptr(), text.len() as i32,&mut err.code,err.msg.as_mut_ptr(),512) };
    err.check(); v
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
        // E4.5: capture encode and Mumble values in Rust;
        // service 43 settles capture device and mumble
        // publish legs in the shim.
        if !self.client.is_null() {
            let c = unsafe { &mut *self.client };
            c.voice_frame();
        }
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
        let mut err=ErrBuf::new();
        let v=unsafe { idt3_c_client_cgame_service_trap(args.as_ptr(), 16,&mut err.code,err.msg.as_mut_ptr(),512) };
        if err.code!=0 { let end=err.msg.iter().position(|b|*b==0).unwrap_or(512); set_pending(err.code,&err.msg[..end]); return Err(Fault::Drop(alloc::string::String::from_utf8_lossy(&err.msg[..end]).into_owned())); }
        Ok(v)
    }
    fn ui_trap(&mut self, trap: &Trap, guest: &mut dyn GuestAccess) -> Result<i32, Fault> {
        if trap.number == 71 || trap.number == 72 {
            // LAN cache seed/save internalized: Rust parses
            // and serializes servercache.dat values; the shim
            // only moves bytes through the storage leg.
            if !self.client.is_null() {
                let c = unsafe { &mut *self.client };
                if trap.number == 71 {
                    seed_browser_cache(c);
                } else {
                    save_browser_cache(c);
                }
            }
            return Ok(0);
        }
        let mut args = [0i32; 16];
        args[0] = trap.number;
        for (i, a) in trap.args.iter().take(15).enumerate() { args[i + 1] = *a; }
        let data = guest.data_mut();
        let (base, mask) = (data.as_mut_ptr(), (data.len() as u32).wrapping_sub(1));
        let mut err = ErrBuf::new();
        let v = unsafe { idt3_c_client_ui_service_trap(args.as_ptr(), 16, base, mask, &mut err.code, err.msg.as_mut_ptr(), 512) };
        if err.code != 0 {
            let end = err.msg.iter().position(|b| *b == 0).unwrap_or(512);
            set_pending(err.code, &err.msg[..end]);
            return Err(Fault::Drop(alloc::string::String::from_utf8_lossy(&err.msg[..end]).into_owned()));
        }
        Ok(v)
    }
    fn ui_call_hook(&mut self, after: bool, call: UiCall, guest: &dyn GuestAccess, value: i32) {
        let (export, args, count) = call.export();
        let data = guest.data();
        unsafe {
            idt3_c_client_ui_transcript(
                if after { 2 } else { 1 },
                export,
                args.as_ptr(),
                count as i32,
                value,
                data.as_ptr() as *mut u8,
                (data.len() as u32).wrapping_sub(1),
            )
        };
    }
    fn ui_trap_hook(&mut self, after: bool, trap: &Trap, guest: &dyn GuestAccess, value: i32) {
        let mut args = [0i32; 16];
        args[0] = trap.number;
        args[1..].copy_from_slice(&trap.args);
        let data = guest.data();
        unsafe {
            idt3_c_client_ui_transcript(
                if after { 4 } else { 3 },
                trap.number,
                args.as_ptr(),
                16,
                value,
                data.as_ptr() as *mut u8,
                (data.len() as u32).wrapping_sub(1),
            )
        };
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
        // E4.5: capture encode and Mumble values are Rust; the
        // C service 43 leg is a no-op beside them. Route the
        // frame to the Rust voice leg so the capture seam is
        // live, not dead code the linker strips.
        if matches!(call, L::VoiceFrame) {
            return self.voice_frame(_args);
        }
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
            L::DisconnectHead { show_main_menu } => (90, if *show_main_menu {b"1"} else {b"0"}),
            L::DisconnectTail { show_main_menu } => (91, if *show_main_menu {b"1"} else {b"0"}),
            L::ShutdownTail => (92, b""),
            L::VidRestartPrimitive => (93, b""),
            L::SndShutdownPrimitive => (94, b""),
            L::SetCvar { name, value } => { let mut t=name.clone(); t.push(0x1f); t.extend_from_slice(value); return { service(95,0,0,&t); Step::Done }; },
            L::InstallPurePaks { loaded_sums, loaded_names, referenced_sums, referenced_names } => { let mut t=Vec::new(); for part in [loaded_sums,loaded_names,referenced_sums,referenced_names]{t.extend_from_slice(part);t.push(0x1f);} return { service(96,0,0,&t); Step::Done }; },
            L::InitDownloads => (97, b""),
            L::NextDownload => (100, b""),
            L::ClearNextDemo => (98, b""),
            L::SystemInfo { info, capture_old_game } => return { service(102,*capture_old_game as i32,0,info); Step::Done },
            L::SetKeyCatcher { catcher } => return { service(103,*catcher,0,b""); Step::Done },
            L::ClearKeyStates => return { service(111,0,0,b""); Step::Done },
            L::ClearPausedModified => return { service(105,0,0,b""); Step::Done },
            L::RunCommand { .. } => (0, b""),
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
    pub sink_slot: *mut Option<*mut (dyn CgameTrapSink + 'static)>,
}
impl CgameGuest for ShimGuest {
    /// Product guest calls are retained settle/shim calls with no
    /// Rust host frame live (M7.1b). This path must never run in
    /// the flipped product; fail loudly instead of aliasing the
    /// host through a sink slot during VM_Call.
    fn call(&mut self, _sink: &mut dyn CgameSink, _call: CgameCall) -> Result<i32, Fault> {
        Err(Fault::Drop(alloc::string::String::from(
            "product cgame call bypassed settle",
        )))
    }
    fn loaded(&self) -> bool {
        false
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

/// Append `value` in decimal, as `format!("{value}")` would.
fn push_i32_decimal(out: &mut Vec<u8>, value: i32) {
    let mut buf = [0u8; 11];
    let mut n = value.unsigned_abs();
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    if value < 0 {
        i -= 1;
        buf[i] = b'-';
    }
    out.extend_from_slice(&buf[i..]);
}

pub struct BinderClient {
    sink: Option<*mut (dyn CgameTrapSink + 'static)>,
    frame_count: u32,
    cached_paks: Option<PakFacts>,
    host: Host,
    arena: Vec<u8>,
    lines: Vec<CLine>,
    text: Vec<u8>,
    pending_requests: VecDeque<Request>,
    mirrored_bindings: Vec<Vec<u8>>,
    mirrored_cs_generation: u64,
    mirrored_snap_generation: u64,
    mirrored_browser_generation: u64,
    mirrored_browser: Vec<u8>,
    mirrored_download: Option<(Vec<u8>, i32, i32)>,
    answer_depth: u32,
    prev_state: client::SessionState,
    actions: Vec<CAction>,
    answer_value: i32,
    answer_text: Vec<u8>,
    browser_seeded: bool,
    cin_frames: Vec<Option<(u32, u32, Vec<u8>)>>,
    cin_dirty: Vec<bool>,
    playonwalls: Vec<i32>,
    system_cin: i32,
    console_width: i32,
    history_loaded: bool,
    pending_menu_close: bool,
    settled_catcher: i32,
    voip_receive: audio::voip::VoipReceive,
    voip_capture: Option<Box<audio::voip::VoipCapture>>,
    voip_capturing: bool,
}

fn client(e: *mut crate::console::Engine) -> Option<&'static mut BinderClient> {
    let e = unsafe { &mut *e };
    e.client_mut().as_deref_mut()
}

fn pak_facts() -> PakFacts {
    let text = |q: i32| {
        let mut buf = alloc::vec![0u8; 8192];
        let mut err=ErrBuf::new(); let n = unsafe { idt3_c_client_pak_text(q, buf.as_mut_ptr(), 8192,&mut err.code,err.msg.as_mut_ptr(),512) }; err.check();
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
        mission_dir: Some(b"missionpack".to_vec()),
        mission_paks: 4,
        current_game_dir: cvar(b"fs_game"),
        referenced_pure_report: report,
        missing_files: text(4),
        download_list: text(5),
        download_checksum_ok: text(6) != b"0",
        base_dir: { let v=text(11); if v.is_empty(){b"baseq3".to_vec()}else{v} },
        base_paks: core::str::from_utf8(&text(12)).ok().and_then(|v|v.parse().ok()).unwrap_or(9),
        ..PakFacts::default()
    }
}

fn refresh_settings(host: &mut Host) {
    host.core.input.catcher = cvar_i(b"keycatcher", 0);
    host.console.set_catcher(host.core.input.catcher);
    host.console.set_overstrike(cvar_i(b"__overstrike", 0) != 0);
    host.console.set_config(ConsoleConfig {
        autoclear: cvar_i(b"con_autoclear", 1) != 0,
        autochat: cvar_i(b"con_autochat", 1) != 0,
        notify_ms: (cvar_f(b"con_notifytime", 3.0) * 1000.0) as i32,
        notify_lines: cvar_i(b"con_notifylines", 3).max(0) as usize,
    });
    host.screen_facts.ui_fullscreen = cvar_i(b"ui_fullscreen", 0) != 0;
    host.screen_facts.vid_width = cvar_i(b"vid_width", 640);
    host.screen_facts.vid_height = cvar_i(b"vid_height", 480);
    host.core.glconfig = {
        let mut buf = alloc::vec![0u8; 16384];
        let mut err=ErrBuf::new(); let n = unsafe { idt3_c_client_pak_text(10, buf.as_mut_ptr(), 16384,&mut err.code,err.msg.as_mut_ptr(),512) }; err.check();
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
        let mut err=ErrBuf::new(); let n = unsafe { idt3_c_client_pak_text(9, buf.as_mut_ptr(), 1024,&mut err.code,err.msg.as_mut_ptr(),512) }; err.check();
        if n <= 0 {
            Vec::new()
        } else {
            buf.truncate((n as usize).min(1024));
            buf
        }
    };
    s.rcon_password = cvar(b"rconPassword");
    s.auto_record_stamp = cvar(b"cl_autoRecordStamp");
    s.gamename = cvar(b"com_gamename");
    s.protocol = cvar_i(b"com_protocol", 71);
    s.legacy_protocol = cvar_i(b"com_legacyprotocol", 0);
    s.standalone = cvar_i(b"com_standalone", 0) != 0;
    s.anonymous = cvar_i(b"cl_anonymous", 0);
    s.cdkey = cvar(b"__cdkey");
    s.cdkey_name = cvar(b"__cdkey_name");
    s.authorize_name = cvar(b"__authorize_name");
    s.motd_name = cvar(b"__motd_name");
    s.motd_enabled = cvar_i(b"cl_motd", 1) != 0 && !s.motd_name.is_empty();
    s.version = cvar(b"version");
    s.renderer = cvar(b"__renderer");
    s.master_servers = (1..=5).map(|i| cvar(format!("sv_master{i}").as_bytes())).collect();
    s.net_enabled_v4 = cvar_i(b"net_enabled", 1) & 1 != 0;
    s.max_ping = cvar_i(b"cl_maxPing", 800);
    s.server_status_resend_ms = cvar_i(b"cl_serverStatusResendTime", 750);
    s.rcon_address = cvar(b"rconAddress");
    s.synchronous_clients = cvar_i(b"g_synchronousClients", 0) != 0;
    s.local_server = cvar_i(b"sv_running", 0) != 0;
    s.timedemo_log = cvar(b"cl_timedemoLog");
    s.fs_game = cvar(b"fs_game");
    s.next_demo = cvar(b"nextdemo");
    s.ui_record_sp_demo = cvar_i(b"ui_recordSPDemo", 0) != 0;
    s.mouse_accel_style = cvar_i(b"cl_mouseAccelStyle", 0);
    s.mouse_accel_offset = cvar_f(b"cl_mouseAccelOffset", 5.0);
    s.show_mouse_rate = cvar_i(b"cl_showmouserate", 0) != 0;
    s.joy_pitch = cvar_f(b"j_pitch", 0.022);
    s.joy_yaw = cvar_f(b"j_yaw", -0.022);
    s.joy_forward = cvar_f(b"j_forward", -0.25);
    s.joy_side = cvar_f(b"j_side", 0.25);
    s.joy_up = cvar_f(b"j_up", 0.0);
    s.joy_pitch_axis = cvar_i(b"j_pitch_axis", 3);
    s.joy_yaw_axis = cvar_i(b"j_yaw_axis", 2);
    s.joy_forward_axis = cvar_i(b"j_forward_axis", 1);
    s.joy_side_axis = cvar_i(b"j_side_axis", 0);
    s.joy_up_axis = cvar_i(b"j_up_axis", 4);
    s.active_action = cvar(b"activeAction");
    s.debug_graph = cvar_i(b"cl_debugGraph", 0) != 0;
    s.time_graph = cvar_i(b"cl_timeGraph", 0) != 0;
    s.memory_remaining = cvar_i(b"__memory_remaining", 0);
    s.pure = cvar_i(b"sv_pure", 1) != 0;
    s.no_delta = cvar_i(b"cl_noDelta", 0) != 0;
    s.show_send = cvar_i(b"cl_showSend", 0) != 0;
    s.debug_move = cvar_i(b"cl_debugMove", 0);
    // Resolve overrides: authorize/MOTD IPv4 + service ports
    // (cl_main.c:1544,1612), masters default PORT_MASTER (4298).
    host.transport.resolve_overrides.clear();
    if !s.authorize_name.is_empty() { host.transport.resolve_overrides.push((s.authorize_name.clone(),4,27952)); }
    if !s.motd_name.is_empty() { host.transport.resolve_overrides.push((s.motd_name.clone(),4,27951)); }
    for name in s.master_servers.clone() { if !name.is_empty() { host.transport.resolve_overrides.push((name,0,27950)); } }
    // rcon_endpoint is cls.rconAddress (last rcon target), not
    // the configured address; command 6 resolves rconAddress
    // per use as C does (cl_main.c:1901).
    // CL_CheckTimeout pause gate (cl_main.c:2919): paused only
    // suppresses timeout when the local server is paused too.
    s.paused = cvar_i(b"__cl_paused_check", 0) != 0 && cvar_i(b"sv_paused", 0) != 0;
}

/// Demo/timing facts C reads at use site every frame
/// (CL_SetCGameTime cl_cgame.c:1070, CL_CheckTimeout
/// cl_main.c:2916): supply fresh at frame and demo-feed entries
/// instead of full refresh (which clobbers domain state).
fn refresh_timing_facts(host: &mut Host) {
    let s = &mut host.core.settings;
    s.timedemo = cvar_i(b"timedemo", 0) != 0;
    s.freeze_demo = cvar_i(b"cl_freezeDemo", 0) != 0;
    s.timescale = cvar_f(b"timescale", 1.0);
    s.show_time_delta = cvar_i(b"cl_showTimeDelta", 0) != 0;
    s.time_nudge = cvar_i(b"cl_timeNudge", 0);
    s.timeout_ms = cvar_i(b"cl_timeout", 200) * 1000;
    s.next_demo = cvar(b"nextdemo");
    s.timedemo_log = cvar(b"cl_timedemoLog");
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
            server_id: core.server_id,
            view_angles: core.input.view_angles,
            parse_entities_num: core.parse_entities_num,
            ..CMirror::default()
        };
        let name = &core.settings.server_name;
        m.server_name[..name.len().min(63)].copy_from_slice(&name[..name.len().min(63)]);
        let msg = &core.server_message;
        m.server_message[..msg.len().min(127)].copy_from_slice(&msg[..msg.len().min(127)]);
        m
    }

    fn push_action(&mut self, kind:i32,a:i32,b:i32,text:&[u8]){ self.push_action_c(kind,a,b,0,text); }
    fn push_action_c(&mut self, kind:i32,a:i32,b:i32,c:i32,text:&[u8]){
        let start=self.arena.len() as i32; self.arena.extend_from_slice(text);
        self.actions.push(CAction{kind,a,b,c,start,end:self.arena.len() as i32});
    }
    fn effect_action(&mut self, effect:&client::Effect){
        use client::Effect as E;
        match effect {
            E::Console{line,developer}=>{self.push_action(1,*developer as i32,0,line); let start=self.actions.last().unwrap().start; let end=self.actions.last().unwrap().end; self.lines.push(CLine{developer:*developer as i32,start,end});}
            E::Error{code,reason}=>{
                if *code==0 { self.push_action(1,0,0,reason); }
                else { self.push_action(5,*code,0,reason); }
            }
            E::Send{to,bytes}=>{
                match to {
                    Destination::Endpoint(id)=>{let mut t=id.0.to_le_bytes().to_vec();t.extend_from_slice(bytes);self.push_action(6,0,0,&t);}
                    Destination::Broadcast{port}=>self.push_action(7,0,i32::from(*port),bytes),
                    Destination::Multicast{port}=>self.push_action(7,1,i32::from(*port),bytes),
                    Destination::MasterServer=>self.push_action(7,2,0,bytes),
                    Destination::AuthorizeServer=>self.push_action(7,3,0,bytes),
                }
            }
            E::RedirectOutput{bytes,..}=>self.push_action(1,0,0,bytes),
            E::FileCreate{path}=>self.push_action(2,70,0,path),
            E::FileAppend{path,bytes}=>{self.push_action(2,71,bytes.len() as i32,path);self.push_action(2,72,0,bytes);}
            E::FileRename{from,to}=>{self.push_action(2,73,0,from);self.push_action(2,74,0,to);}
            E::FileClose{path}=>self.push_action(2,75,0,path),
            E::RestartFilesystem{checksum_feed,conditional}=>self.push_action_c(2,76,*checksum_feed,*conditional as i32,b""),
            E::LoadLevel{mapname,checksum_feed,client_num}=>{
                // Mirror configstrings + CG_INIT args before retained
                // CL_InitCGame in settle, in C order.
                self.push_action(2,82,0,b"");
                let changed:Vec<(i32,Vec<u8>)>=self.host.core.configstrings.iter().enumerate()
                    .filter(|(_,value)| !value.is_empty())
                    .map(|(i,value)| (i as i32,value.clone())).collect();
                for (i,value) in &changed { self.push_action_c(2,81,*i,0,value); }
                self.push_action_c(2,85,self.host.core.server_message_sequence,self.host.core.last_executed_server_command,b"");
                self.mirrored_cs_generation=self.host.core.configstrings_generation;
                self.push_action(3,*checksum_feed,*client_num,mapname);
            }
            E::Lifecycle{call}=>self.lifecycle_action(call),
            E::Voice{sender,generation,sequence,frames,flags,data}=>{
                // E4.5 decode in audio, raw legs settle via
                // service 106 in the shim (S_RawSamples).
                self.voip_receive.set_demo_playing(self.host.core.demo_playing);
                let legs = self.voip_receive.receive(*sender,*generation,*sequence,*frames,*flags,data);
                for leg in legs {
                    let mut packed = Vec::with_capacity(16 + leg.samples.len()*2);
                    packed.extend_from_slice(&(leg.stream as i32).to_le_bytes());
                    packed.extend_from_slice(&(leg.sample_rate as i32).to_le_bytes());
                    packed.extend_from_slice(&leg.entity.to_le_bytes());
                    packed.extend_from_slice(&leg.gain.to_le_bytes());
                    for sample in &leg.samples { packed.extend_from_slice(&sample.to_le_bytes()); }
                    self.push_action(2,106,leg.samples.len() as i32,&packed);
                }
            }
        }
    }
    fn lifecycle_action(&mut self, call:&client::LifecycleCall){
        use client::LifecycleCall as L;
        if matches!(call, L::VoiceFrame) {
            self.voice_frame();
            return;
        }
        let (code,a,b,text):(i32,i32,i32,Vec<u8>)=match call{
            L::InitConsole=>(1,0,0,vec![]),L::InitInput=>(2,0,0,vec![]),L::InitRenderer=>(3,0,0,vec![]),L::InitUi=>(4,0,0,vec![]),L::InitSound=>(5,0,0,vec![]),
            L::ShutdownCgame=>(6,0,0,vec![]),L::ShutdownUi=>(7,0,0,vec![]),L::ShutdownRenderer=>(8,0,0,vec![]),L::ShutdownSound=>(9,0,0,vec![]),L::ShutdownInput=>(10,0,0,vec![]),L::ShutdownConsole=>(11,0,0,vec![]),
            L::DisableSounds=>(12,0,0,vec![]),L::StopAllSounds=>(54,0,0,vec![]),L::ClearSoundBuffer=>(13,0,0,vec![]),L::StopCinematic=>(14,0,0,vec![]),L::RunCinematic=>(41,0,0,vec![]),L::CloseAvi=>(15,0,0,vec![]),L::VoiceCleanup=>(16,0,0,vec![]),
            L::SetMainMenu=>(55,0,0,vec![]),L::SetNoMenu=>(17,0,0,vec![]),L::FlushMemory=>(18,0,0,vec![]),
            L::LoadMap{mapname}=>{self.push_action(4,1,0,mapname);return;}
            L::LocalServerStart{mapname}=>{self.push_action(4,6,0,mapname);return;}
            L::LocalServerStop{reason}=>{self.push_action(4,7,0,reason);return;}
            L::RestartRenderer=>(22,0,0,vec![]),L::RestartSound=>(23,0,0,vec![]),
            L::StartAutoRecordDemo{name}=>(78,0,0,name.clone()),L::StopAutoRecordDemo=>(79,0,0,vec![]),L::UpdateScreen=>(24,0,0,vec![]),
            L::DisconnectHead{show_main_menu}=>(90,*show_main_menu as i32,0,vec![]),
            L::DisconnectTail{show_main_menu}=>(91,*show_main_menu as i32,0,vec![]),
            L::ShutdownTail=>(92,0,0,vec![]),L::VidRestartPrimitive=>(93,0,0,vec![]),L::SndShutdownPrimitive=>(94,0,0,vec![]),
            L::SetCvar{name,value}=>{let mut t=name.clone();t.push(0x1f);t.extend_from_slice(value);(95,0,0,t)}
            L::InstallPurePaks{loaded_sums,loaded_names,referenced_sums,referenced_names}=>{let mut t=Vec::new();for part in [loaded_sums,loaded_names,referenced_sums,referenced_names]{t.extend_from_slice(part);t.push(0x1f);}(96,0,0,t)}
            L::InitDownloads=>(97,0,0,vec![]),L::NextDownload=>(100,0,0,vec![]),L::ClearNextDemo=>(98,0,0,vec![]),
            L::SystemInfo{info,capture_old_game}=>(102,*capture_old_game as i32,0,info.clone()),L::SetKeyCatcher{catcher}=>(103,*catcher,0,vec![]),L::ClearKeyStates=>(111,0,0,vec![]),L::ClearPausedModified=>(105,0,0,vec![]),
            L::RunCommand{command,execute_now}=>{self.push_action(4,5,*execute_now as i32,command);return;}
            L::AudioUpdate=>(40,0,0,vec![]),L::VoiceFrame=>(43,0,0,vec![]),L::ConsoleRun=>(42,0,0,vec![]),L::AviFrame=>(44,0,0,vec![]),
        };
        self.push_action_c(2,code,a,b,&text);
    }
    fn request_action(&mut self, req:&Request){
        match req{
            Request::LoadMap{mapname}=>self.push_action(4,1,0,mapname),
            Request::DropToMenu{reason}=>self.push_action(4,2,0,reason),
            Request::RestartRenderer=>self.push_action(4,3,0,b""),
            Request::RestartSound=>self.push_action(4,4,0,b""),
            Request::RunCommand{command,execute_now,insert,..}=>self.push_action_c(4,5,*execute_now as i32,*insert as i32,command),
            Request::LocalServer{start,mapname}=>self.push_action(4,if *start{6}else{7},0,mapname),
        }
    }
    fn screen_action(&mut self, call:client::ScreenCall, args:FrameArgs){
        use client::ScreenCall as S;
        let (code,a)=match call{
            S::BeginFrame(stereo)=>(50,stereo.as_i32()),S::UiIsFullscreen=>(51,0),S::WideAspectClear=>(52,0),S::DrawCinematic=>(53,0),S::StopAllSounds=>(54,0),S::UiSetActiveMenuMain=>(55,0),S::UiRefresh=>(56,args.now_ms),S::UiDrawConnectScreen{loading}=>(57,loading as i32),S::CgameDrawActiveFrame(_)=>(58,0),S::DrawDemoRecording=>(59,0),S::DrawVoipMeter=>(60,0),S::ConsoleDraw=>(61,0),S::DrawDebugGraph=>(62,0),S::EndFrame=>(63,0),
        };
        self.push_action_c(2,code,a,args.server_time_ms,b"");
    }

    fn voice_frame(&mut self) {
        // Mumble values offer leg settles in shim service
        // 108 over runtime::mumble values; capture below is
        // suppressed while Mumble is enabled.
        service(108, 0, 0, b"");
        let mumble_active = cvar_i(b"cl_useMumble", 0) != 0;
        let settings = audio::voip::VoipSettings {
            enabled: cvar_i(b"cl_voip", 1) != 0,
            send: cvar_i(b"cl_voipSend", 0) != 0,
            use_vad: cvar_i(b"cl_voipUseVAD", 0) != 0,
            vad_threshold: cvar_f(b"cl_voipVADThreshold", 0.25),
            capture_mult: cvar_f(b"cl_voipCaptureMult", 2.0),
            gain_during_capture: cvar_f(b"cl_voipGainDuringCapture", 0.2),
            show_meter: cvar_i(b"cl_voipShowMeter", 1) != 0,
            send_target: alloc::string::String::from_utf8_lossy(&cvar(b"cl_voipSendTarget")).into_owned(),
            mumble_active,
        };
        let want = settings.enabled && (settings.send || settings.use_vad) && !mumble_active;
        if want && !self.voip_capturing {
            service(109, 1, 0, b""); // S_StartCapture leg
            if self.voip_capture.is_none() {
                self.voip_capture = audio::voip::VoipCapture::new().ok().map(Box::new);
            }
            if let Some(capture) = self.voip_capture.as_mut() {
                capture.begin(&settings, -1, -1);
            }
            self.voip_capturing = true;
        }
        if !want && self.voip_capturing {
            service(109, 0, 0, b""); // S_StopCapture leg
            if let Some(capture) = self.voip_capture.as_mut() {
                capture.end();
            }
            self.voip_capturing = false;
            return;
        }
        if !self.voip_capturing {
            return;
        }
        let mut samples = alloc::vec![0i16; 2880];
        let got = unsafe { idt3_c_client_capture(samples.as_mut_ptr(), samples.len() as i32) };
        if got <= 0 {
            return;
        }
        samples.truncate(got as usize);
        if let Some(capture) = self.voip_capture.as_mut() {
            if let Ok(audio::voip::CaptureOutcome::Packet { packet, .. }) =
                capture.capture(&settings, &samples, false)
            {
                self.host.core.queue_voice(client::OutgoingVoice {
                    generation: packet.generation,
                    sequence: packet.sequence,
                    frames: packet.frames,
                    targets: packet.targets,
                    flags: packet.flags,
                    data: packet.data,
                });
            }
        }
    }

    fn settle_cin(&mut self, requests: Vec<CinRequest>) {
        for request in requests {
            match request {
                CinRequest::UploadFrame { handle, frame } => {
                    let (width, height, rgba) = (frame.width, frame.height, frame.rgba);
                    if let Ok(i) = usize::try_from(handle) {
                        if i < 16 {
                            self.cin_frames[i] = Some((width, height, rgba));
                            self.cin_dirty[i] = true;
                        }
                    }
                }
                CinRequest::SubmitAudio { pcm, channels, sample_rate, .. } => {
                    let mut bytes = Vec::with_capacity(pcm.len() * 2);
                    for sample in &pcm { bytes.extend_from_slice(&sample.to_le_bytes()); }
                    cin_settle(3, channels as i32, sample_rate as i32, 0, 0, &bytes);
                }
                CinRequest::AlterGameState { active: start } => {
                    cin_settle(4, start as i32, 0, 0, 0, &[]);
                    if start {
                        self.host.console.close();
                        self.pending_menu_close = true;
                    } else { self.system_cin = -1; }
                }
            }
        }
    }
    fn cin_draw(&mut self, handle: i32) {
        let Ok(i) = usize::try_from(handle) else { return };
        if i >= 16 { return; }
        let Some((cols, rows, rgba)) = self.cin_frames[i].clone() else { return };
        let info = self.host.cinematics.draw_info(handle);
        let (x, y, w, h) = info.map_or((0, 0, 640, 480), |d| (d.0, d.1, d.2, d.3));
        cin_settle(1, x, y, w, h, &{
            let mut bytes = Vec::with_capacity(12 + rgba.len());
            bytes.extend_from_slice(&handle.to_le_bytes());
            bytes.extend_from_slice(&(cols as i32).to_le_bytes());
            bytes.extend_from_slice(&(rows as i32).to_le_bytes());
            bytes.extend_from_slice(&rgba);
            bytes
        });
        self.cin_dirty[i] = false;
    }
    fn cin_upload(&mut self, handle: i32) {
        let Ok(i) = usize::try_from(handle) else { return };
        if i >= 16 { return; }
        let Some((cols, rows, rgba)) = self.cin_frames[i].clone() else { return };
        // playonwalls countdown (cl_cin.c CIN_UploadCinematic).
        let in_game = cvar_i(b"cl_inGameVideo", 1);
        let mut dirty = self.cin_dirty[i];
        if self.playonwalls[i] <= 0 && dirty {
            if self.playonwalls[i] == 0 { self.playonwalls[i] = -1; }
            else if self.playonwalls[i] == -1 { self.playonwalls[i] = -2; }
            else { dirty = false; }
        }
        let info = self.host.cinematics.draw_info(handle);
        let (w, h) = info.map_or((cols as i32, rows as i32), |d| (d.4 as i32, d.5 as i32));
        cin_settle(2, w, h, dirty as i32, handle, &{
            let mut bytes = Vec::with_capacity(8 + rgba.len());
            bytes.extend_from_slice(&(cols as i32).to_le_bytes());
            bytes.extend_from_slice(&(rows as i32).to_le_bytes());
            bytes.extend_from_slice(&rgba);
            bytes
        });
        self.cin_dirty[i] = false;
        if in_game == 0 && self.playonwalls[i] == 1 { self.playonwalls[i] -= 1; }
        else if in_game != 0 && self.playonwalls[i] != 1 { self.playonwalls[i] = 1; }
    }
    fn console_effects_step(&mut self, effects: Vec<ConsoleEffect>) -> runtime::client_host::HostStep {
        let mut out: Vec<client::Effect> = Vec::new();
        let mut requests: Vec<Request> = Vec::new();
        let save_history = effects.iter().any(|e| matches!(e, ConsoleEffect::Echo(_)));
        for effect in effects {
            match effect {
                ConsoleEffect::None => {}
                ConsoleEffect::Echo(line) => out.push(client::Effect::Console { line: line.into_bytes(), developer: false }),
                ConsoleEffect::Execute(command) => {
                    let mut bytes = command.into_bytes();
                    bytes.push(b'\n');
                    requests.push(Request::RunCommand { command: bytes, redirect: client::RedirectTarget::None, capture: false, execute_now: false, insert: false });
                }
                ConsoleEffect::Chat { team, target, text } => {
                    let command = match target {
                        Some(player) => format!("cmd tell {player} \"{text}\"\n"),
                        None if team => format!("cmd say_team \"{text}\"\n"),
                        None => format!("cmd say \"{text}\"\n"),
                    };
                    requests.push(Request::RunCommand { command: command.into_bytes(), redirect: client::RedirectTarget::None, capture: false, execute_now: false, insert: false });
                }
                ConsoleEffect::CatcherChanged(catcher) => {
                    self.host.core.input.catcher = catcher;
                    out.push(client::Effect::Lifecycle { call: client::LifecycleCall::SetKeyCatcher { catcher } });
                }
            }
        }
        if save_history {
            let history = self.host.console.history_file();
            out.push(client::Effect::FileCreate { path: b"q3history".to_vec() });
            out.push(client::Effect::FileAppend { path: b"q3history".to_vec(), bytes: history.into_bytes() });
            out.push(client::Effect::FileClose { path: b"q3history".to_vec() });
        }
        runtime::client_host::HostStep { effects: client::Effects { effects: out, step: Some(client::Step::Done) }, requests, actions: Vec::new() }
    }
    fn host_action(&mut self, action:&HostAction){
        match action{
            HostAction::Effect(e)=>self.effect_action(e),
            HostAction::Request(r)=>self.request_action(r),
            HostAction::Screen(call,args)=>self.screen_action(*call,*args),
            HostAction::DrawCgame{stereo,server_time_ms}=>self.push_action(8,stereo.as_i32(),*server_time_ms,b""),
        }
    }
    fn answer(&mut self, step: runtime::client_host::HostStep, out: *mut CAnswer) {
        self.arena.clear(); self.lines.clear(); self.actions.clear();
        self.host.cgame_transcript.clear(); self.host.lifecycle_transcript.clear();
        // Deferred sends queued by synchronous domain legs ride first
        // only when they were queued during this entry before step
        // actions were built; trap/loadlevel resume drains its own.
        // The step is owned: move its actions/effects/requests
        // through instead of cloning them per trap.
        let deferred=core::mem::take(&mut self.host.transport.deferred_sends);
        for action in &deferred { self.host_action(action); }
        if step.actions.is_empty() && !step.effects.effects.is_empty() {
            // HostStep::from(effects) paths (input/reliable/browser).
            for effect in &step.effects.effects { self.effect_action(effect); }
        } else {
            for action in &step.actions { self.host_action(action); }
        }
        for req in &step.requests { self.request_action(req); }
        // Mirror actions ride before step actions: configstrings,
        // browser entries, snapshot payload and the first-snapshot
        // leg must be current before draw/load actions run, and
        // must not execute stale after nested settles.
        if self.pending_menu_close {
            self.pending_menu_close = false;
            self.push_action(2, 17, 0, b"");
        }
        {
            let catcher = self.host.console.catcher();
            self.host.core.input.catcher = catcher;
            if catcher != self.settled_catcher {
                self.settled_catcher = catcher;
                self.push_action(2, 103, catcher, b"");
            }
        }
        // E4.6 binding mirror diff: trap and command writes
        // land in the Rust owner first; the retained keys[]
        // copy follows here so retained key routing stays
        // current until the mirror deletes. Trap readers no
        // longer read the mirror.
        if self.host.core.input.bindings != self.mirrored_bindings {
            let changed:Vec<(i32,Vec<u8>)>=self.host.core.input.bindings.iter().enumerate()
                .filter(|(key,binding)| self.mirrored_bindings.get(*key) != Some(*binding))
                .map(|(key,binding)| (key as i32,binding.clone())).collect();
            for (key,binding) in &changed { self.push_action_c(2,110,*key,0,binding); }
            self.mirrored_bindings=self.host.core.input.bindings.clone();
        }
        let step_action_count=self.actions.len();
        // Configstring mirror if changed and not already in LoadLevel.
        if self.host.core.configstrings_generation != self.mirrored_cs_generation {
            self.push_action(2,82,0,b"");
            let changed:Vec<(i32,Vec<u8>)>=self.host.core.configstrings.iter().enumerate()
                .filter(|(_,value)| !value.is_empty())
                .map(|(i,value)| (i as i32,value.clone())).collect();
            for (i,value) in &changed { self.push_action_c(2,81,*i,0,value); }
            self.mirrored_cs_generation=self.host.core.configstrings_generation;
        }
        // Browser mirror only after seed; never erase favorites.
        if self.browser_seeded
            && self.host.core.browser_generation != self.mirrored_browser_generation
        {
            let mut blob=Vec::new();
            for (list,which) in [(0,client::BrowserList::Local),(1,client::BrowserList::Global),(2,client::BrowserList::Favorites)]{
                for (i,e) in self.host.browser_entries(which).iter().enumerate(){
                    blob.extend_from_slice(format!("{list}:{i}:{:?}:{:?}:{:?}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}\n",e.hostname,e.mapname,e.game,e.clients,e.max_clients,e.ping_ms,e.game_type,e.net_type,e.min_ping,e.max_ping,e.visible,alloc::string::String::from_utf8_lossy(&e.endpoint.display),e.human_players,e.punkbuster,e.need_pass,alloc::string::String::from_utf8_lossy(&e.raw_adr)).as_bytes());
                }
            }
            if blob!=self.mirrored_browser{
                let mut mirrors=Vec::new();
                for (list,which) in [(0,client::BrowserList::Local),(1,client::BrowserList::Global),(2,client::BrowserList::Favorites)]{
                    for (i,e) in self.host.browser_entries(which).iter().enumerate(){
                        let text=format!("\\hostname\\{}\\mapname\\{}\\clients\\{}\\sv_maxclients\\{}\\ping\\{}\\minping\\{}\\maxping\\{}\\game\\{}\\gametype\\{}\\nettype\\{}\\addr\\{}\\punkbuster\\{}\\g_needpass\\{}\\g_humanplayers\\{}\\visible\\{}\\rawadr\\{}",alloc::string::String::from_utf8_lossy(&e.hostname),alloc::string::String::from_utf8_lossy(&e.mapname),e.clients,e.max_clients,e.ping_ms,e.min_ping,e.max_ping,alloc::string::String::from_utf8_lossy(&e.game),e.game_type,e.net_type,alloc::string::String::from_utf8_lossy(&e.endpoint.display),e.punkbuster,e.need_pass,e.human_players,e.visible as i32,alloc::string::String::from_utf8_lossy(&e.raw_adr));
                        mirrors.push((list,i as i32,text));
                    }
                }
                for (list,i,text) in mirrors{ self.push_action_c(2,86,list,i,text.as_bytes()); }
                self.mirrored_browser=blob;
            }
            self.mirrored_browser_generation = self.host.core.browser_generation;
        }
        if !self.host.core.snap.summary.valid {
            self.mirrored_snap_generation = u64::MAX;
        } else if self.host.core.snap_generation != self.mirrored_snap_generation {
            // Write the snapshot payload only when a new snapshot was
            // parsed, not on every cgame trap answer.
            let start=self.arena.len() as i32;
            let words=self.host.core.snap.player.len()
                +self.host.core.snap.entities.iter().map(|e| e.len()).sum::<usize>();
            self.arena.reserve(words*4);
            for w in self.host.core.snap.player.iter(){self.arena.extend_from_slice(&w.as_u32().to_le_bytes());}
            for e in self.host.core.snap.entities.iter(){for w in e.iter(){self.arena.extend_from_slice(&w.as_u32().to_le_bytes());}}
            let (parse_num,entity_count)=(self.host.core.snap.parse_entities_num,self.host.core.snap.entities.len() as i32);
            self.actions.push(CAction{kind:2,a:84,b:parse_num,c:entity_count,start,end:self.arena.len() as i32});
            self.mirrored_snap_generation = self.host.core.snap_generation;
        }
        let state=self.host.core.state;
        if self.prev_state==client::SessionState::Primed && state==client::SessionState::Active{
            self.push_action_c(2,88,self.host.core.snap.snap_flags,0,b"");
        }
        self.prev_state=state;
        // Download cvars for UI (cl_main.c:2178-2181,2260); emit only
        // when changed so unchanged traps produce zero mirror actions.
        let dl_changed = match &self.mirrored_download {
            Some((name, size, count)) => {
                *size != self.host.core.download_size
                    || *count != self.host.core.download_count
                    || name.as_slice() != self.host.core.download_name.as_slice()
            }
            None => true,
        };
        if dl_changed {
            let start=self.arena.len() as i32;
            self.arena.extend_from_slice(&self.host.core.download_name);
            self.arena.push(0x1f);
            push_i32_decimal(&mut self.arena,self.host.core.download_size);
            self.arena.push(0x1f);
            push_i32_decimal(&mut self.arena,self.host.core.download_count);
            self.actions.push(CAction{kind:2,a:104,b:0,c:0,start,end:self.arena.len() as i32});
            self.mirrored_download = Some((
                self.host.core.download_name.clone(),
                self.host.core.download_size,
                self.host.core.download_count,
            ));
        }
        // Mirror actions first, then step actions: rotate in place
        // instead of draining into a fresh Vec per trap.
        if step_action_count > 0 && step_action_count < self.actions.len() {
            self.actions.rotate_left(step_action_count);
        }
        self.fill(out);
    }
    fn fill(&mut self, out: *mut CAnswer) {
        core::mem::swap(&mut self.text,&mut self.answer_text);
        self.text.push(0);
        unsafe{ *out=CAnswer{step:0,request:0,value:self.answer_value,text:self.text.as_ptr() as *const c_char,arena:self.arena.as_ptr(),lines:self.lines.as_ptr(),line_count:self.lines.len() as i32,actions:self.actions.as_ptr(),action_count:self.actions.len() as i32,mirror:self.mirror()}; }
        self.answer_value=0; self.answer_text.clear();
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
            actions: core::ptr::null(),
            action_count: 0,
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
        ShimTransport { inbox: VecDeque::new(), known: Vec::new(), resolve_overrides: Vec::new(), deferred_sends: Vec::new(), defer_sends: true },
        ShimGuest { sink_slot: core::ptr::null_mut() },
        ShimServices { client: core::ptr::null_mut() },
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
        mirrored_bindings: Vec::new(),
        mirrored_cs_generation: u64::MAX,
        mirrored_snap_generation: u64::MAX,
        mirrored_browser_generation: u64::MAX,
        mirrored_browser: Vec::new(),
        mirrored_download: None,
        answer_depth: 0,
        prev_state: client::SessionState::Disconnected,
        actions: Vec::new(), answer_value: 0, answer_text: Vec::new(), browser_seeded: false, cin_frames: alloc::vec![None; 16], cin_dirty: alloc::vec![false; 16], playonwalls: alloc::vec![1; 16], system_cin: -1, console_width: 78, history_loaded: false, pending_menu_close: false, settled_catcher: -1, voip_receive: audio::voip::VoipReceive::new(-1), voip_capture: None, voip_capturing: false,
    });
    boxed.host.defer_host_actions = true;
    boxed.host.core.defer_download_init = true;
    boxed.host.cgame.sink_slot = &mut boxed.sink;
    boxed.host.services.client = &mut *boxed;
    let engine = unsafe { &mut *e };
    *engine.client_mut() = Some(boxed);
    let c = client(e).unwrap();
    refresh_settings(&mut c.host);
    c.host.core.settings.init_banner_printed = true;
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
    if phase != 2 {
        refresh_timing_facts(&mut c.host);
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
            let step = c.host.error_drop(match &fault { Fault::Drop(m)|Fault::Fatal(m)=>m.as_bytes() });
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
    c.host.core.settings.next_demo = cvar(b"nextdemo");
    let now = c.host.core.realtime_ms;
    let paks = pak_facts();
    let inbound = Inbound {
        from: facts,
        bytes: unsafe { bytes(packet, len) }.to_vec(),
    };
    let step = c.host.packet(inbound, now, &paks);
    c.answer(step, out);
}

/// servercache.dat values (cl_ui.c LAN_Load/SaveCachedServers
/// format preserved): three i32 counts/size, then
/// MAX_GLOBAL_SERVERS global and MAX_OTHER_SERVERS favorite
/// serverInfo_t records (220 bytes wasm32 layout). Rust
/// parses and serializes; the shim moves bytes only.
const CACHE_RECORD: usize = 220;
const CACHE_GLOBAL: usize = 4096;
const CACHE_FAVORITE: usize = 128;

fn cache_file(kind: i32, buf: &mut [u8]) -> i32 {
    let mut err = ErrBuf::new();
    let v = unsafe {
        idt3_c_client_cache_file(kind, buf.as_mut_ptr(), buf.len() as i32, &mut err.code, err.msg.as_mut_ptr(), 512)
    };
    err.check();
    v
}

fn seed_browser_cache(c: &mut BinderClient) {
    if c.browser_seeded {
        return;
    }
    c.browser_seeded = true;
    c.mirrored_browser.clear();
    let size = cache_file(0, &mut []);
    if size <= 12 {
        return;
    }
    let mut bytes = alloc::vec![0u8; size as usize];
    if cache_file(0, &mut bytes) != size {
        return;
    }
    let i32_at = |b: &[u8], at: usize| i32::from_le_bytes(b[at..at + 4].try_into().unwrap());
    let num_global = i32_at(&bytes, 0);
    let num_favorite = i32_at(&bytes, 4);
    let declared = i32_at(&bytes, 8) as usize;
    let expect = (CACHE_GLOBAL + CACHE_FAVORITE) * CACHE_RECORD;
    if declared != expect || bytes.len() < 12 + expect {
        return;
    }
    let parse = |rec: &[u8], favorite: bool| -> client::BrowserEntry {
        let text = |at: usize, cap: usize| {
            let end = rec[at..at + cap].iter().position(|b| *b == 0).unwrap_or(cap);
            rec[at..at + end].to_vec()
        };
        let num = |at: usize| i32_at(rec, at);
        // netadr_t: type, ip, ip6, port (network order), scope.
        let adr_type = num(0);
        let port = u16::from_be_bytes([rec[24], rec[25]]);
        let display = match adr_type {
            4 => format!("{}.{}.{}.{}:{}", rec[4], rec[5], rec[6], rec[7], port).into_bytes(),
            2 => format!("localhost:{port}").into_bytes(),
            _ => {
                let mut parts = Vec::new();
                for i in 0..8 {
                    parts.push(format!("{:x}", u16::from_be_bytes([rec[8 + 2 * i], rec[9 + 2 * i]])));
                }
                format!("[{}]:{}", parts.join(":"), port).into_bytes()
            }
        };
        let facts = EndpointFacts {
            id: EndpointId(0),
            display,
            locality: Locality::Unknown,
            ip: if adr_type == 4 {
                Some(IpFacts::V4 { address: [rec[4], rec[5], rec[6], rec[7]], port })
            } else {
                None
            },
        };
        let mut e = client::BrowserEntry::new(facts);
        e.hostname = text(32, 80);
        e.mapname = text(112, 32);
        e.game = text(144, 32);
        e.net_type = num(176);
        e.game_type = num(180);
        e.clients = num(184);
        e.max_clients = num(188);
        e.min_ping = num(192);
        e.max_ping = num(196);
        e.ping_ms = num(200);
        e.visible = num(204) != 0;
        e.punkbuster = num(208);
        e.human_players = num(212);
        e.need_pass = num(216);
        e.favorite = favorite;
        // Raw netadr hex in the seed shape the mirror uses.
        let mut raw = Vec::new();
        raw.push(adr_type as u8);
        raw.extend_from_slice(&rec[24..26]);
        raw.extend_from_slice(&rec[4..8]);
        raw.extend_from_slice(&rec[8..24]);
        raw.extend_from_slice(&rec[28..32]);
        e.raw_adr = raw.iter().map(|b| format!("{b:02x}")).collect::<alloc::string::String>().into_bytes();
        e
    };
    let mut global = Vec::new();
    let mut favorites = Vec::new();
    for i in 0..(num_global.max(0) as usize).min(CACHE_GLOBAL) {
        let at = 12 + i * CACHE_RECORD;
        global.push(parse(&bytes[at..at + CACHE_RECORD], false));
    }
    for i in 0..(num_favorite.max(0) as usize).min(CACHE_FAVORITE) {
        let at = 12 + (CACHE_GLOBAL + i) * CACHE_RECORD;
        favorites.push(parse(&bytes[at..at + CACHE_RECORD], true));
    }
    c.host.seed_browser_cache(global, favorites);
}

fn save_browser_cache(c: &mut BinderClient) {
    let global: Vec<client::BrowserEntry> =
        c.host.browser_entries(client::BrowserList::Global).into_iter().cloned().collect();
    let favorites: Vec<client::BrowserEntry> =
        c.host.browser_entries(client::BrowserList::Favorites).into_iter().cloned().collect();
    let mut bytes = alloc::vec![0u8; 12 + (CACHE_GLOBAL + CACHE_FAVORITE) * CACHE_RECORD];
    let put_i32 = |b: &mut [u8], at: usize, v: i32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    put_i32(&mut bytes, 0, global.len().min(CACHE_GLOBAL) as i32);
    put_i32(&mut bytes, 4, favorites.len().min(CACHE_FAVORITE) as i32);
    put_i32(&mut bytes, 8, ((CACHE_GLOBAL + CACHE_FAVORITE) * CACHE_RECORD) as i32);
    let write = |bytes: &mut [u8], slot: usize, e: &client::BrowserEntry| {
        let at = 12 + slot * CACHE_RECORD;
        let rec = &mut bytes[at..at + CACHE_RECORD];
        // Raw netadr hex roundtrip when present; else resolve
        // display spelling into an IPv4 record when it parses.
        let raw: Vec<u8> = (0..e.raw_adr.len() / 2)
            .filter_map(|i| {
                core::str::from_utf8(&e.raw_adr[2 * i..2 * i + 2])
                    .ok()
                    .and_then(|h| u8::from_str_radix(h, 16).ok())
            })
            .collect();
        if raw.len() >= 27 {
            rec[0] = raw[0];
            rec[24..26].copy_from_slice(&raw[1..3]);
            rec[4..8].copy_from_slice(&raw[3..7]);
            rec[8..24].copy_from_slice(&raw[7..23]);
            rec[28..32].copy_from_slice(&raw[23..27]);
        } else if let Some(IpFacts::V4 { address, port }) = e.endpoint.ip {
            rec[0] = 4;
            rec[4..8].copy_from_slice(&address);
            rec[24..26].copy_from_slice(&port.to_be_bytes());
        }
        let put_text = |rec: &mut [u8], at: usize, cap: usize, value: &[u8]| {
            let n = value.len().min(cap - 1);
            rec[at..at + n].copy_from_slice(&value[..n]);
        };
        put_text(rec, 32, 80, &e.hostname);
        put_text(rec, 112, 32, &e.mapname);
        put_text(rec, 144, 32, &e.game);
        for (at, v) in [
            (176, e.net_type),
            (180, e.game_type),
            (184, e.clients),
            (188, e.max_clients),
            (192, e.min_ping),
            (196, e.max_ping),
            (200, e.ping_ms),
            (204, e.visible as i32),
            (208, e.punkbuster),
            (212, e.human_players),
            (216, e.need_pass),
        ] {
            rec[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
    };
    for (i, e) in global.iter().take(CACHE_GLOBAL).enumerate() {
        write(&mut bytes, i, e);
    }
    for (i, e) in favorites.iter().take(CACHE_FAVORITE).enumerate() {
        write(&mut bytes, CACHE_GLOBAL + i, e);
    }
    cache_file(1, &mut bytes);
}

fn fields(text:&[u8])->Vec<Vec<u8>>{ if text.is_empty(){Vec::new()}else{text.split(|b|*b==0x1f).map(|v|v.to_vec()).collect()} }
fn console_step(line:&[u8])->runtime::client_host::HostStep{ runtime::client_host::HostStep::from(client::Effects{effects:alloc::vec![client::Effect::Console{line:line.to_vec(),developer:false}],step:Some(client::Step::Done)}) }
fn list_of(n:i32)->client::BrowserList{ match n{0=>client::BrowserList::Local,3=>client::BrowserList::Favorites,_=>client::BrowserList::Global} }

/// Command entry: kind mirrors cl_rust.h; argv fields separated 0x1f.
/// # Safety
/// Shim-only entry; text readable for len.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_client_command(e: *mut crate::console::Engine, kind: i32, text: *const u8, len: i32, out: *mut CAnswer) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CLIENT_COMMAND);
    let Some(c)=client(e) else { return no_client(out); };
    refresh_settings(&mut c.host);
    let text=unsafe{bytes(text,len)}.to_vec(); let argv=fields(&text); let now=c.host.core.realtime_ms; let paks=pak_facts();
    let mut value=0; let mut answer_text=Vec::new();
    let step=match kind{
        1=>{ // connect [-4|-6] server (cl_main.c:1709)
            if argv.len()<2 || argv.len()>3 { console_step(b"usage: connect [-4|-6] server\n") }
            else {
                let mut prefix=Vec::new();
                let (family,server)=if argv.len()==3{
                    if argv[1]==b"-4"{(4,argv[2].clone())}else if argv[1]==b"-6"{(6,argv[2].clone())}else{
                        prefix.push(client::Effect::Console{line:b"warning: only -4 or -6 as address type understood.\n".to_vec(),developer:false});
                        (0,argv[2].clone())
                    }
                } else {(0,argv[1].clone())};
                // Save reconnect args before resolve (cl_main.c:1736).
                c.host.core.reconnect_args=argv[1..].iter().enumerate().flat_map(|(i,a)|{let mut v=if i>0{vec![b' ']}else{vec![]};v.extend_from_slice(a);v}).collect();
                // C rand order (cl_main.c:1540-1558,1743,1778):
                // MOTD challenge drawn only inside CL_RequestMotd
                // after MOTD resolve succeeds and cl_motd is on;
                // client challenge only for non-local server after
                // server resolve succeeds.
                if c.host.core.settings.motd_enabled {
                    let name=c.host.core.settings.motd_name.clone();
                    match c.host.transport.resolve_family(&name,4,27951) {
                        Ok(facts)=>{
                            c.host.core.settings.motd_facts=Some(facts);
                            c.host.core.settings.motd_resolve_failed=false;
                            c.host.core.settings.motd_challenge=cvar(b"__challenge");
                        }
                        Err(_)=>{
                            // No stale facts/challenge, no retry
                            // send (cl_main.c:1540-1558).
                            c.host.core.settings.motd_facts=None;
                            c.host.core.settings.motd_endpoint=None;
                            c.host.core.settings.motd_resolve_failed=true;
                            c.host.core.settings.motd_challenge.clear();
                        }
                    }
                }
                c.host.core.settings.server_name=server.clone();
                let mut step=match c.host.transport.resolve_family(&server,family,27960){
                    Ok(facts)=>{ value=1; answer_text=facts.display.clone(); if facts.locality!=Locality::Local { c.host.core.settings.client_challenge=cvar_i(b"__challenge_i",0); } c.host.connect_to(facts,now) }
                    Err(_)=>c.host.connect_failed()
                };
                if !prefix.is_empty(){
                    let mut effects=prefix;
                    if step.actions.is_empty(){effects.extend(step.effects.effects.clone());step.effects.effects=effects;}
                    else{step.actions.insert(0,HostAction::Effect(effects.remove(0)));}
                }
                step
            }
        }
        2=>{ // disconnect [showMainMenu in text]
            let show=text!=b"0"; c.host.drop_to_menu(show)
        }
        3=>runtime::client_host::HostStep::default(), // reconnect reruns connect via shim (kind 27 args)
        4=>c.host.local_servers_scan(),
        5=>{ // globalservers <master> <protocol> [keywords]
            if argv.len()<3 { console_step(b"usage: globalservers <master# 0-5> <protocol> [keywords]\n") }
            else { let master=core::str::from_utf8(&argv[1]).ok().and_then(|v|v.parse().ok()).unwrap_or(-1);
                   let kw:Vec<&[u8]>=argv[3..].iter().map(|v|v.as_slice()).collect();
                   c.host.global_servers_request(master,&argv[2],&kw) }
        }
        6=>{ // rcon: text is Cmd_Cmd()+5 original spacing.
            // Disconnected: resolve rconAddress per use; failure
            // still sends to the bad address and records it
            // (cl_main.c:1901-1908), modeled as endpoint 0.
            let connected=matches!(c.host.core.state,client::SessionState::Connected|client::SessionState::Loading|client::SessionState::Primed|client::SessionState::Active);
            if !connected && !c.host.core.settings.rcon_password.is_empty() && !c.host.core.settings.rcon_address.is_empty() {
                let addr=c.host.core.settings.rcon_address.clone();
                c.host.core.settings.rcon_endpoint=Some(match c.host.transport.resolve_family(&addr,0,27960){Ok(f)=>f.id,Err(_)=>EndpointId(0)});
            }
            c.host.rcon(&text)
        }
        7=>c.host.start_record(if text.is_empty(){None}else{Some(&text)},&paks),
        8=>c.host.stop_record(),
        9=>{ // demo name 0x1f protocol
            let name=argv.get(0).cloned().unwrap_or_default();
            let protocol=argv.get(1).and_then(|v|core::str::from_utf8(v).ok()).and_then(|v|v.parse().ok()).unwrap_or(c.host.core.settings.protocol);
            if c.host.core.demo_playing && c.host.core.demo_name == name {
                // Second call after shim primed feed (CL_PlayDemo_f
                // resets firstDemoFrameSkipped after the loop): the
                // domain first-frame skip already happened in load.
                c.host.core.first_demo_frame_skipped = true;
                runtime::client_host::HostStep::default()
            } else {
                runtime::client_host::HostStep::from(c.host.core.start_demo_playback(&name,true,protocol))
            }
        }
        10=>c.host.drop_to_menu(true),
        11=>{ if let Ok(facts)=c.host.transport.resolve_family(b"localhost",0,27960){c.host.core.server=Some(facts.id);c.host.core.server_facts=Some(facts);c.host.core.settings.server_name=b"localhost".to_vec();} c.host.map_loading(&text,now) }
        12=>c.host.vid_restart_begin(),
        13=>c.host.snd_restart_begin(),
        14=>{ // input name 0x1f key 0x1f time
            let name=argv.get(0).cloned().unwrap_or_default();
            let key=argv.get(1).and_then(|v|core::str::from_utf8(v).ok()).and_then(|v|v.parse::<i32>().ok());
            let time=argv.get(2).and_then(|v|core::str::from_utf8(v).ok()).and_then(|v|v.parse::<u32>().ok()).unwrap_or(0);
            runtime::client_host::HostStep::from(c.host.core.input_command(&name,key,time))
        }
        15=>runtime::client_host::HostStep::from(c.host.core.add_reliable_command(&text,false)),
        16=>{ // ping [-4|-6] server
            if argv.len()<2||argv.len()>3{console_step(b"usage: ping [-4|-6] server\n")}
            else{let(family,server)=if argv.len()==3{if argv[1]==b"-4"{(4,argv[2].clone())}else if argv[1]==b"-6"{(6,argv[2].clone())}else{(0,argv[2].clone())}}else{(0,argv[1].clone())};
                match c.host.transport.resolve_family(&server,family,27960){Ok(facts)=>c.host.ping_facts(facts,now),Err(_)=>console_step(b"Bad server address\n")}}
        }
        17=>{ // serverstatus [-4|-6] [server]
            let target=if argv.len()>=2{
                let(family,server)=if argv.len()==3{if argv[1]==b"-4"{(4,argv[2].clone())}else if argv[1]==b"-6"{(6,argv[2].clone())}else{(0,argv[2].clone())}}else{(0,argv[1].clone())};
                c.host.transport.resolve_family(&server,family,27960).ok()
            } else if c.host.core.state==client::SessionState::Active && !c.host.core.demo_playing { c.host.core.server_facts.clone() } else {None};
            match target{Some(facts)=>runtime::client_host::HostStep::from(c.host.core.request_status_facts(facts,now)),None=>console_step(b"usage: serverstatus [-4|-6] server\n")}
        }
        18=>{ // browser op fields
            let op=argv.get(0).map(|v|v.as_slice()).unwrap_or(b"");
            let arg=|i:usize|argv.get(i).and_then(|v|core::str::from_utf8(v).ok()).and_then(|v|v.parse::<i32>().ok()).unwrap_or(0);
            let mut step=runtime::client_host::HostStep::default();
            match op{
                b"add"=>{let list=list_of(arg(1));let name=argv.get(2).cloned().unwrap_or_default();let addr=argv.get(3).cloned().unwrap_or_default();
                    value=match c.host.transport.resolve_family(&addr,0,27960){Ok(facts)=>c.host.add_server(list,&name,facts),Err(_)=>-1};}
                b"remove"=>{let list=list_of(arg(1));let addr=argv.get(2).cloned().unwrap_or_default();if let Ok(facts)=c.host.transport.resolve_family(&addr,0,27960){c.host.remove_server(list,&facts);}}
                b"count"=>value=c.host.core.browser_count(list_of(arg(1))),
                b"pingqueue"=>value=c.host.core.ping_queue_count(),
                b"clearping"=>c.host.core.clear_ping(arg(1)),
                b"getping"=>{let(display,time)=c.host.core.get_ping(arg(1),now);answer_text=display;value=time;}
                b"getpinginfo"=>answer_text=c.host.core.get_ping_info(arg(1)),
                b"visible"=>value=c.host.core.server_visible(list_of(arg(1)),arg(2)) as i32,
                b"mark"=>c.host.core.mark_server_visible(list_of(arg(1)),arg(2),arg(3)!=0),
                b"serverping"=>value=c.host.core.server_ping(list_of(arg(1)),arg(2)),
                b"compare"=>value=c.host.core.compare_servers(list_of(arg(1)),arg(2),arg(3),arg(4),arg(5)),
                b"resetpings"=>c.host.core.reset_pings(list_of(arg(1))),
                b"updatevisible"=>{let(status,s)=c.host.update_visible_pings(list_of(arg(1)),now);value=status as i32;step=s;}
                b"refreshfav"=>{let(status,s)=c.host.refresh_favorites(now);value=status as i32;step=s;}
                b"status"=>{ // addr 0x1f has_text
                    let addr=argv.get(1).cloned().unwrap_or_default();
                    if addr.is_empty(){c.host.core.reset_status_requests();value=0;}
                    else if let Ok(facts)=c.host.transport.resolve_family(&addr,0,27960){
                        if arg(2)==0{c.host.core.reset_status_request(&facts);value=0;}
                        else{let(ok,text,s)=c.host.poll_status_facts(facts,now);value=ok as i32;answer_text=text;step=s;}
                    }
                }
                b"address"=>{let entries=c.host.browser_entries(list_of(arg(1)));if let Some(e)=entries.get(arg(2) as usize){answer_text=e.endpoint.display.clone();value=1;}}
                b"info"=>{let entries=c.host.browser_entries(list_of(arg(1)));if let Some(e)=entries.get(arg(2) as usize){answer_text=format!("\\hostname\\{}\\mapname\\{}\\clients\\{}\\sv_maxclients\\{}\\ping\\{}\\minping\\{}\\maxping\\{}\\game\\{}\\gametype\\{}\\nettype\\{}\\addr\\{}\\punkbuster\\{}\\g_needpass\\{}\\g_humanplayers\\{}",alloc::string::String::from_utf8_lossy(&e.hostname),alloc::string::String::from_utf8_lossy(&e.mapname),e.clients,e.max_clients,e.ping_ms,e.min_ping,e.max_ping,alloc::string::String::from_utf8_lossy(&e.game),e.game_type,e.net_type,alloc::string::String::from_utf8_lossy(&e.endpoint.display),e.punkbuster,e.need_pass,e.human_players).into_bytes();value=1;}}
                _=>{}
            }
            step
        }
        19=>{ // gamecommand argv: set fresh argv only; shim calls retained
            c.host.core.set_command_argv(argv); runtime::client_host::HostStep::default()
        }
        20=>{ // browser seed: length-prefixed fields per entry,
            // list,hostname,map,game,clients,max,ping,gametype,
            // nettype,min,max,addr,pb,need,human,visible
            if c.browser_seeded {
                // Rust browser state is authoritative after first
                // seed; a cache reload must not wipe discovered
                // globals or unsaved favorite adds.
                runtime::client_host::HostStep::default()
            } else {
            let mut global=Vec::new();let mut favorites=Vec::new();
            let mut rest=&text[..];
            while !rest.is_empty() {
                let mut f:Vec<Vec<u8>>=Vec::new();
                for _ in 0..17 {
                    let Some(colon)=rest.iter().position(|b|*b==b':') else{break;};
                    let Ok(n)=core::str::from_utf8(&rest[..colon]).unwrap_or("").parse::<usize>() else{break;};
                    let start=colon+1; if start+n>rest.len(){break;}
                    f.push(rest[start..start+n].to_vec()); rest=&rest[start+n..];
                }
                if f.len()<16{break;}
                let addr=f[11].clone();
                let facts=match c.host.transport.resolve_family(&addr,0,27960){
                    Ok(facts)=>facts,
                    // Keep unresolvable cached entries visible with
                    // display identity instead of dropping them and
                    // mirroring the loss over the retained cache.
                    Err(_)=>EndpointFacts{id:EndpointId(0),display:addr.clone(),locality:Locality::Unknown,ip:None},
                };
                let mut e=client::BrowserEntry::new(facts);
                e.hostname=f[1].clone();e.mapname=f[2].clone();e.game=f[3].clone();
                let pi=|i:usize|core::str::from_utf8(&f[i]).ok().and_then(|v|v.parse().ok()).unwrap_or(0);
                e.clients=pi(4);e.max_clients=pi(5);e.ping_ms=pi(6);e.game_type=pi(7);e.net_type=pi(8);e.min_ping=pi(9);e.max_ping=pi(10);e.punkbuster=pi(12);e.need_pass=pi(13);e.human_players=pi(14);e.visible=pi(15)!=0;e.raw_adr=f[16].clone();
                if f[0]==b"3"{e.favorite=true;favorites.push(e);}else{global.push(e);}
            }
            c.host.seed_browser_cache(global,favorites); c.browser_seeded=true; c.mirrored_browser.clear(); c.mirrored_browser_generation=u64::MAX;
            runtime::client_host::HostStep::default()
            }
        }
        21=>match c.host.update_screen(){Ok(s)=>s,Err(f)=>c.host.error_drop(match &f{Fault::Drop(m)|Fault::Fatal(m)=>m.as_bytes()})},
        22=>c.host.next_demo(),
        23=>c.host.start_demo_loop(),
        24=>c.host.init_downloads(&paks),
        25=>c.host.next_download(&paks),
        27=>{ answer_text=c.host.core.reconnect_args.clone(); value=!answer_text.is_empty() as i32; runtime::client_host::HostStep::default() }
        #[cfg(feature = "cbot")]
        28=>{ // cbot inject (profiling only): fields has,pitch,yaw,roll,buttons,weapon,forward,right,up
            let num=|i:usize| argv.get(i).and_then(|v| core::str::from_utf8(v).ok()).and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0);
            if num(0)!=0.0 {
                c.host.queue_injected_usercmd(Some(client::InjectedCmd{
                    view_angles:[num(1),num(2),num(3)],
                    buttons:num(4) as u32,
                    weapon:num(5) as u8,
                    forward:num(6) as i8,
                    right:num(7) as i8,
                    up:num(8) as i8,
                }));
            } else {
                c.host.queue_injected_usercmd(None);
            }
            runtime::client_host::HostStep::default()
        }
        26=>{ // file create failed: domain state decides leg, not
            // a path substring (record names are user-chosen)
            if !c.host.core.download_temp_name.is_empty() && text==c.host.core.download_temp_name {
                c.host.download_create_failed(&paks)
            } else { c.host.demo_create_failed() }
        }

        29=>{ // console print: text, argv0 width argv1 now argv2 developer
            let width=argv.get(1).and_then(|v|core::str::from_utf8(v).ok()).and_then(|v|v.parse().ok()).unwrap_or(78);
            let when=argv.get(2).and_then(|v|core::str::from_utf8(v).ok()).and_then(|v|v.parse().ok()).unwrap_or(now);
            c.console_width=width;
            if !c.history_loaded {
                c.history_loaded=true;
                if let Some(bytes)=read_file("q3history") { c.host.console.load_history_file(&bytes); }
            }
            let line=alloc::string::String::from_utf8_lossy(argv.get(0).map(|v|v.as_slice()).unwrap_or(b"")).into_owned();
            c.host.console.print(&line, when, width.max(1) as usize);
            runtime::client_host::HostStep::default()
        }
        30=>{ // console key/char: key, ch, ctrl, shift, clipboard
            let arg=|i:usize|argv.get(i).and_then(|v|core::str::from_utf8(v).ok()).and_then(|v|v.parse::<i32>().ok()).unwrap_or(0);
            let facts=ConsoleFacts{ctrl:arg(2)!=0,shift:arg(3)!=0,clipboard:argv.get(4).map(|v|alloc::string::String::from_utf8_lossy(v).into_owned()),disconnected:matches!(c.host.core.state,client::SessionState::Disconnected),active:matches!(c.host.core.state,client::SessionState::Active),now_ms:now};
            let ch=if arg(1)>0{char::from_u32(arg(1) as u32)}else{None};
            let effects=c.host.console.key_facts(arg(0),ch,true,&facts);
            c.console_effects_step(effects)
        }
        31=>{ // console char event
            let arg=|i:usize|argv.get(i).and_then(|v|core::str::from_utf8(v).ok()).and_then(|v|v.parse::<i32>().ok()).unwrap_or(0);
            let facts=ConsoleFacts{ctrl:arg(1)!=0,shift:arg(2)!=0,clipboard:argv.get(3).map(|v|alloc::string::String::from_utf8_lossy(v).into_owned()),disconnected:matches!(c.host.core.state,client::SessionState::Disconnected),active:matches!(c.host.core.state,client::SessionState::Active),now_ms:now};
            match char::from_u32(arg(0) as u32){Some(ch)=>{let effects=c.host.console.char_event(ch,&facts);c.console_effects_step(effects)}None=>runtime::client_host::HostStep::default()}
        }
        32=>{ // toggleconsole: argv0 disconnected
            let disconnected=argv.get(0).map(|v|v.as_slice())==Some(b"1".as_slice());
            let effect=c.host.console.toggle_console(disconnected);
            c.console_effects_step(alloc::vec![effect])
        }
        33=>{ // messagemode: team, target (-1 none)
            let arg=|i:usize|argv.get(i).and_then(|v|core::str::from_utf8(v).ok()).and_then(|v|v.parse::<i32>().ok()).unwrap_or(0);
            let target=if arg(1)>=0{Some(arg(1))}else{None};
            let effect=c.host.console.toggle_chat(arg(0)!=0,target);
            c.console_effects_step(alloc::vec![effect])
        }
        34=>{ c.host.console.clear(); runtime::client_host::HostStep::default() }
        35=>{ answer_text=c.host.console.dump().into_bytes(); value=answer_text.len() as i32; runtime::client_host::HostStep::default() }
        36=>{ // console draw data: rows, now; length-prefixed lines
            let arg=|i:usize|argv.get(i).and_then(|v|core::str::from_utf8(v).ok()).and_then(|v|v.parse::<i32>().ok()).unwrap_or(0);
            let draw=c.host.console.draw(arg(0).max(0) as usize,arg(1));
            let mut out=Vec::new();
            let push_line=|out:&mut Vec<u8>,text:&str|{out.extend_from_slice(format!("{}:",text.len()).as_bytes());out.extend_from_slice(text.as_bytes());};
            out.extend_from_slice(format!("{}:{}:{}:{}:{}:{}:{}:{}:{}:",draw.lines.len(),draw.notify.len(),draw.field_cursor,draw.field_scroll,draw.chat_cursor,draw.chat_scroll,draw.chat_team as i32,draw.backscrolled as i32,draw.width).as_bytes());
            push_line(&mut out,&draw.field); push_line(&mut out,&draw.chat);
            for line in &draw.lines{push_line(&mut out,&line.text);}
            for line in &draw.notify{push_line(&mut out,&line.text);}
            answer_text=out; value=1; runtime::client_host::HostStep::default()
        }
        37=>{ // cinematic play: name, x,y,w,h,bits
            let arg=|i:usize|argv.get(i).and_then(|v|core::str::from_utf8(v).ok()).and_then(|v|v.parse::<i32>().ok()).unwrap_or(0);
            let name=alloc::string::String::from_utf8_lossy(argv.get(0).map(|v|v.as_slice()).unwrap_or(b"")).into_owned();
            let load_name=runtime::cinematics::Cinematics::normalized_name(&name);
            let bytes=read_file(&load_name).or_else(||read_file(&name));
            value=match bytes{Some(bytes)=>c.host.cinematics.play(&name,arg(5),bytes),None=>-1};
            if value>=0{
                c.host.cinematics.set_extents(value,arg(1),arg(2),arg(3),arg(4));
                if c.host.cinematics.is_system(value){c.system_cin=value;}
                if let Ok(i)=usize::try_from(value){if i<16{c.cin_frames[i]=None;c.playonwalls[i]=if c.host.cinematics.is_system(value){1}else{cvar_i(b"cl_inGameVideo",1)};}}
                let requests=c.host.cinematics.run(value,now).1;
                c.settle_cin(requests);
            }
            runtime::client_host::HostStep::default()
        }
        38=>{ // cinematic run handle (-1 system)
            let handle=argv.get(0).and_then(|v|core::str::from_utf8(v).ok()).and_then(|v|v.parse().ok()).unwrap_or(-1);
            let handle=if handle<0{c.system_cin}else{handle};
            if handle>=0 && !(c.host.cinematics.is_system(handle) && cvar_i(b"__ca_cinematic",0)==0){
                let (status,requests)=c.host.cinematics.run(handle,now);
                value=status as i32; c.settle_cin(requests);
            } else { value=CinStatus::Eof as i32; }
            runtime::client_host::HostStep::default()
        }
        39=>{ // cinematic stop handle (-1 system)
            let handle=argv.get(0).and_then(|v|core::str::from_utf8(v).ok()).and_then(|v|v.parse().ok()).unwrap_or(-1);
            let handle=if handle<0{c.system_cin}else{handle};
            if handle>=0 && !(c.host.cinematics.is_system(handle) && cvar_i(b"__ca_cinematic",0)==0){
                let (status,requests)=c.host.cinematics.stop(handle);
                value=status as i32; c.settle_cin(requests);
            } else { value=CinStatus::Eof as i32; }
            runtime::client_host::HostStep::default()
        }
        40=>{ // cinematic draw handle (-1 system)
            let handle=argv.get(0).and_then(|v|core::str::from_utf8(v).ok()).and_then(|v|v.parse().ok()).unwrap_or(-1);
            let handle=if handle<0{c.system_cin}else{handle};
            if handle>=0{c.cin_draw(handle);}
            runtime::client_host::HostStep::default()
        }
        41=>{ // cinematic upload handle
            let handle=argv.get(0).and_then(|v|core::str::from_utf8(v).ok()).and_then(|v|v.parse().ok()).unwrap_or(-1);
            if handle>=0{
                if c.host.cinematics.status(handle)==CinStatus::Play{
                    let requests=c.host.cinematics.run(handle,now).1;
                    c.settle_cin(requests);
                }
                c.cin_upload(handle);
            }
            runtime::client_host::HostStep::default()
        }
        42=>{ // close all cinematics
            let requests=c.host.cinematics.close_all();
            c.settle_cin(requests);
            runtime::client_host::HostStep::default()
        }
        43=>{ // cinematic status
            let handle=argv.get(0).and_then(|v|core::str::from_utf8(v).ok()).and_then(|v|v.parse().ok()).unwrap_or(-1);
            value=c.host.cinematics.status(handle) as i32;
            runtime::client_host::HostStep::default()
        }
        44=>{ // console close
            let effect=c.host.console.close();
            c.console_effects_step(alloc::vec![effect])
        }
        45=>{ // console resize width
            let width=argv.get(0).and_then(|v|core::str::from_utf8(v).ok()).and_then(|v|v.parse::<i32>().ok()).unwrap_or(78);
            c.console_width=width;
            c.host.console.resize(width.max(1) as usize);
            runtime::client_host::HostStep::default()
        }
        46=>{ // set console field (completion sync)
            c.host.console.set_field_text(&alloc::string::String::from_utf8_lossy(&text));
            runtime::client_host::HostStep::default()
        }
        47=>{ c.host.console.clear_notify(); runtime::client_host::HostStep::default() }
        48=>{ // cinematic set extents: handle, x, y, w, h
            let arg=|i:usize|argv.get(i).and_then(|v|core::str::from_utf8(v).ok()).and_then(|v|v.parse::<i32>().ok()).unwrap_or(0);
            c.host.cinematics.set_extents(arg(0),arg(1),arg(2),arg(3),arg(4));
            runtime::client_host::HostStep::default()
        }
        49=>{ // cinematic set looping: handle, loop
            let arg=|i:usize|argv.get(i).and_then(|v|core::str::from_utf8(v).ok()).and_then(|v|v.parse::<i32>().ok()).unwrap_or(0);
            c.host.cinematics.set_looping(arg(0),arg(1)!=0);
            runtime::client_host::HostStep::default()
        }
        50=>{ // UI load: text in_game_load; reads vm/ui.qvm,
            // API version check and UI_INIT in CL_InitUI order.
            let in_game=text==b"1";
            match read_file("vm/ui.qvm") {
                Some(image)=>{
                    match c.host.load_ui(&image) {
                        Ok(())=>{
                            { let data=c.host.ui_guest_data(); unsafe { idt3_c_client_ui_transcript(0,0,core::ptr::null(),0,image.len() as i32,data.as_ptr() as *mut u8,(data.len() as u32).wrapping_sub(1)); } }
                            let mut loader=FileLoader;
                            let frame=FrameArgs{now_ms:now,..FrameArgs::default()};
                            match c.host.call_ui(UiCall::GetApiVersion,&mut loader,frame) {
                                Ok((v,_,_,_,_)) if v==4||v==6=>{
                                    value=1;
                                    match c.host.call_ui(UiCall::Init{in_game_load:in_game},&mut loader,frame) {
                                        Ok((_,effects,requests,cin_requests,cin_draws))=>{
                                            c.settle_cin(cin_requests);
                                            for h in cin_draws{c.cin_draw(h);}
                                            let actions:Vec<HostAction>=effects.into_iter().map(HostAction::Effect).collect();
                                            runtime::client_host::HostStep{effects:client::Effects::default(),requests,actions}
                                        }
                                        Err(f)=>{ set_pending(1,match &f{Fault::Drop(m)|Fault::Fatal(m)=>m.as_bytes()}); c.host.unload_ui(); value=0; runtime::client_host::HostStep::default() }
                                    }
                                }
                                Ok((v,_,_,_,_))=>{ c.host.unload_ui(); answer_text=format!("{v}").into_bytes(); value=-1; runtime::client_host::HostStep::default() }
                                Err(f)=>{ set_pending(1,match &f{Fault::Drop(m)|Fault::Fatal(m)=>m.as_bytes()}); c.host.unload_ui(); runtime::client_host::HostStep::default() }
                            }
                        }
                        Err(f)=>{ set_pending(2,match &f{Fault::Drop(m)|Fault::Fatal(m)=>m.as_bytes()}); runtime::client_host::HostStep::default() }
                    }
                }
                None=>{ set_pending(2,b"VM_Create on UI failed"); runtime::client_host::HostStep::default() }
            }
        }
        51=>{ // UI call: export, a, b fields
            let arg=|i:usize|argv.get(i).and_then(|v|core::str::from_utf8(v).ok()).and_then(|v|v.parse::<i32>().ok()).unwrap_or(0);
            if !c.host.ui_loaded() { runtime::client_host::HostStep::default() }
            else {
                let call=match arg(0){
                    0=>UiCall::GetApiVersion,
                    1=>UiCall::Init{in_game_load:arg(1)!=0},
                    2=>UiCall::Shutdown,
                    3=>UiCall::KeyEvent{key:arg(1),down:arg(2)!=0},
                    4=>UiCall::MouseEvent{dx:arg(1),dy:arg(2)},
                    5=>UiCall::Refresh{time_ms:arg(1)},
                    6=>UiCall::IsFullscreen,
                    7=>UiCall::SetActiveMenu{menu:arg(1)},
                    8=>UiCall::ConsoleCommand{real_time_ms:arg(1)},
                    9=>UiCall::DrawConnectScreen{overlay:arg(1)!=0},
                    _=>UiCall::HasUniqueCdKey,
                };
                let mut loader=FileLoader;
                let frame=FrameArgs{now_ms:now,..FrameArgs::default()};
                match c.host.call_ui(call,&mut loader,frame){
                    Ok((v,effects,requests,cin_requests,cin_draws))=>{
                        value=v;
                        c.settle_cin(cin_requests);
                        for h in cin_draws{c.cin_draw(h);}
                        if c.host.cinematics.is_system(v) && arg(0)==3 { }
                        let actions:Vec<HostAction>=effects.into_iter().map(HostAction::Effect).collect();
                        runtime::client_host::HostStep{effects:client::Effects::default(),requests,actions}
                    }
                    Err(f)=>{ set_pending(1,match &f{Fault::Drop(m)|Fault::Fatal(m)=>m.as_bytes()}); runtime::client_host::HostStep::default() }
                }
            }
        }
        52=>{ // UI unload after shutdown call in shim order
            { let data=c.host.ui_guest_data(); unsafe { idt3_c_client_ui_transcript(5,0,core::ptr::null(),0,0,data.as_ptr() as *mut u8,(data.len() as u32).wrapping_sub(1)); } }
            c.host.unload_ui(); runtime::client_host::HostStep::default()
        }
        53=>{ value=c.host.ui_loaded() as i32; runtime::client_host::HostStep::default() }
        54=>{ seed_browser_cache(c); runtime::client_host::HostStep::default() }
        55=>{ // key state: op, key, binding fields; Rust is owner,
              // retained keys[] mirrors for trap readers until deletion.
            let op=argv.get(0).map(|v|v.as_slice()).unwrap_or(b"");
            let key=argv.get(1).and_then(|v|core::str::from_utf8(v).ok()).and_then(|v|v.parse::<i32>().ok()).unwrap_or(-1);
            match op {
                b"set"=>c.host.set_binding(key, argv.get(2).map(|v|v.as_slice()).unwrap_or(b"")),
                b"get"=>{answer_text=c.host.binding(key).to_vec(); value=answer_text.len() as i32;}
                b"isdown"=>value=c.host.key_is_down(key) as i32,
                b"getkey"=>value=c.host.key_for_binding(argv.get(2).map(|v|v.as_slice()).unwrap_or(b"")),
                b"unbindall"=>c.host.unbind_all(),
                b"bindlist"=>{answer_text=c.host.bind_list(); value=answer_text.len() as i32;}
                b"write"=>{answer_text=c.host.write_bindings(); value=answer_text.len() as i32;}
                b"catcher"=>value=c.host.key_catcher(),
                b"seed"=>{ // retained bindings transfer ownership at init:
                           // records key 0x1f binding, separated 0x1e.
                    for rec in text.split(|b|*b==0x1e) {
                        let f=fields(rec);
                        if f.len()>=2 { if let Ok(k)=core::str::from_utf8(&f[0]).unwrap_or("").parse::<i32>() { c.host.set_binding(k,&f[1]); } }
                    }
                    // Seeded values already sit in the retained
                    // mirror; recording them here keeps the
                    // answer diff from rewriting them (and
                    // tripping the archive flag) at init.
                    c.mirrored_bindings=c.host.core.input.bindings.clone();
                }
                _=>{}
            }
            runtime::client_host::HostStep::default()
        }
        _=>runtime::client_host::HostStep::default(),
    };
    c.answer_value=value; c.answer_text=answer_text; c.answer(step,out);
}

/// # Safety
/// Shim-only entry.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_client_input_event(e: *mut crate::console::Engine, kind: i32, a: i32, b: i32, time_ms: i32, out: *mut CAnswer) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CLIENT_INPUT_EVENT);
    let Some(c)=client(e) else { return no_client(out); };
    refresh_settings(&mut c.host);
    let step=match kind{1=>c.host.key_event(a,b!=0,time_ms as u32),2=>{c.host.mouse_event(a,b);runtime::client_host::HostStep::default()}3=>c.host.joystick_event(a,b),_=>runtime::client_host::HostStep::default()};
    c.answer(step,out);
}

/// Resume kinds: 0 request done, 9 demo feed, 12 shutdown,
/// 13 loadlevel finish, 14 init downloads, 15 vid finish,
/// 16 download create failed, 17 demo create failed,
/// 18 next download after rename.
/// # Safety
/// Shim-only entry; text readable for len.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_client_request_resume(e: *mut crate::console::Engine, kind: i32, value: i32, text: *const u8, len: i32, out: *mut CAnswer) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CLIENT_REQUEST_RESUME);
    let Some(c)=client(e) else { return no_client(out); };
    if kind==9 {
        refresh_timing_facts(&mut c.host);
    }
    let now=c.host.core.realtime_ms; let paks=pak_facts();
    let step=match kind{
        9=>c.host.feed_demo(unsafe{bytes(text,len)},value!=0,now,&paks),
        12=>c.host.client_shutdown(unsafe{bytes(text,len)},value!=0),
        13=>{ // retained CL_InitCGame done in settle; cp + 3 writes
            c.host.core.finish_cgame_init();
            let mut paks=paks; paks.server_id=c.host.core.server_id;
            let mut effects=c.host.core.send_pure_checksums(&paks);
            for _ in 0..3{effects.effects.extend(c.host.core.write_packet().effects);}
            runtime::client_host::HostStep::from(effects)
        }
        14=>c.host.init_downloads(&paks),
        15=>c.host.vid_restart_finish(value!=0,&paks),
        16=>c.host.download_create_failed(&paks),
        18=>c.host.next_download(&paks),
        19=>{ // vid_restart cgame re-init done; cp via domain pure
            // judgment with real server_id (cl_main.c:2010)
            let mut paks=paks; paks.server_id=c.host.core.server_id;
            runtime::client_host::HostStep::from(c.host.core.send_pure_checksums(&paks))
        }
        17=>c.host.demo_create_failed(),
        _=>c.host.resume(Resume::Done),
    };
    c.answer(step,out);
}

/// Cgame trap entry. Ordered actions ride `out`; shim settles them
/// after this returns and before returning the trap value, so no
/// action is dropped and no retained call runs under a Rust frame
/// except capture-wrapped synchronous service traps. Faults set
/// pending Com_Error; vm_rust.c raises after the trap handler
/// returns and before the guest resumes.
/// # Safety
/// Shim-only entry; args readable for count.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_client_cgame_trap(e: *mut crate::console::Engine, args: *const i32, count: i32, out: *mut CAnswer) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_CLIENT_CGAME_TRAP);
    if args.is_null() || count<=0 { set_pending(1,b"Bad cgame system trap: 0"); no_client(out); return 0; }
    let argv = unsafe { core::slice::from_raw_parts(args, count as usize) };
    let trap_num = argv[0];
    let trap = Trap::new(trap_num, &argv[1..]);
    let mut base:*mut u8=core::ptr::null_mut(); let mut mask:u32=0;
    unsafe{idt3_c_client_cgame_data(&mut base,&mut mask)};
    if base.is_null(){ set_pending(1,format!("Bad cgame system trap: {trap_num}").as_bytes()); no_client(out); return 0; }
    let mut guest=GuestMem{base,mask};
    let Some(c)=client(e) else { set_pending(1,format!("Bad cgame system trap: {}",argv[0]).as_bytes()); no_client(out); return 0; };
    if (74..=78).contains(&argv[0]) {
        // Cgame cinematic traps answer over the Rust player.
        let now = c.host.core.realtime_ms;
        let value = match argv[0] {
            74 => {
                let name = alloc::string::String::from_utf8_lossy(&guest.string(argv[1] as u32)).into_owned();
                let load_name = runtime::cinematics::Cinematics::normalized_name(&name);
                let bytes = read_file(&load_name).or_else(|| read_file(&name));
                let handle = match bytes { Some(bytes) => c.host.cinematics.play(&name, argv[6], bytes), None => -1 };
                if handle >= 0 {
                    c.host.cinematics.set_extents(handle, argv[2], argv[3], argv[4], argv[5]);
                    if c.host.cinematics.is_system(handle) { c.system_cin = handle; }
                    let requests = c.host.cinematics.run(handle, now).1;
                    c.settle_cin(requests);
                }
                handle
            }
            75 => { let (status, requests) = c.host.cinematics.stop(argv[1]); c.settle_cin(requests); status as i32 }
            76 => { let (status, requests) = c.host.cinematics.run(argv[1], now); c.settle_cin(requests); status as i32 }
            77 => { c.cin_draw(argv[1]); 0 }
            _ => { c.host.cinematics.set_extents(argv[1], argv[2], argv[3], argv[4], argv[5]); 0 }
        };
        c.answer(runtime::client_host::HostStep::default(), out);
        return value;
    }
    // Product guest calls are settle/shim retained calls, so traps
    // are external dispatch; sink path remains for crates-native
    // QvmCgame only and is not used by product binder.
    match c.host.dispatch_external_trap(&trap,&mut guest){
        Ok((step,effects,requests,actions))=>{
            match step{
                CgameTrapStep::Answer(v)=>{
                    let all_actions = if effects.is_empty() {
                        actions
                    } else {
                        let mut out_actions: Vec<HostAction> =
                            effects.into_iter().map(HostAction::Effect).collect();
                        out_actions.extend(actions);
                        out_actions
                    };
                    c.answer(runtime::client_host::HostStep{effects:client::Effects::default(),requests,actions:all_actions},out);
                    v
                }
                CgameTrapStep::Nested(call)=>{
                    // Deferred product dispatch queues updatescreen
                    // actions and never returns Nested; this arm is
                    // the non-deferred fallback. Draw export only,
                    // through capture-wrapped service 83.
                    let(export,a,_n)=call.export();
                    if export!=3{ set_pending(1,b"Bad cgame system trap: 17"); no_client(out); return 0; }
                    // Pre-draw actions ride out answer; shim settles
                    // them, then draw action appended by nested_done
                    // would be lost, so perform draw here under
                    // capture and return post actions in out.
                    let value=service(83,a[1],a[0],&[]);
                    let Some(c)=client(e) else {no_client(out);return 0;};
                    match c.host.nested_external_trap(call,Ok(value),&mut guest){
                        Ok((CgameTrapStep::Answer(v),effects2,requests2,actions2))=>{
                            let mut all_requests=requests; all_requests.extend(requests2);
                            let mut all_actions:Vec<HostAction>=effects.into_iter().map(HostAction::Effect).collect();
                            all_actions.extend(actions);
                            all_actions.extend(effects2.into_iter().map(HostAction::Effect));
                            all_actions.extend(actions2);
                            c.answer(runtime::client_host::HostStep{effects:client::Effects::default(),requests:all_requests,actions:all_actions},out);
                            v
                        }
                        Ok(_)=>{no_client(out);0}
                        Err(f)=>{ set_pending(1,match &f{Fault::Drop(m)|Fault::Fatal(m)=>m.as_bytes()}); no_client(out); 0 }
                    }
                }
            }
        }
        Err(f)=>{ set_pending(1,match &f{Fault::Drop(m)|Fault::Fatal(m)=>m.as_bytes()}); no_client(out); 0 }
    }
}

pub fn _unused(_: *mut c_void) {}


/// E4.5 Mumble host values: runtime transform over
/// snapshot origin and view angles. Returns 1 and fills
/// out[9] position, front, top when enabled.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_mumble_values(
    origin: *const f32,
    angles: *const f32,
    scale: f32,
    enabled: i32,
    out: *mut f32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_MUMBLE_VALUES);
    if origin.is_null() || angles.is_null() || out.is_null() || enabled == 0 {
        return 0;
    }
    // SAFETY: Caller provides 3-float origin/angles and 9-float out.
    let origin = unsafe { core::slice::from_raw_parts(origin, 3) };
    let angles = unsafe { core::slice::from_raw_parts(angles, 3) };
    let link = runtime::mumble::MumbleLink { enabled: true, scale };
    let Some(values) = link.values(
        [origin[0], origin[1], origin[2]],
        [angles[0], angles[1], angles[2]],
    ) else {
        return 0;
    };
    let flat = [
        values.avatar_position,
        values.avatar_front,
        values.avatar_top,
    ];
    for (i, part) in flat.iter().enumerate() {
        for (j, v) in part.iter().enumerate() {
            unsafe { *out.add(i * 3 + j) = *v };
        }
    }
    1
}
