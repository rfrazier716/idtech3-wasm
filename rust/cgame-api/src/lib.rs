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

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

pub use sdk_types::{
    CvarValue, EntityState, FontInfo, GlConfig, GlyphInfo, HostStep, ModelHandle, ModuleFault,
    PlayerState, RealTime, RefEntity, SceneView, ShaderHandle, SkinHandle, SoundHandle, Trace,
    UserCmd, Vec3,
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
    pub ping: i32,
    /// Area portal visibility bytes (`snapshot_t.areamask`).
    pub areamask: [u8; 32],
    pub player_state: &'a PlayerState,
    pub entities: &'a [EntityState],
    /// Reliable server command sequence carried by this snapshot.
    pub server_command_sequence: i32,
}

/// One polygon slice returned by [`CgameHost::mark_fragments`],
/// indexing into [`MarkFragments::points`] (stock `markFragment_t`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MarkFragment {
    pub first_point: i32,
    pub num_points: i32,
}

impl MarkFragment {
    /// Borrow this fragment's vertex slice from `all`, returning
    /// an empty slice if the indices are negative or out of range.
    pub fn points<'a>(&self, all: &'a [Vec3]) -> &'a [Vec3] {
        let Ok(start) = usize::try_from(self.first_point) else {
            return &[];
        };
        let Ok(len) = usize::try_from(self.num_points) else {
            return &[];
        };
        start
            .checked_add(len)
            .and_then(|end| all.get(start..end))
            .unwrap_or(&[])
    }
}

/// Decal polygon vertices and fragment slices projected onto
/// world surfaces by [`CgameHost::mark_fragments`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MarkFragments {
    pub points: Vec<Vec3>,
    pub fragments: Vec<MarkFragment>,
}

/// Sampled map light at a world point (`R_LightForPoint`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PointLight {
    /// Omnidirectional ambient RGB.
    pub ambient: Vec3,
    /// Directional RGB from `direction`.
    pub directed: Vec3,
    /// Unit vector toward the light source, or zero when unknown.
    pub direction: Vec3,
}

/// What the cgame may call on the engine.
pub trait CgameHost {
    fn print(&mut self, message: &str);
    fn milliseconds(&mut self) -> i32;

    fn cvar_register(&mut self, name: &str, default: &str, flags: u32) -> CvarValue;
    fn cvar_update(&mut self, name: &str) -> CvarValue;
    /// Set a cvar (`Cvar_SetSafe`). Faults on protected cvars.
    fn cvar_set(&mut self, name: &str, value: &str) -> Result<(), ModuleFault>;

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

    fn gl_config(&mut self) -> GlConfig;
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
    /// Project a polygon `points` along `projection` onto
    /// world geometry, bounded by `max_points` and
    /// `max_fragments` (`R_MarkFragments`).
    fn mark_fragments(
        &mut self,
        points: &[Vec3],
        projection: Vec3,
        max_points: usize,
        max_fragments: usize,
    ) -> MarkFragments;

    fn register_model(&mut self, name: &str) -> ModelHandle;
    fn register_skin(&mut self, name: &str) -> SkinHandle;
    fn register_shader(&mut self, name: &str) -> ShaderHandle;
    fn register_shader_no_mip(&mut self, name: &str) -> ShaderHandle;
    fn register_sound(&mut self, name: &str) -> SoundHandle;
    /// Register a font at `point_size` and return its glyph
    /// table (`R_RegisterFont`), or `None` if unavailable.
    fn register_font(&mut self, name: &str, point_size: i32) -> Option<Box<FontInfo>>;

    fn clear_scene(&mut self);
    fn add_ref_entity(&mut self, entity: &RefEntity);
    fn add_poly(&mut self, shader: ShaderHandle, verts: &[(Vec3, [f32; 2], [u8; 4])]);
    fn add_light(&mut self, origin: Vec3, intensity: f32, color: [f32; 3]);
    /// Sample ambient and directed map light at `point`
    /// (`R_LightForPoint`), or `None` when outside the light
    /// grid or no world is loaded.
    fn light_for_point(&mut self, point: Vec3) -> Option<PointLight>;
    /// Render the queued scene (`R_RenderScene`). Faults if
    /// no world model is loaded and `scene_flags::NOWORLDMODEL`
    /// is not set.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mark_fragment_slicing_handles_valid_and_out_of_range() {
        let out = MarkFragments {
            points: alloc::vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
            fragments: alloc::vec![
                MarkFragment {
                    first_point: 0,
                    num_points: 3,
                },
                MarkFragment {
                    first_point: -1,
                    num_points: 2,
                },
                MarkFragment {
                    first_point: 2,
                    num_points: 5,
                },
            ],
        };
        assert_eq!(out.fragments[0].points(&out.points).len(), 3);
        assert!(out.fragments[1].points(&out.points).is_empty());
        assert!(out.fragments[2].points(&out.points).is_empty());
    }

    #[test]
    fn cgame_host_contract_roundtrips_full_render_and_query_types() {
        struct MockCgameHost {
            world_loaded: bool,
            submitted_entities: Vec<RefEntity>,
            submitted_views: Vec<SceneView>,
            snap_ps: PlayerState,
            snap_entities: Vec<EntityState>,
        }

        impl CgameHost for MockCgameHost {
            fn print(&mut self, _message: &str) {}
            fn milliseconds(&mut self) -> i32 {
                100
            }
            fn cvar_register(&mut self, _name: &str, _default: &str, _flags: u32) -> CvarValue {
                CvarValue {
                    modification_count: 1,
                    ..CvarValue::default()
                }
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
            fn send_console_command(&mut self, _command: &str) -> Result<CgameStep, ModuleFault> {
                Ok(HostStep::Done(()))
            }
            fn add_command(&mut self, _name: &str) {}
            fn send_client_command(&mut self, _command: &str) {}
            fn update_screen(&mut self) -> Result<CgameStep, ModuleFault> {
                Ok(HostStep::Done(()))
            }
            fn gl_config(&mut self) -> GlConfig {
                GlConfig {
                    vid_width: 1280,
                    vid_height: 720,
                    window_aspect: 1280.0 / 720.0,
                    display_frequency: 60,
                    color_bits: 32,
                    ..GlConfig::default()
                }
            }
            fn configstring(&mut self, _index: usize) -> String {
                String::new()
            }
            fn current_snapshot_number(&mut self) -> (i32, i32) {
                (1, 100)
            }
            fn snapshot(&mut self, _number: i32) -> Option<SnapshotView<'_>> {
                Some(SnapshotView {
                    server_time_ms: 100,
                    snap_flags: 0,
                    ping: 25,
                    areamask: [0xff; 32],
                    player_state: &self.snap_ps,
                    entities: &self.snap_entities,
                    server_command_sequence: 4,
                })
            }
            fn server_command(&mut self, _number: i32) -> Option<String> {
                None
            }
            fn current_cmd_number(&mut self) -> i32 {
                0
            }
            fn user_cmd(&mut self, _number: i32) -> Option<UserCmd> {
                None
            }
            fn argv(&mut self) -> Vec<String> {
                Vec::new()
            }
            fn box_trace(
                &mut self,
                _start: Vec3,
                _mins: Vec3,
                _maxs: Vec3,
                _end: Vec3,
                _model: ModelHandle,
                _content_mask: i32,
            ) -> Trace {
                Trace::default()
            }
            fn point_contents(&mut self, _point: Vec3, _model: ModelHandle) -> i32 {
                0
            }
            fn inline_model(&mut self, index: i32) -> ModelHandle {
                ModelHandle::from_raw(index)
            }
            fn num_inline_models(&mut self) -> i32 {
                1
            }
            fn mark_fragments(
                &mut self,
                points: &[Vec3],
                _projection: Vec3,
                max_points: usize,
                max_fragments: usize,
            ) -> MarkFragments {
                if points.is_empty() || max_points == 0 || max_fragments == 0 {
                    return MarkFragments::default();
                }
                let take = points.len().min(max_points);
                MarkFragments {
                    points: points[..take].to_vec(),
                    fragments: alloc::vec![MarkFragment {
                        first_point: 0,
                        num_points: take as i32,
                    }],
                }
            }
            fn register_model(&mut self, _name: &str) -> ModelHandle {
                ModelHandle::from_raw(1)
            }
            fn register_skin(&mut self, _name: &str) -> SkinHandle {
                SkinHandle::from_raw(1)
            }
            fn register_shader(&mut self, _name: &str) -> ShaderHandle {
                ShaderHandle::from_raw(1)
            }
            fn register_shader_no_mip(&mut self, _name: &str) -> ShaderHandle {
                ShaderHandle::from_raw(1)
            }
            fn register_sound(&mut self, _name: &str) -> SoundHandle {
                SoundHandle::from_raw(1)
            }
            fn register_font(&mut self, name: &str, _point_size: i32) -> Option<Box<FontInfo>> {
                if name.is_empty() {
                    return None;
                }
                let mut font = Box::new(FontInfo {
                    glyph_scale: 1.0,
                    ..FontInfo::default()
                });
                font.glyphs[b'X' as usize].x_skip = 12;
                Some(font)
            }
            fn clear_scene(&mut self) {
                self.submitted_entities.clear();
            }
            fn add_ref_entity(&mut self, entity: &RefEntity) {
                self.submitted_entities.push(*entity);
            }
            fn add_poly(&mut self, _shader: ShaderHandle, _verts: &[(Vec3, [f32; 2], [u8; 4])]) {}
            fn add_light(&mut self, _origin: Vec3, _intensity: f32, _color: [f32; 3]) {}
            fn light_for_point(&mut self, point: Vec3) -> Option<PointLight> {
                if !self.world_loaded {
                    return None;
                }
                Some(PointLight {
                    ambient: [32.0, 32.0, 32.0],
                    directed: [128.0, 128.0, 128.0],
                    direction: point,
                })
            }
            fn render_scene(&mut self, view: &SceneView) -> Result<(), ModuleFault> {
                if !self.world_loaded && (view.rdflags & sdk_types::scene_flags::NOWORLDMODEL) == 0
                {
                    return Err(ModuleFault::drop("R_RenderScene: NULL worldmodel"));
                }
                self.submitted_views.push(*view);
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
            fn start_sound(
                &mut self,
                _origin: Option<Vec3>,
                _entity: i32,
                _channel: i32,
                _sound: SoundHandle,
            ) {
            }
            fn start_local_sound(&mut self, _sound: SoundHandle, _channel: i32) {}
            fn clear_looping_sounds(&mut self, _kill_all: bool) {}
            fn start_background_track(&mut self, _intro: &str, _loop_track: &str) {}
            fn stop_background_track(&mut self) {}
            fn read_file(&mut self, _name: &str) -> Option<Vec<u8>> {
                None
            }
            fn resume(
                &mut self,
                _call: CgameCall,
                _answer: CgameAnswer,
            ) -> Result<CgameStep, ModuleFault> {
                Ok(HostStep::Done(()))
            }
        }

        let mut host = MockCgameHost {
            world_loaded: false,
            submitted_entities: Vec::new(),
            submitted_views: Vec::new(),
            snap_ps: [sdk_types::Word::default(); 117],
            snap_entities: Vec::new(),
        };

        let snap = host.snapshot(1).unwrap();
        assert_eq!(snap.ping, 25);
        assert_eq!(snap.server_command_sequence, 4);
        assert_eq!(snap.areamask[0], 0xff);

        assert!(host.light_for_point([0.0, 0.0, 1.0]).is_none());
        let bad_view = SceneView::default();
        assert!(host.render_scene(&bad_view).is_err());

        let hud_view = SceneView {
            x: 0,
            y: 0,
            width: 320,
            height: 240,
            rdflags: sdk_types::scene_flags::NOWORLDMODEL,
            ..SceneView::default()
        };
        host.render_scene(&hud_view).unwrap();
        assert_eq!(host.submitted_views.len(), 1);

        host.world_loaded = true;
        let light = host.light_for_point([0.0, 0.0, 1.0]).unwrap();
        assert_eq!(light.directed, [128.0, 128.0, 128.0]);

        let marks = host.mark_fragments(
            &[[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [4.0, 4.0, 0.0]],
            [0.0, 0.0, -1.0],
            16,
            4,
        );
        assert_eq!(marks.fragments.len(), 1);
        assert_eq!(marks.fragments[0].points(&marks.points).len(), 3);

        let font = host.register_font("fonts/fontImage_16.dat", 16).unwrap();
        assert_eq!(font.glyphs[b'X' as usize].x_skip, 12);
        assert!(host.register_font("", 16).is_none());
        assert_eq!(host.gl_config().display_frequency, 60);
        assert!(host.cvar_set("cl_cdkey", "x").is_err());
    }
}
