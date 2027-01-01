//! The search order over packs and directories.
use alloc::{borrow::ToOwned, rc::Rc, vec::Vec};
use core::cmp::Ordering;

use crate::listing::Listing;
use crate::pack::{Extent, Pack};
use crate::server::ServerPack;
use crate::{PackedFile, path};

/// The host's number for something it mounted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MountId(pub u32);

/// What files of a pack were opened for. Servers check this.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct References(u8);

impl References {
    pub const GENERAL: Self = Self(1);
    pub const UI: Self = Self(2);
    pub const CGAME: Self = Self(4);

    pub fn from_bits(bits: u8) -> Self {
        Self(bits)
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }

    /// Scripts and texts are read from all packs, so they say nothing about
    /// whether a pack is in use. Neither does the server's own module.
    fn of(name: &[u8]) -> Self {
        const READ_FROM_ALL: [&[u8]; 7] = [
            b".shader", b".txt", b".cfg", b".config", b".bot", b".arena", b".menu",
        ];
        let mut references = Self::default();
        if !READ_FROM_ALL
            .iter()
            .any(|extension| path::ends_with(name, extension))
            && !name.eq_ignore_ascii_case(b"vm/qagame.qvm")
            && !path::contains(name, b"levelshots")
        {
            references.insert(Self::GENERAL);
        }
        if path::contains(name, b"cgame.qvm") {
            references.insert(Self::CGAME);
        }
        if path::contains(name, b"ui.qvm") {
            references.insert(Self::UI);
        }
        references
    }
}

pub(crate) struct MountedPack {
    pub pack: Rc<Pack>,
    /// Cached `pack.pure_checksum_for(feed)` for the mount table's current feed.
    pub pure_checksum: u32,
    /// Without extension.
    pub name: Vec<u8>,
    pub game: Vec<u8>,
    pub references: References,
}

enum Source {
    Pack(MountedPack),
    Directory,
}

struct Mount {
    id: MountId,
    /// Things with the same number are in the same game directory.
    group: u32,
    /// File or directory name; it decides the order within the group.
    name: Vec<u8>,
    source: Source,
}

/// A lookup.
#[derive(Clone, Copy, Debug)]
pub struct Query<'a> {
    pub name: &'a [u8],
    /// Apply the rules of a pure server, if connected to one.
    pub restricted: bool,
    /// Look in packs, in directories.
    pub packs: bool,
    pub directories: bool,
    /// The file is a demo. Those may be loose files even on a pure server.
    pub demo: bool,
}

/// Where a file is, or could be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Candidate {
    Packed(MountId, Extent),
    /// The host has to look there, and to go on if it finds nothing.
    Directory(MountId),
}

/// A mount as shown by the `path` command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Summary {
    pub id: MountId,
    /// Number of files and checksum. None for a directory.
    pub pack: Option<(u32, u32)>,
    pub allowed: bool,
}

#[derive(Default)]
pub struct Mounts {
    /// In search order.
    order: Vec<Mount>,
    group: u32,
    /// From the server; part of all pure checksums.
    pub(crate) feed: u32,
    /// Empty if every pack is allowed.
    pub(crate) allowed: Vec<u32>,
    pub(crate) server_packs: Vec<ServerPack>,
}

impl Mounts {
    /// Unmounts everything. What a server said is kept.
    pub fn clear(&mut self, feed: u32) {
        self.order.clear();
        self.group = 0;
        self.feed = feed;
    }

    pub fn feed(&self) -> u32 {
        self.feed
    }

    /// Adds a pack to the game directory that [`mount_game`](Self::mount_game)
    /// will complete. The order of these calls does not matter: within a game
    /// directory later names are searched first.
    pub fn mount_pack(&mut self, id: MountId, game: &[u8], file: &[u8], pack: impl Into<Rc<Pack>>) {
        let short = file.len() > 4 && path::ends_with(file, b".pk3");
        let pack = pack.into();
        let pure_checksum = pack.pure_checksum_for(self.feed);
        let mounted = MountedPack {
            pack,
            pure_checksum,
            name: file[..file.len() - if short { 4 } else { 0 }].to_owned(),
            game: game.to_owned(),
            references: References::default(),
        };
        self.insert(id, file, Source::Pack(mounted));
    }

    /// Adds a directory that is used like a pack.
    pub fn mount_unpacked(&mut self, id: MountId, name: &[u8]) {
        self.insert(id, name, Source::Directory);
    }

    fn insert(&mut self, id: MountId, name: &[u8], source: Source) {
        let group = self.group;
        let at = self.order.iter().take_while(|mount| {
            mount.group == group && path::precedence(&mount.name, name) == Ordering::Greater
        });
        self.order.insert(
            at.count(),
            Mount {
                id,
                group,
                name: name.to_owned(),
                source,
            },
        );
    }

    /// Adds a game directory itself. It is searched before its packs, and
    /// both before everything that was mounted earlier.
    pub fn mount_game(&mut self, id: MountId) {
        let mount = Mount {
            id,
            group: self.group,
            name: Vec::new(),
            source: Source::Directory,
        };
        self.order.insert(0, mount);
        self.group += 1;
    }

    /// Searches the packs a server allows first, in the server's order.
    /// Returns whether that changed anything.
    pub fn follow_server_order(&mut self) -> bool {
        let mut sorted = 0;
        for checksum in &self.allowed {
            let found = self.order[sorted..]
                .iter()
                .position(|mount| match &mount.source {
                    Source::Pack(mounted) => mounted.pack.checksum() == *checksum,
                    Source::Directory => false,
                });
            if let Some(distance) = found {
                self.order[sorted..=sorted + distance].rotate_right(1);
                sorted += 1;
            }
        }
        sorted > 0
    }

    pub(crate) fn packs(&self) -> impl Iterator<Item = &MountedPack> + Clone {
        self.order.iter().filter_map(|mount| match &mount.source {
            Source::Pack(mounted) => Some(mounted),
            Source::Directory => None,
        })
    }

    fn allows(&self, pack: &Pack) -> bool {
        self.allowed.is_empty() || self.allowed.contains(&pack.checksum())
    }

    /// In search order.
    pub fn summaries(&self) -> impl Iterator<Item = Summary> {
        self.order.iter().map(|mount| match &mount.source {
            Source::Pack(MountedPack { pack, .. }) => Summary {
                id: mount.id,
                pack: Some((pack.files(), pack.checksum())),
                allowed: self.allows(pack),
            },
            Source::Directory => Summary {
                id: mount.id,
                pack: None,
                allowed: true,
            },
        })
    }

    /// All places to look for a file, best first, with their position in the
    /// search order.
    pub fn candidates(&self, query: Query) -> impl Iterator<Item = (usize, Candidate)> {
        let name = path::relative(query.name);
        let pure = query.restricted && !self.allowed.is_empty();
        let loose = !pure || query.demo || may_be_loose(query.name);
        self.order
            .iter()
            .enumerate()
            .filter_map(move |(position, mount)| {
                let candidate = match &mount.source {
                    Source::Pack(MountedPack { pack, .. }) => {
                        let allowed = query.packs && (!pure || self.allows(pack));
                        Candidate::Packed(mount.id, allowed.then(|| pack.find(name?)).flatten()?)
                    }
                    Source::Directory => {
                        (query.directories && loose).then_some(Candidate::Directory(mount.id))?
                    }
                };
                name.map(|_| (position, candidate))
            })
    }

    /// The same for one mount only.
    pub fn candidate_in(&self, id: MountId, query: Query) -> Option<Candidate> {
        self.candidates(query)
            .map(|(_, candidate)| candidate)
            .find(|candidate| match candidate {
                Candidate::Packed(mount, _) | Candidate::Directory(mount) => *mount == id,
            })
    }

    /// Where to look for a guest module, from position `from` in the search
    /// order on. `failed` had one that could not be loaded: the search goes
    /// on behind it, and if it is a pack, not in other packs of its game
    /// directory. An older version must not stand in for a broken one.
    pub fn next_module(
        &self,
        name: &[u8],
        failed: Option<MountId>,
        from: usize,
    ) -> Option<(usize, Candidate)> {
        let start = match failed {
            Some(id) => self.order.iter().position(|mount| mount.id == id)? + 1,
            None => 0,
        };
        let failed = start.checked_sub(1).map(|position| &self.order[position]);
        let failed = failed.filter(|mount| matches!(mount.source, Source::Pack(_)));
        let directories = self.allowed.is_empty();
        let query = Query {
            name,
            restricted: false,
            packs: true,
            directories,
            demo: false,
        };
        self.candidates(query).find(|(position, candidate)| {
            *position >= start.max(from)
                && (matches!(candidate, Candidate::Directory(_))
                    || failed.is_none_or(|failed| failed.group != self.order[*position].group))
        })
    }

    /// Opens a file that a lookup of `name` found, and remembers that its
    /// pack was used.
    pub fn open(&mut self, id: MountId, extent: Extent, name: &[u8]) -> PackedFile {
        for mount in &mut self.order {
            if let (true, Source::Pack(mounted)) = (mount.id == id, &mut mount.source) {
                mounted
                    .references
                    .insert(References::of(path::relative(name).unwrap_or(name)));
            }
        }
        PackedFile::new(extent)
    }

    /// The pure checksum of the pack that a file would come from.
    pub fn pure_checksum_of(&self, name: &[u8]) -> Option<u32> {
        let query = Query {
            name,
            restricted: true,
            packs: true,
            directories: false,
            demo: false,
        };
        let (position, _) = self.candidates(query).next()?;
        match &self.order[position].source {
            Source::Pack(mounted) => Some(mounted.pure_checksum),
            Source::Directory => None,
        }
    }

    pub fn forget_references(&mut self, kinds: References) {
        for mount in &mut self.order {
            if let Source::Pack(mounted) = &mut mount.source {
                mounted.references.remove(kinds);
            }
        }
    }

    /// Adds names from packs to `listing`, up to the next directory, which
    /// the host has to scan before it calls this again. None at the end.
    pub fn collect(&self, listing: &mut Listing) -> Option<MountId> {
        while let Some(mount) = self.order.get(listing.visited) {
            listing.visited += 1;
            match &mount.source {
                Source::Pack(MountedPack { pack, .. }) if self.allows(pack) => {
                    pack.names().for_each(|name| listing.add_packed(name));
                }
                Source::Directory if listing.loose_files || self.allowed.is_empty() => {
                    return Some(mount.id);
                }
                _ => {}
            }
        }
        None
    }
}

/// Files a pure server lets a client have outside of packs.
fn may_be_loose(name: &[u8]) -> bool {
    const ALLOWED: [&[u8]; 4] = [b".cfg", b".menu", b".game", b".dat"];
    ALLOWED
        .iter()
        .any(|extension| path::ends_with(name, extension))
}
