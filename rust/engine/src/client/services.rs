//! Platform services the typed client host is composed with, and
//! the ordered step/request values mechanism returns to the app.
//! The app (host-web) implements [`RetainedServices`] over
//! renderer/audio/packs/console. The typed `native_*` methods are
//! the only bodies behind the client capabilities (`state.rs`
//! forwards to them); native games and the cgame+ui adapter's
//! decoded traps both arrive there, so a native registration and a
//! QVM registration are one call (#127 review 1, B1). The trap-
//! shaped methods (`cgame_trap`, `ui_trap`, the guest transcript
//! hooks) serve only the adapter's legacy set and exist only with
//! the `legacy-qvm` feature (#127 review 1, B2).

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::any::Any;

use client::{
    ClientCore, Effect, Effects, LifecycleCall, PakFacts, RedirectTarget, ScreenCall, Step,
};
use contracts::{
    CvarRead, DisplayConfig, Font, ModelHandle, PointLight, SceneEntity, SceneVertex, SceneView,
    ShaderHandle, SkinHandle, SoundHandle, Vec3,
};

#[cfg(feature = "legacy-qvm")]
use crate::guest::{GuestAccess, Trap};
use crate::output::Fault;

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
    /// the named target. Console: 8.1. No client-seat arm exists:
    /// M6.1 deleted that dead scaffolding; seat output rides server
    /// commands.
    RunCommand {
        command: Vec<u8>,
        redirect: RedirectTarget,
        capture: bool,
        execute_now: bool,
        insert: bool,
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
/// Ordered host action for deferred product performance. Binder
/// settle performs these with no Rust frame live; crates-native
/// hosts leave deferral off and services/transport run inline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostAction {
    Effect(Effect),
    Request(Request),
    Screen(client::ScreenCall, FrameArgs),
    DrawCgame {
        stereo: client::StereoFrame,
        server_time_ms: i32,
    },
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostStep {
    pub effects: Effects,
    pub requests: Vec<Request>,
    pub actions: Vec<HostAction>,
}

impl From<Effects> for HostStep {
    fn from(effects: Effects) -> Self {
        Self {
            effects,
            requests: Vec::new(),
            actions: Vec::new(),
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
    /// One legacy-set cgame trap: the families no capability
    /// names (file handles, the guest's map load, the PC parser,
    /// cinematics, entity tokens, module math and memory), by
    /// stock number. Capability families never reach here: the
    /// adapter decodes them onto the contexts. Default is the C
    /// bad-trap drop, so a service that does not implement a trap
    /// fails loudly, never silently.
    #[cfg(feature = "legacy-qvm")]
    fn cgame_trap(&mut self, trap: &Trap, _guest: &mut dyn GuestAccess) -> Result<i32, Fault> {
        Err(Fault::Drop(alloc::format!(
            "Bad cgame system trap: {}",
            trap.number
        )))
    }
    /// One legacy-set UI trap (file handles, clipboard, client
    /// state image, LAN cache, module math and memory). Default is
    /// the C bad-trap drop.
    #[cfg(feature = "legacy-qvm")]
    fn ui_trap(&mut self, trap: &Trap, _guest: &mut dyn GuestAccess) -> Result<i32, Fault> {
        Err(Fault::Drop(alloc::format!(
            "Bad UI system trap: {}",
            trap.number
        )))
    }
    /// The packs in use at this moment, for the pure report
    /// that follows cgame init. Default: the caller's facts
    /// from the last packet stand.
    fn pak_facts(&mut self) -> Option<PakFacts> {
        None
    }
    /// Transcript recorder hooks (qvm-traps): before/after each
    /// guest entry and trap, with guest memory. Entries arrive as
    /// export id/args (the adapter's call enums stay legacy-side);
    /// default inactive.
    #[cfg(feature = "legacy-qvm")]
    fn guest_call_hook(
        &mut self,
        _kind: i32,
        _after: bool,
        _export: (i32, [i32; 3], usize),
        _guest: &dyn GuestAccess,
        _value: i32,
    ) {
    }
    #[cfg(feature = "legacy-qvm")]
    fn guest_trap_hook(
        &mut self,
        _kind: i32,
        _after: bool,
        _trap: &Trap,
        _guest: &dyn GuestAccess,
        _value: i32,
    ) {
    }
    #[cfg(feature = "legacy-qvm")]
    fn guest_load_hook(
        &mut self,
        _kind: i32,
        _guest: &[u8],
        _restart: bool,
        _code_len: i32,
        _stack: i32,
    ) {
    }
    #[cfg(feature = "legacy-qvm")]
    fn guest_free_hook(&mut self, _kind: i32, _guest: &[u8]) {}
    /// One ordered screen call (cl_scrn.c order decided in client
    /// domain). CgameDrawActiveFrame is performed by the host guest
    /// call, never through here.
    fn screen_call(&mut self, _call: ScreenCall, _args: FrameArgs) -> Step {
        Step::Done
    }
    fn ui_is_fullscreen(&mut self) -> bool {
        false
    }
    /// One ordered M6.5 lifecycle/retained call. Owners per
    /// client::LifecycleCall variant (8.1/8.3/8.4/Phase 9).
    fn lifecycle_call(&mut self, _call: &LifecycleCall, _args: FrameArgs) -> Step {
        Step::Done
    }

    /// The app downcasts its concrete services back out (the
    /// composition root owns renderer/packs/audio state the host
    /// only lends). Mirrors `server::Engine::as_any_mut`.
    fn as_any_mut(&mut self) -> &mut dyn Any;
    fn as_any(&self) -> &dyn Any;

    // ---- typed native capability surface ----
    // The bodies behind contracts Assets/Scene/Draw2d/Sound and
    // the cvar/vfs/clock/log capabilities. Defaults answer the
    // no-renderer/no-audio shape (zero handles, dropped
    // submission), as a renderer that never opened does in C
    // before vid init; the product services override them over
    // the same renderer/mixer/pack state the trap methods use.
    fn native_register_model(&mut self, _name: &[u8]) -> ModelHandle {
        ModelHandle(0)
    }
    fn native_register_skin(&mut self, _name: &[u8]) -> SkinHandle {
        SkinHandle(0)
    }
    fn native_register_shader(
        &mut self,
        _name: &[u8],
        _no_mip: bool,
    ) -> Result<ShaderHandle, Fault> {
        Ok(ShaderHandle(0))
    }
    fn native_register_font(&mut self, _name: &[u8], _point_size: i32) -> Option<Font> {
        None
    }
    fn native_register_sound(&mut self, _name: &[u8]) -> SoundHandle {
        SoundHandle(0)
    }
    fn native_model_bounds(&mut self, _model: ModelHandle) -> Option<(Vec3, Vec3)> {
        None
    }
    fn native_tag_transform(
        &mut self,
        _model: ModelHandle,
        _start: i32,
        _end: i32,
        _frac: f32,
        _tag: &[u8],
    ) -> Option<([Vec3; 3], Vec3)> {
        None
    }
    fn native_remap_shader(
        &mut self,
        _old: &[u8],
        _new: &[u8],
        _offset: &[u8],
    ) -> Result<(), Fault> {
        Ok(())
    }
    fn native_load_world(&mut self, _name: &[u8]) -> Result<(), Fault> {
        Ok(())
    }
    fn native_scene_clear(&mut self) {}
    fn native_scene_add_entity(&mut self, _entity: &SceneEntity) {}
    fn native_scene_add_poly(&mut self, _shader: ShaderHandle, _verts: &[SceneVertex]) {}
    fn native_scene_add_light(
        &mut self,
        _origin: Vec3,
        _radius: f32,
        _color: Vec3,
        _additive: bool,
    ) {
    }
    fn native_scene_render(&mut self, _view: &SceneView) -> Result<(), Fault> {
        Ok(())
    }
    fn native_light_for_point(&mut self, _point: Vec3) -> Option<PointLight> {
        None
    }
    /// The collision world [`contracts::ClientCollision`] queries;
    /// `None` (no collision) answers as with no map loaded.
    fn native_clip(&mut self) -> Option<super::ClipWorld<'_>> {
        None
    }
    /// No map loaded answers visible, as `CM_InViewPVS` does.
    fn native_in_pvs(&mut self, _a: Vec3, _b: Vec3) -> bool {
        true
    }
    fn native_set_color(&mut self, _color: Option<[f32; 4]>) {}
    fn native_draw_pic(
        &mut self,
        _x: f32,
        _y: f32,
        _w: f32,
        _h: f32,
        _st: [f32; 4],
        _shader: ShaderHandle,
    ) {
    }
    fn native_display(&self) -> DisplayConfig {
        DisplayConfig {
            width: 0,
            height: 0,
            window_aspect: 0.0,
            display_frequency: 0,
            fullscreen: false,
            stereo_enabled: false,
        }
    }
    fn native_start_sound(
        &mut self,
        _origin: Option<Vec3>,
        _entity: i32,
        _channel: i32,
        _sound: SoundHandle,
    ) {
    }
    fn native_start_local_sound(&mut self, _sound: SoundHandle, _channel: i32) {}
    fn native_clear_looping(&mut self, _kill_all: bool) {}
    fn native_add_looping(
        &mut self,
        _entity: i32,
        _origin: Vec3,
        _velocity: Vec3,
        _sound: SoundHandle,
        _real: bool,
    ) {
    }
    fn native_stop_looping(&mut self, _entity: i32) {}
    fn native_update_entity_position(&mut self, _entity: i32, _origin: Vec3) {}
    fn native_respatialize(&mut self, _entity: i32, _origin: Vec3, _axis: [Vec3; 3]) {}
    fn native_start_background_track(&mut self, _intro: &[u8], _loop_track: &[u8]) {}
    fn native_stop_background_track(&mut self) {}
    /// Synchronous read-only pack/file bytes (the `vfs`
    /// capability and the adapter's module loads).
    fn native_read_file(&mut self, _name: &[u8]) -> Option<Vec<u8>> {
        None
    }
    fn native_list_files(&mut self, _dir: &[u8], _extension: &[u8]) -> Vec<Vec<u8>> {
        Vec::new()
    }
    fn native_clock_ms(&mut self) -> i32 {
        0
    }
    /// Cvar table behind the `cvars` capability: register returns
    /// the handle, read answers (modification count, value,
    /// integer, string) for a handle, `None` for one a
    /// `cvar_restart` cleared, and the stock `Drop` for one out of
    /// range.
    fn native_cvar_register(
        &mut self,
        _name: &[u8],
        _default: &[u8],
        _flags: u32,
    ) -> Result<i32, Fault> {
        Ok(0)
    }
    fn native_cvar_read(&self, _handle: i32) -> Result<Option<CvarRead<'_>>, Fault> {
        Ok(None)
    }
    fn native_cvar_set(&mut self, _name: &[u8], _value: Option<&[u8]>) -> Result<(), Fault> {
        Ok(())
    }
    fn native_cvar_integer(&self, _name: &[u8]) -> i32 {
        0
    }
    fn native_cvar_value(&self, _name: &[u8]) -> f32 {
        0.0
    }
    fn native_cvar_reset(&mut self, _name: &[u8]) {}
    /// `Cvar_InfoString(bit)`.
    fn native_cvar_info(&self, _bit: u32) -> Vec<u8> {
        Vec::new()
    }
    fn native_cvar_string(&self, _name: &[u8]) -> Option<&[u8]> {
        None
    }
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
    (
        "idt3_rs_client_command",
        "8.1 cvars/commands/console/UI/cinematics",
    ),
    ("idt3_rs_client_input_event", "Phase 9 platform input"),
    ("idt3_rs_client_request_resume", "Phase 9 binder deletion"),
    ("idt3_rs_client_cgame_trap", "Phase 9 binder deletion"),
    (
        "idt3_c_client_service",
        "8.1/8.3/8.4/Phase 9 by service code",
    ),
    ("idt3_c_client_send", "Phase 9 binder deletion"),
    ("idt3_c_client_send_dest", "Phase 9 binder deletion"),
    ("idt3_c_client_resolve", "Phase 9 binder deletion"),
    (
        "idt3_c_client_cgame_service_trap",
        "8.1/8.2/Phase 9 by trap",
    ),
    ("idt3_c_client_cgame_data", "Phase 9 binder deletion"),
    (
        "idt3_c_client_cvar",
        "8.1 cvars/commands/console/UI/cinematics",
    ),
    ("idt3_c_client_pak_text", "Phase 9 binder deletion"),
    ("idt3_c_client_now_ms", "Phase 9 binder deletion"),
];

/// No platform services: the host console fallback shape and the
/// engine tests' composition. Every trap drops with the C
/// bad-trap wording (the trait defaults), typed calls answer the
/// no-renderer shape.
#[derive(Default)]
pub struct NoServices;

impl RetainedServices for NoServices {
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
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// No platform input polling.
#[derive(Default)]
pub struct NoInput;

impl InputService for NoInput {
    fn poll(&mut self, _core: &mut client::ClientCore) -> Step {
        Step::Done
    }
}

/// No transport: sends drop, nothing arrives. The engine tests'
/// composition; the product lends its callback transport.
#[derive(Default)]
pub struct NoTransport;

impl netcode::transport::Transport for NoTransport {
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn capabilities(&self) -> netcode::transport::Capabilities {
        netcode::transport::Capabilities {
            max_datagram: 1400,
            broadcast: false,
            multicast: false,
            discovery: false,
            master_server: false,
            authorize_server: false,
            resolve: false,
        }
    }
    fn endpoint_facts(
        &self,
        _id: netcode::transport::EndpointId,
    ) -> Option<netcode::transport::EndpointFacts> {
        None
    }
    fn resolve(
        &mut self,
        _text: &[u8],
    ) -> Result<netcode::transport::EndpointFacts, netcode::transport::ResolveError> {
        Err(netcode::transport::ResolveError::Unsupported)
    }
    fn send(
        &mut self,
        _dst: netcode::transport::Destination,
        _bytes: &[u8],
    ) -> netcode::transport::SendOutcome {
        netcode::transport::SendOutcome::UnknownEndpoint
    }
    fn recv(
        &mut self,
    ) -> Result<Option<netcode::transport::Inbound>, netcode::transport::AdapterError> {
        Ok(None)
    }
}

pub type BoxedServices = Box<dyn RetainedServices>;
