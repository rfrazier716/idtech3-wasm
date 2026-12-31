//! Where pack bytes rest, and how they are read.
//!
//! A [`PackStore`] holds whole pk3 files and answers bounded range reads, so
//! nothing above it needs a pack in memory: the engine keeps the central
//! directory ([`Pack`]) and asks for the parts of a file it needs. On the web
//! the store is the host's synchronous `storage.read_range` import over a pack
//! at rest in OPFS; natively it is a file on disk ([`PackStore`] is
//! implemented by the native host); in tests it is a [`MemoryPackStore`].
use alloc::{rc::Rc, vec::Vec};
use core::cell::{Cell, RefCell};

use crate::{Directory, Pack, TAIL};

/// A pack a store holds. Numbers are the store's own and mean nothing to
/// another store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PackHandle(pub u32);

/// Why a range could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackReadError {
    /// The store holds no such pack, or no longer does (evicted, released).
    BadHandle,
    /// The range reaches past the end of the pack.
    OutOfRange,
    /// The medium failed.
    Io,
}

/// Pack files at rest, read by byte range.
pub trait PackStore {
    /// The size of the pack in bytes.
    fn size(&self, pack: PackHandle) -> Result<u64, PackReadError>;

    /// Fills all of `into` from `offset`. A range that is not entirely inside
    /// the pack is [`PackReadError::OutOfRange`]; nothing is half read.
    fn read_range(
        &self,
        pack: PackHandle,
        offset: u64,
        into: &mut [u8],
    ) -> Result<(), PackReadError>;
}

/// Reads `length` bytes into a new buffer.
pub fn read_vec(
    store: &dyn PackStore,
    pack: PackHandle,
    offset: u64,
    length: usize,
) -> Result<Vec<u8>, PackReadError> {
    let mut bytes = alloc::vec![0; length];
    store.read_range(pack, offset, &mut bytes)?;
    Ok(bytes)
}

/// Reads the central directory of a pack: the end of the file, then the
/// directory it points at. None if the pack is not a zip file or cannot be
/// read. `feed` is the server's number that pure checksums are made with.
pub fn open_pack(store: &dyn PackStore, handle: PackHandle, feed: u32) -> Option<Pack> {
    let size = store.size(handle).ok()?;
    let size32 = u32::try_from(size).ok()?;
    let tail_length = size.min(TAIL as u64 + 22);
    let tail = read_vec(store, handle, size - tail_length, tail_length as usize).ok()?;
    let directory = Directory::locate(&tail, size32)?;
    let records = read_vec(
        store,
        handle,
        directory.offset.into(),
        directory.length as usize,
    )
    .ok()?;
    Some(Pack::new(&directory, &records, feed))
}

/// What a [`MemoryPackStore`] has been asked, for tests that prove a pack was
/// never read whole.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReadStats {
    pub reads: u64,
    pub bytes: u64,
    /// The longest single read.
    pub longest: u64,
}

/// A failure to give out when the read that [`MemoryPackStore::fail_read`]
/// names comes.
#[derive(Clone, Copy, Debug)]
struct Fault {
    /// Reads still to pass before it strikes.
    after: u64,
    error: PackReadError,
}

/// Packs held in memory. What tests mount, and what the browser's
/// bytes-returning fetch fills until range reads replace it.
#[derive(Default)]
pub struct MemoryPackStore {
    packs: RefCell<Vec<Option<Rc<Vec<u8>>>>>,
    stats: Cell<ReadStats>,
    fault: Cell<Option<Fault>>,
}

impl MemoryPackStore {
    pub fn insert(&self, bytes: Vec<u8>) -> PackHandle {
        let mut packs = self.packs.borrow_mut();
        packs.push(Some(Rc::new(bytes)));
        PackHandle(packs.len() as u32 - 1)
    }

    /// Forgets a pack and returns its bytes; the handle reads as
    /// [`PackReadError::BadHandle`] from now on.
    pub fn release(&self, pack: PackHandle) -> Option<Vec<u8>> {
        let slot = self.packs.borrow_mut().get_mut(pack.0 as usize)?.take()?;
        Some(Rc::try_unwrap(slot).unwrap_or_else(|shared| (*shared).clone()))
    }

    pub fn stats(&self) -> ReadStats {
        self.stats.get()
    }

    pub fn reset_stats(&self) {
        self.stats.set(ReadStats::default());
    }

    /// Makes the read after the next `after` reads fail with `error`, once.
    pub fn fail_read(&self, after: u64, error: PackReadError) {
        self.fault.set(Some(Fault { after, error }));
    }

    fn pack(&self, pack: PackHandle) -> Result<Rc<Vec<u8>>, PackReadError> {
        self.packs
            .borrow()
            .get(pack.0 as usize)
            .and_then(Clone::clone)
            .ok_or(PackReadError::BadHandle)
    }
}

impl PackStore for MemoryPackStore {
    fn size(&self, pack: PackHandle) -> Result<u64, PackReadError> {
        Ok(self.pack(pack)?.len() as u64)
    }

    fn read_range(
        &self,
        pack: PackHandle,
        offset: u64,
        into: &mut [u8],
    ) -> Result<(), PackReadError> {
        if let Some(fault) = self.fault.get() {
            if fault.after == 0 {
                self.fault.set(None);
                return Err(fault.error);
            }
            self.fault.set(Some(Fault {
                after: fault.after - 1,
                ..fault
            }));
        }
        let bytes = self.pack(pack)?;
        let start = usize::try_from(offset).map_err(|_| PackReadError::OutOfRange)?;
        let end = start
            .checked_add(into.len())
            .ok_or(PackReadError::OutOfRange)?;
        into.copy_from_slice(bytes.get(start..end).ok_or(PackReadError::OutOfRange)?);
        let stats = self.stats.get();
        self.stats.set(ReadStats {
            reads: stats.reads + 1,
            bytes: stats.bytes + into.len() as u64,
            longest: stats.longest.max(into.len() as u64),
        });
        Ok(())
    }
}
