//! The QVM runtime, called by `engine/code/qcommon/vm_rust.c`.
//!
//! Every function returns before C does anything that can `longjmp`: traps
//! and faults are return values. Types and codes mirror `vm_rust.h`.
use alloc::boxed::Box;
use core::mem::{MaybeUninit, offset_of};

use abi::{VMMAIN_ARGS, Word};
use qvm::{Activation, Exit, Fault, GuestMemory, LoadError, Opcode, Program};

/// `idt3_vm_exit_t`
#[repr(C)]
pub struct VmExit {
    /// Trap: guest address of the arguments. Return: the result.
    /// Fault: the opcode, or the bottom operand slot.
    value: u32,
    /// Trap: top of the stack for nested calls. Fault: operand height.
    extra: u32,
    /// Counted-mode deltas for this run segment (stress-rail
    /// S4 gated VM perf series); zero when uncounted.
    instructions: u64,
    traps: u64,
}

// Asserted in vm_rust.h as well.
const _: () = assert!(size_of::<Activation>() == 1056 && align_of::<Activation>() == 8);
const _: () = assert!(size_of::<VmExit>() == 24 && offset_of!(VmExit, extra) == 4);

// `IDT3_VM_*` in vm_rust.h
const TRAP: i32 = 0;
const RETURN: i32 = 1;
const DIVIDE_BY_ZERO: i32 = 2;
const BAD_TARGET: i32 = 3;
const NOT_AN_INSTRUCTION: i32 = 4;
const BLOCK_COPY: i32 = 5;
const PROGRAM_STACK: i32 = 6;
const UNBALANCED: i32 = 7;

fn report(result: Result<Exit, Fault>) -> (i32, VmExit) {
    let (kind, value, extra) = match result {
        Ok(Exit::Trap { args, stack_top }) => (TRAP, args, stack_top),
        Ok(Exit::Return(word)) => (RETURN, word.as_u32(), 0),
        Err(Fault::DivideByZero(op)) => (DIVIDE_BY_ZERO, op as u32, 0),
        Err(Fault::Target(op)) => (BAD_TARGET, op as u32, 0),
        Err(Fault::NotAnInstruction) => (NOT_AN_INSTRUCTION, 0, 0),
        Err(Fault::BlockCopy) => (BLOCK_COPY, Opcode::BlockCopy as u32, 0),
        Err(Fault::ProgramStack) => (PROGRAM_STACK, 0, 0),
        Err(Fault::Unbalanced { bottom, height }) => (UNBALANCED, bottom, height.into()),
    };
    (
        kind,
        VmExit {
            value,
            extra,
            instructions: 0,
            traps: 0,
        },
    )
}

/// Verifies and decodes a code segment. Null if it is refused; then `error`
/// holds the kind (0 truncated, 1 unknown opcode, 2 branch target) and the
/// instruction index.
///
/// # Safety
/// `code` is readable for `len` bytes and `error` writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_vm_load(
    code: *const u8,
    len: usize,
    instructions: u32,
    error: *mut VmExit,
) -> *mut Program {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_VM_LOAD);
    let code = unsafe { core::slice::from_raw_parts(code, len) };
    let (value, extra) = match Program::load(code, instructions) {
        Ok(program) => return Box::into_raw(Box::new(program)),
        Err(LoadError::Truncated { at }) => (0, at),
        Err(LoadError::UnknownOpcode { at, .. }) => (1, at),
        Err(LoadError::BranchTarget { at, .. }) => (2, at),
    };
    unsafe {
            error.write(VmExit {
                value,
                extra,
                instructions: 0,
                traps: 0,
            })
        };
    core::ptr::null_mut()
}

/// # Safety
/// `program` comes from `idt3_rs_vm_load`, is freed once, and no activation
/// of it is resumed afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_vm_free(program: *mut Program) {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_VM_FREE);
    drop(unsafe { Box::from_raw(program) });
}

/// Sets up a `vmMain` call in `activation`, the caller's storage. Returns
/// `TRAP` (0) if it can run, else a fault.
///
/// # Safety
/// `data` is the guest's whole allocation, `args` has `VMMAIN_ARGS` words.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_vm_enter(
    activation: *mut MaybeUninit<Activation>,
    data: *mut u8,
    len: usize,
    stack_top: u32,
    args: *const [Word; VMMAIN_ARGS],
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_VM_ENTER);
    let data = unsafe { core::slice::from_raw_parts_mut(data, len) };
    let Some(mut memory) = GuestMemory::new(data) else {
        return PROGRAM_STACK;
    };
    match Activation::enter(&mut memory, stack_top, unsafe { &*args }) {
        Ok(ready) => {
            unsafe { (*activation).write(ready) };
            0
        }
        Err(fault) => report(Err(fault)).0,
    }
}

/// Runs the guest until it traps, returns, or faults. `answer` is the
/// result of the trap it last stopped at, null on the first run.
/// `counted` nonzero runs the counting interpreter loop and
/// reports this segment's instruction/trap deltas in `exit`
/// (stress-rail S4 gated VM perf series; gate off is the
/// uncounted loop, no per-instruction cost).
///
/// tools/profile.py counts dispatched instructions in this function, so the
/// loop has to stay inlined here.
///
/// # Safety
/// `activation` was set up by `idt3_rs_vm_enter`; `data` as there.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_vm_run(
    program: *const Program,
    activation: *mut Activation,
    data: *mut u8,
    len: usize,
    answer: *const Word,
    counted: i32,
    exit: *mut VmExit,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_VM_RUN);
    let (program, activation) = unsafe { (&*program, &mut *activation) };
    let data = unsafe { core::slice::from_raw_parts_mut(data, len) };
    let Some(mut memory) = GuestMemory::new(data) else {
        return PROGRAM_STACK;
    };
    let answered = match unsafe { answer.as_ref() } {
        Some(&result) => activation.answer(&memory, result),
        None => Ok(()),
    };
    let before = activation.counters();
    let (kind, mut details) = report(answered.and_then(|()| {
        if counted != 0 {
            activation.run_counted(program, &mut memory)
        } else {
            activation.run(program, &mut memory)
        }
    }));
    if counted != 0 {
        let after = activation.counters();
        details.instructions = after.0 - before.0;
        details.traps = after.1 - before.1;
    }
    unsafe { exit.write(details) };
    kind
}
