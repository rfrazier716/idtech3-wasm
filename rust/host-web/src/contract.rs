//! Host contract scaffold (Emscripten removal E0).
//!
//! The permanent surface between the engine and whoever embeds it:
//! a browser page today, a native shell later. This is contract,
//! not seam: it survives the binder, Emscripten, and SDL leaving.
//!
//! Shape rules, from the approved plan
//! (`docs/emscripten-removal-plan.md`):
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
    pub audio_capture: bool,
    pub clipboard_read: bool,
    pub clipboard_write: bool,
    pub drag_drop_files: bool,
    /// Persistent storage survives reload (IndexedDB/OPFS on web).
    pub persistent_storage: bool,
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

/// Controller state in the standard layout (W3C Gamepad
/// `mapping == "standard"`): buttons 0-3 face, 4-5 bumpers,
/// 6-7 analog triggers, 8 back, 9 start, 10-11 stick clicks,
/// 12-15 D-pad, 16 guide. Axes 0-1 left stick, 2-3 right stick,
/// -32768..32767 with +Y down. A native SDL adapter fills the
/// same snapshot; the engine never sees SDL or DOM types.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ControllerSnapshot {
    pub id: u32,
    pub connected: bool,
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
}

/// Storage is named byte blobs, not a filesystem: pk3 packs,
/// config, saves, demos, screenshots. The host owns where bytes
/// live (fetch cache, IndexedDB/OPFS, a native directory); the
/// engine owns what they mean.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageKind {
    /// Fetch from the embedder's asset source, cache if allowed.
    Fetch,
    Read,
    Write,
    Delete,
    List,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StorageRequest {
    pub id: u64,
    pub kind: StorageKind,
    pub path: String,
    /// Payload for `Write`; empty otherwise.
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StorageValue {
    Bytes(Vec<u8>),
    Names(Vec<String>),
    Done,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StorageError {
    NotFound,
    Denied,
    Unavailable,
    /// Host-side failure text, for the console. Never parsed.
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StorageCompletion {
    pub id: u64,
    pub result: Result<StorageValue, StorageError>,
}

/// One step's worth of host input. Events are in arrival order;
/// controller snapshots are the latest state per controller;
/// storage completions answer earlier [`StorageRequest`] ids.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrameInput {
    pub now_ms: u32,
    pub events: Vec<HostEvent>,
    pub controllers: Vec<ControllerSnapshot>,
    pub storage: Vec<StorageCompletion>,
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
            events,
            controllers,
            storage: core::mem::take(&mut self.storage),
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
                audio_capture: false,
                clipboard_read: false,
                clipboard_write: true,
                drag_drop_files: true,
                persistent_storage: false,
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
            path: String::from("baseoa/pak0.pk3"),
            bytes: Vec::new(),
        }));
        host.request(HostRequest::Exit);
        assert_eq!(host.requests.len(), 3);
        assert!(matches!(host.requests[2], HostRequest::Exit));
    }
}
