//! Test instrumentation boundary.
//!
//! Everything the harness adds to a running engine crosses here:
//! observers (the match ledger, the demo state ledger, the guest
//! call transcripts) and controls (the virtual clock, the
//! loopback network schedule, fault injection). The composition
//! and guest services call [`Instrument`] methods at their
//! existing boundaries and never reach into harness state.
//!
//! [`Instruments`] is the concrete type for this build. With the
//! `harness` feature it is [`crate::harness::Harness`]; without
//! it, it is [`Off`], whose methods are the trait's no-op
//! defaults, so the product build compiles every call down to
//! nothing and carries no harness code.

use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;

use runtime::ClientCore;
use runtime::bots::dispatch::BotDispatch;
use runtime::engine::server::{HarnessTick, VmExport};
use runtime::guest::{GuestAccess, Trap};

use crate::settings::Settings;

/// Loopback socket of the client reader (`NS_CLIENT`).
pub const NS_CLIENT: i32 = 0;
/// Loopback socket of the server reader (`NS_SERVER`).
pub const NS_SERVER: i32 = 1;

/// Which guest a hook is about.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Guest {
    Game,
    Cgame,
    Ui,
}

/// A file the instrumentation wants written: the first chunk
/// truncates, later chunks append.
pub struct FileChunk {
    pub path: String,
    pub text: String,
    pub first: bool,
}

/// Output collected since the last drain, files before lines so
/// a runner stopping on a DONE line already holds the file.
#[derive(Default)]
pub struct Drained {
    pub files: Vec<FileChunk>,
    pub lines: Vec<String>,
}

/// Instrumentation hooks and controls. Every method defaults to
/// what the product does with no instrumentation.
pub trait Instrument: Default {
    /// Whether this build carries instrumentation.
    const ON: bool;

    // ----- configuration -----

    /// One setting recorded by `set`.
    fn setting(&mut self, _name: &str, _value: &str) {}
    /// Startup settings are in: latch the clock and the
    /// transcript. Runs once, before the first guest loads.
    fn configure(&mut self, _settings: &Settings) {}
    /// Latch the match ledger from settings on first use.
    fn configure_match(&mut self, _settings: &Settings) {}
    /// Latch the network schedule from settings on first
    /// loopback traffic. Returns an error line to log.
    fn configure_net(&mut self, _settings: &Settings, _real_now_ms: u32) -> Option<String> {
        None
    }

    // ----- clock -----

    /// Whether the virtual clock replaces frame time.
    fn clock_active(&self) -> bool {
        false
    }
    /// The virtual clock reading, advanced one step first when
    /// `advance`; `None` when no virtual clock runs.
    fn clock(&mut self, _advance: bool) -> Option<i32> {
        None
    }

    // ----- loopback network schedule -----

    /// One loopback datagram sent on `sock`. Returns false when
    /// the schedule holds or drops it.
    fn loopback_send(
        &mut self,
        _settings: &Settings,
        _sock: i32,
        _packet: &[u8],
        _now: i32,
    ) -> bool {
        true
    }
    /// A held datagram due for `sock`'s reader, ahead of the
    /// bypass queue.
    fn loopback_due(&mut self, _sock: i32, _now: i32) -> Option<Vec<u8>> {
        None
    }
    /// The "old" network fault: the server rewinds the
    /// receiving sequence for a held client packet.
    fn rewinds_held_sequence(&self) -> bool {
        false
    }

    // ----- client observation -----

    /// Client network and snapshot state after a packet or
    /// frame, for the ledger tick.
    fn observe_client(&mut self, _core: &ClientCore) {}
    /// Demo playback reached a snapshot. Returns the ledger
    /// frame number when a state sample (and screenshot) is
    /// due.
    fn demo_snapshot(&mut self, _core: &ClientCore, _first: bool) -> Option<u32> {
        None
    }

    // ----- output -----

    fn drain(&mut self, _out: &mut Drained) {}
    fn flush_transcript(&mut self) {}

    // ----- guest boundaries -----

    fn guest_load(
        &mut self,
        _guest: Guest,
        _memory: &[u8],
        _restart: bool,
        _code_len: i32,
        _stack: i32,
    ) {
    }
    fn guest_free(&mut self, _guest: Guest) {}
    fn ui_call(
        &mut self,
        _after: bool,
        _export: (i32, [i32; 3], usize),
        _memory: &[u8],
        _value: i32,
    ) {
    }
    fn cgame_call(
        &mut self,
        _after: bool,
        _export: (i32, [i32; 3], usize),
        _memory: &[u8],
        _value: i32,
    ) {
    }
    fn game_call(
        &mut self,
        _after: bool,
        _call: VmExport,
        _depth: usize,
        _memory: &[u8],
        _value: i32,
    ) {
    }
    fn trap(&mut self, _guest: Guest, _trap: &Trap, _memory: &[u8]) {}
    fn trap_answered(&mut self, _guest: Guest, _trap: &Trap, _memory: &[u8], _value: i32) {}
    /// A cgame trap answered, for the match and demo ledgers
    /// (sound and handle registration).
    fn cgame_trap_answered(&mut self, _trap: &Trap, _guest: &dyn GuestAccess, _value: i32) {}

    // ----- server boundaries -----

    /// A game trap answered (`Harness_MatchGameTrap`),
    /// including the bot goal lines and the goal-spoil fault.
    fn game_trap(
        &mut self,
        _trap: &Trap,
        _ret: i32,
        _guest: &dyn GuestAccess,
        _bots: &mut BotDispatch,
    ) {
    }
    /// One usercmd about to be thought; faults mutate it.
    fn usercmd(&mut self, _seat: usize, _loopback: bool, _cmd: &mut runtime::server::UserCmd) {}
    /// Which bot seat the entity fault spoils this tick.
    fn entity_fault(&mut self, _bots_in_play: &[usize]) -> Option<usize> {
        None
    }
    /// One finished server tick. Returns the network fault to
    /// apply to the loopback seat and its value.
    fn tick(&mut self, _tick: &HarnessTick) -> (i32, i32) {
        (0, 0)
    }
}

/// No instrumentation: the product build.
#[derive(Default)]
pub struct Off;

impl Instrument for Off {
    const ON: bool = false;
}

/// This build's instrumentation.
#[cfg(feature = "harness")]
pub type Instruments = crate::harness::Harness;
/// This build's instrumentation.
#[cfg(not(feature = "harness"))]
pub type Instruments = Off;

/// One instrumentation set shared by the composition, the guest
/// services, and the server engine.
pub type Shared = Rc<RefCell<Instruments>>;

pub fn shared() -> Shared {
    Rc::new(RefCell::new(Instruments::default()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_is_zero_sized_and_inert() {
        assert_eq!(core::mem::size_of::<Off>(), 0);
        let mut off = Off;
        const { assert!(!Off::ON) };
        assert_eq!(off.clock(true), None);
        assert!(off.loopback_send(&Settings::default(), 0, &[1, 2, 3], 0));
        assert_eq!(off.loopback_due(0, 0), None);
        let mut drained = Drained::default();
        off.drain(&mut drained);
        assert!(drained.files.is_empty() && drained.lines.is_empty());
    }
}
