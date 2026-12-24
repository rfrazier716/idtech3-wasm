use crate::Fault;

/// Bytes after the addressable range, so that a word access at the highest
/// masked address stays inside the slice.
const GUARD: usize = 4;

/// The guest's data, borrowed for as long as the guest runs.
///
/// Addresses the guest computes are masked to the size, a power of two, so
/// they cannot leave it. Accesses relative to the program stack are not
/// masked; they fail instead.
pub struct GuestMemory<'a> {
    bytes: &'a mut [u8],
    mask: u32,
}

impl<'a> GuestMemory<'a> {
    /// Bytes to allocate for a guest with `size` addressable bytes.
    pub const fn allocation(size: u32) -> usize {
        size as usize + GUARD
    }

    /// `None` unless the length is a power of two plus the guard.
    pub fn new(bytes: &'a mut [u8]) -> Option<Self> {
        let size = u32::try_from(bytes.len().checked_sub(GUARD)?).ok()?;
        size.is_power_of_two().then(|| Self {
            bytes,
            mask: size - 1,
        })
    }

    /// Addressable size (a power of two).
    pub fn host_size(&self) -> u32 {
        self.mask + 1
    }

    /// One byte at a guest address, masked as `VMA` masks a
    /// guest pointer (`dataBase + (value & dataMask)`,
    /// vm.c:784). Host trap dispatch reads and writes guest
    /// strings and buffers through these; the guest's own
    /// accesses use the crate-private paths below.
    pub fn host_byte(&self, address: u32) -> u8 {
        self.read::<1>(address)[0]
    }

    pub fn set_host_byte(&mut self, address: u32, value: u8) {
        self.write(address, [value]);
    }

    /// The addressable guest bytes as one slice, guard excluded.
    /// Trap dispatch's world view (`server::GuestEntities`)
    /// borrows the guest this way; offsets into it are already
    /// masked, as `VMA` masks a guest pointer.
    pub fn host_data(&self) -> &[u8] {
        &self.bytes[..self.mask as usize + 1]
    }

    pub fn host_data_mut(&mut self) -> &mut [u8] {
        let size = self.host_size() as usize;
        &mut self.bytes[..size]
    }

    #[inline(always)]
    pub(crate) fn read<const N: usize>(&self, address: u32) -> [u8; N] {
        const { assert!(N <= GUARD) };
        let at = (address & self.mask) as usize;
        // Never `None`: the guard covers N bytes from any masked address.
        self.bytes
            .get(at..at + N)
            .and_then(|b| b.try_into().ok())
            .unwrap_or([0; N])
    }

    #[inline(always)]
    pub(crate) fn write<const N: usize>(&mut self, address: u32, value: [u8; N]) {
        const { assert!(N <= GUARD) };
        let at = (address & self.mask) as usize;
        if let Some(b) = self.bytes.get_mut(at..at + N) {
            b.copy_from_slice(&value);
        }
    }

    #[inline(always)]
    pub(crate) fn stack_word(&self, address: u32) -> Result<u32, Fault> {
        let at = address as usize;
        let word = at.checked_add(4).and_then(|end| self.bytes.get(at..end));
        let word = word
            .and_then(|b| b.try_into().ok())
            .ok_or(Fault::ProgramStack)?;
        Ok(u32::from_le_bytes(word))
    }

    #[inline(always)]
    pub(crate) fn set_stack_word(&mut self, address: u32, value: u32) -> Result<(), Fault> {
        let at = address as usize;
        let word = at
            .checked_add(4)
            .and_then(|end| self.bytes.get_mut(at..end));
        word.ok_or(Fault::ProgramStack)?
            .copy_from_slice(&value.to_le_bytes());
        Ok(())
    }

    /// Quirk, kept: a copy that ends exactly at the end of memory is out of
    /// range.
    pub(crate) fn copy(&mut self, to: u32, from: u32, len: u32) -> Result<(), Fault> {
        let ends_inside = |start: u32| start.checked_add(len).is_some_and(|end| end <= self.mask);
        if !ends_inside(to) || !ends_inside(from) {
            return Err(Fault::BlockCopy);
        }
        let from = from as usize;
        self.bytes
            .copy_within(from..from + len as usize, to as usize);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_must_be_a_power_of_two_plus_guard() {
        assert!(GuestMemory::new(&mut [0; 68]).is_some());
        for len in [0, 3, 4, 64, 67, 69, 100] {
            assert!(
                GuestMemory::new(&mut alloc::vec![0; len]).is_none(),
                "{len}"
            );
        }
    }

    #[test]
    fn guest_addresses_wrap() {
        let mut bytes = [0; 68];
        let mut m = GuestMemory::new(&mut bytes).unwrap();
        m.write(64 + 8, [1, 2, 3, 4]);
        assert_eq!(m.read::<2>(8), [1, 2]);
        m.write(u32::MAX, [9; 4]);
        assert_eq!(bytes[63..67], [9; 4]);
    }

    #[test]
    fn stack_accesses_do_not_wrap() {
        let mut bytes = [0; 68];
        let mut m = GuestMemory::new(&mut bytes).unwrap();
        assert_eq!(m.set_stack_word(64, 7), Ok(()));
        assert_eq!(m.stack_word(65), Err(Fault::ProgramStack));
        assert_eq!(m.stack_word(u32::MAX), Err(Fault::ProgramStack));
    }

    #[test]
    fn block_copy_range() {
        let mut bytes = [0; 68];
        bytes[..4].copy_from_slice(&[1, 2, 3, 4]);
        let mut m = GuestMemory::new(&mut bytes).unwrap();
        assert_eq!(m.copy(59, 0, 4), Ok(()));
        for (to, from, len) in [
            (60, 0, 4),
            (0, 60, 4),
            (64, 0, 0),
            (0, 0, 64),
            (8, 0, u32::MAX - 4),
        ] {
            assert_eq!(
                m.copy(to, from, len),
                Err(Fault::BlockCopy),
                "{to} {from} {len}"
            );
        }
        assert_eq!(bytes[59..63], [1, 2, 3, 4]);
    }
}
