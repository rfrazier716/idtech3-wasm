use vfs::{MemoryPackStore, PackHandle, PackReadError, PackStore, ReadStats, open_pack, read_vec};

fn store_with(bytes: &[u8]) -> (MemoryPackStore, PackHandle) {
    let store = MemoryPackStore::default();
    let handle = store.insert(bytes.to_vec());
    (store, handle)
}

#[test]
fn reads_bounded_ranges_and_counts_them() {
    let (store, pack) = store_with(b"0123456789");
    assert_eq!(store.size(pack), Ok(10));
    assert_eq!(read_vec(&store, pack, 2, 3).unwrap(), b"234");
    assert_eq!(read_vec(&store, pack, 10, 0).unwrap(), b"");
    assert_eq!(read_vec(&store, pack, 7, 3).unwrap(), b"789");
    assert_eq!(
        store.stats(),
        ReadStats {
            reads: 3,
            bytes: 6,
            longest: 3
        }
    );
    store.reset_stats();
    assert_eq!(store.stats(), ReadStats::default());
}

#[test]
fn the_three_errors() {
    let (store, pack) = store_with(b"0123456789");
    // Out of range: past the end, or an offset that cannot be an address.
    for (offset, length) in [(8, 3), (11, 0), (u64::MAX, 1), (u64::MAX - 1, 4)] {
        assert_eq!(
            read_vec(&store, pack, offset, length),
            Err(PackReadError::OutOfRange),
            "{offset} {length}"
        );
    }
    // Bad handle: never issued, and released.
    assert_eq!(
        read_vec(&store, PackHandle(5), 0, 1),
        Err(PackReadError::BadHandle)
    );
    assert_eq!(store.size(PackHandle(5)), Err(PackReadError::BadHandle));
    assert_eq!(store.release(pack).as_deref(), Some(&b"0123456789"[..]));
    assert_eq!(read_vec(&store, pack, 0, 1), Err(PackReadError::BadHandle));
    assert_eq!(store.release(pack), None);
    // I/O: injected, once, after the reads that are to pass.
    let (store, pack) = store_with(b"0123456789");
    store.fail_read(2, PackReadError::Io);
    assert!(read_vec(&store, pack, 0, 1).is_ok());
    assert!(read_vec(&store, pack, 0, 1).is_ok());
    assert_eq!(read_vec(&store, pack, 0, 1), Err(PackReadError::Io));
    assert!(read_vec(&store, pack, 0, 1).is_ok());
    // A failed read counts nothing.
    assert_eq!(store.stats().reads, 3);
}

/// A stored zip with one entry.
fn one_entry_zip() -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
    out.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    out.extend_from_slice(&[0, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0]);
    out.extend_from_slice(b"aXY");
    let start = out.len() as u32;
    let mut directory = Vec::new();
    directory.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
    directory.extend_from_slice(&[20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    directory.extend_from_slice(&[0, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 1, 0]);
    directory.extend_from_slice(&[0; 12]);
    directory.extend_from_slice(&0u32.to_le_bytes());
    directory.push(b'a');
    out.extend_from_slice(&directory);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&[1, 0, 1, 0]);
    out.extend_from_slice(&(directory.len() as u32).to_le_bytes());
    out.extend_from_slice(&start.to_le_bytes());
    out.extend_from_slice(&[0; 2]);
    out
}

#[test]
fn opening_a_pack_reads_only_its_directory() {
    let zip = one_entry_zip();
    let (store, handle) = store_with(&zip);
    let pack = open_pack(&store, handle, 0).expect("a pack");
    assert_eq!(pack.files(), 1);
    assert!(pack.find(b"a").is_some());
    assert_eq!(store.stats().reads, 2);
    // Not a zip, too short, and unknown handles are not packs.
    assert!(open_pack(&store, PackHandle(9), 0).is_none());
    let (junk, handle) = store_with(&[7; 100]);
    assert!(open_pack(&junk, handle, 0).is_none());
    let (empty, handle) = store_with(&[]);
    assert!(open_pack(&empty, handle, 0).is_none());
}

#[test]
fn a_failing_read_while_opening_is_not_a_pack() {
    for (after, error) in [
        (0, PackReadError::Io),
        (1, PackReadError::OutOfRange),
        (1, PackReadError::BadHandle),
    ] {
        let (store, handle) = store_with(&one_entry_zip());
        store.fail_read(after, error);
        assert!(open_pack(&store, handle, 0).is_none(), "{after} {error:?}");
        assert!(open_pack(&store, handle, 0).is_some());
    }
}

#[test]
fn pure_checksums_follow_the_feed_of_the_table() {
    let (store, handle) = store_with(&one_entry_zip());
    let pack = open_pack(&store, handle, 5).unwrap();
    assert_eq!(pack.pure_checksum(), pack.pure_checksum_for(5));
    assert_ne!(pack.pure_checksum_for(5), pack.pure_checksum_for(6));
    assert_eq!(
        pack.pure_checksum_for(9),
        open_pack(&store, handle, 9).unwrap().pure_checksum()
    );
}
