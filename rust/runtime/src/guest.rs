//! Guest memory as the host's QVM adapters touch it: [`GuestAccess`]
//! masks every address to the guest size, exactly as `VMA` does
//! (`dataBase + (value & dataMask)`, vm.c:784), so a guest pointer
//! argument is a masked offset, never validated further.
//! [`GuestBytes`] is an owned guest for tests and drivers,
//! [`GuestSlice`] lends a slice (the harness observer's view).

use alloc::vec::Vec;

pub use engine::server::{TRAP_ARG_WORDS, Trap};

/// How a guest string buffer is written. The difference is
/// observable in guest memory and in the ledger's guest hash,
/// so each trap names its rule (plan §2.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BufferFill {
    /// `Q_strncpyz`: copy, terminate, and zero-fill the rest of
    /// the buffer (strncpy padding).
    Strncpyz,
    /// Only `*buf = 0`: the empty-answer paths that touch one
    /// byte (`Cvar_VariableStringBuffer` on a missing cvar,
    /// `SV_GetConfigstring` on an unset entry sv_init.c:166,
    /// `FS_GetFileList`'s initial `*listbuf = 0` files.c:2418).
    /// The text argument is ignored; callers pass empty.
    FirstByteOnly,
}

/// The guest's memory as trap dispatch may touch it. Addresses
/// are masked to the guest size on every access, as `VMA` masks
/// the pointer; a contiguous read or write then runs to the end
/// of the allocation (size plus guard) and stops, where C would
/// read into the heap — a divergence only where C is undefined.
/// Strings read to the first NUL or the allocation end.
pub trait GuestAccess {
    /// Addressable guest size, a power of two.
    fn size(&self) -> u32;
    fn byte(&self, address: u32) -> u8;
    fn set_byte(&mut self, address: u32, value: u8);

    /// The addressable guest bytes as one slice (M3.7 fill
    /// amendment: the scaffold's byte-wise surface could not
    /// feed `server::GuestEntities`, which borrows the guest
    /// slice the world domain was built over; copying the
    /// entity array out and back per world trap would have
    /// been the alternative). Offsets into the slice are
    /// already masked, as `VMA` masks a guest pointer.
    fn data_mut(&mut self) -> &mut [u8];
    /// Readable guest bytes for the harness observer, which
    /// reads bot goal state out of the guest (M3.11: the C
    /// observer takes base+mask). Empty when no module is
    /// loaded.
    fn data(&self) -> &[u8] {
        &[]
    }

    fn word(&self, address: u32) -> i32 {
        let mut bytes = [0u8; 4];
        self.bytes(address, &mut bytes);
        i32::from_le_bytes(bytes)
    }

    fn set_word(&mut self, address: u32, value: i32) {
        self.write_bytes(address, &value.to_le_bytes());
    }

    fn float(&self, address: u32) -> f32 {
        f32::from_bits(self.word(address) as u32)
    }

    fn set_float(&mut self, address: u32, value: f32) {
        self.set_word(address, value.to_bits() as i32);
    }

    fn vec3(&self, address: u32) -> [f32; 3] {
        [
            self.float(address),
            self.float(address.wrapping_add(4)),
            self.float(address.wrapping_add(8)),
        ]
    }

    fn set_vec3(&mut self, address: u32, value: [f32; 3]) {
        for (i, component) in value.iter().enumerate() {
            self.set_float(address.wrapping_add(4 * i as u32), *component);
        }
    }

    fn bytes(&self, address: u32, out: &mut [u8]) {
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = self.byte(address.wrapping_add(i as u32));
        }
    }

    fn write_bytes(&mut self, address: u32, bytes: &[u8]) {
        for (i, value) in bytes.iter().enumerate() {
            self.set_byte(address.wrapping_add(i as u32), *value);
        }
    }

    /// A NUL-terminated guest string, without the terminator.
    fn string(&self, address: u32) -> Vec<u8> {
        let mut text = Vec::new();
        loop {
            let byte = self.byte(address.wrapping_add(text.len() as u32));
            if byte == 0 || text.len() as u32 >= self.size() {
                return text;
            }
            text.push(byte);
        }
    }

    /// Writes `text` into a guest buffer of `bufsize` bytes
    /// under the named fill rule. `bufsize < 1` is the caller's
    /// error to raise first, as each C case does; here it
    /// writes nothing.
    fn write_buffer(&mut self, address: u32, bufsize: i32, text: &[u8], fill: BufferFill) {
        if bufsize < 1 {
            return;
        }
        let bufsize = bufsize as usize;
        match fill {
            BufferFill::FirstByteOnly => self.set_byte(address, 0),
            BufferFill::Strncpyz => {
                let n = text.len().min(bufsize - 1);
                self.write_bytes(address, &text[..n]);
                for i in n..bufsize {
                    self.set_byte(address.wrapping_add(i as u32), 0);
                }
            }
        }
    }
}

/// An owned guest allocation behind [`GuestAccess`], for the
/// fake game in the dry run. The real game uses
/// `qvm::GuestMemory`, which implements the same trait with the
/// same masking.
pub struct GuestBytes {
    data: Vec<u8>,
    mask: u32,
}

impl GuestBytes {
    /// `size` addressable bytes (a power of two) plus guard.
    pub fn new(size: u32) -> Self {
        debug_assert!(size.is_power_of_two());
        GuestBytes {
            data: alloc::vec![0; size as usize + 4],
            mask: size - 1,
        }
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }

    pub fn data_mut(&mut self) -> &mut [u8] {
        &mut self.data
    }
}

impl GuestAccess for GuestBytes {
    fn size(&self) -> u32 {
        self.mask + 1
    }

    fn byte(&self, address: u32) -> u8 {
        let at = (address & self.mask) as usize;
        self.data.get(at).copied().unwrap_or(0)
    }

    fn set_byte(&mut self, address: u32, value: u8) {
        let at = (address & self.mask) as usize;
        if let Some(slot) = self.data.get_mut(at) {
            *slot = value;
        }
    }

    fn data_mut(&mut self) -> &mut [u8] {
        let size = self.size() as usize;
        &mut self.data[..size]
    }

    fn data(&self) -> &[u8] {
        let size = self.size() as usize;
        &self.data[..size]
    }
}

impl GuestAccess for qvm::GuestMemory<'_> {
    fn size(&self) -> u32 {
        self.host_size()
    }

    fn byte(&self, address: u32) -> u8 {
        self.host_byte(address)
    }

    fn set_byte(&mut self, address: u32, value: u8) {
        self.set_host_byte(address, value);
    }

    fn data_mut(&mut self) -> &mut [u8] {
        self.host_data_mut()
    }

    fn data(&self) -> &[u8] {
        // Without this the trait default empty slice gave
        // the harness observer mask 0 and move lines never
        // emitted (M3.12 corpus coverage).
        self.host_data()
    }
}

/// A borrowed guest slice as [`GuestAccess`], masked to the largest
/// power of two that fits (the whole slice for a QVM guest).
pub struct GuestSlice<'a> {
    data: &'a mut [u8],
    mask: u32,
}

impl<'a> GuestSlice<'a> {
    pub fn new(data: &'a mut [u8]) -> Self {
        let len = data.len() as u32;
        let size = if len == 0 {
            1
        } else if len.is_power_of_two() {
            len
        } else {
            1 << (31 - len.leading_zeros())
        };
        GuestSlice {
            data,
            mask: size - 1,
        }
    }
}

impl GuestAccess for GuestSlice<'_> {
    fn size(&self) -> u32 {
        self.mask + 1
    }

    fn byte(&self, address: u32) -> u8 {
        self.data
            .get((address & self.mask) as usize)
            .copied()
            .unwrap_or(0)
    }

    fn set_byte(&mut self, address: u32, value: u8) {
        if let Some(slot) = self.data.get_mut((address & self.mask) as usize) {
            *slot = value;
        }
    }

    fn data_mut(&mut self) -> &mut [u8] {
        self.data
    }

    fn data(&self) -> &[u8] {
        self.data
    }
}
