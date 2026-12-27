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
//!   copied in verbatim, the rest zero. C then runs `LittleLong`
//!   over the data segment's words (vm.c:478), which is the
//!   identity on the little-endian hosts this runs on; the
//!   segment is stored little-endian. (An earlier fill reversed
//!   the words and the real-QVM dry run caught it: vmMain
//!   jumped through a byte-swapped function pointer.)
//! - The code segment is verified by [`Program::load`] with the
//!   header instruction count.
//!
//! Where C reads unchecked (a segment offset or length running
//! past the image, a negative offset, a data size that overflows
//! its `int`), this loader refuses with [`ModuleError::Truncated`]
//! or [`ModuleError::BadHeader`] instead of reading the heap:
//! a divergence only where C is undefined.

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

/// `VM_MAGIC` (qfiles.h:46).
const MAGIC: i32 = 0x1272_1444;
/// `VM_MAGIC_VER2` (qfiles.h:47).
const MAGIC_VER2: i32 = 0x1272_1445;

/// The header fields the loader acts on (`vmHeader_t`,
/// qfiles.h:48), already little-endian decoded.
struct Header {
    version2: bool,
    instruction_count: i32,
    code_offset: i32,
    code_length: i32,
    data_offset: i32,
    data_length: i32,
    lit_length: i32,
    bss_length: i32,
    jtrg_length: i32,
}

impl Header {
    fn parse(image: &[u8]) -> Result<Self, ModuleError> {
        // The version-1 header is eight words; the ninth
        // (`jtrgLength`) exists only in version 2, so an image
        // shorter than eight words cannot even name its magic
        // the way C reads it.
        let word = |index: usize| -> Result<i32, ModuleError> {
            let bytes = image
                .get(index * 4..index * 4 + 4)
                .ok_or(ModuleError::Truncated)?;
            Ok(i32::from_le_bytes(bytes.try_into().expect("four bytes")))
        };
        let magic = word(0)?;
        let version2 = match magic {
            MAGIC => false,
            MAGIC_VER2 => true,
            _ => return Err(ModuleError::BadMagic),
        };
        let header = Header {
            version2,
            instruction_count: word(1)?,
            code_offset: word(2)?,
            code_length: word(3)?,
            data_offset: word(4)?,
            data_length: word(5)?,
            lit_length: word(6)?,
            bss_length: word(7)?,
            jtrg_length: if version2 { word(8)? } else { 0 },
        };
        // vm.c:402-430: the lengths C validates. Offsets and the
        // instruction count are not validated there; a negative
        // offset is refused here as truncated (C would read
        // before the image), and a negative count reaches
        // `Program::load` as a huge one and truncates there.
        if header.code_length <= 0
            || header.data_length < 0
            || header.lit_length < 0
            || header.bss_length < 0
            || header.jtrg_length < 0
        {
            return Err(ModuleError::BadHeader);
        }
        Ok(header)
    }

    /// Addressable guest size: the three data lengths summed and
    /// rounded up to a power of two (vm.c:445-456). C sums in
    /// `int`; an overflowing sum is refused, not wrapped.
    fn data_size(&self) -> Result<usize, ModuleError> {
        let total = self
            .data_length
            .checked_add(self.lit_length)
            .and_then(|sum| sum.checked_add(self.bss_length))
            .ok_or(ModuleError::BadHeader)?;
        let total = usize::try_from(total).map_err(|_| ModuleError::BadHeader)?;
        // `1 << i` for the first `i` with `total <= 1 << i`;
        // zero rounds to one, as C's loop leaves it.
        total
            .max(1)
            .checked_next_power_of_two()
            .ok_or(ModuleError::BadHeader)
    }

    /// The image bytes a segment names, or truncated when the
    /// segment runs past the image (C reads unchecked).
    fn segment<'a>(
        &self,
        image: &'a [u8],
        offset: i32,
        length: i32,
    ) -> Result<&'a [u8], ModuleError> {
        let offset = usize::try_from(offset).map_err(|_| ModuleError::Truncated)?;
        let length = usize::try_from(length).map_err(|_| ModuleError::Truncated)?;
        image
            .get(offset..offset.checked_add(length).ok_or(ModuleError::Truncated)?)
            .ok_or(ModuleError::Truncated)
    }

    /// The verified code segment.
    fn program(&self, image: &[u8]) -> Result<Program, ModuleError> {
        let code = self.segment(image, self.code_offset, self.code_length)?;
        Program::load(code, self.instruction_count as u32).map_err(ModuleError::Code)
    }

    /// The initial guest allocation for `size` addressable bytes:
    /// data and literals copied in verbatim (see the module
    /// docs on `LittleLong`), the rest (bss, rounding, guard)
    /// zero.
    fn allocation(&self, image: &[u8], size: usize) -> Result<Vec<u8>, ModuleError> {
        let initialized = self
            .data_length
            .checked_add(self.lit_length)
            .ok_or(ModuleError::BadHeader)?;
        let source = self.segment(image, self.data_offset, initialized)?;
        // The version-2 jump targets sit behind the initialized
        // data (vm.c:511); validated for length, then dropped.
        if self.version2 {
            let at = self
                .data_offset
                .checked_add(initialized)
                .ok_or(ModuleError::Truncated)?;
            self.segment(image, at, self.jtrg_length & !0x03)?;
        }
        let mut data = alloc::vec![0; GuestMemory::allocation(size as u32)];
        data[..source.len()].copy_from_slice(source);
        Ok(data)
    }
}

/// One loaded module: verified code plus its guest data allocation
/// (`GuestMemory::allocation(size)` bytes, guard included).
pub struct Module {
    program: Program,
    data: Vec<u8>,
    code_length: i32,
}

impl Module {
    /// The unloaded module: no code, no addressable data.
    /// The server host constructs its game empty and loads
    /// `vm/qagame.qvm` at spawn (M3.11).
    pub fn empty() -> Self {
        Module {
            program: Program::empty(),
            data: alloc::vec![0; GuestMemory::allocation(0)],
            code_length: 0,
        }
    }

    /// Loads a module image (`VM_LoadQVM` with allocation).
    pub fn load(image: &[u8]) -> Result<Self, ModuleError> {
        let header = Header::parse(image)?;
        let size = header.data_size()?;
        // `GuestMemory` sizes its mask from a `u32`; a data size
        // past that cannot be addressed the way C masks it.
        if size > u32::MAX as usize {
            return Err(ModuleError::BadHeader);
        }
        Ok(Module {
            program: header.program(image)?,
            data: header.allocation(image, size)?,
            code_length: header.code_length,
        })
    }

    /// Reloads data in place for a map restart (`VM_Restart`,
    /// vm.c:529): same allocation size or refused, data zeroed
    /// and re-initialized, code re-verified. A refused restart
    /// leaves the running module untouched, where C frees it;
    /// the host raises either way, so the difference is only
    /// visible to a caller that keeps using a refused module.
    pub fn restart(&mut self, image: &[u8]) -> Result<(), ModuleError> {
        let header = Header::parse(image)?;
        let size = header.data_size()?;
        if size != self.memory_size() as usize {
            return Err(ModuleError::SizeChanged {
                was: self.memory_size() as usize,
                now: size,
            });
        }
        // Verify before touching the allocation, so a bad image
        // cannot leave half-reinitialized data behind.
        let program = header.program(image)?;
        let data = header.allocation(image, size)?;
        self.program = program;
        self.data = data;
        self.code_length = header.code_length;
        Ok(())
    }

    pub fn program(&self) -> &Program {
        &self.program
    }

    /// Header codeLength, the transcript load line field.
    pub fn code_length(&self) -> i32 {
        self.code_length
    }

    /// The guest allocation, guard included. The harness guest
    /// hash reads the addressable part of this.
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    pub fn data_mut(&mut self) -> &mut [u8] {
        &mut self.data
    }

    /// Code and data borrowed together, for running an
    /// activation: the interpreter reads the program while
    /// the guest writes its data.
    pub fn program_and_data_mut(&mut self) -> (&Program, &mut [u8]) {
        (&self.program, &mut self.data)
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
    use super::*;
    use crate::Opcode;
    use alloc::vec;

    /// Builds an image: header, then code at 64, then data.
    /// `code` is the code segment, `count` its instruction
    /// count; `data`/`lit`/`bss` are the three data lengths,
    /// with the initialized bytes spelled out.
    fn image(
        magic: i32,
        code: &[u8],
        count: i32,
        data: &[u8],
        lit: &[u8],
        bss: i32,
        jtrg: &[u8],
    ) -> Vec<u8> {
        let mut out = vec![0u8; 64];
        let put = |out: &mut Vec<u8>, index: usize, value: i32| {
            out[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
        };
        put(&mut out, 0, magic);
        put(&mut out, 1, count);
        put(&mut out, 2, 64);
        put(&mut out, 3, code.len() as i32);
        put(&mut out, 4, 64 + code.len() as i32);
        put(&mut out, 5, data.len() as i32);
        put(&mut out, 6, lit.len() as i32);
        put(&mut out, 7, bss);
        put(&mut out, 8, jtrg.len() as i32);
        out.extend_from_slice(code);
        out.extend_from_slice(data);
        out.extend_from_slice(lit);
        out.extend_from_slice(jtrg);
        out
    }

    /// `const 0; leave 0` — a vmMain that returns zero.
    fn code() -> Vec<u8> {
        vec![
            Opcode::Const as u8,
            0,
            0,
            0,
            0,
            Opcode::Leave as u8,
            0,
            0,
            0,
            0,
        ]
    }

    #[test]
    fn loads_ver1_and_ver2_images_with_c_data_rules() {
        // Data and literals copy verbatim (LittleLong is the
        // identity here), bss and rounding are zero, size
        // rounds up to a power of two.
        let data = [1, 2, 3, 4, 5, 6, 7, 8];
        let lit = [9, 10, 11, 12];
        for magic in [MAGIC, MAGIC_VER2] {
            let jtrg: &[u8] = if magic == MAGIC_VER2 {
                &[0, 0, 0, 0, 1, 0, 0, 0]
            } else {
                &[]
            };
            let module =
                Module::load(&image(magic, &code(), 2, &data, &lit, 20, jtrg)).expect("loads");
            // 8 + 4 + 20 = 32, already a power of two.
            assert_eq!(module.memory_size(), 32);
            assert_eq!(&module.data()[..8], &data);
            assert_eq!(&module.data()[8..12], &lit);
            assert!(module.data()[12..].iter().all(|&b| b == 0));
            assert_eq!(module.data().len(), GuestMemory::allocation(32));
        }
        // Rounding: 8 + 4 + 21 = 33 rounds to 64.
        let module = Module::load(&image(MAGIC, &code(), 2, &data, &lit, 21, &[])).unwrap();
        assert_eq!(module.memory_size(), 64);
        // A trailing partial data word copies as-is, zeros
        // behind it.
        let module =
            Module::load(&image(MAGIC, &code(), 2, &[1, 2, 3, 4, 5, 6], &[], 0, &[])).unwrap();
        assert_eq!(&module.data()[..8], &[1, 2, 3, 4, 5, 6, 0, 0]);
    }

    #[test]
    fn refuses_bad_magic_header_and_truncation() {
        let good = image(MAGIC, &code(), 2, &[1, 2, 3, 4], &[], 0, &[]);
        assert_eq!(
            Module::load(&good[..16]).err(),
            Some(ModuleError::Truncated)
        );
        let mut bad = good.clone();
        bad[0..4].copy_from_slice(&0x1234_5678_i32.to_le_bytes());
        assert_eq!(Module::load(&bad).err(), Some(ModuleError::BadMagic));
        // Empty code, negative lengths: bad header.
        for (index, value) in [(3usize, 0i32), (5, -1), (6, -1), (7, -1)] {
            let mut bad = good.clone();
            bad[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
            assert_eq!(
                Module::load(&bad).err(),
                Some(ModuleError::BadHeader),
                "word {index}"
            );
        }
        let mut bad = image(MAGIC_VER2, &code(), 2, &[1, 2, 3, 4], &[], 0, &[0; 4]);
        bad[8 * 4..8 * 4 + 4].copy_from_slice(&(-4_i32).to_le_bytes());
        assert_eq!(Module::load(&bad).err(), Some(ModuleError::BadHeader));
        // A segment running past the image truncates, as does
        // a jump table that is not there.
        assert_eq!(
            Module::load(&good[..good.len() - 2]).err(),
            Some(ModuleError::Truncated)
        );
        let bad = image(MAGIC_VER2, &code(), 2, &[1, 2, 3, 4], &[], 0, &[]);
        let mut bad = bad;
        bad[8 * 4..8 * 4 + 4].copy_from_slice(&8_i32.to_le_bytes());
        assert_eq!(Module::load(&bad).err(), Some(ModuleError::Truncated));
        // Unverifiable code is the code error, not a header one.
        let bad = image(MAGIC, &[Opcode::Const as u8, 0], 1, &[], &[], 0, &[]);
        assert!(matches!(
            Module::load(&bad).err(),
            Some(ModuleError::Code(_))
        ));
    }

    #[test]
    fn restart_refuses_a_changed_data_size() {
        let mut module =
            Module::load(&image(MAGIC, &code(), 2, &[1, 2, 3, 4], &[], 28, &[])).unwrap();
        assert_eq!(module.memory_size(), 32);
        module.data_mut()[0] = 0xaa;
        // Same size: data re-initialized, the scribble gone.
        module
            .restart(&image(MAGIC, &code(), 2, &[5, 6, 7, 8], &[], 28, &[]))
            .expect("restart");
        assert_eq!(&module.data()[..4], &[5, 6, 7, 8]);
        // Changed size: refused, running module untouched.
        assert_eq!(
            module.restart(&image(MAGIC, &code(), 2, &[1, 2, 3, 4], &[], 60, &[])),
            Err(ModuleError::SizeChanged { was: 32, now: 64 })
        );
        assert_eq!(&module.data()[..4], &[5, 6, 7, 8]);
    }
}
