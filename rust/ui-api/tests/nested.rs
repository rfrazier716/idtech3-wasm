//! Nested-step re-entrancy proof for the UI contract: a menu
//! action that updates the screen now, whose refresh is a
//! nested call with the remaining screen calls settling after
//! it, and `EXEC_NOW` console execution dispatching back into
//! the UI. This is the shape `UI_UPDATESCREEN` (trap 28) and
//! `UI_CMD_EXECUTETEXT` take in the native contract. Safe Rust
//! only: no interior mutability, no statics.

use ui_api::{
    ClientState, CvarValue, ExecMode, FontHandle, GlConfig, HostStep, ModelHandle, ModuleFault,
    ShaderHandle, SkinHandle, SoundHandle, UiAnswer, UiCall, UiHost, UiModule, UiStep,
    drive_ui_step,
};

/// Host fake: screen update nests the refresh, `EXEC_NOW`
/// nests a console command, queued modes answer done at once.
#[derive(Default)]
struct Host {
    log: Vec<String>,
    pending: Option<&'static str>,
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
                self.pending = Some("console");
                Ok(HostStep::Nested(UiCall::ConsoleCommand {
                    real_time_ms: 1000,
                }))
            }
            ExecMode::Insert | ExecMode::Append => Ok(HostStep::Done(())),
        }
    }
    fn update_screen(&mut self) -> Result<UiStep, ModuleFault> {
        self.log.push("screen:begin".to_string());
        self.pending = Some("screen");
        Ok(HostStep::Nested(UiCall::Refresh { time_ms: 1000 }))
    }
    fn resume(&mut self, call: UiCall, answer: UiAnswer) -> Result<UiStep, ModuleFault> {
        match self.pending.take() {
            Some("screen") => {
                self.log.push("screen:console-draw".to_string());
                self.log.push("screen:end".to_string());
            }
            Some("console") => {
                self.log.push(format!("exec-done:{answer:?}"));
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
    fn cvar_string(&mut self, _n: &str) -> String {
        String::new()
    }
    fn cvar_value(&mut self, _n: &str) -> f32 {
        0.0
    }
    fn argv(&mut self) -> Vec<String> {
        Vec::new()
    }
    fn gl_config(&mut self) -> GlConfig {
        GlConfig::default()
    }
    fn client_state(&mut self) -> ClientState {
        ClientState::default()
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
    fn register_font(&mut self, _n: &str, _p: i32) -> FontHandle {
        FontHandle::default()
    }
    fn model_bounds(&mut self, _m: ModelHandle) -> (ui_api::Vec3, ui_api::Vec3) {
        ([0.0; 3], [0.0; 3])
    }
    fn clear_scene(&mut self) {}
    fn render_scene(&mut self, _o: ui_api::Vec3, _a: [ui_api::Vec3; 3], _f: [f32; 2]) {}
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
        0
    }
    fn set_key_catcher(&mut self, _c: i32) {}
    fn clear_key_states(&mut self) {}
    fn read_file(&mut self, _n: &str) -> Option<Vec<u8>> {
        None
    }
    fn file_list(&mut self, _d: &str, _e: &str) -> Vec<String> {
        Vec::new()
    }
}

/// UI fake: a key event that updates the screen now (the
/// connecting-screen shape), and a console command handler.
#[derive(Default)]
struct Ui {
    refreshes: i32,
    console_calls: i32,
}

impl UiModule for Ui {
    fn dispatch(&mut self, host: &mut dyn UiHost, call: UiCall) -> Result<UiAnswer, ModuleFault> {
        match call {
            UiCall::KeyEvent { .. } => {
                // Update the screen from inside a module call:
                // the refresh enters this module again before
                // the key event finishes.
                let step = host.update_screen()?;
                drive_ui_step(self, host, step)?;
                let step = host.cmd_execute_text(ExecMode::Now, "disconnect")?;
                drive_ui_step(self, host, step)?;
                Ok(UiAnswer::Done)
            }
            UiCall::Refresh { .. } => {
                self.refreshes += 1;
                host.print("refresh");
                Ok(UiAnswer::Done)
            }
            UiCall::ConsoleCommand { .. } => {
                self.console_calls += 1;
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
fn queued_exec_modes_answer_done_without_nesting() {
    let mut host = Host::default();
    for mode in [ExecMode::Insert, ExecMode::Append] {
        let step = host.cmd_execute_text(mode, "quit").unwrap();
        assert!(step.is_done(), "{mode:?} queues, never nests");
    }
}
