//! The client side: [`ClientGame`], [`ClientCtx`] with its phase
//! views ([`ShellCtx`], [`SessionCtx`]) and the client capability
//! contexts. Campaign #127 (S3 #199, fix loop after review 1): the
//! typed host drives the cgame+ui adapter through these entry
//! points, and the adapter decodes every cgame/ui service trap
//! that names a capability family into a call on that capability.
//! The capability bodies live once in core (`engine::client`) over
//! renderer/audio/console/packs/input; there is no second, trap-
//! shaped body. The adapter's legacy set keeps only what no
//! capability names: immediate console execution (`EXEC_NOW` /
//! `EXEC_INSERT`), nested screen refresh (`*_UPDATESCREEN`),
//! the guest's own map load and mark clipping (`CG_CM_LOADMAP`,
//! `CG_CM_MARKFRAGMENTS`; the other `CG_CM_*` traps decode onto
//! [`ClientCollision`], the adapter keeping the clip handles), LAN
//! browsing (`UI_LAN_*`), the
//! botlib PC parser, cinematics, file handles, and the module
//! plumbing (memory, math, entity tokens, clipboard, CD key,
//! `glconfig_t` / `uiClientState_t` images).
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
//! stock does. A renderer restart reaches the game as
//! [`ClientGame::renderer_restarted`]; the host never rebuilds the
//! game for it.
//!
//! Each method's doc ends with `Caller:`, the one-line justification
//! the campaign requires: the `cgameImport_t` / `uiImport_t` trap or
//! export the adapter decodes onto it (adapter), and whether the
//! native proof game (push-cube, S4) calls it (proof). A method with
//! neither caller is removed before merge; `tools/check-capability-
//! callers.py` enforces that rule over the adapter and proof
//! sources.
//!
//! The adapter, which reaches core state through
//! [`ClientCtx::legacy`], may call session capabilities from a
//! shell-phase module where stock does (`UI_GETCONFIGSTRING` reads
//! the gamestate): that is the legacy adapter's privilege, not a
//! phase rule a native game can break, since only [`SessionCtx`]
//! lends [`Snapshots`] to a game.

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::any::Any;

use abi::{EntityState, PlayerState, UserCmd};

use crate::{Clock, Cvars, GameFault, Log, TraceResult, Vec3, Vfs};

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
    /// `UI_REFRESH` (adapter; while loading the UI draws its
    /// connect screen from its own state, and the fullscreen
    /// answer is a host fact the legacy leg never asked the guest
    /// for); proof.
    fn shell_frame(
        &mut self,
        ctx: &mut ShellCtx<'_>,
        frame: ShellFrame,
    ) -> Result<ShellOutcome, GameFault>;

    /// A session begins (connected, gamestate received): build
    /// session state; shell state is preserved. Caller: `CG_INIT`
    /// (adapter, which loads `vm/cgame.qvm` through `vfs` and does
    /// not re-init the UI: shell state persists in the ui module);
    /// proof (shell-to-session).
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

    /// The host replaced the renderer (a map load's renderer
    /// reopen, `vid_restart`): every model, shader, skin and font
    /// handle the game holds is stale, and a loaded world must be
    /// loaded again. Register again what the game draws; shell and
    /// session state are otherwise untouched, and the phase does
    /// not change. The host calls this instead of rebuilding the
    /// application-lifetime game. Caller: the adapter maps it to
    /// stock `UI_SHUTDOWN` then `UI_INIT` on the ui module inside
    /// the one game (`CL_FlushMemory`'s UI half); proof (re-
    /// registers its shell shaders and session models).
    fn renderer_restarted(&mut self, ctx: &mut ShellCtx<'_>) -> Result<(), GameFault>;

    /// A host query the session side answers with a client
    /// number or nothing: the cgame exports the host's
    /// `messagemode3`/`messagemode4` and event legs read. Native
    /// games answer `None`. One-way door, recorded for Ryan on
    /// #127 (review 1 adjudication): this is QVM-shaped surface a
    /// native game must implement; a later contract may replace it
    /// with typed host-side state. Caller: `CG_CROSSHAIR_PLAYER`,
    /// `CG_LAST_ATTACKER`, `CG_EVENT_HANDLING` (adapter).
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
    /// `UI_UPDATESCREEN`), the guest's own map load, LAN browsing,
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

    /// Read-only geometry queries against the loaded map, for
    /// prediction. Caller: `CG_CM_*` (adapter).
    pub fn collision(&mut self) -> &mut dyn ClientCollision {
        self.inner.caps.collision()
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
    /// See [`SessionCtx::collision`].
    fn collision(&mut self) -> &mut dyn ClientCollision;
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
    /// layout, borrowed from the host ring without a copy).
    pub player: &'a PlayerState,
    /// Entity state words (stock `entityState_t` layout), in
    /// snapshot order, at most 256 (stock `MAX_ENTITIES_IN_SNAPSHOT`).
    pub entities: &'a [EntityState],
    /// Area visibility mask bytes (stock `areamask`, all
    /// `MAX_MAP_AREA_BYTES` of them; bytes past the server's count
    /// are zero).
    pub areamask: &'a [u8],
    /// The reliable server command sequence as of this snapshot
    /// (stock `serverCommandSequence`): commands up to it are
    /// readable through [`Snapshots::server_command`].
    pub server_command_sequence: i32,
}

/// Where the snapshot ring currently stands (stock
/// `CL_GetCurrentSnapshotNumber`: the newest snapshot's number and
/// time, zero before the first).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SnapshotCursor {
    /// Latest snapshot number.
    pub number: i32,
    /// Its server time, in milliseconds.
    pub server_time_ms: i32,
}

/// Session state the host lends the game: borrowed snapshots,
/// server commands, configstrings and usercmd history. Session
/// phase only, through [`SessionCtx::snapshots`].
///
/// Requests the stock client treats as errors (a snapshot or
/// usercmd from the future, a server command never received)
/// answer `None` and the host ends the session with the stock
/// `Drop` wording after the calling entry point returns, as the
/// stock client's `Com_Error` does.
pub trait Snapshots {
    /// The latest snapshot, `None` before the first arrives.
    /// Caller: proof (interpolation and prediction ground truth).
    fn current(&self) -> Option<SnapshotView<'_>>;

    /// Snapshot `number` if the ring still holds it valid.
    /// Caller: `CG_GETSNAPSHOT` (adapter).
    fn get(&mut self, number: i32) -> Option<SnapshotView<'_>>;

    /// Caller: `CG_GETCURRENTSNAPSHOTNUMBER` (adapter).
    fn cursor(&self) -> SnapshotCursor;

    /// Reliable server command `number`, `None` when it was
    /// swallowed by the host (configstring updates, disconnects,
    /// `bcs*` fragments) or is not held. Reading it marks it
    /// executed and makes its tokens the [`ClientCommands`] argv,
    /// as stock `CL_GetServerCommand` does. Caller:
    /// `CG_GETSERVERCOMMAND` (adapter).
    fn server_command(&mut self, number: i32) -> Option<Vec<u8>>;

    /// Gamestate configstring `index`, empty when unset. Caller:
    /// `CG_GETGAMESTATE` and `UI_GETCONFIGSTRING` (adapter); proof
    /// (serverinfo map name).
    fn configstring(&self, index: u32) -> &[u8];

    /// Number of the latest usercmd the host built. Caller:
    /// `CG_GETCURRENTCMDNUMBER` (adapter); proof (prediction).
    fn current_cmd_number(&self) -> i32;

    /// Usercmd `number` from the sent history, for prediction
    /// replay; `None` once overwritten. Caller: `CG_GETUSERCMD`
    /// (adapter); proof.
    fn usercmd(&mut self, number: i32) -> Option<UserCmd>;
}

/// Geometry queries over the session's map. The host answers about
/// the one shape it is told to and knows nothing of which entities
/// exist: the game reads them from [`Snapshots`], decides which are
/// solid and where they are now, asks about each, and keeps the
/// nearest hit (stock `CG_Trace` / `CG_PointContents`). Session
/// phase only. No query changes anything a game or server can
/// observe (`&mut` is for the host's scratch buffers).
///
/// For the same map, shape and placement the answer is the
/// server's [`crate::World`] answer bit for bit.
///
/// With no map loaded a trace hits nothing and contents are zero,
/// as on the server. An inline model the map does not have is the
/// stock `CM_*` [`GameFault::Drop`].
pub trait ClientCollision {
    /// Sweeps the box or capsule against `collider` alone.
    /// `entity` in the answer is [`crate::HitEntity::World`] for a
    /// hit on [`Collider::World`] and [`crate::HitEntity::None`]
    /// otherwise; a game that hits a placed collider records whose
    /// it was. Caller: `CG_CM_BOXTRACE`, `CG_CM_CAPSULETRACE` and
    /// the two `TRANSFORMED` traps (adapter).
    fn trace(&mut self, request: &ClipTrace, collider: &Collider)
    -> Result<TraceResult, GameFault>;

    /// `CONTENTS_*` of `collider` at `point`. A placed box
    /// answers `CONTENTS_BODY` inside, zero outside. Caller:
    /// `CG_CM_POINTCONTENTS`, `CG_CM_TRANSFORMEDPOINTCONTENTS`
    /// (adapter).
    fn point_contents(&mut self, point: Vec3, collider: &Collider) -> Result<i32, GameFault>;

    /// Inline models in the map, the static world (index 0)
    /// included; zero with no map. Caller: `CG_CM_NUMINLINEMODELS`,
    /// `CG_CM_INLINEMODEL` (adapter).
    fn inline_model_count(&mut self) -> u32;
}

/// What an entity state's `solid` word says other clients should
/// clip against. The host writes the word when the server links the
/// entity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EntitySolid {
    /// Nothing to clip against.
    NotSolid,
    /// The inline model named by the entity's `modelindex` word
    /// ([`Collider::InlineModel`]).
    InlineModel,
    /// A box around the entity's origin ([`Collider::Box`]). The
    /// word holds whole units, one half-width for x and y.
    Box { mins: Vec3, maxs: Vec3 },
}

impl EntitySolid {
    /// Decodes the stock word (`CG_ClipMoveToEntities`).
    pub fn from_word(word: i32) -> Self {
        match word {
            0 => Self::NotSolid,
            0x00ff_ffff => Self::InlineModel,
            _ => {
                let half = (word & 255) as f32;
                let down = ((word >> 8) & 255) as f32;
                let up = (((word >> 16) & 255) - 32) as f32;
                Self::Box {
                    mins: [-half, -half, -down],
                    maxs: [half, half, up],
                }
            }
        }
    }
}

/// A swept box or capsule. [`crate::TraceRequest`] without the pass
/// entity: there are no entities here to skip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClipTrace {
    pub start: Vec3,
    pub end: Vec3,
    pub mins: Vec3,
    pub maxs: Vec3,
    /// `CONTENTS_*` bits that stop the sweep. A placed box is
    /// `CONTENTS_BODY`, whatever the entity it stands for
    /// is made of on the server.
    pub content_mask: i32,
    /// Sweep a capsule instead of a box.
    pub capsule: bool,
}

/// The one shape a query is asked about, and where it stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Collider {
    /// The static map (inline model 0).
    World,
    /// The map's inline model `*index` (a door, a platform): the
    /// entity's `modelindex` word. `angles` are pitch, yaw, roll in
    /// degrees.
    InlineModel {
        index: u32,
        origin: Vec3,
        angles: Vec3,
    },
    /// An axis-aligned box around `origin`, as another player.
    /// Boxes do not turn.
    Box {
        mins: Vec3,
        maxs: Vec3,
        origin: Vec3,
    },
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

/// One glyph of a registered font (stock `glyphInfo_t`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Glyph {
    pub height: i32,
    pub top: i32,
    pub bottom: i32,
    pub pitch: i32,
    pub x_skip: i32,
    pub image_width: i32,
    pub image_height: i32,
    pub s: f32,
    pub t: f32,
    pub s2: f32,
    pub t2: f32,
    /// The glyph page shader.
    pub shader: ShaderHandle,
    /// The glyph page shader's name, NUL padded.
    pub shader_name: [u8; 32],
}

/// A registered font (stock `fontInfo_t`): 256 glyphs by byte
/// value, the scale to draw them at, and the font's name.
#[derive(Clone, Debug, PartialEq)]
pub struct Font {
    pub glyphs: Vec<Glyph>,
    pub glyph_scale: f32,
    /// NUL padded.
    pub name: [u8; 64],
}

/// Asset registration into handles, and the model queries scene
/// submission needs. Registration is idempotent by name, as stock.
/// A host with no renderer open answers zero handles and `None`.
pub trait Assets {
    /// Caller: `CG_R_REGISTERMODEL` / `UI_R_REGISTERMODEL`
    /// (adapter); proof.
    fn register_model(&mut self, name: &[u8]) -> ModelHandle;

    /// Caller: `CG_R_REGISTERSKIN` / `UI_R_REGISTERSKIN` (adapter).
    fn register_skin(&mut self, name: &[u8]) -> SkinHandle;

    /// `no_mip` folds `CG_R_REGISTERSHADERNOMIP` /
    /// `UI_R_REGISTERSHADERNOMIP` into the one registration. A
    /// shader script the renderer refuses is the stock `Drop`.
    /// Caller: `CG_R_REGISTERSHADER`, the two `NOMIP` traps
    /// (adapter); proof.
    fn register_shader(&mut self, name: &[u8], no_mip: bool) -> Result<ShaderHandle, GameFault>;

    /// Registers a font at `point_size`, `None` when the renderer
    /// has none by that name. Caller: `CG_R_REGISTERFONT` /
    /// `UI_R_REGISTERFONT` (adapter).
    fn register_font(&mut self, name: &[u8], point_size: i32) -> Option<Font>;

    /// Caller: `CG_S_REGISTERSOUND` / `UI_S_REGISTERSOUND`
    /// (adapter).
    fn register_sound(&mut self, name: &[u8]) -> SoundHandle;

    /// Model bounds (mins, maxs), `None` with no renderer. Caller:
    /// `CG_R_MODELBOUNDS` / `UI_R_MODELBOUNDS` (adapter).
    fn model_bounds(&mut self, model: ModelHandle) -> Option<(Vec3, Vec3)>;

    /// A model tag's orientation at an animation lerp: axis rows
    /// and origin. Caller: `CG_R_LERPTAG` / `UI_CM_LERPTAG`
    /// (adapter); proof (player model parts).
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
    fn remap_shader(&mut self, old: &[u8], new: &[u8], time_offset: &[u8])
    -> Result<(), GameFault>;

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

    /// Renders the submitted scene from `view`; a renderer failure
    /// is the stock `Drop`. Caller: `CG_R_RENDERSCENE` /
    /// `UI_R_RENDERSCENE` (adapter); proof.
    fn render(&mut self, view: &SceneView) -> Result<(), GameFault>;

    /// The light grid at `point`, `None` with no world loaded.
    /// Caller: `CG_R_LIGHTFORPOINT` (adapter).
    fn light_for_point(&mut self, point: Vec3) -> Option<PointLight>;

    /// Potential visibility between two points; visible when no
    /// map or no visibility data is loaded. Caller: `CG_R_INPVS`
    /// (adapter).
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

    /// Caller: proof (HUD and shell layout). The QVM modules read
    /// the whole stock `glconfig_t` image the adapter writes from
    /// core (`CG_GETGLCONFIG` / `UI_GETGLCONFIG`), which carries
    /// more than layout facts; that image is legacy-set business.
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

    /// Drops this frame's looping sounds; `kill_all` also stops
    /// the ones still playing out. Caller:
    /// `CG_S_CLEARLOOPINGSOUNDS` (adapter).
    fn clear_looping(&mut self, kill_all: bool);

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

    /// Caller: `CG_KEY_GETCATCHER` (adapter). (`UI_KEY_GETCATCHER`
    /// answers from the console's catcher copy, a second owner the
    /// adapter keeps reading until the host names one.)
    fn catcher(&self) -> KeyCatcher;

    /// Sets the catcher bits as given; a change releases every held
    /// key first, as stock `Key_SetCatcher` does. The console bit is
    /// the host's: a game that wants the console left as it is
    /// passes [`Input::catcher`]'s console bit through, as the stock
    /// modules' traps do (the adapter applies each module's stock
    /// mask). Caller: `CG_KEY_SETCATCHER` /
    /// `UI_KEY_SETCATCHER` (adapter); proof (shell/session pointer
    /// ownership).
    fn set_catcher(&mut self, catcher: KeyCatcher);

    /// Requests pointer lock or a visible cursor; the host owns
    /// the platform call. No stock trap carries it (the QVM's
    /// catcher bits imply it). Caller: proof.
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
    /// ([`ClientGame::console_command`], or the server command
    /// [`Snapshots::server_command`] last returned). Caller:
    /// `CG_ARGC` / `UI_ARGC` (adapter).
    fn argc(&self) -> usize;

    /// Argument `n`, empty past the end. Caller: `CG_ARGV` /
    /// `UI_ARGV` (adapter).
    fn argv(&self, n: usize) -> &[u8];

    /// The arguments after the command name, joined with spaces.
    /// Caller: `CG_ARGS` (adapter).
    fn args(&self) -> Vec<u8>;

    /// Appends console text to run after the calling entry point
    /// returns; it never runs inside the call. Caller:
    /// `CG_SENDCONSOLECOMMAND` and `UI_CMD_EXECUTETEXT` with
    /// `EXEC_APPEND` (adapter); proof (connect / disconnect
    /// requests).
    fn queue(&mut self, text: &[u8]);

    /// Registers a console command the game answers in
    /// [`ClientGame::console_command`]. Caller: `CG_ADDCOMMAND`
    /// (adapter).
    fn add(&mut self, name: &[u8]);

    /// Caller: `CG_REMOVECOMMAND` (adapter).
    fn remove(&mut self, name: &[u8]);

    /// Sends a reliable command to the server. Caller:
    /// `CG_SENDCLIENTCOMMAND` (adapter).
    fn send_to_server(&mut self, text: &[u8]);
}

/// A client game's constructor, as composition registers it.
/// Non-capturing: the host decides when the one application-
/// lifetime game is built.
pub type ClientConstructor = fn() -> Box<dyn ClientGame>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solid_word_decodes_as_stock_cgame_does() {
        assert_eq!(EntitySolid::from_word(0), EntitySolid::NotSolid);
        assert_eq!(EntitySolid::from_word(0xff_ffff), EntitySolid::InlineModel);
        // The player hull, -15 -15 -24 to 15 15 32.
        assert_eq!(
            EntitySolid::from_word((64 << 16) | (24 << 8) | 15),
            EntitySolid::Box {
                mins: [-15.0, -15.0, -24.0],
                maxs: [15.0, 15.0, 32.0],
            }
        );
    }
}
