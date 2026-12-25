//! Client domain state for the 7.2 client host cutover.
//!
//! M5.4 scaffold: signatures and state shapes only. Bodies land slice by
//! slice in M6; each stub names the slice that fills it. This crate is
//! domain state, not composition: no VM ownership, no renderer/audio/UI
//! calls, no socket or DataChannel vocabulary. Transport arrives as
//! opaque endpoints and datagram bytes from `netcode::transport`.
//! Prediction movement stays in the cgame guest.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::vec::Vec;
use netcode::transport::{Destination, EndpointFacts, EndpointId};

/// Connection/session state, named for behavior rather than mirrored
/// from `clientConnection_t`/`clientActive_t` fields.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SessionState {
    #[default]
    Disconnected,
    Challenging,
    Connecting,
    Connected,
    Loading,
    Primed,
    Active,
    Demo,
}

/// Plain-value settings the runtime console API supplies. Never a
/// `cvar_t *`; cvars/commands/console remain 8.1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientSettings {
    pub rate: i32,
    pub snaps: i32,
    pub max_packets: i32,
    pub packet_dup: i32,
    pub timeout_ms: i32,
    pub pure: bool,
    pub userinfo: Vec<u8>,
}

impl Default for ClientSettings {
    fn default() -> Self {
        Self {
            rate: 25_000,
            snaps: 20,
            max_packets: 30,
            packet_dup: 1,
            timeout_ms: 60_000,
            pure: true,
            userinfo: Vec::new(),
        }
    }
}

/// One server-browser entry. Identity and spelling come from transport
/// endpoint facts; retained `cl_ui.c` (8.1) reads these through
/// `runtime::ClientHost`, never through `net_ip.c`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserEntry {
    pub endpoint: EndpointFacts,
    pub hostname: Vec<u8>,
    pub mapname: Vec<u8>,
    pub clients: i32,
    pub max_clients: i32,
    pub ping_ms: i32,
    pub favorite: bool,
    pub local: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowserList {
    Local,
    Global,
    Favorites,
}

/// Download state for one referenced pak.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum DownloadState {
    #[default]
    Idle,
    Requested {
        name: Vec<u8>,
    },
    Receiving {
        name: Vec<u8>,
        received: u32,
        total: u32,
    },
    Refused {
        name: Vec<u8>,
        reason: Vec<u8>,
    },
    Complete {
        name: Vec<u8>,
    },
}

/// Demo record/playback state. Demo playback is a client input source,
/// not a transport adapter.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum DemoState {
    #[default]
    None,
    Recording {
        name: Vec<u8>,
    },
    Playing {
        name: Vec<u8>,
        time_ms: i32,
    },
    Timedemo {
        name: Vec<u8>,
        frames: u32,
    },
}

/// One usercmd as domain state. Wire encoding is `netcode`'s; movement
/// meaning is the cgame guest's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UserCmd {
    pub server_time_ms: i32,
    pub angles: [i32; 3],
    pub buttons: u32,
    pub weapon: u8,
    pub forward: i8,
    pub right: i8,
    pub up: i8,
}

/// Key/button and binding state needed by input. Console key editing
/// remains 8.1; this is the gameplay input surface only.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InputState {
    pub buttons: u32,
    pub view_angles: [f32; 3],
    pub mouse_dx: i32,
    pub mouse_dy: i32,
}

/// Snapshot ring summary the host and cgame trap route read. Entity and
/// player payloads stay guest/protocol views, not mirrored C structs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SnapshotSummary {
    pub server_time_ms: i32,
    pub message_num: i32,
    pub delta_num: i32,
    pub valid: bool,
}

/// Outcome of a domain step. `Unimplemented` names the M6 slice that
/// fills the body; it must never reach the product flip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Done,
    Unimplemented(&'static str),
}

/// One ordered effect a domain step asks the host to perform. M6.1
/// acceptance compares datagrams, console lines, refusal wording, and
/// state transitions in order, so effects are values, not side
/// channels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    Send {
        to: Destination,
        bytes: Vec<u8>,
    },
    Console {
        line: Vec<u8>,
        developer: bool,
    },
    /// Captured command output routed to a seat, packet, or console.
    RedirectOutput {
        target: RedirectTarget,
        bytes: Vec<u8>,
    },
    Error {
        reason: Vec<u8>,
    },
}

/// Where captured command output belongs. Client redirect is the
/// punch item: output goes to that seat, not the console.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RedirectTarget {
    None,
    Packet(EndpointId),
    Client(i32),
}

/// Ordered effects plus the step outcome.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Effects {
    pub effects: Vec<Effect>,
    pub step: Option<Step>,
}

impl Effects {
    pub fn unimplemented(slice: &'static str) -> Self {
        Self {
            effects: Vec::new(),
            step: Some(Step::Unimplemented(slice)),
        }
    }
}

/// Pure/download/pak identity facts M6.1 judges from. Names and
/// checksums are separate fields; the PakChecksums mismatch is fixed
/// by feeding names here, never checksum numbers as names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PakFacts {
    pub referenced_names: Vec<Vec<u8>>,
    pub referenced_checksums: Vec<u8>,
    pub base_dir: Vec<u8>,
    pub base_paks: i32,
    pub mission_dir: Option<Vec<u8>>,
    pub mission_paks: i32,
    pub current_game_dir: Vec<u8>,
}

/// Client domain core. M6 fills bodies behind these signatures;
/// executors flag signature defects with evidence instead of contorting.
#[derive(Clone, Debug, Default)]
pub struct ClientCore {
    pub state: SessionState,
    pub settings: ClientSettings,
    pub server: Option<EndpointId>,
    pub challenge: i32,
    pub qport: i32,
    pub configstrings: Vec<Vec<u8>>,
    pub reliable_out: Vec<Vec<u8>>,
    pub reliable_in_sequence: i32,
    pub download: DownloadState,
    pub demo: DemoState,
    pub browser: Vec<BrowserEntry>,
    pub input: InputState,
    pub snapshots: Vec<SnapshotSummary>,
    pub last_packet_ms: i32,
    pub server_time_ms: i32,
}

impl ClientCore {
    pub fn new(settings: ClientSettings) -> Self {
        Self {
            settings,
            ..Self::default()
        }
    }

    /// M6.1: challenge/connect/disconnect/reconnect, resend, timeout,
    /// connectionless packets, browser, ping/status, MOTD, authorize,
    /// rcon, pure/download facts, client-redirect disposition, and
    /// packet-external pak facts.
    pub fn connect(&mut self, _server: EndpointId, _now_ms: i32) -> Effects {
        Effects::unimplemented("M6.1 connection and session")
    }

    pub fn disconnect(&mut self, _reason: &[u8]) -> Effects {
        Effects::unimplemented("M6.1 connection and session")
    }

    /// M6.2: snapshot delta parse, areamask, configstrings, server
    /// commands, gamestate, pure checks, download state, demo
    /// record/playback, timedemo.
    pub fn accept_gamestate(&mut self, _message: &[u8], _paks: &PakFacts) -> Effects {
        Effects::unimplemented("M6.2 snapshots, gamestate, downloads, demo")
    }

    pub fn accept_snapshot(&mut self, _message: &[u8]) -> Effects {
        Effects::unimplemented("M6.2 snapshots, gamestate, downloads, demo")
    }

    /// M6.3: key/button state, bindings, mouse/joystick intake, view
    /// angles, command creation, packet writing, packetdup/rate,
    /// reliable piggybacking, prediction timing inputs. The cbot
    /// injection point is preserved here: an injected usercmd enters
    /// through `inject_usercmd`, never through a second transport.
    pub fn make_usercmd(&mut self, _now_ms: i32) -> Result<UserCmd, Step> {
        Err(Step::Unimplemented("M6.3 input and usercmd path"))
    }

    pub fn inject_usercmd(&mut self, _cmd: UserCmd) -> Step {
        Step::Unimplemented("M6.3 input and usercmd path")
    }

    /// Server-browser read surface for retained UI (8.1).
    pub fn browser_entries(&self, list: BrowserList) -> Vec<&BrowserEntry> {
        self.browser
            .iter()
            .filter(|entry| match list {
                BrowserList::Local => entry.local,
                BrowserList::Global => !entry.local,
                BrowserList::Favorites => entry.favorite,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaffold_defaults_are_disconnected() {
        let core = ClientCore::default();
        assert_eq!(core.state, SessionState::Disconnected);
        assert_eq!(core.settings.rate, 25_000);
    }
}
