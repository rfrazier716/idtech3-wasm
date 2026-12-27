//! Nested-step re-entrancy proof for the cgame contract: a
//! console command executed now that dispatches back into the
//! cgame, a screen update whose draw is a nested call with
//! the remaining screen calls settling after it, fault
//! unwinding at depth, and the depth limit. Safe Rust only:
//! no interior mutability, no statics.

use cgame_api::{
    CgameAnswer, CgameCall, CgameHost, CgameModule, CgameStep, CvarValue, FontHandle, HostStep,
    ModelHandle, ModuleFault, RefEntity, ShaderHandle, SkinHandle, SnapshotView, SoundHandle,
    StereoFrame, Trace, UserCmd, Vec3, drive_cgame_step,
};

/// Host fake with the two re-entries the QVM cgame already
/// survives: immediate console execution and screen update.
/// Screen calls after the nested draw settle in `resume`, in
/// the order `cl_scrn.c` performs them.
#[derive(Default)]
struct Host {
    log: Vec<String>,
    pending: Option<&'static str>,
    console_depth: usize,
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
        // The host bounds module-driven recursion: it sees
        // every re-entry, where one driver invocation sees
        // only its own resume chain.
        self.console_depth += 1;
        if self.console_depth > cgame_api::sdk_types::MAX_NESTED_DEPTH {
            return Err(ModuleFault::fatal("nested console command depth exceeded"));
        }
        self.log.push(format!("console:{command}"));
        self.pending = Some("console");
        Ok(HostStep::Nested(CgameCall::ConsoleCommand))
    }
    fn update_screen(&mut self) -> Result<CgameStep, ModuleFault> {
        self.log.push("screen:begin".to_string());
        self.log.push("screen:ui-fullscreen".to_string());
        self.pending = Some("screen");
        Ok(HostStep::Nested(CgameCall::DrawActiveFrame {
            server_time_ms: 1000,
            stereo: StereoFrame::Center,
            demo_playing: false,
        }))
    }
    fn resume(&mut self, call: CgameCall, answer: CgameAnswer) -> Result<CgameStep, ModuleFault> {
        match self.pending.take() {
            Some("screen") => {
                self.log.push("screen:console-draw".to_string());
                self.log.push("screen:end".to_string());
            }
            Some("console") => {
                self.console_depth -= 1;
                self.log.push(format!("console-done:{answer:?}"));
            }
            other => panic!("resume {call:?} with pending {other:?}"),
        }
        Ok(HostStep::Done(()))
    }

    fn cvar_register(&mut self, _n: &str, _d: &str, _f: u32) -> CvarValue {
        CvarValue::default()
    }
    fn cvar_update(&mut self, _n: &str) -> CvarValue {
        CvarValue::default()
    }
    fn cvar_set(&mut self, _n: &str, _v: &str) {}
    fn add_command(&mut self, _n: &str) {}
    fn send_client_command(&mut self, _c: &str) {}
    fn configstring(&mut self, _i: usize) -> String {
        String::new()
    }
    fn current_snapshot_number(&mut self) -> (i32, i32) {
        (0, 0)
    }
    fn snapshot(&mut self, _n: i32) -> Option<SnapshotView<'_>> {
        None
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
        Vec::new()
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
        Trace::default()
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
    fn mark_fragments(&mut self, _p: Vec3, _proj: Vec3, _r: f32, _max: usize) -> Vec<Vec3> {
        Vec::new()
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
    fn register_font(&mut self, _n: &str, _p: i32) -> FontHandle {
        FontHandle::default()
    }
    fn clear_scene(&mut self) {}
    fn add_ref_entity(&mut self, _e: &RefEntity) {}
    fn add_poly(&mut self, _s: ShaderHandle, _v: &[(Vec3, [f32; 2], [u8; 4])]) {}
    fn add_light(&mut self, _o: Vec3, _i: f32, _c: [f32; 3]) {}
    fn render_scene(&mut self, _o: Vec3, _a: [Vec3; 3], _fov: [f32; 2]) {}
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
}

/// Cgame fake. A draw that needs the screen updated now, and
/// a console command that chains into another immediate
/// command, the two shapes that re-enter in C.
#[derive(Default)]
struct Cgame {
    draws: i32,
    console_calls: i32,
    chain_console: bool,
    fail_draw: bool,
}

impl CgameModule for Cgame {
    fn dispatch(
        &mut self,
        host: &mut dyn CgameHost,
        call: CgameCall,
    ) -> Result<CgameAnswer, ModuleFault> {
        match call {
            CgameCall::DrawActiveFrame { .. } => {
                self.draws += 1;
                if self.fail_draw {
                    return Err(ModuleFault::drop("draw refused"));
                }
                host.print("draw");
                Ok(CgameAnswer::Done)
            }
            CgameCall::ConsoleCommand => {
                self.console_calls += 1;
                if self.chain_console {
                    // Immediate execution chaining into itself:
                    // each level is a nested step driven with
                    // disjoint borrows, bounded by the driver.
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
    // The module asks for a screen update from inside a call;
    // the host answers with a nested draw, and the screen
    // calls after the draw settle in resume.
    let step = host.update_screen().unwrap();
    drive_cgame_step(&mut cgame, &mut host, step).unwrap();
    assert_eq!(cgame.draws, 1);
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
    assert!(cgame.console_calls > 1, "nesting really happened");
    assert!(
        cgame.console_calls <= 64,
        "depth stayed bounded: {}",
        cgame.console_calls
    );
}
