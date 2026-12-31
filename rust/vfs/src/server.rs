//! What is agreed on with a server: which packs it allows, which it has, and
//! the proof that ours are the same.
use alloc::{format, vec::Vec};

use crate::mounts::{MountedPack, Mounts, References};
use crate::path;

/// A pack that a server uses and its clients should have.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerPack {
    /// Game directory and name without extension.
    pub name: Vec<u8>,
    pub checksum: u32,
}

impl Mounts {
    /// Only files from packs with these checksums may be used. An empty list
    /// allows everything. Does not change the search order.
    pub fn set_allowed(&mut self, checksums: Vec<u32>) {
        self.allowed = checksums;
    }

    pub fn set_server_packs(&mut self, packs: Vec<ServerPack>) {
        self.server_packs = packs;
    }

    pub fn server_packs(&self) -> &[ServerPack] {
        &self.server_packs
    }

    pub fn is_server_pack(&self, checksum: u32) -> bool {
        self.server_packs
            .iter()
            .any(|pack| pack.checksum == checksum)
    }

    pub fn has_pack(&self, checksum: u32) -> bool {
        self.packs()
            .any(|mounted| mounted.pack.checksum() == checksum)
    }

    pub fn loaded_checksums(&self) -> Vec<u8> {
        numbers(self.packs().map(|mounted| mounted.pack.checksum()))
    }

    pub fn loaded_pure_checksums(&self) -> Vec<u8> {
        numbers(
            self.packs()
                .map(|mounted| mounted.pack.pure_checksum_for(self.feed)),
        )
    }

    pub fn loaded_names(&self) -> Vec<u8> {
        self.packs()
            .map(|mounted| &mounted.name[..])
            .collect::<Vec<_>>()
            .join(&b' ')
    }

    /// Packs a client needs: those that were used, and all that are not from
    /// the base game.
    fn needed<'a>(&'a self, base_game: &'a [u8]) -> impl Iterator<Item = &'a MountedPack> {
        self.packs().filter(move |mounted| {
            !mounted.references.is_empty() || !path::starts_with(&mounted.game, base_game)
        })
    }

    pub fn needed_checksums(&self, base_game: &[u8]) -> Vec<u8> {
        numbers(
            self.needed(base_game)
                .map(|mounted| mounted.pack.checksum()),
        )
    }

    pub fn needed_names(&self, base_game: &[u8]) -> Vec<u8> {
        let names = self
            .needed(base_game)
            .map(|m| [&m.game[..], b"/", &m.name].concat());
        names.collect::<Vec<_>>().join(&b' ')
    }

    /// Pure checksums of packs referenced for general use,
    /// in search order: the general leg of the proof.
    pub fn referenced_pure_checksums(&self) -> Vec<u32> {
        self.packs()
            .filter(|mounted| mounted.references.contains(References::GENERAL))
            .map(|mounted| mounted.pack.pure_checksum_for(self.feed))
            .collect()
    }

    /// A client's answer to a pure server: the packs its cgame and ui came
    /// from, all packs it used, and a number that depends on all of these.
    pub fn proof(&self) -> Vec<u8> {
        let used_for = |kind| {
            let packs = self
                .packs()
                .filter(move |mounted| mounted.references.contains(kind));
            packs.map(|mounted| mounted.pack.pure_checksum_for(self.feed))
        };
        let modules = [References::CGAME, References::UI];
        let modules = modules
            .into_iter()
            .filter_map(|module| used_for(module).next());
        let used = used_for(References::GENERAL);
        let sum = used.clone().fold(self.feed, |sum, checksum| sum ^ checksum);
        let sum = sum ^ used.clone().count() as u32;
        [numbers(modules), b"@ ".to_vec(), numbers(used.chain([sum]))].concat()
    }
}

/// Signed, as old clients and servers parse them, each followed by a space.
fn numbers(values: impl Iterator<Item = u32>) -> Vec<u8> {
    values
        .flat_map(|value| format!("{} ", value as i32).into_bytes())
        .collect()
}
