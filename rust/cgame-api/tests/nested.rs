//! Nested-step re-entrancy proof for the cgame contract:
//! console commands executed now that dispatch back into cgame,
//! screen updates whose draw is a nested call (single-eye,
//! stereo Left+Right, and nested update-screen chains),
//! immediate queries during nested steps, fault unwinding at
//! depth, and both screen recursion and `MAX_NESTED_DEPTH`
//! bounds. Safe Rust only: no interior mutability, no statics.

use cgame_api::{
    CgameAnswer, CgameCall, CgameHost, CgameModule, CgameStep, CvarValue, FontInfo, GlConfig,
    HostStep, MarkFragments, ModelHandle, ModuleFault, PointLight, RealTime, RefEntity, SceneView,
    ShaderHandle, SkinHandle, SnapshotView, SoundHandle, StereoFrame, Trace, UserCmd, Vec3,
    drive_cgame_step,
};

#[derive(Clone, Copy, Debug)]
enum Pending {
    ScreenSingle,
    ScreenStereoLeft,
    ScreenStereoRight,
    Console,
    InfiniteChain,
}

/// Host fake with a proper LIFO pending stack so interleaved
/// screen updates and immediate console commands never overwrite
/// each other, enforcing both the C screen recursion cap (> 2)
/// and `MAX_NESTED_DEPTH`.
struct Host {
    log: Vec<String>,
    pending: Vec<Pending>,
    screen_depth: usize,
    console_depth: usize,
    stereo: bool,
    infinite_chain: bool,
    snap_ps: cgame_api::sdk_types::PlayerState,
}

impl Default for Host {
    fn default() -> Self {
        Self {
            log: Vec::new(),
            pending: Vec::new(),
            screen_depth: 0,
            console_depth: 0,
            stereo: false,
            infinite_chain: false,
            snap_ps: [cgame_api::sdk_types::Word::default(); 117],
        }
    }
}

impl cgame_api::LegacyCgame for Host {}
impl CgameHost for Host {
    fn print(&mut self, message: &str) {
        self.log.push(format!("print:{message}"));
    }
    fn milliseconds(&mut self) -> i32 {
        1000
    }
    fn send_console_command(&mut self, command: &str) -> Result<CgameStep, ModuleFault> {
        self.console_depth += 1;
        if self.console_depth > cgame_api::sdk_types::MAX_NESTED_DEPTH
            || self.pending.len() >= cgame_api::sdk_types::MAX_NESTED_DEPTH
        {
            self.console_depth -= 1;
            return Err(ModuleFault::fatal("nested console command depth exceeded"));
        }
        self.log.push(format!("console:{command}"));
        if self.infinite_chain {
            self.pending.push(Pending::InfiniteChain);
        } else {
            self.pending.push(Pending::Console);
        }
        Ok(HostStep::Nested(CgameCall::ConsoleCommand))
    }
    fn update_screen(&mut self) -> Result<CgameStep, ModuleFault> {
        self.screen_depth += 1;
        if self.screen_depth > 2 {
            self.screen_depth = 0;
            return Err(ModuleFault::fatal("SCR_UpdateScreen: recursively called"));
        }
        self.log.push("screen:begin".to_string());
        self.log.push("screen:ui-fullscreen".to_string());
        if self.stereo {
            self.pending.push(Pending::ScreenStereoLeft);
            Ok(HostStep::Nested(CgameCall::DrawActiveFrame {
                server_time_ms: 1000,
                stereo: StereoFrame::Left,
                demo_playing: false,
            }))
        } else {
            self.pending.push(Pending::ScreenSingle);
            Ok(HostStep::Nested(CgameCall::DrawActiveFrame {
                server_time_ms: 1000,
                stereo: StereoFrame::Center,
                demo_playing: false,
            }))
        }
    }
    fn resume(&mut self, call: CgameCall, answer: CgameAnswer) -> Result<CgameStep, ModuleFault> {
        let Some(top) = self.pending.pop() else {
            return Err(ModuleFault::fatal(format!(
                "resume {call:?} with empty pending stack"
            )));
        };
        match top {
            Pending::ScreenSingle | Pending::ScreenStereoRight => {
                self.screen_depth = self.screen_depth.saturating_sub(1);
                self.log.push("screen:console-draw".to_string());
                self.log.push("screen:end".to_string());
                Ok(HostStep::Done(()))
            }
            Pending::ScreenStereoLeft => {
                self.log.push("screen:begin-right".to_string());
                self.pending.push(Pending::ScreenStereoRight);
                Ok(HostStep::Nested(CgameCall::DrawActiveFrame {
                    server_time_ms: 1000,
                    stereo: StereoFrame::Right,
                    demo_playing: false,
                }))
            }
            Pending::Console => {
                self.console_depth = self.console_depth.saturating_sub(1);
                self.log.push(format!("console-done:{answer:?}"));
                Ok(HostStep::Done(()))
            }
            Pending::InfiniteChain => {
                self.pending.push(Pending::InfiniteChain);
                Ok(HostStep::Nested(call))
            }
        }
    }

    fn cvar_register(&mut self, _n: &str, _d: &str, _f: u32) -> CvarValue {
        CvarValue::default()
    }
    fn cvar_update(&mut self, _n: &str) -> CvarValue {
        CvarValue::default()
    }
    fn cvar_set(&mut self, name: &str, _value: &str) -> Result<(), ModuleFault> {
        if name == "cl_cdkey" {
            return Err(ModuleFault::drop("protected cvar"));
        }
        Ok(())
    }
    fn add_command(&mut self, _n: &str) {}
    fn send_client_command(&mut self, _c: &str) {}
    fn gl_config(&mut self) -> GlConfig {
        GlConfig {
            vid_width: 1280,
            vid_height: 720,
            window_aspect: 1280.0 / 720.0,
            ..GlConfig::default()
        }
    }
    fn configstring(&mut self, _i: usize) -> String {
        String::new()
    }
    fn current_snapshot_number(&mut self) -> (i32, i32) {
        (7, 1000)
    }
    fn snapshot(&mut self, number: i32) -> Option<SnapshotView<'_>> {
        (number == 7).then_some(SnapshotView {
            server_time_ms: 1000,
            snap_flags: 0,
            ping: 20,
            areamask: [0; 32],
            player_state: &self.snap_ps,
            entities: &[],
            server_command_sequence: 3,
        })
    }
    fn server_command(&mut self, _n: i32) -> Option<String> {
        None
    }
    fn current_cmd_number(&mut self) -> i32 {
        0
    }
    fn user_cmd(&mut self, _n: i32) -> Option<UserCmd> {
        None
    }
    fn argv(&mut self) -> Vec<String> {
        vec![String::from("scores")]
    }
    fn box_trace(
        &mut self,
        _s: Vec3,
        _mins: Vec3,
        _maxs: Vec3,
        _e: Vec3,
        _m: ModelHandle,
        _mask: i32,
    ) -> Trace {
        self.log.push("query:box_trace".to_string());
        Trace {
            fraction: 0.75,
            ..Trace::default()
        }
    }
    fn capsule_trace(
        &mut self,
        s: Vec3,
        mins: Vec3,
        maxs: Vec3,
        e: Vec3,
        m: ModelHandle,
        mask: i32,
    ) -> Trace {
        self.box_trace(s, mins, maxs, e, m, mask)
    }
    fn point_contents(&mut self, _p: Vec3, _m: ModelHandle) -> i32 {
        0
    }
    fn inline_model(&mut self, _i: i32) -> ModelHandle {
        ModelHandle::default()
    }
    fn num_inline_models(&mut self) -> i32 {
        0
    }
    fn mark_fragments(
        &mut self,
        _points: &[Vec3],
        _projection: Vec3,
        _max_points: usize,
        _max_fragments: usize,
    ) -> MarkFragments {
        MarkFragments::default()
    }
    fn register_model(&mut self, _n: &str) -> ModelHandle {
        ModelHandle::default()
    }
    fn register_skin(&mut self, _n: &str) -> SkinHandle {
        SkinHandle::default()
    }
    fn register_shader(&mut self, _n: &str) -> ShaderHandle {
        ShaderHandle::default()
    }
    fn register_shader_no_mip(&mut self, _n: &str) -> ShaderHandle {
        ShaderHandle::default()
    }
    fn register_sound(&mut self, _n: &str) -> SoundHandle {
        SoundHandle::default()
    }
    fn register_font(&mut self, _n: &str, _p: i32) -> Option<Box<FontInfo>> {
        None
    }
    fn clear_scene(&mut self) {}
    fn add_ref_entity(&mut self, _e: &RefEntity) {}
    fn add_poly(&mut self, _s: ShaderHandle, _v: &[(Vec3, [f32; 2], [u8; 4])]) {}
    fn add_light(&mut self, _o: Vec3, _i: f32, _c: [f32; 3]) {}
    fn light_for_point(&mut self, _point: Vec3) -> Option<PointLight> {
        Some(PointLight {
            ambient: [16.0; 3],
            directed: [64.0; 3],
            direction: [0.0, 0.0, 1.0],
        })
    }
    fn render_scene(&mut self, _view: &SceneView) -> Result<(), ModuleFault> {
        Ok(())
    }
    fn set_color(&mut self, _c: Option<[f32; 4]>) {}
    fn draw_stretch_pic(
        &mut self,
        _x: f32,
        _y: f32,
        _w: f32,
        _h: f32,
        _s1: f32,
        _t1: f32,
        _s2: f32,
        _t2: f32,
        _s: ShaderHandle,
    ) {
    }
    fn start_sound(&mut self, _o: Option<Vec3>, _e: i32, _c: i32, _s: SoundHandle) {}
    fn start_local_sound(&mut self, _s: SoundHandle, _c: i32) {}
    fn clear_looping_sounds(&mut self, _k: bool) {}
    fn start_background_track(&mut self, _i: &str, _l: &str) {}
    fn stop_background_track(&mut self) {}
    fn read_file(&mut self, _n: &str) -> Option<Vec<u8>> {
        None
    }
    fn real_time(&mut self) -> RealTime {
        RealTime::default()
    }
    fn args_string(&mut self) -> String {
        String::new()
    }
    fn write_file(&mut self, _name: &str, _bytes: &[u8]) -> bool {
        false
    }
    fn remove_command(&mut self, _name: &str) {}
    fn load_map(&mut self, _name: &str) -> Result<(), ModuleFault> {
        Ok(())
    }
    fn temp_model(&mut self, _mins: Vec3, _maxs: Vec3, _capsule: bool) -> ModelHandle {
        ModelHandle::default()
    }
    fn transformed_box_trace(
        &mut self,
        _start: Vec3,
        _mins: Vec3,
        _maxs: Vec3,
        _end: Vec3,
        _model: ModelHandle,
        _content_mask: i32,
        _origin: Vec3,
        _angles: Vec3,
        _capsule: bool,
    ) -> Trace {
        Trace::default()
    }
    fn transformed_point_contents(
        &mut self,
        _point: Vec3,
        _model: ModelHandle,
        _origin: Vec3,
        _angles: Vec3,
    ) -> i32 {
        0
    }
    fn in_pvs(&mut self, _eye: Vec3, _target: Vec3) -> bool {
        true
    }
    fn entity_token(&mut self) -> Option<String> {
        None
    }
    fn model_bounds(&mut self, _model: ModelHandle) -> (Vec3, Vec3) {
        ([0.0; 3], [0.0; 3])
    }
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
    fn game_state(&mut self) -> Vec<String> {
        Vec::new()
    }
    fn set_user_cmd_value(&mut self, _state_value: i32, _sensitivity: f32) {}
    fn key_is_down(&mut self, _key: i32) -> bool {
        false
    }
    fn key_catcher(&mut self) -> i32 {
        0
    }
    fn set_key_catcher(&mut self, _catcher: i32) {}
    fn key_for_binding(&mut self, _binding: &str) -> i32 {
        -1
    }
    fn add_polys(&mut self, _shader: ShaderHandle, _polys: &[Vec<(Vec3, [f32; 2], [u8; 4])>]) {}
    fn add_additive_light(&mut self, _origin: Vec3, _intensity: f32, _color: [f32; 3]) {}
    fn remap_shader(&mut self, _old: &str, _new: &str, _time_offset: &str) {}
    fn add_looping_sound(
        &mut self,
        _entity: i32,
        _origin: Vec3,
        _velocity: Vec3,
        _sound: SoundHandle,
        _real: bool,
    ) {
    }
    fn stop_looping_sound(&mut self, _entity: i32) {}
    fn update_entity_position(&mut self, _entity: i32, _origin: Vec3) {}
    fn respatialize(&mut self, _entity: i32, _origin: Vec3, _axis: [Vec3; 3], _in_water: bool) {}
    fn cinematic(&mut self, _call: cgame_api::sdk_types::Cinematic) -> i32 {
        0
    }
}

/// Cgame fake exercising single draw, stereo draw, nested
/// update_screen chains, interleaved console + immediate
/// queries during nested draw, and unbounded console chaining.
#[derive(Default)]
struct Cgame {
    draws: i32,
    eyes: Vec<StereoFrame>,
    console_calls: i32,
    chain_console: bool,
    fail_draw: bool,
    /// How many nested `update_screen` calls to issue from inside
    /// `DrawActiveFrame`.
    nested_screen_budget: usize,
    interleave_console_in_draw: bool,
    query_in_draw: bool,
}

impl CgameModule for Cgame {
    fn dispatch(
        &mut self,
        host: &mut dyn CgameHost,
        call: CgameCall,
    ) -> Result<CgameAnswer, ModuleFault> {
        match call {
            CgameCall::DrawActiveFrame { stereo, .. } => {
                self.draws += 1;
                self.eyes.push(stereo);
                if self.fail_draw {
                    return Err(ModuleFault::drop("draw refused"));
                }
                if self.query_in_draw {
                    let hit = host.box_trace(
                        [0.0; 3],
                        [0.0; 3],
                        [0.0; 3],
                        [10.0, 0.0, 0.0],
                        ModelHandle::default(),
                        1,
                    );
                    assert_eq!(hit.fraction, 0.75);
                    assert_eq!(host.gl_config().vid_width, 1280);
                    let snap = host.snapshot(7).expect("snapshot available");
                    assert_eq!(snap.ping, 20);
                    assert!(host.light_for_point([0.0; 3]).is_some());
                }
                if self.interleave_console_in_draw && self.console_calls == 0 {
                    let step = host.send_console_command("scores")?;
                    drive_cgame_step(self, host, step)?;
                }
                if self.nested_screen_budget > 0 {
                    self.nested_screen_budget -= 1;
                    let step = host.update_screen()?;
                    drive_cgame_step(self, host, step)?;
                }
                host.print("draw");
                Ok(CgameAnswer::Done)
            }
            CgameCall::ConsoleCommand => {
                self.console_calls += 1;
                if self.chain_console {
                    let step = host.send_console_command("again")?;
                    drive_cgame_step(self, host, step)?;
                }
                Ok(CgameAnswer::ConsoleCommand { handled: true })
            }
            _ => Ok(CgameAnswer::Done),
        }
    }
}

#[test]
fn update_screen_nests_the_draw_and_settles_in_order() {
    let mut cgame = Cgame::default();
    let mut host = Host::default();
    let step = host.update_screen().unwrap();
    drive_cgame_step(&mut cgame, &mut host, step).unwrap();
    assert_eq!(cgame.draws, 1);
    assert_eq!(host.screen_depth, 0);
    assert_eq!(
        host.log,
        vec![
            "screen:begin",
            "screen:ui-fullscreen",
            "print:draw",
            "screen:console-draw",
            "screen:end",
        ]
    );
}

#[test]
fn stereo_update_screen_nests_left_then_right_in_one_chain() {
    let mut cgame = Cgame::default();
    let mut host = Host {
        stereo: true,
        ..Host::default()
    };
    let step = host.update_screen().unwrap();
    drive_cgame_step(&mut cgame, &mut host, step).unwrap();
    assert_eq!(cgame.eyes, vec![StereoFrame::Left, StereoFrame::Right]);
    assert_eq!(host.screen_depth, 0);
    assert!(host.pending.is_empty());
    assert_eq!(
        host.log,
        vec![
            "screen:begin",
            "screen:ui-fullscreen",
            "print:draw",
            "screen:begin-right",
            "print:draw",
            "screen:console-draw",
            "screen:end",
        ]
    );
}

#[test]
fn nested_update_screen_chain_allows_depth_two_and_faults_at_depth_three() {
    // Depth 2: outer update_screen -> DrawActiveFrame -> inner
    // update_screen -> inner DrawActiveFrame -> LIFO settle.
    let mut cgame = Cgame {
        nested_screen_budget: 1,
        ..Cgame::default()
    };
    let mut host = Host::default();
    let step = host.update_screen().unwrap();
    drive_cgame_step(&mut cgame, &mut host, step).unwrap();
    assert_eq!(cgame.draws, 2);
    assert_eq!(host.screen_depth, 0);
    assert!(host.pending.is_empty());

    // Depth 3: faults cleanly with C wording instead of panicking.
    let mut cgame = Cgame {
        nested_screen_budget: 2,
        ..Cgame::default()
    };
    let mut host = Host::default();
    let step = host.update_screen().unwrap();
    let fault = drive_cgame_step(&mut cgame, &mut host, step).unwrap_err();
    assert!(fault.is_fatal());
    assert_eq!(fault.message(), "SCR_UpdateScreen: recursively called");
    assert_eq!(host.screen_depth, 0);
}

#[test]
fn interleaved_screen_console_and_immediate_queries_settle_in_order() {
    let mut cgame = Cgame {
        interleave_console_in_draw: true,
        query_in_draw: true,
        ..Cgame::default()
    };
    let mut host = Host::default();
    let step = host.update_screen().unwrap();
    drive_cgame_step(&mut cgame, &mut host, step).unwrap();
    assert_eq!(cgame.draws, 1);
    assert_eq!(cgame.console_calls, 1);
    assert!(host.pending.is_empty());
    assert_eq!(
        host.log,
        vec![
            "screen:begin",
            "screen:ui-fullscreen",
            "query:box_trace",
            "console:scores",
            "console-done:ConsoleCommand { handled: true }",
            "print:draw",
            "screen:console-draw",
            "screen:end",
        ]
    );
}

#[test]
fn nested_console_command_dispatches_back_into_the_cgame() {
    let mut cgame = Cgame::default();
    let mut host = Host::default();
    let step = host.send_console_command("cg_draw2d 1").unwrap();
    drive_cgame_step(&mut cgame, &mut host, step).unwrap();
    assert_eq!(cgame.console_calls, 1);
    assert_eq!(
        host.log,
        vec![
            "console:cg_draw2d 1",
            "console-done:ConsoleCommand { handled: true }",
        ]
    );
}

#[test]
fn fault_in_nested_draw_unwinds_without_settling_the_screen() {
    let mut cgame = Cgame {
        fail_draw: true,
        ..Cgame::default()
    };
    let mut host = Host::default();
    let step = host.update_screen().unwrap();
    let fault = drive_cgame_step(&mut cgame, &mut host, step).unwrap_err();
    assert_eq!(fault, ModuleFault::drop("draw refused"));
    assert_eq!(host.log, vec!["screen:begin", "screen:ui-fullscreen"]);
}

#[test]
fn console_chaining_faults_at_the_depth_limit_instead_of_recursing() {
    let mut cgame = Cgame {
        chain_console: true,
        ..Cgame::default()
    };
    let mut host = Host::default();
    let step = host.send_console_command("loop").unwrap();
    let fault = drive_cgame_step(&mut cgame, &mut host, step).unwrap_err();
    assert!(fault.is_fatal());
    assert_eq!(fault.message(), "nested console command depth exceeded");
    assert_eq!(
        cgame.console_calls as usize,
        cgame_api::sdk_types::MAX_NESTED_DEPTH
    );
}

#[test]
fn driver_resume_chain_faults_cleanly_past_max_nested_depth() {
    let mut cgame = Cgame::default();
    let mut host = Host {
        infinite_chain: true,
        ..Host::default()
    };
    let step = host.send_console_command("chain").unwrap();
    let fault = drive_cgame_step(&mut cgame, &mut host, step).unwrap_err();
    assert!(fault.is_fatal());
    assert_eq!(fault.message(), "nested cgame call depth exceeded");
    assert_eq!(
        cgame.console_calls as usize,
        cgame_api::sdk_types::MAX_NESTED_DEPTH
    );
}
