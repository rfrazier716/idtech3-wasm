//! The client side: [`ClientGame`], [`ClientCtx`] with its phase
//! views ([`ShellCtx`], [`SessionCtx`]) and the client capability
//! contexts. S3 (#199, campaign #127): the typed host drives the
//! cgame+ui adapter through these entry points in the product;
//! capability bodies live in core over renderer/audio/console/
//! packs/input, and the adapter's trap dispatch reaches the
//! legacy set for the trap families no native capability names.
//!
//! Verdict V1 (Dec 29, 2026): two sides, one application-lifetime
//! `ClientGame`, no separate `UiGame` slot. The game is constructed
//! once, [`ClientGame::init`] runs before any session, and
//! [`ClientGame::shutdown`] after the final one. Shell-phase entry
//! points (menus, settings, server browsing, connection requests,
//! loading progress) take [`ShellCtx`], which has no snapshot
//! access; session-phase entry points take [`SessionCtx`], the only
//! view that lends [`Snapshots`]. Session begin/end preserve shell
//! state in the game while it discards prediction, snapshot history
//! and other session-only state. Key, pointer and console entry
//! points take the shared [`ClientCtx`]: neither `CG_KEY_EVENT` /
//! `UI_KEY_EVENT` nor the console exports read snapshots, and the
//! adapter routes them between its two modules by key catcher, as
//! stock does.
//!
//! Each method's doc ends with `Caller:`, the one-line justification
//! the campaign requires: the `cgameImport_t` / `uiImport_t` trap or
//! export the adapter maps onto it, and whether the native proof
//! game (push-cube, S4) needs it. A method with neither caller is
//! removed before merge. Fill count: 77 new game-facing methods
//! (11 entry points including `query`, 14 context accessors, 52
//! capability methods), plus 11 reused shared methods (cvars 6,
//! vfs 2, clock 2, log 1). No capability method was trimmed at
//! fill: each maps a named adapter trap onto the same service
//! body the capability implementation forwards to, and the
//! native surface is exercised by the engine contract test;
//! flagged for frontier review on #199.
//!
//! Deliberately not capabilities (adapter-only legacy set, see
//! [`ClientCtx::legacy`]): client collision traces (`CG_CM_*`),
//! server-browser LAN traps (`UI_LAN_*`), cinematics, the botlib PC
//! parser, clipboard and CD-key traps. The #127 capability list
//! names none of them and the proof calls none; a native game that
//! later wants client-side prediction traces or server browsing
//! proposes a contract addition on its own merits. Flagged for
//! frontier review on #199.

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::any::Any;

use abi::{EntityState, PlayerState, UserCmd};

use crate::{Clock, Cvars, GameFault, Log, Vec3, Vfs};

/// A client game: menus and the in-session view in one
/// application-lifetime object. The typed host drives it only
/// through these entry points, in the host's frame order.
///
/// A panic in an implementation aborts the engine instance; it is
/// not a fault (crate docs). Every entry point returns a
/// [`GameFault`] instead for anything it cannot finish. A `Drop`
/// fault in session ends the session and returns to the shell with
/// the game kept; a `Fatal` fault drops the game and the host
/// console fallback takes over (host behavior, not a game slot).
pub trait ClientGame {
    /// The application starts: build shell state, register shell
    /// assets and cvars. No session exists yet. Caller: `UI_INIT`
    /// with `inGameLoad` false (adapter, which also loads
    /// `vm/ui.qvm` through `vfs`); proof (its minimal shell).
    fn init(&mut self, ctx: &mut ShellCtx<'_>) -> Result<(), GameFault>;

    /// One shell frame: draw menus or, while `frame.loading` is
    /// set, loading progress between the host's loading steps.
    /// Returns whether the shell covers the screen, which the host
    /// needs to order the console and route keys. Caller:
    /// `UI_REFRESH`, `UI_DRAW_CONNECT_SCREEN` while loading, and
    /// `UI_IS_FULLSCREEN` folded into the return (adapter); proof.
    fn shell_frame(
        &mut self,
        ctx: &mut ShellCtx<'_>,
        frame: ShellFrame,
    ) -> Result<ShellOutcome, GameFault>;

    /// A session begins (connected, gamestate received): build
    /// session state; shell state is preserved. Caller: `CG_INIT`
    /// and `UI_INIT` with `inGameLoad` true (adapter, which loads
    /// `vm/cgame.qvm` through `vfs`); proof (shell-to-session).
    fn session_begin(
        &mut self,
        ctx: &mut SessionCtx<'_>,
        info: SessionBeginInfo,
    ) -> Result<(), GameFault>;

    /// One session frame: read snapshots, predict, submit the
    /// scene and HUD. Caller: `CG_DRAW_ACTIVE_FRAME` (adapter);
    /// proof.
    fn session_frame(
        &mut self,
        ctx: &mut SessionCtx<'_>,
        frame: SessionFrame,
    ) -> Result<(), GameFault>;

    /// The session ends: discard prediction, snapshot history and
    /// other session-only state; shell state is preserved for the
    /// next shell frame. Caller: `CG_SHUTDOWN` (adapter); proof
    /// (session-to-shell).
    fn session_end(
        &mut self,
        ctx: &mut ShellCtx<'_>,
        info: SessionEndInfo,
    ) -> Result<(), GameFault>;

    /// A key changed state. The host has already applied its own
    /// bindings and console catcher; this is the game's turn.
    /// Caller: `CG_KEY_EVENT` or `UI_KEY_EVENT` by catcher
    /// (adapter); proof (enter session / escape to shell).
    fn key_event(&mut self, ctx: &mut ClientCtx<'_>, event: KeyEvent) -> Result<(), GameFault>;

    /// Pointer motion while the game holds the pointer. Caller:
    /// `CG_MOUSE_EVENT` or `UI_MOUSE_EVENT` by catcher (adapter);
    /// proof.
    fn pointer_event(
        &mut self,
        ctx: &mut ClientCtx<'_>,
        event: PointerEvent,
    ) -> Result<(), GameFault>;

    /// A console command no host command claimed; argv is read
    /// through [`ClientCommands`]. Returns whether the game claimed
    /// it. Caller: `CG_CONSOLE_COMMAND` in session,
    /// `UI_CONSOLE_COMMAND` in shell (adapter).
    fn console_command(&mut self, ctx: &mut ClientCtx<'_>) -> Result<bool, GameFault>;

    /// The host asks the shell to show a menu (disconnect, escape,
    /// match end). Caller: `UI_SET_ACTIVE_MENU` (adapter); proof.
    fn shell_request(
        &mut self,
        ctx: &mut ShellCtx<'_>,
        request: ShellRequest,
    ) -> Result<(), GameFault>;

    /// The application ends, after the final session. Caller:
    /// `UI_SHUTDOWN` (adapter); proof.
    fn shutdown(&mut self, ctx: &mut ShellCtx<'_>) -> Result<(), GameFault>;

    /// A host query the session side answers with a client
    /// number or nothing. Added in the S3 fill: the host's
    /// messagemode/escape legs need these answers and no other
    /// entry point carries a return value for them. Caller:
    /// `CG_CROSSHAIR_PLAYER`, `CG_LAST_ATTACKER`,
    /// `CG_EVENT_HANDLING` (adapter). Flagged for frontier
    /// review on #199 as an eleventh entry point.
    fn query(
        &mut self,
        ctx: &mut ClientCtx<'_>,
        query: ClientQuery,
    ) -> Result<Option<i32>, GameFault>;
}

/// What [`ClientGame::query`] asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClientQuery {
    /// Client under the crosshair (`CG_CROSSHAIR_PLAYER`).
    CrosshairPlayer,
    /// Client that last hurt the player (`CG_LAST_ATTACKER`).
    LastAttacker,
    /// Cgame event handling, stock kind word
    /// (`CG_EVENT_HANDLING`).
    EventHandling { kind: i32 },
}

/// One shell frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShellFrame {
    /// Host time in milliseconds.
    pub time_ms: i32,
    /// Set while the host-stepped loading machine is between
    /// steps; `None` in the plain shell.
    pub loading: Option<LoadingProgress>,
}

/// Where the host's loading machine stands, for the connect /
/// loading screen the shell draws between steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoadingProgress {
    pub stage: LoadingStage,
}

/// The host-stepped loading stages. The host calls
/// [`ClientGame::shell_frame`] between steps so loading progress
/// draws without re-entering the game from a capability call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadingStage {
    /// Connecting / challenging the server.
    Connecting,
    /// Gamestate received, assets registering.
    Loading,
    /// Primed: first snapshot in, session about to begin.
    Primed,
}

/// What [`ClientGame::shell_frame`] reports back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShellOutcome {
    /// The shell covers the whole screen (`UI_IS_FULLSCREEN`).
    pub fullscreen: bool,
}

/// What [`ClientGame::session_begin`] is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionBeginInfo {
    /// First server message number of the session (`CG_INIT`).
    pub server_message_num: i32,
    /// Last server command already executed (`CG_INIT`).
    pub last_executed_server_command: i32,
    /// This client's seat number on the server (`CG_INIT`).
    pub client_num: i32,
    /// The session is a demo playback, not a live connection.
    pub demo_playing: bool,
}

/// One session frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionFrame {
    /// Server time to render at, in milliseconds.
    pub server_time_ms: i32,
    /// Which eye this submission is for.
    pub stereo: StereoEye,
    /// Rendering a demo playback.
    pub demo_playing: bool,
}

/// Stereo submission eye (stock `stereoFrame_t`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StereoEye {
    #[default]
    Center,
    Left,
    Right,
}

/// What [`ClientGame::session_end`] is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionEndInfo {
    pub reason: SessionEndReason,
}

/// Why a session ended; the shell decides what to show next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionEndReason {
    /// Disconnect, drop, or the player left.
    Disconnect,
    /// The server changed map; a new session follows.
    MapChange,
}

/// A key transition (stock key numbers, uninterpreted here).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyEvent {
    pub key: i32,
    pub down: bool,
    /// Host time of the transition, in milliseconds.
    pub time_ms: i32,
}

/// Pointer motion since the last event, in host pointer units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PointerEvent {
    pub dx: i32,
    pub dy: i32,
}

/// A host request to the shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellRequest {
    /// Show `menu` (`UI_SET_ACTIVE_MENU`).
    SetActiveMenu(Menu),
}

/// Which shell menu the host asks for (stock `uiMenuCommand_t`,
/// trimmed to the values the host itself requests; the adapter
/// maps to the stock numbers).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Menu {
    None,
    Main,
    InGame,
}

/// The context the shared entry points take, and the base both
/// phase views lend: the capabilities the host lends the game for
/// the duration of the call. Borrow one capability at a time; none
/// of them re-enters the game. No snapshot access here: that is
/// [`SessionCtx::snapshots`] only.
pub struct ClientCtx<'a> {
    caps: &'a mut dyn ClientCapabilities,
}

impl<'a> ClientCtx<'a> {
    /// Hosts build the context around their capability set.
    pub fn new(caps: &'a mut dyn ClientCapabilities) -> Self {
        ClientCtx { caps }
    }

    /// Register models, shaders, skins, fonts and sounds into
    /// handles. Caller: `CG_R_REGISTER*` / `UI_R_REGISTER*`,
    /// `CG_S_REGISTERSOUND` (adapter); proof.
    pub fn assets(&mut self) -> &mut dyn Assets {
        self.caps.assets()
    }

    /// 3D scene submission. Caller: `CG_R_*SCENE` / `UI_R_*SCENE`
    /// (adapter); proof.
    pub fn scene(&mut self) -> &mut dyn Scene {
        self.caps.scene()
    }

    /// 2D drawing over the scene. Caller: `CG_R_DRAWSTRETCHPIC`,
    /// `CG_R_SETCOLOR` and the `UI_` pair (adapter); proof (HUD).
    pub fn draw2d(&mut self) -> &mut dyn Draw2d {
        self.caps.draw2d()
    }

    /// Sound playback. Caller: `CG_S_*` / `UI_S_*` (adapter).
    pub fn sound(&mut self) -> &mut dyn Sound {
        self.caps.sound()
    }

    /// Key state, catcher and cursor mode. Caller: `CG_KEY_*` /
    /// `UI_KEY_*` (adapter); proof.
    pub fn input(&mut self) -> &mut dyn Input {
        self.caps.input()
    }

    /// Caller: cvar traps (adapter); proof. Shared with the server
    /// side: the capability is genuinely the same.
    pub fn cvars(&mut self) -> &mut dyn Cvars {
        self.caps.cvars()
    }

    /// Caller: argv, console and client command traps (adapter).
    pub fn commands(&mut self) -> &mut dyn ClientCommands {
        self.caps.commands()
    }

    /// Caller: file traps and the module image loads (adapter).
    /// Shared with the server side.
    pub fn vfs(&mut self) -> &mut dyn Vfs {
        self.caps.vfs()
    }

    /// Caller: `CG_MILLISECONDS`, `CG_REAL_TIME` and the `UI_`
    /// pair (adapter). Shared with the server side.
    pub fn clock(&mut self) -> &mut dyn Clock {
        self.caps.clock()
    }

    /// Caller: `CG_PRINT` / `UI_PRINT` (adapter); proof. Shared
    /// with the server side.
    pub fn log(&mut self) -> &mut dyn Log {
        self.caps.log()
    }

    /// The adapter-only legacy capability set, opaque here:
    /// immediate console execution (`EXEC_NOW` / `EXEC_INSERT`),
    /// nested screen refresh (`CG_UPDATESCREEN` /
    /// `UI_UPDATESCREEN`), client collision, LAN browsing,
    /// cinematics, the PC parser and the other traps no native
    /// capability names, which the cgame+ui adapter needs to keep
    /// QVM behavior exact. Its concrete type is a core-tier host
    /// type, which a game-tier crate cannot name (guardrails: game
    /// depends on contracts and sdk only), so it cannot downcast
    /// this; native games never call it. `None` from hosts without
    /// legacy support. Caller: adapter only. Mirrors
    /// `ServerCtx::legacy` (S2) deliberately: one opaque slot per
    /// side, same downcast discipline.
    pub fn legacy(&mut self) -> Option<&mut dyn Any> {
        self.caps.legacy()
    }
}

/// The shell-phase view: everything [`ClientCtx`] lends and
/// nothing session-shaped. There is no snapshot accessor to call,
/// which is the phase rule stated in types.
pub struct ShellCtx<'a> {
    inner: ClientCtx<'a>,
}

impl<'a> ShellCtx<'a> {
    /// Hosts build the view around their capability set.
    pub fn new(caps: &'a mut dyn ClientCapabilities) -> Self {
        ShellCtx {
            inner: ClientCtx::new(caps),
        }
    }

    /// The shared capabilities. Caller: every shell entry point.
    pub fn client(&mut self) -> &mut ClientCtx<'a> {
        &mut self.inner
    }
}

/// The session-phase view: the shared capabilities plus the
/// borrowed snapshot view, which belongs only to this phase.
pub struct SessionCtx<'a> {
    inner: ClientCtx<'a>,
}

impl<'a> SessionCtx<'a> {
    /// Hosts build the view around their capability set.
    pub fn new(caps: &'a mut dyn ClientCapabilities) -> Self {
        SessionCtx {
            inner: ClientCtx::new(caps),
        }
    }

    /// The shared capabilities. Caller: every session entry point.
    pub fn client(&mut self) -> &mut ClientCtx<'a> {
        &mut self.inner
    }

    /// Borrowed snapshot views and usercmd history for prediction.
    /// Caller: `CG_GETSNAPSHOT` family (adapter); proof.
    pub fn snapshots(&mut self) -> &mut dyn Snapshots {
        self.inner.caps.snapshots()
    }
}

/// The host side of [`ClientCtx`]: one value lends every
/// capability, so the host's state is borrowed once per call.
/// Implemented by the typed host in core and by test fakes; it
/// exists because contracts cannot name core types (tier rule),
/// not as an extension point.
pub trait ClientCapabilities {
    /// See [`SessionCtx::snapshots`]. Only the session view
    /// reaches it; the shell view has no path here.
    fn snapshots(&mut self) -> &mut dyn Snapshots;
    /// See [`ClientCtx::assets`].
    fn assets(&mut self) -> &mut dyn Assets;
    /// See [`ClientCtx::scene`].
    fn scene(&mut self) -> &mut dyn Scene;
    /// See [`ClientCtx::draw2d`].
    fn draw2d(&mut self) -> &mut dyn Draw2d;
    /// See [`ClientCtx::sound`].
    fn sound(&mut self) -> &mut dyn Sound;
    /// See [`ClientCtx::input`].
    fn input(&mut self) -> &mut dyn Input;
    /// See [`ClientCtx::cvars`].
    fn cvars(&mut self) -> &mut dyn Cvars;
    /// See [`ClientCtx::commands`].
    fn commands(&mut self) -> &mut dyn ClientCommands;
    /// See [`ClientCtx::vfs`].
    fn vfs(&mut self) -> &mut dyn Vfs;
    /// See [`ClientCtx::clock`].
    fn clock(&mut self) -> &mut dyn Clock;
    /// See [`ClientCtx::log`].
    fn log(&mut self) -> &mut dyn Log;
    /// See [`ClientCtx::legacy`]. Hosts without legacy support
    /// keep the default.
    fn legacy(&mut self) -> Option<&mut dyn Any> {
        None
    }
}

/// One snapshot as a borrowed view: the stock wire words,
/// uninterpreted, lent for the duration of the borrow. The host
/// owns the ring; nothing here is copied out.
#[derive(Clone, Copy, Debug)]
pub struct SnapshotView<'a> {
    /// Snapshot number in the host's ring.
    pub number: i32,
    /// Server time of the snapshot, in milliseconds.
    pub server_time_ms: i32,
    /// Stock `snapFlags` bits.
    pub snap_flags: i32,
    /// Round-trip ping the host measured for this snapshot.
    pub ping: i32,
    /// The local player's state words (stock `playerState_t`
    /// layout, borrowed from the host ring without a copy; the
    /// fill changed this from the scaffold's wrapper type so the
    /// view is genuinely zero-copy).
    pub player: &'a PlayerState,
    /// Entity state words (stock `entityState_t` layout), in
    /// snapshot order.
    pub entities: &'a [EntityState],
    /// Area visibility mask bytes (`areamask`).
    pub areamask: &'a [u8],
}

/// Where the snapshot ring currently stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SnapshotCursor {
    /// Latest snapshot number, negative before the first.
    pub number: i32,
    /// Its server time, in milliseconds.
    pub server_time_ms: i32,
}

/// Session state the host lends the game: borrowed snapshots,
/// server commands, configstrings and usercmd history. Session
/// phase only, through [`SessionCtx::snapshots`].
pub trait Snapshots {
    /// The latest snapshot, `None` before the first arrives.
    /// Caller: `CG_GETSNAPSHOT` on the current number (adapter);
    /// proof.
    fn current(&self) -> Option<SnapshotView<'_>>;

    /// Snapshot `number` if the ring still holds it. Caller:
    /// `CG_GETSNAPSHOT` (adapter: interpolation between snaps).
    fn get(&self, number: i32) -> Option<SnapshotView<'_>>;

    /// Caller: `CG_GETCURRENTSNAPSHOTNUMBER` (adapter).
    fn cursor(&self) -> SnapshotCursor;

    /// Reliable server command `number`, `None` if not (or no
    /// longer) held. Caller: `CG_GETSERVERCOMMAND` (adapter).
    fn server_command(&self, number: i32) -> Option<&[u8]>;

    /// Gamestate configstring `index`, empty when unset. Caller:
    /// `CG_GETGAMESTATE` and `UI_GETCONFIGSTRING` (adapter).
    fn configstring(&self, index: u32) -> &[u8];

    /// Number of the latest usercmd the host sent. Caller:
    /// `CG_GETCURRENTCMDNUMBER` (adapter: prediction replay).
    fn current_cmd_number(&self) -> i32;

    /// Usercmd `number` from the sent history, for prediction
    /// replay. Caller: `CG_GETUSERCMD` (adapter); proof.
    fn usercmd(&self, number: i32) -> Option<UserCmd>;
}

/// A registered model. Zero is the stock no-model handle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ModelHandle(pub i32);
/// A registered shader. Zero is the stock no-shader handle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ShaderHandle(pub i32);
/// A registered skin. Zero is the stock no-skin handle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SkinHandle(pub i32);
/// A registered sound. Zero is the stock no-sound handle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SoundHandle(pub i32);

/// Asset registration into handles, and the model queries scene
/// submission needs. Registration is idempotent by name, as stock.
pub trait Assets {
    /// Caller: `CG_R_REGISTERMODEL` / `UI_R_REGISTERMODEL`
    /// (adapter); proof.
    fn register_model(&mut self, name: &[u8]) -> ModelHandle;

    /// Caller: `CG_R_REGISTERSKIN` / `UI_R_REGISTERSKIN` (adapter).
    fn register_skin(&mut self, name: &[u8]) -> SkinHandle;

    /// `no_mip` folds `CG_R_REGISTERSHADERNOMIP` /
    /// `UI_R_REGISTERSHADERNOMIP` into the one registration.
    /// Caller: `CG_R_REGISTERSHADER` (adapter); proof.
    fn register_shader(&mut self, name: &[u8], no_mip: bool) -> ShaderHandle;

    /// Registers a font at `point_size`; glyph metrics are read
    /// back through the legacy set until a native caller needs
    /// them typed (flagged on #199). Caller: `CG_R_REGISTERFONT` /
    /// `UI_R_REGISTERFONT` (adapter).
    fn register_font(&mut self, name: &[u8], point_size: i32);

    /// Caller: `CG_S_REGISTERSOUND` / `UI_S_REGISTERSOUND`
    /// (adapter).
    fn register_sound(&mut self, name: &[u8]) -> SoundHandle;

    /// Model bounds (mins, maxs), `None` for no model. Caller:
    /// `CG_R_MODELBOUNDS` / `UI_R_MODELBOUNDS` (adapter).
    fn model_bounds(&mut self, model: ModelHandle) -> Option<(Vec3, Vec3)>;

    /// A model tag's orientation at an animation lerp: axis rows
    /// and origin. Caller: `CG_R_LERPTAG` (adapter).
    fn tag_transform(
        &mut self,
        model: ModelHandle,
        start_frame: i32,
        end_frame: i32,
        fraction: f32,
        tag: &[u8],
    ) -> Option<([Vec3; 3], Vec3)>;

    /// Swaps one shader for another from `time_offset` on.
    /// Caller: `CG_R_REMAP_SHADER` / `UI_R_REMAP_SHADER` (adapter).
    fn remap_shader(&mut self, old: &[u8], new: &[u8], time_offset: &[u8]);

    /// Loads the world map for rendering (the collision half is
    /// legacy-set business). Caller: `CG_R_LOADWORLDMAP`
    /// (adapter); proof.
    fn load_world(&mut self, name: &[u8]) -> Result<(), GameFault>;
}

/// One entity submitted to the scene (stock `refEntity_t` fields,
/// typed handles; raw flag words keep their stock bit meanings).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SceneEntity {
    /// Stock `reType`.
    pub kind: i32,
    /// Stock `renderfx` bits.
    pub render_fx: i32,
    pub model: ModelHandle,
    pub lighting_origin: Vec3,
    pub shadow_plane: f32,
    /// Orientation axis rows.
    pub axis: [Vec3; 3],
    pub non_normalized_axes: bool,
    pub origin: Vec3,
    pub frame: i32,
    pub old_origin: Vec3,
    pub old_frame: i32,
    pub back_lerp: f32,
    pub skin_num: i32,
    pub custom_skin: SkinHandle,
    pub custom_shader: ShaderHandle,
    pub shader_rgba: [u8; 4],
    pub shader_tex_coord: [f32; 2],
    pub shader_time: f32,
    pub radius: f32,
    pub rotation: f32,
}

/// The scene camera and frame parameters (stock `refdef_t`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SceneView {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub fov_x: f32,
    pub fov_y: f32,
    pub view_origin: Vec3,
    pub view_axis: [Vec3; 3],
    pub time_ms: i32,
    /// Stock `rdflags` bits.
    pub flags: i32,
    pub areamask: [u8; 32],
    /// Stock `refdef_t` text rows, zeroed when unused.
    pub text: [[u8; 32]; 8],
}

/// One scene polygon vertex (stock `polyVert_t`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneVertex {
    pub xyz: Vec3,
    pub st: [f32; 2],
    pub modulate: [u8; 4],
}

/// What a point-light query answers (stock `CG_R_LIGHTFORPOINT`
/// outs): ambient and directed color, and the light direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointLight {
    pub ambient: Vec3,
    pub directed: Vec3,
    pub direction: Vec3,
}

/// 3D scene submission, as it exists today: clear, add, render.
/// Submission order is observable and preserved.
pub trait Scene {
    /// Caller: `CG_R_CLEARSCENE` / `UI_R_CLEARSCENE` (adapter);
    /// proof.
    fn clear(&mut self);

    /// Caller: `CG_R_ADDREFENTITYTOSCENE` /
    /// `UI_R_ADDREFENTITYTOSCENE` (adapter); proof.
    fn add_entity(&mut self, entity: &SceneEntity);

    /// One polygon; the batch trap loops here in the adapter.
    /// Caller: `CG_R_ADDPOLYTOSCENE`, `CG_R_ADDPOLYSTOSCENE`,
    /// `UI_R_ADDPOLYTOSCENE` (adapter).
    fn add_poly(&mut self, shader: ShaderHandle, verts: &[SceneVertex]);

    /// `additive` folds `CG_R_ADDADDITIVELIGHTTOSCENE` into the
    /// one light submission. Caller: `CG_R_ADDLIGHTTOSCENE` /
    /// `UI_R_ADDLIGHTTOSCENE` (adapter).
    fn add_light(&mut self, origin: Vec3, radius: f32, color: Vec3, additive: bool);

    /// Renders the submitted scene from `view`. Caller:
    /// `CG_R_RENDERSCENE` / `UI_R_RENDERSCENE` (adapter); proof.
    fn render(&mut self, view: &SceneView);

    /// Caller: `CG_R_LIGHTFORPOINT` (adapter).
    fn light_for_point(&mut self, point: Vec3) -> PointLight;

    /// Potential visibility between two points. Caller:
    /// `CG_R_INPVS` (adapter).
    fn in_pvs(&mut self, a: Vec3, b: Vec3) -> bool;
}

/// Display facts the shell and HUD lay out against (stock
/// `glconfig_t`, trimmed to what layout reads).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DisplayConfig {
    pub width: i32,
    pub height: i32,
    pub window_aspect: f32,
    pub display_frequency: i32,
    pub fullscreen: bool,
    pub stereo_enabled: bool,
}

/// 2D drawing over the scene.
pub trait Draw2d {
    /// Sets the draw color; `None` resets to opaque white, as
    /// stock's null color does. Caller: `CG_R_SETCOLOR` /
    /// `UI_R_SETCOLOR` (adapter); proof.
    fn set_color(&mut self, color: Option<[f32; 4]>);

    /// Draws `shader` stretched over the rectangle with texture
    /// coordinates `st` (s1, t1, s2, t2), in the current color.
    /// Caller: `CG_R_DRAWSTRETCHPIC` / `UI_R_DRAWSTRETCHPIC`
    /// (adapter); proof.
    fn draw_pic(&mut self, x: f32, y: f32, w: f32, h: f32, st: [f32; 4], shader: ShaderHandle);

    /// Caller: `CG_GETGLCONFIG` / `UI_GETGLCONFIG` (adapter);
    /// proof (HUD layout).
    fn display(&self) -> DisplayConfig;
}

/// Sound playback. Entity numbers are the stock snapshot numbers
/// sounds attach to; channel is the stock channel word.
pub trait Sound {
    /// Plays at `origin`, or attached to `entity` when `origin`
    /// is `None`, as stock decides. Caller: `CG_S_STARTSOUND`
    /// (adapter).
    fn start_sound(&mut self, origin: Option<Vec3>, entity: i32, channel: i32, sound: SoundHandle);

    /// Caller: `CG_S_STARTLOCALSOUND` / `UI_S_STARTLOCALSOUND`
    /// (adapter).
    fn start_local_sound(&mut self, sound: SoundHandle, channel: i32);

    /// Caller: `CG_S_CLEARLOOPINGSOUNDS` (adapter).
    fn clear_looping(&mut self);

    /// `real` folds `CG_S_ADDREALLOOPINGSOUND` (velocity-carrying)
    /// into the one looping submission. Caller:
    /// `CG_S_ADDLOOPINGSOUND` (adapter).
    fn add_looping(
        &mut self,
        entity: i32,
        origin: Vec3,
        velocity: Vec3,
        sound: SoundHandle,
        real: bool,
    );

    /// Caller: `CG_S_STOPLOOPINGSOUND` (adapter).
    fn stop_looping(&mut self, entity: i32);

    /// Caller: `CG_S_UPDATEENTITYPOSITION` (adapter).
    fn update_entity_position(&mut self, entity: i32, origin: Vec3);

    /// Moves the listener. Caller: `CG_S_RESPATIALIZE` (adapter).
    fn respatialize(&mut self, entity: i32, origin: Vec3, axis: [Vec3; 3]);

    /// Caller: `CG_S_STARTBACKGROUNDTRACK` /
    /// `UI_S_STARTBACKGROUNDTRACK` (adapter).
    fn start_background_track(&mut self, intro: &[u8], loop_track: &[u8]);

    /// Caller: `CG_S_STOPBACKGROUNDTRACK` /
    /// `UI_S_STOPBACKGROUNDTRACK` (adapter).
    fn stop_background_track(&mut self);
}

/// Who holds key input (stock `KEYCATCH_*` bits, typed). The
/// console bit is host-owned; the game sets the rest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyCatcher(pub i32);

/// How the host pointer behaves for the game.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorMode {
    /// Pointer locked to the view (in-session aiming).
    #[default]
    Locked,
    /// Visible cursor (shell menus).
    Visible,
}

/// Key state, catcher, bindings and cursor mode.
pub trait Input {
    /// Caller: `CG_KEY_ISDOWN` / `UI_KEY_ISDOWN` (adapter); proof.
    fn is_down(&self, key: i32) -> bool;

    /// Caller: `CG_KEY_GETCATCHER` / `UI_KEY_GETCATCHER`
    /// (adapter).
    fn catcher(&self) -> KeyCatcher;

    /// Caller: `CG_KEY_SETCATCHER` / `UI_KEY_SETCATCHER`
    /// (adapter); proof (shell/session pointer ownership).
    fn set_catcher(&mut self, catcher: KeyCatcher);

    /// Requests pointer lock or a visible cursor; the host owns
    /// the platform call. Caller: the catcher transitions above,
    /// made explicit for native games; proof.
    fn set_cursor_mode(&mut self, mode: CursorMode);

    /// The command bound to `key`, empty when unbound. Caller:
    /// `UI_KEY_GETBINDINGBUF` (adapter: settings menus).
    fn binding(&self, key: i32) -> Vec<u8>;

    /// Caller: `UI_KEY_SETBINDING` (adapter: settings menus).
    fn set_binding(&mut self, key: i32, binding: &[u8]);

    /// Display name of `key`. Caller: `UI_KEY_KEYNUMTOSTRINGBUF`
    /// (adapter).
    fn key_name(&self, key: i32) -> Vec<u8>;

    /// The key bound to `binding`, if any. Caller: `CG_KEY_GETKEY`
    /// (adapter).
    fn key_for_binding(&self, binding: &[u8]) -> Option<i32>;

    /// Releases every held key. Caller: `UI_KEY_CLEARSTATES`
    /// (adapter).
    fn clear_states(&mut self);

    /// Weapon and sensitivity the host stamps into outgoing
    /// usercmds. Caller: `CG_SETUSERCMDVALUE` (adapter).
    fn set_usercmd_value(&mut self, weapon: i32, sensitivity: f32);
}

/// The command under consideration and the console command queue,
/// client side. Queued text runs after the calling entry point
/// returns; immediate execution is legacy-set business
/// (`EXEC_NOW`), never a native capability.
pub trait ClientCommands {
    /// Arguments of the command being handled
    /// ([`ClientGame::console_command`]). Caller: `CG_ARGC` /
    /// `UI_ARGC` (adapter).
    fn argc(&self) -> usize;

    /// Argument `n`, empty past the end. Caller: `CG_ARGV` /
    /// `UI_ARGV` (adapter).
    fn argv(&self, n: usize) -> &[u8];

    /// The arguments joined, as stock `CG_ARGS` builds them.
    /// Caller: `CG_ARGS` (adapter).
    fn args(&self) -> Vec<u8>;

    /// Appends console text to run after the calling entry point
    /// returns; it never runs inside the call. Caller:
    /// `CG_SENDCONSOLECOMMAND` with `EXEC_APPEND` and
    /// `UI_CMD_EXECUTETEXT` append (adapter); proof (connect /
    /// disconnect requests).
    fn queue(&mut self, text: &[u8]);

    /// Registers a console command the game answers in
    /// [`ClientGame::console_command`]. Caller: `CG_ADDCOMMAND`
    /// (adapter).
    fn add(&mut self, name: &[u8]);

    /// Caller: `CG_REMOVECOMMAND` (adapter).
    fn remove(&mut self, name: &[u8]);

    /// Sends a reliable command to the server. Caller:
    /// `CG_SENDCLIENTCOMMAND` (adapter); proof.
    fn send_to_server(&mut self, text: &[u8]);
}

/// A client game's constructor, as composition registers it.
/// Non-capturing: the host decides when the one application-
/// lifetime game is built.
pub type ClientConstructor = fn() -> Box<dyn ClientGame>;
