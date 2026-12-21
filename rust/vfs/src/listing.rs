//! Lists of files, as shown in menus and found by guests.
use alloc::{borrow::ToOwned, boxed::Box, vec::Vec};

use crate::{path, pattern};

/// Names beyond this are left out. Guests were written with it in place.
const LONGEST: usize = 4095;

enum Wanted {
    /// Files in or a little below a directory, with an extension.
    Extension(Vec<u8>),
    /// Files anywhere whose path matches.
    Pattern(Vec<u8>),
}

/// Names being collected from all mounts in search order, each name once.
/// See [`Mounts::collect`](crate::Mounts::collect).
pub struct Listing {
    directory: Vec<u8>,
    /// Slashes in the directory as it was given, a trailing one included.
    depth: usize,
    wanted: Wanted,
    /// Whether names are given without the directory.
    relative: bool,
    pub(crate) loose_files: bool,
    /// How many mounts are done.
    pub(crate) visited: usize,
    names: Vec<Box<[u8]>>,
    /// Positions in `names`, sorted by name without regard to case.
    sorted: Vec<u16>,
}

impl Listing {
    fn new(directory: &[u8], wanted: Wanted, relative: bool, loose_files: bool) -> Self {
        let trimmed = directory
            .strip_suffix(b"/")
            .or(directory.strip_suffix(b"\\"));
        Self {
            directory: trimmed.unwrap_or(directory).to_owned(),
            depth: path::depth(directory),
            wanted,
            relative,
            loose_files,
            visited: 0,
            names: Vec::new(),
            sorted: Vec::new(),
        }
    }

    /// `relative`: give names without the directory. `loose_files`: look in
    /// directories even if a pure server does not allow it.
    pub fn of_directory(dir: &[u8], extension: &[u8], relative: bool, loose_files: bool) -> Self {
        Self::new(
            dir,
            Wanted::Extension(extension.to_owned()),
            relative,
            loose_files,
        )
    }

    /// The directory only matters for how much is cut off if `relative`.
    pub fn of_pattern(dir: &[u8], pattern: &[u8], relative: bool, loose_files: bool) -> Self {
        Self::new(
            dir,
            Wanted::Pattern(pattern.to_owned()),
            relative,
            loose_files,
        )
    }

    /// Adds a name as it is to be listed, unless it is known.
    pub fn add(&mut self, name: &[u8]) {
        let place = self.sorted.binary_search_by(|&at| {
            let known = self.names[usize::from(at)]
                .iter()
                .map(u8::to_ascii_lowercase);
            known.cmp(name.iter().map(u8::to_ascii_lowercase))
        });
        if let (Err(place), true) = (place, self.names.len() < LONGEST) {
            self.sorted.insert(place, self.names.len() as u16);
            self.names.push(name.into());
        }
    }

    pub fn names(&self) -> &[Box<[u8]>] {
        &self.names
    }

    pub(crate) fn add_packed(&mut self, name: &[u8]) {
        if self.wants(name) {
            let cut = match self.directory.len() {
                length if self.relative && length > 0 => length + 1,
                _ => 0,
            };
            self.add(name.get(cut..).unwrap_or_default());
        }
    }

    /// The directory is compared as a prefix, so `models/a` also finds
    /// `models/ab/x`. Up to two levels below it count as well.
    fn wants(&self, name: &[u8]) -> bool {
        match &self.wanted {
            Wanted::Pattern(pattern) => pattern::matches(pattern, name),
            Wanted::Extension(extension) => {
                path::depth(name) <= self.depth + 2
                    && path::parent_len(name) >= self.directory.len()
                    && path::starts_with(name, &self.directory)
                    && path::ends_with(name, extension)
            }
        }
    }
}
