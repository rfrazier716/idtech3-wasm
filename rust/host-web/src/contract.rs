//! Host contract scaffold (Emscripten removal E0).
//!
//! The permanent surface between the engine and whoever embeds it:
//! a browser page today, a native shell later. This is contract,
//! not seam: it survives the binder, Emscripten, and SDL leaving.
//!
//! Shape rules (see `docs/architecture.md`, Raw host):
//!
//! - The engine is stepped. The host delivers one [`FrameInput`]
//!   per step and receives [`HostRequest`] values back. Nothing
//!   re-enters the engine from an async callback; fetch, storage,
//!   microphone, and DataChannel arrivals queue host-side and land
//!   in the next frame's input.
//! - Capabilities are explicit. A host that cannot do something
//!   says so in [`Capabilities`]; the engine never probes for a
//!   machine it does not own.
//! - No SDL, DOM, or OS types cross this boundary. Keyboard events
//!   carry engine key numbers (`keycodes.h`), controllers arrive
//!   as state snapshots in the standard layout, and storage is
//!   named byte blobs, not a filesystem.
//!
//! Types here are `alloc`-only so the crate can go `no_std` when
//! it becomes the `wasm32-unknown-unknown` product crate in E1.
//!
//! E4.1 completes the surface the E4 ledger found missing: GL
//! context lifecycle, audio output and capture, storage
//! persistence semantics, fetch progress, request outcome
//! events, timing and random rules, datagram endpoint state,
//! fatal fault presentation, window title, cursor, and text
//! input (IME) activation. GL calls themselves are imports in
//! the `gl` module of `rust/host-imports-target.txt`, not values
//! here; this module carries context creation, capabilities,
//! loss, and restore around them.
//!
//! Frame boundary, one rule: the host drains queued arrivals
//! into one [`FrameInput`], steps the engine once, and the
//! engine ends the step with [`HostRequest::Present`] when it
//! drew. Present, input drain, and step order are therefore a
//! single sequence the host schedules (requestAnimationFrame on
//! web), never three independent clocks. Swap is the host
//! presenting after the step returns; there is no swap call
//! inside the step.
//!
//! Timing: `now_ms` is monotonic milliseconds from an arbitrary
//! host epoch (page load on web), wrapping at `u32::MAX`.
//! Elapsed time is always `now.wrapping_sub(then)`. The clock
//! does not freeze while the tab is hidden; the first frame
//! after a hidden stretch reports its length in
//! [`FrameInput::hidden_ms`] so the engine, not the host,
//! decides how much of the gap simulation time absorbs. The
//! harness virtual clock replaces `now_ms` wholesale and
//! reports `hidden_ms` as zero.
//!
//! Random: the engine asks with [`HostRequest::Random`] and
//! bytes arrive as a step input, never a synchronous call into
//! the host mid-step. A product host fills from the platform
//! entropy source; a harness host fills from its seeded
//! generator, which is the whole determinism rule.

use alloc::string::String;
use alloc::vec::Vec;

/// Canvas size in device pixels, with the display scale that
/// produced it. The engine renders at device pixels; UI layout
/// that cares about CSS pixels derives them from the scale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CanvasSize {
    pub width: u32,
    pub height: u32,
    /// Device pixels per CSS pixel, times 1000. 1000 is 1.0.
    pub scale_milli: u32,
}

/// What this host can do. Every field is a promise the host keeps
/// or an honest absence; the engine degrades by capability, never
/// by guessing the platform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
    pub pointer_lock: bool,
    pub fullscreen: bool,
    pub gamepad: bool,
    pub rumble: bool,
    /// The host can create a WebGL2-class context on the canvas.
    pub gl_context: bool,
    /// The host can open a PCM output stream (AudioWorklet).
    pub audio_output: bool,
    pub audio_capture: bool,
    pub clipboard_read: bool,
    pub clipboard_write: bool,
    pub drag_drop_files: bool,
    /// Persistent storage survives reload (IndexedDB/OPFS on web).
    pub persistent_storage: bool,
    /// The host can show an IME / virtual keyboard for text
    /// fields (console, chat) and report composition.
    pub text_input: bool,
    pub window_title: bool,
    pub cursor_shape: bool,
}

/// One keyboard transition. `key` is an engine key number
/// (`engine/code/client/keycodes.h`); layout-dependent text
/// arrives separately as [`HostEvent::Text`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyEvent {
    pub key: u16,
    pub down: bool,
    pub repeat: bool,
    pub time_ms: u32,
}

/// Whether the host recognizes a controller's layout. The web
/// Gamepad API reports `mapping == "standard"` for recognized
/// pads and an empty mapping for the rest; there is no
/// SDL-style community mapping database behind it. A
/// non-standard snapshot still reports its raw counts so menus
/// can say a controller is attached but unrecognized, instead
/// of claiming none is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControllerMapping {
    Standard,
    NonStandard,
}

/// Controller state in the standard layout (W3C Gamepad
/// `mapping == "standard"`): buttons 0-3 face, 4-5 bumpers,
/// 6-7 analog triggers, 8 back, 9 start, 10-11 stick clicks,
/// 12-15 D-pad, 16 guide. Axes 0-1 left stick, 2-3 right stick,
/// -32768..32767 with +Y down. A native SDL adapter fills the
/// same snapshot; the engine never sees SDL or DOM types.
/// Buttons and axes carry standard-layout meaning only when
/// `mapping` is [`ControllerMapping::Standard`]; a non-standard
/// pad reports counts and zeroed state until a mapping exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ControllerSnapshot {
    pub id: u32,
    pub connected: bool,
    pub mapping: ControllerMapping,
    /// Raw button and axis counts the host reports, standard or
    /// not. For a standard pad these are at least 17 and 4.
    pub button_count: u8,
    pub axis_count: u8,
    /// Bit i is standard button i, digital state.
    pub buttons: u32,
    pub axes: [i16; 4],
    /// Analog trigger travel, 0..65535.
    pub triggers: [u16; 2],
}

/// Standard-layout button index to engine key number
/// (`K_PAD0_*`, `keycodes.h`: `K_PAD0_A` is 340).
pub const STANDARD_BUTTON_KEYS: [u16; 17] = [
    340, // 0 bottom face: K_PAD0_A
    341, // 1 right face: K_PAD0_B
    342, // 2 left face: K_PAD0_X
    343, // 3 top face: K_PAD0_Y
    349, // 4 left bumper: K_PAD0_LEFTSHOULDER
    350, // 5 right bumper: K_PAD0_RIGHTSHOULDER
    363, // 6 left trigger: K_PAD0_LEFTTRIGGER
    364, // 7 right trigger: K_PAD0_RIGHTTRIGGER
    344, // 8 back: K_PAD0_BACK
    346, // 9 start: K_PAD0_START
    347, // 10 left stick click: K_PAD0_LEFTSTICK_CLICK
    348, // 11 right stick click: K_PAD0_RIGHTSTICK_CLICK
    351, // 12 D-pad up: K_PAD0_DPAD_UP
    352, // 13 D-pad down: K_PAD0_DPAD_DOWN
    353, // 14 D-pad left: K_PAD0_DPAD_LEFT
    354, // 15 D-pad right: K_PAD0_DPAD_RIGHT
    345, // 16 guide: K_PAD0_GUIDE
];

/// Key transitions between two controller snapshots, in standard
/// button order. Disconnecting releases every held button so a
/// yanked controller cannot leave a key stuck down.
pub fn controller_key_events(
    prev: &ControllerSnapshot,
    next: &ControllerSnapshot,
    time_ms: u32,
) -> Vec<KeyEvent> {
    // A disconnected snapshot carries no button state: on the prev
    // side it means nothing was held, on the next side it means
    // everything held is released, whatever `buttons` says.
    let prev_buttons = if prev.connected { prev.buttons } else { 0 };
    let next_buttons = if next.connected { next.buttons } else { 0 };
    let mut events = Vec::new();
    for (button, &key) in STANDARD_BUTTON_KEYS.iter().enumerate() {
        let was_down = prev_buttons & (1 << button) != 0;
        let is_down = next_buttons & (1 << button) != 0;
        if was_down != is_down {
            events.push(KeyEvent {
                key,
                down: is_down,
                repeat: false,
                time_ms,
            });
        }
    }
    events
}

/// How hard the host should try to get a discrete GPU. A hint
/// the host may ignore; the granted context reports what it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlPowerPreference {
    Default,
    LowPower,
    HighPerformance,
}

/// Context creation attributes, the WebGL2 attribute set the
/// renderer actually chooses. `preserve_drawing_buffer` is a
/// screenshot decision with a performance cost, so it is named
/// here rather than defaulted by the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlContextAttributes {
    pub alpha: bool,
    pub depth_bits: u8,
    pub stencil_bits: u8,
    pub antialias: bool,
    pub preserve_drawing_buffer: bool,
    pub power_preference: GlPowerPreference,
}

/// What the granted context can do, reported once at creation
/// and again after a restore. Extension availability is
/// explicit flags for the extensions the renderer checks, plus
/// the full name list for the console; the engine never probes
/// by trying a call and reading an error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlCapabilities {
    pub version_major: u8,
    pub version_minor: u8,
    pub max_texture_size: u32,
    pub max_texture_units: u32,
    pub anisotropic_filtering: bool,
    pub float_color_buffer: bool,
    pub depth_texture: bool,
    /// Every extension name the host reports, for `gfxinfo`.
    pub extensions: Vec<String>,
}

/// PCM output stream shape the engine asks for. The host may
/// grant a different rate; the granted shape comes back in
/// [`HostEvent::AudioOutputOpened`] and the engine resamples
/// to it, as it does for SDL today.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioOutputConfig {
    pub sample_rate: u32,
    pub channels: u8,
}

/// Why a permission-gated request ended the way it did.
/// Fullscreen, pointer lock, microphone, and clipboard read
/// can all be denied or revoked by the user; engine state
/// reconciles from these outcomes, never from assuming the
/// request succeeded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestOutcome {
    Granted,
    Denied,
    /// The user took it away (Esc from pointer lock or
    /// fullscreen, device unplugged, permission revoked).
    RevokedByUser,
    /// The host cannot do this at all; see [`Capabilities`].
    Unsupported,
}

/// A fatal fault the embedder presents. `Com_Error` fatal
/// paths and `Sys_Error` become this value: longjmp and
/// `EXIT_RUNTIME` both leave with Emscripten, so the fault is
/// data the page renders, and the engine does not step again.
/// A clean `quit` is [`HostRequest::Exit`], not a fault.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault {
    pub code: FaultCode,
    /// Console-ready text. Shown, never parsed.
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaultCode {
    EngineError,
    OutOfMemory,
    HostUnavailable,
    BadContent,
}

/// Pointer shapes the engine can ask for. SDL provided these;
/// the shell maps them to CSS cursors or native equivalents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorShape {
    Default,
    Pointer,
    Text,
    Crosshair,
    /// Hidden, for mouse-look without pointer lock.
    None,
}

/// Where a text field is, in canvas device pixels, so the host
/// can place an IME candidate window or virtual keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextInputRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Datagram endpoint connection state, embedder-facing. The
/// bytes themselves flow through the runtime transport
/// contract; signaling and peer discovery stay outside the
/// engine, but the shell API names identity and state so menus
/// can show who is connecting, open, or gone. `endpoint` is
/// the opaque transport endpoint id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndpointState {
    Connecting,
    Open,
    Closed,
    Failed,
}

/// Largest dropped file the host delivers as bytes. A dropped
/// pk3 is the real use case and runs to tens of megabytes; the
/// host rejects larger drops whole with
/// [`HostEvent::DropRejected`] rather than truncating, and the
/// engine checks again before mounting anything.
pub const MAX_DROP_BYTES: u64 = 64 * 1024 * 1024;

pub fn drop_accepted(size_bytes: u64) -> bool {
    size_bytes <= MAX_DROP_BYTES
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropRejectReason {
    TooLarge,
    /// A directory drop; the engine takes files, not trees.
    Directory,
    Unreadable,
}

/// Why a clipboard read produced no text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipboardError {
    Denied,
    Unsupported,
    Empty,
}

/// Everything the host tells the engine that is not a datagram.
/// Datagrams keep the 7.2 transport contract in
/// `runtime::transport`; this enum is the rest of the machine.
#[derive(Clone, Debug, PartialEq)]
pub enum HostEvent {
    Resize(CanvasSize),
    Focus {
        focused: bool,
    },
    Visibility {
        visible: bool,
    },
    Key(KeyEvent),
    /// Layout-dependent text input, for console and chat editing.
    Text {
        text: String,
        time_ms: u32,
    },
    MouseMotion {
        dx: i32,
        dy: i32,
        time_ms: u32,
    },
    /// Where an unlocked pointer is, in canvas pixels. It follows
    /// the `MouseMotion` of the same move: relative motion alone
    /// lets a menu cursor drift from a pointer it cannot see.
    PointerAt {
        x: i32,
        y: i32,
        time_ms: u32,
    },
    MouseButton {
        button: u8,
        down: bool,
        time_ms: u32,
    },
    Wheel {
        dx: i32,
        dy: i32,
        time_ms: u32,
    },
    ControllerConnected {
        id: u32,
    },
    ControllerDisconnected {
        id: u32,
    },
    /// A file the user dropped on the canvas, bytes included. The
    /// engine decides what it is; the host does not parse it.
    DropFile {
        name: String,
        bytes: Vec<u8>,
    },
    /// Clipboard text delivered after a paste gesture. Reading the
    /// clipboard is never synchronous.
    Paste {
        text: String,
    },
    /// Answer to [`HostRequest::ReadClipboard`], by request id.
    ClipboardRead {
        id: u64,
        result: Result<String, ClipboardError>,
    },
    /// A drop the host refused whole; see [`MAX_DROP_BYTES`].
    DropRejected {
        name: String,
        size_bytes: u64,
        reason: DropRejectReason,
    },
    /// IME composition in progress, for console and chat
    /// editing. Committed text still arrives as
    /// [`HostEvent::Text`]; an empty composition clears it.
    TextComposition {
        text: String,
        /// Cursor position inside the composition, in chars.
        cursor: u32,
    },
    /// Pointer lock state after a request or a user exit.
    PointerLockChanged {
        locked: bool,
        outcome: RequestOutcome,
    },
    /// Fullscreen state after a request or a user exit.
    FullscreenChanged {
        fullscreen: bool,
        outcome: RequestOutcome,
    },
    /// The GL context exists with these capabilities. Creation
    /// is a request; this event is the grant, and it is also
    /// the restore signal after [`HostEvent::GlContextLost`],
    /// with fresh capabilities the renderer must re-read.
    GlContextCreated {
        capabilities: GlCapabilities,
        canvas: CanvasSize,
    },
    /// The GL context is gone (GPU reset, tab pressure). GL
    /// imports must not be called until the next
    /// [`HostEvent::GlContextCreated`]; the engine keeps
    /// stepping input and simulation if it can.
    GlContextLost,
    /// The output stream opened with this granted shape and
    /// this much latency. Latency is reported, not hidden the
    /// way the SDL queue hid it, so the sound subsystem can
    /// state its budget.
    AudioOutputOpened {
        config: AudioOutputConfig,
        latency_ms: u32,
    },
    /// The output stream starved. `frames_missing` is how much
    /// silence the host played; repeated underruns are a
    /// console-visible fact, not a mystery crackle.
    AudioOutputUnderrun {
        frames_missing: u32,
    },
    AudioOutputClosed {
        outcome: RequestOutcome,
    },
    /// Microphone capture is live with this shape. Also the
    /// device-change signal: a new device re-emits this with
    /// its shape, and capture continues.
    AudioCaptureStarted {
        sample_rate: u32,
        channels: u8,
    },
    /// One arrival of captured PCM, interleaved i16, queued by
    /// the host and delivered as a step input. VoIP consumes
    /// these; nothing calls into the engine from the audio
    /// callback.
    AudioCaptureFrames {
        samples: Vec<i16>,
        sample_rate: u32,
        channels: u8,
        time_ms: u32,
    },
    AudioCaptureEnded {
        outcome: RequestOutcome,
    },
    /// Persistent-storage grant resolved or changed, with the
    /// quota picture at that moment. Surfaced in console
    /// rather than discovered by losing a config.
    StoragePersistence {
        persistent: bool,
        usage_bytes: u64,
        quota_bytes: Option<u64>,
    },
    /// Datagram endpoint identity and state changed. Display
    /// is the embedder's spelling; the engine does not parse
    /// it into an address.
    EndpointStateChanged {
        endpoint: u64,
        display: String,
        state: EndpointState,
    },
}

/// Storage is named byte blobs, not a filesystem: pk3 packs,
/// config, saves, demos, screenshots. The host owns where bytes
/// live (OPFS on web per the 2026-12-26 verdict, a native
/// directory later); the engine owns what they mean. The
/// interface is permanent surface, not seam debt.
///
/// Two classes with different rules, stated per request so
/// policy is never inferred from the path. Pack bytes are
/// large, immutable, checksum-keyed, and refetchable; eviction
/// is acceptable. User state is small, mutable, and
/// irreplaceable; it gets explicit flush points. Which backend
/// serves both classes on web (Ryan, 2026-12-26, revisitable
/// behind this interface); a native host refactors behind
/// the same requests and the engine does not change. Demos
/// are the exception: recording streams into a browser
/// download on completion and is not retained in storage;
/// playback reads a user-supplied file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageClass {
    PackCache,
    UserState,
}

/// How durable a write must be before its completion lands.
/// `Flush` is the config-on-shutdown and save-game rule: the
/// completion means the bytes survive a tab close, not merely
/// that the host accepted them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageDurability {
    BestEffort,
    Flush,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageKind {
    /// Fetch from the embedder's asset source, cache if allowed.
    /// Progress arrives as [`StorageProgress`]; cancellation is
    /// [`HostRequest::CancelStorage`].
    Fetch,
    Read,
    /// Replace the blob whole. Atomic per path: a tab close
    /// mid-write leaves the old bytes or the new bytes, never a
    /// torn config. The host picks the mechanism per backend
    /// (IndexedDB transaction, OPFS write-temp-rename).
    Write,
    /// Append to the blob, creating it if absent. The demo and
    /// log streaming shape, so recording length is not a
    /// whole-file buffering decision. Appends are not atomic;
    /// durability still applies at completion.
    Append,
    /// Make earlier writes to this path durable now, without
    /// new bytes. The explicit flush point for streamed files.
    Flush,
    Delete,
    /// Names under a path prefix, sorted bytewise, exact case.
    /// Menus and map lists depend on the order MEMFS gave them;
    /// the contract states it instead of inheriting it.
    List,
    /// Usage and quota for the request's class.
    Quota,
    /// Close the runtime handle a [`StorageValue::Pack`] gave
    /// out, keeping the pack in storage: a later `Fetch` of the
    /// same checksum opens it again without a download.
    /// `Delete` is the request that removes the file. The pack
    /// is named as the `Fetch` named it: `path` and
    /// `expected_checksum` of the request that answered `Pack`.
    ReleasePack,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StorageRequest {
    pub id: u64,
    pub kind: StorageKind,
    pub class: StorageClass,
    pub durability: StorageDurability,
    pub path: String,
    /// Payload for `Write` and `Append`; empty otherwise.
    pub bytes: Vec<u8>,
    /// The pack checksum the caller expects, so a
    /// `PackCache` blob is keyed `packs/<checksum>/<base>` and
    /// a cached copy of another build is never served for it.
    /// Absent for user state and for packs whose checksum is
    /// not known before the fetch.
    pub expected_checksum: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StorageValue {
    Bytes(Vec<u8>),
    Names(Vec<String>),
    /// A write, append, or flush landed. `persisted` says
    /// whether the host believes it survives reload; a
    /// best-effort write into evictable storage says so.
    Written {
        persisted: bool,
    },
    Quota {
        usage_bytes: u64,
        quota_bytes: Option<u64>,
        persistent: bool,
    },
    Done,
    /// A pack is at rest in storage and open for range reads
    /// through the synchronous `storage.read_range` import.
    /// `handle` is the runtime number that import takes, and
    /// is valid until [`StorageKind::ReleasePack`]. The
    /// archive bytes never cross the request boundary.
    /// `persisted` says whether the host believes the file
    /// survives reload.
    Pack {
        handle: u32,
        size_bytes: u64,
        persisted: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StorageError {
    NotFound,
    Denied,
    Unavailable,
    /// The write did not fit. Sizes are reported so the
    /// console can say how much room was needed and had.
    QuotaExceeded {
        needed_bytes: u64,
        available_bytes: Option<u64>,
    },
    /// Fetch failed at the network layer (offline, DNS, TLS).
    Network,
    /// Fetch reached a server and was refused with this status.
    HttpStatus(u16),
    /// Cancelled by [`HostRequest::CancelStorage`].
    Cancelled,
    /// The blob is larger than the host will deliver whole.
    TooLarge,
    /// Host-side failure text, for the console. Never parsed.
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StorageCompletion {
    pub id: u64,
    pub result: Result<StorageValue, StorageError>,
}

/// Fetch progress for an in-flight [`StorageKind::Fetch`], by
/// request id. The missing-pak connect screen reads these;
/// `total_bytes` is absent when the server does not declare a
/// length. Progress is state, not an event stream: the queue
/// keeps only the latest report per id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StorageProgress {
    pub id: u64,
    pub received_bytes: u64,
    pub total_bytes: Option<u64>,
}

/// Bytes answering a [`HostRequest::Random`], by request id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RandomCompletion {
    pub id: u64,
    pub bytes: Vec<u8>,
}

/// One step's worth of host input. Events are in arrival order;
/// controller snapshots are the latest state per controller;
/// storage and random completions answer earlier request ids;
/// storage progress is the latest report per fetch id.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrameInput {
    /// Monotonic milliseconds, arbitrary epoch, wrapping. See
    /// the module timing rule.
    pub now_ms: u32,
    /// Milliseconds the host was hidden or suspended since the
    /// last frame, zero in the common case. Reported once, on
    /// the first frame back; the engine decides how much of
    /// the gap simulation absorbs.
    pub hidden_ms: u32,
    /// Whether gamepad presence has been revealed. Browsers
    /// hide controllers until the user presses a button, so
    /// `false` with no snapshots means unknown, not absent;
    /// menus must not claim no controller is attached. A
    /// native host with real enumeration reports `true`.
    pub gamepads_revealed: bool,
    pub events: Vec<HostEvent>,
    pub controllers: Vec<ControllerSnapshot>,
    pub storage: Vec<StorageCompletion>,
    pub storage_progress: Vec<StorageProgress>,
    pub random: Vec<RandomCompletion>,
}

/// What the engine asks the host to do. Requests are values the
/// host executes after the step returns; none of them call back
/// into the engine synchronously.
#[derive(Clone, Debug, PartialEq)]
pub enum HostRequest {
    Log {
        text: String,
    },
    Storage(StorageRequest),
    SetPointerLock {
        locked: bool,
    },
    SetFullscreen {
        fullscreen: bool,
    },
    Rumble {
        controller: u32,
        strong: u16,
        weak: u16,
        duration_ms: u32,
    },
    WriteClipboard {
        text: String,
    },
    /// Ask for clipboard text. The answer is
    /// [`HostEvent::ClipboardRead`] with this id; permission
    /// denial is a value, not a hang.
    ReadClipboard {
        id: u64,
    },
    /// Cancel an in-flight storage request, fetch above all.
    /// Its completion still lands, as
    /// [`StorageError::Cancelled`].
    CancelStorage {
        id: u64,
    },
    /// Ask for entropy. Bytes arrive as a [`RandomCompletion`]
    /// step input; see the module random rule.
    Random {
        id: u64,
        len: u32,
    },
    /// Create the GL context with these attributes. The grant
    /// is [`HostEvent::GlContextCreated`]; until it lands, GL
    /// imports must not be called.
    CreateGlContext {
        attributes: GlContextAttributes,
    },
    /// Open the PCM output stream. The granted shape is
    /// [`HostEvent::AudioOutputOpened`].
    OpenAudioOutput {
        config: AudioOutputConfig,
    },
    /// Mixed PCM, interleaved i16 at the granted shape, to be
    /// written into the output ring at `ring_frame`. The engine
    /// repaints ahead of the play position each step, so it
    /// replaces what was there; it is not a queue. A play
    /// position that reaches unwritten ring is reported as
    /// [`HostEvent::AudioOutputUnderrun`].
    SubmitAudio {
        ring_frame: u32,
        samples: Vec<i16>,
    },
    CloseAudioOutput,
    /// Start or stop microphone capture. Starting is
    /// permission-gated; the outcome is
    /// [`HostEvent::AudioCaptureStarted`] or
    /// [`HostEvent::AudioCaptureEnded`] with the reason.
    SetAudioCapture {
        enabled: bool,
    },
    SetWindowTitle {
        title: String,
    },
    SetCursor {
        cursor: CursorShape,
    },
    /// Activate or deactivate text input (IME, virtual
    /// keyboard) for a console or chat field at this rect.
    SetTextInput {
        enabled: bool,
        rect: Option<TextInputRect>,
    },
    /// Close a datagram endpoint. State change comes back as
    /// [`HostEvent::EndpointStateChanged`]; datagram bytes
    /// themselves use the transport contract, not requests.
    CloseEndpoint {
        endpoint: u64,
    },
    /// Mumble positional values for the embedder offer, off
    /// unless a listener registered. Suppression of VoIP
    /// capture while active rides the same fact.
    MumbleValues {
        version: u32,
        avatar_position: [f32; 3],
        avatar_front: [f32; 3],
        avatar_top: [f32; 3],
        camera_position: [f32; 3],
        camera_front: [f32; 3],
        camera_top: [f32; 3],
        suppress_voip_capture: bool,
    },
    /// Gamma final-pass values from the renderer brightness
    /// state. The host applies pow(color, exponent) times
    /// intensity over the scene texture and skips at neutral.
    Gamma {
        exponent: f32,
        intensity: f32,
        enabled: bool,
    },
    /// The step drew; present it. Ends the frame boundary the
    /// module doc states. A step that did not draw omits it
    /// and the host keeps the previous frame up.
    Present,
    /// Fatal fault for the embedder to present. The host does
    /// not step again.
    Fatal(Fault),
    /// The engine is done (`quit`). The host tears down; it does
    /// not step again.
    Exit,
}

/// The host side of the contract. A browser shell, a native SDL
/// shell, and the fake host in tests all implement this.
pub trait Host {
    fn capabilities(&self) -> Capabilities;
    fn request(&mut self, request: HostRequest);
}

/// Bounded host-side queue between async arrivals and the next
/// step. Overflow drops the oldest events and counts them; a
/// stalled frame must not burst stale input later. Key releases
/// are never dropped silently: if a release is evicted, the queue
/// synthesizes it at the head of the next drain.
pub struct EventQueue {
    capacity: usize,
    events: Vec<HostEvent>,
    controllers: Vec<ControllerSnapshot>,
    storage: Vec<StorageCompletion>,
    storage_progress: Vec<StorageProgress>,
    random: Vec<RandomCompletion>,
    hidden_ms: u32,
    gamepads_revealed: bool,
    /// Key releases evicted by overflow, synthesized at the head of
    /// the next drain. Deduplicated per key, in eviction order, so
    /// a dropped release can never leave a key stuck down.
    synthesized_releases: Vec<KeyEvent>,
    dropped: u64,
}

impl EventQueue {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            events: Vec::new(),
            controllers: Vec::new(),
            storage: Vec::new(),
            storage_progress: Vec::new(),
            random: Vec::new(),
            hidden_ms: 0,
            gamepads_revealed: false,
            synthesized_releases: Vec::new(),
            dropped: 0,
        }
    }

    pub fn push_event(&mut self, event: HostEvent) {
        if self.capacity == 0 {
            self.drop_event(event);
            return;
        }
        while self.events.len() >= self.capacity {
            let evicted = self.events.remove(0);
            self.drop_event(evicted);
        }
        self.events.push(event);
    }

    /// Count one overflow drop, preserving key releases for
    /// synthesis at the next drain.
    fn drop_event(&mut self, event: HostEvent) {
        self.dropped += 1;
        if let HostEvent::Key(release) = event
            && !release.down
        {
            self.synthesized_releases
                .retain(|held| held.key != release.key);
            self.synthesized_releases.push(release);
        }
    }

    /// Latest snapshot per controller wins; snapshots never queue.
    /// Order is by first-seen controller id.
    pub fn set_controller(&mut self, snapshot: ControllerSnapshot) {
        match self
            .controllers
            .iter_mut()
            .find(|held| held.id == snapshot.id)
        {
            Some(held) => *held = snapshot,
            None => self.controllers.push(snapshot),
        }
    }

    /// Completions answer earlier requests, so they queue in
    /// arrival order without a bound: dropping one would hang the
    /// engine waiting for an answer that already arrived.
    pub fn push_storage(&mut self, completion: StorageCompletion) {
        self.storage.push(completion);
    }

    /// Fetch progress is state: the latest report per request
    /// id replaces the earlier one, in first-seen id order, so
    /// a fast fetch cannot flood the frame with stale counts.
    pub fn push_storage_progress(&mut self, progress: StorageProgress) {
        match self
            .storage_progress
            .iter_mut()
            .find(|held| held.id == progress.id)
        {
            Some(held) => *held = progress,
            None => self.storage_progress.push(progress),
        }
    }

    /// Random completions answer earlier requests, unbounded
    /// like storage completions.
    pub fn push_random(&mut self, completion: RandomCompletion) {
        self.random.push(completion);
    }

    /// Record hidden or suspended time. Accumulates until the
    /// next drain reports it once; saturates rather than
    /// wrapping, since the engine clamps the gap anyway.
    pub fn note_hidden_ms(&mut self, hidden_ms: u32) {
        self.hidden_ms = self.hidden_ms.saturating_add(hidden_ms);
    }

    /// Gamepad presence is state, reported every frame once
    /// known. It never un-reveals within a session.
    pub fn set_gamepads_revealed(&mut self, revealed: bool) {
        self.gamepads_revealed |= revealed;
    }

    /// Take everything queued as one frame's input. Synthesized
    /// key releases lead the event list, ahead of surviving
    /// events. Controller snapshots are state, not events: they
    /// persist across drains until replaced, except a disconnected
    /// snapshot, which is reported once and then removed.
    pub fn drain_frame(&mut self, now_ms: u32) -> FrameInput {
        let mut events: Vec<HostEvent> = self
            .synthesized_releases
            .drain(..)
            .map(HostEvent::Key)
            .collect();
        events.append(&mut self.events);
        let controllers = self.controllers.clone();
        self.controllers.retain(|snapshot| snapshot.connected);
        FrameInput {
            now_ms,
            hidden_ms: core::mem::take(&mut self.hidden_ms),
            gamepads_revealed: self.gamepads_revealed,
            events,
            controllers,
            storage: core::mem::take(&mut self.storage),
            storage_progress: core::mem::take(&mut self.storage_progress),
            random: core::mem::take(&mut self.random),
        }
    }

    /// Events dropped to overflow since creation.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn pad(buttons: u32) -> ControllerSnapshot {
        ControllerSnapshot {
            id: 0,
            connected: true,
            mapping: ControllerMapping::Standard,
            button_count: 17,
            axis_count: 4,
            buttons,
            axes: [0; 4],
            triggers: [0; 2],
        }
    }

    #[test]
    fn controller_diff_reports_press_and_release_in_button_order() {
        let events = controller_key_events(&pad(0), &pad(0b101), 100);
        assert_eq!(
            events,
            vec![
                KeyEvent {
                    key: 340,
                    down: true,
                    repeat: false,
                    time_ms: 100
                },
                KeyEvent {
                    key: 342,
                    down: true,
                    repeat: false,
                    time_ms: 100
                },
            ]
        );
        let events = controller_key_events(&pad(0b101), &pad(0b100), 116);
        assert_eq!(
            events,
            vec![KeyEvent {
                key: 340,
                down: false,
                repeat: false,
                time_ms: 116
            }]
        );
    }

    #[test]
    fn standard_button_keys_fit_client_max_keys() {
        // Drift guard: every key this contract emits must be
        // inside the client input bound, or the Rust input path
        // drops it (the pad triggers at 363/364 were dead under
        // the old bound). The bound is mirrored here because
        // `MAX_KEYS` in `rust/client/src/input.rs` is not
        // re-exported through `runtime`, and this crate must not
        // gain a direct client dependency; both values derive
        // from `engine/code/client/keycodes.h` (`K_CONSOLE` 371,
        // `MAX_KEYS` 372). Change all three together.
        const CLIENT_MAX_KEYS: u16 = 372;
        for key in STANDARD_BUTTON_KEYS {
            assert!(
                key < CLIENT_MAX_KEYS,
                "standard button key {key} outside client MAX_KEYS {CLIENT_MAX_KEYS}"
            );
        }
    }

    #[test]
    fn controller_disconnect_releases_held_buttons() {
        let mut gone = pad(0);
        gone.connected = false;
        let events = controller_key_events(&pad(1 << 9), &gone, 200);
        assert_eq!(
            events,
            vec![KeyEvent {
                key: 346,
                down: false,
                repeat: false,
                time_ms: 200
            }]
        );
    }

    #[test]
    fn queue_drains_in_arrival_order_and_empties() {
        let mut queue = EventQueue::new(8);
        queue.push_event(HostEvent::Focus { focused: true });
        queue.push_event(HostEvent::Text {
            text: String::from("hi"),
            time_ms: 10,
        });
        let frame = queue.drain_frame(16);
        assert_eq!(frame.now_ms, 16);
        assert_eq!(frame.events.len(), 2);
        assert!(matches!(
            frame.events[0],
            HostEvent::Focus { focused: true }
        ));
        assert!(queue.drain_frame(32).events.is_empty());
    }

    #[test]
    fn queue_overflow_drops_oldest_and_counts() {
        let mut queue = EventQueue::new(2);
        for i in 0..4 {
            queue.push_event(HostEvent::Wheel {
                dx: 0,
                dy: i,
                time_ms: i as u32,
            });
        }
        let frame = queue.drain_frame(100);
        assert_eq!(frame.events.len(), 2);
        assert_eq!(queue.dropped(), 2);
        assert!(matches!(frame.events[0], HostEvent::Wheel { dy: 2, .. }));
    }

    #[test]
    fn queue_overflow_never_loses_a_key_release() {
        let mut queue = EventQueue::new(2);
        queue.push_event(HostEvent::Key(KeyEvent {
            key: 340,
            down: false,
            repeat: false,
            time_ms: 1,
        }));
        queue.push_event(HostEvent::Wheel {
            dx: 0,
            dy: 1,
            time_ms: 2,
        });
        queue.push_event(HostEvent::Wheel {
            dx: 0,
            dy: 1,
            time_ms: 3,
        });
        let frame = queue.drain_frame(100);
        assert!(
            frame.events.iter().any(|e| matches!(
                e,
                HostEvent::Key(KeyEvent {
                    key: 340,
                    down: false,
                    ..
                })
            )),
            "evicted key release must be synthesized at drain: {:?}",
            frame.events
        );
    }

    #[test]
    fn controller_snapshots_replace_not_queue() {
        let mut queue = EventQueue::new(8);
        queue.set_controller(pad(1));
        queue.set_controller(pad(2));
        let frame = queue.drain_frame(16);
        assert_eq!(frame.controllers.len(), 1);
        assert_eq!(frame.controllers[0].buttons, 2);
    }

    #[test]
    fn controller_snapshots_persist_and_disconnect_reports_once() {
        let mut queue = EventQueue::new(8);
        queue.set_controller(pad(1));
        assert_eq!(queue.drain_frame(16).controllers.len(), 1);
        // State, not an event: still reported next frame.
        assert_eq!(queue.drain_frame(32).controllers.len(), 1);
        let mut gone = pad(0);
        gone.connected = false;
        queue.set_controller(gone);
        let frame = queue.drain_frame(48);
        assert_eq!(frame.controllers.len(), 1);
        assert!(!frame.controllers[0].connected);
        // The disconnect was reported once; the slot is gone.
        assert!(queue.drain_frame(64).controllers.is_empty());
    }

    #[test]
    fn zero_capacity_drops_everything_but_synthesizes_releases() {
        let mut queue = EventQueue::new(0);
        queue.push_event(HostEvent::Wheel {
            dx: 0,
            dy: 1,
            time_ms: 1,
        });
        queue.push_event(HostEvent::Key(KeyEvent {
            key: 340,
            down: false,
            repeat: false,
            time_ms: 2,
        }));
        let frame = queue.drain_frame(100);
        assert_eq!(queue.dropped(), 2);
        assert_eq!(
            frame.events,
            vec![HostEvent::Key(KeyEvent {
                key: 340,
                down: false,
                repeat: false,
                time_ms: 2,
            })]
        );
    }

    #[test]
    fn evicted_releases_synthesize_first_deduplicated_per_key() {
        let release = |key: u16, time_ms: u32| {
            HostEvent::Key(KeyEvent {
                key,
                down: false,
                repeat: false,
                time_ms,
            })
        };
        let mut queue = EventQueue::new(1);
        queue.push_event(release(340, 1));
        queue.push_event(release(341, 2));
        queue.push_event(release(340, 3));
        queue.push_event(HostEvent::Wheel {
            dx: 0,
            dy: 1,
            time_ms: 4,
        });
        let frame = queue.drain_frame(100);
        // Latest eviction order wins per key; releases lead the
        // surviving wheel event.
        assert_eq!(
            frame.events,
            vec![
                release(341, 2),
                release(340, 3),
                HostEvent::Wheel {
                    dx: 0,
                    dy: 1,
                    time_ms: 4
                },
            ]
        );
    }

    /// Fake host: records requests, answers storage from a table.
    /// This is the shape E1's JS shell and the harness fake share.
    struct FakeHost {
        requests: Vec<HostRequest>,
    }

    impl Host for FakeHost {
        fn capabilities(&self) -> Capabilities {
            Capabilities {
                pointer_lock: true,
                fullscreen: true,
                gamepad: true,
                rumble: false,
                gl_context: true,
                audio_output: true,
                audio_capture: false,
                clipboard_read: false,
                clipboard_write: true,
                drag_drop_files: true,
                persistent_storage: false,
                text_input: false,
                window_title: true,
                cursor_shape: true,
            }
        }

        fn request(&mut self, request: HostRequest) {
            self.requests.push(request);
        }
    }

    #[test]
    fn fake_host_records_requests_in_order() {
        let mut host = FakeHost {
            requests: Vec::new(),
        };
        assert!(host.capabilities().gamepad);
        assert!(!host.capabilities().rumble);
        host.request(HostRequest::SetPointerLock { locked: true });
        host.request(HostRequest::Storage(StorageRequest {
            id: 7,
            kind: StorageKind::Fetch,
            class: StorageClass::PackCache,
            durability: StorageDurability::BestEffort,
            path: String::from("baseoa/pak0.pk3"),
            bytes: Vec::new(),
            expected_checksum: None,
        }));
        host.request(HostRequest::Exit);
        assert_eq!(host.requests.len(), 3);
        assert!(matches!(host.requests[2], HostRequest::Exit));
    }

    #[test]
    fn fake_host_records_e41_requests_in_order() {
        let mut host = FakeHost {
            requests: Vec::new(),
        };
        assert!(host.capabilities().gl_context);
        assert!(host.capabilities().audio_output);
        assert!(!host.capabilities().text_input);
        host.request(HostRequest::CreateGlContext {
            attributes: GlContextAttributes {
                alpha: false,
                depth_bits: 24,
                stencil_bits: 8,
                antialias: false,
                preserve_drawing_buffer: true,
                power_preference: GlPowerPreference::HighPerformance,
            },
        });
        host.request(HostRequest::OpenAudioOutput {
            config: AudioOutputConfig {
                sample_rate: 48000,
                channels: 2,
            },
        });
        host.request(HostRequest::SubmitAudio {
            ring_frame: 1024,
            samples: vec![0, 1, -1, 0],
        });
        host.request(HostRequest::SetAudioCapture { enabled: true });
        host.request(HostRequest::ReadClipboard { id: 3 });
        host.request(HostRequest::CancelStorage { id: 7 });
        host.request(HostRequest::Random { id: 9, len: 32 });
        host.request(HostRequest::SetWindowTitle {
            title: String::from("idtech3"),
        });
        host.request(HostRequest::SetCursor {
            cursor: CursorShape::None,
        });
        host.request(HostRequest::SetTextInput {
            enabled: true,
            rect: Some(TextInputRect {
                x: 8,
                y: 16,
                width: 320,
                height: 24,
            }),
        });
        host.request(HostRequest::CloseEndpoint { endpoint: 5 });
        host.request(HostRequest::Present);
        assert_eq!(host.requests.len(), 12);
        assert!(matches!(
            host.requests[0],
            HostRequest::CreateGlContext { .. }
        ));
        assert!(matches!(host.requests[11], HostRequest::Present));
        host.request(HostRequest::Fatal(Fault {
            code: FaultCode::BadContent,
            message: String::from("pak0.pk3 checksum mismatch"),
        }));
        assert!(matches!(
            host.requests[12],
            HostRequest::Fatal(Fault {
                code: FaultCode::BadContent,
                ..
            })
        ));
    }

    #[test]
    fn e41_events_drain_in_arrival_order() {
        let mut queue = EventQueue::new(16);
        queue.push_event(HostEvent::GlContextCreated {
            capabilities: GlCapabilities {
                version_major: 3,
                version_minor: 0,
                max_texture_size: 8192,
                max_texture_units: 16,
                anisotropic_filtering: true,
                float_color_buffer: false,
                depth_texture: true,
                extensions: vec![String::from("EXT_texture_filter_anisotropic")],
            },
            canvas: CanvasSize {
                width: 1280,
                height: 720,
                scale_milli: 2000,
            },
        });
        queue.push_event(HostEvent::PointerLockChanged {
            locked: false,
            outcome: RequestOutcome::Denied,
        });
        queue.push_event(HostEvent::FullscreenChanged {
            fullscreen: false,
            outcome: RequestOutcome::RevokedByUser,
        });
        queue.push_event(HostEvent::AudioOutputOpened {
            config: AudioOutputConfig {
                sample_rate: 48000,
                channels: 2,
            },
            latency_ms: 12,
        });
        queue.push_event(HostEvent::AudioOutputUnderrun {
            frames_missing: 256,
        });
        queue.push_event(HostEvent::AudioCaptureStarted {
            sample_rate: 48000,
            channels: 1,
        });
        queue.push_event(HostEvent::AudioCaptureFrames {
            samples: vec![10, -10, 20],
            sample_rate: 48000,
            channels: 1,
            time_ms: 100,
        });
        queue.push_event(HostEvent::AudioCaptureEnded {
            outcome: RequestOutcome::RevokedByUser,
        });
        queue.push_event(HostEvent::ClipboardRead {
            id: 3,
            result: Err(ClipboardError::Denied),
        });
        queue.push_event(HostEvent::TextComposition {
            text: String::from("ka"),
            cursor: 2,
        });
        queue.push_event(HostEvent::StoragePersistence {
            persistent: false,
            usage_bytes: 1024,
            quota_bytes: None,
        });
        queue.push_event(HostEvent::EndpointStateChanged {
            endpoint: 5,
            display: String::from("browser-peer"),
            state: EndpointState::Open,
        });
        queue.push_event(HostEvent::GlContextLost);
        let frame = queue.drain_frame(116);
        assert_eq!(frame.events.len(), 13);
        assert!(matches!(
            frame.events[0],
            HostEvent::GlContextCreated { .. }
        ));
        assert!(matches!(
            frame.events[1],
            HostEvent::PointerLockChanged {
                locked: false,
                outcome: RequestOutcome::Denied
            }
        ));
        assert!(matches!(
            frame.events[6],
            HostEvent::AudioCaptureFrames { .. }
        ));
        assert!(matches!(frame.events[12], HostEvent::GlContextLost));
        assert!(queue.drain_frame(132).events.is_empty());
    }

    #[test]
    fn storage_progress_coalesces_latest_per_id() {
        let mut queue = EventQueue::new(8);
        queue.push_storage_progress(StorageProgress {
            id: 7,
            received_bytes: 100,
            total_bytes: Some(1000),
        });
        queue.push_storage_progress(StorageProgress {
            id: 8,
            received_bytes: 5,
            total_bytes: None,
        });
        queue.push_storage_progress(StorageProgress {
            id: 7,
            received_bytes: 900,
            total_bytes: Some(1000),
        });
        let frame = queue.drain_frame(16);
        assert_eq!(
            frame.storage_progress,
            vec![
                StorageProgress {
                    id: 7,
                    received_bytes: 900,
                    total_bytes: Some(1000),
                },
                StorageProgress {
                    id: 8,
                    received_bytes: 5,
                    total_bytes: None,
                },
            ]
        );
        assert!(queue.drain_frame(32).storage_progress.is_empty());
    }

    #[test]
    fn random_completions_and_storage_outcomes_drain() {
        let mut queue = EventQueue::new(8);
        queue.push_random(RandomCompletion {
            id: 9,
            bytes: vec![1, 2, 3],
        });
        queue.push_storage(StorageCompletion {
            id: 7,
            result: Err(StorageError::Cancelled),
        });
        queue.push_storage(StorageCompletion {
            id: 10,
            result: Ok(StorageValue::Written { persisted: false }),
        });
        queue.push_storage(StorageCompletion {
            id: 11,
            result: Err(StorageError::QuotaExceeded {
                needed_bytes: 4096,
                available_bytes: Some(512),
            }),
        });
        let frame = queue.drain_frame(16);
        assert_eq!(frame.random.len(), 1);
        assert_eq!(frame.random[0].bytes, vec![1, 2, 3]);
        assert_eq!(frame.storage.len(), 3);
        assert!(matches!(
            frame.storage[0].result,
            Err(StorageError::Cancelled)
        ));
        assert!(queue.drain_frame(32).random.is_empty());
    }

    #[test]
    fn hidden_time_reports_once_and_gamepads_stay_revealed() {
        let mut queue = EventQueue::new(8);
        let frame = queue.drain_frame(16);
        assert_eq!(frame.hidden_ms, 0);
        assert!(!frame.gamepads_revealed);
        queue.note_hidden_ms(5000);
        queue.note_hidden_ms(250);
        queue.set_gamepads_revealed(true);
        queue.set_gamepads_revealed(false);
        let frame = queue.drain_frame(5266);
        assert_eq!(frame.hidden_ms, 5250);
        assert!(frame.gamepads_revealed);
        let frame = queue.drain_frame(5282);
        assert_eq!(frame.hidden_ms, 0);
        assert!(frame.gamepads_revealed);
    }

    #[test]
    fn nonstandard_controller_reports_counts_without_state() {
        let mut queue = EventQueue::new(8);
        let mut odd = pad(0);
        odd.mapping = ControllerMapping::NonStandard;
        odd.button_count = 12;
        odd.axis_count = 6;
        queue.set_controller(odd);
        let frame = queue.drain_frame(16);
        assert_eq!(frame.controllers.len(), 1);
        assert_eq!(frame.controllers[0].mapping, ControllerMapping::NonStandard);
        assert_eq!(frame.controllers[0].button_count, 12);
        assert_eq!(frame.controllers[0].axis_count, 6);
        assert_eq!(frame.controllers[0].buttons, 0);
    }

    #[test]
    fn drop_limit_accepts_pk3_scale_and_rejects_beyond() {
        assert!(drop_accepted(0));
        assert!(drop_accepted(40 * 1024 * 1024));
        assert!(drop_accepted(MAX_DROP_BYTES));
        assert!(!drop_accepted(MAX_DROP_BYTES + 1));
    }
}
