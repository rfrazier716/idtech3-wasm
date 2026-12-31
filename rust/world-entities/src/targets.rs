//! `target` / `targetname` lookup.
//!
//! A game inserts the `targetname` of each entity it spawned, keyed by
//! its own id (an `EntityNum`, a lump index, a slot in its own arrays),
//! and asks which ids carry a name. Names borrow the lump. Lookup is
//! ASCII case-insensitive and answers in insertion order, as the stock
//! `G_Find(..., FOFS(targetname), ...)` scan does in entity order.
//! Picking one of several matches (stock `G_PickTarget` picks at
//! random), firing targets, delays and relays are the game's, or
//! map-scripting's (#212); this is only the index.

use alloc::vec::Vec;

/// Ids by `targetname`, in insertion order. Game-owned; rebuilt per map.
#[derive(Clone, Debug)]
pub struct TargetIndex<'a, Id> {
    entries: Vec<(&'a [u8], Id)>,
}

impl<'a, Id: Copy> TargetIndex<'a, Id> {
    /// An empty index.
    pub fn new() -> Self {
        TargetIndex {
            entries: Vec::new(),
        }
    }

    /// Records that `id` carries `targetname`. Every name is kept, the
    /// empty one included (stock `G_Find` compares whatever string the
    /// field holds); whether an empty `target` means "no target" is the
    /// game's call before it looks up.
    pub fn insert(&mut self, targetname: &'a [u8], id: Id) {
        let _ = (targetname, id);
        todo!("fill: push")
    }

    /// Every id carrying `name`, in insertion order.
    pub fn named<'s>(&'s self, name: &'s [u8]) -> impl Iterator<Item = Id> + 's {
        self.entries
            .iter()
            .filter(move |(n, _)| {
                let _ = (n, name);
                todo!("fill: ASCII case-insensitive equality")
            })
            .map(|&(_, id)| id)
    }

    /// The first id carrying `name`.
    pub fn first(&self, name: &[u8]) -> Option<Id> {
        let _ = name;
        todo!("fill: first of named()")
    }

    /// Number of named entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when nothing is named.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Forgets every entry, keeping the allocation.
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

impl<Id: Copy> Default for TargetIndex<'_, Id> {
    fn default() -> Self {
        Self::new()
    }
}
