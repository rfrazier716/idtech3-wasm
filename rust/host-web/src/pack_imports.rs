//! `PackStore` over the host's synchronous `storage.read_range`
//! import (`rust/host-imports-target.txt`).
//!
//! A pack lives whole in OPFS and the shell owns its sync access
//! handle; Rust holds only the central directory and asks for the
//! parts of a file it needs. The import is one call:
//! `read_range(handle, offset, dst_ptr, len) -> i32`, the bytes read
//! or a negative code (-1 bad handle, -2 out of range, -3 I/O).
//! The import is declared only for wasm32; [`RangeStore`] is
//! generic over the call so the bounds and the code mapping are
//! proven natively with a fake.
//!
//! The import cannot report a pack's size, so the store keeps the
//! sizes the host announced in [`StorageValue::Pack`]
//! ([`RangeStore::open`]) and checks every range against them
//! before calling out. A range that is not entirely inside the pack
//! never reaches the host, and a short answer inside the pack is an
//! I/O error: nothing is half read.
//!
//! [`StorageValue::Pack`]: crate::contract::StorageValue::Pack

use alloc::collections::BTreeMap;
use core::cell::RefCell;

use runtime::vfs::{PackHandle, PackReadError, PackStore};

/// Host answer: no such pack handle (never opened, released, or
/// evicted).
pub const READ_BAD_HANDLE: i32 = -1;
/// Host answer: the range is outside the pack.
pub const READ_OUT_OF_RANGE: i32 = -2;
/// Host answer: the medium failed (I/O, evicted, detached).
pub const READ_IO: i32 = -3;

/// One call of `storage.read_range`: fills a prefix of `dst` from
/// pack `handle` at `offset`, returning the bytes read or a
/// negative code.
pub trait ReadRange {
    fn read_range(&self, handle: u32, offset: u64, dst: &mut [u8]) -> i32;
}

/// The error a host answer means, for a negative answer. Unknown
/// negative codes are I/O failures: the host broke its contract,
/// and the read did not happen.
pub fn read_error(code: i32) -> PackReadError {
    match code {
        READ_BAD_HANDLE => PackReadError::BadHandle,
        READ_OUT_OF_RANGE => PackReadError::OutOfRange,
        _ => PackReadError::Io,
    }
}

/// Packs the host announced, read through `R`.
pub struct RangeStore<R> {
    read: R,
    sizes: RefCell<BTreeMap<u32, u64>>,
}

impl<R: ReadRange> RangeStore<R> {
    pub fn new(read: R) -> Self {
        Self {
            read,
            sizes: RefCell::new(BTreeMap::new()),
        }
    }

    /// Records a pack the host opened, from its `Pack` completion.
    pub fn open(&self, handle: u32, size_bytes: u64) -> PackHandle {
        self.sizes.borrow_mut().insert(handle, size_bytes);
        PackHandle(handle)
    }

    /// The sizes of the packs the host has open, added up: what
    /// the archives weigh at rest, none of it in this module.
    pub fn open_bytes(&self) -> u64 {
        self.sizes.borrow().values().sum()
    }

    /// Forgets a handle the host was told to release; later reads
    /// are `BadHandle` without a call.
    pub fn release(&self, pack: PackHandle) {
        self.sizes.borrow_mut().remove(&pack.0);
    }
}

impl<R: ReadRange> PackStore for RangeStore<R> {
    fn size(&self, pack: PackHandle) -> Result<u64, PackReadError> {
        self.sizes
            .borrow()
            .get(&pack.0)
            .copied()
            .ok_or(PackReadError::BadHandle)
    }

    fn read_range(
        &self,
        pack: PackHandle,
        offset: u64,
        into: &mut [u8],
    ) -> Result<(), PackReadError> {
        let size = self.size(pack)?;
        let length = u32::try_from(into.len()).map_err(|_| PackReadError::OutOfRange)?;
        let end = offset
            .checked_add(u64::from(length))
            .ok_or(PackReadError::OutOfRange)?;
        if end > size {
            return Err(PackReadError::OutOfRange);
        }
        if into.is_empty() {
            return Ok(());
        }
        let got = self.read.read_range(pack.0, offset, into);
        if got < 0 {
            return Err(read_error(got));
        }
        // Inside the pack, the host owes every byte asked for.
        if got as u32 != length {
            return Err(PackReadError::Io);
        }
        Ok(())
    }
}

#[cfg(target_arch = "wasm32")]
mod import {
    use super::ReadRange;

    #[link(wasm_import_module = "storage")]
    unsafe extern "C" {
        /// Reads up to `len` bytes from pack `handle` at `offset`
        /// into `dst_ptr`. Returns the bytes read or a negative
        /// code: -1 bad handle, -2 out of range, -3 I/O.
        #[link_name = "read_range"]
        fn storage_read_range(handle: u32, offset: u64, dst_ptr: *mut u8, len: u32) -> i32;
    }

    /// The shell's import.
    pub struct HostRead;

    impl ReadRange for HostRead {
        fn read_range(&self, handle: u32, offset: u64, dst: &mut [u8]) -> i32 {
            let len = u32::try_from(dst.len()).unwrap_or(u32::MAX);
            // SAFETY: the pointer and length describe the live
            // exclusive slice; the shell writes at most `len` bytes
            // into module memory at that address and returns.
            unsafe { storage_read_range(handle, offset, dst.as_mut_ptr(), len) }
        }
    }
}

/// The host's end of the import, boxed so a native test can put a
/// fake behind the same store the product reaches through the
/// shell.
impl ReadRange for alloc::boxed::Box<dyn ReadRange> {
    fn read_range(&self, handle: u32, offset: u64, dst: &mut [u8]) -> i32 {
        (**self).read_range(handle, offset, dst)
    }
}

/// The pack store the composition reads through: every pack the
/// host opened, by handle.
pub type HostPackStore = RangeStore<alloc::boxed::Box<dyn ReadRange>>;

/// The product store: reads go to the shell's import. Natively
/// there is no shell, so every handle is unknown until a test
/// puts a fake behind [`RangeStore::new`].
pub fn host_pack_store() -> HostPackStore {
    #[cfg(target_arch = "wasm32")]
    let read: alloc::boxed::Box<dyn ReadRange> = alloc::boxed::Box::new(import::HostRead);
    #[cfg(not(target_arch = "wasm32"))]
    let read: alloc::boxed::Box<dyn ReadRange> = alloc::boxed::Box::new(NoShell);
    RangeStore::new(read)
}

#[cfg(not(target_arch = "wasm32"))]
struct NoShell;

#[cfg(not(target_arch = "wasm32"))]
impl ReadRange for NoShell {
    fn read_range(&self, _handle: u32, _offset: u64, _dst: &mut [u8]) -> i32 {
        READ_BAD_HANDLE
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;
    use core::cell::{Cell, RefCell};

    /// A fake host: packs by handle, scripted answers, a call log.
    struct Fake {
        packs: BTreeMap<u32, Vec<u8>>,
        force: Cell<Option<i32>>,
        calls: RefCell<Vec<(u32, u64, usize)>>,
    }

    impl Fake {
        fn with(handle: u32, bytes: &[u8]) -> Self {
            Self {
                packs: BTreeMap::from([(handle, bytes.to_vec())]),
                force: Cell::new(None),
                calls: RefCell::new(Vec::new()),
            }
        }
    }

    impl ReadRange for &Fake {
        fn read_range(&self, handle: u32, offset: u64, dst: &mut [u8]) -> i32 {
            self.calls.borrow_mut().push((handle, offset, dst.len()));
            if let Some(code) = self.force.get() {
                return code;
            }
            let Some(bytes) = self.packs.get(&handle) else {
                return READ_BAD_HANDLE;
            };
            let Ok(at) = usize::try_from(offset) else {
                return READ_OUT_OF_RANGE;
            };
            if at > bytes.len() {
                return READ_OUT_OF_RANGE;
            }
            let n = dst.len().min(bytes.len() - at);
            dst[..n].copy_from_slice(&bytes[at..at + n]);
            n as i32
        }
    }

    fn store(fake: &Fake) -> (RangeStore<&Fake>, PackHandle) {
        let store = RangeStore::new(fake);
        let handle = store.open(4, fake.packs[&4].len() as u64);
        (store, handle)
    }

    #[test]
    fn reads_inside_the_pack() {
        let fake = Fake::with(4, b"0123456789");
        let (store, pack) = store(&fake);
        assert_eq!(store.size(pack), Ok(10));
        let mut got = [0u8; 4];
        store.read_range(pack, 3, &mut got).unwrap();
        assert_eq!(&got, b"3456");
        // The last byte, and an empty read at the end, are inside.
        let mut last = [0u8; 1];
        store.read_range(pack, 9, &mut last).unwrap();
        assert_eq!(&last, b"9");
        store.read_range(pack, 10, &mut []).unwrap();
        assert_eq!(fake.calls.borrow().as_slice(), &[(4, 3, 4), (4, 9, 1)]);
    }

    #[test]
    fn a_range_past_the_end_never_reaches_the_host() {
        let fake = Fake::with(4, b"0123456789");
        let (store, pack) = store(&fake);
        let mut got = [0u8; 4];
        assert_eq!(
            store.read_range(pack, 7, &mut got),
            Err(PackReadError::OutOfRange)
        );
        assert_eq!(
            store.read_range(pack, 11, &mut []),
            Err(PackReadError::OutOfRange)
        );
        // An offset that overflows the end is out of range, not a wrap.
        assert_eq!(
            store.read_range(pack, u64::MAX - 1, &mut got),
            Err(PackReadError::OutOfRange)
        );
        assert!(fake.calls.borrow().is_empty());
    }

    #[test]
    fn an_unknown_or_released_handle_is_bad_without_a_call() {
        let fake = Fake::with(4, b"0123");
        let (store, pack) = store(&fake);
        let mut got = [0u8; 1];
        assert_eq!(
            store.read_range(PackHandle(9), 0, &mut got),
            Err(PackReadError::BadHandle)
        );
        assert_eq!(store.size(PackHandle(9)), Err(PackReadError::BadHandle));
        store.release(pack);
        assert_eq!(
            store.read_range(pack, 0, &mut got),
            Err(PackReadError::BadHandle)
        );
        assert!(fake.calls.borrow().is_empty());
    }

    #[test]
    fn host_codes_map_to_read_errors() {
        assert_eq!(read_error(READ_BAD_HANDLE), PackReadError::BadHandle);
        assert_eq!(read_error(READ_OUT_OF_RANGE), PackReadError::OutOfRange);
        assert_eq!(read_error(READ_IO), PackReadError::Io);
        // A code outside the contract is an I/O failure.
        assert_eq!(read_error(-4), PackReadError::Io);
        assert_eq!(read_error(i32::MIN), PackReadError::Io);

        let fake = Fake::with(4, b"0123");
        let (store, pack) = store(&fake);
        let mut got = [0u8; 2];
        for (code, error) in [
            (READ_BAD_HANDLE, PackReadError::BadHandle),
            (READ_OUT_OF_RANGE, PackReadError::OutOfRange),
            (READ_IO, PackReadError::Io),
            (-77, PackReadError::Io),
        ] {
            fake.force.set(Some(code));
            assert_eq!(store.read_range(pack, 0, &mut got), Err(error));
        }
    }

    #[test]
    fn a_short_or_long_answer_inside_the_pack_is_an_io_error() {
        let fake = Fake::with(4, b"0123");
        let (store, pack) = store(&fake);
        let mut got = [0u8; 4];
        fake.force.set(Some(2));
        assert_eq!(store.read_range(pack, 0, &mut got), Err(PackReadError::Io));
        fake.force.set(Some(0));
        assert_eq!(store.read_range(pack, 0, &mut got), Err(PackReadError::Io));
        fake.force.set(Some(5));
        assert_eq!(store.read_range(pack, 0, &mut got), Err(PackReadError::Io));
    }

    /// A stored (method 0) zip with one entry.
    fn stored_zip(name: &str, data: &[u8]) -> Vec<u8> {
        let mut zip = Vec::new();
        let crc = 0x1234_5678u32;
        zip.extend_from_slice(&[0x50, 0x4b, 3, 4, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        zip.extend_from_slice(&crc.to_le_bytes());
        zip.extend_from_slice(&(data.len() as u32).to_le_bytes());
        zip.extend_from_slice(&(data.len() as u32).to_le_bytes());
        zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
        zip.extend_from_slice(&[0, 0]);
        zip.extend_from_slice(name.as_bytes());
        zip.extend_from_slice(data);
        let directory = zip.len() as u32;
        zip.extend_from_slice(&[0x50, 0x4b, 1, 2, 20, 0, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        zip.extend_from_slice(&crc.to_le_bytes());
        zip.extend_from_slice(&(data.len() as u32).to_le_bytes());
        zip.extend_from_slice(&(data.len() as u32).to_le_bytes());
        zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
        zip.extend_from_slice(&[0; 12]);
        zip.extend_from_slice(&0u32.to_le_bytes());
        zip.extend_from_slice(name.as_bytes());
        let length = zip.len() as u32 - directory;
        zip.extend_from_slice(&[0x50, 0x4b, 5, 6, 0, 0, 0, 0, 1, 0, 1, 0]);
        zip.extend_from_slice(&length.to_le_bytes());
        zip.extend_from_slice(&directory.to_le_bytes());
        zip.extend_from_slice(&[0, 0]);
        zip
    }

    #[test]
    fn opens_a_real_pack_through_the_import() {
        // The store drives the same open_pack the engine calls, and
        // reads only the tail and the central directory.
        let zip = stored_zip("maps/a.bsp", b"hello");
        let memory = runtime::vfs::MemoryPackStore::default();
        let handle = memory.insert(zip.clone());
        let expected = runtime::vfs::open_pack(&memory, handle, 0).expect("memory pack");
        assert_eq!(expected.files(), 1);

        let fake = Fake::with(4, &zip);
        let (store, pack) = store(&fake);
        let opened = runtime::vfs::open_pack(&store, pack, 0).expect("imported pack");
        assert_eq!(opened.files(), 1);
        assert_eq!(opened.checksum(), expected.checksum());
        assert!(opened.find(b"maps/a.bsp").is_some());
        // The tail, then the directory it points at; no entry data.
        let calls = fake.calls.borrow();
        assert_eq!(calls.len(), 2, "{calls:?}");
        let directory = calls[1];
        assert!(directory.2 < zip.len() && directory.1 > 0, "{calls:?}");
    }
}
