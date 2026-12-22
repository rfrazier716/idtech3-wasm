//! The rules of the search order, on packs made here. Comparison with the C
//! implementation is the job of `harness/oracles/pk3-files`.
use vfs::{Candidate, Damaged, Directory, MountId, Mounts, Pack, PackedFile, Query, References};

struct Zip {
    bytes: Vec<u8>,
    directory: Directory,
}

/// A zip with (name, method, contents, size) entries.
fn zip(files: &[(&str, u16, &[u8], u32)]) -> Zip {
    let mut bytes = Vec::new();
    let mut records = Vec::new();
    for &(name, method, data, size) in files {
        let offset = bytes.len() as u32;
        let mut common = [0; 4].to_vec(); // version, flags
        common.extend(method.to_le_bytes());
        common.extend([0; 4]); // time
        common.extend((name.len() as u32 + size).to_le_bytes()); // any number will do as crc
        common.extend((data.len() as u32).to_le_bytes());
        common.extend(size.to_le_bytes());
        common.extend((name.len() as u16).to_le_bytes());
        common.extend([0; 2]); // extra field
        bytes.extend(b"PK\x03\x04");
        bytes.extend(&common);
        bytes.extend(name.as_bytes());
        bytes.extend(data);
        records.extend(b"PK\x01\x02\0\0");
        records.extend(&common);
        records.extend([0; 10]); // comment, disk, attributes
        records.extend(offset.to_le_bytes());
        records.extend(name.as_bytes());
    }
    let start = bytes.len() as u32;
    let count = (files.len() as u16).to_le_bytes();
    bytes.extend(&records);
    bytes.extend(b"PK\x05\x06\0\0\0\0");
    bytes.extend([count, count].concat());
    bytes.extend((records.len() as u32).to_le_bytes());
    bytes.extend(start.to_le_bytes());
    bytes.extend([0; 2]);
    let directory = Directory::locate(&bytes, bytes.len() as u32).unwrap();
    Zip { bytes, directory }
}

fn pack(zip: &Zip) -> Pack {
    Pack::new(
        &zip.directory,
        &zip.bytes[zip.directory.offset as usize..],
        7,
    )
}

fn one_file(name: &str, size: u32) -> Pack {
    pack(&zip(&[(name, 0, &vec![b'x'; size as usize], size)]))
}

fn any(name: &[u8]) -> Query<'_> {
    Query {
        name,
        restricted: true,
        packs: true,
        directories: true,
        demo: false,
    }
}

fn places(mounts: &Mounts, query: Query) -> Vec<u32> {
    let id = |candidate| match candidate {
        Candidate::Packed(id, _) | Candidate::Directory(id) => id.0,
    };
    mounts
        .candidates(query)
        .map(|(_, candidate)| id(candidate))
        .collect()
}

/// Reads like the host does: in pieces, and supplies what is asked for.
fn read(zip: &[u8], file: &mut PackedFile, length: usize) -> Result<Vec<u8>, Damaged> {
    let mut out = vec![0; length];
    let mut filled = 0;
    loop {
        let progress = file.read(&mut out[filled..])?;
        filled += progress.written;
        let Some(part) = progress.needs else { break };
        let from = (part.offset as usize).min(zip.len());
        let to = (from + part.length as usize).min(zip.len());
        file.supply(&zip[from..to]);
    }
    out.truncate(filled);
    Ok(out)
}

#[test]
fn later_names_and_games_come_first() {
    let mut mounts = Mounts::default();
    mounts.mount_pack(MountId(0), b"base", b"pak1.pk3", one_file("a.cfg", 1));
    mounts.mount_pack(MountId(1), b"base", b"PAK2.pk3", one_file("A.CFG", 2));
    mounts.mount_unpacked(MountId(2), b"pak15.pk3dir");
    mounts.mount_game(MountId(3));
    mounts.mount_pack(MountId(4), b"mod", b"a.pk3", one_file("a.cfg", 3));
    mounts.mount_game(MountId(5));
    assert_eq!(places(&mounts, any(b"/a.cfg")), [5, 4, 3, 1, 2, 0]);
    assert_eq!(places(&mounts, any(b"b.cfg")), [5, 3, 2]);
}

#[test]
fn pure_servers_restrict_packs_and_loose_files() {
    let mut mounts = Mounts::default();
    mounts.mount_pack(MountId(0), b"base", b"pak0.pk3", one_file("a.tga", 1));
    mounts.mount_pack(MountId(1), b"base", b"pak1.pk3", one_file("a.tga", 2));
    mounts.mount_game(MountId(2));
    let allowed = one_file("a.tga", 1).checksum();
    mounts.set_allowed(vec![allowed]);
    assert_eq!(places(&mounts, any(b"a.tga")), [0]);
    assert_eq!(places(&mounts, any(b"a.cfg")), [2], "settings may be loose");
    assert_eq!(
        places(
            &mounts,
            Query {
                restricted: false,
                ..any(b"a.tga")
            }
        ),
        [2, 1, 0]
    );
    assert!(mounts.follow_server_order());
    assert_eq!(mounts.summaries().next().unwrap().id, MountId(0));
}

#[test]
fn a_broken_module_is_not_replaced_by_an_older_one() {
    let module = b"vm/ui.qvm";
    let mut mounts = Mounts::default();
    mounts.mount_pack(MountId(0), b"base", b"pak0.pk3", one_file("vm/ui.qvm", 1));
    mounts.mount_game(MountId(1));
    mounts.mount_pack(MountId(2), b"mod", b"pak1.pk3", one_file("vm/ui.qvm", 2));
    mounts.mount_unpacked(MountId(3), b"pak2.pk3dir");
    mounts.mount_pack(MountId(4), b"mod", b"pak3.pk3", one_file("vm/ui.qvm", 3));
    let mut after = Vec::new();
    let mut from = 0;
    while let Some((position, candidate)) = mounts.next_module(module, Some(MountId(4)), from) {
        after.push(candidate);
        from = position + 1;
    }
    // The directories may have one; pak1 of the same game is passed over
    // even behind a directory.
    assert!(matches!(
        after[..],
        [
            Candidate::Directory(MountId(3)),
            Candidate::Directory(MountId(1)),
            Candidate::Packed(MountId(0), _)
        ]
    ));
}

#[test]
fn proof_names_module_packs_and_used_packs() {
    let mut mounts = Mounts::default();
    mounts.clear(7);
    mounts.mount_pack(
        MountId(0),
        b"base",
        b"pak0.pk3",
        one_file("vm/cgame.qvm", 5),
    );
    mounts.mount_game(MountId(1));
    let pure = one_file("vm/cgame.qvm", 5).pure_checksum();
    assert_eq!(mounts.proof(), format!("@ {} ", 7).into_bytes());
    let found = mounts.candidates(any(b"vm/cgame.qvm")).last();
    let Some((_, Candidate::Packed(id, extent))) = found else {
        panic!("not in the pack")
    };
    mounts.open(id, extent, b"vm/cgame.qvm");
    let [pure, sum] = [pure, 7 ^ pure ^ 1].map(|number| number as i32);
    assert_eq!(
        mounts.proof(),
        format!("{pure} @ {pure} {sum} ").into_bytes()
    );
    assert_eq!(mounts.needed_names(b"base"), b"base/pak0");
    mounts.forget_references(References::from_bits(!0));
    assert_eq!(mounts.needed_names(b"base"), b"");
}

#[test]
fn reads_and_seeks() {
    // 6 times "abc".
    let deflated = [0x4b, 0x4c, 0x4a, 0x4e, 0x44, 0x45, 0x00];
    let stored: Vec<u8> = (0..40_000u32).map(|i| (i % 251) as u8).collect();
    let zip = zip(&[
        ("s", 0, &stored, 40_000),
        ("empty", 0, b"", 0),
        ("d", 8, &deflated, 18),
    ]);
    let pack = pack(&zip);
    let mut file = PackedFile::new(pack.find(b"S").unwrap());
    assert_eq!(read(&zip.bytes, &mut file, 50_000).unwrap(), stored);
    file.seek(20_000);
    assert_eq!(
        read(&zip.bytes, &mut file, 10).unwrap(),
        stored[20_000..][..10]
    );
    assert_eq!(file.position(), 20_010);
    file.seek(99_999);
    assert_eq!(read(&zip.bytes, &mut file, 10).unwrap(), b"");

    let mut file = PackedFile::new(pack.find(b"d").unwrap());
    file.seek(10);
    assert_eq!(read(&zip.bytes, &mut file, 99).unwrap(), b"bcabcabc");
    file.seek(1);
    assert_eq!(read(&zip.bytes, &mut file, 4).unwrap(), b"bcab");

    let empty = pack.find(b"empty").unwrap();
    assert_eq!(
        read(&zip.bytes, &mut PackedFile::new(empty), 10).unwrap(),
        b""
    );
    let mut wrong = zip.bytes.clone();
    wrong[empty.header as usize] ^= 1;
    assert_eq!(read(&wrong, &mut PackedFile::new(empty), 10), Err(Damaged));
}
