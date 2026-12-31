//! Packs on disk, read by byte range.
//!
//! [`FsPackStore`] is the native [`PackStore`]: each pk3 stays a file, and the
//! engine reads the parts it needs. No pack is loaded into memory.
use std::fs::File;
use std::io;
use std::path::Path;
use std::sync::Mutex;

use runtime::vfs::{PackHandle, PackReadError, PackStore};

struct Entry {
    size: u64,
    /// Unix reads at an offset through a shared file. Elsewhere a read moves
    /// the cursor, so it takes the lock.
    file: Mutex<File>,
}

#[derive(Default)]
pub struct FsPackStore {
    packs: Mutex<Vec<Option<std::sync::Arc<Entry>>>>,
}

impl FsPackStore {
    /// Opens a pack file for range reads and returns its handle.
    pub fn open(&self, path: impl AsRef<Path>) -> io::Result<PackHandle> {
        let file = File::open(path)?;
        let size = file.metadata()?.len();
        let mut packs = self.packs.lock().unwrap();
        packs.push(Some(std::sync::Arc::new(Entry {
            size,
            file: Mutex::new(file),
        })));
        Ok(PackHandle(packs.len() as u32 - 1))
    }

    /// Closes the file; the handle reads as [`PackReadError::BadHandle`].
    pub fn release(&self, pack: PackHandle) {
        if let Some(slot) = self.packs.lock().unwrap().get_mut(pack.0 as usize) {
            *slot = None;
        }
    }

    fn entry(&self, pack: PackHandle) -> Result<std::sync::Arc<Entry>, PackReadError> {
        self.packs
            .lock()
            .unwrap()
            .get(pack.0 as usize)
            .and_then(Clone::clone)
            .ok_or(PackReadError::BadHandle)
    }
}

#[cfg(unix)]
fn read_exact_at(file: &File, offset: u64, into: &mut [u8]) -> io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, into, offset)
}

#[cfg(not(unix))]
fn read_exact_at(file: &File, offset: u64, into: &mut [u8]) -> io::Result<()> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = file;
    file.seek(SeekFrom::Start(offset))?;
    file.read_exact(into)
}

impl PackStore for FsPackStore {
    fn size(&self, pack: PackHandle) -> Result<u64, PackReadError> {
        Ok(self.entry(pack)?.size)
    }

    fn read_range(
        &self,
        pack: PackHandle,
        offset: u64,
        into: &mut [u8],
    ) -> Result<(), PackReadError> {
        let entry = self.entry(pack)?;
        let end = offset
            .checked_add(into.len() as u64)
            .ok_or(PackReadError::OutOfRange)?;
        if end > entry.size {
            return Err(PackReadError::OutOfRange);
        }
        let file = entry.file.lock().map_err(|_| PackReadError::Io)?;
        read_exact_at(&file, offset, into).map_err(|_| PackReadError::Io)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use runtime::vfs::{Mounts, PackedFile, Progress, Query, open_pack, read_vec};

    /// A zip of stored entries: local headers, data, directory, end record.
    fn stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut directory = Vec::new();
        for (name, data) in entries {
            let crc = runtime::vfs::block_checksum(data.iter().copied());
            let header = out.len() as u32;
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(data);
            directory.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            directory.extend_from_slice(&[20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            directory.extend_from_slice(&crc.to_le_bytes());
            directory.extend_from_slice(&(data.len() as u32).to_le_bytes());
            directory.extend_from_slice(&(data.len() as u32).to_le_bytes());
            directory.extend_from_slice(&(name.len() as u16).to_le_bytes());
            directory.extend_from_slice(&[0; 12]);
            directory.extend_from_slice(&header.to_le_bytes());
            directory.extend_from_slice(name.as_bytes());
        }
        let start = out.len() as u32;
        out.extend_from_slice(&directory);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(directory.len() as u32).to_le_bytes());
        out.extend_from_slice(&start.to_le_bytes());
        out.extend_from_slice(&[0; 2]);
        out
    }

    fn temp_pack(tag: &str, bytes: &[u8]) -> std::path::PathBuf {
        let path =
            std::env::temp_dir().join(format!("idt3-fs-pack-{}-{tag}.pk3", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn reads_ranges_of_a_real_file_and_reports_the_three_errors() {
        let path = temp_pack("ranges", b"0123456789");
        let store = FsPackStore::default();
        let pack = store.open(&path).unwrap();
        assert_eq!(store.size(pack), Ok(10));
        assert_eq!(read_vec(&store, pack, 3, 4).unwrap(), b"3456");
        assert_eq!(read_vec(&store, pack, 10, 0).unwrap(), b"");
        assert_eq!(read_vec(&store, pack, 8, 3), Err(PackReadError::OutOfRange));
        assert_eq!(
            read_vec(&store, pack, u64::MAX, 2),
            Err(PackReadError::OutOfRange)
        );
        assert_eq!(
            read_vec(&store, PackHandle(9), 0, 1),
            Err(PackReadError::BadHandle)
        );
        // The file shrinks under the store: the read fails, it is not an
        // out of range answer.
        std::fs::write(&path, b"01").unwrap();
        assert_eq!(read_vec(&store, pack, 3, 4), Err(PackReadError::Io));
        store.release(pack);
        assert_eq!(read_vec(&store, pack, 0, 1), Err(PackReadError::BadHandle));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn mounts_and_reads_an_entry_from_disk() {
        let wanted = vec![7u8; 3000];
        let filler = vec![1u8; 2 << 20];
        let path = temp_pack(
            "mount",
            &stored_zip(&[
                ("big.bin", &filler),
                ("vm/ui.qvm", &wanted),
                ("tail.bin", &filler),
            ]),
        );
        let store = FsPackStore::default();
        let handle = store.open(&path).unwrap();
        let pack = open_pack(&store, handle, 0).expect("central directory");
        assert_eq!(pack.files(), 3);
        let extent = pack.find(b"vm/ui.qvm").unwrap();
        let mut mounts = Mounts::default();
        mounts.mount_pack(runtime::vfs::MountId(1), b"base", b"pak0.pk3", pack);
        let (_, candidate) = mounts
            .candidates(Query {
                name: b"vm/ui.qvm",
                restricted: false,
                packs: true,
                directories: false,
                demo: false,
            })
            .next()
            .unwrap();
        assert!(matches!(candidate, runtime::vfs::Candidate::Packed(_, e) if e == extent));
        let mut file = PackedFile::new(extent);
        let mut out = vec![0u8; extent.size as usize];
        let mut done = 0;
        loop {
            let Progress { written, needs } = file.read(&mut out[done..]).unwrap();
            done += written;
            let Some(request) = needs else { break };
            file.supply(
                &read_vec(
                    &store,
                    handle,
                    request.offset.into(),
                    request.length as usize,
                )
                .unwrap(),
            );
        }
        assert_eq!(out, wanted);
        std::fs::remove_file(path).unwrap();
    }
}
