//! The cgame module contract for single-binary SDK games:
//! what the engine calls on the client game, and what the
//! client game may call back, at trap-equivalent semantic
//! granularity.
//!
//! The cgame observes the world only through snapshots,
//! configstrings, and host collision queries. Its crate
//! cannot name the game contract or any engine crate, so
//! there is no path from cgame code to server entity state
//! except the serialized snapshot the engine hands it. That
//! separation is what prediction, demos, and multiplayer
//! rest on, and the dependency DAG is what enforces it.
//!
//! Re-entrant host calls return [`HostStep::Nested`]; see
//! `sdk-types` for the protocol. A screen update refreshes
//! through a nested draw call, and a console command sent
//! for immediate execution re-enters as a console-command
//! call, exactly the two re-entries the QVM cgame already
//! survives through its activation stack.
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
    CvarValue, EntityState, FontHandle, HostStep, ModelHandle, ModuleFault, PlayerState,
    ShaderHandle, SkinHandle, SoundHandle, Trace, UserCmd, Vec3,
};

/// Which eye a draw call renders, for stereo modes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StereoFrame {
    #[default]
    Center,
    Left,
    Right,
}

/// One entry into the cgame module: the `cgameExport_t`
/// calls a native cgame answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CgameCall {
    Init {
        server_message_num: i32,
        last_executed_server_command: i32,
        client_num: i32,
    },
    Shutdown,
    ConsoleCommand,
    DrawActiveFrame {
        server_time_ms: i32,
        stereo: StereoFrame,
        demo_playing: bool,
    },
    CrosshairPlayer,
    LastAttacker,
}

/// What a cgame call answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CgameAnswer {
    Done,
    ConsoleCommand { handled: bool },
    CrosshairPlayer(i32),
    LastAttacker(i32),
}

/// The step a re-entrant cgame host call returns.
pub type CgameStep = HostStep<(), CgameCall>;

/// A borrowed view of one snapshot: the player state and
/// the valid entity slice, read where they stand. The QVM
/// form copied a 53,772-byte struct into guest memory; a
/// native cgame borrows, and the borrow ends with the call
/// that took it.
#[derive(Clone, Copy, Debug)]
pub struct SnapshotView<'a> {
    pub server_time_ms: i32,
    pub snap_flags: i32,
    pub player_state: &'a PlayerState,
    pub entities: &'a [EntityState],
}

/// One entity submitted to the scene for this frame. The
/// fields are the stock `refEntity_t` ones a game sets;
/// renderer-private state is not part of the contract.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RefEntity {
    pub model: ModelHandle,
    pub origin: Vec3,
    pub axis: [Vec3; 3],
    pub frame: i32,
    pub old_origin: Vec3,
    pub old_frame: i32,
    pub backlerp: f32,
    pub skin: SkinHandle,
    pub custom_shader: ShaderHandle,
    pub shader_rgba: [u8; 4],
    pub shader_time: f32,
    pub radius: f32,
    pub rotation: f32,
    pub non_normalized_axes: bool,
}

impl Default for RefEntity {
    fn default() -> Self {
        Self {
            model: ModelHandle::default(),
            origin: [0.0; 3],
            axis: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            frame: 0,
            old_origin: [0.0; 3],
            old_frame: 0,
            backlerp: 0.0,
            skin: SkinHandle::default(),
            custom_shader: ShaderHandle::default(),
            shader_rgba: [255; 4],
            shader_time: 0.0,
            radius: 0.0,
            rotation: 0.0,
            non_normalized_axes: false,
        }
    }
}

/// What the cgame may call on the engine.
pub trait CgameHost {
    fn print(&mut self, message: &str);
    fn milliseconds(&mut self) -> i32;

    fn cvar_register(&mut self, name: &str, default: &str, flags: u32) -> CvarValue;
    fn cvar_update(&mut self, name: &str) -> CvarValue;
    fn cvar_set(&mut self, name: &str, value: &str);

    /// Run a console command now. Re-entrant: immediate
    /// execution can dispatch back into the cgame as a
    /// console-command call before this returns.
    fn send_console_command(&mut self, command: &str) -> Result<CgameStep, ModuleFault>;
    /// Claim a console command name for the cgame.
    fn add_command(&mut self, name: &str);
    /// Send a command to the server on the reliable channel.
    fn send_client_command(&mut self, command: &str);

    /// Update the screen now. Re-entrant: the screen order
    /// reaches a nested draw call, and the remaining screen
    /// calls settle after it through `resume`.
    fn update_screen(&mut self) -> Result<CgameStep, ModuleFault>;

    fn configstring(&mut self, index: usize) -> String;
    fn current_snapshot_number(&mut self) -> (i32, i32);
    fn snapshot(&mut self, number: i32) -> Option<SnapshotView<'_>>;
    fn server_command(&mut self, number: i32) -> Option<String>;
    fn current_cmd_number(&mut self) -> i32;
    fn user_cmd(&mut self, number: i32) -> Option<UserCmd>;
    fn argv(&mut self) -> Vec<String>;

    /// Collision queries against the loaded map and its
    /// inline models. The cgame never sees server entities;
    /// prediction traces the same world the server does.
    #[allow(clippy::too_many_arguments)]
    fn box_trace(
        &mut self,
        start: Vec3,
        mins: Vec3,
        maxs: Vec3,
        end: Vec3,
        model: ModelHandle,
        content_mask: i32,
    ) -> Trace;
    fn point_contents(&mut self, point: Vec3, model: ModelHandle) -> i32;
    fn inline_model(&mut self, index: i32) -> ModelHandle;
    fn num_inline_models(&mut self) -> i32;
    #[allow(clippy::too_many_arguments)]
    fn mark_fragments(
        &mut self,
        point: Vec3,
        projection: Vec3,
        radius: f32,
        max_points: usize,
    ) -> Vec<Vec3>;

    fn register_model(&mut self, name: &str) -> ModelHandle;
    fn register_skin(&mut self, name: &str) -> SkinHandle;
    fn register_shader(&mut self, name: &str) -> ShaderHandle;
    fn register_shader_no_mip(&mut self, name: &str) -> ShaderHandle;
    fn register_sound(&mut self, name: &str) -> SoundHandle;
    fn register_font(&mut self, name: &str, point_size: i32) -> FontHandle;

    fn clear_scene(&mut self);
    fn add_ref_entity(&mut self, entity: &RefEntity);
    fn add_poly(&mut self, shader: ShaderHandle, verts: &[(Vec3, [f32; 2], [u8; 4])]);
    fn add_light(&mut self, origin: Vec3, intensity: f32, color: [f32; 3]);
    fn render_scene(&mut self, view_origin: Vec3, view_axis: [Vec3; 3], fov: [f32; 2]);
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

    fn start_sound(&mut self, origin: Option<Vec3>, entity: i32, channel: i32, sound: SoundHandle);
    fn start_local_sound(&mut self, sound: SoundHandle, channel: i32);
    fn clear_looping_sounds(&mut self, kill_all: bool);
    fn start_background_track(&mut self, intro: &str, loop_track: &str);
    fn stop_background_track(&mut self);

    fn read_file(&mut self, name: &str) -> Option<Vec<u8>>;

    /// Settle a suspended host call after its nested module
    /// call answered.
    fn resume(&mut self, call: CgameCall, answer: CgameAnswer) -> Result<CgameStep, ModuleFault>;
}

/// The cgame module. The engine owns the value and calls
/// [`CgameModule::dispatch`].
pub trait CgameModule {
    fn dispatch(
        &mut self,
        host: &mut dyn CgameHost,
        call: CgameCall,
    ) -> Result<CgameAnswer, ModuleFault>;
}

/// Drive one re-entrant host step to completion: dispatch each
/// nested call against the module with the same host, resume
/// the host with the answer, and repeat until the host answers
/// done. This is the canonical loop module code writes around
/// `update_screen` and `send_console_command`. Nesting past
/// [`sdk_types::MAX_NESTED_DEPTH`] in one resume chain faults
/// instead of looping. Module-driven recursion, where a nested
/// dispatch itself drives another step, is the host's to bound:
/// only the host sees every re-entry.
pub fn drive_cgame_step(
    module: &mut dyn CgameModule,
    host: &mut dyn CgameHost,
    mut step: CgameStep,
) -> Result<(), ModuleFault> {
    let mut depth = 0usize;
    loop {
        match step {
            HostStep::Done(()) => return Ok(()),
            HostStep::Nested(call) => {
                depth += 1;
                if depth > sdk_types::MAX_NESTED_DEPTH {
                    return Err(ModuleFault::fatal("nested cgame call depth exceeded"));
                }
                let answer = module.dispatch(host, call)?;
                step = host.resume(call, answer)?;
            }
        }
    }
}
