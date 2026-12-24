//! The real game module behind [`Game`]: owns the loaded QVM
//! ([`qvm::Module`]) and drives activations, suspending on
//! every trap into [`TrapSink`] dispatch.
//!
//! Activation stack: one [`Activation`] per nested game call,
//! kept in a local stack inside [`Game::call`]. The outer
//! activation suspends at `Exit::Trap { args, stack_top }`;
//! trap words are read from guest memory at `args` (number
//! first, then arguments, as the C switch reads `args[0..]`).
//! A [`TrapStep::Nested`] enters a fresh activation with
//! `stack_top` from the suspended trap, so the nested call's
//! program stack sits below the outer frame, exactly as
//! `VM_Call` recursion lays it out; its traps dispatch to the
//! same sink. On nested return, [`TrapSink::nested_done`]
//! finishes the suspended trap and its answer resumes the
//! outer activation (`Activation::answer`). A fault at any
//! depth drops the whole stack: no cleanup, guest memory
//! keeps whatever the game wrote, as C's longjmp left it.
//!
//! `GAME_CLIENT_CONNECT`'s answer is a guest string pointer or
//! NULL (g_public.h:405): nonzero reads the denial text from
//! guest memory before returning [`GameAnswer::Refused`].
//! `GAME_CONSOLE_COMMAND`'s answer is its claimed verdict.
//! Every other call answers [`GameAnswer::Done`].

use qvm::{Activation, Module, ModuleError};

use super::game::{Game, GameAnswer, GameCall, TrapSink};
use crate::output::Fault;

/// The game QVM, owned by the host from spawn (M3.10) to
/// shutdown. Loading is separate from construction so spawn
/// sequencing decides when the image is read.
pub struct QvmGame {
    module: Module,
}

/// One suspended or running activation on the call stack.
/// `pending` is the trap awaiting a nested call, with the
/// stack top the nested activation entered below.
#[allow(dead_code)] // scaffold: read by the fill drive loop
struct Frame {
    activation: Activation,
    call: GameCall,
}

#[allow(dead_code)] // scaffold: words/drive land in the fill
impl QvmGame {
    /// Loads a game module image (`vm/qagame.qvm` bytes, read
    /// by the caller through the FS services at spawn).
    pub fn load(image: &[u8]) -> Result<Self, ModuleError> {
        Ok(QvmGame {
            module: Module::load(image)?,
        })
    }

    /// Map-restart reload (`VM_Restart`): data re-initialized
    /// in the same allocation, or refused.
    pub fn restart(&mut self, image: &[u8]) -> Result<(), ModuleError> {
        self.module.restart(image)
    }

    /// Guest allocation bytes, for the harness guest hash and
    /// the dry run's sector assertion.
    pub fn guest_data(&self) -> &[u8] {
        self.module.data()
    }

    pub fn memory_size(&self) -> u32 {
        self.module.memory_size()
    }

    /// vmMain argument words for a call, in C's order
    /// (`VM_Call(gvm, GAME_INIT, sv.time, Com_Milliseconds(),
    /// restart)`, sv_game.c:904, and siblings).
    fn words(_call: GameCall) -> [abi::Word; abi::VMMAIN_ARGS] {
        todo!("M3.7 fill: vmMain argument marshaling")
    }

    /// Drives the activation stack until the outermost call
    /// returns or faults.
    fn drive(&mut self, _sink: &mut dyn TrapSink, _first: Frame) -> Result<GameAnswer, Fault> {
        todo!("M3.7 fill: activation stack, trap suspension, nested calls")
    }
}

impl Game for QvmGame {
    fn call(&mut self, _sink: &mut dyn TrapSink, _call: GameCall) -> Result<GameAnswer, Fault> {
        todo!("M3.7 fill: enter activation at memory_size, drive")
    }
}

/// Denial text buffer bound: C reads the guest string as-is;
/// the copy is capped by guest size in `GuestAccess::string`.
#[allow(dead_code)] // scaffold
pub const DENIAL_LIMIT: usize = 1024;

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "M3.7 fill: QVM game ownership"]
    fn nested_activation_runs_below_suspended_trap() {
        todo!("M3.7: drop-inside-trap stack layout, outer resumes with answer")
    }

    #[test]
    #[ignore = "M3.7 fill: QVM game ownership"]
    fn error_at_any_depth_unwinds_every_activation() {
        todo!("M3.7: G_ERROR nested is Fault::Drop, guest reusable after")
    }

    #[test]
    #[ignore = "M3.7 fill: QVM game ownership"]
    fn connect_refusal_reads_guest_denial_text() {
        todo!("M3.7: nonzero return is a guest string pointer")
    }
}
