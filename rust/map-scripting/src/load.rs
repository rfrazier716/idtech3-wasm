//! Load-time compilation and validation.
//!
//! [`crate::MapScripting::load`] resolves every name once (actions,
//! aliases, events, registers, sequences, labels, groups), checks every
//! argument against its schema and every constant against its register
//! bounds, and lays the result out as dense tables. Nothing is looked
//! up by name after load.
//!
//! # Policies
//!
//! Each finding is a [`LoadDiagnostic`] with a [`Severity`]:
//!
//! - **Errors** make the map unrunnable as authored: an unknown action
//!   or event, a missing required argument, a value of the wrong kind or
//!   out of range, an unknown register or label, a backward branch, a
//!   handler naming an unknown sequence, a requires-version the game
//!   does not accept, a limit exceeded.
//! - **Warnings** load unchanged: a deprecated alias, an argument the
//!   schema does not name, a `targetname` group nothing is in (stock
//!   fires nothing for it), a zero-delay self or mutual emit cycle (the
//!   recursion cap will cut it at run time).
//!
//! Under [`LoadPolicy::Strict`] any error fails the load. Under
//! [`LoadPolicy::Lenient`] an error drops the smallest unit that
//! contains it (a whole sequence, a whole handler, a whole register
//! declaration; never a single step, which would silently change what
//! the sequence does), handlers naming a dropped sequence are dropped
//! with it, and the map loads with what is left. Either way the report
//! lists every finding in source order.
//!
//! Lenient dropping applies to findings load itself makes. A companion
//! document whose shape is wrong (a mistyped step key, a missing
//! required key) is refused whole by
//! [`crate::AuthoredScript::add_companion`] under either policy,
//! before load sees it: shape is the file's grammar, and guessing
//! which sequence a malformed step belonged to would invent logic the
//! mapper did not write.

use alloc::string::String;
use alloc::vec::Vec;

use crate::authored::Origin;

/// How errors in map data are handled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadPolicy {
    Strict,
    Lenient,
}

/// Capacity and work bounds, all explicit, chosen by the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuntimeLimits {
    /// Deepest synchronous emit chain (an emit inside a sequence an
    /// emit started counts one deeper). Past it the emit is dropped and
    /// reported; stock recursed until the stack overflowed.
    pub max_recursion_depth: u8,
    /// Most handlers one top-level emit may start, nested ones
    /// included, so a wide fan-out cannot go exponential under the
    /// depth cap.
    pub max_dispatch_per_emit: u16,
    /// Most work one [`crate::MapScripting::tick`] runs across every
    /// cursor, counting sequence steps and dispatch visits that
    /// start nothing (a recipient with no handler for the event, a
    /// handler checked and passed over, a handler turned away at a
    /// cap); the
    /// rest continue next tick in the same order, and a fan-out cut
    /// by the budget reports `step_capped` and drops its remainder.
    pub max_steps_per_tick: u32,
    /// Most work the sequences one top-level emit starts may run
    /// before they yield to the tick, counting steps and
    /// nothing-started dispatch visits the same way.
    pub max_steps_per_emit: u32,
    /// Most cursors alive at once; a start past it is dropped and
    /// reported.
    pub max_active: u16,
    pub max_sequences: u16,
    /// Steps across every sequence.
    pub max_steps: u32,
    pub max_registers: u16,
    /// Most kept handlers across every entity and the map-global
    /// table (a named binding to a group counts once per member).
    pub max_bindings: u32,
    pub max_groups: u32,
    /// Bytes across every copied label and name.
    pub max_string_bytes: u32,
}

impl RuntimeLimits {
    /// Generous bounds for stock-sized maps.
    pub const DEFAULT: RuntimeLimits = RuntimeLimits {
        max_recursion_depth: 16,
        max_dispatch_per_emit: 1024,
        max_steps_per_tick: 4096,
        max_steps_per_emit: 1024,
        // One cursor per stock entity slot (`MAX_GENTITIES`): a
        // start past the cap is dropped, so the default should not
        // be the thing that drops a stock-sized map's handlers.
        max_active: 1024,
        max_sequences: 1024,
        max_steps: 16_384,
        max_registers: 256,
        max_bindings: 4096,
        max_groups: 4096,
        max_string_bytes: 256 << 10,
    };
}

impl Default for RuntimeLimits {
    fn default() -> Self {
        Self::DEFAULT
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Warning,
    Error,
}

/// What was found.
#[derive(Clone, Debug, PartialEq)]
pub enum DiagnosticKind {
    Json(crate::json::JsonError),
    UnknownFormat,
    /// A companion value of the wrong JSON type or a missing key.
    Shape(&'static str),
    NotUtf8,
    VersionRejected {
        map: crate::SchemaVersion,
        game: crate::SchemaVersion,
    },
    UnknownAction,
    DeprecatedAlias {
        since: crate::SchemaVersion,
    },
    UnknownEvent,
    UnknownParam,
    MissingParam(&'static str),
    WrongKind(&'static str),
    OutOfRange(&'static str),
    UnknownRegister,
    DuplicateRegister,
    /// A register op or predicate the register's kind does not have,
    /// a bit index past 31, or a constant outside its bounds.
    BadRegisterOp,
    UnknownLabel,
    DuplicateLabel,
    BackwardBranch,
    UnknownSequence,
    DuplicateSequence,
    UnknownEntityName,
    /// A `targetname` group no entity is in.
    EmptyGroup,
    /// Handlers that emit to each other with no wait between; the
    /// names of the sequences in the cycle, in load order.
    ZeroDelayCycle(Vec<String>),
    /// A map-global handler runs a sequence with entity-scope
    /// register steps: with no subject entity those steps do
    /// nothing and their guards read false.
    EntityRegisterWithoutSubject,
    NegativeWait,
    LimitExceeded(&'static str),
}

#[derive(Clone, Debug, PartialEq)]
pub struct LoadDiagnostic {
    pub severity: Severity,
    pub origin: Origin,
    pub kind: DiagnosticKind,
}

/// Every finding, in source order, and what Lenient dropped.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct LoadReport {
    pub diagnostics: Vec<LoadDiagnostic>,
    pub dropped_sequences: u32,
    pub dropped_handlers: u32,
    pub dropped_registers: u32,
}

impl LoadReport {
    pub fn errors(&self) -> impl Iterator<Item = &LoadDiagnostic> {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Error)
    }

    pub fn warnings(&self) -> impl Iterator<Item = &LoadDiagnostic> {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Warning)
    }
}

/// A load that produced no runnable map.
#[derive(Clone, Debug, PartialEq)]
pub enum LoadError {
    /// Strict policy and at least one error; the full report.
    Rejected(LoadReport),
}
