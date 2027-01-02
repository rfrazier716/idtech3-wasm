//! [`ClientState`]: everything the typed client host owns, and the
//! capability contexts implemented over it once. Campaign #127
//! (S3 #199, fix loop after review 1): these impls are the only
//! bodies of the client capabilities. Native games reach them
//! through the contexts; the cgame+ui adapter decodes each stock
//! service trap into a call on the same contexts, and reaches this
//! type directly (by downcasting `ClientCtx::legacy`) only for its
//! legacy set and module plumbing. The stock side effects a trap
//! body had (a server command's interception and argv, a catcher
//! change releasing held keys, the `Com_Error` a future snapshot
//! raises) live in these impls, so a native call and a QVM call are
//! one call.

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::any::Any;

use client::{
    ClientCore, Effect, LifecycleCall, PakFacts, RedirectTarget, ScreenCall, ScreenFacts,
};
use contracts::{
    Assets, ClientCapabilities, ClientCollision, ClientCommands, ClipTrace, Clock, Collider,
    CursorMode, CvarFlags, CvarHandle, CvarRead, Cvars, DisplayConfig, Draw2d, Font, GameFault,
    Input, KeyCatcher, Log, ModelHandle, PointLight, Scene, SceneEntity, SceneVertex, SceneView,
    ShaderHandle, SkinHandle, SnapshotCursor, SnapshotView, Snapshots, Sound, SoundHandle,
    TraceResult, UserCmd, Vec3, Vfs,
};
use netcode::transport::Transport;

use super::cinematics::{CinRequest, Cinematics};
use super::console_ui::ConsoleUi;
use super::services::{FrameArgs, HostAction, InputService, Request, RetainedServices};
use crate::observe::Record;
use crate::output::Fault;

/// Stock `CVAR_SERVERINFO` (q_shared.h).
const CVAR_SERVERINFO: i32 = 0x0004;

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
    /// Entry-point outcomes, drained by the host method that
    /// called the entry point and settled by the app in order.
    /// Capability calls and the adapter's legacy set queue here;
    /// nothing a call queues runs inside the call, and no
    /// capability call re-enters the game.
    pub pending_effects: Vec<Effect>,
    pub pending_requests: Vec<Request>,
    pub pending_cin_requests: Vec<CinRequest>,
    pub pending_cin_draws: Vec<i32>,
    /// Guest entry/trap counts and module presence the adapter
    /// keeps (legacy only); drivers read these to prove the guest
    /// ran.
    #[cfg(feature = "legacy-qvm")]
    pub cgame_events: u64,
    #[cfg(feature = "legacy-qvm")]
    pub ui_events: u64,
    #[cfg(feature = "legacy-qvm")]
    pub cgame_loaded: bool,
    #[cfg(feature = "legacy-qvm")]
    pub ui_loaded: bool,
    /// The bounds (mins, maxs) the cgame last gave a temporary clip
    /// model; its box handle names them until the next one.
    #[cfg(feature = "legacy-qvm")]
    pub clip_box: (Vec3, Vec3),
    /// The shell is (re)entering while a session is up: the app
    /// knows it from its server/loopback/demo legs, which the core
    /// session state alone does not carry on the loopback seat.
    pub shell_in_game: bool,
    cursor_mode: CursorMode,
    /// The last snapshot [`Snapshots::get`] lent, owned here so the
    /// view can borrow it (the core ring answers a copy).
    snapshot_lent: client::Snapshot,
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
            #[cfg(feature = "legacy-qvm")]
            cgame_events: 0,
            #[cfg(feature = "legacy-qvm")]
            ui_events: 0,
            #[cfg(feature = "legacy-qvm")]
            cgame_loaded: false,
            #[cfg(feature = "legacy-qvm")]
            ui_loaded: false,
            #[cfg(feature = "legacy-qvm")]
            clip_box: ([0.0; 3], [0.0; 3]),
            shell_in_game: false,
            cursor_mode: CursorMode::default(),
            snapshot_lent: client::Snapshot::default(),
            console_route: super::host::ConsoleRoute::Auto,
        }
    }

    /// Host side: stage argv before `console_command`. The core's
    /// command argv is the one owner the [`ClientCommands`] reads
    /// answer from (a server command read retokenizes it, as
    /// stock `Cmd_TokenizeString` does).
    pub fn set_argv(&mut self, argv: Vec<Vec<u8>>) {
        self.core.set_command_argv(argv);
    }

    pub fn argv(&self) -> &[Vec<u8>] {
        &self.core.command_argv
    }

    pub fn catcher(&self) -> KeyCatcher {
        KeyCatcher(self.core.input.catcher)
    }

    pub fn cursor_mode(&self) -> CursorMode {
        self.cursor_mode
    }

    /// The frame facts screen and service calls carry: the client
    /// clocks and the newest snapshot and usercmd, as the cgame
    /// entry legs read them.
    pub fn frame_args(&self) -> FrameArgs {
        FrameArgs {
            now_ms: self.core.realtime_ms,
            server_time_ms: self.core.server_time_ms,
            snapshot_num: self.core.snap.summary.message_num,
            usercmd_time_ms: self.core.cmd_at(self.core.cmd_number).server_time_ms,
        }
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
    /// the disconnect legs already clear in stock order; the lent
    /// snapshot goes here. Shell state (catcher, bindings, console,
    /// queued console text) is preserved.
    pub fn clear_session(&mut self) {
        self.snapshot_lent = client::Snapshot::default();
    }

    fn snapshot_view(snap: &client::Snapshot) -> SnapshotView<'_> {
        SnapshotView {
            number: snap.summary.message_num,
            server_time_ms: snap.summary.server_time_ms,
            snap_flags: snap.snap_flags,
            ping: snap.ping,
            player: &snap.player,
            entities: &snap.entities,
            areamask: &snap.areamask[..],
            server_command_sequence: snap.server_command_num,
        }
    }

    fn fault(fault: Fault) -> GameFault {
        match fault {
            Fault::Drop(text) => GameFault::Drop(text),
            Fault::Fatal(text) => GameFault::Fatal(text),
        }
    }

    /// The core's input-domain clock (`cls.realtime`), which key
    /// releases a catcher change synthesizes are stamped with.
    fn input_time(&self) -> u32 {
        self.core.realtime_ms as u32
    }
}

/// `Cmd_TokenizeString` as `CL_GetServerCommand` applies it to a
/// server command before cgame reads its argv: whitespace splits,
/// double quotes group.
fn tokenize(s: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < s.len() {
        while i < s.len() && s[i] <= b' ' {
            i += 1;
        }
        if i >= s.len() {
            break;
        }
        if s[i] == b'"' {
            i += 1;
            let start = i;
            while i < s.len() && s[i] != b'"' {
                i += 1;
            }
            out.push(s[start..i].to_vec());
            if i < s.len() {
                i += 1;
            }
        } else {
            let start = i;
            while i < s.len() && s[i] > b' ' {
                i += 1;
            }
            out.push(s[start..i].to_vec());
        }
    }
    out
}

impl ClientCapabilities for ClientState {
    fn snapshots(&mut self) -> &mut dyn Snapshots {
        self
    }
    fn collision(&mut self) -> &mut dyn ClientCollision {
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
    #[cfg(feature = "legacy-qvm")]
    fn legacy(&mut self) -> Option<&mut dyn Any> {
        Some(self)
    }
    #[cfg(not(feature = "legacy-qvm"))]
    fn legacy(&mut self) -> Option<&mut dyn Any> {
        None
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
    fn get(&mut self, number: i32) -> Option<SnapshotView<'_>> {
        // CL_GetSnapshot (cl_cgame.c:211): a number past the newest
        // is a Com_Error, queued as the core's error effect.
        let (snap, effects) = self.core.cgame_snapshot(number);
        self.pending_effects.extend(effects.effects);
        self.snapshot_lent = snap?;
        Some(Self::snapshot_view(&self.snapshot_lent))
    }
    fn cursor(&self) -> SnapshotCursor {
        let (number, server_time_ms) = self.core.current_snapshot_number();
        SnapshotCursor {
            number,
            server_time_ms,
        }
    }
    fn server_command(&mut self, number: i32) -> Option<Vec<u8>> {
        // CL_GetServerCommand (cl_cgame.c:343): the core keeps the
        // interception and error legs; the host legs around a
        // delivered command follow.
        let (cmd, effects) = self.core.get_server_command(number);
        self.pending_effects.extend(effects.effects);
        let cmd = cmd?;
        if cmd.starts_with(b"map_restart") {
            // Con_ClearNotify + cl.cmds cleared (cl_cgame.c:428);
            // C memsets cl.cmds only, cmdNumber keeps counting.
            let frame = self.frame_args();
            for slot in &mut self.core.cmds {
                *slot = Default::default();
            }
            if self.defer_host_actions {
                self.pending_actions
                    .push(HostAction::Screen(ScreenCall::ConsoleDraw, frame));
            } else {
                self.services.screen_call(ScreenCall::ConsoleDraw, frame);
            }
        }
        if cmd.starts_with(b"clientLevelShot") && self.core.settings.local_server {
            self.pending_requests.push(Request::RunCommand {
                command: b"wait ; wait ; wait ; wait ; screenshot levelshot\n".to_vec(),
                redirect: RedirectTarget::None,
                capture: false,
                execute_now: false,
                insert: false,
            });
        }
        self.core.set_command_argv(tokenize(&cmd));
        Some(cmd)
    }
    fn configstring(&self, index: u32) -> &[u8] {
        self.core
            .configstrings
            .get(index as usize)
            .map(|s| s.as_slice())
            .unwrap_or(&[])
    }
    fn current_cmd_number(&self) -> i32 {
        self.core.current_cmd_number()
    }
    fn usercmd(&mut self, number: i32) -> Option<UserCmd> {
        // CL_GetUserCmd (cl_cgame.c:146): a future number is the
        // core's error effect, an overwritten one a clean miss.
        let (cmd, effects) = self.core.get_usercmd(number);
        self.pending_effects.extend(effects.effects);
        let cmd = cmd?;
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

impl ClientCollision for ClientState {
    fn trace(
        &mut self,
        request: &ClipTrace,
        collider: &Collider,
    ) -> Result<TraceResult, GameFault> {
        super::clip::trace(self.services.native_clip(), request, collider)
    }
    fn point_contents(&mut self, point: Vec3, collider: &Collider) -> Result<i32, GameFault> {
        super::clip::point_contents(self.services.native_clip(), point, collider)
    }
    fn inline_model_count(&mut self) -> u32 {
        super::clip::inline_model_count(self.services.native_clip())
    }
}

impl ClientCommands for ClientState {
    fn argc(&self) -> usize {
        self.core.command_argv.len()
    }
    fn argv(&self, n: usize) -> &[u8] {
        self.core
            .command_argv
            .get(n)
            .map(|a| a.as_slice())
            .unwrap_or(&[])
    }
    fn args(&self) -> Vec<u8> {
        // Stock CG_ARGS joins argv[1..] with spaces.
        if self.core.command_argv.len() > 1 {
            self.core.command_argv[1..].join(&b' ')
        } else {
            Vec::new()
        }
    }
    fn queue(&mut self, text: &[u8]) {
        // Cbuf_AddText: runs after the entry point returns.
        self.pending_requests.push(Request::RunCommand {
            command: text.to_vec(),
            redirect: RedirectTarget::None,
            capture: false,
            execute_now: false,
            insert: false,
        });
    }
    fn add(&mut self, name: &[u8]) {
        self.core.add_cgame_command(name);
    }
    fn remove(&mut self, name: &[u8]) {
        self.core.remove_cgame_command(name);
    }
    fn send_to_server(&mut self, text: &[u8]) {
        let effects = self.core.add_reliable_command(text, false);
        self.pending_effects.extend(effects.effects);
    }
}

impl Log for ClientState {
    fn print(&mut self, text: &[u8]) {
        // Com_Printf: the console and the page log, in effect order.
        self.pending_effects.push(Effect::Console {
            line: text.to_vec(),
            developer: false,
        });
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
        // Key_SetCatcher: a change releases held keys first.
        let time = self.input_time();
        let effects = self.core.set_key_catcher(catcher.0, time);
        self.pending_effects.extend(effects.effects);
        self.console.set_catcher(catcher.0);
        if self.defer_host_actions {
            // Deferred hosts settle the retained catcher leg as an
            // ordered action after the entry point returns.
            self.pending_actions
                .push(HostAction::Effect(Effect::Lifecycle {
                    call: LifecycleCall::SetKeyCatcher { catcher: catcher.0 },
                }));
        }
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
        let time = self.input_time();
        let effects = self.core.clear_key_states(time);
        self.pending_effects.extend(effects.effects);
        // Mirror leg: the retained down/repeat copy zeroes in
        // settle, without re-entering key routing (the binding-up
        // effects above already carry the releases).
        self.pending_effects.push(Effect::Lifecycle {
            call: LifecycleCall::ClearKeyStates,
        });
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
    fn register_shader(&mut self, name: &[u8], no_mip: bool) -> Result<ShaderHandle, GameFault> {
        self.services
            .native_register_shader(name, no_mip)
            .map_err(Self::fault)
    }
    fn register_font(&mut self, name: &[u8], point_size: i32) -> Option<Font> {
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
    fn remap_shader(
        &mut self,
        old: &[u8],
        new: &[u8],
        time_offset: &[u8],
    ) -> Result<(), GameFault> {
        self.services
            .native_remap_shader(old, new, time_offset)
            .map_err(Self::fault)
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
    fn render(&mut self, view: &SceneView) -> Result<(), GameFault> {
        self.services.native_scene_render(view).map_err(Self::fault)
    }
    fn light_for_point(&mut self, point: Vec3) -> Option<PointLight> {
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
    fn clear_looping(&mut self, kill_all: bool) {
        self.services.native_clear_looping(kill_all)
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
        self.services
            .native_cvar_read(handle.0 as i32)
            .map_err(Self::fault)
    }
    fn set(&mut self, name: &[u8], value: Option<&[u8]>) -> Result<(), GameFault> {
        self.services
            .native_cvar_set(name, value)
            .map_err(Self::fault)
    }
    fn integer(&self, name: &[u8]) -> i32 {
        self.services.native_cvar_integer(name)
    }
    fn value(&self, name: &[u8]) -> f32 {
        self.services.native_cvar_value(name)
    }
    fn reset(&mut self, name: &[u8]) {
        self.services.native_cvar_reset(name)
    }
    fn info(&self, flags: CvarFlags) -> Vec<u8> {
        self.services.native_cvar_info(flags.0 as u32)
    }
    fn string(&self, name: &[u8]) -> Option<&[u8]> {
        self.services.native_cvar_string(name)
    }
    fn serverinfo(&self) -> Vec<u8> {
        self.services.native_cvar_info(CVAR_SERVERINFO as u32)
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
        // The platform clock leg carries no wall time yet: the
        // epoch, every field zero.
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
