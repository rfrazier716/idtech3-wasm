//! [`ClientState`]: everything the typed client host owns, and the
//! capability contexts implemented over it once. S3 fill (#199):
//! the mechanism state that lived on the legacy
//! `runtime::ClientHost` leg (client core, transport, platform
//! services, console UI, cinematics, script set, screen facts)
//! lives here in core; the cgame+ui adapter reaches it by
//! downcasting `ClientCtx::legacy`, and native games reach only
//! the capability traits below, whose bodies forward to the same
//! core/services state the adapter's trap dispatch uses.

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::any::Any;

use client::{ClientCore, Effect, LifecycleCall, PakFacts, ScreenFacts};
use contracts::{
    Assets, ClientCapabilities, ClientCommands, Clock, CursorMode, CvarFlags, CvarHandle, CvarRead,
    Cvars, DisplayConfig, Draw2d, GameFault, Input, KeyCatcher, Log, ModelHandle, PointLight,
    Scene, SceneEntity, SceneVertex, SceneView, ShaderHandle, SkinHandle, SnapshotCursor,
    SnapshotView, Snapshots, Sound, SoundHandle, UserCmd, Vec3, Vfs,
};
use netcode::transport::Transport;

use super::cinematics::{CinRequest, Cinematics};
use super::console_ui::ConsoleUi;
use super::services::{HostAction, InputService, Request, RetainedServices};
use crate::observe::Record;
use crate::output::Fault;

/// One snapshot as the scaffold ring kept it; the fill reads the
/// client core's ring directly, and this record remains the test
/// staging shape `push_snapshot` converts into it.
#[derive(Clone, Debug, Default)]
pub struct SnapshotRecord {
    pub number: i32,
    pub server_time_ms: i32,
    pub snap_flags: i32,
    pub ping: i32,
    pub player: contracts::PlayerWords,
    pub entities: Vec<contracts::EntityWords>,
    pub areamask: Vec<u8>,
}

/// The typed client host's state. The cgame+ui adapter reaches the
/// legacy mechanism on this type by downcasting
/// `ClientCtx::legacy` (see `super::legacy`); native games cannot
/// name it. Fields are public for the adapter and the composition
/// root (the app), which settle effects/requests the game entry
/// points queue here; that is host mechanism, not game surface.
pub struct ClientState {
    pub core: ClientCore,
    pub transport: Box<dyn Transport>,
    pub services: Box<dyn RetainedServices>,
    pub input: Box<dyn InputService>,
    pub console: ConsoleUi,
    pub cinematics: Cinematics,
    pub script: script::SourceSet,
    pub screen_facts: ScreenFacts,
    pub lifecycle_transcript: Record<LifecycleCall>,
    /// Netchan fragment assembly buffer: pieces persist across
    /// packets until the message completes.
    pub fragment_pieces: Vec<u8>,
    /// Pak facts given with the last packet, for cp after cgame
    /// init when the services have no fresher ones.
    pub last_paks: Option<PakFacts>,
    pub defer_host_actions: bool,
    pub pending_actions: Vec<HostAction>,
    pub requests: Vec<Request>,
    /// Harness scene draw replaces the cgame screen: the client
    /// frame still settles, the draw leg does not run.
    pub screen_suppressed: bool,
    /// File loader the shell's PC/cinematic traps read through;
    /// the app stages its cached pack snapshot here. `None` reads
    /// through the services' file surface instead.
    pub file_loader: Option<Box<dyn script::FileLoader>>,
    /// Adapter entry-point outcomes, drained by the host method
    /// that called the entry point and settled by the app in
    /// order. Commands a module issues queue here (or in
    /// `queued`) and run after the entry point returns; no
    /// capability call re-enters the module.
    pub pending_effects: Vec<Effect>,
    pub pending_requests: Vec<Request>,
    pub pending_cin_requests: Vec<CinRequest>,
    pub pending_cin_draws: Vec<i32>,
    /// Guest entry/trap counts the adapter bumps (the transcripts
    /// themselves are adapter state); drivers read these to prove
    /// the guest ran.
    pub cgame_events: u64,
    pub ui_events: u64,
    pub cgame_loaded: bool,
    pub ui_loaded: bool,
    /// The shell restart leg is in a session (vid-restart UI
    /// half):  inGameLoad truth the core state alone
    /// does not carry on the loopback seat.
    pub shell_in_game: bool,
    /// Argv of the console command being handled.
    argv: Vec<Vec<u8>>,
    /// Console text queued to run after the entry point returns.
    queued: Vec<Vec<u8>>,
    /// Reliable commands queued for the server.
    to_server: Vec<Vec<u8>>,
    /// Console commands the game registered.
    game_commands: Vec<Vec<u8>>,
    /// Game log output, in order (also forwarded to services).
    log: Vec<Vec<u8>>,
    cursor_mode: CursorMode,
    /// Console routing staged by the host for the adapter.
    pub console_route: super::host::ConsoleRoute,
}

impl ClientState {
    pub fn new(
        core: ClientCore,
        transport: Box<dyn Transport>,
        services: Box<dyn RetainedServices>,
        input: Box<dyn InputService>,
    ) -> Self {
        ClientState {
            core,
            transport,
            services,
            input,
            console: ConsoleUi::new(),
            cinematics: Cinematics::new(),
            script: script::SourceSet::new(),
            screen_facts: ScreenFacts::default(),
            lifecycle_transcript: Record::new(),
            fragment_pieces: alloc::vec![0u8; 16384],
            last_paks: None,
            defer_host_actions: false,
            pending_actions: Vec::new(),
            requests: Vec::new(),
            screen_suppressed: false,
            file_loader: None,
            pending_effects: Vec::new(),
            pending_requests: Vec::new(),
            pending_cin_requests: Vec::new(),
            pending_cin_draws: Vec::new(),
            cgame_events: 0,
            ui_events: 0,
            cgame_loaded: false,
            ui_loaded: false,
            shell_in_game: false,
            argv: Vec::new(),
            queued: Vec::new(),
            to_server: Vec::new(),
            game_commands: Vec::new(),
            log: Vec::new(),
            cursor_mode: CursorMode::default(),
            console_route: super::host::ConsoleRoute::Auto,
        }
    }

    /// Host side: stage argv before `console_command`. The client
    /// core's command argv mirrors it, as the trap dispatch reads
    /// argv from the core.
    pub fn set_argv(&mut self, argv: Vec<Vec<u8>>) {
        self.core.set_command_argv(argv.clone());
        self.argv = argv;
    }

    pub fn argv(&self) -> &[Vec<u8>] {
        &self.argv
    }

    /// Host side: take console text queued during an entry point,
    /// to run after it returns (never inside the call).
    pub fn take_queued(&mut self) -> Vec<Vec<u8>> {
        core::mem::take(&mut self.queued)
    }

    /// Host side: take reliable commands queued for the server.
    pub fn take_to_server(&mut self) -> Vec<Vec<u8>> {
        core::mem::take(&mut self.to_server)
    }

    pub fn log(&self) -> &[Vec<u8>] {
        &self.log
    }

    pub fn catcher(&self) -> KeyCatcher {
        KeyCatcher(self.core.input.catcher)
    }

    pub fn cursor_mode(&self) -> CursorMode {
        self.cursor_mode
    }

    pub fn game_commands(&self) -> &[Vec<u8>] {
        &self.game_commands
    }

    /// Host/test side: a parsed snapshot joins the core ring.
    pub fn push_snapshot(&mut self, record: SnapshotRecord) {
        let mut snap = client::Snapshot::default();
        snap.summary.message_num = record.number;
        snap.summary.server_time_ms = record.server_time_ms;
        snap.summary.valid = true;
        snap.snap_flags = record.snap_flags;
        snap.ping = record.ping;
        snap.player = *record.player.words();
        snap.entities = record.entities.iter().map(|e| *e.words()).collect();
        let len = record.areamask.len().min(32);
        snap.areamask[..len].copy_from_slice(&record.areamask[..len]);
        snap.areamask_len = len;
        if self.core.snapshot_ring.len() < 32 {
            self.core
                .snapshot_ring
                .resize(32, client::Snapshot::default());
        }
        self.core.snapshot_ring[(record.number & 31) as usize] = snap.clone();
        self.core.snap = snap;
    }

    /// Host side: session end discards session-only state. The
    /// core's snapshot ring and server commands are session state
    /// the disconnect legs already clear in stock order; the
    /// capability caches and queued reliable text go here. Shell
    /// state (catcher, bindings, console, queued console text) is
    /// preserved.
    pub fn clear_session(&mut self) {
        self.to_server.clear();
    }

    fn snapshot_view(snap: &client::Snapshot) -> SnapshotView<'_> {
        SnapshotView {
            number: snap.summary.message_num,
            server_time_ms: snap.summary.server_time_ms,
            snap_flags: snap.snap_flags,
            ping: snap.ping,
            player: &snap.player,
            entities: &snap.entities,
            areamask: &snap.areamask[..snap.areamask_len.min(32)],
        }
    }

    fn fault(fault: Fault) -> GameFault {
        match fault {
            Fault::Drop(text) => GameFault::Drop(text),
            Fault::Fatal(text) => GameFault::Fatal(text),
        }
    }
}

impl ClientCapabilities for ClientState {
    fn snapshots(&mut self) -> &mut dyn Snapshots {
        self
    }
    fn assets(&mut self) -> &mut dyn Assets {
        self
    }
    fn scene(&mut self) -> &mut dyn Scene {
        self
    }
    fn draw2d(&mut self) -> &mut dyn Draw2d {
        self
    }
    fn sound(&mut self) -> &mut dyn Sound {
        self
    }
    fn input(&mut self) -> &mut dyn Input {
        self
    }
    fn cvars(&mut self) -> &mut dyn Cvars {
        self
    }
    fn commands(&mut self) -> &mut dyn ClientCommands {
        self
    }
    fn vfs(&mut self) -> &mut dyn Vfs {
        self
    }
    fn clock(&mut self) -> &mut dyn Clock {
        self
    }
    fn log(&mut self) -> &mut dyn Log {
        self
    }
    fn legacy(&mut self) -> Option<&mut dyn Any> {
        Some(self)
    }
}

impl Snapshots for ClientState {
    fn current(&self) -> Option<SnapshotView<'_>> {
        self.core
            .snap
            .summary
            .valid
            .then(|| Self::snapshot_view(&self.core.snap))
    }
    fn get(&self, number: i32) -> Option<SnapshotView<'_>> {
        if number > self.core.snap.summary.message_num
            || self.core.snap.summary.message_num - number >= 32
        {
            return None;
        }
        let slot = self.core.snapshot_ring.get((number & 31) as usize)?;
        (slot.summary.valid && slot.summary.message_num == number)
            .then(|| Self::snapshot_view(slot))
    }
    fn cursor(&self) -> SnapshotCursor {
        if self.core.snap.summary.valid {
            SnapshotCursor {
                number: self.core.snap.summary.message_num,
                server_time_ms: self.core.snap.summary.server_time_ms,
            }
        } else {
            SnapshotCursor {
                number: -1,
                server_time_ms: 0,
            }
        }
    }
    fn server_command(&self, number: i32) -> Option<&[u8]> {
        // The core keeps reliable server commands in a 64-slot
        // ring indexed by sequence, as CG_GETSERVERCOMMAND reads
        // it; cycled-out and not-yet-received numbers answer
        // None here (the trap route owns the error wording).
        if number <= self.core.server_command_sequence - 64
            || number > self.core.server_command_sequence
        {
            return None;
        }
        self.core
            .server_commands
            .get((number & 63) as usize)
            .map(|text| text.as_slice())
    }
    fn configstring(&self, index: u32) -> &[u8] {
        self.core
            .configstrings
            .get(index as usize)
            .map(|s| s.as_slice())
            .unwrap_or(&[])
    }
    fn current_cmd_number(&self) -> i32 {
        self.core.cmd_number
    }
    fn usercmd(&self, number: i32) -> Option<UserCmd> {
        let cmd = self.core.cmd_at(number);
        Some(UserCmd {
            server_time: cmd.server_time_ms,
            angles: cmd.angles,
            buttons: cmd.buttons as i32,
            weapon: cmd.weapon,
            forward: cmd.forward,
            right: cmd.right,
            up: cmd.up,
        })
    }
}

impl ClientCommands for ClientState {
    fn argc(&self) -> usize {
        self.argv.len()
    }
    fn argv(&self, n: usize) -> &[u8] {
        self.argv.get(n).map(|a| a.as_slice()).unwrap_or(&[])
    }
    fn args(&self) -> Vec<u8> {
        // Stock CG_ARGS joins argv[1..] with spaces.
        let mut out = Vec::new();
        for (i, arg) in self.argv.iter().skip(1).enumerate() {
            if i > 0 {
                out.push(b' ');
            }
            out.extend_from_slice(arg);
        }
        out
    }
    fn queue(&mut self, text: &[u8]) {
        self.queued.push(text.to_vec());
    }
    fn add(&mut self, name: &[u8]) {
        if !self.game_commands.iter().any(|c| c == name) {
            self.game_commands.push(name.to_vec());
        }
        self.core.add_cgame_command(name);
    }
    fn remove(&mut self, name: &[u8]) {
        self.game_commands.retain(|c| c != name);
        self.core.remove_cgame_command(name);
    }
    fn send_to_server(&mut self, text: &[u8]) {
        self.to_server.push(text.to_vec());
    }
}

impl Log for ClientState {
    fn print(&mut self, text: &[u8]) {
        self.log.push(text.to_vec());
        self.services.native_log(text);
    }
}

impl Input for ClientState {
    fn is_down(&self, key: i32) -> bool {
        self.core.key_is_down(key)
    }
    fn catcher(&self) -> KeyCatcher {
        KeyCatcher(self.core.input.catcher)
    }
    fn set_catcher(&mut self, catcher: KeyCatcher) {
        self.core.input.catcher = catcher.0;
        self.console.set_catcher(catcher.0);
    }
    fn set_cursor_mode(&mut self, mode: CursorMode) {
        self.cursor_mode = mode;
    }
    fn binding(&self, key: i32) -> Vec<u8> {
        self.core.binding(key).to_vec()
    }
    fn set_binding(&mut self, key: i32, binding: &[u8]) {
        self.core.set_binding(key, binding);
    }
    fn key_name(&self, key: i32) -> Vec<u8> {
        client::keynum_to_string(key)
    }
    fn key_for_binding(&self, binding: &[u8]) -> Option<i32> {
        let key = self.core.key_for_binding(binding);
        (key >= 0).then_some(key)
    }
    fn clear_states(&mut self) {
        let _ = self.core.clear_key_states(self.core.realtime_ms as u32);
    }
    fn set_usercmd_value(&mut self, weapon: i32, sensitivity: f32) {
        self.core.set_usercmd_value(weapon, sensitivity);
    }
}

impl Assets for ClientState {
    fn register_model(&mut self, name: &[u8]) -> ModelHandle {
        self.services.native_register_model(name)
    }
    fn register_skin(&mut self, name: &[u8]) -> SkinHandle {
        self.services.native_register_skin(name)
    }
    fn register_shader(&mut self, name: &[u8], no_mip: bool) -> ShaderHandle {
        self.services.native_register_shader(name, no_mip)
    }
    fn register_font(&mut self, name: &[u8], point_size: i32) {
        self.services.native_register_font(name, point_size)
    }
    fn register_sound(&mut self, name: &[u8]) -> SoundHandle {
        self.services.native_register_sound(name)
    }
    fn model_bounds(&mut self, model: ModelHandle) -> Option<(Vec3, Vec3)> {
        self.services.native_model_bounds(model)
    }
    fn tag_transform(
        &mut self,
        model: ModelHandle,
        start_frame: i32,
        end_frame: i32,
        fraction: f32,
        tag: &[u8],
    ) -> Option<([Vec3; 3], Vec3)> {
        self.services
            .native_tag_transform(model, start_frame, end_frame, fraction, tag)
    }
    fn remap_shader(&mut self, old: &[u8], new: &[u8], time_offset: &[u8]) {
        self.services.native_remap_shader(old, new, time_offset)
    }
    fn load_world(&mut self, name: &[u8]) -> Result<(), GameFault> {
        self.services.native_load_world(name).map_err(Self::fault)
    }
}

impl Scene for ClientState {
    fn clear(&mut self) {
        self.services.native_scene_clear()
    }
    fn add_entity(&mut self, entity: &SceneEntity) {
        self.services.native_scene_add_entity(entity)
    }
    fn add_poly(&mut self, shader: ShaderHandle, verts: &[SceneVertex]) {
        self.services.native_scene_add_poly(shader, verts)
    }
    fn add_light(&mut self, origin: Vec3, radius: f32, color: Vec3, additive: bool) {
        self.services
            .native_scene_add_light(origin, radius, color, additive)
    }
    fn render(&mut self, view: &SceneView) {
        self.services.native_scene_render(view)
    }
    fn light_for_point(&mut self, point: Vec3) -> PointLight {
        self.services.native_light_for_point(point)
    }
    fn in_pvs(&mut self, a: Vec3, b: Vec3) -> bool {
        self.services.native_in_pvs(a, b)
    }
}

impl Draw2d for ClientState {
    fn set_color(&mut self, color: Option<[f32; 4]>) {
        self.services.native_set_color(color)
    }
    fn draw_pic(&mut self, x: f32, y: f32, w: f32, h: f32, st: [f32; 4], shader: ShaderHandle) {
        self.services.native_draw_pic(x, y, w, h, st, shader)
    }
    fn display(&self) -> DisplayConfig {
        self.services.native_display()
    }
}

impl Sound for ClientState {
    fn start_sound(&mut self, origin: Option<Vec3>, entity: i32, channel: i32, sound: SoundHandle) {
        self.services
            .native_start_sound(origin, entity, channel, sound)
    }
    fn start_local_sound(&mut self, sound: SoundHandle, channel: i32) {
        self.services.native_start_local_sound(sound, channel)
    }
    fn clear_looping(&mut self) {
        self.services.native_clear_looping()
    }
    fn add_looping(
        &mut self,
        entity: i32,
        origin: Vec3,
        velocity: Vec3,
        sound: SoundHandle,
        real: bool,
    ) {
        self.services
            .native_add_looping(entity, origin, velocity, sound, real)
    }
    fn stop_looping(&mut self, entity: i32) {
        self.services.native_stop_looping(entity)
    }
    fn update_entity_position(&mut self, entity: i32, origin: Vec3) {
        self.services.native_update_entity_position(entity, origin)
    }
    fn respatialize(&mut self, entity: i32, origin: Vec3, axis: [Vec3; 3]) {
        self.services.native_respatialize(entity, origin, axis)
    }
    fn start_background_track(&mut self, intro: &[u8], loop_track: &[u8]) {
        self.services
            .native_start_background_track(intro, loop_track)
    }
    fn stop_background_track(&mut self) {
        self.services.native_stop_background_track()
    }
}

impl Cvars for ClientState {
    fn register(
        &mut self,
        name: &[u8],
        default: &[u8],
        flags: CvarFlags,
    ) -> Result<CvarHandle, GameFault> {
        let handle = self
            .services
            .native_cvar_register(name, default, flags.0 as u32)
            .map_err(Self::fault)?;
        Ok(CvarHandle(handle as u32))
    }
    fn read(&self, handle: CvarHandle) -> Result<Option<CvarRead<'_>>, GameFault> {
        Ok(self.services.native_cvar_read(handle.0 as i32).map(
            |(count, value, integer, string)| CvarRead {
                modification_count: count,
                value,
                integer,
                string,
            },
        ))
    }
    fn set(&mut self, name: &[u8], value: Option<&[u8]>) -> Result<(), GameFault> {
        self.services
            .native_cvar_set(name, value)
            .map_err(Self::fault)
    }
    fn integer(&self, name: &[u8]) -> i32 {
        self.services.native_cvar_integer(name)
    }
    fn string(&self, name: &[u8]) -> Option<&[u8]> {
        self.services.native_cvar_string(name)
    }
    fn serverinfo(&self) -> Vec<u8> {
        self.services.native_cvar_serverinfo()
    }
}

impl Vfs for ClientState {
    fn read(&mut self, path: &[u8]) -> Option<Vec<u8>> {
        self.services.native_read_file(path)
    }
    fn list(&mut self, dir: &[u8], extension: &[u8]) -> Vec<Vec<u8>> {
        self.services.native_list_files(dir, extension)
    }
}

impl Clock for ClientState {
    fn milliseconds(&mut self) -> i32 {
        self.services.native_clock_ms()
    }
    fn real_time(&mut self) -> contracts::RealTime {
        // The platform clock leg carries no wall time yet (the
        // UI_REAL_TIME trap answers the same zeroed shape).
        contracts::RealTime {
            seconds: 0,
            sec: 0,
            min: 0,
            hour: 0,
            mday: 0,
            mon: 0,
            year: 0,
            wday: 0,
            yday: 0,
            isdst: 0,
        }
    }
}
