//! The compiled form: dense ids, flat step and parameter pools, and
//! register storage. Built by load, read by the runtime; no names are
//! compared after load.

use alloc::vec::Vec;

use crate::authored::{OnBusy, Pred, RegOp, RegisterKind};
use crate::registry::{ActionId, EventId};

/// A `targetname` group, dense from 0 in first-mention order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GroupId(pub u32);

/// A span in the map's string pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StrId {
    pub start: u32,
    pub len: u32,
}

/// A compiled sequence, dense from 0 in source order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SequenceId(pub u16);

/// A register, dense from 0 per scope in declaration order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RegId {
    pub entity_scope: bool,
    pub index: u16,
}

/// A span in the parameter pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParamSlice {
    pub start: u32,
    pub len: u16,
}

/// Where an emit goes, resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Subject,
    Activator,
    /// The subject's `target` group.
    Targets,
    Group(GroupId),
    Global,
}

/// One compiled step. Labels are gone; branch targets are step
/// indexes inside the same sequence, always forward.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StepOp {
    Call(ActionId, ParamSlice),
    WaitMs(i32),
    WaitRange {
        min_ms: i32,
        max_ms: i32,
    },
    WaitStock {
        wait_s: f32,
        random_s: f32,
    },
    Emit {
        target: Target,
        event: EventId,
        pick_one: bool,
    },
    Reg {
        reg: RegId,
        op: RegOp,
    },
    /// On failure: `Some(step)` skips there, `None` aborts.
    Guard {
        reg: RegId,
        pred: Pred,
        on_fail: Option<u16>,
    },
    BranchIf {
        reg: RegId,
        pred: Pred,
        to: u16,
    },
    WaitWhile {
        reg: RegId,
        pred: Pred,
    },
    Halt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompiledSequence {
    pub name: StrId,
    pub first_step: u32,
    pub len: u16,
    pub on_busy: OnBusy,
}

/// Copied names and labels, one buffer.
#[derive(Clone, Debug, Default)]
pub struct StringPool {
    pub(crate) bytes: Vec<u8>,
}

impl StringPool {
    pub fn get(&self, id: StrId) -> &[u8] {
        &self.bytes[id.start as usize..(id.start + id.len) as usize]
    }
}

/// One register's declaration, compiled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegisterInfo {
    pub name: StrId,
    pub kind: RegisterKind,
    pub initial: i32,
}

/// Applies `op` to `value` under `kind`: `Set` stores (load proved the
/// constant in bounds), `Add` saturates at the bounds (no wrap, no
/// overflow), bit ops touch one bit of 32 (load proved the index).
pub fn apply_reg_op(kind: RegisterKind, value: i32, op: RegOp) -> i32 {
    match (kind, op) {
        (RegisterKind::Int { min, max }, RegOp::Set(v)) => v.clamp(min, max),
        (RegisterKind::Int { min, max }, RegOp::Add(v)) => value.saturating_add(v).clamp(min, max),
        (RegisterKind::Bits, RegOp::Set(v)) => v,
        (RegisterKind::Bits, RegOp::SetBit(b)) if b < 32 => value | (1i32 << b),
        (RegisterKind::Bits, RegOp::ClearBit(b)) if b < 32 => value & !(1i32 << b),
        // Load refuses mismatched ops; a direct caller gets the value
        // unchanged rather than a panic.
        _ => value,
    }
}

/// Tests `value` against `pred`.
pub fn test_pred(value: i32, pred: Pred) -> bool {
    match pred {
        Pred::Eq(v) => value == v,
        Pred::Ne(v) => value != v,
        Pred::Lt(v) => value < v,
        Pred::Le(v) => value <= v,
        Pred::Gt(v) => value > v,
        Pred::Ge(v) => value >= v,
        Pred::BitSet(b) => b < 32 && value & (1i32 << b) != 0,
        Pred::BitClear(b) => b >= 32 || value & (1i32 << b) == 0,
    }
}
