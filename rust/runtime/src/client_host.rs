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
    BrowserEntry, BrowserList, ClientCore, Effect, Effects, InputAction, LifecycleCall, PakFacts,
    RedirectTarget, ScreenCall, ScreenFacts, Step, UserCmd,
};

pub(crate) mod cgame;
pub mod native;
pub mod ui;
use crate::output::Fault;
use crate::server_host::{GuestAccess, Trap};
pub use cgame::{
    CgameCall, CgameEvent, CgameGuest, CgameSink, CgameTrapSink, CgameTrapStep, QvmCgame, trap_name,
};
pub use native::{CgameSlot, NativeCgame, NativeUi, NullCgameHost, NullUiHost, UiSlot};
use netcode::transport::{EndpointFacts, EndpointId, Inbound, SendOutcome, Transport};
pub use ui::{
    QvmUi, UiCall, UiDispatch, UiEvent, UiFileLoader, UiGuest, UiSink, UiTrapGroup, UiTrapRoute,
    UiTrapSink, UiTrapStep, classify as classify_ui_trap, keynum_to_string, ui_trap_name,
};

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
    /// One retained-service cgame trap (cvar/fs/collision/sound/
    /// renderer/cinematic/botlib-PC by number; owners in
    /// docs/architecture.md, Retained services). Domain traps never reach
    /// here. Default is the C bad-trap drop, so a service that does
    /// not implement a trap fails loudly, never silently.
    fn cgame_trap(&mut self, trap: &Trap, _guest: &mut dyn GuestAccess) -> Result<i32, Fault> {
        Err(Fault::Drop(alloc::format!(
            "Bad cgame system trap: {}",
            trap.number
        )))
    }
    /// One retained-service UI trap (cvar/fs/renderer/sound/
    /// browser/misc by number; groups in client_host::ui).
    /// Domain, PC, cinematic, and CD-key traps never reach
    /// here. Default is the C bad-trap drop.
    fn ui_trap(&mut self, trap: &Trap, _guest: &mut dyn GuestAccess) -> Result<i32, Fault> {
        Err(Fault::Drop(alloc::format!(
            "Bad UI system trap: {}",
            trap.number
        )))
    }
    /// Transcript recorder hooks (qvm-traps): before/after
    /// each UI guest entry and trap, with guest memory, so
    /// the product recorder re-roots onto the Rust guest
    /// path. Default inactive.
    fn ui_call_hook(
        &mut self,
        _after: bool,
        _call: ui::UiCall,
        _guest: &dyn GuestAccess,
        _value: i32,
    ) {
    }
    fn ui_trap_hook(&mut self, _after: bool, _trap: &Trap, _guest: &dyn GuestAccess, _value: i32) {}
    fn cgame_call_hook(
        &mut self,
        _after: bool,
        _call: cgame::CgameCall,
        _guest: &dyn GuestAccess,
        _value: i32,
    ) {
    }
    fn cgame_trap_hook(
        &mut self,
        _after: bool,
        _trap: &Trap,
        _guest: &dyn GuestAccess,
        _value: i32,
    ) {
    }
    /// Guest load/free observer (transcript load/free
    /// lines). `kind` is 0 cgame, 1 ui; guest is the
    /// addressable memory after load, before free.
    fn guest_load_hook(
        &mut self,
        _kind: i32,
        _guest: &[u8],
        _restart: bool,
        _code_len: i32,
        _stack: i32,
    ) {
    }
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
    /// Typed service face for native SDK modules (issue
    /// #102): the same subsystems the trap face settles,
    /// at contract granularity, with no guest memory and
    /// no word frame anywhere in the path. Defaults answer
    /// none, false, or empty: a service without a typed
    /// leg says so in its answers, and the composed
    /// `GuestServices` implements the real legs over the
    /// renderer, mixer, collision space, files, and cvar
    /// store. Handles are the renderer's and mixer's own
    /// numbers, the same values the trap face returns.
    fn typed_milliseconds(&mut self) -> i32 {
        0
    }
    fn typed_cvar_register(
        &mut self,
        _name: &str,
        default: &str,
        _flags: u32,
    ) -> sdk_types::CvarValue {
        sdk_types::CvarValue {
            value: 0.0,
            integer: 0,
            string: alloc::string::String::from(default),
        }
    }
    fn typed_cvar_update(&mut self, _name: &str) -> sdk_types::CvarValue {
        sdk_types::CvarValue::default()
    }
    fn typed_cvar_set(&mut self, _name: &str, _value: &str) {}
    fn typed_cvar_string(&mut self, _name: &str) -> alloc::string::String {
        alloc::string::String::new()
    }
    fn typed_cvar_value(&mut self, _name: &str) -> f32 {
        0.0
    }
    fn typed_cvar_reset(&mut self, _name: &str) {}
    fn typed_cvar_create(&mut self, _name: &str, _value: &str, _flags: u32) {}
    fn typed_cvar_info_string(&mut self, _flags: u32) -> alloc::string::String {
        alloc::string::String::new()
    }
    fn typed_read_file(&mut self, _name: &str) -> Option<Vec<u8>> {
        None
    }
    fn typed_write_file(&mut self, _name: &str, _bytes: &[u8]) -> bool {
        false
    }
    fn typed_file_list(
        &mut self,
        _directory: &str,
        _extension: &str,
    ) -> Vec<alloc::string::String> {
        Vec::new()
    }
    fn typed_register_model(&mut self, _name: &str) -> sdk_types::ModelHandle {
        sdk_types::ModelHandle::default()
    }
    fn typed_register_skin(&mut self, _name: &str) -> sdk_types::SkinHandle {
        sdk_types::SkinHandle::default()
    }
    fn typed_register_shader(&mut self, _name: &str, _mip: bool) -> sdk_types::ShaderHandle {
        sdk_types::ShaderHandle::default()
    }
    fn typed_register_font(&mut self, _name: &str, _point_size: i32) -> sdk_types::FontHandle {
        sdk_types::FontHandle::default()
    }
    fn typed_model_bounds(
        &mut self,
        _model: sdk_types::ModelHandle,
    ) -> (sdk_types::Vec3, sdk_types::Vec3) {
        ([0.0; 3], [0.0; 3])
    }
    fn typed_lerp_tag(
        &mut self,
        _model: sdk_types::ModelHandle,
        _start_frame: i32,
        _end_frame: i32,
        _fraction: f32,
        _tag: &str,
    ) -> Option<(sdk_types::Vec3, [sdk_types::Vec3; 3])> {
        None
    }
    fn typed_clear_scene(&mut self) {}
    fn typed_add_ref_entity(&mut self, _entity: &sdk_types::RefEntity) {}
    fn typed_add_poly(
        &mut self,
        _shader: sdk_types::ShaderHandle,
        _verts: &[(sdk_types::Vec3, [f32; 2], [u8; 4])],
    ) {
    }
    fn typed_add_light(
        &mut self,
        _origin: sdk_types::Vec3,
        _intensity: f32,
        _color: [f32; 3],
        _additive: bool,
    ) {
    }
    /// Render the submitted scene. Width and height are
    /// the presented viewport the dispatch read from the
    /// screen facts; the contract view carries no rect.
    fn typed_render_scene(&mut self, _view: &sdk_types::SceneView, _width: i32, _height: i32) {}
    fn typed_set_color(&mut self, _color: Option<[f32; 4]>) {}
    #[allow(clippy::too_many_arguments)]
    fn typed_draw_stretch_pic(
        &mut self,
        _x: f32,
        _y: f32,
        _width: f32,
        _height: f32,
        _s1: f32,
        _t1: f32,
        _s2: f32,
        _t2: f32,
        _shader: sdk_types::ShaderHandle,
    ) {
    }
    fn typed_remap_shader(&mut self, _old: &str, _new: &str, _time_offset: &str) {}
    fn typed_load_world(&mut self, _name: &str) {}
    fn typed_light_for_point(
        &mut self,
        _point: sdk_types::Vec3,
    ) -> Option<([f32; 3], [f32; 3], [f32; 3])> {
        None
    }
    fn typed_entity_token(&mut self) -> Option<alloc::string::String> {
        None
    }
    #[allow(clippy::type_complexity)]
    fn typed_mark_fragments(
        &mut self,
        _points: &[sdk_types::Vec3],
        _projection: sdk_types::Vec3,
        _max_points: usize,
        _max_fragments: usize,
    ) -> Option<(Vec<sdk_types::Vec3>, Vec<(i32, i32)>)> {
        None
    }
    fn typed_load_collision_map(&mut self, _name: &str) {}
    fn typed_num_inline_models(&mut self) -> i32 {
        0
    }
    fn typed_inline_model(&mut self, _index: i32) -> sdk_types::ModelHandle {
        sdk_types::ModelHandle::default()
    }
    fn typed_temp_model(
        &mut self,
        _mins: sdk_types::Vec3,
        _maxs: sdk_types::Vec3,
        _capsule: bool,
    ) -> sdk_types::ModelHandle {
        sdk_types::ModelHandle::default()
    }
    fn typed_point_contents(
        &mut self,
        _point: sdk_types::Vec3,
        _model: sdk_types::ModelHandle,
    ) -> i32 {
        0
    }
    fn typed_transformed_point_contents(
        &mut self,
        _point: sdk_types::Vec3,
        _model: sdk_types::ModelHandle,
        _origin: sdk_types::Vec3,
        _angles: sdk_types::Vec3,
    ) -> i32 {
        0
    }
    #[allow(clippy::too_many_arguments)]
    fn typed_box_trace(
        &mut self,
        _start: sdk_types::Vec3,
        _mins: sdk_types::Vec3,
        _maxs: sdk_types::Vec3,
        end: sdk_types::Vec3,
        _model: sdk_types::ModelHandle,
        _content_mask: i32,
        _capsule: bool,
    ) -> sdk_types::Trace {
        sdk_types::Trace {
            end,
            ..sdk_types::Trace::default()
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn typed_transformed_box_trace(
        &mut self,
        _start: sdk_types::Vec3,
        _mins: sdk_types::Vec3,
        _maxs: sdk_types::Vec3,
        end: sdk_types::Vec3,
        _model: sdk_types::ModelHandle,
        _content_mask: i32,
        _origin: sdk_types::Vec3,
        _angles: sdk_types::Vec3,
        _capsule: bool,
    ) -> sdk_types::Trace {
        sdk_types::Trace {
            end,
            ..sdk_types::Trace::default()
        }
    }
    fn typed_in_pvs(&mut self, _eye: sdk_types::Vec3, _target: sdk_types::Vec3) -> bool {
        true
    }
    fn typed_register_sound(&mut self, _name: &str) -> sdk_types::SoundHandle {
        sdk_types::SoundHandle::default()
    }
    fn typed_start_sound(
        &mut self,
        _origin: Option<sdk_types::Vec3>,
        _entity: i32,
        _channel: i32,
        _sound: sdk_types::SoundHandle,
    ) {
    }
    fn typed_start_local_sound(&mut self, _sound: sdk_types::SoundHandle, _channel: i32) {}
    fn typed_clear_looping_sounds(&mut self, _kill_all: bool) {}
    fn typed_add_looping_sound(
        &mut self,
        _entity: i32,
        _origin: sdk_types::Vec3,
        _velocity: sdk_types::Vec3,
        _sound: sdk_types::SoundHandle,
        _real: bool,
    ) {
    }
    fn typed_stop_looping_sound(&mut self, _entity: i32) {}
    fn typed_update_entity_position(&mut self, _entity: i32, _origin: sdk_types::Vec3) {}
    fn typed_respatialize(
        &mut self,
        _entity: i32,
        _origin: sdk_types::Vec3,
        _axis: [sdk_types::Vec3; 3],
        _in_water: bool,
    ) {
    }
    fn typed_start_background_track(&mut self, _intro: &str, _loop_track: &str) {}
    fn typed_stop_background_track(&mut self) {}
    fn typed_cinematic(&mut self, _call: sdk_types::Cinematic) -> i32 {
        0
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

/// One external UI trap outcome: value, effects, requests,
/// cinematic requests, cinematic draw handles.
pub type UiTrapOutcome = (
    i32,
    Vec<Effect>,
    Vec<Request>,
    Vec<crate::cinematics::CinRequest>,
    Vec<i32>,
);

/// Client host beside the product. No product wiring in M5.4.
pub struct ClientHost<T, G, S, I> {
    pub core: ClientCore,
    pub transport: T,
    pub cgame: G,
    pub services: S,
    pub input: I,
    pub requests: Vec<Request>,
    /// Cgame call/trap/screen order transcript (M6.4 trap-order
    /// evidence; qvm-traps compares the product transcript).
    pub cgame_transcript: Vec<CgameEvent>,
    pub screen_facts: ScreenFacts,
    /// Ordered lifecycle calls performed (M6.5 order evidence).
    pub lifecycle_transcript: Vec<LifecycleCall>,
    /// Netchan fragment assembly buffer: pieces persist across
    /// packets until the message completes (net_chan.c fragment
    /// buffer in netchan_t).
    pub fragment_pieces: Vec<u8>,
    pub pending_screen: Vec<(Vec<client::ScreenCall>, Option<crate::server_host::Trap>)>,
    /// Last host pak facts, for cp after cgame init.
    pub last_paks: Option<PakFacts>,
    pub defer_host_actions: bool,
    pub pending_actions: Vec<HostAction>,
    /// E2 subsystems owned by the host. Product guest
    /// lifecycle for UI remains C-loaded until deletion
    /// verdict; trap dispatch, console, and cinematics run
    /// from these values now.
    pub ui_guest: UiSlot,
    pub ui_transcript: Vec<UiEvent>,
    pub console: crate::console_ui::ConsoleUi,
    pub cinematics: crate::cinematics::Cinematics,
    pub script: script::SourceSet,
    /// Harness scene draw replaces the cgame screen, as
    /// cl_harness does in CL_DrawScreen: the client frame
    /// still settles, the draw leg does not run.
    pub screen_suppressed: bool,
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
            cgame_transcript: Vec::new(),
            screen_facts: ScreenFacts::default(),
            lifecycle_transcript: Vec::new(),
            fragment_pieces: alloc::vec![0u8; 16384],
            pending_screen: Vec::new(),
            last_paks: None,
            defer_host_actions: false,
            pending_actions: Vec::new(),
            ui_guest: UiSlot::qvm(),
            ui_transcript: Vec::new(),
            console: crate::console_ui::ConsoleUi::new(),
            cinematics: crate::cinematics::Cinematics::new(),
            script: script::SourceSet::new(),
            screen_suppressed: false,
        }
    }

    /// External UI trap dispatch: C-loaded guest calls in,
    /// domain/PC/cinematic/CD-key traps answer here, service
    /// traps settle through RetainedServices::ui_trap.
    pub fn dispatch_ui_trap(
        &mut self,
        trap: &Trap,
        guest: &mut dyn GuestAccess,
        loader: &mut dyn UiFileLoader,
        frame: FrameArgs,
    ) -> Result<UiTrapOutcome, Fault> {
        let mut effects = Vec::new();
        let mut requests = Vec::new();
        let mut cin_requests = Vec::new();
        let mut cin_draws = Vec::new();
        let result = {
            let mut dispatch = UiDispatch {
                core: &mut self.core,
                transport: &mut self.transport,
                services: &mut self.services,
                effects: &mut effects,
                requests: &mut requests,
                transcript: &mut self.ui_transcript,
                frame,
                console: &mut self.console,
                cinematics: &mut self.cinematics,
                cin_requests: &mut cin_requests,
                cin_draws: &mut cin_draws,
                script: &mut self.script,
                loader,
                screen_facts: self.screen_facts,
                pending_screen: Vec::new(),
                pending_trap: None,
            };
            dispatch.dispatch(trap, guest)
        };
        // UI_UPDATESCREEN through the external path would need
        // a nested refresh on a guest this host does not own.
        // Fault loudly rather than answering a silent zero;
        // the owned-guest path (call_ui) drives the nesting.
        let value = match result? {
            sdk_types::HostStep::Done(value) => value,
            sdk_types::HostStep::Nested(_) => {
                return Err(crate::output::Fault::Drop(alloc::string::String::from(
                    "UI_UPDATESCREEN through external UI trap dispatch needs the owned UI guest",
                )));
            }
        };
        Ok((value, effects, requests, cin_requests, cin_draws))
    }

    /// Load the UI guest image (`vm/ui.qvm` bytes, read by
    /// the wiring slice through the filesystem service).
    /// Replaces `VM_Create("ui", ...)`; the API version check
    /// and `UI_INIT` are `call_ui` entries the wiring slice
    /// sequences exactly as CL_InitUI does.
    pub fn load_ui(&mut self, image: &[u8]) -> Result<(), Fault> {
        self.ui_guest.load(image)?;
        let data = self.ui_guest.guest_data().to_vec();
        let stack = data.len() as i32;
        self.services
            .guest_load_hook(1, &data, false, self.ui_guest.code_length(), stack);
        Ok(())
    }

    pub fn ui_loaded(&self) -> bool {
        self.ui_guest.loaded()
    }

    /// Guest memory bytes for the transcript recorder leg.
    pub fn ui_guest_data(&self) -> &[u8] {
        self.ui_guest.guest_data()
    }

    /// Unload the UI guest after its `UI_SHUTDOWN` call;
    /// replaces `VM_Free(uivm)`. Clearing the UI catcher and
    /// `cls.uiStarted` stay with the wiring slice, as
    /// CL_ShutdownUI orders them before the guest call.
    pub fn unload_ui(&mut self) {
        if self.ui_guest.loaded() {
            let data = self.ui_guest.guest_data().to_vec();
            self.services.guest_free_hook(1, &data);
        }
        self.ui_guest.unload();
    }

    /// One UI guest entry (init, shutdown, key/mouse under
    /// the UI catcher, refresh, menu, connect screen,
    /// fullscreen, console command) with trap dispatch over
    /// host state. Outcome shape matches `dispatch_ui_trap`
    /// so the wiring slice settles effects, requests, and
    /// cinematic legs the same way. Not yet product-wired:
    /// the C-loaded guest still serves until the retained
    /// service handler takes a guest base, the LAN cache
    /// seed/save legs internalize, and the transcript
    /// recorder re-roots onto this path.
    pub fn call_ui(
        &mut self,
        call: UiCall,
        loader: &mut dyn UiFileLoader,
        frame: FrameArgs,
    ) -> Result<UiTrapOutcome, Fault> {
        let (value, effects, requests, cin_requests, cin_draws) =
            self.call_ui_inner(call, loader, frame);
        Ok((value?, effects, requests, cin_requests, cin_draws))
    }

    /// Same entry, but effects and requests settled before
    /// a guest fault still ride back with the fault. A
    /// print before a division fault is console output in
    /// C, not output the fault erases.
    pub fn call_ui_settled(
        &mut self,
        call: UiCall,
        loader: &mut dyn UiFileLoader,
        frame: FrameArgs,
    ) -> (
        Result<i32, Fault>,
        Vec<Effect>,
        Vec<Request>,
        Vec<crate::cinematics::CinRequest>,
        Vec<i32>,
    ) {
        // Reuse call_ui shape by catching through a second
        // dispatch would double-run the guest, so this is
        // implemented in call_ui_inner below.
        self.call_ui_inner(call, loader, frame)
    }

    fn call_ui_inner(
        &mut self,
        call: UiCall,
        loader: &mut dyn UiFileLoader,
        frame: FrameArgs,
    ) -> (
        Result<i32, Fault>,
        Vec<Effect>,
        Vec<Request>,
        Vec<crate::cinematics::CinRequest>,
        Vec<i32>,
    ) {
        let mut effects = Vec::new();
        let mut requests = Vec::new();
        let mut cin_requests = Vec::new();
        let mut cin_draws = Vec::new();
        let screen_facts = self.screen_facts;
        let Self {
            core,
            transport,
            services,
            ui_guest,
            ui_transcript,
            console,
            cinematics,
            script,
            ..
        } = self;
        let mut dispatch = UiDispatch {
            core,
            transport,
            services,
            effects: &mut effects,
            requests: &mut requests,
            transcript: ui_transcript,
            frame,
            console,
            cinematics,
            cin_requests: &mut cin_requests,
            cin_draws: &mut cin_draws,
            script,
            loader,
            screen_facts,
            pending_screen: Vec::new(),
            pending_trap: None,
        };
        let value = ui_guest.call(&mut dispatch, call);
        (value, effects, requests, cin_requests, cin_draws)
    }

    fn perform(&mut self, effects: Effects) -> HostStep {
        if self.defer_host_actions {
            let mut actions = Vec::new();
            let mut after_load = false;
            for effect in &effects.effects {
                if matches!(effect, Effect::LoadLevel { .. }) {
                    after_load = true;
                    actions.push(HostAction::Effect(effect.clone()));
                    continue;
                }
                if after_load && matches!(effect, Effect::Send { .. }) {
                    continue;
                }
                if let Effect::Lifecycle { call } = effect {
                    self.lifecycle_transcript.push(call.clone());
                    match call {
                        LifecycleCall::LoadMap { mapname } => {
                            actions.push(HostAction::Request(Request::LoadMap {
                                mapname: mapname.clone(),
                            }))
                        }
                        LifecycleCall::LocalServerStart { mapname } => {
                            actions.push(HostAction::Request(Request::LocalServer {
                                start: true,
                                mapname: mapname.clone(),
                            }))
                        }
                        LifecycleCall::LocalServerStop { .. } => {
                            actions.push(HostAction::Request(Request::LocalServer {
                                start: false,
                                mapname: Vec::new(),
                            }))
                        }
                        LifecycleCall::RestartRenderer => {
                            actions.push(HostAction::Request(Request::RestartRenderer))
                        }
                        LifecycleCall::RestartSound => {
                            actions.push(HostAction::Request(Request::RestartSound))
                        }
                        LifecycleCall::RunCommand {
                            command,
                            execute_now,
                        } => actions.push(HostAction::Request(Request::RunCommand {
                            command: command.clone(),
                            redirect: RedirectTarget::None,
                            capture: false,
                            execute_now: *execute_now,
                            insert: false,
                        })),
                        _ => actions.push(HostAction::Effect(effect.clone())),
                    }
                } else {
                    actions.push(HostAction::Effect(effect.clone()));
                }
            }
            return HostStep {
                effects,
                requests: Vec::new(),
                actions,
            };
        }
        let mut requests = Vec::new();
        // C order CL_DownloadsComplete (cl_main.c:2154-2165):
        // InitCGame, then cp, then three writes. Sends after a
        // LoadLevel effect in the same step are those writes;
        // the binder performs them after LoadLevel + fresh cp.
        let mut after_load = false;
        for effect in &effects.effects {
            if matches!(effect, client::Effect::LoadLevel { .. }) {
                after_load = true;
            }
            if let client::Effect::Lifecycle { call } = effect {
                self.lifecycle_transcript.push(call.clone());
                match call {
                    LifecycleCall::LoadMap { mapname } => requests.push(Request::LoadMap {
                        mapname: mapname.clone(),
                    }),
                    LifecycleCall::LocalServerStart { mapname } => {
                        requests.push(Request::LocalServer {
                            start: true,
                            mapname: mapname.clone(),
                        })
                    }
                    LifecycleCall::LocalServerStop { .. } => requests.push(Request::LocalServer {
                        start: false,
                        mapname: Vec::new(),
                    }),
                    LifecycleCall::RestartRenderer | LifecycleCall::VidRestartPrimitive => {
                        requests.push(Request::RestartRenderer)
                    }
                    LifecycleCall::RestartSound | LifecycleCall::SndShutdownPrimitive => {
                        requests.push(Request::RestartSound)
                    }
                    LifecycleCall::RunCommand {
                        command,
                        execute_now,
                    } => requests.push(Request::RunCommand {
                        command: command.clone(),
                        redirect: RedirectTarget::None,
                        capture: false,
                        execute_now: *execute_now,
                        insert: false,
                    }),
                    _ => {}
                }
                self.services.lifecycle_call(
                    call,
                    FrameArgs {
                        now_ms: self.core.realtime_ms,
                        ..FrameArgs::default()
                    },
                );
            }
            if let client::Effect::Send { to, bytes } = effect {
                if after_load {
                    continue;
                }
                // Explicit outcomes stay visible to caller through
                // send_datagram; session sends are best-effort
                // datagrams exactly as C NET_OutOfBandPrint.
                let _ = self.transport.send(*to, bytes);
            }
        }
        HostStep {
            effects,
            requests,
            actions: Vec::new(),
        }
    }

    /// Host resolution boundary: authorize/MOTD names resolve
    /// through the adapter; failure stays `None` so the domain
    /// prints C's resolving/failure lines and sends nothing.
    fn resolve_services(&mut self) {
        if self.core.settings.authorize_facts.is_none() {
            let name = self.core.settings.authorize_name.clone();
            self.core.settings.authorize_facts = self.transport.resolve(&name).ok();
        }
        if self.core.settings.motd_facts.is_none() && !self.core.settings.motd_resolve_failed {
            let name = self.core.settings.motd_name.clone();
            self.core.settings.motd_facts = self.transport.resolve(&name).ok();
        }
    }

    /// M6.1 connection/session over transport intake.
    pub fn connect(&mut self, server: EndpointId, now_ms: i32) -> HostStep {
        self.resolve_services();
        let effects = match self.transport.endpoint_facts(server) {
            Some(facts) => self.core.connect_to(facts, now_ms),
            None => self.core.connect(server, now_ms),
        };
        self.perform(effects)
    }

    pub fn connect_to(&mut self, facts: EndpointFacts, now_ms: i32) -> HostStep {
        self.resolve_services();
        let effects = self.core.connect_to(facts, now_ms);
        self.perform(effects)
    }

    /// Bad-address connect (cl_main.c:1742-1764): MOTD request,
    /// full disconnect legs, Bad server address line.
    pub fn connect_failed(&mut self) -> HostStep {
        self.resolve_services();
        let mut effects = Vec::new();
        if self.core.settings.motd_enabled {
            effects.extend(self.core.request_motd().effects);
        }
        self.core.server_message.clear();
        if self.core.lifecycle.running {
            effects.extend(self.core.drop_to_menu(true).effects);
        }
        effects.push(Effect::Console {
            line: b"Bad server address\n".to_vec(),
            developer: false,
        });
        self.perform(Effects {
            effects,
            step: Some(Step::Done),
        })
    }

    pub fn disconnect(&mut self, reason: &[u8]) -> HostStep {
        {
            let effects = self.core.disconnect(reason);
            self.perform(effects)
        }
    }

    pub fn reconnect(&mut self, now_ms: i32, fresh_client_challenge: i32) -> HostStep {
        self.resolve_services();
        let effects = self.core.reconnect(now_ms, fresh_client_challenge);
        self.perform(effects)
    }

    pub fn local_servers_scan(&mut self) -> HostStep {
        let effects = self.core.local_servers_scan();
        self.perform(effects)
    }

    pub fn global_servers_request(
        &mut self,
        master_num: i32,
        protocol_arg: &[u8],
        keywords: &[&[u8]],
    ) -> HostStep {
        let resolved: Vec<Option<EndpointFacts>> = self
            .core
            .settings
            .master_servers
            .clone()
            .iter()
            .map(|name| {
                if name.is_empty() {
                    None
                } else {
                    self.transport.resolve(name).ok()
                }
            })
            .collect();
        let effects =
            self.core
                .global_servers_request(master_num, protocol_arg, keywords, &resolved);
        self.perform(effects)
    }

    pub fn refresh_favorites(&mut self, now_ms: i32) -> (bool, HostStep) {
        let (status, effects) = self.core.refresh_favorites(now_ms);
        (status, self.perform(effects))
    }

    pub fn update_visible_pings(&mut self, list: BrowserList, now_ms: i32) -> (bool, HostStep) {
        let (status, effects) = self.core.update_visible_pings(list, now_ms);
        (status, self.perform(effects))
    }

    pub fn add_favorite(&mut self, server: EndpointId) -> i32 {
        match self.transport.endpoint_facts(server) {
            Some(facts) => self.core.add_favorite(facts),
            None => -1,
        }
    }

    pub fn rcon(&mut self, command: &[u8]) -> HostStep {
        {
            let effects = self.core.rcon(command);
            self.perform(effects)
        }
    }

    pub fn ping(&mut self, server: EndpointId, now_ms: i32) -> HostStep {
        match self.transport.endpoint_facts(server) {
            Some(facts) => {
                let effects = self.core.ping(facts, now_ms);
                self.perform(effects)
            }
            None => Effects::default().into(),
        }
    }

    pub fn request_status(&mut self, server: EndpointId, now_ms: i32) -> HostStep {
        let effects = match self.transport.endpoint_facts(server) {
            Some(facts) => self.core.request_status_facts(facts, now_ms),
            None => self.core.request_status(server, now_ms),
        };
        self.perform(effects)
    }

    /// Connectionless intake (M6.1) plus sequenced gamestate/
    /// snapshot/download intake (M6.2, CL_PacketEvent shape).
    pub fn packet(&mut self, inbound: Inbound, now_ms: i32, paks: &PakFacts) -> HostStep {
        self.last_paks = Some(paks.clone());
        // Arrival reading observed monotonically into the domain
        // clock; realtime itself accumulates by frametime in
        // frame() (cl_main.c:3087), never assigned from a caller.
        let now_ms = self.core.observe_time(now_ms);
        if inbound.bytes.starts_with(&[0xff, 0xff, 0xff, 0xff]) {
            let effects = self
                .core
                .connectionless(&inbound.from, &inbound.bytes, now_ms);
            // Register master-listed addresses with the adapter so
            // browser entries carry adapter endpoint identity.
            let mut resolved_any = false;
            for entry in &mut self.core.global_servers {
                if let Ok(facts) = self.transport.resolve(&entry.endpoint.display.clone()) {
                    entry.endpoint = facts;
                    resolved_any = true;
                }
            }
            if resolved_any {
                self.core.browser_generation = self.core.browser_generation.wrapping_add(1);
            }
            for facts in &mut self.core.global_overflow {
                if let Ok(resolved) = self.transport.resolve(&facts.display.clone()) {
                    *facts = resolved;
                }
            }
            // No cp here: C sends pure checksums only from
            // CL_DownloadsComplete and vid-restart
            // (cl_main.c:1914,2003,2161), never on connectionless
            // packets. Queuing here sent cp 0 (pak facts carry no
            // server id on this path) and reset the sent marker.
            let _ = paks;
            return self.perform(effects);
        }
        // Sequenced packet (cl_main.c CL_PacketEvent).
        use client::SessionState;
        if matches!(
            self.core.state,
            SessionState::Disconnected | SessionState::Connecting | SessionState::Challenging
        ) {
            return Effects::default().into();
        }
        if inbound.bytes.len() < 4 {
            let mut line = inbound.from.display.clone();
            line.extend_from_slice(b": Runt packet\n");
            return Effects {
                effects: alloc::vec![Effect::Console {
                    line,
                    developer: false
                }],
                step: Some(Step::Done),
            }
            .into();
        }
        if self.core.server != Some(inbound.from.id) {
            let mut line = inbound.from.display.clone();
            line.extend_from_slice(b":sequenced packet without connection\n");
            return Effects {
                effects: alloc::vec![Effect::Console {
                    line,
                    developer: true
                }],
                step: Some(Step::Done),
            }
            .into();
        }
        let link = netcode::channel::Link {
            // We are the client: server packets carry no qport.
            client: true,
            port: self.core.settings.qport,
            challenge: self.core.challenge,
            checksummed: !self.core.compat,
        };
        let mut packet = inbound.bytes.clone();
        packet.resize(16384 + 16, 0);
        let arrival = self.core.incoming.arrive(
            &link,
            &mut packet,
            inbound.bytes.len(),
            &mut self.fragment_pieces,
        );
        use netcode::channel::Verdict;
        let message: Vec<u8> = match arrival.verdict {
            Verdict::Whole => packet[arrival.position..arrival.size].to_vec(),
            Verdict::Assembled => packet[arrival.position..arrival.size].to_vec(),
            _ => return Effects::default().into(),
        };
        if self.core.compat {
            // CL_Netchan_Decode (cl_net_chan.c): xor from byte 4 with
            // key seeded by challenge ^ sequence, acked command text.
            let mut message = message;
            if message.len() > 4 {
                let ack = i32::from_le_bytes(message[0..4].try_into().unwrap());
                let acked = self
                    .core
                    .reliable_out
                    .iter()
                    .find(|(seq, _)| seq & 63 == ack & 63)
                    .map(|(_, t)| t.clone())
                    .unwrap_or_default();
                let mut key = (self.core.challenge ^ arrival.sequence) as u8;
                let mut index = 0usize;
                for (i, slot) in message.iter_mut().enumerate().skip(4) {
                    if index >= acked.len() {
                        index = 0;
                    }
                    let byte = acked.get(index).copied().unwrap_or(0);
                    let shown = if byte > 127 || byte == b'%' {
                        b'.'
                    } else {
                        byte
                    };
                    key ^= shown << (i & 1);
                    index += 1;
                    *slot ^= key;
                }
            }
            self.core.server_message_sequence = arrival.sequence;
            self.core.last_packet_ms = now_ms;
            let mut effects = self.core.parse_server_message(&message, paks);
            effects
                .effects
                .extend(self.core.record_demo_message(&message).effects);
            return self.perform(effects);
        }
        self.core.server_message_sequence = arrival.sequence;
        self.core.last_packet_ms = now_ms;
        let mut effects = self.core.parse_server_message(&message, paks);
        effects
            .effects
            .extend(self.core.record_demo_message(&message).effects);
        self.perform(effects)
    }

    /// Demo playback feed / record controls (M6.2).
    pub fn feed_demo(&mut self, bytes: &[u8], eof: bool, now_ms: i32, paks: &PakFacts) -> HostStep {
        let now_ms = self.core.observe_time(now_ms);
        let effects = self.core.feed_demo(bytes, eof, now_ms, paks);
        self.perform(effects)
    }
    pub fn start_record(&mut self, name: Option<&[u8]>, paks: &PakFacts) -> HostStep {
        let effects = self.core.start_record(name, paks);
        self.perform(effects)
    }
    pub fn stop_record(&mut self) -> HostStep {
        let effects = self.core.stop_record();
        self.perform(effects)
    }

    /// Drain transport intake (browser peer / UDP / in-memory alike).
    pub fn poll_transport(&mut self, now_ms: i32, paks: &PakFacts) -> HostStep {
        let mut all = Effects::default();
        let mut actions = Vec::new();
        let mut requests = Vec::new();
        while let Ok(Some(inbound)) = self.transport.recv() {
            let step = self.packet(inbound, now_ms, paks);
            all.effects.extend(step.effects.effects);
            actions.extend(step.actions);
            requests.extend(step.requests);
        }
        all.step = Some(Step::Done);
        HostStep {
            effects: all,
            requests,
            actions,
        }
    }

    /// Resume after the shim performs a raising request.
    pub fn resume(&mut self, resume: Resume) -> HostStep {
        match resume {
            Resume::Captured { target, bytes } => Effects {
                effects: alloc::vec![client::Effect::RedirectOutput { target, bytes }],
                step: Some(Step::Done),
            }
            .into(),
            Resume::Done => Effects {
                effects: Vec::new(),
                step: Some(Step::Done),
            }
            .into(),
            Resume::Failed { reason } => Effects {
                effects: alloc::vec![client::Effect::Error { code: 1, reason }],
                step: Some(Step::Done),
            }
            .into(),
        }
    }

    /// M6.3 usercmd generation and packet writing, including cbot
    /// injection through the client core.
    pub fn usercmd(&mut self, now_ms: i32) -> Result<UserCmd, Step> {
        self.core.make_usercmd(now_ms)
    }

    pub fn inject_usercmd(&mut self, cmd: UserCmd) -> Step {
        self.core.inject_usercmd(cmd)
    }

    /// Cbot interlace (M7.3): queue the instrument's intent for
    /// the next generated usercmd, or clear it when the
    /// instrument is off. Distribution builds never call this.
    pub fn queue_injected_usercmd(&mut self, injected: Option<client::InjectedCmd>) {
        self.core.queue_injected_usercmd(injected)
    }

    /// Platform input intake (Phase 9 SDL shape): key/mouse/joystick
    /// events enter domain state; bound non-button commands return
    /// as console effects for the 8.1 console boundary.
    pub fn key_event(&mut self, key: i32, down: bool, time_ms: u32) -> HostStep {
        let effects = self.core.key_event(key, down, time_ms);
        self.perform(effects)
    }
    pub fn input_action(
        &mut self,
        action: InputAction,
        down: bool,
        key: Option<i32>,
        time_ms: u32,
    ) -> HostStep {
        let effects = if down {
            self.core.input_action_down(action, key, time_ms)
        } else {
            self.core.input_action_up(action, key, time_ms)
        };
        self.perform(effects)
    }
    pub fn mouse_event(&mut self, dx: i32, dy: i32) -> bool {
        self.core.mouse_event(dx, dy)
    }
    pub fn joystick_event(&mut self, axis: i32, value: i32) -> HostStep {
        let effects = self.core.joystick_event(axis, value);
        self.perform(effects)
    }
    pub fn set_binding(&mut self, key: i32, binding: &[u8]) {
        self.core.set_binding(key, binding);
    }
    pub fn binding(&self, key: i32) -> &[u8] {
        self.core.binding(key)
    }
    pub fn key_is_down(&self, key: i32) -> bool {
        self.core.key_is_down(key)
    }
    pub fn key_for_binding(&self, binding: &[u8]) -> i32 {
        self.core.key_for_binding(binding)
    }
    pub fn unbind_all(&mut self) {
        self.core.unbind_all();
    }
    pub fn key_catcher(&self) -> i32 {
        self.core.input.catcher
    }
    /// `Key_WriteBindings` text over the Rust-owned bindings.
    pub fn write_bindings(&self) -> Vec<u8> {
        let mut out = b"unbindall\n".to_vec();
        for (key, binding) in self.core.binding_entries() {
            out.extend_from_slice(b"bind ");
            out.extend_from_slice(&ui::keynum_to_string(key));
            out.extend_from_slice(b" \"");
            out.extend_from_slice(&binding);
            out.extend_from_slice(b"\"\n");
        }
        out
    }
    /// `bindlist` text over the Rust-owned bindings.
    pub fn bind_list(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for (key, binding) in self.core.binding_entries() {
            out.extend_from_slice(&ui::keynum_to_string(key));
            out.extend_from_slice(b" \"");
            out.extend_from_slice(&binding);
            out.extend_from_slice(b"\"\n");
        }
        out
    }
    /// CL_SendCmd leg: create, maxpackets/rate gate, write packet
    /// with reliable piggyback and packetdup usercmds.
    pub fn send_cmd(&mut self, now_ms: i32) -> HostStep {
        let effects = self.core.send_cmd(now_ms);
        self.perform(effects)
    }
    pub fn prediction_server_time(&mut self, now_ms: i32) -> HostStep {
        let effects = self.core.prediction_server_time(now_ms);
        self.perform(effects)
    }

    pub fn client_init(&mut self) -> HostStep {
        let effects = self.core.client_init();
        self.perform(effects)
    }
    pub fn client_shutdown(&mut self, final_msg: &[u8], disconnect: bool) -> HostStep {
        let effects = self.core.client_shutdown(final_msg, disconnect);
        self.perform(effects)
    }
    pub fn drop_to_menu(&mut self, show_main_menu: bool) -> HostStep {
        let effects = self.core.drop_to_menu(show_main_menu);
        self.perform(effects)
    }
    pub fn error_drop(&mut self, message: &[u8]) -> HostStep {
        let effects = self.core.error_drop(message);
        self.perform(effects)
    }
    pub fn map_loading(&mut self, mapname: &[u8], now_ms: i32) -> HostStep {
        let effects = self.core.map_loading(mapname, now_ms);
        self.perform(effects)
    }
    pub fn local_server(&mut self, start: bool, mapname: &[u8], now_ms: i32) -> HostStep {
        let effects = self.core.local_server(start, mapname, now_ms);
        self.perform(effects)
    }
    pub fn vid_restart(&mut self, fs_restarted: bool, paks: &PakFacts) -> HostStep {
        let effects = self.core.vid_restart(fs_restarted, paks);
        self.perform(effects)
    }
    pub fn snd_restart(&mut self, fs_restarted: bool, paks: &PakFacts) -> HostStep {
        let effects = self.core.snd_restart(fs_restarted, paks);
        self.perform(effects)
    }

    /// Com_Frame + CL_Frame order (common.c:3290, cl_main.c:2981):
    /// input poll, event-loop intake, server frame, second intake
    /// (no frame of latency for server packets), then client frame:
    /// menu/AVI head, auto-record start/stop, realtime accumulation
    /// by `msec`, timeout, sendcmd, resend, cgame time, screen,
    /// audio, voice, cinematic, console, framecount. Raising work
    /// returns as requests; error-drop aborts via effects, no
    /// longjmp. `server_frame` is the Rust ServerHost leg supplied
    /// by the composition root (listen server); remote-only passes
    /// a no-op. `_now_ms` is the caller's intake clock reading: it
    /// is not assigned to realtime (packet/connect legs observe
    /// readings monotonically outside the frame); intake packets
    /// stamp the pre-advance realtime, as in C, and the frame legs
    /// read the accumulated realtime.
    pub fn frame_with_server(
        &mut self,
        msec: i32,
        _now_ms: i32,
        paks: &PakFacts,
        server_frame: &mut dyn FnMut(i32) -> Effects,
    ) -> Result<HostStep, crate::output::Fault> {
        let mut step = self.frame_head(msec, paks, server_frame)?;
        let tail = self.frame_tail()?;
        step.effects.effects.extend(tail.effects.effects);
        step.requests.extend(tail.requests);
        step.actions.extend(tail.actions);
        step.effects.step = Some(Step::Done);
        Ok(step)
    }

    /// Frame legs through CL_SetCGameTime. Split from the screen
    /// tail so the demo host can feed records after timedemo
    /// serverTime is set and before draw, as CL_SetCGameTime does
    /// (cl_cgame.c:1195-1205).
    pub fn frame_head(
        &mut self,
        msec: i32,
        paks: &PakFacts,
        server_frame: &mut dyn FnMut(i32) -> Effects,
    ) -> Result<HostStep, crate::output::Fault> {
        let mut all = Effects::default();
        let mut requests = Vec::new();
        let mut actions = Vec::new();
        let merge = |step: HostStep,
                     all: &mut Effects,
                     requests: &mut Vec<Request>,
                     actions: &mut Vec<HostAction>| {
            all.effects.extend(step.effects.effects);
            requests.extend(step.requests);
            actions.extend(step.actions);
        };
        if !self.core.lifecycle.running {
            return Ok(HostStep::default());
        }
        self.input.poll(&mut self.core);
        let step = self.poll_transport(self.core.realtime_ms, paks);
        merge(step, &mut all, &mut requests, &mut actions);
        if self.core.lifecycle.local_server_running {
            let effects = server_frame(msec);
            let step = self.perform(effects);
            merge(step, &mut all, &mut requests, &mut actions);
        }
        let step = self.poll_transport(self.core.realtime_ms, paks);
        merge(step, &mut all, &mut requests, &mut actions);
        // CL_Frame (cl_main.c:2981): menu/AVI head, auto-record,
        // then cls.realtime += cls.frametime; every leg below reads
        // the accumulated realtime.
        for call in self.core.frame_retained_calls(msec) {
            let step = self.perform(Effects {
                effects: alloc::vec![Effect::Lifecycle { call }],
                step: Some(Step::Done),
            });
            merge(step, &mut all, &mut requests, &mut actions);
        }
        let effects = self.core.frame_auto_record(paks);
        let step = self.perform(effects);
        merge(step, &mut all, &mut requests, &mut actions);
        let now_ms = self.core.advance_frame_time(msec);
        let effects = self.core.check_timeout(now_ms);
        let step = self.perform(effects);
        merge(step, &mut all, &mut requests, &mut actions);
        let effects = self.core.send_cmd(now_ms);
        let step = self.perform(effects);
        merge(step, &mut all, &mut requests, &mut actions);
        let effects = self.core.check_for_resend(now_ms);
        let step = self.perform(effects);
        merge(step, &mut all, &mut requests, &mut actions);
        let effects = self.core.set_cgame_time(now_ms);
        let step = self.perform(effects);
        merge(step, &mut all, &mut requests, &mut actions);
        all.step = Some(Step::Done);
        Ok(HostStep {
            effects: all,
            requests,
            actions,
        })
    }

    /// Screen and frame tail after CL_SetCGameTime.
    pub fn frame_tail(&mut self) -> Result<HostStep, crate::output::Fault> {
        let mut all = Effects::default();
        let mut requests = Vec::new();
        let mut actions = Vec::new();
        let merge = |step: HostStep,
                     all: &mut Effects,
                     requests: &mut Vec<Request>,
                     actions: &mut Vec<HostAction>| {
            all.effects.extend(step.effects.effects);
            requests.extend(step.requests);
            actions.extend(step.actions);
        };
        if !self.core.lifecycle.running {
            return Ok(HostStep::default());
        }
        // Screen through cgame host, then audio/voice/cinematic/console.
        let step = self.update_screen()?;
        merge(step, &mut all, &mut requests, &mut actions);
        for call in self.core.frame_tail_calls().into_iter().skip(1) {
            let step = self.perform(Effects {
                effects: alloc::vec![Effect::Lifecycle { call }],
                step: Some(Step::Done),
            });
            merge(step, &mut all, &mut requests, &mut actions);
        }
        self.core.lifecycle.frame_count += 1;
        all.step = Some(Step::Done);
        Ok(HostStep {
            effects: all,
            requests,
            actions,
        })
    }

    pub fn frame(
        &mut self,
        msec: i32,
        now_ms: i32,
        paks: &PakFacts,
    ) -> Result<HostStep, crate::output::Fault> {
        self.frame_with_server(msec, now_ms, paks, &mut |_| Effects::default())
    }

    /// Send one datagram through the transport contract. Send failure
    /// and backpressure stay explicit outcomes.
    pub fn send_destination(
        &mut self,
        dst: netcode::transport::Destination,
        bytes: &[u8],
    ) -> SendOutcome {
        self.transport.send(dst, bytes)
    }

    pub fn send_datagram(&mut self, dst: EndpointId, bytes: &[u8]) -> SendOutcome {
        self.transport
            .send(netcode::transport::Destination::Endpoint(dst), bytes)
    }

    pub fn ping_facts(&mut self, facts: EndpointFacts, now_ms: i32) -> HostStep {
        let e = self.core.ping(facts, now_ms);
        self.perform(e)
    }
    pub fn poll_status_facts(
        &mut self,
        facts: EndpointFacts,
        now_ms: i32,
    ) -> (bool, Vec<u8>, HostStep) {
        let (ok, text, e) = self.core.poll_status(facts, now_ms);
        (ok, text, self.perform(e))
    }
    pub fn add_server(&mut self, list: BrowserList, name: &[u8], facts: EndpointFacts) -> i32 {
        self.core.add_server(list, name, facts)
    }
    pub fn remove_server(&mut self, list: BrowserList, facts: &EndpointFacts) {
        self.core.remove_server(list, facts)
    }
    pub fn seed_browser_cache(&mut self, global: Vec<BrowserEntry>, favorites: Vec<BrowserEntry>) {
        self.core.seed_browser_cache(global, favorites)
    }
    pub fn init_downloads(&mut self, paks: &PakFacts) -> HostStep {
        let e = self.core.init_downloads_now(paks);
        self.perform(e)
    }
    pub fn next_download(&mut self, paks: &PakFacts) -> HostStep {
        let e = self.core.next_download_now(paks);
        self.perform(e)
    }
    pub fn download_create_failed(&mut self, paks: &PakFacts) -> HostStep {
        let e = self.core.download_create_failed(paks);
        self.perform(e)
    }
    pub fn demo_create_failed(&mut self) -> HostStep {
        let e = self.core.demo_create_failed();
        self.perform(e)
    }
    pub fn next_demo(&mut self) -> HostStep {
        let e = self.core.next_demo();
        self.perform(e)
    }
    pub fn start_demo_loop(&mut self) -> HostStep {
        let e = self.core.start_demo_loop();
        self.perform(e)
    }
    pub fn vid_restart_begin(&mut self) -> HostStep {
        let e = self.core.vid_restart_begin();
        self.perform(e)
    }
    pub fn vid_restart_finish(&mut self, fs_restarted: bool, paks: &PakFacts) -> HostStep {
        let e = self.core.vid_restart_finish(fs_restarted, paks);
        self.perform(e)
    }
    pub fn snd_restart_begin(&mut self) -> HostStep {
        let e = self.core.snd_restart_begin();
        self.perform(e)
    }
    /// Retained UI server-browser read surface (8.1).
    pub fn browser_entries(&self, list: BrowserList) -> Vec<&BrowserEntry> {
        self.core.browser_entries(list)
    }
}
