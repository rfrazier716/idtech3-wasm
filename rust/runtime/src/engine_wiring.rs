//! E4.3 wiring: settle EngineStep legs against live subsystems,
//! route guest hosts through VmRegistry, tab completion with
//! E4.2 listing candidates, and zone/hunk token-to-owned table.
//! Beside C bodies until host entry flip; common.c/vm.c/vm_rust.c
//! delete then, not now (product entry is Emscripten main loop,
//! C callers still take synchronous pointers/handles).
use crate::completion::{CompletionCandidates, CompletionOutcome, CompletionRegistry, complete};
use crate::console::Console;
use crate::engine_step::*;
#[cfg(feature = "legacy-qvm")]
use crate::vm_lifecycle::{VmCall, VmCreateError, VmHandle, VmRegistry};
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

/// Live subsystem settlement. Each leg is offered in order; a
/// fault returned stops settlement and becomes a fault value
/// (no longjmp crosses a Rust frame: the leg already returned).
pub trait Subsystems {
    fn settle(&mut self, leg: &StepLeg) -> Result<(), EngineFault> {
        let _ = leg;
        Ok(())
    }
    fn settle_recovery(&mut self, step: &RecoveryStep) -> Result<(), EngineFault> {
        let _ = step;
        Ok(())
    }
}
impl Subsystems for () {}
impl<F: FnMut(&StepLeg) -> Result<(), EngineFault>> Subsystems for F {
    fn settle(&mut self, leg: &StepLeg) -> Result<(), EngineFault> {
        self(leg)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WiringOutcome {
    pub settled: Vec<StepLeg>,
    pub fault: Option<FaultAction>,
    pub phase: EnginePhase,
    pub msec: i32,
}

/// Token table: zone/hunk tokens own their bytes. C pointer
/// callers move onto ids at entry flip; beside product the
/// table proves ownership, double-free refusal, free-by-tag.
#[derive(Default)]
pub struct ArenaTokens {
    zone: BTreeMap<u64, (ZoneAlloc, Vec<u8>)>,
    hunk: BTreeMap<u64, Vec<u8>>,
    next_hunk: u64,
}
impl ArenaTokens {
    pub fn zone_alloc(
        &mut self,
        arena: &mut ArenaPolicy,
        size: usize,
        tag: AllocTag,
    ) -> Result<u64, EngineFault> {
        let a = arena.zone_alloc(size, tag)?;
        self.zone.insert(a.id, (a, alloc::vec![0u8; size]));
        Ok(a.id)
    }
    pub fn zone_bytes_mut(&mut self, id: u64) -> Option<&mut [u8]> {
        self.zone.get_mut(&id).map(|(_, b)| b.as_mut_slice())
    }
    pub fn zone_free(&mut self, arena: &mut ArenaPolicy, id: u64) -> Result<(), EngineFault> {
        match self.zone.remove(&id) {
            Some((a, _)) => arena.zone_free(a),
            None => Err(EngineFault::fatal("Z_Free: freed a freed pointer")),
        }
    }
    pub fn zone_free_tags(&mut self, arena: &mut ArenaPolicy, tag: AllocTag) -> usize {
        let ids: Vec<u64> = self
            .zone
            .iter()
            .filter(|(_, (a, _))| a.tag == tag)
            .map(|(id, _)| *id)
            .collect();
        let n = ids.len();
        for id in ids {
            let _ = self.zone_free(arena, id);
        }
        n
    }
    pub fn hunk_alloc(
        &mut self,
        arena: &mut ArenaPolicy,
        size: usize,
        pref: HunkPreference,
    ) -> Result<u64, EngineFault> {
        arena.hunk_alloc(size, pref)?;
        self.next_hunk += 1;
        self.hunk.insert(self.next_hunk, alloc::vec![0u8; size]);
        Ok(self.next_hunk)
    }
    pub fn hunk_clear(&mut self, arena: &mut ArenaPolicy) {
        arena.hunk_clear();
        self.hunk.clear();
    }
    pub fn live_zone_bytes(&self) -> usize {
        self.zone.values().map(|(_, b)| b.len()).sum()
    }
}

/// File candidates from an E4.2 storage listing: bytewise
/// exact-case names under `dir` ending `ext`, names only.
pub fn listing_candidates(listing: &[String], dir: &str, ext: &str) -> Vec<String> {
    let mut out: Vec<String> = listing
        .iter()
        .filter_map(|p| p.strip_prefix(dir))
        .filter(|n| !n.contains('/') && (ext.is_empty() || n.ends_with(ext)))
        .map(String::from)
        .collect();
    out.sort();
    out
}

pub struct EngineWiring {
    step: EngineStep,
    /// QVM guest registry; absent without legacy QVM support
    /// (S5, #213), when no guest can be loaded at all.
    #[cfg(feature = "legacy-qvm")]
    vms: VmRegistry,
    completion: CompletionRegistry,
    pub arena_tokens: ArenaTokens,
}
impl EngineWiring {
    pub fn new(main_zone_megs: usize, hunk_megs: usize, dedicated: bool) -> Self {
        Self {
            step: EngineStep::new(main_zone_megs, hunk_megs, dedicated),
            #[cfg(feature = "legacy-qvm")]
            vms: VmRegistry::new(),
            completion: CompletionRegistry::new(),
            arena_tokens: ArenaTokens::default(),
        }
    }
    #[cfg(feature = "legacy-qvm")]
    pub fn vms(&mut self) -> &mut VmRegistry {
        &mut self.vms
    }
    pub fn step_engine(&mut self) -> &mut EngineStep {
        &mut self.step
    }
    pub fn completion_registry(&mut self) -> &mut CompletionRegistry {
        &mut self.completion
    }

    fn settle_legs<S: Subsystems>(
        &mut self,
        outcome: StepOutcome,
        now_ms: i32,
        subs: &mut S,
    ) -> WiringOutcome {
        let mut settled = Vec::new();
        for leg in outcome.legs {
            if let StepLeg::Fault(action) = &leg {
                let action = (**action).clone();
                self.settle_recovery(&action, subs);
                return WiringOutcome {
                    settled,
                    fault: Some(action),
                    phase: self.step.phase(),
                    msec: outcome.msec,
                };
            }
            match subs.settle(&leg) {
                Ok(()) => settled.push(leg),
                Err(fault) => {
                    let action = self.step.raise_fault(fault, now_ms, false, true);
                    self.settle_recovery(&action, subs);
                    return WiringOutcome {
                        settled,
                        fault: Some(action),
                        phase: self.step.phase(),
                        msec: outcome.msec,
                    };
                }
            }
        }
        WiringOutcome {
            settled,
            fault: None,
            phase: outcome.phase,
            msec: outcome.msec,
        }
    }
    fn settle_recovery<S: Subsystems>(&mut self, action: &FaultAction, subs: &mut S) {
        for step in &action.recovery {
            #[cfg(feature = "legacy-qvm")]
            match step {
                RecoveryStep::ForceUnloadStart => self.vms.forced_unload_start(),
                RecoveryStep::ForceUnloadDone => self.vms.forced_unload_done(),
                _ => {}
            }
            let _ = subs.settle_recovery(step);
        }
    }
    pub fn init<S: Subsystems>(&mut self, now_ms: i32, subs: &mut S) -> WiringOutcome {
        let o = self.step.init(now_ms);
        self.settle_legs(o, now_ms, subs)
    }
    pub fn step<S: Subsystems>(&mut self, input: StepInput, subs: &mut S) -> WiringOutcome {
        let now = input.now_ms;
        let o = self.step.step(input);
        self.settle_legs(o, now, subs)
    }
    pub fn shutdown<S: Subsystems>(&mut self, quit: bool, subs: &mut S) -> WiringOutcome {
        let o = self.step.shutdown(quit);
        self.settle_legs(o, 0, subs)
    }
    pub fn raise<S: Subsystems>(
        &mut self,
        fault: EngineFault,
        now_ms: i32,
        subs: &mut S,
    ) -> FaultAction {
        let a = self.step.raise_fault(fault, now_ms, false, true);
        self.settle_recovery(&a, subs);
        a
    }
    // Guest hosts through registry, transcript hooks drained.
    #[cfg(feature = "legacy-qvm")]
    pub fn guest_load(&mut self, name: &str, image: &[u8]) -> Result<VmHandle, VmCreateError> {
        self.vms.create(name, image)
    }
    #[cfg(feature = "legacy-qvm")]
    pub fn guest_call(
        &mut self,
        h: VmHandle,
        call: VmCall,
    ) -> Result<Option<VmHandle>, EngineFault> {
        self.vms.call_enter(h, call)
    }
    #[cfg(feature = "legacy-qvm")]
    pub fn guest_call_exit(&mut self, h: VmHandle, prev: Option<VmHandle>, result: i32) {
        self.vms.call_exit(h, prev, result)
    }
    #[cfg(feature = "legacy-qvm")]
    pub fn guest_trap(&mut self, h: VmHandle, trap: i32, args: &[i32]) {
        self.vms.record_trap(h, trap, args)
    }
    #[cfg(feature = "legacy-qvm")]
    pub fn guest_free(&mut self, h: VmHandle) -> Result<(), EngineFault> {
        self.vms.free(h)
    }
    #[cfg(all(feature = "harness", feature = "legacy-qvm"))]
    pub fn take_transcript(&mut self) -> Vec<crate::vm_lifecycle::VmTranscriptEvent> {
        self.vms.take_transcript()
    }
    /// Console tab with file candidates from E4.2 listing.
    pub fn tab_complete(
        &self,
        field: &str,
        console: &Console,
        listing: &[String],
        dir: &str,
        ext: &str,
        autochat: bool,
    ) -> CompletionOutcome {
        let candidates = CompletionCandidates {
            files: listing_candidates(listing, dir, ext),
            ..Default::default()
        };
        complete(field, console, &self.completion, &candidates, autochat)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    #[test]
    fn legs_settle_in_order_and_fault_is_value() {
        let mut w = EngineWiring::new(48, 128, false);
        let mut seen = Vec::new();
        let o = w.init(0, &mut |leg: &StepLeg| {
            seen.push(alloc::format!("{leg:?}"));
            Ok(())
        });
        assert!(o.fault.is_none() && o.settled.len() > 20);
        // fault from a leg: value, recovery settled, no unwind
        let o = w.step(
            StepInput {
                now_ms: 50,
                ..Default::default()
            },
            &mut |leg: &StepLeg| {
                if matches!(leg, StepLeg::StepServer { .. }) {
                    Err(EngineFault::drop("boom"))
                } else {
                    Ok(())
                }
            },
        );
        assert!(o.fault.is_some() && !o.fault.unwrap().terminal);
        let o = w.shutdown(true, &mut ());
        assert_eq!(o.phase, EnginePhase::Shutdown);
    }
    #[test]
    fn pacing_wait_is_value() {
        let mut w = EngineWiring::new(48, 128, false);
        w.init(0, &mut ());
        let o = w.step(
            StepInput {
                now_ms: 10,
                ..Default::default()
            },
            &mut (),
        );
        assert!(o.settled.iter().any(|l| matches!(l, StepLeg::Pace { .. })));
    }
    #[test]
    fn arena_token_table_owns_bytes() {
        let mut w = EngineWiring::new(48, 128, false);
        w.init(0, &mut ());
        let arena = w.step_engine().arena();
        // borrow split via raw take: use tokens with arena separately
        let mut tokens = ArenaTokens::default();
        let id = tokens.zone_alloc(arena, 64, AllocTag::General).unwrap();
        tokens.zone_bytes_mut(id).unwrap()[0] = 7;
        assert_eq!(tokens.live_zone_bytes(), 64);
        tokens.zone_free(arena, id).unwrap();
        assert!(tokens.zone_free(arena, id).is_err()); // double free refused
        let h = tokens
            .hunk_alloc(arena, 32, HunkPreference::DontCare)
            .unwrap();
        assert!(h > 0);
        tokens.hunk_clear(arena);
    }
    #[test]
    fn listing_candidates_bytewise() {
        let listing = vec![
            String::from("maps/b.bsp"),
            String::from("maps/a.bsp"),
            String::from("maps/c.txt"),
            String::from("maps/sub/d.bsp"),
        ];
        assert_eq!(
            listing_candidates(&listing, "maps/", ".bsp"),
            vec![String::from("a.bsp"), String::from("b.bsp")]
        );
    }
}
