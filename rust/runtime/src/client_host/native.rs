//! Native SDK cgame and UI slots behind [`CgameGuest`]
//! and [`UiGuest`]: type-erased modules driven through
//! the typed host face of the same dispatch the QVM
//! guests trap into. Registration is the app
//! `ModuleSpec` constructor shape; nothing here names a
//! concrete game.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use super::cgame::{CgameCall, CgameGuest, CgameSink, QvmCgame};
use super::ui::{QvmUi, UiCall, UiGuest, UiSink};
use crate::output::Fault;

fn fault(fault: sdk_types::ModuleFault) -> Fault {
    if fault.is_fatal() {
        Fault::Fatal(String::from(fault.message()))
    } else {
        Fault::Drop(String::from(fault.message()))
    }
}

fn sdk_stereo(stereo: client::StereoFrame) -> cgame_api::StereoFrame {
    match stereo {
        client::StereoFrame::Center => cgame_api::StereoFrame::Center,
        client::StereoFrame::Left => cgame_api::StereoFrame::Left,
        client::StereoFrame::Right => cgame_api::StereoFrame::Right,
    }
}

pub(crate) fn sdk_cgame_call(call: CgameCall) -> cgame_api::CgameCall {
    match call {
        CgameCall::Init {
            server_message_num,
            last_executed_server_command,
            client_num,
        } => cgame_api::CgameCall::Init {
            server_message_num,
            last_executed_server_command,
            client_num,
        },
        CgameCall::Shutdown => cgame_api::CgameCall::Shutdown,
        CgameCall::ConsoleCommand => cgame_api::CgameCall::ConsoleCommand,
        CgameCall::DrawActiveFrame {
            server_time_ms,
            stereo,
            demo_playing,
        } => cgame_api::CgameCall::DrawActiveFrame {
            server_time_ms,
            stereo: sdk_stereo(stereo),
            demo_playing,
        },
        CgameCall::CrosshairPlayer => cgame_api::CgameCall::CrosshairPlayer,
        CgameCall::LastAttacker => cgame_api::CgameCall::LastAttacker,
        CgameCall::KeyEvent { key, down } => cgame_api::CgameCall::KeyEvent { key, down },
        CgameCall::MouseEvent { dx, dy } => cgame_api::CgameCall::MouseEvent { dx, dy },
        CgameCall::EventHandling { kind } => cgame_api::CgameCall::EventHandling { handling: kind },
    }
}

fn cgame_answer(answer: cgame_api::CgameAnswer) -> i32 {
    match answer {
        cgame_api::CgameAnswer::Done => 0,
        cgame_api::CgameAnswer::ConsoleCommand { handled } => i32::from(handled),
        cgame_api::CgameAnswer::CrosshairPlayer(value) => value,
        cgame_api::CgameAnswer::LastAttacker(value) => value,
    }
}

/// One native cgame module, constructed by the app
/// registration and driven per call.
pub struct NativeCgame {
    module: Box<dyn cgame_api::CgameModule>,
    loaded: bool,
}

impl NativeCgame {
    pub fn new(module: Box<dyn cgame_api::CgameModule>) -> Self {
        Self {
            module,
            loaded: true,
        }
    }
}

impl CgameGuest for NativeCgame {
    fn call(&mut self, sink: &mut dyn CgameSink, call: CgameCall) -> Result<i32, Fault> {
        if !self.loaded {
            return Err(Fault::Drop(String::from("VM_Create on cgame failed")));
        }
        let host = sink.cgame_host();
        self.module
            .dispatch(host, sdk_cgame_call(call))
            .map(cgame_answer)
            .map_err(fault)
    }
    fn load(&mut self, image: &[u8]) -> Result<(), Fault> {
        self.module.load_image(image).map_err(fault)?;
        self.loaded = true;
        Ok(())
    }
    fn unload(&mut self) {
        self.loaded = false;
    }
    fn loaded(&self) -> bool {
        self.loaded
    }
    fn needs_image(&self) -> bool {
        self.module.needs_image()
    }
}

/// The cgame slot composition drives: legacy QVM or
/// native SDK module, chosen at registration.
pub enum CgameSlot {
    Qvm(QvmCgame),
    Native(NativeCgame),
}

impl CgameSlot {
    pub fn qvm() -> Self {
        CgameSlot::Qvm(QvmCgame::empty())
    }
    pub fn native(module: Box<dyn cgame_api::CgameModule>) -> Self {
        CgameSlot::Native(NativeCgame::new(module))
    }
    pub fn is_native(&self) -> bool {
        matches!(self, CgameSlot::Native(_))
    }
}

impl CgameGuest for CgameSlot {
    fn call(&mut self, sink: &mut dyn CgameSink, call: CgameCall) -> Result<i32, Fault> {
        match self {
            CgameSlot::Qvm(guest) => guest.call(sink, call),
            CgameSlot::Native(guest) => guest.call(sink, call),
        }
    }
    fn load(&mut self, image: &[u8]) -> Result<(), Fault> {
        match self {
            CgameSlot::Qvm(guest) => guest.load(image),
            CgameSlot::Native(guest) => guest.load(image),
        }
    }
    fn unload(&mut self) {
        match self {
            CgameSlot::Qvm(guest) => guest.unload(),
            CgameSlot::Native(guest) => guest.unload(),
        }
    }
    fn loaded(&self) -> bool {
        match self {
            CgameSlot::Qvm(guest) => guest.loaded(),
            CgameSlot::Native(guest) => guest.loaded(),
        }
    }
    fn guest_data(&self) -> &[u8] {
        match self {
            CgameSlot::Qvm(guest) => guest.guest_data(),
            CgameSlot::Native(guest) => guest.guest_data(),
        }
    }
    fn code_length(&self) -> i32 {
        match self {
            CgameSlot::Qvm(guest) => guest.code_length(),
            CgameSlot::Native(guest) => guest.code_length(),
        }
    }
    fn needs_image(&self) -> bool {
        match self {
            CgameSlot::Qvm(guest) => guest.needs_image(),
            CgameSlot::Native(guest) => guest.needs_image(),
        }
    }
}

pub(crate) fn sdk_ui_call(call: UiCall) -> Option<ui_api::UiCall> {
    Some(match call {
        // The native contract has no API-version export;
        // the slot answers the stock version itself.
        UiCall::GetApiVersion => return None,
        UiCall::Init { in_game_load } => ui_api::UiCall::Init { in_game_load },
        UiCall::Shutdown => ui_api::UiCall::Shutdown,
        UiCall::KeyEvent { key, down } => ui_api::UiCall::KeyEvent { key, down },
        UiCall::MouseEvent { dx, dy } => ui_api::UiCall::MouseEvent { dx, dy },
        UiCall::Refresh { time_ms } => ui_api::UiCall::Refresh { time_ms },
        UiCall::IsFullscreen => ui_api::UiCall::IsFullscreen,
        UiCall::SetActiveMenu { menu } => ui_api::UiCall::SetActiveMenu { menu },
        UiCall::ConsoleCommand { real_time_ms } => ui_api::UiCall::ConsoleCommand { real_time_ms },
        UiCall::DrawConnectScreen { overlay } => ui_api::UiCall::DrawConnectScreen { overlay },
        UiCall::HasUniqueCdKey => ui_api::UiCall::HasUniqueCdKey,
    })
}

fn ui_answer(answer: ui_api::UiAnswer) -> i32 {
    match answer {
        ui_api::UiAnswer::Done => 0,
        ui_api::UiAnswer::IsFullscreen(value) => i32::from(value),
        ui_api::UiAnswer::ConsoleCommand { handled } => i32::from(handled),
        ui_api::UiAnswer::HasUniqueCdKey(value) => i32::from(value),
    }
}

/// One native UI module, constructed by the app
/// registration and driven per call.
pub struct NativeUi {
    module: Box<dyn ui_api::UiModule>,
    loaded: bool,
}

impl NativeUi {
    pub fn new(module: Box<dyn ui_api::UiModule>) -> Self {
        Self {
            module,
            loaded: true,
        }
    }
}

impl UiGuest for NativeUi {
    fn call(&mut self, sink: &mut dyn UiSink, call: UiCall) -> Result<i32, Fault> {
        if !self.loaded {
            return Err(Fault::Drop(String::from("VM_Create on UI failed")));
        }
        let Some(sdk_call) = sdk_ui_call(call) else {
            // UI_API_VERSION (ui_public.h): the version the
            // QVM UI answers at load.
            return Ok(6);
        };
        let host = sink.ui_host();
        self.module
            .dispatch(host, sdk_call)
            .map(ui_answer)
            .map_err(fault)
    }
    fn load(&mut self, image: &[u8]) -> Result<(), Fault> {
        self.module.load_image(image).map_err(fault)?;
        self.loaded = true;
        Ok(())
    }
    fn unload(&mut self) {
        self.loaded = false;
    }
    fn loaded(&self) -> bool {
        self.loaded
    }
    fn needs_image(&self) -> bool {
        self.module.needs_image()
    }
}

/// The UI slot the client host drives: legacy QVM or
/// native SDK module, chosen at registration.
pub enum UiSlot {
    Qvm(QvmUi),
    Native(NativeUi),
}

impl UiSlot {
    pub fn qvm() -> Self {
        UiSlot::Qvm(QvmUi::empty())
    }
    pub fn native(module: Box<dyn ui_api::UiModule>) -> Self {
        UiSlot::Native(NativeUi::new(module))
    }
    pub fn is_native(&self) -> bool {
        matches!(self, UiSlot::Native(_))
    }
}

impl UiGuest for UiSlot {
    fn call(&mut self, sink: &mut dyn UiSink, call: UiCall) -> Result<i32, Fault> {
        match self {
            UiSlot::Qvm(guest) => guest.call(sink, call),
            UiSlot::Native(guest) => guest.call(sink, call),
        }
    }
    fn load(&mut self, image: &[u8]) -> Result<(), Fault> {
        match self {
            UiSlot::Qvm(guest) => guest.load(image),
            UiSlot::Native(guest) => guest.load(image),
        }
    }
    fn unload(&mut self) {
        match self {
            UiSlot::Qvm(guest) => guest.unload(),
            UiSlot::Native(guest) => guest.unload(),
        }
    }
    fn loaded(&self) -> bool {
        match self {
            UiSlot::Qvm(guest) => guest.loaded(),
            UiSlot::Native(guest) => guest.loaded(),
        }
    }
    fn guest_data(&self) -> &[u8] {
        match self {
            UiSlot::Qvm(guest) => guest.guest_data(),
            UiSlot::Native(guest) => guest.guest_data(),
        }
    }
    fn code_length(&self) -> i32 {
        match self {
            UiSlot::Qvm(guest) => guest.code_length(),
            UiSlot::Native(guest) => guest.code_length(),
        }
    }
    fn needs_image(&self) -> bool {
        match self {
            UiSlot::Qvm(guest) => guest.needs_image(),
            UiSlot::Native(guest) => guest.needs_image(),
        }
    }
}

/// A typed cgame host that answers nothing, for test
/// sinks that drive the QVM guest face only.
#[derive(Default)]
pub struct NullCgameHost;

impl cgame_api::LegacyCgame for NullCgameHost {}

impl cgame_api::CgameHost for NullCgameHost {
    fn print(&mut self, _message: &str) {}
    fn milliseconds(&mut self) -> i32 {
        0
    }
    fn cvar_register(&mut self, _name: &str, default: &str, _flags: u32) -> sdk_types::CvarValue {
        sdk_types::CvarValue {
            value: 0.0,
            integer: 0,
            string: String::from(default),
        }
    }
    fn cvar_update(&mut self, _name: &str) -> sdk_types::CvarValue {
        sdk_types::CvarValue::default()
    }
    fn cvar_set(&mut self, _name: &str, _value: &str) {}
    fn send_console_command(
        &mut self,
        _command: &str,
    ) -> Result<cgame_api::CgameStep, sdk_types::ModuleFault> {
        Ok(sdk_types::HostStep::Done(()))
    }
    fn add_command(&mut self, _name: &str) {}
    fn send_client_command(&mut self, _command: &str) {}
    fn update_screen(&mut self) -> Result<cgame_api::CgameStep, sdk_types::ModuleFault> {
        Ok(sdk_types::HostStep::Done(()))
    }
    fn configstring(&mut self, _index: usize) -> String {
        String::new()
    }
    fn current_snapshot_number(&mut self) -> (i32, i32) {
        (0, 0)
    }
    fn snapshot(&mut self, _number: i32) -> Option<cgame_api::SnapshotView<'_>> {
        None
    }
    fn server_command(&mut self, _number: i32) -> Option<String> {
        None
    }
    fn current_cmd_number(&mut self) -> i32 {
        0
    }
    fn user_cmd(&mut self, _number: i32) -> Option<sdk_types::UserCmd> {
        None
    }
    fn argv(&mut self) -> Vec<String> {
        Vec::new()
    }
    fn box_trace(
        &mut self,
        _start: sdk_types::Vec3,
        _mins: sdk_types::Vec3,
        _maxs: sdk_types::Vec3,
        end: sdk_types::Vec3,
        _model: sdk_types::ModelHandle,
        _content_mask: i32,
    ) -> sdk_types::Trace {
        sdk_types::Trace {
            end,
            ..sdk_types::Trace::default()
        }
    }
    fn point_contents(&mut self, _point: sdk_types::Vec3, _model: sdk_types::ModelHandle) -> i32 {
        0
    }
    fn inline_model(&mut self, _index: i32) -> sdk_types::ModelHandle {
        sdk_types::ModelHandle::default()
    }
    fn num_inline_models(&mut self) -> i32 {
        0
    }
    fn mark_fragments(
        &mut self,
        _point: sdk_types::Vec3,
        _projection: sdk_types::Vec3,
        _radius: f32,
        _max_points: usize,
    ) -> Vec<sdk_types::Vec3> {
        Vec::new()
    }
    fn register_model(&mut self, _name: &str) -> sdk_types::ModelHandle {
        sdk_types::ModelHandle::default()
    }
    fn register_skin(&mut self, _name: &str) -> sdk_types::SkinHandle {
        sdk_types::SkinHandle::default()
    }
    fn register_shader(&mut self, _name: &str) -> sdk_types::ShaderHandle {
        sdk_types::ShaderHandle::default()
    }
    fn register_shader_no_mip(&mut self, _name: &str) -> sdk_types::ShaderHandle {
        sdk_types::ShaderHandle::default()
    }
    fn register_sound(&mut self, _name: &str) -> sdk_types::SoundHandle {
        sdk_types::SoundHandle::default()
    }
    fn register_font(&mut self, _name: &str, _point_size: i32) -> sdk_types::FontHandle {
        sdk_types::FontHandle::default()
    }
    fn clear_scene(&mut self) {}
    fn add_ref_entity(&mut self, _entity: &sdk_types::RefEntity) {}
    fn add_poly(
        &mut self,
        _shader: sdk_types::ShaderHandle,
        _verts: &[(sdk_types::Vec3, [f32; 2], [u8; 4])],
    ) {
    }
    fn add_light(&mut self, _origin: sdk_types::Vec3, _intensity: f32, _color: [f32; 3]) {}
    fn render_scene(&mut self, _view: &sdk_types::SceneView) {}
    fn set_color(&mut self, _color: Option<[f32; 4]>) {}
    #[allow(clippy::too_many_arguments)]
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
        _shader: sdk_types::ShaderHandle,
    ) {
    }
    fn start_sound(
        &mut self,
        _origin: Option<sdk_types::Vec3>,
        _entity: i32,
        _channel: i32,
        _sound: sdk_types::SoundHandle,
    ) {
    }
    fn start_local_sound(&mut self, _sound: sdk_types::SoundHandle, _channel: i32) {}
    fn clear_looping_sounds(&mut self, _kill_all: bool) {}
    fn start_background_track(&mut self, _intro: &str, _loop_track: &str) {}
    fn stop_background_track(&mut self) {}
    fn read_file(&mut self, _name: &str) -> Option<Vec<u8>> {
        None
    }
    fn resume(
        &mut self,
        _call: cgame_api::CgameCall,
        _answer: cgame_api::CgameAnswer,
    ) -> Result<cgame_api::CgameStep, sdk_types::ModuleFault> {
        Ok(sdk_types::HostStep::Done(()))
    }
}

/// A typed UI host that answers nothing, for test sinks
/// that drive the QVM guest face only.
#[derive(Default)]
pub struct NullUiHost;

impl ui_api::LegacyUi for NullUiHost {}

impl ui_api::UiHost for NullUiHost {
    fn print(&mut self, _message: &str) {}
    fn milliseconds(&mut self) -> i32 {
        0
    }
    fn cvar_register(&mut self, _name: &str, default: &str, _flags: u32) -> sdk_types::CvarValue {
        sdk_types::CvarValue {
            value: 0.0,
            integer: 0,
            string: String::from(default),
        }
    }
    fn cvar_update(&mut self, _name: &str) -> sdk_types::CvarValue {
        sdk_types::CvarValue::default()
    }
    fn cvar_set(&mut self, _name: &str, _value: &str) {}
    fn cvar_string(&mut self, _name: &str) -> String {
        String::new()
    }
    fn cvar_value(&mut self, _name: &str) -> f32 {
        0.0
    }
    fn cmd_execute_text(
        &mut self,
        _mode: ui_api::ExecMode,
        _command: &str,
    ) -> Result<ui_api::UiStep, sdk_types::ModuleFault> {
        Ok(sdk_types::HostStep::Done(()))
    }
    fn argv(&mut self) -> Vec<String> {
        Vec::new()
    }
    fn update_screen(&mut self) -> Result<ui_api::UiStep, sdk_types::ModuleFault> {
        Ok(sdk_types::HostStep::Done(()))
    }
    fn gl_config(&mut self) -> ui_api::GlConfig {
        ui_api::GlConfig::default()
    }
    fn client_state(&mut self) -> ui_api::ClientState {
        ui_api::ClientState::default()
    }
    fn configstring(&mut self, _index: usize) -> String {
        String::new()
    }
    fn clipboard(&mut self) -> String {
        String::new()
    }
    fn register_model(&mut self, _name: &str) -> sdk_types::ModelHandle {
        sdk_types::ModelHandle::default()
    }
    fn register_skin(&mut self, _name: &str) -> sdk_types::SkinHandle {
        sdk_types::SkinHandle::default()
    }
    fn register_shader_no_mip(&mut self, _name: &str) -> sdk_types::ShaderHandle {
        sdk_types::ShaderHandle::default()
    }
    fn register_font(&mut self, _name: &str, _point_size: i32) -> sdk_types::FontHandle {
        sdk_types::FontHandle::default()
    }
    fn model_bounds(
        &mut self,
        _model: sdk_types::ModelHandle,
    ) -> (sdk_types::Vec3, sdk_types::Vec3) {
        ([0.0; 3], [0.0; 3])
    }
    fn clear_scene(&mut self) {}
    fn render_scene(&mut self, _view: &sdk_types::SceneView) {}
    fn set_color(&mut self, _color: Option<[f32; 4]>) {}
    #[allow(clippy::too_many_arguments)]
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
        _shader: sdk_types::ShaderHandle,
    ) {
    }
    fn remap_shader(&mut self, _old: &str, _new: &str, _time_offset: &str) {}
    fn register_sound(&mut self, _name: &str) -> sdk_types::SoundHandle {
        sdk_types::SoundHandle::default()
    }
    fn start_local_sound(&mut self, _sound: sdk_types::SoundHandle, _channel: i32) {}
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
    fn resume(
        &mut self,
        _call: ui_api::UiCall,
        _answer: ui_api::UiAnswer,
    ) -> Result<ui_api::UiStep, sdk_types::ModuleFault> {
        Ok(sdk_types::HostStep::Done(()))
    }
}
