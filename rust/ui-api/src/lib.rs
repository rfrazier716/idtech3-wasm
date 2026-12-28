//! The UI module contract for single-binary SDK games: what
//! the engine calls on the menu module, and what the menu
//! may call back, at trap-equivalent semantic granularity.
//!
//! The legacy surface that only a QVM UI module can still
//! ask for stays behind the adapter: CD-key and PunkBuster
//! stubs, the string-packed server-browser protocol, and
//! the script tokenizer calls. A native UI gets typed cvars,
//! renderer registration, keys, clipboard, and client state.
//!
//! Re-entrant host calls return [`HostStep::Nested`]; see
//! `sdk-types` for the protocol. `update_screen` refreshes
//! through a nested refresh call, and a console command
//! executed now can dispatch back into the UI. The stock
//! rewrite of `EXEC_NOW` for restart and quit commands is
//! engine behavior and stays on the engine side of this
//! contract: those commands queue instead of running inside
//! the call, as they always have.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

/// Deterministic math, re-exported so a module crate needs
/// only its API crate to reach the shared implementation.
pub use math;

/// Shared contract types, re-exported so a module crate
/// needs only its API crate.
pub use sdk_types;

use alloc::string::String;
use alloc::vec::Vec;

pub use sdk_types::{
    CvarValue, FontHandle, HostStep, ModelHandle, ModuleFault, RefEntity, SceneView, ShaderHandle,
    SkinHandle, SoundHandle, Vec3,
};

/// One entry into the UI module: the `uiExport_t` calls a
/// native UI answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiCall {
    Init { in_game_load: bool },
    Shutdown,
    KeyEvent { key: i32, down: bool },
    MouseEvent { dx: i32, dy: i32 },
    Refresh { time_ms: i32 },
    IsFullscreen,
    SetActiveMenu { menu: i32 },
    ConsoleCommand { real_time_ms: i32 },
    DrawConnectScreen { overlay: bool },
    HasUniqueCdKey,
}

/// What a UI call answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiAnswer {
    Done,
    IsFullscreen(bool),
    ConsoleCommand { handled: bool },
    HasUniqueCdKey(bool),
}

/// The step a re-entrant UI host call returns.
pub type UiStep = HostStep<(), UiCall>;

/// How a console command the UI sends is scheduled. The
/// engine may still rewrite immediate restart and quit
/// commands to queued ones; that rewrite is observable
/// stock behavior, not a UI choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecMode {
    Now,
    Insert,
    Append,
}

/// The renderer facts a menu lays out against.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GlConfig {
    pub vid_width: i32,
    pub vid_height: i32,
    pub window_aspect: f32,
    pub display_frequency: i32,
    pub is_fullscreen: bool,
    pub stereo_enabled: bool,
    pub smp_active: bool,
}

/// The client state a menu reads: connection state, server
/// identity, and message counters.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClientState {
    pub conn_state: i32,
    pub connect_packet_count: i32,
    pub client_num: i32,
    pub server_name: String,
    pub update_info_string: String,
    pub message_string: String,
}

/// The legacy UI surface the adapter cannot decode into
/// typed calls: CD-key and PunkBuster stubs, the
/// string-packed server-browser protocol, and the script
/// tokenizer. Raw word frames, adapter-produced, default
/// fault. Native UI code never sees this; the stock
/// answers for the retail traps live in the engine host
/// that overrides it.
pub trait LegacyUi {
    fn legacy_ui_trap(
        &mut self,
        trap: sdk_types::LegacyTrap,
        guest: &mut [u8],
    ) -> Result<sdk_types::LegacyStep<UiCall>, ModuleFault> {
        let _ = guest;
        Err(ModuleFault::drop(alloc::format!(
            "Bad UI system trap: {}",
            trap.number
        )))
    }
}

/// What the UI may call on the engine.
pub trait UiHost: LegacyUi {
    fn print(&mut self, message: &str);
    fn milliseconds(&mut self) -> i32;

    fn cvar_register(&mut self, name: &str, default: &str, flags: u32) -> CvarValue;
    fn cvar_update(&mut self, name: &str) -> CvarValue;
    fn cvar_set(&mut self, name: &str, value: &str);
    fn cvar_string(&mut self, name: &str) -> String;
    fn cvar_value(&mut self, name: &str) -> f32;

    /// Execute a console command. Re-entrant in `Now` mode:
    /// execution can dispatch back into the UI as a
    /// console-command call before this returns.
    fn cmd_execute_text(&mut self, mode: ExecMode, command: &str) -> Result<UiStep, ModuleFault>;
    fn argv(&mut self) -> Vec<String>;

    /// Update the screen now. Re-entrant: the screen order
    /// reaches a nested refresh call, and the remaining
    /// screen calls settle after it through `resume`.
    fn update_screen(&mut self) -> Result<UiStep, ModuleFault>;

    fn gl_config(&mut self) -> GlConfig;
    fn client_state(&mut self) -> ClientState;
    fn configstring(&mut self, index: usize) -> String;
    fn clipboard(&mut self) -> String;

    fn register_model(&mut self, name: &str) -> ModelHandle;
    fn register_skin(&mut self, name: &str) -> SkinHandle;
    fn register_shader_no_mip(&mut self, name: &str) -> ShaderHandle;
    fn register_font(&mut self, name: &str, point_size: i32) -> FontHandle;
    fn model_bounds(&mut self, model: ModelHandle) -> (Vec3, Vec3);
    fn clear_scene(&mut self);
    fn render_scene(&mut self, view: &SceneView);
    fn set_color(&mut self, color: Option<[f32; 4]>);
    #[allow(clippy::too_many_arguments)]
    fn draw_stretch_pic(
        &mut self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        s1: f32,
        t1: f32,
        s2: f32,
        t2: f32,
        shader: ShaderHandle,
    );
    fn remap_shader(&mut self, old: &str, new: &str, time_offset: &str);

    fn register_sound(&mut self, name: &str) -> SoundHandle;
    fn start_local_sound(&mut self, sound: SoundHandle, channel: i32);
    fn start_background_track(&mut self, intro: &str, loop_track: &str);
    fn stop_background_track(&mut self);

    fn key_is_down(&mut self, key: i32) -> bool;
    fn key_binding(&mut self, key: i32) -> String;
    fn set_key_binding(&mut self, key: i32, binding: &str);
    fn key_name(&mut self, key: i32) -> String;
    fn key_catcher(&mut self) -> i32;
    fn set_key_catcher(&mut self, catcher: i32);
    fn clear_key_states(&mut self);

    fn read_file(&mut self, name: &str) -> Option<Vec<u8>>;
    fn file_list(&mut self, directory: &str, extension: &str) -> Vec<String>;

    fn real_time(&mut self) -> i32 {
        0
    }
    fn cvar_set_value(&mut self, name: &str, value: f32) {
        self.cvar_set(name, &alloc::format!("{value}"));
    }
    fn cvar_reset(&mut self, name: &str) {
        let _ = name;
    }
    fn cvar_create(&mut self, name: &str, value: &str, flags: u32) {
        let _ = flags;
        self.cvar_set(name, value);
    }
    /// Cvars with the given flag bits as one info string.
    fn cvar_info_string(&mut self, flags: u32) -> String {
        let _ = flags;
        String::new()
    }
    fn write_file(&mut self, name: &str, bytes: &[u8]) -> bool {
        let _ = (name, bytes);
        false
    }
    fn add_ref_entity(&mut self, entity: &RefEntity) {
        let _ = entity;
    }
    fn add_poly(&mut self, shader: ShaderHandle, verts: &[(Vec3, [f32; 2], [u8; 4])]) {
        let _ = (shader, verts);
    }
    fn add_light(&mut self, origin: Vec3, intensity: f32, color: [f32; 3]) {
        let _ = (origin, intensity, color);
    }
    fn lerp_tag(
        &mut self,
        model: ModelHandle,
        start_frame: i32,
        end_frame: i32,
        fraction: f32,
        tag: &str,
    ) -> Option<(Vec3, [Vec3; 3])> {
        let _ = (model, start_frame, end_frame, fraction, tag);
        None
    }
    fn key_overstrike_mode(&mut self) -> bool {
        false
    }
    fn set_key_overstrike_mode(&mut self, overstrike: bool) {
        let _ = overstrike;
    }
    fn cinematic(&mut self, call: sdk_types::Cinematic) -> i32 {
        let _ = call;
        0
    }

    /// Settle a suspended host call after its nested module
    /// call answered.
    fn resume(&mut self, call: UiCall, answer: UiAnswer) -> Result<UiStep, ModuleFault>;
}

/// The UI module. The engine owns the value and calls
/// [`UiModule::dispatch`].
pub trait UiModule {
    fn dispatch(&mut self, host: &mut dyn UiHost, call: UiCall) -> Result<UiAnswer, ModuleFault>;

    /// Whether this module loads from a `vm/ui.qvm`
    /// image. A native module is linked into the binary
    /// and names no image; the QVM adapter answers true
    /// so composition reads and forwards the image at
    /// menu load, the mixed-slot shape.
    fn needs_image(&self) -> bool {
        false
    }

    /// Load the module image composition read. Native
    /// modules ignore it; the QVM adapter loads its
    /// guest.
    fn load_image(&mut self, _image: &[u8]) -> Result<(), ModuleFault> {
        Ok(())
    }
}

/// Drive one re-entrant host step to completion: dispatch each
/// nested call against the module with the same host, resume
/// the host with the answer, and repeat until the host answers
/// done. This is the canonical loop module code writes around
/// `update_screen` and `cmd_execute_text`. Nesting past
/// [`sdk_types::MAX_NESTED_DEPTH`] in one resume chain faults
/// instead of looping. Module-driven recursion, where a nested
/// dispatch itself drives another step, is the host's to bound:
/// only the host sees every re-entry.
pub fn drive_ui_step(
    module: &mut dyn UiModule,
    host: &mut dyn UiHost,
    mut step: UiStep,
) -> Result<(), ModuleFault> {
    let mut depth = 0usize;
    loop {
        match step {
            HostStep::Done(()) => return Ok(()),
            HostStep::Nested(call) => {
                depth += 1;
                if depth > sdk_types::MAX_NESTED_DEPTH {
                    return Err(ModuleFault::fatal("nested ui call depth exceeded"));
                }
                let answer = module.dispatch(host, call)?;
                step = host.resume(call, answer)?;
            }
        }
    }
}
