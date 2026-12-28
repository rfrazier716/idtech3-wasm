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

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

pub use sdk_types::{
    CvarValue, ExecMode, FontInfo, GlConfig, GlyphInfo, HostStep, ModelHandle, ModuleFault,
    RealTime, RefEntity, SceneView, ShaderHandle, SkinHandle, SoundHandle, Vec3,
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

/// Stock connection states (`connstate_t`, `q_shared.h`).
pub mod conn_state {
    pub const UNINITIALIZED: i32 = 0;
    pub const DISCONNECTED: i32 = 1;
    pub const AUTHORIZING: i32 = 2;
    pub const CONNECTING: i32 = 3;
    pub const CHALLENGING: i32 = 4;
    pub const CONNECTED: i32 = 5;
    pub const LOADING: i32 = 6;
    pub const PRIMED: i32 = 7;
    pub const ACTIVE: i32 = 8;
    pub const CINEMATIC: i32 = 9;
}

/// The client state a menu reads: connection state, packet
/// counter, client seat, server identity, and status text
/// (`uiClientState_t`).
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
    /// Set a cvar (`Cvar_SetSafe`). Faults on protected cvars.
    fn cvar_set(&mut self, name: &str, value: &str) -> Result<(), ModuleFault>;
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
    /// Register a font at `point_size` and return its glyph
    /// table (`R_RegisterFont`), or `None` if unavailable.
    fn register_font(&mut self, name: &str, point_size: i32) -> Option<Box<FontInfo>>;
    fn model_bounds(&mut self, model: ModelHandle) -> (Vec3, Vec3);
    fn clear_scene(&mut self);
    fn add_ref_entity(&mut self, entity: &RefEntity);
    /// Render the queued 3D scene (`R_RenderScene`). Menus
    /// drawing standalone models pass `scene_flags::NOWORLDMODEL`.
    fn render_scene(&mut self, view: &SceneView) -> Result<(), ModuleFault>;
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

    /// Wall-clock reading (`UI_REAL_TIME`): epoch seconds plus
    /// broken-down `qtime_t` fields.
    fn real_time(&mut self) -> RealTime;
    /// Set a numeric cvar (`Cvar_SetValue`). Faults on protected cvars.
    fn cvar_set_value(&mut self, name: &str, value: f32) -> Result<(), ModuleFault>;
    /// Reset a cvar to its default. Faults on protected cvars.
    fn cvar_reset(&mut self, name: &str) -> Result<(), ModuleFault>;
    /// Register/create a cvar (`UI_CVAR_CREATE`). Faults on protected cvars.
    fn cvar_create(&mut self, name: &str, value: &str, flags: u32) -> Result<(), ModuleFault>;
    /// Cvars with the given flag bits as one info string.
    fn cvar_info_string(&mut self, flags: u32) -> String;
    fn write_file(&mut self, name: &str, bytes: &[u8]) -> bool;
    fn add_poly(&mut self, shader: ShaderHandle, verts: &[(Vec3, [f32; 2], [u8; 4])]);
    fn add_light(&mut self, origin: Vec3, intensity: f32, color: [f32; 3]);
    fn lerp_tag(
        &mut self,
        model: ModelHandle,
        start_frame: i32,
        end_frame: i32,
        fraction: f32,
        tag: &str,
    ) -> Option<(Vec3, [Vec3; 3])>;
    fn key_overstrike_mode(&mut self) -> bool;
    fn set_key_overstrike_mode(&mut self, overstrike: bool);
    fn cinematic(&mut self, call: sdk_types::Cinematic) -> i32;

    /// Settle a suspended host call after its nested module
    /// call answered.
    fn resume(&mut self, call: UiCall, answer: UiAnswer) -> Result<UiStep, ModuleFault>;
}

/// The UI module. The engine owns the value and calls
/// [`UiModule::dispatch`].
pub trait UiModule {
    fn dispatch(&mut self, host: &mut dyn UiHost, call: UiCall) -> Result<UiAnswer, ModuleFault>;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_host_contract_carries_conn_state_gl_config_fonts_and_3d_scenes() {
        struct MockUiHost {
            entities: Vec<RefEntity>,
            views: Vec<SceneView>,
        }

        impl LegacyUi for MockUiHost {}

        impl UiHost for MockUiHost {
            fn print(&mut self, _message: &str) {}
            fn milliseconds(&mut self) -> i32 {
                0
            }
            fn cvar_register(&mut self, _name: &str, _default: &str, _flags: u32) -> CvarValue {
                CvarValue::default()
            }
            fn cvar_update(&mut self, _name: &str) -> CvarValue {
                CvarValue::default()
            }
            fn cvar_set(&mut self, name: &str, _value: &str) -> Result<(), ModuleFault> {
                if name == "cl_cdkey" {
                    return Err(ModuleFault::drop("protected cvar"));
                }
                Ok(())
            }
            fn cvar_string(&mut self, _name: &str) -> String {
                String::new()
            }
            fn cvar_value(&mut self, _name: &str) -> f32 {
                0.0
            }
            fn cmd_execute_text(
                &mut self,
                _mode: ExecMode,
                _command: &str,
            ) -> Result<UiStep, ModuleFault> {
                Ok(HostStep::Done(()))
            }
            fn argv(&mut self) -> Vec<String> {
                Vec::new()
            }
            fn update_screen(&mut self) -> Result<UiStep, ModuleFault> {
                Ok(HostStep::Done(()))
            }
            fn gl_config(&mut self) -> GlConfig {
                GlConfig {
                    renderer_string: String::from("WebGL2"),
                    vid_width: 1280,
                    vid_height: 720,
                    window_aspect: 1280.0 / 720.0,
                    display_frequency: 60,
                    is_fullscreen: false,
                    ..GlConfig::default()
                }
            }
            fn client_state(&mut self) -> ClientState {
                ClientState {
                    conn_state: conn_state::ACTIVE,
                    connect_packet_count: 2,
                    client_num: 0,
                    server_name: String::from("localhost"),
                    update_info_string: String::new(),
                    message_string: String::from("ready"),
                }
            }
            fn configstring(&mut self, _index: usize) -> String {
                String::new()
            }
            fn clipboard(&mut self) -> String {
                String::new()
            }
            fn register_model(&mut self, _name: &str) -> ModelHandle {
                ModelHandle::from_raw(1)
            }
            fn register_skin(&mut self, _name: &str) -> SkinHandle {
                SkinHandle::from_raw(1)
            }
            fn register_shader_no_mip(&mut self, _name: &str) -> ShaderHandle {
                ShaderHandle::from_raw(1)
            }
            fn register_font(&mut self, _name: &str, _point_size: i32) -> Option<Box<FontInfo>> {
                Some(Box::new(FontInfo {
                    glyph_scale: 0.75,
                    ..FontInfo::default()
                }))
            }
            fn model_bounds(&mut self, _model: ModelHandle) -> (Vec3, Vec3) {
                ([-1.0; 3], [1.0; 3])
            }
            fn clear_scene(&mut self) {
                self.entities.clear();
            }
            fn add_ref_entity(&mut self, entity: &RefEntity) {
                self.entities.push(*entity);
            }
            fn render_scene(&mut self, view: &SceneView) -> Result<(), ModuleFault> {
                if (view.rdflags & sdk_types::scene_flags::NOWORLDMODEL) == 0 {
                    return Err(ModuleFault::drop("R_RenderScene: NULL worldmodel"));
                }
                self.views.push(*view);
                Ok(())
            }
            fn set_color(&mut self, _color: Option<[f32; 4]>) {}
            fn draw_stretch_pic(
                &mut self,
                _x: f32,
                _y: f32,
                _width: f32,
                _height: f32,
                _s1: f32,
                _t1: f32,
                _s2: f32,
                _t2: f32,
                _shader: ShaderHandle,
            ) {
            }
            fn remap_shader(&mut self, _old: &str, _new: &str, _time_offset: &str) {}
            fn register_sound(&mut self, _name: &str) -> SoundHandle {
                SoundHandle::from_raw(1)
            }
            fn start_local_sound(&mut self, _sound: SoundHandle, _channel: i32) {}
            fn start_background_track(&mut self, _intro: &str, _loop_track: &str) {}
            fn stop_background_track(&mut self) {}
            fn key_is_down(&mut self, _key: i32) -> bool {
                false
            }
            fn key_binding(&mut self, _key: i32) -> String {
                String::new()
            }
            fn set_key_binding(&mut self, _key: i32, _binding: &str) {}
            fn key_name(&mut self, _key: i32) -> String {
                String::new()
            }
            fn key_catcher(&mut self) -> i32 {
                0
            }
            fn set_key_catcher(&mut self, _catcher: i32) {}
            fn clear_key_states(&mut self) {}
            fn read_file(&mut self, _name: &str) -> Option<Vec<u8>> {
                None
            }
            fn file_list(&mut self, _directory: &str, _extension: &str) -> Vec<String> {
                Vec::new()
            }
            fn real_time(&mut self) -> RealTime {
                RealTime::default()
            }
            fn cvar_set_value(&mut self, name: &str, _value: f32) -> Result<(), ModuleFault> {
                if name == "cl_cdkey" {
                    return Err(ModuleFault::drop("protected cvar"));
                }
                Ok(())
            }
            fn cvar_reset(&mut self, name: &str) -> Result<(), ModuleFault> {
                if name == "cl_cdkey" {
                    return Err(ModuleFault::drop("protected cvar"));
                }
                Ok(())
            }
            fn cvar_create(
                &mut self,
                name: &str,
                _value: &str,
                _flags: u32,
            ) -> Result<(), ModuleFault> {
                if name == "cl_cdkey" {
                    return Err(ModuleFault::drop("protected cvar"));
                }
                Ok(())
            }
            fn cvar_info_string(&mut self, _flags: u32) -> String {
                String::new()
            }
            fn write_file(&mut self, _name: &str, _bytes: &[u8]) -> bool {
                false
            }
            fn add_poly(&mut self, _shader: ShaderHandle, _verts: &[(Vec3, [f32; 2], [u8; 4])]) {}
            fn add_light(&mut self, _origin: Vec3, _intensity: f32, _color: [f32; 3]) {}
            fn lerp_tag(
                &mut self,
                _model: ModelHandle,
                _start_frame: i32,
                _end_frame: i32,
                _fraction: f32,
                _tag: &str,
            ) -> Option<(Vec3, [Vec3; 3])> {
                None
            }
            fn key_overstrike_mode(&mut self) -> bool {
                false
            }
            fn set_key_overstrike_mode(&mut self, _overstrike: bool) {}
            fn cinematic(&mut self, _call: sdk_types::Cinematic) -> i32 {
                0
            }
            fn resume(&mut self, _call: UiCall, _answer: UiAnswer) -> Result<UiStep, ModuleFault> {
                Ok(HostStep::Done(()))
            }
        }

        let mut host = MockUiHost {
            entities: Vec::new(),
            views: Vec::new(),
        };
        let state = host.client_state();
        assert_eq!(state.conn_state, conn_state::ACTIVE);
        assert_eq!(state.server_name, "localhost");
        assert_eq!(host.gl_config().renderer_string, "WebGL2");
        assert_eq!(
            host.register_font("fonts/ui.dat", 16).unwrap().glyph_scale,
            0.75
        );

        let ent = RefEntity {
            renderfx: sdk_types::render_fx::NOSHADOW,
            ..RefEntity::default()
        };
        host.add_ref_entity(&ent);
        assert_eq!(host.entities.len(), 1);
        assert!(host.render_scene(&SceneView::default()).is_err());
        host.render_scene(&SceneView {
            x: 100,
            y: 50,
            width: 200,
            height: 300,
            rdflags: sdk_types::scene_flags::NOWORLDMODEL,
            ..SceneView::default()
        })
        .unwrap();
        assert_eq!(host.views.len(), 1);
        assert!(host.cvar_set("cl_cdkey", "x").is_err());
    }
}
