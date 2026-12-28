//! Nested-step re-entrancy proof for the UI contract: menu
//! actions that update the screen now (including nested
//! update-screen chains and the recursion cap), `EXEC_NOW`
//! console execution (including nested console chaining and
//! `MAX_NESTED_DEPTH`), interleaved update-screen + console +
//! immediate host queries, fault unwinding at depth, and driver
//! resume-chain depth bounds. Safe Rust only: no interior
//! mutability, no statics.

use ui_api::{
    ClientState, CvarValue, ExecMode, FontInfo, GlConfig, HostStep, ModelHandle, ModuleFault,
    RealTime, RefEntity, SceneView, ShaderHandle, SkinHandle, SoundHandle, UiAnswer, UiCall,
    UiHost, UiModule, UiStep, conn_state, drive_ui_step,
};

#[derive(Clone, Copy, Debug)]
enum Pending {
    Screen,
    Console,
    InfiniteChain,
}

/// Host fake with a LIFO pending stack so interleaved
/// `update_screen` and `EXEC_NOW` calls never overwrite each
/// other, bounding both screen recursion (> 2) and nested depth
/// (`MAX_NESTED_DEPTH`) cleanly with faults.
#[derive(Default)]
struct Host {
    log: Vec<String>,
    pending: Vec<Pending>,
    screen_depth: usize,
    console_depth: usize,
    infinite_chain: bool,
}

impl ui_api::LegacyUi for Host {}
impl UiHost for Host {
    fn print(&mut self, message: &str) {
        self.log.push(format!("print:{message}"));
    }
    fn milliseconds(&mut self) -> i32 {
        1000
    }
    fn cmd_execute_text(&mut self, mode: ExecMode, command: &str) -> Result<UiStep, ModuleFault> {
        self.log.push(format!("exec:{mode:?}:{command}"));
        match mode {
            ExecMode::Now => {
                self.console_depth += 1;
                if self.console_depth > ui_api::sdk_types::MAX_NESTED_DEPTH
                    || self.pending.len() >= ui_api::sdk_types::MAX_NESTED_DEPTH
                {
                    self.console_depth -= 1;
                    return Err(ModuleFault::fatal("nested ui console depth exceeded"));
                }
                if self.infinite_chain {
                    self.pending.push(Pending::InfiniteChain);
                } else {
                    self.pending.push(Pending::Console);
                }
                Ok(HostStep::Nested(UiCall::ConsoleCommand {
                    real_time_ms: 1000,
                }))
            }
            ExecMode::Insert | ExecMode::Append => Ok(HostStep::Done(())),
        }
    }
    fn update_screen(&mut self) -> Result<UiStep, ModuleFault> {
        self.screen_depth += 1;
        if self.screen_depth > 2 {
            self.screen_depth = 0;
            return Err(ModuleFault::fatal("SCR_UpdateScreen: recursively called"));
        }
        self.log.push("screen:begin".to_string());
        self.pending.push(Pending::Screen);
        Ok(HostStep::Nested(UiCall::Refresh { time_ms: 1000 }))
    }
    fn resume(&mut self, call: UiCall, answer: UiAnswer) -> Result<UiStep, ModuleFault> {
        let Some(top) = self.pending.pop() else {
            return Err(ModuleFault::fatal(format!(
                "resume {call:?} with empty pending stack"
            )));
        };
        match top {
            Pending::Screen => {
                self.screen_depth = self.screen_depth.saturating_sub(1);
                self.log.push("screen:console-draw".to_string());
                self.log.push("screen:end".to_string());
                Ok(HostStep::Done(()))
            }
            Pending::Console => {
                self.console_depth = self.console_depth.saturating_sub(1);
                self.log.push(format!("exec-done:{answer:?}"));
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
    fn cvar_string(&mut self, _n: &str) -> String {
        String::new()
    }
    fn cvar_value(&mut self, _n: &str) -> f32 {
        0.0
    }
    fn argv(&mut self) -> Vec<String> {
        self.log.push("query:argv".to_string());
        vec![String::from("ui_cmd")]
    }
    fn gl_config(&mut self) -> GlConfig {
        self.log.push("query:gl_config".to_string());
        GlConfig {
            vid_width: 1280,
            vid_height: 720,
            window_aspect: 1280.0 / 720.0,
            ..GlConfig::default()
        }
    }
    fn client_state(&mut self) -> ClientState {
        self.log.push("query:client_state".to_string());
        ClientState {
            conn_state: conn_state::CONNECTING,
            connect_packet_count: 3,
            client_num: 0,
            server_name: String::from("localhost"),
            update_info_string: String::new(),
            message_string: String::from("connecting"),
        }
    }
    fn configstring(&mut self, _i: usize) -> String {
        String::new()
    }
    fn clipboard(&mut self) -> String {
        String::new()
    }
    fn register_model(&mut self, _n: &str) -> ModelHandle {
        ModelHandle::default()
    }
    fn register_skin(&mut self, _n: &str) -> SkinHandle {
        SkinHandle::default()
    }
    fn register_shader_no_mip(&mut self, _n: &str) -> ShaderHandle {
        ShaderHandle::default()
    }
    fn register_font(&mut self, _n: &str, _p: i32) -> Option<Box<FontInfo>> {
        None
    }
    fn model_bounds(&mut self, _m: ModelHandle) -> (ui_api::Vec3, ui_api::Vec3) {
        ([0.0; 3], [0.0; 3])
    }
    fn clear_scene(&mut self) {}
    fn add_ref_entity(&mut self, _entity: &RefEntity) {}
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
    fn remap_shader(&mut self, _o: &str, _n: &str, _t: &str) {}
    fn register_sound(&mut self, _n: &str) -> SoundHandle {
        SoundHandle::default()
    }
    fn start_local_sound(&mut self, _s: SoundHandle, _c: i32) {}
    fn start_background_track(&mut self, _i: &str, _l: &str) {}
    fn stop_background_track(&mut self) {}
    fn key_is_down(&mut self, _k: i32) -> bool {
        false
    }
    fn key_binding(&mut self, _k: i32) -> String {
        String::new()
    }
    fn set_key_binding(&mut self, _k: i32, _b: &str) {}
    fn key_name(&mut self, _k: i32) -> String {
        String::new()
    }
    fn key_catcher(&mut self) -> i32 {
        2
    }
    fn set_key_catcher(&mut self, _c: i32) {}
    fn clear_key_states(&mut self) {}
    fn read_file(&mut self, _n: &str) -> Option<Vec<u8>> {
        None
    }
    fn file_list(&mut self, _d: &str, _e: &str) -> Vec<String> {
        Vec::new()
    }
    fn real_time(&mut self) -> RealTime {
        RealTime::default()
    }
    fn cvar_set_value(&mut self, _name: &str, _value: f32) -> Result<(), ModuleFault> {
        Ok(())
    }
    fn cvar_reset(&mut self, _name: &str) -> Result<(), ModuleFault> {
        Ok(())
    }
    fn cvar_create(&mut self, _name: &str, _value: &str, _flags: u32) -> Result<(), ModuleFault> {
        Ok(())
    }
    fn cvar_info_string(&mut self, _flags: u32) -> String {
        String::new()
    }
    fn write_file(&mut self, _name: &str, _bytes: &[u8]) -> bool {
        false
    }
    fn add_poly(&mut self, _shader: ShaderHandle, _verts: &[(ui_api::Vec3, [f32; 2], [u8; 4])]) {}
    fn add_light(&mut self, _origin: ui_api::Vec3, _intensity: f32, _color: [f32; 3]) {}
    fn lerp_tag(
        &mut self,
        _model: ModelHandle,
        _start_frame: i32,
        _end_frame: i32,
        _fraction: f32,
        _tag: &str,
    ) -> Option<(ui_api::Vec3, [ui_api::Vec3; 3])> {
        None
    }
    fn key_overstrike_mode(&mut self) -> bool {
        false
    }
    fn set_key_overstrike_mode(&mut self, _overstrike: bool) {}
    fn cinematic(&mut self, _call: ui_api::sdk_types::Cinematic) -> i32 {
        0
    }
}

/// UI fake covering sequential and nested `update_screen`,
/// interleaved `EXEC_NOW`, immediate queries during nested
/// steps, fault unwinding, and unbounded recursion.
#[derive(Default)]
struct Ui {
    refreshes: i32,
    console_calls: i32,
    nested_screen_budget: usize,
    interleave_console_in_refresh: bool,
    query_in_refresh: bool,
    chain_console: bool,
    fail_refresh: bool,
}

impl UiModule for Ui {
    fn dispatch(&mut self, host: &mut dyn UiHost, call: UiCall) -> Result<UiAnswer, ModuleFault> {
        match call {
            UiCall::KeyEvent { .. } => {
                let step = host.update_screen()?;
                drive_ui_step(self, host, step)?;
                let step = host.cmd_execute_text(ExecMode::Now, "disconnect")?;
                drive_ui_step(self, host, step)?;
                Ok(UiAnswer::Done)
            }
            UiCall::Refresh { .. } => {
                self.refreshes += 1;
                if self.fail_refresh {
                    return Err(ModuleFault::drop("refresh refused"));
                }
                if self.query_in_refresh {
                    assert_eq!(host.client_state().conn_state, conn_state::CONNECTING);
                    assert_eq!(host.gl_config().vid_width, 1280);
                    assert_eq!(host.key_catcher(), 2);
                }
                if self.interleave_console_in_refresh && self.console_calls == 0 {
                    let step = host.cmd_execute_text(ExecMode::Now, "ui_cmd")?;
                    drive_ui_step(self, host, step)?;
                }
                if self.nested_screen_budget > 0 {
                    self.nested_screen_budget -= 1;
                    let step = host.update_screen()?;
                    drive_ui_step(self, host, step)?;
                }
                host.print("refresh");
                Ok(UiAnswer::Done)
            }
            UiCall::ConsoleCommand { .. } => {
                self.console_calls += 1;
                if self.query_in_refresh {
                    assert_eq!(host.argv(), vec!["ui_cmd"]);
                }
                if self.chain_console {
                    let step = host.cmd_execute_text(ExecMode::Now, "again")?;
                    drive_ui_step(self, host, step)?;
                }
                Ok(UiAnswer::ConsoleCommand { handled: true })
            }
            UiCall::IsFullscreen => Ok(UiAnswer::IsFullscreen(true)),
            UiCall::HasUniqueCdKey => Ok(UiAnswer::HasUniqueCdKey(true)),
            _ => Ok(UiAnswer::Done),
        }
    }
}

#[test]
fn key_event_nests_refresh_then_console_in_order() {
    let mut ui = Ui::default();
    let mut host = Host::default();
    let answer = ui
        .dispatch(
            &mut host,
            UiCall::KeyEvent {
                key: 27,
                down: true,
            },
        )
        .unwrap();
    assert_eq!(answer, UiAnswer::Done);
    assert_eq!(ui.refreshes, 1);
    assert_eq!(ui.console_calls, 1);
    assert!(host.pending.is_empty());
    assert_eq!(
        host.log,
        vec![
            "screen:begin",
            "print:refresh",
            "screen:console-draw",
            "screen:end",
            "exec:Now:disconnect",
            "exec-done:ConsoleCommand { handled: true }",
        ]
    );
}

#[test]
fn nested_update_screen_chain_allows_depth_two_and_faults_at_depth_three() {
    // Depth 2: KeyEvent -> update_screen -> Refresh -> nested
    // update_screen -> inner Refresh -> LIFO settle.
    let mut ui = Ui {
        nested_screen_budget: 1,
        ..Ui::default()
    };
    let mut host = Host::default();
    let step = host.update_screen().unwrap();
    drive_ui_step(&mut ui, &mut host, step).unwrap();
    assert_eq!(ui.refreshes, 2);
    assert_eq!(host.screen_depth, 0);
    assert!(host.pending.is_empty());

    // Depth 3: faults cleanly without panicking.
    let mut ui = Ui {
        nested_screen_budget: 2,
        ..Ui::default()
    };
    let mut host = Host::default();
    let step = host.update_screen().unwrap();
    let fault = drive_ui_step(&mut ui, &mut host, step).unwrap_err();
    assert!(fault.is_fatal());
    assert_eq!(fault.message(), "SCR_UpdateScreen: recursively called");
    assert_eq!(host.screen_depth, 0);
}

#[test]
fn interleaved_update_screen_exec_now_and_immediate_queries() {
    let mut ui = Ui {
        interleave_console_in_refresh: true,
        query_in_refresh: true,
        ..Ui::default()
    };
    let mut host = Host::default();
    let step = host.update_screen().unwrap();
    drive_ui_step(&mut ui, &mut host, step).unwrap();
    assert_eq!(ui.refreshes, 1);
    assert_eq!(ui.console_calls, 1);
    assert!(host.pending.is_empty());
    assert_eq!(
        host.log,
        vec![
            "screen:begin",
            "query:client_state",
            "query:gl_config",
            "exec:Now:ui_cmd",
            "query:argv",
            "exec-done:ConsoleCommand { handled: true }",
            "print:refresh",
            "screen:console-draw",
            "screen:end",
        ]
    );
}

#[test]
fn fault_in_nested_refresh_unwinds_without_settling_screen() {
    let mut ui = Ui {
        fail_refresh: true,
        ..Ui::default()
    };
    let mut host = Host::default();
    let step = host.update_screen().unwrap();
    let fault = drive_ui_step(&mut ui, &mut host, step).unwrap_err();
    assert_eq!(fault, ModuleFault::drop("refresh refused"));
    assert_eq!(host.log, vec!["screen:begin"]);
}

#[test]
fn exec_now_chaining_faults_cleanly_at_depth_limit() {
    let mut ui = Ui {
        chain_console: true,
        ..Ui::default()
    };
    let mut host = Host::default();
    let step = host.cmd_execute_text(ExecMode::Now, "loop").unwrap();
    let fault = drive_ui_step(&mut ui, &mut host, step).unwrap_err();
    assert!(fault.is_fatal());
    assert_eq!(fault.message(), "nested ui console depth exceeded");
    assert_eq!(
        ui.console_calls as usize,
        ui_api::sdk_types::MAX_NESTED_DEPTH
    );
}

#[test]
fn driver_resume_chain_faults_cleanly_past_max_nested_depth() {
    let mut ui = Ui::default();
    let mut host = Host {
        infinite_chain: true,
        ..Host::default()
    };
    let step = host.cmd_execute_text(ExecMode::Now, "chain").unwrap();
    let fault = drive_ui_step(&mut ui, &mut host, step).unwrap_err();
    assert!(fault.is_fatal());
    assert_eq!(fault.message(), "nested ui call depth exceeded");
    assert_eq!(
        ui.console_calls as usize,
        ui_api::sdk_types::MAX_NESTED_DEPTH
    );
}

#[test]
fn queued_exec_modes_answer_done_without_nesting() {
    let mut host = Host::default();
    for mode in [ExecMode::Insert, ExecMode::Append] {
        let step = host.cmd_execute_text(mode, "quit").unwrap();
        assert!(step.is_done(), "{mode:?} queues, never nests");
    }
}
