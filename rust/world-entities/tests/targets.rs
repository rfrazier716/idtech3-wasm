//! `targetname` lookup.
//!
//! Oracle: a transcription of the `G_Find(from, FOFS(targetname),
//! name)` scan in `engine/code/game/g_utils.c` (case-insensitive
//! `Q_stricmp`, entity order) over the same entries.

mod common;

use world_entities::{TargetIndex, parse_entity_lump};

/// Q_stricmpn equality, transcribed: fold a-z to A-Z per byte, every
/// other byte exact, lengths must match (the C stops at either NUL).
fn oracle_stricmp_eq(s1: &[u8], s2: &[u8]) -> bool {
    let mut i = 0;
    loop {
        let mut c1 = s1.get(i).copied().unwrap_or(0);
        let mut c2 = s2.get(i).copied().unwrap_or(0);
        i += 1;
        if c1 != c2 {
            if c1.is_ascii_lowercase() {
                c1 -= b'a' - b'A';
            }
            if c2.is_ascii_lowercase() {
                c2 -= b'a' - b'A';
            }
            if c1 != c2 {
                return false;
            }
        }
        if c1 == 0 {
            return true;
        }
    }
}

/// Repeated G_Find from the start, as G_PickTarget walks it.
fn oracle_find_all<Id: Copy>(entries: &[(&[u8], Id)], name: &[u8]) -> Vec<Id> {
    let mut out = Vec::new();
    let mut from: Option<usize> = None;
    loop {
        let start = from.map_or(0, |i| i + 1);
        let mut found = None;
        for (i, (targetname, id)) in entries.iter().enumerate().skip(start) {
            if oracle_stricmp_eq(targetname, name) {
                found = Some((i, *id));
                break;
            }
        }
        match found {
            None => return out,
            Some((i, id)) => {
                out.push(id);
                from = Some(i);
            }
        }
    }
}

#[test]
fn named_answers_in_insertion_order() {
    let entries: Vec<(&[u8], u32)> =
        vec![(b"door", 10), (b"plat", 11), (b"door", 12), (b"door", 13)];
    let mut index = TargetIndex::new();
    for (name, id) in &entries {
        index.insert(name, *id);
    }
    assert_eq!(index.named(b"door").collect::<Vec<_>>(), [10, 12, 13]);
    assert_eq!(
        index.named(b"door").collect::<Vec<_>>(),
        oracle_find_all(&entries, b"door")
    );
    assert_eq!(index.first(b"door"), Some(10));
    assert_eq!(index.len(), 4);
    assert!(!index.is_empty());
}

#[test]
fn lookup_is_ascii_case_insensitive() {
    let mut index = TargetIndex::new();
    index.insert(b"Door1", 1);
    index.insert(b"DOOR1", 2);
    index.insert(&[0xff, b'a'], 3);
    assert_eq!(index.named(b"door1").collect::<Vec<_>>(), [1, 2]);
    assert_eq!(index.named(&[0xff, b'A']).collect::<Vec<_>>(), [3]);
    assert_eq!(index.named(&[0xfe, b'A']).count(), 0);
}

#[test]
fn missing_and_empty_names() {
    let mut index: TargetIndex<'_, u32> = TargetIndex::new();
    assert!(index.is_empty());
    assert_eq!(index.first(b"nope"), None);
    index.insert(b"", 7);
    index.insert(b"named", 8);
    assert_eq!(index.named(b"nope").count(), 0);
    assert_eq!(index.named(b"").collect::<Vec<_>>(), [7]);
}

#[test]
fn index_built_from_stock_lump_resolves_train_path() {
    let records: Vec<_> = parse_entity_lump(common::STOCK_LUMP)
        .collect::<Result<_, _>>()
        .unwrap();
    let mut index = TargetIndex::new();
    let mut entries: Vec<(&[u8], usize)> = Vec::new();
    for record in &records {
        if let Some(name) = record.get("targetname") {
            index.insert(name.as_bytes(), record.index());
            entries.push((name.as_bytes(), record.index()));
        }
    }
    // Walk the corner chain from the train's target, as the game does.
    let train = records
        .iter()
        .find(|r| r.get("classname").unwrap().as_bytes() == b"func_train")
        .unwrap();
    let mut at = train.get("target").unwrap().as_bytes();
    let mut chain = Vec::new();
    for _ in 0..3 {
        let id = index.first(at).expect("corner resolves");
        assert_eq!(vec![id], oracle_find_all(&entries, at));
        chain.push(id);
        at = records[id].get("target").unwrap().as_bytes();
    }
    assert_eq!(chain.len(), 3);
    assert_eq!(at, b"corner_a"); // the loop closes
    assert_eq!(index.first(b"gate_doors"), Some(1));
    assert_eq!(index.first(b"PAD_APEX"), index.first(b"pad_apex"));
}

#[test]
fn clear_keeps_working() {
    let mut index = TargetIndex::new();
    index.insert(b"a", 1);
    index.clear();
    assert_eq!(index.len(), 0);
    assert!(index.is_empty());
    assert_eq!(index.first(b"a"), None);
    index.insert(b"a", 2);
    assert_eq!(index.first(b"a"), Some(2));
}
