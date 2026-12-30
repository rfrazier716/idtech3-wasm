//! [`ClientState`]: everything the typed client host owns, and the
//! capability contexts implemented over it once. S3 scaffold
//! (#199): the state the phase rules and seeded tests pin (argv,
//! queued console text, log, catcher, the snapshot ring) is real;
//! asset/scene/draw2d/sound/cvar/vfs/clock bodies are `todo!` for
//! the fill, which wires them over core mechanism (renderer, audio,
//! console, packs) as the legacy `ClientHost` leg is deleted.

use alloc::vec::Vec;
use core::any::Any;

use contracts::{
    Assets, ClientCapabilities, ClientCommands, Clock, CursorMode, Cvars, DisplayConfig, Draw2d,
    EntityWords, GameFault, Input, KeyCatcher, Log, ModelHandle, PlayerWords, PointLight, Scene,
    SceneEntity, SceneVertex, SceneView, ShaderHandle, SkinHandle, SnapshotCursor, SnapshotView,
    Snapshots, Sound, SoundHandle, UserCmd, Vec3, Vfs,
};

/// One snapshot as the host's ring keeps it; [`Snapshots`] lends
/// borrowed views over these records, never copies.
#[derive(Clone, Debug, Default)]
pub struct SnapshotRecord {
    pub number: i32,
    pub server_time_ms: i32,
    pub snap_flags: i32,
    pub ping: i32,
    pub player: PlayerWords,
    pub entities: Vec<EntityWords>,
    pub areamask: Vec<u8>,
}

/// The typed client host's state. The cgame+ui adapter reaches the
/// legacy mechanism on this type by downcasting
/// `ClientCtx::legacy` (see `super::legacy`); native games cannot
/// name it.
#[derive(Default)]
pub struct ClientState {
    /// Argv of the console command being handled.
    argv: Vec<Vec<u8>>,
    /// Console text queued to run after the entry point returns.
    queued: Vec<Vec<u8>>,
    /// Reliable commands queued for the server.
    to_server: Vec<Vec<u8>>,
    /// Console commands the game registered.
    game_commands: Vec<Vec<u8>>,
    /// Game log output, in order.
    log: Vec<Vec<u8>>,
    catcher: KeyCatcher,
    cursor_mode: CursorMode,
    /// The snapshot ring, oldest first. Session-only: cleared at
    /// session end by the host, never visible from the shell.
    snapshots: Vec<SnapshotRecord>,
    configstrings: Vec<Vec<u8>>,
    server_commands: Vec<(i32, Vec<u8>)>,
    usercmds: Vec<(i32, UserCmd)>,
}

impl ClientState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Host side: stage argv before `console_command`.
    pub fn set_argv(&mut self, argv: Vec<Vec<u8>>) {
        self.argv = argv;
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
        self.catcher
    }

    pub fn cursor_mode(&self) -> CursorMode {
        self.cursor_mode
    }

    /// Host side: a parsed snapshot joins the ring.
    pub fn push_snapshot(&mut self, record: SnapshotRecord) {
        self.snapshots.push(record);
    }

    /// Host side: session end discards session-only state
    /// (snapshot history, server commands, usercmd history);
    /// shell state (catcher, bindings, queued text) is preserved.
    pub fn clear_session(&mut self) {
        self.snapshots.clear();
        self.server_commands.clear();
        self.usercmds.clear();
        self.configstrings.clear();
    }

    fn view(record: &SnapshotRecord) -> SnapshotView<'_> {
        SnapshotView {
            number: record.number,
            server_time_ms: record.server_time_ms,
            snap_flags: record.snap_flags,
            ping: record.ping,
            player: &record.player,
            entities: &record.entities,
            areamask: &record.areamask,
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
        self.snapshots.last().map(Self::view)
    }
    fn get(&self, number: i32) -> Option<SnapshotView<'_>> {
        self.snapshots
            .iter()
            .find(|r| r.number == number)
            .map(Self::view)
    }
    fn cursor(&self) -> SnapshotCursor {
        match self.snapshots.last() {
            Some(r) => SnapshotCursor {
                number: r.number,
                server_time_ms: r.server_time_ms,
            },
            None => SnapshotCursor {
                number: -1,
                server_time_ms: 0,
            },
        }
    }
    fn server_command(&self, number: i32) -> Option<&[u8]> {
        self.server_commands
            .iter()
            .find(|(n, _)| *n == number)
            .map(|(_, text)| text.as_slice())
    }
    fn configstring(&self, index: u32) -> &[u8] {
        self.configstrings
            .get(index as usize)
            .map(|s| s.as_slice())
            .unwrap_or(&[])
    }
    fn current_cmd_number(&self) -> i32 {
        self.usercmds.last().map(|(n, _)| *n).unwrap_or(0)
    }
    fn usercmd(&self, number: i32) -> Option<UserCmd> {
        self.usercmds
            .iter()
            .find(|(n, _)| *n == number)
            .map(|(_, cmd)| *cmd)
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
    }
    fn remove(&mut self, name: &[u8]) {
        self.game_commands.retain(|c| c != name);
    }
    fn send_to_server(&mut self, text: &[u8]) {
        self.to_server.push(text.to_vec());
    }
}

impl Log for ClientState {
    fn print(&mut self, text: &[u8]) {
        self.log.push(text.to_vec());
    }
}

impl Input for ClientState {
    fn is_down(&self, _key: i32) -> bool {
        todo!("S3 fill: key state over core input")
    }
    fn catcher(&self) -> KeyCatcher {
        self.catcher
    }
    fn set_catcher(&mut self, catcher: KeyCatcher) {
        self.catcher = catcher;
    }
    fn set_cursor_mode(&mut self, mode: CursorMode) {
        self.cursor_mode = mode;
    }
    fn binding(&self, _key: i32) -> Vec<u8> {
        todo!("S3 fill: key bindings over core input")
    }
    fn set_binding(&mut self, _key: i32, _binding: &[u8]) {
        todo!("S3 fill: key bindings over core input")
    }
    fn key_name(&self, _key: i32) -> Vec<u8> {
        todo!("S3 fill: key names over core input")
    }
    fn key_for_binding(&self, _binding: &[u8]) -> Option<i32> {
        todo!("S3 fill: key bindings over core input")
    }
    fn clear_states(&mut self) {
        todo!("S3 fill: key state over core input")
    }
    fn set_usercmd_value(&mut self, _weapon: i32, _sensitivity: f32) {
        todo!("S3 fill: usercmd stamping over core input")
    }
}

impl Assets for ClientState {
    fn register_model(&mut self, _name: &[u8]) -> ModelHandle {
        todo!("S3 fill: asset registration over core renderer")
    }
    fn register_skin(&mut self, _name: &[u8]) -> SkinHandle {
        todo!("S3 fill: asset registration over core renderer")
    }
    fn register_shader(&mut self, _name: &[u8], _no_mip: bool) -> ShaderHandle {
        todo!("S3 fill: asset registration over core renderer")
    }
    fn register_font(&mut self, _name: &[u8], _point_size: i32) {
        todo!("S3 fill: asset registration over core renderer")
    }
    fn register_sound(&mut self, _name: &[u8]) -> SoundHandle {
        todo!("S3 fill: asset registration over core audio")
    }
    fn model_bounds(&mut self, _model: ModelHandle) -> Option<(Vec3, Vec3)> {
        todo!("S3 fill: model queries over core renderer")
    }
    fn tag_transform(
        &mut self,
        _model: ModelHandle,
        _start_frame: i32,
        _end_frame: i32,
        _fraction: f32,
        _tag: &[u8],
    ) -> Option<([Vec3; 3], Vec3)> {
        todo!("S3 fill: model queries over core renderer")
    }
    fn remap_shader(&mut self, _old: &[u8], _new: &[u8], _time_offset: &[u8]) {
        todo!("S3 fill: shader remap over core renderer")
    }
    fn load_world(&mut self, _name: &[u8]) -> Result<(), GameFault> {
        todo!("S3 fill: world load over core renderer")
    }
}

impl Scene for ClientState {
    fn clear(&mut self) {
        todo!("S3 fill: scene submission over core renderer")
    }
    fn add_entity(&mut self, _entity: &SceneEntity) {
        todo!("S3 fill: scene submission over core renderer")
    }
    fn add_poly(&mut self, _shader: ShaderHandle, _verts: &[SceneVertex]) {
        todo!("S3 fill: scene submission over core renderer")
    }
    fn add_light(&mut self, _origin: Vec3, _radius: f32, _color: Vec3, _additive: bool) {
        todo!("S3 fill: scene submission over core renderer")
    }
    fn render(&mut self, _view: &SceneView) {
        todo!("S3 fill: scene submission over core renderer")
    }
    fn light_for_point(&mut self, _point: Vec3) -> PointLight {
        todo!("S3 fill: scene queries over core renderer")
    }
    fn in_pvs(&mut self, _a: Vec3, _b: Vec3) -> bool {
        todo!("S3 fill: scene queries over core renderer")
    }
}

impl Draw2d for ClientState {
    fn set_color(&mut self, _color: Option<[f32; 4]>) {
        todo!("S3 fill: 2D drawing over core renderer")
    }
    fn draw_pic(&mut self, _x: f32, _y: f32, _w: f32, _h: f32, _shader: ShaderHandle) {
        todo!("S3 fill: 2D drawing over core renderer")
    }
    fn display(&self) -> DisplayConfig {
        todo!("S3 fill: display facts from the app")
    }
}

impl Sound for ClientState {
    fn start_sound(&mut self, _origin: Option<Vec3>, _entity: i32, _channel: i32, _s: SoundHandle) {
        todo!("S3 fill: sound over core audio")
    }
    fn start_local_sound(&mut self, _s: SoundHandle, _channel: i32) {
        todo!("S3 fill: sound over core audio")
    }
    fn clear_looping(&mut self) {
        todo!("S3 fill: sound over core audio")
    }
    fn add_looping(&mut self, _e: i32, _o: Vec3, _v: Vec3, _s: SoundHandle, _real: bool) {
        todo!("S3 fill: sound over core audio")
    }
    fn stop_looping(&mut self, _entity: i32) {
        todo!("S3 fill: sound over core audio")
    }
    fn update_entity_position(&mut self, _entity: i32, _origin: Vec3) {
        todo!("S3 fill: sound over core audio")
    }
    fn respatialize(&mut self, _entity: i32, _origin: Vec3, _axis: [Vec3; 3]) {
        todo!("S3 fill: sound over core audio")
    }
    fn start_background_track(&mut self, _intro: &[u8], _loop_track: &[u8]) {
        todo!("S3 fill: sound over core audio")
    }
    fn stop_background_track(&mut self) {
        todo!("S3 fill: sound over core audio")
    }
}

impl Cvars for ClientState {
    fn register(
        &mut self,
        _name: &[u8],
        _default: &[u8],
        _flags: contracts::CvarFlags,
    ) -> Result<contracts::CvarHandle, GameFault> {
        todo!("S3 fill: cvars over the core console")
    }
    fn read(
        &self,
        _handle: contracts::CvarHandle,
    ) -> Result<Option<contracts::CvarRead<'_>>, GameFault> {
        todo!("S3 fill: cvars over the core console")
    }
    fn set(&mut self, _name: &[u8], _value: Option<&[u8]>) -> Result<(), GameFault> {
        todo!("S3 fill: cvars over the core console")
    }
    fn integer(&self, _name: &[u8]) -> i32 {
        todo!("S3 fill: cvars over the core console")
    }
    fn string(&self, _name: &[u8]) -> Option<&[u8]> {
        todo!("S3 fill: cvars over the core console")
    }
    fn serverinfo(&self) -> Vec<u8> {
        todo!("S3 fill: cvars over the core console")
    }
}

impl Vfs for ClientState {
    fn read(&mut self, _path: &[u8]) -> Option<Vec<u8>> {
        todo!("S3 fill: packs over core vfs")
    }
    fn list(&mut self, _dir: &[u8], _extension: &[u8]) -> Vec<Vec<u8>> {
        todo!("S3 fill: packs over core vfs")
    }
}

impl Clock for ClientState {
    fn milliseconds(&mut self) -> i32 {
        todo!("S3 fill: clock from the app")
    }
    fn real_time(&mut self) -> contracts::RealTime {
        todo!("S3 fill: clock from the app")
    }
}
