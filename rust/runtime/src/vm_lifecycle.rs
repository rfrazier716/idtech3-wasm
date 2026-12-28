//! VM lifecycle ownership replacing `vm.c` (Emscripten
//! removal E4.3, beside the product).
//!
//! The interpreter is already Rust (`rust/qvm`); the guest
//! hosts in `client_host` and `server_host` already own their
//! modules directly. What `vm.c` still owns is the registry
//! around them: the three-slot table (`MAX_VM`), create by
//! name with existing-name reuse, restart in place, free with
//! the running-guest refusal, forced unload during error
//! recovery, `VM_Call` argument marshaling shape, symbol
//! loading for developer diagnostics, and the transcript
//! hooks the harness recorder hangs off load, call, trap, and
//! free.
//!
//! This registry is that ownership as values. It holds
//! [`qvm::Module`]s, hands out handles, tracks call levels and
//! the current/last guest the way `currentVM`/`lastVM` did,
//! and records transcript events when enabled. DLL guests are
//! a named cut: `VMI_NATIVE` never resolves here, matching
//! the browser product where only `.qvm` images load. The
//! wiring slice routes the three guest hosts through this
//! registry and deletes `vm.c` and `vm_rust.c`; the transcript
//! recorder itself moves behind the harness split at E6, and
//! these hook values are its input shape.

use alloc::string::String;
use alloc::vec::Vec;

use crate::engine_step::EngineFault;

/// Guest slots (`MAX_VM`, vm.c:50): game, cgame, ui.
pub const MAX_VM: usize = 3;
/// Words in a `vmMain` call frame, call number included
/// (`MAX_VMMAIN_ARGS`, vm_local.h:27). Unused argument slots
/// are zero, never host stack garbage; the G4 determinism fix
/// made that a contract.
pub const MAX_VMMAIN_ARGS: usize = 13;

/// Opaque guest handle: slot index plus generation, so a
/// handle from before a free cannot name the guest that
/// reused the slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VmHandle {
    pub slot: usize,
    pub generation: u64,
}

/// Why a create did not produce a guest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VmCreateError {
    /// Empty module name (`VM_Create: bad parms`, fatal).
    BadParms,
    /// All slots taken (`VM_Create: no free vm_t`, fatal).
    NoFreeSlot,
    /// The image was refused; C kept searching other paths
    /// and returned NULL, and the spawn path raised the
    /// fatal. The module error is preserved for the console.
    Load(qvm::ModuleError),
}

impl VmCreateError {
    pub fn fault(&self, module: &str) -> EngineFault {
        match self {
            VmCreateError::BadParms => EngineFault::fatal("VM_Create: bad parms"),
            VmCreateError::NoFreeSlot => EngineFault::fatal("VM_Create: no free vm_t"),
            VmCreateError::Load(_) => {
                EngineFault::fatal(alloc::format!("VM_Create on {module} failed"))
            }
        }
    }
}

/// One `vmMain` call frame as values: export number plus
/// zero-padded arguments, arity stated so transcript and
/// guest stack agree on what was actually passed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VmCall {
    pub callnum: i32,
    pub args: [i32; MAX_VMMAIN_ARGS - 1],
    pub arity: usize,
}

impl VmCall {
    pub fn new(callnum: i32, args: &[i32]) -> Self {
        let mut frame = [0; MAX_VMMAIN_ARGS - 1];
        let arity = args.len().min(frame.len());
        frame[..arity].copy_from_slice(&args[..arity]);
        VmCall {
            callnum,
            args: frame,
            arity,
        }
    }
}

/// Transcript hook values (`vm_transcript.c` input shape).
/// Recorded only while the transcript is enabled; the E6
/// harness split owns the recorder that consumes them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VmTranscriptEvent {
    Load {
        name: String,
        restart: bool,
        data_size: usize,
    },
    Free {
        name: String,
    },
    CallEnter {
        name: String,
        call: VmCall,
    },
    CallExit {
        name: String,
        result: i32,
    },
    Trap {
        name: String,
        trap: i32,
        args: Vec<i32>,
    },
}

/// One symbol from a `.map` file, code segment only
/// (`VM_LoadSymbols`): instruction number and name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VmSymbol {
    pub value: i32,
    pub name: String,
}

struct VmSlot {
    name: String,
    module: qvm::Module,
    generation: u64,
    call_level: u32,
    symbols: Vec<VmSymbol>,
}

/// The guest registry: three slots, current and last guest,
/// forced-unload state, and transcript recording.
pub struct VmRegistry {
    slots: [Option<VmSlot>; MAX_VM],
    generations: [u64; MAX_VM],
    current: Option<VmHandle>,
    last: Option<VmHandle>,
    forced_unload: bool,
    transcript_enabled: bool,
    transcript: crate::observe::Record<VmTranscriptEvent>,
}

impl Default for VmRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl VmRegistry {
    pub fn new() -> Self {
        VmRegistry {
            slots: [None, None, None],
            generations: [0; MAX_VM],
            current: None,
            last: None,
            forced_unload: false,
            transcript_enabled: false,
            transcript: crate::observe::Record::new(),
        }
    }

    #[cfg(feature = "harness")]
    pub fn set_transcript_enabled(&mut self, on: bool) {
        self.transcript_enabled = on;
    }

    #[cfg(feature = "harness")]
    pub fn take_transcript(&mut self) -> Vec<VmTranscriptEvent> {
        self.transcript.take()
    }

    /// Whether transcript events are wanted. Constant false
    /// without the `harness` feature, so event values (name
    /// clones, argument copies) are never built.
    fn recording(&self) -> bool {
        cfg!(feature = "harness") && self.transcript_enabled
    }

    fn record(&mut self, event: impl FnOnce() -> VmTranscriptEvent) {
        if self.recording() {
            self.transcript.record(event);
        }
    }

    fn slot(&self, handle: VmHandle) -> Option<&VmSlot> {
        self.slots
            .get(handle.slot)?
            .as_ref()
            .filter(|slot| slot.generation == handle.generation)
    }

    fn slot_mut(&mut self, handle: VmHandle) -> Option<&mut VmSlot> {
        self.slots
            .get_mut(handle.slot)?
            .as_mut()
            .filter(|slot| slot.generation == handle.generation)
    }

    pub fn is_loaded(&self, handle: VmHandle) -> bool {
        self.slot(handle).is_some()
    }

    pub fn name(&self, handle: VmHandle) -> Option<&str> {
        self.slot(handle).map(|slot| slot.name.as_str())
    }

    pub fn module(&self, handle: VmHandle) -> Option<&qvm::Module> {
        self.slot(handle).map(|slot| &slot.module)
    }

    pub fn module_mut(&mut self, handle: VmHandle) -> Option<&mut qvm::Module> {
        self.slot_mut(handle).map(|slot| &mut slot.module)
    }

    pub fn current(&self) -> Option<VmHandle> {
        self.current
    }

    pub fn last(&self) -> Option<VmHandle> {
        self.last
    }

    /// `VM_Create` with the image already found and read by
    /// the filesystem leg (`FS_FindVM` is E4.2). An existing
    /// guest of the same name, compared without regard to
    /// case, is returned as-is, as C returned the table entry.
    pub fn create(&mut self, name: &str, image: &[u8]) -> Result<VmHandle, VmCreateError> {
        if name.is_empty() {
            return Err(VmCreateError::BadParms);
        }
        for (index, slot) in self.slots.iter().enumerate() {
            if let Some(slot) = slot
                && slot.name.eq_ignore_ascii_case(name)
            {
                return Ok(VmHandle {
                    slot: index,
                    generation: slot.generation,
                });
            }
        }
        let index = self
            .slots
            .iter()
            .position(|slot| slot.is_none())
            .ok_or(VmCreateError::NoFreeSlot)?;
        let module = qvm::Module::load(image).map_err(VmCreateError::Load)?;
        self.generations[index] += 1;
        let generation = self.generations[index];
        let data_size = module.memory_size() as usize;
        self.slots[index] = Some(VmSlot {
            name: String::from(name),
            module,
            generation,
            call_level: 0,
            symbols: Vec::new(),
        });
        self.record(|| VmTranscriptEvent::Load {
            name: String::from(name),
            restart: false,
            data_size,
        });
        Ok(VmHandle {
            slot: index,
            generation,
        })
    }

    /// `VM_Restart`: reload data in place at the same
    /// allocation size, or drop with the C message. The
    /// `unpure` fact belongs to the filesystem leg that found
    /// the image; it is accepted here so call sites state it.
    pub fn restart(
        &mut self,
        handle: VmHandle,
        image: &[u8],
        _unpure: bool,
    ) -> Result<(), EngineFault> {
        let slot = self
            .slot_mut(handle)
            .ok_or_else(|| EngineFault::fatal("VM_Restart with NULL vm"))?;
        slot.module
            .restart(image)
            .map_err(|_| EngineFault::drop("VM_Restart failed"))?;
        if cfg!(feature = "harness") {
            let event = VmTranscriptEvent::Load {
                name: slot.name.clone(),
                restart: true,
                data_size: slot.module.memory_size() as usize,
            };
            self.record(|| event);
        }
        Ok(())
    }

    /// Enter a guest call (`VM_Call` prologue): call level
    /// rises, current and last move, transcript records. The
    /// activation itself stays with the guest host; this is
    /// the registry bookkeeping around it. Returns the
    /// previous current guest for [`Self::call_exit`].
    pub fn call_enter(
        &mut self,
        handle: VmHandle,
        call: VmCall,
    ) -> Result<Option<VmHandle>, EngineFault> {
        let previous = self.current;
        let slot = self
            .slot_mut(handle)
            .ok_or_else(|| EngineFault::fatal("VM_Call with NULL vm"))?;
        slot.call_level += 1;
        let name = cfg!(feature = "harness").then(|| slot.name.clone());
        self.current = Some(handle);
        self.last = Some(handle);
        if let Some(name) = name {
            self.record(|| VmTranscriptEvent::CallEnter { name, call });
        }
        Ok(previous)
    }

    /// Leave a guest call (`VM_Call` epilogue): call level
    /// falls and current restores to the caller when there
    /// was one, matching C exactly, including leaving current
    /// set after a top-level call.
    pub fn call_exit(&mut self, handle: VmHandle, previous: Option<VmHandle>, result: i32) {
        if let Some(slot) = self.slot_mut(handle) {
            slot.call_level = slot.call_level.saturating_sub(1);
            if cfg!(feature = "harness") {
                let name = slot.name.clone();
                self.record(|| VmTranscriptEvent::CallExit { name, result });
            }
        }
        if previous.is_some() {
            self.current = previous;
        }
    }

    /// Record a trap for the transcript. Trap dispatch itself
    /// is the guest host's; the registry only names the guest.
    pub fn record_trap(&mut self, handle: VmHandle, trap: i32, args: &[i32]) {
        if !self.recording() {
            return;
        }
        if let Some(slot) = self.slot(handle) {
            let event = VmTranscriptEvent::Trap {
                name: slot.name.clone(),
                trap,
                args: args.to_vec(),
            };
            self.record(|| event);
        }
    }

    pub fn call_level(&self, handle: VmHandle) -> u32 {
        self.slot(handle).map(|slot| slot.call_level).unwrap_or(0)
    }

    /// `VM_Forced_Unload_Start` / `Done`: during error
    /// recovery a running guest may be freed.
    pub fn forced_unload_start(&mut self) {
        self.forced_unload = true;
    }

    pub fn forced_unload_done(&mut self) {
        self.forced_unload = false;
        // Guests that survived recovery must not look as if
        // abandoned calls were still running (vm.c forced
        // unload tail).
        for slot in self.slots.iter_mut().flatten() {
            slot.call_level = 0;
        }
    }

    /// `VM_Free`: a running guest refuses unless forced
    /// unload is active. Freeing clears current and last, as
    /// C cleared both globals.
    pub fn free(&mut self, handle: VmHandle) -> Result<(), EngineFault> {
        let Some(slot) = self.slot(handle) else {
            return Ok(());
        };
        if slot.call_level > 0 && !self.forced_unload {
            return Err(EngineFault::fatal(alloc::format!(
                "VM_Free({}) on running vm",
                slot.name
            )));
        }
        let name = cfg!(feature = "harness").then(|| slot.name.clone());
        self.slots[handle.slot] = None;
        self.current = None;
        self.last = None;
        if let Some(name) = name {
            self.record(|| VmTranscriptEvent::Free { name });
        }
        Ok(())
    }

    /// `VM_Clear`: free every guest.
    pub fn clear(&mut self) -> Result<(), EngineFault> {
        for index in 0..MAX_VM {
            if let Some(slot) = &self.slots[index] {
                let handle = VmHandle {
                    slot: index,
                    generation: slot.generation,
                };
                self.free(handle)?;
            }
        }
        Ok(())
    }

    /// `VM_LoadSymbols`: parse a `.map` file's code-segment
    /// symbols. Developer-only in C; the caller states the
    /// fact. Returns symbols parsed; a truncated final line
    /// stops parsing with what was read, as C warned and
    /// kept the count.
    pub fn load_symbols(&mut self, handle: VmHandle, map_text: &str, developer: bool) -> usize {
        if !developer {
            return 0;
        }
        let mut symbols = Vec::new();
        let mut words = map_text.split_whitespace();
        while let Some(segment) = words.next() {
            if parse_hex(segment) != 0 {
                // Only code segment values load.
                let _ = words.next();
                let _ = words.next();
                continue;
            }
            let Some(value) = words.next() else { break };
            let Some(name) = words.next() else { break };
            symbols.push(VmSymbol {
                value: parse_hex(value),
                name: String::from(name),
            });
        }
        let count = symbols.len();
        if let Some(slot) = self.slot_mut(handle) {
            slot.symbols = symbols;
        }
        count
    }

    /// `VM_SymbolToValue`: exact name, zero when absent.
    pub fn symbol_to_value(&self, handle: VmHandle, symbol: &str) -> i32 {
        self.slot(handle)
            .and_then(|slot| {
                slot.symbols
                    .iter()
                    .find(|sym| sym.name == symbol)
                    .map(|sym| sym.value)
            })
            .unwrap_or(0)
    }

    /// `VM_ValueToSymbol` shape: nearest symbol at or below
    /// the value, for profile and fault diagnostics.
    pub fn value_to_symbol(&self, handle: VmHandle, value: i32) -> Option<&str> {
        self.slot(handle).and_then(|slot| {
            slot.symbols
                .iter()
                .filter(|sym| sym.value <= value)
                .max_by_key(|sym| sym.value)
                .map(|sym| sym.name.as_str())
        })
    }
}

/// `ParseHex`: hex digits accumulate, anything else is
/// skipped, no sign and no overflow check, as C wrote it.
fn parse_hex(text: &str) -> i32 {
    let mut value: i32 = 0;
    for byte in text.bytes() {
        let digit = match byte {
            b'0'..=b'9' => i32::from(byte - b'0'),
            b'a'..=b'f' => i32::from(byte - b'a') + 10,
            b'A'..=b'F' => i32::from(byte - b'A') + 10,
            _ => continue,
        };
        value = value.wrapping_mul(16).wrapping_add(digit);
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minimal valid .qvm image, same shape as the qvm
    /// module tests: 64-byte header space, then
    /// `const 0; leave 0` (opcodes 8 and 4, word operands).
    fn image() -> Vec<u8> {
        let code: [u8; 10] = [8, 0, 0, 0, 0, 4, 0, 0, 0, 0];
        let mut image = alloc::vec![0u8; 64];
        let words: [i32; 8] = [
            0x1272_1444,
            2,
            64,
            code.len() as i32,
            64 + code.len() as i32,
            0,
            0,
            0,
        ];
        for (index, word) in words.iter().enumerate() {
            image[index * 4..index * 4 + 4].copy_from_slice(&word.to_le_bytes());
        }
        image.extend_from_slice(&code);
        image
    }

    #[test]
    fn create_reuses_name_and_refuses_fourth_guest() {
        let image = image();
        qvm::Module::load(&image).expect("synthetic image loads");
        let mut registry = VmRegistry::new();
        let game = registry.create("qagame", &image).unwrap();
        let again = registry.create("QAGAME", &image).unwrap();
        assert_eq!(game, again);
        registry.create("cgame", &image).unwrap();
        registry.create("ui", &image).unwrap();
        assert_eq!(
            registry.create("extra", &image),
            Err(VmCreateError::NoFreeSlot)
        );
        assert_eq!(registry.create("", &image), Err(VmCreateError::BadParms));
    }

    #[test]
    fn free_refuses_running_guest_unless_forced() {
        let image = image();
        let mut registry = VmRegistry::new();
        #[cfg(feature = "harness")]
        registry.set_transcript_enabled(true);
        let game = registry.create("qagame", &image).unwrap();
        let previous = registry.call_enter(game, VmCall::new(0, &[1, 2])).unwrap();
        assert_eq!(registry.call_level(game), 1);
        assert!(registry.free(game).is_err());
        registry.forced_unload_start();
        registry.free(game).unwrap();
        registry.forced_unload_done();
        assert!(!registry.is_loaded(game));
        assert_eq!(registry.current(), None);
        let _ = previous;
        #[cfg(feature = "harness")]
        {
            let events = registry.take_transcript();
            assert!(matches!(events[0], VmTranscriptEvent::Load { .. }));
            assert!(matches!(events[1], VmTranscriptEvent::CallEnter { .. }));
            assert!(matches!(events[2], VmTranscriptEvent::Free { .. }));
        }
    }

    #[test]
    fn call_frame_zero_pads_and_symbols_parse() {
        let call = VmCall::new(7, &[10, 20]);
        assert_eq!(call.arity, 2);
        assert_eq!(call.args[0], 10);
        assert_eq!(call.args[2], 0);

        let image = image();
        let mut registry = VmRegistry::new();
        let game = registry.create("qagame", &image).unwrap();
        let map = "0 00000010 vmMain\n1 00000020 dataSym\n0 00000030 G_RunFrame\n";
        assert_eq!(registry.load_symbols(game, map, false), 0);
        assert_eq!(registry.load_symbols(game, map, true), 2);
        assert_eq!(registry.symbol_to_value(game, "vmMain"), 0x10);
        assert_eq!(registry.symbol_to_value(game, "missing"), 0);
        assert_eq!(registry.value_to_symbol(game, 0x25), Some("vmMain"));
    }
}
