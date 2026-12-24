//! A whole `.qvm` module image: header, code segment, and the guest
//! data allocation it starts with (`VM_LoadQVM`, vm.c:367). The
//! server host owns one of these for the game module from M3.7;
//! until the flip the C loader still loads every module and this
//! is exercised only by the dry run and unit tests.
//!
//! Loading rules copied from `VM_LoadQVM`, because guest-visible
//! bytes depend on them:
//! - Magic `VM_MAGIC` (0x12721444) or `VM_MAGIC_VER2`
//!   (0x12721445), qfiles.h:46; header words little-endian. The
//!   version-2 jump-table targets are validated for length and
//!   then dropped: the interpreter resolves branch targets at
//!   load (`Program::load`) and never reads them.
//! - `codeLength`, `dataLength`, `litLength`, `bssLength` (and
//!   `jtrgLength` for version 2) must be non-negative with
//!   `codeLength > 0`, or the image is refused as a bad header.
//! - Guest data size is `dataLength + litLength + bssLength`
//!   rounded up to a power of two; the allocation is that plus
//!   the [`GuestMemory`] guard. Initialized data and literals are
//!   copied in, the rest zero. Only the first `dataLength` bytes
//!   are byte-swapped by word; literals are not (vm.c:475-482).
//! - The code segment is verified by [`Program::load`] with the
//!   header instruction count.

use alloc::vec::Vec;

use crate::{GuestMemory, LoadError, Program};

/// Why a module image was refused. The C loader prints and returns
/// NULL for each of these; the host turns that into the same
/// `ERR_FATAL` the spawn path raises today (`VM_Create on game
/// failed`, sv_game.c:953), after unwinding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModuleError {
    /// Shorter than a header, or a segment runs past the image.
    Truncated,
    /// Neither magic (vm.c:438).
    BadMagic,
    /// Negative lengths or empty code (vm.c:402-430).
    BadHeader,
    /// The code segment failed verification.
    Code(LoadError),
    /// Restart image whose data allocation differs from the
    /// running module (`VM_Restart` refuses, vm.c:461-466).
    SizeChanged { was: usize, now: usize },
}

/// One loaded module: verified code plus its guest data allocation
/// (`GuestMemory::allocation(size)` bytes, guard included).
pub struct Module {
    program: Program,
    data: Vec<u8>,
}

impl Module {
    /// Loads a module image (`VM_LoadQVM` with allocation).
    pub fn load(_image: &[u8]) -> Result<Self, ModuleError> {
        todo!("M3.7 fill: header, segments, data allocation (vm.c:367-520)")
    }

    /// Reloads data in place for a map restart (`VM_Restart`,
    /// vm.c:529): same allocation size or refused, data zeroed
    /// and re-initialized, code re-verified.
    pub fn restart(&mut self, _image: &[u8]) -> Result<(), ModuleError> {
        todo!("M3.7 fill: VM_Restart data reload")
    }

    pub fn program(&self) -> &Program {
        &self.program
    }

    /// The guest allocation, guard included. The harness guest
    /// hash reads the addressable part of this.
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    pub fn data_mut(&mut self) -> &mut [u8] {
        &mut self.data
    }

    /// Addressable guest size (a power of two): the initial
    /// program stack top, as `vm->programStack = dataMask + 1`
    /// (vm.c:683).
    pub fn memory_size(&self) -> u32 {
        (self.data.len() - GuestMemory::allocation(0)) as u32
    }
}

#[cfg(test)]
mod tests {
    // Acceptance for the fill; bodies are the contract.
    #[test]
    #[ignore = "M3.7 fill: module image loading"]
    fn loads_ver1_and_ver2_images_with_c_data_rules() {
        todo!("M3.7: data byteswapped, literals not, bss zero, pow2 size")
    }

    #[test]
    #[ignore = "M3.7 fill: module image loading"]
    fn refuses_bad_magic_header_and_truncation() {
        todo!("M3.7: each ModuleError arm")
    }

    #[test]
    #[ignore = "M3.7 fill: module restart"]
    fn restart_refuses_a_changed_data_size() {
        todo!("M3.7: SizeChanged, data re-zeroed on success")
    }
}
