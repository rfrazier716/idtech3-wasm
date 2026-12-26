//! Engine step values replacing `Com_Init` / `Com_Frame` /
//! `Com_Shutdown` and the `Com_Error` longjmp (Emscripten
//! removal E4.3, beside the product).
//!
//! C shape today (`engine/code/qcommon/common.c`): `sys_main.c`
//! drives `Com_Frame` from `emscripten_set_main_loop`; the frame
//! paces itself with a sleep loop, drains the system event queue
//! twice (before the server, again before the client so loopback
//! packets have no frame of latency), executes the command
//! buffer between drains, steps server then client, and unwinds
//! `ERR_DROP` through `setjmp(abortframe)`. `Com_Error` runs
//! its recovery inline (server shutdown, client disconnect,
//! memory flush, pure-list clear) and then longjmps; fatal
//! errors shut everything down and call `Sys_Error`.
//!
//! Rust shape: one explicit step. The host delivers a
//! [`StepInput`]; the engine answers a [`StepOutcome`] naming,
//! in order, every leg the wiring slice must settle. Nothing
//! sleeps, nothing longjmps, and no callback re-enters the
//! engine: a fault is a value with its recovery legs attached,
//! and the step that raised it simply returns. Pacing is a
//! number the host may wait, not a loop the engine spins in.
//!
//! Zone and hunk become allocation policy over the host heap
//! ([`ArenaPolicy`]): Rust `alloc` owns the bytes, so what
//! survives of `Z_Malloc` / `Hunk_Alloc` is the accounting and
//! lifetime discipline (tags, budgets, marks, temp banks) that
//! callers can observe through failure and `meminfo`, not a
//! second free-list under the first.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use crate::output::Fault;

/// Queued system events (`MAX_QUEUED_EVENTS`, common.c:2051).
pub const MAX_QUEUED_EVENTS: usize = 256;
/// Pushed-back events (`MAX_PUSHED_EVENTS`, common.c:2007):
/// `Com_Milliseconds` drains real events and pushes them back
/// so the clock can be read without consuming input.
pub const MAX_PUSHED_EVENTS: usize = 1024;

/// One system event (`sysEvent_t`). Packet events never enter
/// this queue in C; loopback packets are drained separately in
/// `Com_EventLoop`, and datagrams keep the transport contract.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineEvent {
    Key {
        key: i32,
        down: bool,
        time_ms: i32,
    },
    Char {
        ch: i32,
        time_ms: i32,
    },
    Mouse {
        dx: i32,
        dy: i32,
        time_ms: i32,
    },
    JoystickAxis {
        axis: i32,
        value: i32,
        time_ms: i32,
    },
    /// A line typed at the system console (`SE_CONSOLE`); the
    /// event loop appends it plus a newline to the command
    /// buffer.
    Console {
        text: Vec<u8>,
        time_ms: i32,
    },
}

impl EngineEvent {
    pub fn time_ms(&self) -> i32 {
        match self {
            EngineEvent::Key { time_ms, .. }
            | EngineEvent::Char { time_ms, .. }
            | EngineEvent::Mouse { time_ms, .. }
            | EngineEvent::JoystickAxis { time_ms, .. }
            | EngineEvent::Console { time_ms, .. } => *time_ms,
        }
    }
}

/// The system event queue plus the pushed-back queue, with C
/// overflow and mouse-coalescing rules preserved because both
/// are observable: a burst of mouse motion arrives as one
/// summed event, and overflow drops the oldest event, never
/// the newest.
#[derive(Default)]
pub struct EventQueue {
    queued: Vec<EngineEvent>,
    pushed: Vec<EngineEvent>,
    dropped: u64,
    pushed_dropped: u64,
}

impl EventQueue {
    pub fn new() -> Self {
        Self::default()
    }

    /// `Com_QueueEvent`: mouse motion merges into the previous
    /// queued event when that event is also mouse motion. A
    /// `time_ms` of zero means the caller had no timestamp and
    /// the supplied clock reading stands in, as
    /// `Sys_Milliseconds` did.
    pub fn queue(&mut self, mut event: EngineEvent, now_ms: i32) {
        if let EngineEvent::Mouse { dx, dy, .. } = event
            && let Some(EngineEvent::Mouse {
                dx: prev_dx,
                dy: prev_dy,
                ..
            }) = self.queued.last_mut()
        {
            *prev_dx += dx;
            *prev_dy += dy;
            return;
        }
        if event.time_ms() == 0 {
            match &mut event {
                EngineEvent::Key { time_ms, .. }
                | EngineEvent::Char { time_ms, .. }
                | EngineEvent::Mouse { time_ms, .. }
                | EngineEvent::JoystickAxis { time_ms, .. }
                | EngineEvent::Console { time_ms, .. } => *time_ms = now_ms,
            }
        }
        if self.queued.len() >= MAX_QUEUED_EVENTS {
            self.queued.remove(0);
            self.dropped += 1;
        }
        self.queued.push(event);
    }

    /// `Com_PushEvent`: events read early (by the clock leg)
    /// go back ahead of everything not yet read.
    pub fn push_back(&mut self, event: EngineEvent) {
        if self.pushed.len() >= MAX_PUSHED_EVENTS {
            self.pushed.remove(0);
            self.pushed_dropped += 1;
        }
        self.pushed.push(event);
    }

    /// `Com_GetEvent`: pushed-back events first, then queued.
    pub fn next_event(&mut self) -> Option<EngineEvent> {
        if !self.pushed.is_empty() {
            return Some(self.pushed.remove(0));
        }
        if self.queued.is_empty() {
            None
        } else {
            Some(self.queued.remove(0))
        }
    }

    /// Drain everything currently queued, in delivery order.
    /// The wiring slice settles each event; a bad event kind
    /// cannot exist here, where C raised `ERR_FATAL` on one.
    pub fn drain(&mut self) -> Vec<EngineEvent> {
        let mut out = core::mem::take(&mut self.pushed);
        out.append(&mut self.queued);
        out
    }

    pub fn is_empty(&self) -> bool {
        self.queued.is_empty() && self.pushed.is_empty()
    }

    pub fn len(&self) -> usize {
        self.queued.len() + self.pushed.len()
    }

    /// Overflow drops, both queues. C printed one line per
    /// overflow; the count is the value form.
    pub fn dropped(&self) -> u64 {
        self.dropped + self.pushed_dropped
    }

    pub fn clear(&mut self) {
        self.queued.clear();
        self.pushed.clear();
    }
}

/// `Com_Error` codes (`q_shared.h:288`), in declaration order
/// so the numeric value a guest or config can observe through
/// `com_errorCode` is preserved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaultKind {
    Fatal,
    Drop,
    ServerDisconnect,
    Disconnect,
    NeedCd,
}

impl FaultKind {
    pub fn code(self) -> i32 {
        match self {
            FaultKind::Fatal => 0,
            FaultKind::Drop => 1,
            FaultKind::ServerDisconnect => 2,
            FaultKind::Disconnect => 3,
            FaultKind::NeedCd => 4,
        }
    }
}

/// A `Com_Error` as a value. The message is console-ready
/// text, shown and never parsed, exactly as
/// `com_errorMessage` was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineFault {
    pub kind: FaultKind,
    pub message: String,
}

impl EngineFault {
    pub fn fatal(message: impl Into<String>) -> Self {
        EngineFault {
            kind: FaultKind::Fatal,
            message: message.into(),
        }
    }

    pub fn drop(message: impl Into<String>) -> Self {
        EngineFault {
            kind: FaultKind::Drop,
            message: message.into(),
        }
    }
}

impl From<Fault> for EngineFault {
    fn from(fault: Fault) -> Self {
        match fault {
            Fault::Fatal(message) => EngineFault::fatal(message),
            Fault::Drop(message) => EngineFault::drop(message),
        }
    }
}

/// One recovery leg `Com_Error` ran inline before longjmping.
/// The wiring slice settles these in order; the engine step
/// that raised the fault has already returned, so no leg runs
/// under a live engine borrow and nothing unwinds a Rust
/// frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecoveryStep {
    /// `VM_Forced_Unload_Start`: guest free stops refusing
    /// running guests.
    ForceUnloadStart,
    /// `SV_Shutdown(reason)`.
    ShutdownServer { reason: String },
    /// `CL_Init` again, only when a game client restart was
    /// in flight and the client was not running.
    RestartClient,
    /// `CL_Disconnect(qtrue)`.
    DisconnectClient,
    /// `CL_FlushMemory`.
    FlushClientMemory,
    /// `VM_Forced_Unload_Done`.
    ForceUnloadDone,
    /// `FS_PureServerSetLoadedPaks("", "")`.
    ClearPurePaks,
    /// `CL_CDDialog`, or the console line when no client runs.
    CdDialog,
    /// `CL_Shutdown(reason, qtrue, qtrue)` on the fatal path.
    ShutdownClient { reason: String },
    /// `Com_Shutdown`: log, journal, and pipe files close.
    ShutdownCommon,
    /// `Sys_Error(message)`: present the fault to the
    /// embedder. The engine does not step again.
    PresentFatal { message: String },
}

/// What raising a fault decided: the effective kind after
/// escalation, the cvar values C published, and the ordered
/// recovery legs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FaultAction {
    pub fault: EngineFault,
    /// `com_errorCode` as published, before escalation rules
    /// rewrote the code. C set the cvar first, then escalated.
    pub published_code: i32,
    /// `com_errorMessage` is published for every kind except
    /// disconnect and need-CD.
    pub publish_message: bool,
    pub recovery: Vec<RecoveryStep>,
    /// True when recovery ends the program (fatal); false when
    /// the engine returns to stepping (the old longjmp to
    /// `abortframe`).
    pub terminal: bool,
}

/// The `Com_Error` policy state: recursion guard, build-script
/// escalation, and the drop-stream escalation (more than three
/// errors inside 100 ms windows becomes fatal). Kept as a
/// value so the wiring slice owns exactly one.
#[derive(Default)]
pub struct FaultPolicy {
    entered: bool,
    build_script: bool,
    last_error_ms: Option<i32>,
    error_count: i32,
    last_message: String,
}

impl FaultPolicy {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_build_script(&mut self, on: bool) {
        self.build_script = on;
    }

    pub fn entered(&self) -> bool {
        self.entered
    }

    /// Raise a fault. `restart_client` is the C condition
    /// `com_gameClientRestarting && !com_cl_running`, computed
    /// by the caller that owns those facts. A raise while a
    /// previous fault is still being settled is the recursive
    /// error C sent straight to `Sys_Error`; here it is a
    /// terminal action naming the earlier message.
    pub fn raise(
        &mut self,
        fault: EngineFault,
        now_ms: i32,
        restart_client: bool,
        client_running: bool,
    ) -> FaultAction {
        if self.entered {
            let message = alloc::format!("recursive error after: {}", self.last_message);
            return FaultAction {
                fault: EngineFault::fatal(message.clone()),
                published_code: fault.kind.code(),
                publish_message: false,
                recovery: alloc::vec![RecoveryStep::PresentFatal { message }],
                terminal: true,
            };
        }
        self.entered = true;
        self.last_message = fault.message.clone();
        let published_code = fault.kind.code();
        let publish_message = !matches!(fault.kind, FaultKind::Disconnect | FaultKind::NeedCd);

        let mut kind = fault.kind;
        if self.build_script {
            kind = FaultKind::Fatal;
        }
        match self.last_error_ms {
            Some(last) if now_ms.wrapping_sub(last) < 100 => {
                self.error_count += 1;
                if self.error_count > 3 {
                    kind = FaultKind::Fatal;
                }
            }
            _ => self.error_count = 0,
        }
        self.last_error_ms = Some(now_ms);

        let message = fault.message;
        let mut recovery = alloc::vec![RecoveryStep::ForceUnloadStart];
        let terminal = kind == FaultKind::Fatal;
        match kind {
            FaultKind::Disconnect | FaultKind::ServerDisconnect => {
                recovery.push(RecoveryStep::ShutdownServer {
                    reason: String::from("Server disconnected"),
                });
                if restart_client {
                    recovery.push(RecoveryStep::RestartClient);
                }
                recovery.push(RecoveryStep::DisconnectClient);
                recovery.push(RecoveryStep::FlushClientMemory);
                recovery.push(RecoveryStep::ForceUnloadDone);
                recovery.push(RecoveryStep::ClearPurePaks);
            }
            FaultKind::Drop => {
                recovery.push(RecoveryStep::ShutdownServer {
                    reason: alloc::format!("Server crashed: {message}"),
                });
                if restart_client {
                    recovery.push(RecoveryStep::RestartClient);
                }
                recovery.push(RecoveryStep::DisconnectClient);
                recovery.push(RecoveryStep::FlushClientMemory);
                recovery.push(RecoveryStep::ForceUnloadDone);
                recovery.push(RecoveryStep::ClearPurePaks);
            }
            FaultKind::NeedCd => {
                recovery.push(RecoveryStep::ShutdownServer {
                    reason: String::from("Server didn't have CD"),
                });
                if restart_client {
                    recovery.push(RecoveryStep::RestartClient);
                }
                if client_running {
                    recovery.push(RecoveryStep::DisconnectClient);
                    recovery.push(RecoveryStep::FlushClientMemory);
                }
                recovery.push(RecoveryStep::ForceUnloadDone);
                if client_running {
                    recovery.push(RecoveryStep::CdDialog);
                }
                recovery.push(RecoveryStep::ClearPurePaks);
            }
            FaultKind::Fatal => {
                recovery.push(RecoveryStep::ShutdownClient {
                    reason: alloc::format!("Client fatal crashed: {message}"),
                });
                recovery.push(RecoveryStep::ShutdownServer {
                    reason: alloc::format!("Server fatal crashed: {message}"),
                });
                recovery.push(RecoveryStep::ForceUnloadDone);
                recovery.push(RecoveryStep::ShutdownCommon);
                recovery.push(RecoveryStep::PresentFatal {
                    message: message.clone(),
                });
            }
        }
        FaultAction {
            fault: EngineFault { kind, message },
            published_code,
            publish_message,
            recovery,
            terminal,
        }
    }

    /// Recovery settled; the next fault may raise. C cleared
    /// `com_errorEntered` on every non-fatal path before the
    /// longjmp.
    pub fn settled(&mut self) {
        self.entered = false;
    }
}

/// Frame pacing and msec shaping facts, read from cvars by the
/// wiring slice each step. Defaults mirror `Com_Init` under
/// Emscripten: `com_maxfps` 0 (the browser paces), timescale
/// 1, fixedtime 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimingConfig {
    pub dedicated: bool,
    pub server_running: bool,
    pub timedemo: bool,
    pub virtual_clock: bool,
    pub max_fps: i32,
    pub max_fps_unfocused: i32,
    pub max_fps_minimized: i32,
    pub unfocused: bool,
    pub minimized: bool,
    /// `SV_FrameMsec` for a dedicated server.
    pub server_frame_msec: i32,
    pub fixed_time_ms: i32,
    pub timescale: f32,
    pub camera_mode: bool,
}

impl Default for TimingConfig {
    fn default() -> Self {
        TimingConfig {
            dedicated: false,
            server_running: false,
            timedemo: false,
            virtual_clock: false,
            max_fps: 0,
            max_fps_unfocused: 0,
            max_fps_minimized: 0,
            unfocused: false,
            minimized: false,
            server_frame_msec: 1,
            fixed_time_ms: 0,
            timescale: 1.0,
            camera_mode: false,
        }
    }
}

/// The frame clock: `com_frameTime`, `com_frameNumber`, and
/// the pacing bias `Com_Frame` kept in statics. Times are
/// wrapping i32 milliseconds, the shape every guest trap
/// already observes.
#[derive(Default)]
pub struct FrameClock {
    frame_time_ms: i32,
    last_time_ms: i32,
    bias_ms: i32,
    frame_number: u64,
}

impl FrameClock {
    pub fn new(start_ms: i32) -> Self {
        FrameClock {
            frame_time_ms: start_ms,
            last_time_ms: 0,
            bias_ms: 0,
            frame_number: 0,
        }
    }

    pub fn frame_time_ms(&self) -> i32 {
        self.frame_time_ms
    }

    pub fn frame_number(&self) -> u64 {
        self.frame_number
    }

    /// Minimum frame interval under the config, with the bias
    /// correction that keeps the rate stable when a frame ran
    /// long. Timedemo and the virtual clock pace at 1 ms: the
    /// harness clock is the pacing.
    pub fn min_msec(&mut self, config: &TimingConfig) -> i32 {
        if config.timedemo || config.virtual_clock {
            return 1;
        }
        if config.dedicated {
            return config.server_frame_msec.max(1);
        }
        let mut min_msec = if config.minimized && config.max_fps_minimized > 0 {
            1000 / config.max_fps_minimized
        } else if config.unfocused && config.max_fps_unfocused > 0 {
            1000 / config.max_fps_unfocused
        } else if config.max_fps > 0 {
            1000 / config.max_fps
        } else {
            1
        };
        let time_val = self.frame_time_ms.wrapping_sub(self.last_time_ms);
        self.bias_ms += time_val - min_msec;
        if self.bias_ms > min_msec {
            self.bias_ms = min_msec;
        }
        min_msec -= self.bias_ms;
        min_msec
    }

    /// `Com_TimeVal`: how long the host may wait before this
    /// step is due. A value, not a sleep loop; the browser
    /// host simply steps on the next animation frame and a
    /// native host may sleep this long.
    pub fn wait_ms(&self, now_ms: i32, min_msec: i32) -> i32 {
        let elapsed = now_ms.wrapping_sub(self.frame_time_ms);
        if elapsed >= min_msec {
            0
        } else {
            min_msec - elapsed
        }
    }

    /// Advance to a new frame time (the event loop's last
    /// event time in C) and shape the delta into the msec the
    /// server and client step with (`Com_ModifyMsec`).
    pub fn advance(&mut self, event_time_ms: i32, config: &TimingConfig) -> i32 {
        self.last_time_ms = self.frame_time_ms;
        self.frame_time_ms = event_time_ms;
        let raw = event_time_ms.wrapping_sub(self.last_time_ms);
        self.frame_number += 1;
        modify_msec(raw, config)
    }
}

/// `Com_ModifyMsec`, including its quirks: fixedtime wins,
/// timescale multiplies in float and truncates, the result
/// never scales below 1 while timescale is set, and the clamp
/// is 200 ms only for a local listen server.
pub fn modify_msec(msec: i32, config: &TimingConfig) -> i32 {
    let mut msec = msec;
    if config.fixed_time_ms != 0 {
        msec = config.fixed_time_ms;
    } else if config.timescale != 0.0 || config.camera_mode {
        // C spelled the camera-mode leg separately with the
        // same body; timescale zero makes it a no-op either way.
        msec = (msec as f32 * config.timescale) as i32;
    }
    if msec < 1 && config.timescale != 0.0 {
        msec = 1;
    }
    let clamp = if config.dedicated || !config.server_running {
        5000
    } else {
        200
    };
    msec.min(clamp)
}

/// Allocation tags (`memtag_t`, qcommon.h:910). Tag zero is
/// the free marker in C and is refused as an allocation tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AllocTag {
    General,
    Botlib,
    Renderer,
    Small,
    Static,
}

impl AllocTag {
    pub fn code(self) -> i32 {
        match self {
            AllocTag::General => 1,
            AllocTag::Botlib => 2,
            AllocTag::Renderer => 3,
            AllocTag::Small => 4,
            AllocTag::Static => 5,
        }
    }
}

/// Which zone an allocation charges: the small zone serves
/// `TAG_SMALL` only (`S_Malloc`), everything else the main
/// zone. Static allocations are immortal and uncharged, as
/// the C static blocks were.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    Main,
    Small,
    Static,
}

/// A live zone allocation token. The bytes live in Rust
/// `alloc` owned by the caller; the token is the accounting
/// and double-free guard `Z_Free` enforced with zone ids and
/// canary checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ZoneAlloc {
    pub id: u64,
    pub tag: AllocTag,
    pub size: usize,
}

/// Hunk bank preference (`ha_pref`): permanent allocations
/// prefer a bank, temp allocations take the other, and the
/// banks swap so temp space reclaims without moving permanent
/// data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HunkPreference {
    Low,
    High,
    DontCare,
}

#[derive(Clone, Copy, Default)]
struct HunkBank {
    mark: usize,
    permanent: usize,
    temp: usize,
    temp_high_water: usize,
}

/// Zone and hunk policy over the host heap. Budgets mirror
/// `Com_InitZoneMemory` (main zone megs from cvar, small zone
/// fixed 512 KiB) and `Com_InitHunkMemory` (`com_hunkMegs`
/// with its minimums). Failure is a fault value with the C
/// kind: zone exhaustion is fatal, hunk exhaustion drops.
pub struct ArenaPolicy {
    main_zone_bytes: usize,
    small_zone_bytes: usize,
    hunk_bytes: usize,
    live: Vec<ZoneAlloc>,
    next_id: u64,
    low: HunkBank,
    high: HunkBank,
    permanent_is_low: bool,
    hunk_initialized: bool,
}

impl ArenaPolicy {
    /// Small zone size is fixed in C (`Com_InitSmallZoneMemory`).
    pub const SMALL_ZONE_BYTES: usize = 512 * 1024;

    pub fn new(main_zone_megs: usize, hunk_megs: usize, dedicated: bool) -> Self {
        // Floors from common.c:41-46: zone at least 48 megs,
        // hunk at least 128 megs for a client and 1 for a
        // dedicated server, whatever the cvars asked for.
        let min_hunk_megs = if dedicated { 1 } else { 128 };
        ArenaPolicy {
            main_zone_bytes: main_zone_megs.max(48) * 1024 * 1024,
            small_zone_bytes: Self::SMALL_ZONE_BYTES,
            hunk_bytes: hunk_megs.max(min_hunk_megs) * 1024 * 1024,
            live: Vec::new(),
            next_id: 1,
            low: HunkBank::default(),
            high: HunkBank::default(),
            permanent_is_low: true,
            hunk_initialized: false,
        }
    }

    pub fn zone_of(tag: AllocTag) -> Zone {
        match tag {
            AllocTag::Small => Zone::Small,
            AllocTag::Static => Zone::Static,
            _ => Zone::Main,
        }
    }

    fn zone_used(&self, zone: Zone) -> usize {
        self.live
            .iter()
            .filter(|alloc| Self::zone_of(alloc.tag) == zone)
            .map(|alloc| alloc.size)
            .sum()
    }

    /// Bytes still available in a zone (`Z_AvailableMemory`
    /// for the main zone).
    pub fn zone_available(&self, zone: Zone) -> usize {
        let total = match zone {
            Zone::Main => self.main_zone_bytes,
            Zone::Small => self.small_zone_bytes,
            Zone::Static => return usize::MAX,
        };
        total.saturating_sub(self.zone_used(zone))
    }

    /// `Z_TagMalloc`: charge `size` to the tag's zone or fail
    /// fatal, naming the zone as C did.
    pub fn zone_alloc(&mut self, size: usize, tag: AllocTag) -> Result<ZoneAlloc, EngineFault> {
        let zone = Self::zone_of(tag);
        if zone != Zone::Static && size > self.zone_available(zone) {
            let name = if zone == Zone::Small { "small" } else { "main" };
            return Err(EngineFault::fatal(alloc::format!(
                "Z_Malloc: failed on allocation of {size} bytes from the {name} zone"
            )));
        }
        let alloc = ZoneAlloc {
            id: self.next_id,
            tag,
            size,
        };
        self.next_id += 1;
        self.live.push(alloc);
        Ok(alloc)
    }

    /// `Z_Free`: freeing an unknown or already-freed token is
    /// the fatal C raised for a bad zone id or double free.
    /// Static tokens free as a no-op, as C returned early.
    pub fn zone_free(&mut self, alloc: ZoneAlloc) -> Result<(), EngineFault> {
        if alloc.tag == AllocTag::Static {
            return Ok(());
        }
        match self.live.iter().position(|live| live.id == alloc.id) {
            Some(at) => {
                self.live.remove(at);
                Ok(())
            }
            None => Err(EngineFault::fatal("Z_Free: freed a freed pointer")),
        }
    }

    /// `Z_FreeTags`: release every live allocation of a tag.
    /// Returns how many were freed.
    pub fn zone_free_tags(&mut self, tag: AllocTag) -> usize {
        let before = self.live.len();
        self.live.retain(|alloc| alloc.tag != tag);
        before - self.live.len()
    }

    /// Live bytes per tag, the `meminfo` accounting.
    pub fn tag_bytes(&self, tag: AllocTag) -> usize {
        self.live
            .iter()
            .filter(|alloc| alloc.tag == tag)
            .map(|alloc| alloc.size)
            .sum()
    }

    /// `Hunk_Clear`: both banks reset, permanent bank is low,
    /// and the guest shutdown legs that C ran first are the
    /// caller's [`StepLeg::ClearHunk`] settlement.
    pub fn hunk_clear(&mut self) {
        self.low = HunkBank::default();
        self.high = HunkBank::default();
        self.permanent_is_low = true;
        self.hunk_initialized = true;
    }

    fn banks(&mut self) -> (&mut HunkBank, &mut HunkBank) {
        if self.permanent_is_low {
            (&mut self.low, &mut self.high)
        } else {
            (&mut self.high, &mut self.low)
        }
    }

    /// `Hunk_MemoryRemaining`.
    pub fn hunk_remaining(&self) -> usize {
        let low = self.low.permanent.max(self.low.temp);
        let high = self.high.permanent.max(self.high.temp);
        self.hunk_bytes.saturating_sub(low + high)
    }

    /// `Hunk_Alloc`: permanent space from the preferred bank.
    /// Bank swapping mirrors C: a preference the current
    /// permanent bank does not satisfy swaps banks when the
    /// temp bank is clean.
    pub fn hunk_alloc(
        &mut self,
        size: usize,
        preference: HunkPreference,
    ) -> Result<usize, EngineFault> {
        if !self.hunk_initialized {
            return Err(EngineFault::fatal(
                "Hunk_Alloc: Hunk memory system not initialized",
            ));
        }
        let want_low = match preference {
            HunkPreference::Low => Some(true),
            HunkPreference::High => Some(false),
            HunkPreference::DontCare => None,
        };
        if let Some(want_low) = want_low
            && want_low != self.permanent_is_low
        {
            let (_, temp) = self.banks();
            if temp.temp == temp.permanent {
                self.permanent_is_low = want_low;
            }
        }
        if size > self.hunk_remaining() {
            return Err(EngineFault::drop(alloc::format!(
                "Hunk_Alloc failed on {size}"
            )));
        }
        let (permanent, _) = self.banks();
        let offset = permanent.permanent;
        permanent.permanent += size;
        permanent.temp = permanent.temp.max(permanent.permanent);
        Ok(offset)
    }

    /// `Hunk_AllocateTempMemory`: temp space from the bank
    /// opposite permanent, reclaimed by [`Self::hunk_free_temp`]
    /// or a clear to mark.
    pub fn hunk_alloc_temp(&mut self, size: usize) -> Result<usize, EngineFault> {
        if !self.hunk_initialized {
            return Err(EngineFault::fatal(
                "Hunk_Alloc: Hunk memory system not initialized",
            ));
        }
        if size > self.hunk_remaining() {
            return Err(EngineFault::drop(alloc::format!(
                "Hunk_AllocateTempMemory: failed on {size}"
            )));
        }
        let (_, temp) = self.banks();
        let offset = temp.temp;
        temp.temp += size;
        temp.temp_high_water = temp.temp_high_water.max(temp.temp);
        Ok(offset)
    }

    /// `Hunk_FreeTempMemory`: temp bank returns to its
    /// permanent level.
    pub fn hunk_free_temp(&mut self) {
        let (_, temp) = self.banks();
        temp.temp = temp.permanent;
    }

    /// `Hunk_SetMark` / `Hunk_ClearToMark` / `Hunk_CheckMark`:
    /// the renderer initialization watermark.
    pub fn hunk_set_mark(&mut self) {
        self.low.mark = self.low.permanent;
        self.high.mark = self.high.permanent;
    }

    pub fn hunk_clear_to_mark(&mut self) {
        self.low.permanent = self.low.mark;
        self.low.temp = self.low.mark;
        self.high.permanent = self.high.mark;
        self.high.temp = self.high.mark;
    }

    pub fn hunk_check_mark(&self) -> bool {
        self.low.mark != 0 || self.high.mark != 0
    }
}

/// Lifecycle phase of the engine step owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnginePhase {
    Uninitialized,
    Running,
    Shutdown,
    Failed,
}

/// One leg of init, step, or shutdown, in settlement order.
/// The wiring slice maps each leg onto the subsystem that
/// owns it today (console, filesystem, server host, client
/// host, renderer); beside the product the order itself is
/// the contract under test, because `Com_Init` and
/// `Com_Frame` ordering is observable in console output,
/// config precedence, and packet latency.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepLeg {
    /// Print the version banner.
    Banner,
    /// Clear event queues; seed the weak RNG.
    ClearQueues,
    /// Small zone up so cvars can allocate.
    InitSmallZone,
    /// `Cvar_Init`.
    InitCvars,
    /// Parse the command line into startup lines.
    ParseCommandLine,
    /// `Cbuf_Init`.
    InitCommandBuffer,
    /// Startup variables override config, first pass.
    StartupVariables,
    /// Harness seed and virtual clock facts, when present.
    HarnessClock,
    /// Main zone up.
    InitZone,
    /// `Cmd_Init`.
    InitCommands,
    /// Developer, standalone, basegame, homepath cvars.
    EarlyCvars,
    /// `FS_InitFilesystem` (E4.2 storage legs settle here).
    InitFilesystem,
    /// Journaling open, when requested.
    InitJournaling,
    /// Common commands: quit, writeconfig, game_restart,
    /// setenv, developer error commands.
    RegisterCommonCommands,
    /// Execute config files (`Com_ExecuteCfg`).
    ExecuteConfig,
    /// Startup variables override config, second pass.
    StartupVariablesAgain,
    /// Dedicated cvar latch and range check.
    LatchDedicated,
    /// Hunk allocation policy up.
    InitHunk,
    /// Common cvars: maxfps, timescale, fixedtime, speeds,
    /// timedemo, running flags, version, protocol.
    RegisterCommonCvars,
    /// `Sys_Init`: host capabilities.
    InitHost,
    /// Random qport into netchan init.
    InitNetchan,
    /// `VM_Init`: guest registry empty.
    InitVmRegistry,
    /// `SV_Init`.
    InitServer,
    /// `CL_Init`, absent when dedicated.
    InitClient,
    /// Frame time seeded from the clock for server id entropy.
    SeedFrameTime,
    /// Startup `+` commands, or the default action.
    StartupCommands,
    /// `CL_StartHunkUsers`.
    StartHunkUsers,
    /// Fully initialized: config writes may happen from here.
    FullyInitialized,
    /// Write config when archived cvars changed.
    WriteConfiguration,
    /// Pace: host may wait this many milliseconds. Zero in
    /// the browser shape, where animation frames pace.
    Pace { wait_ms: i32 },
    /// `IN_Frame`: poll input devices into the event queue.
    PollInput,
    /// First event drain, before the server step.
    DrainEvents { events: Vec<EngineEvent> },
    /// `Cbuf_Execute`.
    ExecuteCommandBuffer,
    /// `SV_Frame(msec)`.
    StepServer { msec: i32 },
    /// Dedicated latch changed: server shutdown and client
    /// memory flush, between server and client steps.
    DedicatedChanged,
    /// Second event drain, before the client step, so
    /// loopback server packets have no frame of latency.
    DrainEventsAgain { events: Vec<EngineEvent> },
    /// `Cbuf_Execute` again.
    ExecuteCommandBufferAgain,
    /// `CL_Frame(msec)`, absent when dedicated.
    StepClient { msec: i32 },
    /// `NET_FlushPacketQueue`.
    FlushPackets,
    /// Pipe file read (`Com_ReadFromPipe`).
    ReadPipe,
    /// `Com_Shutdown`: close log, journal, pipe.
    ShutdownCommon,
    /// `FS_Shutdown` on quit.
    ShutdownFilesystem,
    /// Host exit request (`Sys_Quit`).
    ExitHost,
    /// A fault raised during this step, with recovery legs.
    Fault(Box<FaultAction>),
}

/// Facts the wiring slice supplies per step, read from cvars
/// and subsystem state the step owner does not hold yet.
#[derive(Clone, Copy, Debug, Default)]
pub struct StepFacts {
    pub timing: TimingConfig,
    pub dedicated_modified: bool,
    pub config_dirty: bool,
    pub restart_client: bool,
    pub client_running: bool,
    /// Harness step budget: `None` unlimited, `Some(0)`
    /// paused, `Some(n)` run n more steps. Consumption is
    /// per rendered demo frame in C, not per step; the budget
    /// gate here only refuses to step at zero.
    pub step_budget: Option<u32>,
}

/// One host delivery to the engine.
#[derive(Clone, Debug, Default)]
pub struct StepInput {
    pub now_ms: i32,
    pub events: Vec<EngineEvent>,
    pub facts: StepFacts,
    /// A fault raised by a subsystem leg during this step,
    /// delivered as a value instead of unwinding.
    pub fault: Option<EngineFault>,
}

/// The ordered legs one init, step, or shutdown produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepOutcome {
    pub legs: Vec<StepLeg>,
    pub phase: EnginePhase,
    /// Shaped msec for server and client legs; zero outside
    /// a running step.
    pub msec: i32,
}

/// The engine step owner: phase, event queue, frame clock,
/// fault policy, and arena policy. Beside the product it
/// produces leg order as values; the wiring slice settles
/// legs against live subsystems and deletes `common.c`.
pub struct EngineStep {
    phase: EnginePhase,
    events: EventQueue,
    clock: FrameClock,
    faults: FaultPolicy,
    arena: ArenaPolicy,
    dedicated: bool,
}

impl EngineStep {
    pub fn new(main_zone_megs: usize, hunk_megs: usize, dedicated: bool) -> Self {
        EngineStep {
            phase: EnginePhase::Uninitialized,
            events: EventQueue::new(),
            clock: FrameClock::default(),
            faults: FaultPolicy::new(),
            arena: ArenaPolicy::new(main_zone_megs, hunk_megs, dedicated),
            dedicated,
        }
    }

    pub fn phase(&self) -> EnginePhase {
        self.phase
    }

    pub fn events(&mut self) -> &mut EventQueue {
        &mut self.events
    }

    pub fn clock(&self) -> &FrameClock {
        &self.clock
    }

    pub fn arena(&mut self) -> &mut ArenaPolicy {
        &mut self.arena
    }

    pub fn faults(&mut self) -> &mut FaultPolicy {
        &mut self.faults
    }

    /// `Com_Init` leg order. A fault during init is fatal in
    /// C (`Sys_Error("Error during initialization")`); the
    /// wiring slice raises it through [`Self::raise_fault`]
    /// and the phase lands in `Failed`.
    pub fn init(&mut self, now_ms: i32) -> StepOutcome {
        self.events.clear();
        self.clock = FrameClock::new(now_ms);
        self.arena.hunk_clear();
        let mut legs = alloc::vec![
            StepLeg::Banner,
            StepLeg::ClearQueues,
            StepLeg::InitSmallZone,
            StepLeg::InitCvars,
            StepLeg::ParseCommandLine,
            StepLeg::InitCommandBuffer,
            StepLeg::StartupVariables,
            StepLeg::HarnessClock,
            StepLeg::InitZone,
            StepLeg::InitCommands,
            StepLeg::EarlyCvars,
            StepLeg::InitFilesystem,
            StepLeg::InitJournaling,
            StepLeg::RegisterCommonCommands,
            StepLeg::ExecuteConfig,
            StepLeg::StartupVariablesAgain,
            StepLeg::LatchDedicated,
            StepLeg::InitHunk,
            StepLeg::RegisterCommonCvars,
            StepLeg::InitHost,
            StepLeg::InitNetchan,
            StepLeg::InitVmRegistry,
            StepLeg::InitServer,
        ];
        if !self.dedicated {
            legs.push(StepLeg::InitClient);
        }
        legs.push(StepLeg::SeedFrameTime);
        legs.push(StepLeg::StartupCommands);
        legs.push(StepLeg::StartHunkUsers);
        legs.push(StepLeg::FullyInitialized);
        self.phase = EnginePhase::Running;
        StepOutcome {
            legs,
            phase: self.phase,
            msec: 0,
        }
    }

    /// One `Com_Frame` as values. Events delivered with the
    /// input queue first; the first drain takes them, the
    /// second drain takes whatever settling the server leg
    /// queued through [`Self::events`] between outcomes, which
    /// beside the product is empty unless the caller queued
    /// loopback-shaped events directly.
    pub fn step(&mut self, input: StepInput) -> StepOutcome {
        if self.phase != EnginePhase::Running {
            return StepOutcome {
                legs: Vec::new(),
                phase: self.phase,
                msec: 0,
            };
        }
        if input.facts.step_budget == Some(0) {
            return StepOutcome {
                legs: Vec::new(),
                phase: self.phase,
                msec: 0,
            };
        }
        let mut legs = Vec::new();
        if input.facts.config_dirty {
            legs.push(StepLeg::WriteConfiguration);
        }
        let mut config = input.facts.timing;
        config.dedicated = self.dedicated;
        let min_msec = self.clock.min_msec(&config);
        legs.push(StepLeg::Pace {
            wait_ms: self.clock.wait_ms(input.now_ms, min_msec),
        });
        legs.push(StepLeg::PollInput);
        for event in input.events {
            self.events.queue(event, input.now_ms);
        }
        let drained = self.events.drain();
        // Frame time is the last event time, as Com_EventLoop
        // returned it; with no events it is the clock reading.
        let event_time = drained
            .last()
            .map(|event| event.time_ms())
            .unwrap_or(input.now_ms);
        let msec = self.clock.advance(event_time, &config);
        legs.push(StepLeg::DrainEvents { events: drained });
        legs.push(StepLeg::ExecuteCommandBuffer);
        legs.push(StepLeg::StepServer { msec });
        if input.facts.dedicated_modified {
            legs.push(StepLeg::DedicatedChanged);
        }
        if !self.dedicated {
            let again = self.events.drain();
            legs.push(StepLeg::DrainEventsAgain { events: again });
            legs.push(StepLeg::ExecuteCommandBufferAgain);
            legs.push(StepLeg::StepClient { msec });
        }
        legs.push(StepLeg::FlushPackets);
        legs.push(StepLeg::ReadPipe);
        if let Some(fault) = input.fault {
            let action = self.raise_fault(
                fault,
                input.now_ms,
                input.facts.restart_client,
                input.facts.client_running,
            );
            legs.push(StepLeg::Fault(Box::new(action)));
        }
        StepOutcome {
            legs,
            phase: self.phase,
            msec,
        }
    }

    /// Raise a fault outside a step leg list. Terminal faults
    /// move the phase to `Failed`; the host does not step
    /// again. Non-terminal recovery settles and stepping
    /// resumes, the value form of the abortframe longjmp.
    pub fn raise_fault(
        &mut self,
        fault: EngineFault,
        now_ms: i32,
        restart_client: bool,
        client_running: bool,
    ) -> FaultAction {
        let action = self
            .faults
            .raise(fault, now_ms, restart_client, client_running);
        if action.terminal {
            self.phase = EnginePhase::Failed;
        }
        self.faults.settled();
        action
    }

    /// `Com_Quit_f` plus `Com_Shutdown` leg order. Quit
    /// during a recursive error skips shutdown in C; the
    /// fault policy entered flag is that fact.
    pub fn shutdown(&mut self, quit: bool) -> StepOutcome {
        let mut legs = Vec::new();
        if !self.faults.entered() {
            legs.push(StepLeg::ShutdownCommon);
            if quit {
                legs.push(StepLeg::ShutdownFilesystem);
            }
        }
        if quit {
            legs.push(StepLeg::ExitHost);
        }
        self.phase = EnginePhase::Shutdown;
        StepOutcome {
            legs,
            phase: self.phase,
            msec: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(key: i32, time_ms: i32) -> EngineEvent {
        EngineEvent::Key {
            key,
            down: true,
            time_ms,
        }
    }

    #[test]
    fn event_queue_coalesces_mouse_and_drops_oldest() {
        let mut queue = EventQueue::new();
        queue.queue(
            EngineEvent::Mouse {
                dx: 3,
                dy: 4,
                time_ms: 10,
            },
            10,
        );
        queue.queue(
            EngineEvent::Mouse {
                dx: 5,
                dy: -1,
                time_ms: 11,
            },
            11,
        );
        queue.queue(key(65, 0), 12);
        let drained = queue.drain();
        assert_eq!(
            drained,
            alloc::vec![
                EngineEvent::Mouse {
                    dx: 8,
                    dy: 3,
                    time_ms: 10
                },
                key(65, 12),
            ]
        );

        for i in 0..(MAX_QUEUED_EVENTS as i32 + 2) {
            queue.queue(key(i, i + 1), i + 1);
        }
        assert_eq!(queue.len(), MAX_QUEUED_EVENTS);
        assert_eq!(queue.dropped(), 2);
        assert_eq!(queue.next_event(), Some(key(2, 3)));
    }

    #[test]
    fn pushed_events_deliver_before_queued() {
        let mut queue = EventQueue::new();
        queue.queue(key(1, 10), 10);
        queue.push_back(key(2, 9));
        assert_eq!(queue.next_event(), Some(key(2, 9)));
        assert_eq!(queue.next_event(), Some(key(1, 10)));
        assert_eq!(queue.next_event(), None);
    }

    #[test]
    fn fault_recovery_legs_match_com_error_order() {
        let mut policy = FaultPolicy::new();
        let action = policy.raise(EngineFault::drop("boom"), 1000, false, true);
        assert!(!action.terminal);
        assert!(action.publish_message);
        assert_eq!(action.published_code, 1);
        assert_eq!(
            action.recovery,
            alloc::vec![
                RecoveryStep::ForceUnloadStart,
                RecoveryStep::ShutdownServer {
                    reason: String::from("Server crashed: boom")
                },
                RecoveryStep::DisconnectClient,
                RecoveryStep::FlushClientMemory,
                RecoveryStep::ForceUnloadDone,
                RecoveryStep::ClearPurePaks,
            ]
        );
        policy.settled();

        let fatal = policy.raise(EngineFault::fatal("dead"), 5000, false, true);
        assert!(fatal.terminal);
        assert!(matches!(
            fatal.recovery.last(),
            Some(RecoveryStep::PresentFatal { .. })
        ));
    }

    #[test]
    fn fault_escalation_rules() {
        let mut policy = FaultPolicy::new();
        // Five drops inside 100 ms windows: the fifth is fatal.
        for i in 0..4 {
            let action = policy.raise(EngineFault::drop("x"), 1000 + i * 10, false, true);
            assert_eq!(action.fault.kind, FaultKind::Drop);
            policy.settled();
        }
        let fifth = policy.raise(EngineFault::drop("x"), 1040, false, true);
        assert_eq!(fifth.fault.kind, FaultKind::Fatal);
        assert_eq!(fifth.published_code, 1);
        policy.settled();

        let mut scripted = FaultPolicy::new();
        scripted.set_build_script(true);
        let action = scripted.raise(EngineFault::drop("x"), 0, false, false);
        assert_eq!(action.fault.kind, FaultKind::Fatal);

        // Recursive raise names the earlier message.
        let mut recursive = FaultPolicy::new();
        let _ = recursive.raise(EngineFault::drop("first"), 0, false, true);
        let second = recursive.raise(EngineFault::drop("second"), 1, false, true);
        assert!(second.terminal);
        assert_eq!(second.fault.message, "recursive error after: first");
    }

    #[test]
    fn timing_shapes_msec_like_com_modify_msec() {
        let local = TimingConfig {
            server_running: true,
            ..TimingConfig::default()
        };
        assert_eq!(modify_msec(500, &local), 200);
        let remote = TimingConfig::default();
        assert_eq!(modify_msec(6000, &remote), 5000);
        let fixed = TimingConfig {
            fixed_time_ms: 50,
            ..TimingConfig::default()
        };
        assert_eq!(modify_msec(16, &fixed), 50);
        let slow = TimingConfig {
            timescale: 0.5,
            ..TimingConfig::default()
        };
        assert_eq!(modify_msec(33, &slow), 16);
        assert_eq!(modify_msec(1, &slow), 1);
    }

    #[test]
    fn arena_policy_budgets_tags_and_hunk_banks() {
        let mut arena = ArenaPolicy::new(1, 64, false);
        let small = arena.zone_alloc(1024, AllocTag::Small).unwrap();
        assert_eq!(arena.tag_bytes(AllocTag::Small), 1024);
        assert!(
            arena
                .zone_alloc(ArenaPolicy::SMALL_ZONE_BYTES, AllocTag::Small)
                .is_err()
        );
        arena.zone_free(small).unwrap();
        assert!(arena.zone_free(small).is_err());
        let a = arena.zone_alloc(10, AllocTag::Renderer).unwrap();
        let _b = arena.zone_alloc(20, AllocTag::Renderer).unwrap();
        assert_eq!(arena.zone_free_tags(AllocTag::Renderer), 2);
        assert!(arena.zone_free(a).is_err());

        assert!(arena.hunk_alloc(16, HunkPreference::Low).is_err());
        arena.hunk_clear();
        let before = arena.hunk_remaining();
        arena.hunk_alloc(1024, HunkPreference::Low).unwrap();
        arena.hunk_set_mark();
        assert!(arena.hunk_check_mark());
        arena.hunk_alloc_temp(2048).unwrap();
        assert_eq!(arena.hunk_remaining(), before - 1024 - 2048);
        arena.hunk_free_temp();
        assert_eq!(arena.hunk_remaining(), before - 1024);
        arena.hunk_alloc(512, HunkPreference::Low).unwrap();
        arena.hunk_clear_to_mark();
        assert_eq!(arena.hunk_remaining(), before - 1024);
    }

    #[test]
    fn step_order_matches_com_frame() {
        let mut engine = EngineStep::new(32, 64, false);
        let init = engine.init(1000);
        assert_eq!(init.phase, EnginePhase::Running);
        assert!(matches!(init.legs.first(), Some(StepLeg::Banner)));
        assert!(matches!(init.legs.last(), Some(StepLeg::FullyInitialized)));
        let server_at = init
            .legs
            .iter()
            .position(|leg| *leg == StepLeg::InitServer)
            .unwrap();
        let client_at = init
            .legs
            .iter()
            .position(|leg| *leg == StepLeg::InitClient)
            .unwrap();
        assert!(server_at < client_at);

        let outcome = engine.step(StepInput {
            now_ms: 1016,
            events: alloc::vec![key(65, 1016)],
            facts: StepFacts {
                config_dirty: true,
                ..StepFacts::default()
            },
            fault: None,
        });
        let names: Vec<&str> = outcome
            .legs
            .iter()
            .map(|leg| match leg {
                StepLeg::WriteConfiguration => "config",
                StepLeg::Pace { .. } => "pace",
                StepLeg::PollInput => "poll",
                StepLeg::DrainEvents { .. } => "drain",
                StepLeg::ExecuteCommandBuffer => "cbuf",
                StepLeg::StepServer { .. } => "server",
                StepLeg::DrainEventsAgain { .. } => "drain2",
                StepLeg::ExecuteCommandBufferAgain => "cbuf2",
                StepLeg::StepClient { .. } => "client",
                StepLeg::FlushPackets => "flush",
                StepLeg::ReadPipe => "pipe",
                _ => "other",
            })
            .collect();
        assert_eq!(
            names,
            [
                "config", "pace", "poll", "drain", "cbuf", "server", "drain2", "cbuf2", "client",
                "flush", "pipe"
            ]
        );
        assert_eq!(outcome.msec, 16);
        assert_eq!(engine.clock().frame_number(), 1);

        // Paused budget refuses to step, as harnessStepBudget 0 did.
        let paused = engine.step(StepInput {
            now_ms: 1032,
            facts: StepFacts {
                step_budget: Some(0),
                ..StepFacts::default()
            },
            ..StepInput::default()
        });
        assert!(paused.legs.is_empty());
    }

    #[test]
    fn dedicated_step_has_no_client_legs() {
        let mut engine = EngineStep::new(32, 64, true);
        let init = engine.init(0);
        assert!(!init.legs.contains(&StepLeg::InitClient));
        let outcome = engine.step(StepInput {
            now_ms: 50,
            ..StepInput::default()
        });
        assert!(
            !outcome
                .legs
                .iter()
                .any(|leg| matches!(leg, StepLeg::StepClient { .. }))
        );
        let shutdown = engine.shutdown(true);
        assert_eq!(
            shutdown.legs,
            alloc::vec![
                StepLeg::ShutdownCommon,
                StepLeg::ShutdownFilesystem,
                StepLeg::ExitHost,
            ]
        );
    }
}
